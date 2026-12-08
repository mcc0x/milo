//! Turns the files a pane names into links that Rex opens (OSC 8).
//!
//! Rex for Mac opens a `file://` link on ⌘-click and previews it with Quick
//! Look. A link is drawn only where Milo's own Open would act: for a file that
//! passes the same checks, in a pane that a Rex app on this Mac alone shows.
//! Each link names this computer's host, never a loopback name.
//!
//! A file name comes from the checkout and may hold anything. Every byte of
//! the path and the host outside a small safe set is percent-encoded, so no
//! control character and no end of the link's sequence can reach the terminal
//! through it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::screen::Screen;

/// More links than this, and the table is begun again with the next frame.
const KEPT: usize = 2048;
/// How long an answer about the viewer holds before it is asked again.
const RECHECK: Duration = Duration::from_secs(10);
/// How old an answer about the viewer may be and still be used. A pane that
/// keeps drawing links has a newer one by then; one that stopped asks again.
const STALE: Duration = Duration::from_secs(12);
/// How often a running check of the viewer is looked at.
const POLL: Duration = Duration::from_millis(50);
/// Files checked in one frame. The rest wait for the next frame, drawn at once.
const CHECKS_PER_FRAME: usize = 24;

/// The links of the frames drawn so far, each with a number that stays the
/// same from frame to frame, so a cell compares with the last frame's by number.
pub(crate) struct Links {
    /// This computer's host name, percent-encoded.
    host: String,
    /// The link numbered `n` is `urls[n - 1]`; 0 is no link.
    urls: Vec<String>,
    numbers: HashMap<String, u32>,
    viewer: Viewer,
    /// Files this frame may still check.
    checks_left: usize,
    /// A file went unchecked this frame for want of room.
    deferred: bool,
}

impl Links {
    /// Links for this terminal, or `None` where they are not drawn: outside a
    /// Rex pane, away from a Mac, or when this computer's name cannot be told.
    pub(crate) fn for_terminal() -> Option<Self> {
        if !cfg!(target_os = "macos") || crate::term::host() != crate::term::Host::Rex || !crate::rex::inside() {
            return None;
        }
        let mut links = Self::for_host(&host_name()?)?;
        links.viewer = Viewer::Checked(Check::default());
        Some(links)
    }

    /// Links naming `host`, drawn whatever shows the pane. `None` for a name
    /// that any computer could take for itself.
    pub(crate) fn for_host(host: &[u8]) -> Option<Self> {
        if host.is_empty() || loopback(host) {
            return None;
        }
        let mut encoded = String::new();
        encode(host, &mut encoded);
        Some(Self {
            host: encoded,
            urls: Vec::new(),
            numbers: HashMap::new(),
            viewer: Viewer::Trusted,
            checks_left: CHECKS_PER_FRAME,
            deferred: false,
        })
    }

    /// The number of the link to `path`, an absolute path on this computer,
    /// or `None` for a path no link is made for.
    pub(crate) fn number(&mut self, path: &Path) -> Option<u32> {
        let url = file_url(&self.host, path)?;
        if let Some(&number) = self.numbers.get(&url) {
            return Some(number);
        }
        self.urls.push(url.clone());
        let number = u32::try_from(self.urls.len()).ok()?;
        self.numbers.insert(url, number);
        Some(number)
    }

    /// The address of link `number`; `None` for 0.
    pub(crate) fn url(&self, number: u32) -> Option<&str> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        self.urls.get(index).map(String::as_str)
    }

    /// Whether the table has grown enough to be begun again. Every number
    /// given out before then stops meaning anything.
    pub(crate) fn full(&self) -> bool {
        self.urls.len() >= KEPT
    }

    pub(crate) fn forget(&mut self) {
        self.urls.clear();
        self.numbers.clear();
    }

    /// Begins a frame: a few more files may be checked.
    pub(crate) fn start_frame(&mut self) {
        self.checks_left = CHECKS_PER_FRAME;
        self.deferred = false;
        if let Viewer::Checked(check) = &mut self.viewer {
            check.asked_before = std::mem::take(&mut check.asked);
            check.changed = false;
        }
    }

    /// Whether files in `root` may be links now. The first time, and after a
    /// change of project, the answer is no until the check in the background ends.
    pub(crate) fn allowed_in(&mut self, root: &Path) -> bool {
        match &mut self.viewer {
            Viewer::Trusted => true,
            Viewer::Checked(check) => check.local(root),
        }
    }

    /// Takes one of this frame's file checks, or notes that one had to wait.
    pub(crate) fn take_check(&mut self) -> bool {
        let Some(left) = self.checks_left.checked_sub(1) else {
            self.deferred = true;
            return false;
        };
        self.checks_left = left;
        true
    }

    /// When the links on screen may next be wrong: a file waits to be checked,
    /// or an answer about the viewer has come or is due again.
    pub(crate) fn due(&mut self, now: Instant) -> Option<Instant> {
        if self.deferred {
            return Some(now);
        }
        let Viewer::Checked(check) = &mut self.viewer else { return None };
        check.due(now)
    }
}

