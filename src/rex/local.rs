//! Runs scripts through a trusted local Rex executable with a clean environment.

use std::ffi::OsStr;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{Target, exact_block, exact_id, parent_program, scripted, socket_path};
use crate::native::trusted;

const WAIT: Duration = Duration::from_secs(3);

pub(super) struct Project {
    pub(super) path: PathBuf,
    device: u64,
    inode: u64,
}

impl Project {
    pub(super) fn open(root: &Path) -> Option<Self> {
        let path = root.canonicalize().ok()?;
        let meta = path.metadata().ok()?;
        Some(Self { path, device: meta.dev(), inode: meta.ino() })
    }

    /// Also reject aliases for the project on case-insensitive filesystems.
    pub(super) fn outside(&self, path: &Path) -> bool {
        !path.starts_with(&self.path)
            && !path.ancestors().any(|p| p.metadata().is_ok_and(|m| (m.dev(), m.ino()) == (self.device, self.inode)))
    }
}

fn trusted_rex(root: &Path) -> Option<PathBuf> {
    let cwd = Path::new(".");
    let from_parent = parent_program();
    let from_rex = std::env::var_os("REX_BIN_DIR").map(|dir| PathBuf::from(dir).join("rex"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    trusted::find("rex", Some(root), cwd, from_parent.as_deref(), OsStr::new(""))
        .or_else(|| trusted::find("rex", Some(root), cwd, from_rex.as_deref(), &path))
}

pub(super) struct Rex {
    exe: PathBuf,
    pub(super) project: Project,
    /// Known from the start only where an older Rex named it. Otherwise Rex says which
    /// session holds the caller's block, in the same request that finds its tab.
    pub(super) session: Option<String>,
    pub(super) caller: String,
    endpoint: Option<String>,
    pub(super) uid: u32,
}

impl Rex {
    pub(super) fn local(root: &Path) -> Option<Self> {
        let target = Target::current()?;
        let session = match &target.session {
            Some(session) => Some(exact_id(session, "session:")?.to_owned()),
            None => None,
        };
        let caller = exact_block(&target.block)?.to_owned();
        let project = Project::open(root)?;
        let exe = trusted_rex(root)?;
        let endpoint = match std::env::var_os("REX_SERVER") {
            Some(endpoint) if !endpoint.is_empty() && endpoint != "localhost" => {
                let path = socket_path(endpoint.to_str()?)?.canonicalize().ok()?;
                if !project.outside(&path) || super::socket_identity(path.to_str()?).is_none() {
                    return None;
                }
                Some(path.to_str()?.to_owned())
            }
            _ => None,
        };
        // SAFETY: Getting our own effective user ID touches no memory.
        let uid = unsafe { libc::geteuid() };
        Some(Self { exe, project, session, caller, endpoint, uid })
    }

    pub(super) fn request(&self, lua: &str, args: &str) -> Option<String> {
        let mut command = Command::new(&self.exe);
        command.env_clear().env("PATH", "/usr/bin:/bin").current_dir("/").arg("--autostart=false");
        // Keep local socket discovery, not the project's loader, Lua, shell or Rex overrides.
        for name in ["HOME", "TMPDIR", "XDG_RUNTIME_DIR", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
            if let Some(dir) = std::env::var_os(name).map(PathBuf::from)
                && dir.is_absolute()
                && dir.canonicalize().is_ok_and(|path| self.project.outside(&path))
            {
                command.env(name, dir);
            }
        }
        if let Some(endpoint) = &self.endpoint {
            command.args(["-S", endpoint]);
        }
        // A whole block ID selects the session that holds it.
        let session = self.session.as_deref().unwrap_or(&self.caller);
        command.args(["--timeout", "1s", "do", "-", "-s", session, "-b", &self.caller, "--args", args]);
        scripted(&mut command, lua, WAIT)
    }

    pub(super) fn arguments(&self) -> String {
        let session = self.session.as_ref().map_or_else(String::new, |id| format!(r#""session":"{id}","#));
        format!(r#"{{"uid":{},{session}"caller":"{}""#, self.uid, self.caller)
    }
}
