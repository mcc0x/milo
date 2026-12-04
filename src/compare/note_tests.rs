//! Notes on a branch review: what they are anchored to and what they leave alone.

use super::tests::{diverged, numbered, rev, screen};
use super::*;
use crate::fixture::Fixture;
use crate::keys::Key;
use crate::pane::{After, Pane};

fn typed(pane: &mut Compare, text: &str) {
    for ch in text.chars() {
        assert_eq!(pane.key(Key::Char(ch)), After::Stay, "{ch:?} was not taken as text");
    }
}

/// Picks from where the cursor starts, writes the words and keeps the note.
pub(super) fn note(pane: &mut Compare, text: &str) {
    screen(pane, 80, 20);
    pane.key(Key::Char('i'));
    pane.key(Key::Enter);
    typed(pane, text);
    pane.key(Key::Enter);
}

/// Picks the line with these words, holds a range down to the one with 'to' and writes the words.
pub(super) fn note_lines(pane: &mut Compare, from: &str, to: &str, text: &str) {
    screen(pane, 80, 40);
    pane.key(Key::Char('i'));
    let at = |pane: &mut Compare, words: &str| {
        for _ in 0..80 {
            let rows = screen(pane, 80, 40);
            if rows.iter().any(|row| row.trim_end_matches(['▐', ' ']).ends_with(words) && row.contains('›')) {
                return;
            }
            pane.key(Key::Down);
        }
        panic!("no line {words:?}: {:#?}", screen(pane, 80, 40));
    };
    at(pane, from);
    pane.key(Key::Char('v'));
    at(pane, to);
    pane.key(Key::Enter);
    typed(pane, text);
    pane.key(Key::Enter);
}

fn git_show(f: &Fixture, spec: &str) -> Vec<String> {
    let mut command = std::process::Command::new(&*crate::git::run::GIT);
    crate::fixture::isolate_git(&mut command);
    let out = command.arg("-C").arg(&f.root).args(["show", spec]).output().unwrap();
    assert!(out.status.success(), "{spec}");
    String::from_utf8(out.stdout).unwrap().lines().map(str::to_owned).collect()
}

/// A branch that renames a file and rewrites a line of it, a line shifting every line after it.
pub(super) fn renamed() -> Fixture {
    let f = Fixture::new();
    f.write("src/old_name.rs", &numbered(1..=30, &[(3, "fn old_three() {}")]));
    f.commit("start");
    f.git(&["checkout", "-q", "-b", "feature"]);
    f.git(&["mv", "src/old_name.rs", "src/new_name.rs"]);
    let moved = numbered(1..=30, &[(3, "fn new_three() {}")]).replace("line 4\n", "an added line\nline 4\n");
    f.write("src/new_name.rs", &moved);
    f.commit("rename and edit");
    f
}

#[test]
fn a_removed_line_is_the_merge_bases_and_an_added_line_the_tips_each_with_its_own_text() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    note_lines(&mut pane, "line 80", "line 80 on the branch", "was this meant?");
    let anchor = &pane.taking().anchors()[0];
    let [old, new] = anchor.spans.as_slice() else { panic!("{anchor:?}") };
    assert_eq!((old.side, old.path.as_str(), old.revision.as_str()), (Side::Old, "deep.txt", &*rev(&f, "main~1")));
    assert_eq!((new.side, new.path.as_str(), new.revision.as_str()), (Side::New, "deep.txt", &*rev(&f, "feature")));
    assert_eq!((old.first, old.last, new.first, new.last), (80, 80, 80, 80));
    assert_eq!(old.blob.as_deref(), Some(&*rev(&f, "main~1:deep.txt")));
    assert_eq!(new.blob.as_deref(), Some(&*rev(&f, "feature:deep.txt")));
    let text = pane.taking().text().unwrap();
    assert!(
        text.contains(&format!("old side: deep.txt, removed line 80, at merge base {}", rev(&f, "main~1"))),
        "{text}"
    );
    assert!(text.contains(&format!("new side: deep.txt, line 80, at tip {}", rev(&f, "feature"))), "{text}");
    assert!(text.contains("-line 80") || text.contains("- line 80"), "{text}");
    assert!(text.contains("+ line 80 on the branch"), "{text}");
    assert!(!text.contains("uncommitted line 1"), "the checkout's own edit is not the source: {text}");
    let old_text = &git_show(&f, &format!("{}:deep.txt", rev(&f, "main~1")))[79];
    let new_text = &git_show(&f, &format!("{}:deep.txt", rev(&f, "feature")))[79];
    assert_ne!(old_text, new_text);
    assert!(text.contains(&format!("80 - {old_text}")) && text.contains(&format!("80 + {new_text}")), "{text}");
}