/// Who may follow the links.
enum Viewer {
    /// Whatever shows the pane, as in a test.
    Trusted,
    /// Only a Rex app on this computer, alone, as Open requires.
    Checked(Check),
}

/// The last answer about the viewer, for one project, and the check under way.
#[derive(Default)]
struct Check {
    answer: Option<Answer>,
    running: Option<(PathBuf, Receiver<bool>)>,
    /// Links were asked for this frame, and the frame before.
    asked: bool,
    asked_before: bool,
    /// An answer changed what may be a link since the last frame.
    changed: bool,
}

struct Answer {
    root: PathBuf,
    local: bool,
    at: Instant,
}

impl Check {
    fn local(&mut self, root: &Path) -> bool {
        self.asked = true;
        if let Some(answer) = self.answer.as_ref().filter(|answer| answer.root == root && answer.at.elapsed() < STALE) {
            return answer.local;
        }
        if self.running.is_none() {
            self.start(root);
        }
        false
    }

    fn start(&mut self, root: &Path) {
        let (send, answer) = mpsc::sync_channel(1);
        let asked = root.to_owned();
        let spawned = std::thread::Builder::new().name("milo-link-viewer".into()).spawn(move || {
            let _ = send.send(crate::native::viewer_is_local(&asked));
        });
        if spawned.is_ok() {
            self.running = Some((root.to_owned(), answer));
        } else {
            self.answer = Some(Answer { root: root.to_owned(), local: false, at: Instant::now() });
        }
    }

    fn due(&mut self, now: Instant) -> Option<Instant> {
        if let Some((_, answer)) = &self.running {
            let local = match answer.try_recv() {
                Err(TryRecvError::Empty) => return Some(now + POLL),
                Ok(local) => local,
                Err(TryRecvError::Disconnected) => false,
            };
            let (root, _) = self.running.take()?;
            self.changed |= self.answer.as_ref().is_none_or(|answer| answer.root != root || answer.local != local);
            self.answer = Some(Answer { root, local, at: now });
        }
        if self.changed {
            return Some(now);
        }
        // Only a pane that draws links asks again, and for its own project.
        let answer = self.answer.as_ref().filter(|_| self.asked || self.asked_before)?;
        let again = answer.at + RECHECK;
        if again > now {
            return Some(again);
        }
        let root = answer.root.clone();
        self.start(&root);
        Some(now + POLL)
    }
}

/// The files of a pane that may be named as links: those Open would hand to
/// the opener. Each answer holds until the pane next looks for changes, and
/// only the files drawn are asked about.
#[derive(Default)]
pub(crate) struct Openable {
    checked: RefCell<Checked>,
}

#[derive(Default)]
struct Checked {
    /// The project the answers are for, with the identity of its folder.
    root: Option<(PathBuf, Option<(u64, u64)>)>,
    answers: HashMap<PathBuf, bool>,
}

impl Openable {
    /// Drops every answer, so that each file is checked again before it is a link.
    /// The identity of the project folder is kept: it is taken when the pane
    /// first draws links there, and a folder put in its place gets none.
    pub(crate) fn forget(&self) {
        self.checked.borrow_mut().answers.clear();
    }

