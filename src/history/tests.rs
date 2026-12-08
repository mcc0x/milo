use std::io::{BufWriter, Write};
use std::process::{Command, Stdio};

use crate::fixture::Fixture;
use crate::keys::DOUBLE_CLICK;

use super::*;

fn open(f: &Fixture) -> History {
    History::new(Repo::open(&f.root).unwrap(), false)
}

fn draw(history: &mut History, w: usize, h: usize) -> Screen {
    let mut screen = Screen::sized(w, h);
    history.draw(&mut screen);
    screen
}

fn row<'a>(rows: &'a [String], text: &str) -> &'a str {
    rows.iter().find(|row| row.contains(text)).expect(text)
}

fn commit(f: &Fixture, subject: &str) {
    f.git(&["commit", "-q", "--allow-empty", "-m", subject]);
}

fn active_row(screen: &Screen, name: &str) -> bool {
    screen.text().iter().enumerate().any(|(y, row)| row.contains(name) && screen.bar_at(y))
}

fn read_next(history: &mut History, name: &str) -> Vec<String> {
    assert_eq!(history.key(Key::Down), After::Stay);
    assert!(active_row(&draw(history, 65, 12), name), "{name} is not selected");
    assert_eq!(history.key(Key::Enter), After::Stay);
    draw(history, 65, 12).text()
}

#[test]
fn the_heading_names_the_project_branch_and_commits_to_push() {
    let f = Fixture::new();
    commit(&f, "first");
    let mut history = open(&f);
    let heading = &draw(&mut history, 65, 8).text()[0];
    assert!(heading.starts_with(" project  main") && heading.ends_with("no remote"), "{heading}");
    assert_eq!(heading, &format!(" project  main{}no remote", " ".repeat(41)));
    f.push();
    assert!(history.check());
    let heading = &draw(&mut history, 65, 8).text()[0];
    assert!(heading.ends_with("✓ all pushed"), "{heading}");
    commit(&f, "second");
    assert!(history.check());
    let heading = &draw(&mut history, 65, 8).text()[0];
    assert!(heading.ends_with("1 commit to push"), "{heading}");
    commit(&f, "third");
    assert!(history.check());
    let heading = &draw(&mut history, 65, 8).text()[0];
    assert!(heading.ends_with("2 commits to push"), "{heading}");
}

#[test]
fn an_all_pushed_heading_uses_a_check_and_a_narrow_count_still_names_commits() {
    let f = Fixture::new();
    commit(&f, "first");
    f.push();
    let mut history = open(&f);
    assert_eq!(draw(&mut history, 65, 8).text()[0], format!(" project  main{}✓ all pushed", " ".repeat(38)));
    assert_eq!(draw(&mut history, 22, 8).text()[0], " project  main      ✓");
    for i in 1..=3 {
        commit(&f, &format!("local {i}"));
    }
    assert!(history.check());
    assert_eq!(draw(&mut history, 65, 8).text()[0], format!(" project  main{}3 commits to push", " ".repeat(33)));
    assert_eq!(draw(&mut history, 30, 8).text()[0], " project  main    3 commits ↑");
    assert_eq!(draw(&mut history, 22, 8).text()[0], " project  main     ↑3");
}

#[test]
fn the_heading_identifies_a_branch_without_a_configured_push_comparison() {
    let f = Fixture::new();
    commit(&f, "first");
    f.git(&["switch", "-q", "-c", "feature"]);
    commit(&f, "feature work");
    let mut history = open(&f);
    assert!(draw(&mut history, 50, 12).text()[0].ends_with("no remote"));
    f.git(&["remote", "add", "backup", "../missing"]);
    assert!(history.check());
    let heading = &draw(&mut history, 50, 12).text()[0];
    assert!(heading.starts_with(" project  feature") && heading.ends_with("no branch tracked"), "{heading}");
    assert_eq!(heading, &format!(" project  feature{}no branch tracked", " ".repeat(15)));
    f.git(&["remote", "remove", "backup"]);
    assert!(history.check());
    assert!(draw(&mut history, 50, 12).text()[0].ends_with("no remote"));
    f.push();
    f.git(&["push", "-q", "origin", "feature:main"]);
    f.git(&["remote", "set-head", "origin", "main"]);
    let mut history = open(&f);
    assert!(draw(&mut history, 50, 12).text()[0].ends_with("no branch tracked"));
    f.git(&["push", "-q", "-u", "origin", "feature"]);
    assert!(history.check());
    assert!(draw(&mut history, 50, 12).text()[0].ends_with("✓ all pushed"));
}

#[test]
fn uncommitted_then_unpushed_then_the_remote_boundary() {
    let f = Fixture::new();
    commit(&f, "oldest");
    f.push();
    commit(&f, "middle");
    commit(&f, "newest");
    f.write("one", "uncommitted\n");
    f.write("two", "uncommitted\n");
    let mut history = open(&f);
    let rows = draw(&mut history, 65, 12).text();
    assert_eq!(rows[1], " ○ ● ● │ ●");
    assert_eq!(rows[2], " ○ 2 files to commit");
    assert!(rows[3].starts_with(" ● newest"), "{rows:?}");
    assert_eq!(rows[4], " ● middle");
    assert_eq!(rows[5], format!(" ── on origin/main {}", "─".repeat(45)));
    assert_eq!(rows[6], " ● oldest");
    assert!(rows[11].contains("Enter show files") && rows[11].contains("? help"));
}

#[test]
fn a_merge_shows_one_remote_boundary_after_the_last_local_commit() {
    let f = Fixture::new();
    commit(&f, "shared base");
    f.git(&["branch", "local"]);
    let dated = |day: &str, subject: &str| {
        let mut git = std::process::Command::new("git");
        crate::fixture::isolate_git(&mut git);
        assert!(
            git.current_dir(&f.root)
                .env("GIT_COMMITTER_DATE", day)
                .args(["commit", "-q", "--allow-empty", "-m", subject])
                .status()
                .unwrap()
                .success()
        );
    };
    dated("2001-02-05T00:00:00Z", "remote work");
    f.push();
    f.git(&["switch", "-q", "local"]);
    f.git(&["branch", "--set-upstream-to=origin/main"]);
    dated("2001-02-04T00:00:00Z", "local work");
    f.git(&["merge", "-q", "--no-ff", "-m", "merge upstream", "main"]);
    let rows = draw(&mut open(&f), 65, 12).text();
    let position = |text: &str| rows.iter().position(|r| r.contains(text)).unwrap();
    assert!(position("remote work") < position("local work"), "{rows:?}");
    assert!(position("local work") < position("── on origin/main"), "{rows:?}");
    assert!(position("── on origin/main") < position("shared base"), "{rows:?}");
    assert_eq!(rows[1].matches('│').count(), 1, "{rows:?}");
}

#[test]
fn the_remote_boundary_is_a_rule_and_does_not_take_the_cursor() {
    let f = Fixture::new();
    commit(&f, "on main");
    f.push();
    commit(&f, "still here");
    let mut history = open(&f);
    let screen = draw(&mut history, 30, 12);
    assert_eq!(screen.text()[2], " ── on origin/main ──────────");
    history.key(Key::Down);
    assert!(active_row(&draw(&mut history, 30, 12), "on main"));
}

#[test]
fn expanded_commit_identifies_the_revision_without_crowding_a_narrow_rail() {
    let f = Fixture::new();
    f.write("page.txt", "v1\n");
    f.commit("edit page");
    let mut history = open(&f);
    let id = history.entries[0].commit.hash[..7].to_owned();
    assert!(!row(&draw(&mut history, 60, 8).text(), "edit page").contains(&id));
    history.key(Key::Enter);
    assert!(row(&draw(&mut history, 60, 8).text(), "edit page").ends_with(&format!("{id} · 1 file")));
    assert!(!row(&draw(&mut history, 28, 8).text(), "edit page").contains(&id));
}