#[test]
fn a_line_after_a_deletion_is_numbered_by_the_side_it_is_read_on() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("trim.txt")).unwrap();
    // The deleted lines 40-42 are removed; the tip's line 40 is the old line 43.
    note_lines(&mut pane, "line 42", "line 42", "deleted");
    note_lines(&mut pane, "line 43", "line 43", "kept, moved up");
    let [removed, kept] = pane.taking().anchors() else { panic!() };
    assert_eq!(removed.spans.len(), 1);
    assert_eq!((removed.spans[0].side, removed.spans[0].first), (Side::Old, 42));
    assert_eq!(removed.spans[0].revision, rev(&f, "main~1"));
    assert_eq!((kept.spans[0].side, kept.spans[0].first), (Side::New, 40));
    assert_eq!(kept.spans[0].revision, rev(&f, "feature"));
    assert_eq!(git_show(&f, &format!("{}:trim.txt", rev(&f, "feature")))[39], "line 43");
}

#[test]
fn a_renamed_file_is_named_by_its_old_path_on_the_old_side_only() {
    let f = renamed();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("src/new_name.rs")).unwrap();
    note_lines(&mut pane, "fn old_three() {}", "fn new_three() {}", "renamed and changed");
    let anchor = &pane.taking().anchors()[0];
    assert_eq!(anchor.file.from.as_deref(), Some("src/old_name.rs"));
    let paths: Vec<_> = anchor.spans.iter().map(|span| (span.side, span.path.as_str())).collect();
    assert_eq!(paths, [(Side::Old, "src/old_name.rs"), (Side::New, "src/new_name.rs")]);
    let text = pane.taking().text().unwrap();
    assert!(text.contains("old side: src/old_name.rs, removed line 3, at merge base "), "{text}");
    assert!(text.contains("new side: src/new_name.rs, line 3, at tip "), "{text}");
    assert!(!f.root.join("src/old_name.rs").exists(), "the checkout has no file by the old name to fall back on");
}

#[test]
fn a_moved_branch_leaves_the_note_on_the_commits_it_was_written_against() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    note(&mut pane, "check this");
    let before = pane.taking().anchors()[0].clone();
    let before_text = pane.taking().text().unwrap();
    pane.key(Key::Char('q'));
    f.write("deep.txt", &numbered(1..=120, &[(1, "a new first line"), (80, "line 80 on the branch")]));
    f.commit("move the tip");
    f.git(&["checkout", "-q", "main"]);
    f.write("main-only.txt", "main moved again\n");
    f.commit("base moves too");
    f.git(&["checkout", "-q", "feature"]);
    pane.key(Key::Char('r'));
    let rows = screen(&mut pane, 100, 20);
    assert!(rows.iter().any(|row| row.contains("1 note keeps the commits it was written on")), "{rows:#?}");
    assert_eq!(pane.taking().anchors()[0], before);
    assert_eq!(pane.taking().text().unwrap(), before_text);
    assert!(pane.taking().text().unwrap().contains(&rev(&f, "feature~1")));
    let deep = pane.files.files.iter().position(|file| file.path == "deep.txt").unwrap();
    pane.cursor = deep;
    pane.key(Key::Enter);
    let rows = screen(&mut pane, 80, 20);
    assert!(!rows[1..].iter().any(|row| row.starts_with('•')), "a detached note marks no line: {rows:#?}");
    assert_eq!(pane.taking().anchors()[0], before, "reading again does not move it");
}