    /// Makes the `w` columns from `x` a link to the file at `relative` in
    /// `root`, if the screen draws links there and Open would open the file.
    pub(crate) fn link(&self, s: &mut Screen, x: usize, y: usize, w: usize, root: &Path, relative: &Path) {
        if w == 0 || !s.links_allowed_in(root) {
            return;
        }
        let mut checked = self.checked.borrow_mut();
        if checked.root.as_ref().is_none_or(|(known, _)| known != root) {
            *checked = Checked { root: Some((root.to_owned(), crate::native::identity(root))), ..Checked::default() };
        }
        let identity = checked.root.as_ref().and_then(|(_, identity)| *identity);
        let openable = match checked.answers.get(relative) {
            Some(&openable) => openable,
            None if s.take_link_check() => {
                let openable = crate::native::openable(root, identity, relative);
                checked.answers.insert(relative.to_owned(), openable);
                openable
            }
            None => return,
        };
        if openable {
            s.link_file(x, y, w, &root.join(relative));
        }
    }
}

/// Whether `host` is a name every computer gives itself, which a viewer would
/// take for its own: `localhost` and its kin, or a loopback or unspecified address.
fn loopback(host: &[u8]) -> bool {
    let Ok(host) = std::str::from_utf8(host) else { return false };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(address) = bare.parse::<std::net::IpAddr>() {
        return address.is_loopback() || address.is_unspecified();
    }
    host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.starts_with("localhost.")
        || host.starts_with("localhost6")
        || host.starts_with("localhost4")
        || matches!(host.as_str(), "ip6-localhost" | "ip6-loopback" | "loopback")
}

/// Writes the sequence that makes the text after it a link to `url`, or with
/// `None` ends the link.
pub(crate) fn sequence(url: Option<&str>, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b]8;;");
    if let Some(url) = url {
        out.extend_from_slice(url.as_bytes());
    }
    out.extend_from_slice(b"\x1b\\");
}

/// `file://HOST/PATH` for an absolute path, with `host` already encoded.
fn file_url(host: &str, path: &Path) -> Option<String> {
    let mut url = String::with_capacity(8 + host.len() + path.as_os_str().len());
    url.push_str("file://");
    url.push_str(host);
    push_path(path, &mut url)?;
    Some(url)
}

#[cfg(unix)]
fn push_path(path: &Path, url: &mut String) -> Option<()> {
    use std::os::unix::ffi::OsStrExt as _;
    if !path.is_absolute() {
        return None;
    }
    encode(path.as_os_str().as_bytes(), url);
    Some(())
}

/// `C:\Users\me\a b.txt` becomes `/C:/Users/me/a%20b.txt`, as Rex writes a Windows path.
#[cfg(windows)]
fn push_path(path: &Path, url: &mut String) -> Option<()> {
    use std::path::{Component, Prefix};
    let mut parts = path.components();
    let letter = match parts.next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return None,
        },
        _ => return None,
    };
    if !letter.is_ascii_alphabetic() || parts.next()? != Component::RootDir {
        return None;
    }
    url.push('/');
    url.push(char::from(letter.to_ascii_uppercase()));
    url.push(':');
    for part in parts {
        let Component::Normal(name) = part else { return None };
        url.push('/');
        encode(name.to_str()?.as_bytes(), url);
    }
    Some(())
}

/// Percent-encodes every byte but letters, digits, `-._~` and `/`.
fn encode(bytes: &[u8], out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
}