#[test]
fn clicks_toggle_commits_and_only_a_quick_repeat_reads_the_same_file() {
    let f = Fixture::new();
    for i in 0..6 {
        commit(&f, &format!("older {i}"));
    }
    for name in ["a", "b", "c"] {
        f.write(&format!("{name}.txt"), &format!("stored {name}\n"));
    }
    f.commit("write three files");
    let mut history = open(&f);
    draw(&mut history, 40, 5);
    history.key(Key::Click(5, 1));
    let screen = draw(&mut history, 40, 5);
    assert!(active_row(&screen, "write three files") && screen.text()[1].contains("▾"));
    assert!(screen.text()[4].contains("c.txt"));

    let now = Instant::now();
    let step = std::time::Duration::from_millis(1);
    history.input(Key::Click(5, 3), now);
    history.input(Key::Click(5, 4), now + step);
    let selected = draw(&mut history, 40, 5);
    assert!(selected.text()[4].contains("c.txt") && selected.bar_at(4));
    history.input(Key::Click(5, 4), now + step + DOUBLE_CLICK);
    assert!(active_row(&draw(&mut history, 40, 5), "c.txt"));
    history.input(Key::Click(5, 4), now + 2 * step + DOUBLE_CLICK);
    assert_eq!(draw(&mut history, 40, 5).text()[1], " 1 + stored c");

    history.key(Key::Esc);
    let before = draw(&mut history, 40, 5).text();
    history.key(Key::WheelDown);
    let after = draw(&mut history, 40, 5);
    assert_ne!(after.text(), before);
    assert!(active_row(&after, "older 3"));
    history.key(Key::Home);
    draw(&mut history, 40, 5);
    history.key(Key::Click(5, 1));
    let closed = draw(&mut history, 40, 5);
    assert!(active_row(&closed, "write three files"));
    assert!(!closed.text().iter().any(|row| row.contains("c.txt")));
    history.key(Key::WheelDown);
    let scrolled = draw(&mut history, 40, 5);
    assert_ne!(scrolled.text()[1], closed.text()[1]);
    assert!(active_row(&scrolled, "older 3"));
}

#[test]
fn opening_a_long_commit_in_a_narrow_pane_keeps_the_subject_and_previews_eight_names() {
    let f = Fixture::new();
    commit(&f, "older commit");
    f.push();
    for i in 0..40 {
        f.write(&format!("long/shared/folder/path/page{i:02}.txt"), "a file\n");
    }
    f.commit("touch forty files");
    for i in 1..=8 {
        commit(&f, &format!("newer {i}"));
    }
    let mut history = open(&f);
    draw(&mut history, 30, 12);
    history.key(Key::PgDn);
    assert!(active_row(&draw(&mut history, 30, 12), "older commit"));
    history.key(Key::Up);
    history.key(Key::Enter);
    let preview = draw(&mut history, 30, 12);
    let rows = preview.text();
    assert!(preview.bar_at(1) && rows[1].contains("touch forty files") && rows[1].ends_with("40 files"), "{rows:?}");
    for (i, row) in rows[2..10].iter().enumerate() {
        assert!(
            row.contains(&format!("page{i:02}.txt lon")) && row.trim_end_matches('▐').ends_with("new +1"),
            "{rows:?}"
        );
    }
    assert!(rows[10].contains("… 32 more"), "{rows:?}");
    assert_eq!(rows[11], " c Copy ID Enter files ? help");

    history.key(Key::End);
    history.key(Key::Up);
    let more = draw(&mut history, 30, 12);
    assert!(active_row(&more, "… 32 more"));
    assert_eq!(more.text()[11], " Enter show all · ? help");
    history.key(Key::Enter);
    assert!(active_row(&draw(&mut history, 30, 12), "page08.txt"));
    history.key(Key::End);
    history.key(Key::Up);
    assert!(active_row(&draw(&mut history, 30, 12), "page39.txt"));
    commit(&f, "a commit arrived");
    assert!(history.check());
    assert!(active_row(&draw(&mut history, 30, 12), "page39.txt"));
    f.write("pending.txt", "uncommitted work\n");
    history.key(Key::Char('r'));
    assert_eq!(history.rows.get(0), Some(TimelineRow::Uncommitted));
    assert!(active_row(&draw(&mut history, 30, 12), "page39.txt"));
    history.key(Key::Left);
    history.key(Key::Enter);
    history.key(Key::Enter);
    assert!(draw(&mut history, 30, 12).text()[10].contains("… 32 more"));
}

#[test]
fn expanded_files_share_one_run_between_timeline_markers() {
    let mut rows = Timeline::default();
    let count = 200_000;
    rows.push(TimelineRow::Commit(0));
    let marker_capacity = rows.markers.capacity();
    rows.push_files(count);
    assert_eq!(rows.markers.capacity(), marker_capacity);
    rows.push(TimelineRow::Note("Some file names cannot be shown."));
    rows.push(TimelineRow::Commit(1));
    assert_eq!(rows.markers.len(), 3);
    assert_eq!(rows.len(), count + 3);
    for (i, row) in [
        (0, TimelineRow::Commit(0)),
        (1, TimelineRow::File(0)),
        (count, TimelineRow::File(count - 1)),
        (count + 1, TimelineRow::Note("Some file names cannot be shown.")),
        (count + 2, TimelineRow::Commit(1)),
    ] {
        assert_eq!(rows.get(i), Some(row));
        assert_eq!(rows.position(row), Some(i));
    }
    assert_eq!(rows.get(rows.len()), None);
    assert_eq!(rows.position(TimelineRow::File(count)), None);
    rows.clear();
    rows.push(TimelineRow::Commit(0));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows.get(0), Some(TimelineRow::Commit(0)));
}

#[test]
fn enter_hints_follow_the_selected_row_and_disappear_where_enter_does_nothing() {
    let f = Fixture::new();
    let mut history = open(&f);
    let rows = draw(&mut history, 65, 12).text();
    assert!(rows[1].contains("No commits yet.") && !rows[11].contains("Enter"));
    f.write("notes.txt", "some notes\n");
    assert!(history.check());
    let uncommitted = draw(&mut history, 65, 12).text();
    assert!(uncommitted[1].contains("1 file to commit") && !uncommitted[11].contains("Enter"));
    assert!(!history.tracks_hover());
    assert!(!uncommitted[11].contains(COPY_HINT));
    assert_eq!(history.key(Key::Char('c')), After::Ignored);
    assert_eq!(history.key(Key::Char('C')), After::Ignored);
    assert!(!draw(&mut history, 65, 12).emitted().windows(5).any(|bytes| bytes == b"\x1b]52;"));
    history.key(Key::Enter);
    assert_eq!(draw(&mut history, 65, 12).text(), uncommitted);
    f.commit("add notes");
    assert!(history.check());
    assert_eq!(draw(&mut history, 30, 12).text()[11], " c Copy ID Enter files ? help");
    history.key(Key::Enter);
    assert_eq!(draw(&mut history, 30, 12).text()[11], " c Copy ID Enter files ? help");
    history.key(Key::Down);
    assert_eq!(draw(&mut history, 30, 12).text()[11], " c Copy ID Enter read ? help");
}

