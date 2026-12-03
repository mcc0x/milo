//! Launches an explicit Markdown preview in a tiled terminal on the local Rex host.

use crate::sys::AsRawFd as _;
use std::ffi::{CString, OsStr, OsString};
use std::fs::{DirBuilder, File};
use std::io::{Read as _, Seek as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::local::{Project, Rex};
use super::{exact_block, exact_id, json, uuid};
use crate::fs_ops;
use crate::native::trusted;

const CONTEXT: &str = "Open Milo in a local Rex pane to preview Markdown.";
const ANCHOR: &str = "Could not identify this tab's shell for Markdown preview.";
const FAILED: &str = "Rex could not open Markdown preview.";
const RECORD: &str = "Milo could not record the preview pane.";
const PREVIEW: &str = include_str!("preview.lua");
const SOURCE: &str = "MILO_PREVIEW_SOURCE";
static ANCHOR_ID: OnceLock<OsString> = OnceLock::new();

/// Remember the shell supplied by Rex at launch, not whichever pane gains focus later.
pub(crate) fn preview_anchor(anchor: &OsStr) {
    let _ = ANCHOR_ID.set(anchor.to_owned());
}

pub(super) fn anchor_argument() -> Option<&'static str> {
    ANCHOR_ID.get().map(|id| exact_block(id).unwrap_or("-"))
}

fn executable(project: &Project, path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    trusted::find(name, Some(&project.path), Path::new("."), Some(path), OsStr::new(""))
}

fn source(encoded: Option<&str>) -> Option<String> {
    let mut words = encoded?.split_ascii_whitespace();
    let session = exact_id(OsStr::new(words.next()?), "session:")?;
    let window = exact_id(OsStr::new(words.next()?), "window:")?;
    let explicit = match words.next()? {
        "shell" => true,
        "caller" => false,
        _ => return None,
    };
    let block = exact_block(OsStr::new(words.next()?))?;
    if words.next().is_some() {
        return None;
    }
    Some(format!(r#"{{"session":"{session}","window":"{window}","block":"{block}","explicit":{explicit}}}"#))
}

/// The server, tab and session the first request found the caller in.
struct Tab<'a> {
    instance: &'a str,
    window: &'a str,
    session: &'a str,
}

fn tab(reply: &str) -> Option<Tab<'_>> {
    let mut words = reply.split_ascii_whitespace();
    let instance = words.next()?;
    let window = exact_id(OsStr::new(words.next()?), "window:")?;
    let session = exact_id(OsStr::new(words.next()?), "session:")?;
    (uuid(instance) && words.next().is_none()).then_some(Tab { instance, window, session })
}

/// The private, per-user ownership ledger is only meaningful until Rex restarts.
/// A lock serializes requests from independent Milo processes in the same tab.
fn record(rex: &Rex, tab: &Tab<'_>) -> Result<File, &'static str> {
    let cwd = Project::open(Path::new(".")).ok_or(RECORD)?;
    // A login shell and a floating Reader can have different TMPDIRs.
    // Use one base so independent Milo processes share the tab's lock and ID.
    let base = Path::new("/tmp").canonicalize().map_err(|_| RECORD)?;
    let meta = base.metadata().map_err(|_| RECORD)?;
    let private_or_sticky = meta.mode() & 0o022 == 0 || meta.mode() & 0o1000 != 0;
    if !meta.is_dir() || (meta.uid() != 0 && meta.uid() != rex.uid) || !private_or_sticky {
        return Err(RECORD);
    }
    let dir = base.join(format!(".milo-rex-preview-{}", rex.uid));
    if !rex.project.outside(&dir) || !cwd.outside(&dir) {
        return Err(RECORD);
    }
    match DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err(RECORD),
    }
    let dir = fs_ops::open_dir(&dir).map_err(|_| RECORD)?;
    let meta = dir.metadata().map_err(|_| RECORD)?;
    if meta.uid() != rex.uid || meta.mode() & 0o077 != 0 {
        return Err(RECORD);
    }
    let name = CString::new(format!("{}-{}-{}", tab.instance, tab.session, tab.window)).map_err(|_| RECORD)?;
    let file = fs_ops::open_at(&dir, &name, libc::O_RDWR | libc::O_CREAT, 0o600).map_err(|_| RECORD)?;
    let meta = file.metadata().map_err(|_| RECORD)?;
    if !meta.is_file() || meta.uid() != rex.uid || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
        return Err(RECORD);
    }
    // SAFETY: The descriptor remains open until the request and record update are complete.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("Another Markdown preview is opening. Try again.");
    }
    Ok(file)
}

