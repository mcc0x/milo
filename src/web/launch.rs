//! Hands the session URL to the browser without putting its bearer in process arguments.
//!
//! Usually the browser is given a private page that redirects to the session URL. A Snap or
//! Flatpak browser cannot read that page, so it is given a one-time loopback link instead: the
//! link's code may show in process listings, but only this user's first request can exchange it,
//! and only while it lasts.

use std::fmt::{self, Write as _};
use std::fs;
use std::io::{self, Write as _};
use std::net::SocketAddr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::http::{HANDOFF_PATH, Nonce};
use crate::fs_ops::Temp;

// A cold browser on a slow machine can take far longer than a few seconds to read the file.
// The file is deleted as soon as the browser authenticates, so this only bounds an unused one.
const LIFETIME: Duration = Duration::from_secs(120);
const CHILD_CHECK: Duration = Duration::from_millis(100);
#[cfg(target_os = "linux")]
const QUERY_LIMIT: Duration = Duration::from_secs(2);
#[cfg(target_os = "linux")]
const ENTRY_LIMIT: u64 = 64 * 1024;

pub(super) struct Launch {
    child: Option<Child>,
    handoff: Option<(Handoff, Instant)>,
    confined: Option<Confinement>,
}

enum Handoff {
    /// An owner-only page that redirects to the session URL, removed when dropped.
    Page { _file: Temp },
    /// A code the browser's first loopback request exchanges for `location`, the session URL.
    Link { nonce: Nonce, location: String },
}

/// How the default browser is sandboxed, when it cannot read a page Milo writes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) enum Confinement {
    Snap,
    Flatpak,
}

impl fmt::Display for Confinement {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Snap => "Snap",
            Self::Flatpak => "Flatpak",
        })
    }
}