#[test]
fn a_file_that_leaves_the_comparison_keeps_its_note_and_marks_nothing() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("added.txt")).unwrap();
    note(&mut pane, "why a new file");
    pane.key(Key::Char('q'));
    f.git(&["rm", "-q", "added.txt"]);
    f.commit("take it back out");
    pane.key(Key::Char('r'));
    assert!(pane.files.files.iter().all(|file| file.path != "added.txt"));
    assert_eq!(pane.taking().detached(&pane.comparison, &pane.files), 1);
    assert!(pane.taking().text().unwrap().contains("new side: added.txt, line 1"));
}

#[test]
fn a_noted_line_is_marked_while_the_comparison_holds_and_the_note_copies_whole() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    note(&mut pane, "marked");
    let rows = screen(&mut pane, 80, 20);
    assert!(rows[1..].iter().any(|row| row.starts_with('•')), "{rows:#?}");
    assert!(rows[19].contains("p 1 note"), "{rows:#?}");
    pane.key(Key::Char('p'));
    let rows = screen(&mut pane, 80, 20);
    assert!(rows.iter().any(|row| row.contains("Copied as")), "{rows:#?}");
    pane.key(Key::Char('y'));
    assert_eq!(pane.taking().waiting(), 0);
}

#[test]
fn typing_a_search_is_not_taken_for_note_keys() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    screen(&mut pane, 80, 20);
    pane.key(Key::Char('/'));
    assert!(pane.editing());
    typed(&mut pane, "ip");
    assert!(!pane.taking().active() && pane.taking().count() == 0);
    let rows = screen(&mut pane, 80, 20);
    assert!(rows.iter().any(|row| row.contains("ip")), "{rows:#?}");
}

#[test]
fn closing_with_notes_that_were_never_copied_asks_first() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    note(&mut pane, "keep");
    assert_eq!(pane.key(Key::Char('q')), After::Stay);
    assert_eq!(pane.key(Key::Char('q')), After::Stay);
    let rows = screen(&mut pane, 80, 20);
    assert!(rows[19].contains("1 note was not copied"), "{rows:#?}");
    assert_eq!(pane.key(Key::Char('n')), After::Stay);
    assert_eq!(pane.key(Key::Char('q')), After::Stay);
    assert_eq!(pane.key(Key::Char('y')), After::Leave);
}

#[test]
fn a_file_with_no_lines_to_note_says_so_and_a_narrow_terminal_still_shows_the_keys() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("logo.bin")).unwrap();
    screen(&mut pane, 80, 12);
    pane.key(Key::Char('i'));
    let rows = screen(&mut pane, 80, 12);
    assert!(rows.iter().any(|row| row.contains("No lines to note here")), "{rows:#?}");
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    let narrow = screen(&mut pane, 44, 10);
    assert!(narrow[9].contains("first change"), "the place keeps its room before the note keys: {narrow:#?}");
    let wide = screen(&mut pane, 80, 10);
    assert!(wide[9].contains("i note"), "{wide:#?}");
    pane.key(Key::Char('i'));
    pane.key(Key::Enter);
    for width in [14, 24, 40] {
        let rows = screen(&mut pane, width, 8);
        assert!(rows.iter().any(|row| row.contains("Note on")) || width < 20, "{width}: {rows:#?}");
    }
}

#[test]
fn notes_change_nothing_in_the_checkout() {
    let f = diverged();
    let index = std::fs::read(f.root.join(".git/index")).unwrap();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    note(&mut pane, "read only");
    pane.key(Key::Char('p'));
    pane.key(Key::Char('y'));
    assert_eq!(std::fs::read(f.root.join(".git/index")).unwrap(), index);
    assert_eq!(std::fs::read_to_string(f.root.join("scratch.txt")).unwrap(), "not committed\n");
}