#[test]
fn copy_uses_the_selected_revision_and_keeps_the_timeline_position() {
    let f = Fixture::new();
    f.write("older.txt", "older\n");
    f.commit("same subject");
    f.write("newer.txt", "newer\n");
    f.commit("same subject");
    let mut git = Command::new(&*crate::git::run::GIT);
    crate::fixture::isolate_git(&mut git);
    let out = git.current_dir(&f.root).args(["rev-parse", "--verify", "HEAD^"]).output().unwrap();
    assert!(out.status.success());
    let id = String::from_utf8(out.stdout).unwrap();
    let id = id.trim();
    let mut request = b"\x1b]52;c;".to_vec();
    crate::picture::append_base64(id.as_bytes(), &mut request);
    request.extend_from_slice(b"\x1b\\");

    for width in [34, 85] {
        let mut history = open(&f);
        draw(&mut history, width, 16);
        history.key(Key::Down);
        assert_eq!(history.selected(), Some(TimelineRow::Commit(1)));
        for row in [TimelineRow::Commit(1), TimelineRow::File(0)] {
            let before = draw(&mut history, width, 16);
            let before_text = before.text();
            let x = before_text[15].find(COPY_HINT).unwrap();
            assert!(history.tracks_hover());
            assert_eq!(history.hover_span(x, 15), Some(x..x + COPY_HINT.len()));
            let key = if width == 34 { Key::Char('c') } else { Key::Click(x, 15) };
            assert_eq!(history.key(key), After::Stay);
            let mut copied = draw(&mut history, width, 16);
            assert_eq!(copied.emitted().windows(request.len()).filter(|bytes| *bytes == request).count(), 1);
            let text = copied.text();
            assert!(text[0].contains("Commit ID"));
            assert_eq!(text[1..15].iter().map(|line| line.trim()).collect::<String>(), id);
            assert_eq!(text[15].contains("Join lines"), width == 34);
            assert_eq!(history.selected(), Some(row));
            assert!(!draw(&mut history, 20, 8).emitted().windows(5).any(|bytes| bytes == b"\x1b]52;"));
            assert_eq!(history.key(Key::Esc), After::Stay);
            assert_eq!(draw(&mut history, width, 16).text(), before_text);
            assert_eq!(history.selected(), Some(row));
            if matches!(row, TimelineRow::Commit(_)) {
                history.key(Key::Enter);
                history.key(Key::Down);
            }
        }
    }
}

#[test]
fn a_commit_reference_copies_git_abbreviation_and_clean_subject_from_the_selected_row() {
    let f = Fixture::new();
    f.git(&["config", "core.abbrev", "12"]);
    f.write("older.txt", "older\n");
    f.git(&["add", "older.txt"]);
    let message = f.root.with_file_name("message.txt");
    std::fs::write(&message, "Fix\tβ e\u{301}  `[x]`\x07\u{202e}\u{2028}here\nsecond line\n\nNot the subject").unwrap();
    f.git(&["commit", "-q", "-F", message.to_str().unwrap()]);
    commit(&f, "latest");
    let mut git = Command::new(&*crate::git::run::GIT);
    crate::fixture::isolate_git(&mut git);
    let out = git.current_dir(&f.root).args(["rev-parse", "--short=12", "HEAD^"]).output().unwrap();
    assert!(out.status.success());
    let id = String::from_utf8(out.stdout).unwrap();
    let expected = format!("{} Fix β e\u{301}  `[x]` here second line", id.trim());
    let mut request = b"\x1b]52;c;".to_vec();
    crate::picture::append_base64(expected.as_bytes(), &mut request);
    request.extend_from_slice(b"\x1b\\");

    for width in [34, 85] {
        let mut history = open(&f);
        draw(&mut history, width, 16);
        assert_eq!(history.key(Key::Down), After::Stay);
        let before = draw(&mut history, width, 16).text();
        let footer = &before[15];
        assert!(footer.contains(COPY_HINT) && footer.contains("? help"));
        let key = if width == 34 {
            assert!(!footer.contains(REFERENCE_HINT));
            Key::Char('C')
        } else {
            let x = crate::width::str_width(footer.split_once(REFERENCE_HINT).unwrap().0);
            assert_eq!(history.hover_span(x, 15), Some(x..x + REFERENCE_HINT.len()));
            Key::Click(x, 15)
        };
        assert_eq!(history.key(key), After::Stay);
        let mut copied = draw(&mut history, width, 16);
        assert!(copied.emitted().windows(request.len()).any(|bytes| bytes == request));
        assert!(copied.text()[0].contains("Commit reference"));
        assert_eq!(copied.text()[15].contains("Join lines"), width == 34);
        let mut redraw = draw(&mut history, width, 16);
        assert!(!redraw.emitted().windows(5).any(|bytes| bytes == b"\x1b]52;"));
        assert_eq!(history.key(Key::Esc), After::Stay);
        assert_eq!(draw(&mut history, width, 16).text(), before);
        assert_eq!(history.selected(), Some(TimelineRow::Commit(1)));
    }
}

#[test]
fn enter_shows_the_files_and_counts_and_then_hides_them() {
    let f = Fixture::new();
    f.write("edit.txt", "old\n");
    f.write("remove.txt", "delete\nme\n");
    f.write("move.txt", "move\n");
    f.commit("original");
    f.write("add.txt", "a\nb\nc\n");
    f.write("edit.txt", "new\nsome more\n");
    std::fs::remove_file(f.root.join("remove.txt")).unwrap();
    std::fs::rename(f.root.join("move.txt"), f.root.join("moved.txt")).unwrap();
    f.commit("touch four files");
    let mut history = open(&f);
    let before = draw(&mut history, 65, 12).text();
    history.key(Key::Enter);
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "touch four files").contains("▾"));
    assert!(row(&rows, "add.txt").contains("new") && row(&rows, "add.txt").ends_with("+3"), "{rows:?}");
    assert!(row(&rows, "edit.txt").contains("edited") && row(&rows, "edit.txt").ends_with("+2 −1"), "{rows:?}");
    assert!(row(&rows, "moved.txt").ends_with("moved"), "{rows:?}");
    assert!(row(&rows, "remove.txt").contains("removed") && row(&rows, "remove.txt").ends_with("−2"), "{rows:?}");
    history.key(Key::Enter);
    assert_eq!(draw(&mut history, 65, 12).text(), before);
    history.key(Key::Enter);
    assert_eq!(draw(&mut history, 65, 12).text(), rows);
    history.key(Key::End);
    history.key(Key::Enter);
    let root = draw(&mut history, 65, 12).text();
    assert!(row(&root, "remove.txt").contains("new") && row(&root, "remove.txt").ends_with("+2"), "{root:?}");
}

#[test]
fn reading_a_file_shows_its_commit_and_returns_to_the_same_row() {
    let f = Fixture::new();
    f.write("page.rs", "fn main() {\n    let n = 1;\n}\n");
    f.commit("original");
    f.write("page.rs", "fn main() {\n    let n = 2;\n}\n");
    f.commit("change the number");
    f.write("page.rs", "uncommitted work\n");

    let mut history = open(&f);
    let id = format!("commit {}", &history.entries[0].commit.hash[..7]);
    history.key(Key::Enter);
    let rows = read_next(&mut history, "page.rs");
    assert!(rows[0].contains("page.rs") && rows[0].contains(&id) && rows[0].ends_with("ago"), "{rows:?}");
    assert_eq!(&rows[1..5], [" 1   fn main() {", "   -     let n = 1;", " 2 +     let n = 2;", " 3   }"]);
    assert!(!rows.iter().any(|row| row.contains("uncommitted work")));
    assert!(rows[11].contains("n N changes") && !rows[11].contains("reload"));
    let mut help = Screen::sized(40, 20);
    history.help().draw(&mut help);
    let help = help.text();
    assert!(help.iter().any(|row| row.contains("As of a commit")));
    assert!(!help.iter().any(|row| row.contains("reload")));

    f.write("page.rs", "another edit\n");
    history.key(Key::Char('r'));
    assert!(history.check());
    assert_eq!(draw(&mut history, 65, 12).text(), rows);

    assert_eq!(history.key(Key::Char('q')), After::Stay);
    let screen = draw(&mut history, 65, 12);
    assert!(active_row(&screen, "page.rs"));
    assert!(row(&screen.text(), "change the number").contains("▾"));
    assert!(screen.text()[11].contains("Enter read"));
    history.key(Key::Enter);
    assert_eq!(history.key(Key::Esc), After::Stay);
    assert!(active_row(&draw(&mut history, 65, 12), "page.rs"));

    history.key(Key::Left);
    let screen = draw(&mut history, 65, 12);
    assert!(active_row(&screen, "change the number"));
    assert!(row(&screen.text(), "change the number").contains("▾"));
    assert!(screen.text()[11].contains("Enter hide files"));
    history.key(Key::Left);
    let rows = draw(&mut history, 65, 12).text();
    assert!(!row(&rows, "change the number").contains("▾"));
    assert!(!rows.iter().any(|row| row.contains("page.rs")));
}