/// This computer's host name as the system gives it.
fn host_name() -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME").ok().map(String::into_bytes)
    }
    #[cfg(unix)]
    {
        let mut buffer = [0u8; 256];
        // SAFETY: The buffer is writable for the length given, and one byte is
        // kept back so that the name always ends in a NUL.
        let failed = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) } != 0;
        let len = buffer.iter().position(|&byte| byte == 0)?;
        (!failed).then(|| buffer[..len].to_vec())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::fixture::Fixture;
    #[cfg(unix)]
    use crate::screen::Style;

    pub(crate) const KEPT: usize = super::KEPT;

    fn link_to(path: &str) -> Option<String> {
        let mut links = Links::for_host(b"studio.local").unwrap();
        let number = links.number(Path::new(path))?;
        links.url(number).map(str::to_owned)
    }

    #[cfg(unix)]
    #[test]
    fn a_file_url_names_this_host_and_encodes_the_path() {
        assert_eq!(link_to("/Users/me/src/main.rs").unwrap(), "file://studio.local/Users/me/src/main.rs");
        assert_eq!(link_to("/w/a b#1?.txt").unwrap(), "file://studio.local/w/a%20b%231%3F.txt");
        assert_eq!(link_to("/w/100%.md").unwrap(), "file://studio.local/w/100%25.md");
        assert_eq!(link_to("/w/réd:2.rs").unwrap(), "file://studio.local/w/r%C3%A9d%3A2.rs");
        assert_eq!(link_to("relative/path.rs"), None, "only an absolute path is a link");
        assert_eq!(
            link_to("/w/;,=&+$!'()*@[]").unwrap(),
            "file://studio.local/w/%3B%2C%3D%26%2B%24%21%27%28%29%2A%40%5B%5D"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_cannot_end_the_link_or_send_a_control() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        let hostile: &[&[u8]] = &[
            b"/w/a\x1b\\b",
            b"/w/a\x07b",
            b"/w/a\x1b]8;;https://example.com\x1b\\",
            b"/w/\xc2\x9c\xc2\x9b[31m",
            b"/w/\x9c\x1b[2J\r\n\t\x7f",
            b"/w/\xff\xfe",
        ];
        let mut links = Links::for_host(b"evil\x1b]host\x07").unwrap();
        for name in hostile {
            let number = links.number(Path::new(OsStr::from_bytes(name))).unwrap();
            let url = links.url(number).unwrap();
            assert!(url.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-._~/%:".contains(&byte)), "{url:?}");
            let mut out = Vec::new();
            sequence(Some(url), &mut out);
            assert_eq!(out.iter().filter(|&&byte| byte == 0x1b).count(), 2, "{out:?}");
            assert!(out.ends_with(b"\x1b\\") && !out.contains(&0x07), "{out:?}");
        }
        assert!(links.url(1).unwrap().starts_with("file://evil%1B%5Dhost%07/w/"));
    }

    #[test]
    fn the_same_file_keeps_its_number() {
        let mut links = Links::for_host(b"studio").unwrap();
        let root = std::env::temp_dir();
        let a = links.number(&root.join("a.rs")).unwrap();
        let b = links.number(&root.join("b.rs")).unwrap();
        assert_ne!(a, b);
        assert_eq!(links.number(&root.join("a.rs")), Some(a));
        assert_eq!(links.url(0), None);
        links.forget();
        assert_eq!(links.url(a), None);
        assert!(Links::for_host(b"").is_none(), "no link without a host to name");
    }

    #[test]
    fn a_name_any_computer_takes_for_itself_is_no_host() {
        for name in [
            "localhost",
            "LocalHost.",
            "localhost.localdomain",
            "milo.localhost",
            "localhost6.localdomain6",
            "ip6-localhost",
            "ip6-loopback",
            "127.0.0.1",
            "127.1.2.3",
            "::1",
            "[::1]",
            "0.0.0.0",
            "::",
        ] {
            assert!(Links::for_host(name.as_bytes()).is_none(), "{name}");
        }
        for name in ["studio", "studio.local", "localhostess", "mac-1.example.com", "192.168.1.20"] {
            assert!(Links::for_host(name.as_bytes()).is_some(), "{name}");
        }
    }

    /// Files Open refuses, beside `notes.md`, which it opens: an executable
    /// `.command`, a link to it, a link to `/etc/passwd`, and a file in a linked folder.
    #[cfg(unix)]
    pub(crate) const REFUSED: [&str; 4] = ["run.command", "link.md", "passwd.md", "linked/inner.md"];

    #[cfg(unix)]
    pub(crate) fn write_refused_and_notes(f: &Fixture) {
        use std::fs::{self, Permissions};
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        f.write("notes.md", "# Notes\n");
        f.write("run.command", "#!/bin/sh\necho ran\n");
        fs::set_permissions(f.root.join("run.command"), Permissions::from_mode(0o755)).unwrap();
        symlink("run.command", f.root.join("link.md")).unwrap();
        symlink("/etc/passwd", f.root.join("passwd.md")).unwrap();
        f.write("real/inner.md", "inside\n");
        symlink("real", f.root.join("linked")).unwrap();
    }

    /// Draws each name on its own row, as a link where `openable` allows it.
    #[cfg(unix)]
    fn draw_names(screen: &mut Screen, openable: &Openable, root: &Path, names: &[&str]) {
        screen.clear();
        for (y, name) in names.iter().enumerate() {
            let used = screen.put(0, y, screen.w, name, Style::PLAIN);
            openable.link(screen, 0, y, used, root, Path::new(name));
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_a_file_that_open_would_open_is_a_link() {
        let f = Fixture::folder();
        write_refused_and_notes(&f);
        let openable = Openable::default();
        let mut screen = Screen::linked(30, 6);
        let names = [REFUSED.as_slice(), &["notes.md"]].concat();
        draw_names(&mut screen, &openable, &f.root, &names);
        for (y, name) in REFUSED.iter().enumerate() {
            assert!((0..30).all(|x| screen.link_at(x, y).is_none()), "{name}");
        }
        let url = screen.link_at(0, 4).expect("an ordinary file is a link");
        assert!(url.starts_with("file://studio/") && url.ends_with("/project/notes.md"), "{url}");

        // An answer holds until the pane looks again, and is then asked afresh.
        std::fs::remove_file(f.root.join("notes.md")).unwrap();
        std::os::unix::fs::symlink("run.command", f.root.join("notes.md")).unwrap();
        draw_names(&mut screen, &openable, &f.root, &names);
        assert!(screen.link_at(0, 4).is_some(), "kept until the pane looks again");
        openable.forget();
        draw_names(&mut screen, &openable, &f.root, &names);
        assert!((0..30).all(|x| screen.link_at(x, 4).is_none()), "now a link to a script");
    }

    #[cfg(unix)]
    #[test]
    fn a_frame_checks_only_a_few_files_and_asks_for_another_frame_for_the_rest() {
        let f = Fixture::folder();
        let names: Vec<String> = (0..CHECKS_PER_FRAME + 6).map(|n| format!("{n:02}.md")).collect();
        for name in &names {
            f.write(name, "text\n");
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let openable = Openable::default();
        let mut screen = Screen::linked(10, names.len());
        let linked = |screen: &Screen| (0..names.len()).filter(|&y| screen.link_at(0, y).is_some()).count();
        draw_names(&mut screen, &openable, &f.root, &names);
        assert_eq!(linked(&screen), CHECKS_PER_FRAME);
        let now = Instant::now();
        assert_eq!(screen.links_due(now), Some(now), "the rest are drawn at once");
        draw_names(&mut screen, &openable, &f.root, &names);
        assert_eq!(linked(&screen), names.len());
        assert_eq!(screen.links_due(now), None, "nothing left to check");
    }

    #[test]
    fn an_old_answer_about_the_viewer_is_not_used() {
        let root = std::env::temp_dir();
        let answer = Some(Answer { root: root.clone(), local: true, at: Instant::now() });
        let mut check = Check { answer, ..Check::default() };
        assert!(check.local(&root), "a fresh answer");
        let Some(old) = Instant::now().checked_sub(STALE + Duration::from_secs(1)) else { return };
        check.answer = Some(Answer { root: root.clone(), local: true, at: old });
        assert!(!check.local(&root), "an answer a pane stopped renewing");
        assert!(check.running.is_some(), "and it is asked again");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_put_in_place_of_the_project_gets_no_links() {
        let f = Fixture::folder();
        let root = f.root.join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("notes.md"), "# Notes\n").unwrap();
        let openable = Openable::default();
        let mut screen = Screen::linked(30, 1);
        draw_names(&mut screen, &openable, &root, &["notes.md"]);
        assert!(screen.link_at(0, 0).is_some(), "the project's own file");
        std::fs::rename(&root, f.root.join("moved")).unwrap();
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("notes.md"), "# Other\n").unwrap();
        openable.forget();
        draw_names(&mut screen, &openable, &root, &["notes.md"]);
        assert!((0..30).all(|x| screen.link_at(x, 0).is_none()), "a file in the folder put in its place");
    }

    /// Away from a Mac, nothing can confirm that this computer shows the pane.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn no_link_is_drawn_until_the_viewer_is_confirmed_to_be_here() {
        let mut links = Links { viewer: Viewer::Checked(Check::default()), ..Links::for_host(b"studio").unwrap() };
        let root = std::env::temp_dir();
        assert!(!links.allowed_in(&root), "not before the check has answered");
        let deadline = Instant::now() + Duration::from_secs(10);
        while matches!(&links.viewer, Viewer::Checked(check) if check.running.is_some()) {
            assert!(Instant::now() < deadline, "the check never answered");
            links.due(Instant::now());
            std::thread::sleep(POLL);
        }
        assert!(!links.allowed_in(&root));
        let Viewer::Checked(check) = &links.viewer else { unreachable!() };
        assert!(check.answer.as_ref().is_some_and(|answer| !answer.local && answer.root == root));
    }
}