impl Launch {
    /// `served_here` is true when this process answers the URL's loopback address itself, so it
    /// can exchange a one-time link. A forwarded editor cannot, and a confined browser is then
    /// left to the printed link.
    pub(super) fn start(url: &str, served_here: bool) -> io::Result<Self> {
        #[cfg(target_os = "macos")]
        let program = "/usr/bin/open";
        #[cfg(not(target_os = "macos"))]
        let program = "xdg-open";

        #[cfg(target_os = "linux")]
        if std::env::var_os("BROWSER").is_none()
            && let Some(html) = gio_default("text/html")
        {
            if let Some((root, command)) = snap_firefox_route(&html) {
                return Self::spawn(&root, command, url);
            }
            if let Some(confined) = confined_default(&html) {
                if !served_here {
                    return Err(io::Error::other(format!(
                        "your default browser is a {confined} app, which can't read Milo's private page"
                    )));
                }
                // GIO opens it with the desktop's handler for web links. Any browser that can
                // reach this computer's loopback can follow it, confined or not.
                let mut command = Command::new("gio");
                command.arg("open");
                return Self::link(command, url, confined);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = served_here;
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
        Ok(Self { child: Some(child), handoff: Some((Handoff::Page { _file: handoff }, expires)), confined: None })
    }

    /// Opens `origin/open/CODE` with `command`, for a browser that cannot read the private page.
    /// Only the code, never the session token, is in the opener's arguments.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(super) fn link(mut command: Command, url: &str, confined: Confinement) -> io::Result<Self> {
        let (origin, _) = url.split_once("/#").ok_or_else(|| io::Error::other("the editor URL has no session"))?;
        let code = super::random_token()?;
        let nonce = Nonce::try_from(code.as_bytes()).map_err(|_| io::Error::other("unexpected code length"))?;
        let expires = Instant::now() + LIFETIME;
        let child = command
            .arg(format!("{origin}{HANDOFF_PATH}{code}"))
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let link = Handoff::Link { nonce, location: url.to_owned() };
        Ok(Self { child: Some(child), handoff: Some((link, expires)), confined: Some(confined) })
    }

    /// The sandbox that made Milo open a one-time link instead of its private page.
    pub(super) fn confined(&self) -> Option<Confinement> {
        self.confined
    }

    /// The session URL for the one-time link, given once: for the code Milo opened, before it
    /// expires, and only over a loopback connection that `peer`'s owner, this user, made to
    /// `server`. Any other request leaves the link for the browser.
    pub(super) fn redeem(
        &mut self,
        nonce: &Nonce,
        peer: SocketAddr,
        server: SocketAddr,
        now: Instant,
    ) -> Option<String> {
        let Some((Handoff::Link { nonce: expected, .. }, expires)) = &self.handoff else { return None };
        let same = expected.iter().zip(nonce).fold(0, |difference, (a, b)| difference | (a ^ b)) == 0;
        if *expires <= now || !same || !peer_is_this_user(peer, server) {
            return None;
        }
        match self.handoff.take() {
            Some((Handoff::Link { location, .. }, _)) => Some(location),
            _ => None,
        }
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
///
/// Returns that directory and the opener to use, but only when GIO reports the Firefox snap as
/// the default for the HTML page and nothing in the way of `gio open` choosing it: the same
/// `gio` then both selects and launches the handler, so the page is never staged for a browser
/// it will not reach. A `BROWSER` override, a user copy of the entry, a `file:` scheme
/// association, an unreadable answer or a missing `gio` keep the ordinary `xdg-open` and `/tmp`
/// handoff. The directory is a real owner-only one under our own owner-only runtime directory,
/// on a per-user tmpfs and never in the home.
#[cfg(target_os = "linux")]
fn snap_firefox_route(html: &[u8]) -> Option<(PathBuf, Command)> {
    let file_scheme = gio_default("x-scheme-handler/file")?;
    let desktop = fs::read_to_string("/var/lib/snapd/desktop/applications/firefox_firefox.desktop").unwrap_or_default();
    let shadowed = fs::symlink_metadata(data_home()?.join("applications/firefox_firefox.desktop")).is_ok();
    let browser = std::env::var_os("BROWSER");
    if !is_firefox_snap_default(browser.as_deref(), html, &file_scheme, &desktop, shadowed) {
        return None;
    }
    // SAFETY: `geteuid` takes no arguments and only reads this process's user ID.
    let user = unsafe { libc::geteuid() };
    let root = owner_only_dir(Path::new(&format!("/run/user/{user}")), "snap.firefox", user)?;
    let mut command = Command::new("gio");
    command.arg("open");
    Some((root, command))
}

#[cfg(target_os = "linux")]
fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
}

/// Whether the desktop entry GIO names as the default for HTML, the handler of Milo's page,
/// launches a Snap or Flatpak app. The entry is the first `applications/ID` in the user's data
/// folder and then `XDG_DATA_DIRS`, the order GIO looks in. An entry Milo cannot find or read,
/// or one that starts anything else, keeps the ordinary handoff.
#[cfg(target_os = "linux")]
fn confined_default(html_default: &[u8]) -> Option<Confinement> {
    let dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    entry_confinement(
        parse_gio_default(html_default)??,
        std::iter::once(data_home()?).chain(std::env::split_paths(&dirs)),
    )
}

/// The confinement of the first readable `applications/ID` entry under `data_dirs`.
#[cfg(target_os = "linux")]
fn entry_confinement(id: &str, data_dirs: impl IntoIterator<Item = PathBuf>) -> Option<Confinement> {
    if !id.ends_with(".desktop") || id.starts_with('.') || id.contains('/') {
        return None;
    }
    data_dirs.into_iter().find_map(|dir| {
        let path = dir.join("applications").join(id);
        let file = fs::File::open(&path).ok().filter(|file| file.metadata().is_ok_and(|meta| meta.is_file()))?;
        let mut entry = String::new();
        io::Read::read_to_string(&mut io::Read::take(file, ENTRY_LIMIT), &mut entry).ok()?;
        Some(confinement(&path, &entry))
    })?
}

/// How the app a desktop entry launches is confined: by the keys snapd and Flatpak add to the
/// entries they export, by `Exec` (`/snap/bin/NAME`, `snap run`, or `flatpak run`, optionally
/// behind `env NAME=value`), or by the folder those tools export entries to.
#[cfg(target_os = "linux")]
fn confinement(path: &Path, entry: &str) -> Option<Confinement> {
    let mut group = "";
    let (mut snap_key, mut flatpak_key, mut exec) = (false, false, None);
    for line in entry.lines().map(str::trim) {
        if line.starts_with('[') {
            group = line;
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| group == "[Desktop Entry]") else { continue };
        match key.trim_end() {
            "X-SnapInstanceName" => snap_key = true,
            "X-Flatpak" => flatpak_key = true,
            "Exec" => exec = exec.or(Some(value.trim())),
            _ => {}
        }
    }
    let mut words = exec.unwrap_or("").split_whitespace().skip_while(|word| *word == "env" || word.contains('='));
    let program = words.next().unwrap_or("");
    let runs = |tool: &str| program.rsplit('/').next() == Some(tool) && words.clone().next() == Some("run");
    if flatpak_key || runs("flatpak") || path.to_string_lossy().contains("/flatpak/exports/share/applications/") {
        Some(Confinement::Flatpak)
    } else if snap_key
        || program.starts_with("/snap/bin/")
        || runs("snap")
        || path.starts_with("/var/lib/snapd/desktop/")
    {
        Some(Confinement::Snap)
    } else {
        None
    }
}

/// Whether the loopback connection from `peer` to `server` belongs to this user. The kernel's
/// table of IPv4 sockets records each one's owner, so a browser of another account that read the
/// link from a process listing cannot use it.
#[cfg(target_os = "linux")]
fn peer_is_this_user(peer: SocketAddr, server: SocketAddr) -> bool {
    let (SocketAddr::V4(peer), SocketAddr::V4(server)) = (peer, server) else { return false };
    let Ok(table) = fs::read_to_string("/proc/net/tcp") else { return false };
    // SAFETY: `geteuid` takes no arguments and only reads this process's user ID.
    let user = unsafe { libc::geteuid() };
    tcp_owner(&table, peer, server) == Some(user)
}

#[cfg(not(target_os = "linux"))]
fn peer_is_this_user(_: SocketAddr, _: SocketAddr) -> bool {
    false
}

/// The owner of the one established socket from `local` to `remote` in a `/proc/net/tcp` table.
/// Addresses there are the network-order word printed as a native integer, ports in hex.
#[cfg(target_os = "linux")]
fn tcp_owner(table: &str, local: std::net::SocketAddrV4, remote: std::net::SocketAddrV4) -> Option<u32> {
    let endpoint =
        |at: std::net::SocketAddrV4| format!("{:08X}:{:04X}", u32::from_ne_bytes(at.ip().octets()), at.port());
    let (local, remote) = (endpoint(local), endpoint(remote));
    let mut owners = table.lines().skip(1).filter_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let matches = fields.get(1..4) == Some(&[local.as_str(), remote.as_str(), "01"][..]);
        matches.then(|| fields.get(7).and_then(|uid| uid.parse().ok()))
    });
    let owner = owners.next()?;
    if owners.next().is_some() {
        return None;
    }
    owner
}

