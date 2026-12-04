use super::{Project, Terminal};
use std::fs;
use std::io::Write;

const OSC52: &str = "\x1b]52;c;";

#[test]
fn outline_copies_only_after_an_explicit_request_and_never_reports_delivery() {
    let project = Project::new();
    let root = project.0.join("project");
    project.git(&["init", "-q", "--template=", "-b", "main"]);
    for (path, text) in [("old.txt", "rename me"), ("gone.txt", "remove me"), ("clean.txt", "keep me")] {
        fs::write(root.join(path), text).unwrap();
    }
    fs::write(root.join(".gitignore"), "*.ignored\n").unwrap();
    project.git(&["add", "."]);
    project.git(&["commit", "-qm", "base"]);
    project.git(&["mv", "old.txt", "new name.txt"]);
    fs::remove_file(root.join("gone.txt")).unwrap();
    fs::write(root.join("new.txt"), "contents must stay local").unwrap();
    fs::write(root.join("note.ignored"), "ignored").unwrap();

    let mut tty = Terminal::sized(project.standalone().arg("outline"), 112, 24);
    tty.shows("Y copy uncommitted paths");
    assert!(!tty.output().contains(OSC52));
    tty.master.write_all(b"Y").unwrap();
    tty.shows("Copy requested; paste to check");
    // gone.txt, new name.txt, new.txt, old.txt (LF-separated).
    tty.until("\x1b]52;c;Z29uZS50eHQKbmV3IG5hbWUudHh0Cm5ldy50eHQKb2xkLnR4dA==\x1b\\");
    tty.master.write_all(b"c").unwrap();
    tty.shows("c all files");
    assert_eq!(tty.output().matches(OSC52).count(), 1);
    tty.master.write_all(b"q").unwrap();
    assert!(tty.wait_for_exit().success());
}

#[test]
fn outline_leaves_the_clipboard_alone_for_an_empty_or_ambiguous_list() {
    let project = Project::new();
    let root = project.0.join("project");
    project.git(&["init", "-q", "--template=", "-b", "main"]);
    fs::write(root.join("clean.txt"), "tracked").unwrap();
    project.git(&["add", "."]);
    project.git(&["commit", "-qm", "base"]);
    for (path, note) in
        [(None, "No uncommitted paths"), (Some("line\nbreak.txt"), "Unsafe path characters; nothing copied")]
    {
        if let Some(path) = path {
            fs::write(root.join(path), "untracked").unwrap();
        }
        let mut tty = Terminal::sized(project.standalone().arg("outline"), 62, 12);
        tty.shows("Y copy paths");
        tty.master.write_all(b"Y").unwrap();
        tty.shows(note);
        assert!(!tty.output().contains(OSC52));
        tty.master.write_all(b"q").unwrap();
        assert!(tty.wait_for_exit().success());
    }
}