#[test]
fn closing_the_standalone_reader_picks_up_changes_and_keeps_its_file_selected() {
    let f = Fixture::new();
    f.write("page.txt", "historical content\n");
    f.commit("read this commit");
    let mut history = open(&f);
    history.key(Key::Enter);
    let reading = read_next(&mut history, "page.txt");

    commit(&f, "arrived while reading");
    f.write("pending.txt", "uncommitted work\n");
    assert!(history.check());
    assert_eq!(draw(&mut history, 65, 12).text(), reading);

    assert_eq!(history.key(Key::Esc), After::Stay);
    let screen = draw(&mut history, 65, 12);
    let rows = screen.text();
    assert!(rows.iter().any(|line| line.contains("1 file to commit")), "{rows:?}");
    assert!(row(&rows, "arrived while reading").starts_with('•'));
    assert!(row(&rows, "read this commit").contains("▾"));
    assert!(active_row(&screen, "page.txt"));
}

#[test]
fn a_removed_file_and_moves_read_from_the_right_paths() {
    let f = Fixture::new();
    let start = "first retained line\nsecond retained line\nthird retained line\n";
    f.write("gone.txt", "a lost line\n");
    f.write("old.txt", &format!("{start}before\n"));
    f.write("unchanged.txt", "an unchanged line\n");
    f.commit("original");
    std::fs::remove_file(f.root.join("gone.txt")).unwrap();
    std::fs::rename(f.root.join("old.txt"), f.root.join("moved.txt")).unwrap();
    std::fs::rename(f.root.join("unchanged.txt"), f.root.join("same.txt")).unwrap();
    f.write("moved.txt", &format!("{start}after\n"));
    f.commit("moves and a removal");
    f.write("gone.txt", "a new file with the same name\n");
    f.write("same.txt", "edited after the move\n");

    let mut history = open(&f);
    history.key(Key::Enter);
    let rows = read_next(&mut history, "gone.txt");
    assert_eq!(rows[1], "   - a lost line");
    assert!(!rows.iter().any(|row| row.contains("a new file")));
    history.key(Key::Esc);
    let rows = read_next(&mut history, "moved.txt");
    assert_eq!(
        &rows[1..6],
        [
            " 1   first retained line",
            " 2   second retained line",
            " 3   third retained line",
            "   - before",
            " 4 + after"
        ]
    );
    history.key(Key::Esc);
    let rows = read_next(&mut history, "same.txt");
    assert_eq!(rows[1], " 1   an unchanged line");
    assert!(!rows.iter().any(|row| row.contains("edited after the move")));
}

/// The address each cell of the row showing `name` links to, from its first column on.
fn links_on(screen: &Screen, name: &str) -> Vec<Option<String>> {
    let y = screen.text().iter().position(|row| row.contains(name)).expect(name);
    (0..screen.w).map(|x| screen.link_at(x, y).map(str::to_owned)).collect()
}

fn link_to(path: &std::path::Path) -> String {
    let mut screen = Screen::linked(1, 1);
    screen.link_file(0, 0, 1, path);
    screen.link_at(0, 0).unwrap().to_owned()
}

/// Open opens nothing on Windows, so no file there is a link.
#[cfg(unix)]
#[test]
fn a_commit_names_its_files_as_links_to_the_worktree_but_not_a_removed_one() {
    let f = Fixture::new();
    f.write("gone.txt", "a lost line\n");
    f.write("old name.txt", "kept\n");
    f.commit("original");
    std::fs::remove_file(f.root.join("gone.txt")).unwrap();
    std::fs::rename(f.root.join("old name.txt"), f.root.join("new name.txt")).unwrap();
    f.commit("a move and a removal");
    let mut history = open(&f).with_appearance(&Preferences { icons: IconMode::Plain, ..Preferences::default() });
    history.key(Key::Enter);
    let mut screen = Screen::linked(40, 8);
    history.draw(&mut screen);
    let root = Repo::open(&f.root).unwrap().root;
    let moved = links_on(&screen, "new name.txt");
    let start = moved.iter().position(Option::is_some).expect("the moved file is a link");
    let url = link_to(&root.join("new name.txt"));
    assert!(url.starts_with("file://studio/") && url.ends_with("/new%20name.txt"), "{url}");
    assert_eq!(moved[start].as_deref(), Some(url.as_str()));
    assert_eq!(start, 5, "the bar and the guide before the name are no part of it");
    assert!(links_on(&screen, "gone.txt").iter().all(Option::is_none), "a removed file has nothing to open");
    assert!(links_on(&screen, "a move and").iter().all(Option::is_none), "a commit is no file");

    let plain = draw(&mut history, 40, 8);
    assert_eq!(screen.text(), plain.text(), "the links change nothing drawn");
    let mut off = open(&f).with_appearance(&Preferences { file_links: false, ..Preferences::default() });
    off.key(Key::Enter);
    let mut screen = Screen::linked(40, 8);
    off.draw(&mut screen);
    assert!(links_on(&screen, "new name.txt").iter().all(Option::is_none), "turned off");
}

/// A past commit links only the files that Open would open in the worktree
/// now: not a script, a link, or a file whose folder has since become a link.
#[cfg(unix)]
#[test]
fn a_past_commit_links_only_files_open_would_open_now() {
    let f = Fixture::new();
    crate::link::tests::write_refused_and_notes(&f);
    f.write("docs/inner.md", "kept\n");
    f.commit("everything");
    std::fs::rename(f.root.join("docs"), f.root.join("kept")).unwrap();
    std::os::unix::fs::symlink("kept", f.root.join("docs")).unwrap();
    f.commit("docs become a link");
    let mut history = open(&f).with_appearance(&Preferences { icons: IconMode::Plain, ..Preferences::default() });
    history.key(Key::Down);
    history.key(Key::Enter);
    let mut screen = Screen::linked(40, 14);
    history.draw(&mut screen);
    let rows = screen.text();
    let names = ["docs/inner.md", "link.md", "linked", "notes.md", "passwd.md", "real/inner.md", "run.command"];
    let root = Repo::open(&f.root).unwrap().root;
    for name in names {
        let shown = name.rsplit_once('/').map_or(name.to_owned(), |(dir, file)| format!("{file} {dir}"));
        let links = links_on(&screen, &shown);
        let expected = matches!(name, "notes.md" | "real/inner.md").then(|| link_to(&root.join(name)));
        assert_eq!(links.into_iter().find(Option::is_some).flatten(), expected, "{name}: {rows:?}");
    }
}

#[test]
fn a_file_in_the_first_commit_has_only_additions() {
    let f = Fixture::new();
    f.write("first.txt", "first line\nsecond line\n");
    f.commit("start");
    let mut history = open(&f);
    history.key(Key::Enter);
    let rows = read_next(&mut history, "first.txt");
    assert_eq!(&rows[1..3], [" 1 + first line", " 2 + second line"]);
}

