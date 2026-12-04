use std::path::{Path, PathBuf};

use super::{discover_worktree, discovery_output, folder_identity, run};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Worktree {
    pub root: PathBuf,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    pub key: String,
}

impl Worktree {
    pub fn find(dir: &Path) -> Result<Self, &'static str> {
        let root = discover_worktree(dir)?.ok_or("open a Git worktree to use manual checks")?;
        let git_path = |flag| {
            let raw = discovery_output(&root, &["rev-parse", flag])?;
            raw.as_deref()
                .and_then(crate::sys::os_str)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
                .ok_or("could not identify this Git worktree")
        };
        let git_dir = git_path("--absolute-git-dir")?;
        if !git_dir.is_absolute() {
            return Err("could not identify this Git worktree");
        }
        let common_dir = root.join(git_path("--git-common-dir")?);
        let (root_device, root_file) = folder_identity(&root).ok_or("could not identify the worktree folder")?;
        let (git_device, git_file) = folder_identity(&git_dir).ok_or("could not identify the worktree's Git folder")?;
        let key = format!("{root_device:x}-{root_file:x}-{git_device:x}-{git_file:x}");
        Ok(Self { root, git_dir, common_dir, key })
    }

    pub fn revision(&self) -> Revision {
        let status = run::config(&self.root).and_then(|config| {
            run::limited_output(
                &self.root,
                &config.guard,
                &[
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "--no-ahead-behind",
                    "--no-renames",
                    "--ignore-submodules=dirty",
                    "--untracked-files=normal",
                    "-z",
                ],
                1 << 20,
            )
            .ok()
        });
        if let Some(raw) = status.as_deref()
            && let Some(revision) = from_status(raw)
        {
            return revision;
        }
        let oid = run::optional_oid(&self.root, &[], &["rev-parse", "--verify", "--quiet", "HEAD"]).flatten();
        Revision { oid, changes: Changes::Unknown }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Revision {
    pub oid: Option<String>,
    pub changes: Changes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Changes {
    NoneReported,
    Dirty,
    Unknown,
}

pub(crate) fn is_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn from_status(raw: &[u8]) -> Option<Revision> {
    let mut rows = raw.strip_suffix(b"\0")?.split(|&b| b == 0);
    let head = std::str::from_utf8(rows.next()?.strip_prefix(b"# branch.oid ")?).ok()?;
    let oid = match head {
        "(initial)" => None,
        oid if is_oid(oid) => Some(oid.to_string()),
        _ => return None,
    };
    let dirty = rows.any(|row| !row.starts_with(b"# "));
    let changes = if dirty { Changes::Dirty } else { Changes::NoneReported };
    Some(Revision { oid, changes })
}
