use super::*;

#[test]
fn a_narrow_history_terminal_can_show_a_reference_without_a_clipboard() {
    let project = Project::new();
    history_fixture(&project, "Review\tparser\u{2028}notes");
    let short = project.git(&["rev-parse", "--short", "HEAD"]);
    let full = project.git(&["rev-parse", "HEAD"]);
    project.git(&["commit", "-qm", "Latest", "--allow-empty"]);
    let head = project.git(&["rev-parse", "HEAD"]);
    let index = fs::read(project.0.join("project/.git/index")).unwrap();
    let status = project.git(&["--no-optional-locks", "status", "--porcelain"]);
    let mut terminal = Terminal::sized(project.standalone().arg("history"), 30, 16);
    terminal.shows("? help");
    terminal.master.write_all(b"?G").unwrap();
    terminal.shows("copy commit ref");
    terminal.master.write_all(b"q").unwrap();
    terminal.shows("? help");
    terminal.master.write_all(b"jC").unwrap();
    terminal.shows("Commit reference");
    terminal.shows(&format!("{} Review parser notes", short.trim()));
    terminal.until("\x1b]52;c;");

    terminal.master.write_all(b"\x1b").unwrap();
    terminal.shows("? help");
    terminal.master.write_all(b"c").unwrap();
    terminal.shows("Commit ID");
    let full = full.trim();
    terminal.shows(&full[..28]);
    terminal.shows(&full[28..]);
    assert_eq!(terminal.output().matches("\x1b]52;c;").count(), 2);
    terminal.master.write_all(b"qq").unwrap();
    assert!(terminal.wait_for_exit().success());
    assert_eq!(project.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(project.0.join("project/.git/index")).unwrap(), index);
    assert_eq!(project.git(&["--no-optional-locks", "status", "--porcelain"]), status);
}
