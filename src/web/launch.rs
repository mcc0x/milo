//! Hands the session URL to the browser without putting its bearer in process arguments.

use std::fmt::{self, Write as _};
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::fs_ops::Temp;

// A cold browser on a slow machine can take far longer than a few seconds to read the file.
// The file is deleted as soon as the browser authenticates, so this only bounds an unused one.
const LIFETIME: Duration = Duration::from_secs(120);
const CHILD_CHECK: Duration = Duration::from_millis(100);
#[cfg(target_os = "linux")]
const QUERY_LIMIT: Duration = Duration::from_secs(2);

pub(super) struct Launch {
    child: Option<Child>,
    handoff: Option<(Temp, Instant)>,
}

impl Launch {
    pub(super) fn start(url: &str) -> io::Result<Self> {
        #[cfg(target_os = "macos")]
        let program = "/usr/bin/open";
        #[cfg(not(target_os = "macos"))]
        let program = "xdg-open";

        #[cfg(target_os = "linux")]
        if let Some(root) = snap_firefox_runtime_dir() {
            return Self::spawn(&root, Command::new(program), url);
        }
        // Do not put a bearer under an environment-selected TMPDIR. In the system
        // temp directory, only the owner or root should be able to remove our file.
        let root = Path::new("/tmp");
        let metadata = fs::metadata(root)?;
        let mode = metadata.mode();
        if !metadata.is_dir() || metadata.uid() != 0 || (mode & 0o022 != 0 && mode & 0o1000 == 0) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "unsafe system temporary directory"));
        }
        Self::spawn(root, Command::new(program), url)
    }

    pub(super) fn spawn(root: &Path, mut command: Command, url: &str) -> io::Result<Self> {
        let name = super::random_token()?;
        let (handoff, mut file) = Temp::create(root.join(format!("milo-web-{name}.html")))?;
        // The editor URL is constructed from a numeric loopback address and a hex token.
        // A zero-delay refresh replaces this local page in the tab's history.
        write!(
            file,
            "<!doctype html><meta charset=utf-8><meta name=referrer content=no-referrer>\
             <meta http-equiv=refresh content=\"0;url={url}\"><title>Opening Milo</title>\
             <p>If Milo does not open, use the private URL printed in your terminal.</p>"
        )?;
        drop(file);
        let expires = Instant::now() + LIFETIME;
        // Its own process group keeps a browser the opener starts alive when Ctrl-C stops Milo.
        let child = command
            .arg(file_url(handoff.path()))
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child: Some(child), handoff: Some((handoff, expires)) })
    }

    pub(super) fn connected(&mut self) {
        self.handoff = None;
    }

    pub(super) fn poll(&mut self, now: Instant) -> Option<Instant> {
        if self.handoff.as_ref().is_some_and(|(_, expires)| *expires <= now) {
            self.handoff = None;
        }
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => {
                    let check = now + CHILD_CHECK;
                    return Some(self.handoff.as_ref().map_or(check, |(_, expires)| (*expires).min(check)));
                }
                Ok(Some(status)) if status.success() => {}
                Ok(Some(status)) => self.failed(status),
                Err(error) => self.failed(error),
            }
            self.child = None;
        }
        // A successful opener exit does not mean the browser has read the file yet.
        self.handoff.as_ref().map(|(_, expires)| *expires)
    }

    fn failed(&mut self, error: impl fmt::Display) {
        self.handoff = None;
        eprintln!("milo web: could not open the browser ({error}); open the URL above");
    }
}