/// `gio mime TYPE`'s first line, or `None` if it cannot be read within `QUERY_LIMIT`. Home
/// waits on this, so a stuck helper counts as an unknown answer.
#[cfg(target_os = "linux")]
fn gio_default(mime: &str) -> Option<Vec<u8>> {
    let mut query = Command::new("gio")
        .args(["mime", mime])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = query.stdout.take()?;
    // A helper that leaves a background process holding the pipe would block a plain read.
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut answer = Vec::new();
        let _ = io::Read::read_to_end(&mut io::Read::take(&mut stdout, 4096), &mut answer);
        let _ = send.send(answer);
    });
    let answer = receive.recv_timeout(QUERY_LIMIT).ok();
    // The output can arrive a moment before the exit status does.
    let grace = Instant::now() + Duration::from_millis(200);
    let exited = loop {
        match query.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < grace => std::thread::sleep(Duration::from_millis(10)),
            _ => break false,
        }
    };
    if !exited {
        let _ = query.kill();
        let _ = query.wait();
    }
    answer.filter(|_| exited)
}

/// The desktop id in a `gio mime` answer: `Some(Some(id))` for a default, `Some(None)` for
/// none, and `None` for anything unrecognised.
#[cfg(target_os = "linux")]
fn parse_gio_default(answer: &[u8]) -> Option<Option<&str>> {
    let first = std::str::from_utf8(answer).ok()?.lines().next()?;
    if first.starts_with("No default applications") {
        return Some(None);
    }
    first
        .starts_with("Default application for")
        .then(|| first.rsplit_once(": ").map(|(_, id)| id.trim()))
        .flatten()
        .map(Some)
}