#[test]
fn a_genuine_root_marked_shallow_still_shows_its_files() {
    let f = Fixture::new();
    f.write("first.txt", "first line\n");
    f.commit("start");
    // Exercise a root with a marker even if this Git does not write one when cloning.
    f.write(".git/shallow", &format!("{}\n", open(&f).entries[0].commit.hash));
    let mut history = open(&f);
    history.key(Key::Enter);
    let rows = read_next(&mut history, "first.txt");
    assert_eq!(rows[1], " 1 + first line");
}

#[test]
fn a_shallow_boundary_does_not_claim_unchanged_files_were_added() {
    let f = Fixture::new();
    f.write("old.txt", "already there\n");
    f.commit("first");
    f.write("new.txt", "just added\n");
    f.commit("second");
    f.git(&["clone", "-q", "--depth=1", &format!("file://{}", f.root.display()), "shallow"]);
    let mut history = History::new(Repo::open(&f.root.join("shallow")).unwrap(), false);
    history.key(Key::Enter);
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "second").contains("▾"));
    assert_eq!(rows[2], "   Shallow history: parent unavailable.");
    assert!(!rows.iter().any(|row| row.contains("old.txt")), "{rows:?}");

    f.git(&["-C", "shallow", "fetch", "--unshallow", "origin"]);
    assert!(history.check());
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "second").contains("▾"));
    assert!(!row(&rows, "first").starts_with('•'), "{rows:?}");
    assert!(rows.iter().any(|row| row.contains("new.txt")), "{rows:?}");
    assert!(!rows.iter().any(|row| row.contains("old.txt")), "{rows:?}");
}

#[test]
fn an_unrelated_git_failure_does_not_claim_the_parent_is_unavailable() {
    let f = Fixture::new();
    f.write("page.txt", "first line\n");
    f.commit("start");
    let mut history = open(&f);
    let config = f.root.join(".git/config");
    let original = std::fs::read(&config).unwrap();
    f.write(".git/config", "[broken");

    history.key(Key::Enter);
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "start").contains("▾"));
    assert_eq!(rows[2], "   Git did not answer for this commit.");

    std::fs::write(config, original).unwrap();
    history.key(Key::Char('r'));
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "start").contains("▾"));
    assert!(rows[2].contains("page.txt"), "{rows:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_commit_with_unrepresentable_names_reports_a_partial_file_list() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let f = Fixture::new();
    f.write("page\u{fffd}.txt", "valid path\n");
    std::fs::write(f.root.join(OsStr::from_bytes(b"page\xff.txt")), "raw path\n").unwrap();
    f.commit("two files");

    let mut history = open(&f);
    history.key(Key::Enter);
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "two files").ends_with("2 files"), "{rows:?}");
    assert!(rows.iter().any(|row| row.contains("Some file names cannot be shown.")), "{rows:?}");
    assert_eq!(rows.iter().filter(|r| r.contains("page\u{fffd}.txt")).count(), 1);
    assert_eq!(read_next(&mut history, "page\u{fffd}.txt")[1], " 1 + valid path");
}

#[test]
fn opening_a_merge_at_the_bottom_shows_its_first_file() {
    let f = Fixture::new();
    commit(&f, "base");
    f.git(&["branch", "topic"]);
    f.write("main.txt", "main\n");
    f.commit("main work");
    f.git(&["switch", "-q", "topic"]);
    f.write("topic.txt", "topic\n");
    f.commit("topic work");
    f.git(&["switch", "-q", "main"]);
    f.git(&["merge", "-q", "--no-ff", "-m", "merge topic", "topic"]);
    commit(&f, "later");
    let mut history = open(&f);
    draw(&mut history, 40, 2);
    history.key(Key::Down);
    history.key(Key::Enter);
    let rows = draw(&mut history, 40, 2).text();
    assert!(rows[0].contains("merge topic"), "{rows:?}");
    assert!(rows[1].contains("topic.txt") && rows[1].ends_with("+1"), "{rows:?}");

    let rows = read_next(&mut history, "topic.txt");
    assert_eq!(rows[1], " 1 + topic");
    assert!(!rows.iter().any(|row| row.contains("main work")));
}

#[test]
fn an_empty_commit_opened_at_the_edge_shows_why_it_has_no_files() {
    let f = Fixture::new();
    commit(&f, "first");
    commit(&f, "second");
    let mut history = open(&f);
    draw(&mut history, 40, 2);
    history.key(Key::Down);
    history.key(Key::Enter);
    let rows = draw(&mut history, 40, 2).text();
    assert!(rows[0].contains("first") && rows[1].contains("No files changed."), "{rows:?}");
}

#[test]
fn right_and_l_open_the_selected_commit_and_left_and_h_close_it() {
    let f = Fixture::new();
    f.write("first.txt", "first file\n");
    f.commit("first");
    commit(&f, "second");
    commit(&f, "third");
    let mut history = open(&f);
    draw(&mut history, 40, 2);
    history.key(Key::Char('j'));
    history.key(Key::Char('j'));
    assert!(active_row(&draw(&mut history, 40, 2), "first"));

    for (open, close) in [(Key::Char('l'), Key::Char('h')), (Key::Right, Key::Left)] {
        assert_eq!(history.key(open), After::Stay);
        let screen = draw(&mut history, 40, 2);
        assert!(active_row(&screen, "first") && screen.text()[1].contains("first.txt"));
        assert_eq!(history.key(open), After::Ignored);
        assert_eq!(history.key(close), After::Stay);
        assert!(!draw(&mut history, 40, 2).text().iter().any(|row| row.contains("first.txt")));
    }
}

#[test]
fn right_on_the_last_subject_page_opens_files_even_after_a_resize() {
    let f = Fixture::new();
    commit(&f, "first chapter second chapter final chapter");
    let mut history = open(&f);
    assert!(draw(&mut history, 21, 4).text()[3].ends_with('→'));

    assert_eq!(history.key(Key::Char('l')), After::Stay);
    assert!(draw(&mut history, 21, 4).text()[3].contains("↳ second chapter"));
    assert_eq!(history.open_index(), None);

    draw(&mut history, 21, 8);
    assert_eq!(history.key(Key::Right), After::Stay);
    let screen = draw(&mut history, 21, 8);
    assert!(active_row(&screen, "first chapter"));
    assert!(screen.text().iter().any(|row| row.contains("No files changed.")));
    assert_eq!(history.open_index(), Some(0));

    assert_eq!(history.key(Key::Char('l')), After::Stay);
    let rows = draw(&mut history, 21, 8).text();
    assert!(rows[5].contains("↳ first chapter") && rows[7].contains("final chapter"), "{rows:?}");
}

#[test]
fn a_two_row_focused_pane_keeps_the_open_commit_preview_visible() {
    let f = Fixture::new();
    commit(&f, "first chapter second chapter final chapter");
    commit(&f, "newer");
    let mut history = open(&f);
    draw(&mut history, 21, 2);
    history.key(Key::Down);
    assert!(draw(&mut history, 21, 2).text()[1].contains("↳ first chapter"));

    history.key(Key::Enter);
    let screen = draw(&mut history, 21, 2);
    let rows = screen.text();
    assert!(screen.bar_at(0) && rows[0].contains("first chapter"), "{rows:?}");
    assert!(rows[1].contains("No files changed."), "{rows:?}");

    history.key(Key::Left);
    assert!(draw(&mut history, 21, 2).text()[1].contains("↳ first chapter"));
}