/// Firefox from Snap runs with a private /tmp, so it cannot open a handoff there. Snap gives
/// each confined app its own runtime directory, `/run/user/UID/snap.NAME`, which it can read.
/// Use it only when the default handler for the HTML page we are about to open is the Firefox
/// snap, and the path is a real owner-only directory under our own owner-only runtime directory;
/// it lives on a per-user tmpfs, never in the home. Any doubt keeps the ordinary handoff.
#[cfg(target_os = "linux")]
fn snap_firefox_runtime_dir() -> Option<PathBuf> {
    let mut query = Command::new("xdg-mime")
        .args(["query", "default", "text/html"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Home waits on this call, so a stuck query counts as an unknown handler.
    let deadline = Instant::now() + QUERY_LIMIT;
    let status = loop {
        if let Some(status) = query.try_wait().ok()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = query.kill();
            let _ = query.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut handler = Vec::new();
    io::Read::read_to_end(&mut io::Read::take(query.stdout.take()?, 4096), &mut handler).ok()?;
    if !status.success() {
        return None;
    }
    let desktop = fs::read_to_string("/var/lib/snapd/desktop/applications/firefox_firefox.desktop").unwrap_or_default();
    if !is_firefox_snap_default(std::env::var_os("BROWSER").as_deref(), &handler, &desktop) {
        return None;
    }
    // SAFETY: `geteuid` takes no arguments and only reads this process's user ID.
    let user = unsafe { libc::geteuid() };
    owner_only_dir(Path::new(&format!("/run/user/{user}")), "snap.firefox", user)
}

/// True only when nothing overrides the desktop's HTML handler, that handler is the Snap
/// store's `firefox_firefox.desktop`, and its entry starts `/snap/bin/firefox`.
#[cfg(target_os = "linux")]
fn is_firefox_snap_default(
    browser_override: Option<&std::ffi::OsStr>,
    default_handler: &[u8],
    desktop_entry: &str,
) -> bool {
    browser_override.is_none()
        && default_handler.trim_ascii() == b"firefox_firefox.desktop"
        && desktop_entry.lines().any(|line| line.trim() == "Exec=/snap/bin/firefox %u")
}

/// `parent/name` as a real directory we own that nobody else can enter, made when missing.
/// Snap creates its runtime directory when the app first starts, so a cold launch must make it.
#[cfg(target_os = "linux")]
fn owner_only_dir(parent: &Path, name: &str, user: u32) -> Option<PathBuf> {
    use std::os::unix::fs::DirBuilderExt as _;

    let owned = |path: &Path| {
        fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && meta.uid() == user && meta.mode() & 0o077 == 0)
    };
    let dir = parent.join(name);
    if !owned(parent) {
        return None;
    }
    if fs::symlink_metadata(&dir).is_err() && fs::DirBuilder::new().mode(0o700).create(&dir).is_err() {
        return None;
    }
    owned(&dir).then_some(dir)
}

fn file_url(path: &Path) -> String {
    let path = path.as_os_str().as_bytes();
    let mut url = String::with_capacity(7 + path.len());
    url.push_str("file://");
    for &byte in path {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            write!(url, "%{byte:02X}").unwrap();
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Fixture;

    const PRIVATE_URL: &str = "http://127.0.0.1:6110/#0123456789abcdef";

    fn shell(folder: &Fixture, script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script, "fake-opener"]).current_dir(&folder.root);
        command
    }

    #[test]
    fn opener_only_receives_the_private_file_path() {
        let folder = Fixture::folder();
        let directory = folder.root.join("path with # and %");
        fs::create_dir(&directory).unwrap();
        let command = shell(&folder, r#"printf '%s\n' "$@" > argv"#);
        let mut launch = Launch::spawn(&directory, command, PRIVATE_URL).unwrap();
        let (handoff, expires) = launch.handoff.as_ref().unwrap();
        let path = handoff.path().to_path_buf();
        let expires = *expires;
        assert!(launch.child.as_mut().unwrap().wait().unwrap().success());
        let argv = fs::read_to_string(folder.root.join("argv")).unwrap();
        assert_eq!(argv.lines().count(), 1);
        assert!(argv.starts_with("file:///"));
        assert!(argv.contains("/path%20with%20%23%20and%20%25/milo-web-"));
        assert!(!argv.contains("0123456789abcdef"));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert!(fs::read_to_string(&path).unwrap().contains(PRIVATE_URL));

        assert_eq!(launch.poll(expires - Duration::from_secs(1)), Some(expires));
        assert!(path.exists(), "the browser can read the file after the opener returns");
        assert_eq!(launch.poll(expires), None);
        assert!(!path.exists());
    }

    #[test]
    fn a_slow_browser_can_still_read_the_handoff() {
        let folder = Fixture::folder();
        let command = shell(&folder, r#"sleep 1; cat "${1#file://}" > page"#);
        let mut launch = Launch::spawn(&folder.root, command, PRIVATE_URL).unwrap();
        let (handoff, expires) = launch.handoff.as_ref().unwrap();
        let path = handoff.path().to_path_buf();
        let started = *expires - LIFETIME;

        assert!(launch.poll(started + Duration::from_secs(16)).is_some(), "a cold start must outlast 15 seconds");
        assert!(path.exists());
        assert!(launch.child.as_mut().unwrap().wait().unwrap().success());
        assert!(fs::read_to_string(folder.root.join("page")).unwrap().contains(PRIVATE_URL));

        assert_eq!(
            launch.poll(started + Duration::from_secs(60)),
            Some(*launch.handoff.as_ref().map(|(_, e)| e).unwrap())
        );
        assert!(path.exists());
        launch.connected();
        assert!(!path.exists(), "authentication removes the file at once");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn app_runtime_directory_is_made_owner_only_and_never_trusted_loosely() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let folder = Fixture::folder();
        let user = fs::metadata(&folder.root).unwrap().uid();
        let parent = folder.root.join("run");
        fs::create_dir(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();

        let made = owner_only_dir(&parent, "snap.firefox", user).unwrap();
        assert_eq!(fs::metadata(&made).unwrap().mode() & 0o777, 0o700);
        assert_eq!(owner_only_dir(&parent, "snap.firefox", user), Some(made));
        assert_eq!(owner_only_dir(&parent, "snap.firefox", user + 1), None, "another owner's directory is not ours");

        fs::create_dir(parent.join("open")).unwrap();
        fs::set_permissions(parent.join("open"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(owner_only_dir(&parent, "open", user), None);

        symlink(&folder.root, parent.join("link")).unwrap();
        assert_eq!(owner_only_dir(&parent, "link", user), None);

        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(owner_only_dir(&parent, "later", user), None, "a shared parent is refused");
        assert!(!parent.join("later").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_confirmed_firefox_snap_default_gets_the_snap_directory() {
        let entry = "[Desktop Entry]\nExec=/snap/bin/firefox %u\n";
        let snap = b"firefox_firefox.desktop\n";
        assert!(is_firefox_snap_default(None, snap, entry));
        assert!(!is_firefox_snap_default(Some("firefox".as_ref()), snap, entry), "an explicit BROWSER wins");
        assert!(!is_firefox_snap_default(None, b"firefox.desktop\n", entry), "a deb or portable Firefox");
        assert!(!is_firefox_snap_default(None, b"debian-sensible-browser.desktop\n", entry), "an alias is ambiguous");
        assert!(!is_firefox_snap_default(None, b"", entry), "no answer");
        assert!(!is_firefox_snap_default(None, snap, ""), "no Snap entry installed");
        assert!(!is_firefox_snap_default(None, snap, "Exec=/opt/firefox/firefox %u\n"));
    }

    #[test]
    fn the_opener_does_not_share_the_terminal_process_group() {
        let folder = Fixture::folder();
        let command = shell(&folder, "ps -o pgid= -p $$ > pgid");
        let mut launch = Launch::spawn(&folder.root, command, PRIVATE_URL).unwrap();
        assert!(launch.child.as_mut().unwrap().wait().unwrap().success());
        let own = String::from_utf8(
            Command::new("ps").args(["-o", "pgid=", "-p", &std::process::id().to_string()]).output().unwrap().stdout,
        )
        .unwrap();
        let opener = fs::read_to_string(folder.root.join("pgid")).unwrap();
        assert_ne!(opener.trim(), own.trim(), "Ctrl-C would also stop the browser");
    }

    #[test]
    fn deletes_handoff_on_connection_failure_and_shutdown() {
        let folder = Fixture::folder();
        for cleanup in ["connection", "failure", "shutdown"] {
            let mut launch = Launch::spawn(&folder.root, shell(&folder, "exit 1"), PRIVATE_URL).unwrap();
            let path = launch.handoff.as_ref().unwrap().0.path().to_path_buf();
            assert!(!launch.child.as_mut().unwrap().wait().unwrap().success());
            match cleanup {
                "connection" => launch.connected(),
                "failure" => assert_eq!(launch.poll(Instant::now()), None),
                "shutdown" => drop(launch),
                _ => unreachable!(),
            }
            assert!(!path.exists(), "leftover handoff after {cleanup}");
        }
        let missing = Command::new(folder.root.join("not-an-opener"));
        assert_eq!(Launch::spawn(&folder.root, missing, PRIVATE_URL).err().unwrap().kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_dir(&folder.root).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "requires MILO_TEST_CHROMIUM pointing to a headless Chromium executable"]
    fn headless_browser_authenticates_through_the_handoff() {
        use crate::setup::web::Editor;
        use crate::web::{http::Access, serve};
        use std::net::{Ipv4Addr, TcpListener};
        use std::thread;

        let folder = Fixture::folder();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let origin = format!("http://{host}");
        let token = super::super::random_token().unwrap();
        let bearer = format!("Bearer {token}");
        let url = format!("{origin}/#{token}");
        let access = Access { host: &host, origin: &origin, bearer: &bearer };
        let editor = Editor::test_outside(&folder);
        let (wake, writer) = io::pipe().unwrap();

        let mut chrome = Command::new(std::env::var_os("MILO_TEST_CHROMIUM").expect("set MILO_TEST_CHROMIUM"));
        let mut profile = std::ffi::OsString::from("--user-data-dir=");
        profile.push(folder.root.join("chromium-profile"));
        chrome.args(["--headless", "--no-first-run", "--no-default-browser-check", "--disable-background-networking"]);
        chrome.arg(profile);
        let mut launch = Launch::spawn(&folder.root, chrome, &url).unwrap();
        let path = launch.handoff.as_ref().unwrap().0.path().to_path_buf();
        // Take the child so failure cannot look like authentication by clearing the handoff.
        let mut chrome = launch.child.take().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let watcher = thread::spawn(move || {
            let connected = loop {
                if Instant::now() >= deadline || chrome.try_wait().unwrap().is_some() {
                    break false;
                }
                if !path.exists() {
                    break true;
                }
                thread::sleep(Duration::from_millis(25));
            };
            let _ = chrome.kill();
            chrome.wait().unwrap();
            drop(writer);
            connected
        });
        serve(listener, &wake, &access, editor, Some(launch)).unwrap();
        assert!(watcher.join().unwrap(), "Chromium did not authenticate before the handoff expired");
    }
}