/// Cheap preflight for the action menu. The actual request proves the local Rex context.
pub(crate) fn available(root: &Path) -> bool {
    Rex::local(root).is_some()
}

pub(crate) fn launch(root: &Path, tool: &Path, file: &Path) -> Result<(), &'static str> {
    let mut rex = Rex::local(root).ok_or(CONTEXT)?;
    let tool = executable(&rex.project, tool).ok_or("Could not find a trusted tkmp executable.")?;
    let env = executable(&rex.project, Path::new("/usr/bin/env")).ok_or(FAILED)?;
    let file = file.to_str().filter(|_| file.is_absolute()).ok_or(FAILED)?;
    let reply = rex.request(PREVIEW, &format!("{}}}", rex.arguments())).ok_or(CONTEXT)?;
    let tab = tab(&reply).ok_or(CONTEXT)?;
    let (instance, window) = (tab.instance, tab.window);
    if rex.session.as_deref().is_some_and(|session| session != tab.session) {
        return Err(CONTEXT);
    }
    let mut record = record(&rex, &tab)?;
    // The second request names the session, so a pane moved to another one meanwhile is refused.
    rex.session = Some(tab.session.to_owned());
    let base = rex.arguments();
    let mut bytes = [0; 64];
    let len = record.read(&mut bytes).map_err(|_| RECORD)?;
    let old = exact_block(OsStr::from_bytes(&bytes[..len])).unwrap_or("");
    let anchor = anchor_argument().map_or_else(|| "false".to_owned(), json);
    let origin = source(std::env::var(SOURCE).ok().as_deref()).unwrap_or_else(|| "false".to_owned());
    // The terminal creator inherits the server's environment. Env removes it
    // before tkmp starts, including the knobs that can write logs and dumps.
    let argv = [env.to_str().ok_or(FAILED)?, "-i", "TERM=xterm-256color", tool.to_str().ok_or(FAILED)?, file];
    let command = argv.map(json).join(",");
    let request = format!(
        r#"{base},"window":"{window}","instance":"{instance}","old":"{old}","anchor":{anchor},"source":{origin},"command":[{command}]}}"#
    );
    let reply = rex.request(PREVIEW, &request).ok_or(FAILED)?;
    let new = exact_block(OsStr::new(&reply)).ok_or(match reply.as_str() {
        "context" => CONTEXT,
        "zoomed" => "Unzoom this Rex tab before opening Markdown preview.",
        "anchor" => ANCHOR,
        _ => FAILED,
    })?;
    record.rewind().and_then(|()| record.write_all(new.as_bytes())).map_err(|_| RECORD)?;
    record.set_len(new.len() as u64).map_err(|_| RECORD)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "session:01a20a0f-d685-72ce-b834-f985f0907d37";
    const WINDOW: &str = "window:01a20a0f-d685-72ce-b834-f985f0907d37";
    const BLOCK: &str = "block:01a20a0f-d6a9-7ee0-b4a4-d390ae1f1fd7";
    const SERVER: &str = "79319aaa-05e3-4661-ab8f-3965027c0b4e";

    #[test]
    fn ids_in_reader_provenance_and_rex_replies_are_complete() {
        let framed = format!("{SESSION} {WINDOW} shell {BLOCK}");
        assert!(source(Some(&framed)).is_some());
        assert!(source(Some(&framed.replace(BLOCK, "block:1fd7"))).is_none());
        assert!(source(Some(&framed.replace("shell", "focus"))).is_none());
        assert!(source(Some(&format!("{framed} extra"))).is_none());
        let reply = format!("{SERVER}\t{WINDOW}\t{SESSION}");
        let found = tab(&reply).unwrap();
        assert_eq!((found.instance, found.window, found.session), (SERVER, WINDOW, SESSION));
        // The session must be a literal ID: a block ID only selects one.
        assert!(tab(&format!("{SERVER} {WINDOW} {BLOCK}")).is_none());
        assert!(tab(&format!("{SERVER} {WINDOW}")).is_none());
        assert!(tab(&format!("{SERVER} {BLOCK} {SESSION}")).is_none());
        assert!(tab(&format!("{SERVER} {WINDOW} {SESSION} extra")).is_none());
    }
}