#[test]
fn a_subject_peek_keeps_the_preview_below_a_keyboard_opened_commit() {
    let f = Fixture::new();
    commit(&f, "first chapter second chapter final chapter");
    commit(&f, "newer");
    let mut history = open(&f);
    draw(&mut history, 25, 4);
    history.key(Key::Down);
    history.key(Key::Enter);
    let rows = draw(&mut history, 25, 4).text();
    assert!(rows[1].contains("first chapter") && rows[2].contains("No files changed."), "{rows:?}");
    assert!(rows[3].contains("↳"), "{rows:?}");
}

#[test]
fn the_newest_commit_preview_can_scroll_past_the_uncommitted_row() {
    let f = Fixture::new();
    commit(&f, "first");
    f.write("a.txt", "a\n");
    f.write("b.txt", "b\n");
    f.commit("both files");
    f.write("pending.txt", "still editing\n");
    let mut history = open(&f);
    let rows = draw(&mut history, 40, 4).text();
    assert!(rows[1].contains("to commit"), "{rows:?}");
    history.key(Key::Enter);
    let rows = draw(&mut history, 40, 4).text();
    assert!(rows[1].contains("both files") && rows[3].contains("b.txt"), "{rows:?}");
}

#[test]
fn scrolling_keeps_the_cursor_on_screen() {
    let f = Fixture::new();
    for i in 1..=8 {
        commit(&f, &format!("commit {i}"));
    }
    let mut history = open(&f);
    for (key, subject) in [
        (Key::Home, "commit 8"),
        (Key::PgDn, "commit 6"),
        (Key::PgDn, "commit 4"),
        (Key::WheelDown, "commit 1"),
        (Key::Up, "commit 2"),
        (Key::Home, "commit 8"),
    ] {
        draw(&mut history, 40, 4);
        history.key(key);
        let screen = draw(&mut history, 40, 4);
        let rows = screen.text();
        let y = rows.iter().position(|row| row.contains(subject)).expect(subject);
        assert!(screen.bar_at(y), "{rows:?}");
    }
}

#[test]
fn the_history_cap_note_appears_only_after_overflow_and_never_takes_the_cursor() {
    let f = Fixture::new();
    // Generate a linear history without spawning a process for each commit.
    let mut git = Command::new("git");
    crate::fixture::isolate_git(&mut git);
    let mut import = git.current_dir(&f.root).args(["fast-import", "--quiet"]).stdin(Stdio::piped()).spawn().unwrap();
    let mut stream = BufWriter::new(import.stdin.take().unwrap());
    for i in 1..=300 {
        write!(
            stream,
            "commit refs/heads/main\ncommitter Milo Test <test@example.com> 981173106 +0000\n\
             data <<MSG\ncommit {i}: a subject long enough to wrap in the history pane\nMSG\n\n"
        )
        .unwrap();
    }
    stream.flush().unwrap();
    drop(stream);
    assert!(import.wait().unwrap().success());

    let note = "Older commits not shown.";
    let mut history = open(&f);
    history.key(Key::Char('G'));
    let screen = draw(&mut history, 40, 5);
    assert_eq!(history.entries.len(), 300);
    assert!(active_row(&screen, "commit 1:"));
    assert!(!screen.text().iter().any(|row| row.contains(note)));

    commit(&f, "new tip");
    history.key(Key::Char('r'));
    history.key(Key::Char('G'));
    let screen = draw(&mut history, 28, 2);
    assert_eq!(history.entries.len(), 300);
    assert!(active_row(&screen, "commit 2:"));
    assert!(screen.text()[1].contains(note));
    assert!(!screen.bar_at(1));

    let now = Instant::now();
    for key in [Key::Down, Key::Click(4, 1), Key::Click(4, 1)] {
        history.input(key, now);
    }
    assert!(active_row(&draw(&mut history, 28, 2), "commit 2:"));
    assert!(history.open.is_none() && history.reading.is_none());

    f.git(&["switch", "-q", "-c", "short", "HEAD~289"]);
    history.key(Key::Char('r'));
    history.key(Key::Char('G'));
    let screen = draw(&mut history, 40, 5);
    assert_eq!(history.entries.len(), 12);
    assert!(active_row(&screen, "commit 1:"));
    assert!(!screen.text().iter().any(|row| row.contains(note)));
}

#[test]
fn switching_branches_does_not_mark_existing_commits_as_arrivals() {
    let f = Fixture::new();
    commit(&f, "original");
    let mut history = open(&f);
    f.git(&["switch", "--orphan", "other"]);
    commit(&f, "unrelated");
    for branch in ["other", "main"] {
        f.git(&["switch", branch]);
        history.check();
        let rows = draw(&mut history, 65, 8).text();
        let subject = if branch == "main" { "original" } else { "unrelated" };
        let row = rows.iter().find(|row| row.contains(subject)).unwrap();
        assert!(!row.starts_with('•'), "{row}");
    }
}

#[test]
fn moving_between_detached_commits_does_not_mark_arrivals() {
    let f = Fixture::new();
    commit(&f, "older");
    commit(&f, "already existed");
    f.git(&["switch", "--detach", "HEAD~1"]);
    let mut history = open(&f);
    f.git(&["switch", "--detach", "main"]);
    history.check();
    let rows = draw(&mut history, 65, 8).text();
    let row = rows.iter().find(|row| row.contains("already existed")).unwrap();
    assert!(!row.starts_with('•'), "{row}");
}

#[test]
fn a_commit_that_lands_while_open_appears_marked_on_check() {
    let f = Fixture::new();
    let mut history = open(&f);
    assert!(draw(&mut history, 65, 8).text().iter().any(|row| row.contains("No commits yet.")));
    commit(&f, "arrived");
    assert!(history.check());
    let screen = draw(&mut history, 65, 8);
    let rows = screen.text();
    let y = rows.iter().position(|row| row.contains("arrived")).unwrap();
    assert!(rows[y].starts_with("•● arrived"), "{rows:?}");
    assert!(screen.bar_at(y));
}

#[test]
fn short_and_narrow_panes_spend_their_space_on_commits() {
    let f = Fixture::new();
    commit(&f, "older");
    f.push();
    commit(&f, "newer");
    f.write("uncommitted", "uncommitted\n");
    let mut history = open(&f);
    let short = draw(&mut history, 65, 2).text();
    assert!(short[0].contains("newer") && short[1].contains("older"), "{short:?}");
    let narrow = draw(&mut history, 22, 12).text();
    assert!(narrow[0].starts_with(" project  main") && narrow[0].ends_with("↑1"), "{narrow:?}");
    assert_eq!(narrow[1], " ○ 1 file to commit");
    assert!(narrow[2].contains("newer"));
}

#[test]
fn ten_columns_still_show_the_commit_and_its_file() {
    let f = Fixture::new();
    f.write("a", "notes\n");
    f.commit("notes");
    let mut history = open(&f);
    assert!(active_row(&draw(&mut history, 10, 4), "notes"));
    history.key(Key::Enter);
    assert!(draw(&mut history, 10, 4).text()[1].starts_with("   │ • a"));
}

#[test]
fn an_unreadable_history_does_not_look_empty_at_one_row() {
    let f = Fixture::new();
    commit(&f, "first");
    f.write(".git/index", "corrupt index");
    let mut history = open(&f);
    assert!(draw(&mut history, 40, 1).text()[0].contains("Git did not answer."));
}

#[test]
fn a_narrow_heading_names_the_git_error() {
    let f = Fixture::new();
    commit(&f, "first");
    f.write(".git/index", "corrupt index");
    let mut history = open(&f);
    assert_eq!(draw(&mut history, 24, 12).text()[0], " project      git error");
}