/// True only when nothing overrides the desktop's HTML handler, GIO's default for HTML is the
/// Snap store's `firefox_firefox.desktop` (not shadowed by a user copy), no `file:` scheme
/// handler could take the page first, and the entry launches `/snap/bin/firefox`, optionally
/// behind `env NAME=value` as Ubuntu's own entry does.
#[cfg(target_os = "linux")]
fn is_firefox_snap_default(
    browser_override: Option<&std::ffi::OsStr>,
    html_default: &[u8],
    file_scheme_default: &[u8],
    desktop_entry: &str,
    shadowed_by_user: bool,
) -> bool {
    let launches_snap = |line: &str| {
        let Some(command) = line.trim().strip_prefix("Exec=") else { return false };
        let mut words = command.split_whitespace().skip_while(|word| *word == "env" || word.contains('='));
        words.next() == Some("/snap/bin/firefox")
    };
    browser_override.is_none()
        && !shadowed_by_user
        && parse_gio_default(html_default) == Some(Some("firefox_firefox.desktop"))
        && parse_gio_default(file_scheme_default) == Some(None)
        && desktop_entry.lines().any(launches_snap)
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
impl Handoff {
    fn path(&self) -> &Path {
        match self {
            Self::Page { _file } => _file.path(),
            Self::Link { .. } => panic!("a one-time link has no page"),
        }
    }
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
        let snap = &[
            b"Default application for \"text/html\": firefox_firefox.desktop\n".as_slice(),
            b"Registered applications:\n",
        ]
        .concat();
        let none = b"No default applications for \"x-scheme-handler/file\"\n";
        let decide = |browser: Option<&str>, html: &[u8], file: &[u8], entry: &str, shadowed: bool| {
            is_firefox_snap_default(browser.map(std::ffi::OsStr::new), html, file, entry, shadowed)
        };
        assert!(decide(None, snap, none, entry, false));
        assert!(decide(None, snap, none, "Exec=env BAMF_DESKTOP_FILE_HINT=/x/y.desktop /snap/bin/firefox %u", false));
        assert!(!decide(Some("firefox"), snap, none, entry, false), "an explicit BROWSER wins");
        assert!(!decide(None, snap, none, entry, true), "a user copy of the entry may launch anything");
        assert!(
            !decide(None, snap, b"Default application for \"x-scheme-handler/file\": thunar.desktop\n", entry, false),
            "a file: handler may take the page first"
        );
        assert!(
            !decide(None, b"Default application for \"text/html\": firefox.desktop\n", none, entry, false),
            "a deb or portable Firefox"
        );
        assert!(!decide(
            None,
            b"Default application for \"text/html\": debian-sensible-browser.desktop\n",
            none,
            entry,
            false
        ));
        assert!(!decide(None, b"", none, entry, false), "no answer");
        assert!(!decide(None, b"No default applications for \"text/html\"\n", none, entry, false));
        assert!(!decide(None, snap, b"", entry, false), "no answer about file:");
        assert!(!decide(None, snap, none, "", false), "no Snap entry installed");
        assert!(!decide(None, snap, none, "Exec=/opt/firefox/firefox %u\n", false));
        assert!(!decide(None, snap, none, "Exec=env /opt/x /snap/bin/firefox %u\n", false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn snap_and_flatpak_browsers_are_told_apart_from_ordinary_ones() {
        let anywhere = Path::new("/usr/share/applications/browser.desktop");
        let kind = |entry: &str| confinement(anywhere, entry);
        let flatpak = "[Desktop Entry]\nName=Firefox\nExec=/usr/bin/flatpak run --branch=stable --arch=x86_64 \
            --command=firefox --file-forwarding org.mozilla.firefox @@u %u @@\nX-Flatpak=org.mozilla.firefox\n";
        assert_eq!(kind(flatpak), Some(Confinement::Flatpak));
        assert_eq!(kind("[Desktop Entry]\nExec=flatpak run com.brave.Browser %U\n"), Some(Confinement::Flatpak));
        assert_eq!(
            kind("[Desktop Entry]\nX-Flatpak = org.chromium.Chromium\nExec=chromium\n"),
            Some(Confinement::Flatpak)
        );
        let chromium = "[Desktop Entry]\nX-SnapInstanceName=chromium\nExec=env \
            BAMF_DESKTOP_FILE_HINT=/var/lib/snapd/desktop/applications/chromium_chromium.desktop /snap/bin/chromium %U\n";
        assert_eq!(kind(chromium), Some(Confinement::Snap));
        assert_eq!(kind("[Desktop Entry]\nExec=/snap/bin/brave %U\n"), Some(Confinement::Snap));
        assert_eq!(kind("[Desktop Entry]\nExec=/usr/bin/snap run firefox %u\n"), Some(Confinement::Snap));
        assert_eq!(kind("[Desktop Entry]\nX-SnapInstanceName=opera\nExec=opera %U\n"), Some(Confinement::Snap));

        assert_eq!(kind("[Desktop Entry]\nExec=/usr/lib/firefox/firefox %u\n"), None, "a deb Firefox");
        assert_eq!(kind("[Desktop Entry]\nExec=google-chrome-stable %U\n"), None);
        assert_eq!(kind("[Desktop Entry]\nExec=/usr/bin/flatpak-helper %u\n"), None);
        assert_eq!(kind("[Desktop Entry]\nExec=flatpak --version\n"), None);
        assert_eq!(kind("[Desktop Entry]\nExec=/opt/snap/bin/browser %u\n"), None);
        assert_eq!(
            kind("[Desktop Entry]\nExec=env /usr/bin/browser /snap/bin/x\n"),
            None,
            "a Snap path as an argument"
        );
        assert_eq!(kind("[Desktop Entry]\nExec=env A=1 /usr/bin/browser --x=/snap/bin/y\n"), None);
        let action = "[Desktop Entry]\nExec=/usr/bin/browser %u\n\n[Desktop Action other]\n\
            Exec=flatpak run org.example.Other\nX-Flatpak=org.example.Other\nX-SnapInstanceName=other\n";
        assert_eq!(kind(action), None, "only the main group says what the entry launches");
        assert_eq!(kind(""), None);

        let ordinary = "[Desktop Entry]\nExec=browser %u\n";
        let exported = Path::new("/var/lib/flatpak/exports/share/applications/org.example.Browser.desktop");
        assert_eq!(confinement(exported, ordinary), Some(Confinement::Flatpak));
        let user_exported = Path::new("/home/a/.local/share/flatpak/exports/share/applications/b.desktop");
        assert_eq!(confinement(user_exported, ordinary), Some(Confinement::Flatpak));
        let snapd = Path::new("/var/lib/snapd/desktop/applications/b_b.desktop");
        assert_eq!(confinement(snapd, ordinary), Some(Confinement::Snap));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_default_entry_is_the_first_one_found_as_gio_searches() {
        let folder = Fixture::folder();
        let dir = |name: &str| {
            let dir = folder.root.join(name);
            fs::create_dir_all(dir.join("applications")).unwrap();
            dir
        };
        let (user, flatpak, system) = (dir("home"), dir("flatpak/exports/share"), dir("usr"));
        let write = |dir: &Path, id: &str, entry: &str| fs::write(dir.join("applications").join(id), entry).unwrap();
        write(
            &flatpak,
            "org.mozilla.firefox.desktop",
            "[Desktop Entry]\nExec=/usr/bin/flatpak run org.mozilla.firefox %u\n",
        );
        write(&system, "org.mozilla.firefox.desktop", "[Desktop Entry]\nExec=/usr/bin/firefox %u\n");
        write(&system, "chromium_chromium.desktop", "[Desktop Entry]\nExec=/snap/bin/chromium %U\n");
        let search = |id: &str| entry_confinement(id, [user.clone(), flatpak.clone(), system.clone()]);

        assert_eq!(search("org.mozilla.firefox.desktop"), Some(Confinement::Flatpak));
        assert_eq!(search("chromium_chromium.desktop"), Some(Confinement::Snap));
        assert_eq!(search("missing.desktop"), None);

        write(&user, "chromium_chromium.desktop", "[Desktop Entry]\nExec=/usr/local/bin/chromium %U\n");
        assert_eq!(search("chromium_chromium.desktop"), None, "the user's own entry comes first");
        fs::create_dir(user.join("applications/org.mozilla.firefox.desktop")).unwrap();
        assert_eq!(search("org.mozilla.firefox.desktop"), Some(Confinement::Flatpak), "a folder is not an entry");

        for unsafe_id in ["../usr/applications/chromium_chromium.desktop", ".hidden.desktop", "chromium_chromium"] {
            assert_eq!(search(unsafe_id), None, "{unsafe_id}");
        }
    }

    #[cfg(all(target_os = "linux", target_endian = "little"))]
    #[test]
    fn a_connection_owner_is_read_from_the_one_established_socket() {
        use std::net::{Ipv4Addr, SocketAddrV4};

        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:17DE 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 11 1 0 100 0 0 10 0
   1: 0100007F:A1B2 0100007F:17DE 01 00000000:00000000 00:00000000 00000000  1000        0 12 1 0 20 4 30 10 -1
   2: 0100007F:17DE 0100007F:A1B2 01 00000000:00000000 00:00000000 00000000  1000        0 13 1 0 20 4 30 10 -1
   3: 0100007F:C3D4 0100007F:17DE 01 00000000:00000000 00:00000000 00000000  1001        0 14 1 0 20 4 30 10 -1
   4: 0100007F:E5F6 0100007F:17DE 06 00000000:00000000 03:00000000 00000000     0        0 0 3 0
   5: 0100007F:0102 0100007F:17DE 01 00000000:00000000 00:00000000 00000000  1000        0 15 1 0 20 4 30 10 -1
   6: 0100007F:0102 0100007F:17DE 01 00000000:00000000 00:00000000 00000000  1001        0 16 1 0 20 4 30 10 -1
   7: 0100007F:0304 0100007F:17DE 01 00000000:00000000 00:00000000 00000000  x        0 17 1 0 20 4 30 10 -1
";
        let server = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 6110);
        let peer = |port| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
        assert_eq!(tcp_owner(table, peer(0xA1B2), server), Some(1000));
        assert_eq!(tcp_owner(table, peer(0xC3D4), server), Some(1001), "another account's browser");
        assert_eq!(tcp_owner(table, peer(0xE5F6), server), None, "a closed socket has no owner");
        assert_eq!(tcp_owner(table, peer(0x0102), server), None, "an ambiguous answer");
        assert_eq!(tcp_owner(table, peer(0x0304), server), None, "an unreadable owner");
        assert_eq!(tcp_owner(table, peer(0x0506), server), None, "no such connection");
        assert_eq!(tcp_owner(table, server, peer(0xA1B2)), Some(1000), "the server's own end, asked the other way");
        assert_eq!(tcp_owner(table, peer(0xA1B2), SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 6110)), None);
    }

    #[test]
    fn a_confined_browser_is_given_a_one_time_link_and_never_the_token() {
        use std::net::{Ipv4Addr, TcpListener, TcpStream};

        let folder = Fixture::folder();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let server = listener.local_addr().unwrap();
        let url = format!("http://{server}/#0123456789abcdef");
        let opener = shell(&folder, r#"printf '%s\n' "$@" > argv"#);
        let mut launch = Launch::link(opener, &url, Confinement::Flatpak).unwrap();
        assert_eq!(launch.confined(), Some(Confinement::Flatpak));
        let expires = launch.handoff.as_ref().unwrap().1;
        assert!(launch.child.as_mut().unwrap().wait().unwrap().success());
        assert_eq!(fs::read_dir(&folder.root).unwrap().count(), 1, "no page is written for a confined browser");

        let argv = fs::read_to_string(folder.root.join("argv")).unwrap();
        assert_eq!(argv.lines().count(), 1);
        assert!(!argv.contains("0123456789abcdef"), "the session token stays out of the opener's arguments");
        let code = argv.trim_end().strip_prefix(&format!("http://{server}/open/")).unwrap();
        let nonce = Nonce::try_from(code.as_bytes()).unwrap();
        assert!(code.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));

        let _browser = TcpStream::connect(server).unwrap();
        let (_accepted, peer) = listener.accept().unwrap();
        let now = expires - LIFETIME;
        assert_eq!(launch.redeem(&[b'0'; 64], peer, server, now), None, "another code");
        assert_eq!(launch.redeem(&nonce, peer, server, expires), None, "an expired link");
        let unknown = (Ipv4Addr::LOCALHOST, 1).into();
        assert_eq!(launch.redeem(&nonce, unknown, server, now), None, "a connection with no known owner");
        if cfg!(target_os = "linux") {
            assert_eq!(launch.redeem(&nonce, peer, server, now), Some(url.clone()));
            assert_eq!(launch.redeem(&nonce, peer, server, now), None, "the link works once");
            assert_eq!(launch.poll(now), None, "nothing is left to hand over");
        } else {
            assert_eq!(launch.redeem(&nonce, peer, server, now), None, "only Linux can name a connection's owner");
        }

        let mut connected = Launch::link(shell(&folder, "exit 0"), &url, Confinement::Snap).unwrap();
        connected.connected();
        assert_eq!(connected.redeem(&nonce, peer, server, now), None, "the printed link was used first");
        assert!(Launch::link(shell(&folder, "exit 0"), "http://127.0.0.1:1/", Confinement::Snap).is_err());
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