#[test]
fn setting_the_remote_default_branch_updates_a_clean_timeline() {
    let f = Fixture::new();
    commit(&f, "already pushed");
    f.push();
    f.git(&["remote", "set-head", "origin", "-d"]);
    f.git(&["switch", "-q", "-c", "topic", "--no-track"]);
    commit(&f, "not pushed");
    let mut history = open(&f);
    let rows = draw(&mut history, 40, 8).text();
    assert!(!rows.iter().any(|row| row.contains("── on origin")), "{rows:?}");
    f.git(&["remote", "set-head", "origin", "main"]);
    assert!(history.check());
    let rows = draw(&mut history, 40, 8).text();
    assert!(rows[2].contains("── on origin") && rows[3].contains("already pushed"), "{rows:?}");
}

#[cfg(unix)]
#[test]
fn a_project_name_can_contain_a_newline() {
    let mut f = Fixture::new();
    let root = f.root.with_file_name("line\nbreak");
    std::fs::rename(&f.root, &root).unwrap();
    f.root = root;
    commit(&f, "first in this project");
    let mut history = open(&f);
    let rows = draw(&mut history, 50, 8).text();
    assert!(rows[0].contains("linebreak") && rows[1].contains("first in this project"), "{rows:?}");
}

#[test]
fn a_plain_folder_says_it_is_not_a_git_project() {
    let f = Fixture::folder();
    f.write("page.txt", "a file\n");
    let mut history = open(&f);
    assert!(history.check());
    assert_eq!(draw(&mut history, 40, 3).text(), [" Not a Git project.", "", ""]);
}

#[test]
fn a_plain_folder_history_promotes_on_explicit_refresh() {
    let f = Fixture::folder();
    let mut history = open(&f);
    f.git(&["init", "-q", "--template=", "-b", "main"]);
    commit(&f, "first in the new repository");

    assert_eq!(history.key(Key::Char('r')), After::Stay);
    let rows = draw(&mut history, 50, 8).text();
    assert!(rows[0].starts_with(" project  main"), "{rows:?}");
    assert!(rows[1].contains("first in the new repository"), "{rows:?}");
}

#[test]
fn a_narrow_focus_peek_wraps_the_subject_and_restores_the_same_list_on_blur() {
    let f = Fixture::new();
    let subject = "fix: preserve 界é input across narrow rails";
    commit(&f, subject);
    for i in 1..=9 {
        commit(&f, &format!("newer {i}"));
    }
    let mut history = open(&f);
    draw(&mut history, 21, 8);
    history.key(Key::End);
    history.key(Key::Focus(false));
    let before = draw(&mut history, 21, 8).text();
    assert!(before.iter().any(|line| line.contains("fix: preserve")) && !before.join("\n").contains("narrow rails"));

    assert_eq!(history.key(Key::Focus(true)), After::Stay);
    let focused = draw(&mut history, 21, 8);
    assert!(active_row(&focused, "fix: preserve"));
    let rows = focused.text();
    let start = rows.iter().position(|row| row.contains('↳')).unwrap();
    let detail =
        rows[start..].iter().map(|row| row.trim().trim_start_matches('↳').trim()).collect::<Vec<_>>().join(" ");
    assert_eq!(detail, subject);
    history.key(Key::Click(4, start));
    assert_eq!(history.open_index(), None);

    history.key(Key::Focus(false));
    assert_eq!(draw(&mut history, 21, 8).text(), before);
}

#[test]
fn a_phone_width_focus_peek_wraps_a_subject_its_row_cuts_off() {
    let f = Fixture::new();
    let subject = "Explain how to reset a forgotten password from the sign-in screen";
    commit(&f, subject);
    commit(&f, "Fix crash");
    let mut history = open(&f);
    history.key(Key::Focus(true));
    history.key(Key::End);
    for width in [45, 60] {
        let rows = draw(&mut history, width, 14).text();
        let start = rows.iter().position(|row| row.contains('↳')).unwrap_or_else(|| panic!("{rows:?}"));
        let detail = rows[start..]
            .iter()
            .map(|row| row.trim().trim_start_matches('↳').trim())
            .take_while(|row| !row.contains("help"));
        assert_eq!(detail.collect::<Vec<_>>().join(" "), subject, "{rows:?}");
    }
    // A subject that fits its row, or a wider pane, keeps the whole list.
    assert!(!draw(&mut history, 80, 14).text().iter().any(|row| row.contains('↳')));
    history.key(Key::Home);
    let rows = draw(&mut history, 45, 14).text();
    assert!(rows.iter().any(|row| row.contains("Fix crash")) && !rows.iter().any(|row| row.contains('↳')), "{rows:?}");
}

#[test]
fn a_phone_width_peek_wraps_exactly_the_subjects_their_rows_cut_off() {
    let f = Fixture::new();
    // Every fixture commit has the same time, so only the top row shows an age.
    let fits = "Explain how to reset a forgotten password from sign-in";
    commit(&f, fits);
    let expanded = "Move the reset link below the sign-in form now";
    f.write("page.txt", "v1\n");
    f.commit(expanded);
    let mut history = open(&f);
    history.key(Key::Focus(true));

    // An expanded commit's object ID and file count leave its subject 39 of 60 columns.
    history.key(Key::Enter);
    let rows = draw(&mut history, 60, 14).text();
    assert!(row(&rows, "Move the reset").contains('…'), "{rows:?}");
    assert_eq!(row(&rows, "↳").trim(), format!("↳ {expanded}"), "{rows:?}");

    // A row with no age to show has room for a subject the age would have cut.
    history.key(Key::Enter);
    history.key(Key::End);
    let rows = draw(&mut history, 60, 14).text();
    assert!(row(&rows, "Explain how").trim_end().ends_with(fits), "{rows:?}");
    assert!(!rows.iter().any(|row| row.contains('↳')), "{rows:?}");
}

#[test]
fn a_narrow_subject_peek_keeps_clicked_files_under_the_pointer() {
    let f = Fixture::new();
    for name in ['a', 'b', 'c', 'd', 'e', 'f'] {
        f.write(&format!("{name}.txt"), &format!("stored {name}\n"));
    }
    f.commit("first chapter second chapter final chapter");

    for (already_focused, y, name, peek_rows) in [(false, 7, 'f', 0), (false, 6, 'e', 1), (true, 2, 'd', 3)] {
        let mut history = open(&f);
        draw(&mut history, 21, 8);
        history.key(Key::Enter);
        history.key(if already_focused { Key::End } else { Key::Focus(false) });
        let file = format!("{name}.txt");
        let before = draw(&mut history, 21, 8).text();
        assert!(before[y].contains(&file), "{before:?}");

        // Focus and the first click can be received before a new frame.
        history.key(Key::Focus(true));
        let now = Instant::now();
        history.input(Key::Click(6, y), now);
        let selected = draw(&mut history, 21, 8);
        let rows = selected.text();
        assert!(rows[y].contains(&file) && selected.bar_at(y), "{rows:?}");
        assert_eq!(rows.iter().position(|line| line.contains('↳')), (peek_rows > 0).then_some(8 - peek_rows));

        history.input(Key::Click(6, y), now + std::time::Duration::from_millis(1));
        assert_eq!(draw(&mut history, 21, 8).text()[1], format!(" 1 + stored {name}"));
    }
}

#[test]
fn new_commits_only_take_the_selection_when_following_at_the_tip() {
    let f = Fixture::new();
    for i in 0..8 {
        commit(&f, &format!("older {i}"));
    }
    commit(&f, "first tip");
    let mut parked = open(&f);
    let mut following = open(&f).with_follow_new(true);
    let before = draw(&mut parked, 21, 5).text();

    commit(&f, "second tip");
    assert!(parked.check() && following.check());
    assert_eq!(draw(&mut parked, 21, 5).text(), before);
    assert!(active_row(&draw(&mut following, 21, 5), "second tip"));

    following.key(Key::Enter);
    commit(&f, "third tip");
    assert!(following.check());
    assert!(active_row(&draw(&mut following, 21, 5), "second tip"));
    assert_eq!(following.open_index(), Some(1));

    following.key(Key::Home);
    commit(&f, "fourth tip");
    assert!(following.check());
    assert!(active_row(&draw(&mut following, 21, 5), "fourth tip"));
}

#[test]
fn history_uses_text_git_marks_and_respects_the_file_icon_preference() {
    let f = Fixture::new();
    commit(&f, "pushed commit");
    f.push();
    f.write("page.txt", "committed text\n");
    f.commit("local commit");
    f.write("pending.txt", "work in progress\n");
    let mut history =
        open(&f).with_appearance(&Preferences { icons: IconMode::Off, text_git_marks: true, ..Preferences::default() });
    draw(&mut history, 40, 8);
    history.key(Key::Enter);
    let rows = draw(&mut history, 40, 8).text();
    assert!(row(&rows, "to commit").starts_with(" C"));
    assert!(row(&rows, "local commit").starts_with(" P"));
    assert!(row(&rows, "pushed commit").starts_with(" ="));
    assert!(row(&rows, "page.txt").starts_with("   │ page.txt"));
}

#[test]
fn an_oversized_subject_pages_then_opens_files_without_moving_the_commit_cursor() {
    let f = Fixture::new();
    commit(&f, "first chapter second chapter final chapter");
    let mut history = open(&f);
    let screen = draw(&mut history, 21, 4);
    assert!(screen.text()[3].contains("↳ first chapter") && screen.text()[3].ends_with('→'));

    for (key, tail) in [(Key::Right, "second chapter"), (Key::Char('l'), "final chapter")] {
        assert_eq!(history.key(key), After::Stay);
        let screen = draw(&mut history, 21, 4);
        assert!(screen.text()[3].contains(&format!("↳ {tail}")));
        assert!(active_row(&screen, "first chapter"));
        assert_eq!(history.open_index(), None);
    }
    assert_eq!(history.key(Key::Right), After::Stay);
    let screen = draw(&mut history, 21, 4);
    assert!(active_row(&screen, "first chapter"));
    assert!(screen.text().iter().any(|row| row.contains("No files changed.")));
}

#[test]
fn history_shows_distinct_file_names_before_optional_details() {
    let f = Fixture::new();
    for path in ["notes-a.txt", "notes-b.txt", "名前-notes-é-long.txt"] {
        f.write(path, "before\n");
    }
    f.commit("before");
    for path in ["notes-a.txt", "notes-b.txt", "名前-notes-é-long.txt"] {
        f.write(path, "after\n");
    }
    f.commit("after");
    let mut history = open(&f).with_appearance(&Preferences { icons: IconMode::Plain, ..Preferences::default() });
    draw(&mut history, 28, 14);
    history.key(Key::Enter);

    let narrow = draw(&mut history, 28, 14).text();
    for name in ["notes-a.txt", "notes-b.txt"] {
        assert!(row(&narrow, name).contains("edited"));
        assert!(!row(&narrow, name).contains("+1"));
    }
    let name_only = draw(&mut history, 27, 14).text();
    assert!(!row(&name_only, "名前-notes-é-long.txt").contains("edited"));
    let wide = draw(&mut history, 36, 14).text();
    for name in ["notes-a.txt", "notes-b.txt"] {
        assert!(row(&wide, name).contains("edited +1 −1"));
    }
}

/// The descriptor of the read that is running, if one is.
fn reading(history: &History) -> Option<crate::sys::RawFd> {
    history.listing.as_ref().map(listing::Listing::fd)
}

/// Lets the read that is running finish. The next frame takes its result.
fn arrive(history: &History) {
    let mut ready =
        [crate::sys::pollfd { fd: reading(history).expect("a read"), events: crate::sys::POLLIN, revents: 0 }];
    assert_eq!(crate::term::wait_ready(&mut ready, 30_000), 1, "Git did not list the commit's files");
    history.listing_releases.as_ref().unwrap().fetch_add(1, Ordering::Relaxed);
}

/// Two commits, newest first: one that added `newer.txt`, one that added `older.txt`.
fn impatient(f: &Fixture) -> History {
    f.write("older.txt", "one\n");
    f.commit("older");
    f.write("newer.txt", "one\ntwo\n");
    f.commit("newer");
    open(f).impatient(Arc::new(AtomicUsize::new(0)))
}

#[test]
fn a_commit_still_being_read_says_so_takes_the_next_key_and_then_shows_its_files() {
    let f = Fixture::new();
    let mut history = impatient(&f);
    assert_eq!(history.key(Key::Enter), After::Stay);
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "newer").contains("▾"));
    let opened = rows.iter().position(|row| row.contains("newer")).unwrap();
    assert_eq!(rows[opened + 1].trim(), "Reading files…");

    assert_eq!(history.key(Key::Down), After::Stay);
    assert!(active_row(&draw(&mut history, 65, 12), "older"));
    assert_eq!(history.next_frame(), Some(LISTING_LOOK), "the loop is asked to look again without a key");

    arrive(&history);
    let screen = draw(&mut history, 65, 12);
    assert_eq!(history.next_frame(), None);
    let rows = screen.text();
    assert!(row(&rows, "newer.txt").contains("+2"), "{rows:?}");
    assert!(!rows.iter().any(|row| row.contains("Reading files")), "{rows:?}");
    assert!(active_row(&screen, "older"), "the cursor stays where the key left it");
}

#[test]
fn files_read_for_one_commit_are_never_shown_under_the_commit_opened_meanwhile() {
    let f = Fixture::new();
    let mut history = impatient(&f);
    history.key(Key::Enter);
    history.key(Key::Down);
    history.key(Key::Enter);
    // A descriptor's number can be used again, so name the commit being read.
    let read = history.listing.as_ref().map(|listing| listing.hash.as_str());
    assert_eq!(read, Some(history.entries[0].commit.hash.as_str()), "one read at a time");

    // The newer commit's files arrive while the older one is open.
    arrive(&history);
    let rows = draw(&mut history, 65, 12).text();
    assert!(row(&rows, "older").contains("▾") && rows.iter().any(|row| row.contains("Reading files")), "{rows:?}");
    assert!(!rows.iter().any(|row| row.contains(".txt")), "{rows:?}");

    arrive(&history);
    let rows = draw(&mut history, 65, 12).text();
    assert!(rows.iter().any(|row| row.contains("older.txt")), "{rows:?}");
    assert!(!rows.iter().any(|row| row.contains("newer.txt")), "{rows:?}");

    // What was read for the commit that was closed is kept for it, not read again.
    history.key(Key::Up);
    history.key(Key::Enter);
    assert!(reading(&history).is_none());
    let rows = draw(&mut history, 65, 12).text();
    assert!(rows.iter().any(|row| row.contains("newer.txt")), "{rows:?}");
}

#[test]
fn files_follow_their_commit_when_another_lands_while_they_are_read() {
    let f = Fixture::new();
    let mut history = impatient(&f);
    history.key(Key::Enter);
    f.write("landed.txt", "one\n");
    f.commit("landed");
    assert!(history.check());
    while reading(&history).is_some() {
        arrive(&history);
        draw(&mut history, 65, 12);
    }
    let rows = draw(&mut history, 65, 12).text();
    let opened = rows.iter().position(|row| row.contains("newer") && row.contains("▾")).expect("the open commit");
    assert!(rows[opened + 1].contains("newer.txt"), "{rows:?}");
    assert!(!rows.iter().any(|row| row.contains("landed.txt") || row.contains("Reading files")), "{rows:?}");
}
