use std::process::Command;

use super::*;
use crate::fixture::{Fixture, isolate_git};
use crate::git::compare::Refusal;
use crate::keys::Key;
use crate::pane::{After, Pane};
use crate::screen::Screen;

pub(super) fn rev(f: &Fixture, name: &str) -> String {
    let mut command = Command::new(&*crate::git::run::GIT);
    isolate_git(&mut command);
    let out = command.arg("-C").arg(&f.root).args(["rev-parse", "--verify", name]).output().unwrap();
    assert!(out.status.success(), "{name}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

pub(super) fn numbered(lines: std::ops::RangeInclusive<u32>, changed: &[(u32, &str)]) -> String {
    lines
        .map(|n| {
            changed
                .iter()
                .find(|(at, _)| *at == n)
                .map_or_else(|| format!("line {n}\n"), |(_, text)| format!("{text}\n"))
        })
        .collect()
}

/// A feature branch cut from main, with main moved on since and uncommitted work
/// in the checkout: every kind of change a review has to tell apart.
pub(super) fn diverged() -> Fixture {
    let f = Fixture::new();
    f.write("deep.txt", &numbered(1..=120, &[]));
    f.write("trim.txt", &numbered(1..=60, &[]));
    f.write("gone.txt", "first\nsecond\nthird\n");
    f.write("moved.txt", "kept as it was\n");
    f.write("logo.bin", "PNG\0\u{1}\u{2}");
    f.write("main-only.txt", "base\n");
    f.commit("start");
    f.git(&["checkout", "-q", "-b", "feature"]);
    f.write("deep.txt", &numbered(1..=120, &[(80, "line 80 on the branch")]));
    f.write("trim.txt", &numbered(1..=60, &[]).replace("line 40\nline 41\nline 42\n", ""));
    f.write("added.txt", "one\ntwo\n");
    std::fs::remove_file(f.root.join("gone.txt")).unwrap();
    std::fs::rename(f.root.join("moved.txt"), f.root.join("renamed.txt")).unwrap();
    f.write("logo.bin", "PNG\0\u{3}\u{4}");
    f.commit("branch work");
    f.git(&["checkout", "-q", "main"]);
    f.write("main-only.txt", "main moved on\n");
    f.write("deep.txt", &numbered(1..=120, &[(5, "line 5 on main")]));
    f.commit("main work");
    f.git(&["checkout", "-q", "feature"]);
    f.write("deep.txt", &numbered(1..=120, &[(1, "uncommitted line 1"), (80, "line 80 on the branch")]));
    f.write("scratch.txt", "not committed\n");
    f
}

fn opened(f: &Fixture) -> (Repo, Comparison, ComparedFiles) {
    let repo = Repo::open(&f.root).unwrap();
    let comparison = Comparison::pin(&repo, "main", CHECKOUT, Mode::Branch).unwrap();
    let files = comparison.files(&repo).unwrap();
    (repo, comparison, files)
}

fn file<'a>(files: &'a ComparedFiles, path: &str) -> &'a ComparedFile {
    files.files.iter().find(|file| file.path == path).unwrap_or_else(|| panic!("{path} in {files:?}"))
}

#[test]
fn a_diverged_branch_is_compared_from_its_merge_base_without_the_bases_later_work() {
    let f = diverged();
    let (_, comparison, files) = opened(&f);
    assert_eq!(comparison.base.hash, rev(&f, "main"));
    assert_eq!(comparison.base.reference.as_deref(), Some("refs/heads/main"));
    assert_eq!(comparison.tip.hash, rev(&f, "feature"));
    assert_eq!(comparison.old, rev(&f, "main~1"));
    let mut listed: Vec<(&str, Kind)> = files.files.iter().map(|file| (file.path.as_str(), file.kind)).collect();
    listed.sort();
    assert_eq!(
        listed,
        [
            ("added.txt", Kind::Added),
            ("deep.txt", Kind::Modified),
            ("gone.txt", Kind::Deleted),
            ("logo.bin", Kind::Modified),
            ("renamed.txt", Kind::Renamed),
            ("trim.txt", Kind::Modified),
        ]
    );
    let deep = file(&files, "deep.txt");
    assert_eq!((deep.add, deep.del), (1, 1), "neither main's line 5 nor the uncommitted line 1");
    assert_eq!(deep.new.as_ref().unwrap().id, rev(&f, "feature:deep.txt"));
    assert_eq!(deep.old.as_ref().unwrap().id, rev(&f, "main~1:deep.txt"));
    assert_eq!(file(&files, "renamed.txt").from.as_deref(), Some("moved.txt"));
    assert!(file(&files, "logo.bin").binary);
    assert!(file(&files, "added.txt").old.is_none() && file(&files, "gone.txt").new.is_none());
}

#[test]
fn each_file_opens_at_its_first_change_in_the_revision_it_is_in() {
    let f = diverged();
    let (repo, comparison, files) = opened(&f);
    let first = |path: &str| {
        let file = file(&files, path);
        first_change(file, &comparison.lines(&repo, file))
    };
    assert_eq!(first("deep.txt"), Ok(Place { side: Side::New, line: 80 }));
    assert_eq!(first("added.txt"), Ok(Place { side: Side::New, line: 1 }));
    assert_eq!(first("trim.txt"), Ok(Place { side: Side::Old, line: 40 }));
    assert_eq!(first("gone.txt"), Ok(Place { side: Side::Old, line: 1 }));
    assert_eq!(first("renamed.txt"), Err("Moved without changing a line."));
    assert_eq!(first("logo.bin"), Err("Not text, so there is no line to go to."));
    let deep = comparison.lines(&repo, file(&files, "deep.txt")).unwrap();
    assert!(deep.iter().all(|line| line.text != "uncommitted line 1" && line.text != "line 5 on main"));
    assert_eq!(comparison.describe(Place { side: Side::Old, line: 40 }), {
        format!("removed at line 40 of the merge base {}", &comparison.old[..7])
    });
}

#[test]
fn a_comparison_stays_on_the_commits_it_was_pinned_to() {
    let f = diverged();
    let (repo, comparison, files) = opened(&f);
    f.write("later.txt", "after the comparison\n");
    f.commit("later on the branch");
    assert_eq!(comparison.files(&repo).unwrap(), files);
    let again = Comparison::pin(&repo, "main", CHECKOUT, Mode::Branch).unwrap();
    assert_ne!(again.tip.hash, comparison.tip.hash);
    assert!(again.files(&repo).unwrap().files.iter().any(|file| file.path == "later.txt"));
}

#[test]
fn a_tip_already_in_the_base_has_nothing_to_review() {
    let f = diverged();
    let repo = Repo::open(&f.root).unwrap();
    let comparison = Comparison::pin(&repo, "feature", "main~1", Mode::Branch).unwrap();
    assert_eq!(comparison.empty_message(), "Nothing to review: the tip is already part of the base.");
    assert!(comparison.files(&repo).unwrap().files.is_empty());
}

#[test]
fn missing_unusable_and_ambiguous_names_are_refused_rather_than_guessed() {
    let f = diverged();
    let repo = Repo::open(&f.root).unwrap();
    let refused = |base: &str, tip: &str| Comparison::pin(&repo, base, tip, Mode::Branch).unwrap_err();
    assert_eq!(refused("nowhere", CHECKOUT), Refusal::Missing("nowhere".into()));
    for name in ["", "-p", "main..feature", "main...feature", "main\nfeature"] {
        assert_eq!(refused(name, CHECKOUT), Refusal::Unusable(name.into()), "{name:?}");
    }
    f.git(&["tag", "main", "main~1"]);
    assert_eq!(
        refused("main", CHECKOUT),
        Refusal::Ambiguous { name: "main".into(), references: vec!["refs/tags/main".into(), "refs/heads/main".into()] }
    );
    assert!(refused("main", CHECKOUT).to_string().contains("name one in full"));
    // Full names say which one is meant.
    assert_eq!(
        Comparison::pin(&repo, "refs/heads/main", CHECKOUT, Mode::Branch).unwrap().base.hash,
        rev(&f, "refs/heads/main")
    );
    // A suffix walks on from a reference, which must be one reference too.
    assert_eq!(
        refused("main~1", CHECKOUT),
        Refusal::Ambiguous { name: "main".into(), references: vec!["refs/tags/main".into(), "refs/heads/main".into()] }
    );
    assert_eq!(
        Comparison::pin(&repo, "refs/heads/main~1", CHECKOUT, Mode::Branch).unwrap().base.hash,
        rev(&f, "refs/heads/main~1")
    );
    // Two names for the same commit choose nothing.
    f.git(&["tag", "-d", "main"]);
    f.git(&["tag", "main", "refs/heads/main"]);
    assert_eq!(Comparison::pin(&repo, "main", CHECKOUT, Mode::Branch).unwrap().base.hash, rev(&f, "refs/heads/main"));
}

#[test]
fn unrelated_and_criss_cross_histories_have_no_one_merge_base_to_choose() {
    let f = diverged();
    let repo = Repo::open(&f.root).unwrap();
    f.git(&["checkout", "-q", "--orphan", "elsewhere"]);
    f.git(&["rm", "-rfq", "."]);
    f.write("other.txt", "unrelated\n");
    f.commit("unrelated root");
    assert_eq!(
        Comparison::pin(&repo, "main", "elsewhere", Mode::Branch).unwrap_err(),
        Refusal::NoMergeBase { shallow: false }
    );

    f.git(&["checkout", "-q", "-f", "main"]);
    f.git(&["checkout", "-q", "-b", "left"]);
    f.write("left.txt", "left\n");
    f.commit("left");
    f.git(&["checkout", "-q", "main"]);
    f.git(&["checkout", "-q", "-b", "right"]);
    f.write("right.txt", "right\n");
    f.commit("right");
    f.git(&["merge", "-q", "--no-edit", "-m", "right takes left", "left"]);
    f.git(&["checkout", "-q", "left"]);
    f.git(&["merge", "-q", "--no-edit", "-m", "left takes right", "right~1"]);
    let Refusal::MergeBases(bases) = Comparison::pin(&repo, "right", "left", Mode::Branch).unwrap_err() else {
        panic!()
    };
    assert_eq!(bases.len(), 2);
    // Naming one of them as the base is a comparison from it.
    assert_eq!(Comparison::pin(&repo, &bases[0], "left", Mode::Branch).unwrap().old, bases[0]);
}

pub(super) fn screen(pane: &mut Compare, w: usize, h: usize) -> Vec<String> {
    let mut s = Screen::sized(w, h);
    pane.draw(&mut s);
    s.text()
}

#[test]
fn the_pane_lists_the_branchs_files_apart_from_uncommitted_work_and_reads_each_from_its_first_change() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, None).unwrap();
    let rows = screen(&mut pane, 80, 20);
    let text = rows.join("\n");
    assert!(rows[0].contains("HEAD") && rows[0].contains("vs main"), "{text}");
    assert!(rows[1].contains(&format!("merge base {}", &rev(&f, "main~1")[..7])), "{text}");
    assert!(!text.contains("main-only.txt"), "{text}");
    let heading = rows.iter().position(|row| row.contains("Not compared")).expect(&text);
    assert!(rows[heading..].iter().any(|row| row.contains("scratch.txt")), "{text}");
    assert!(rows[heading..].iter().any(|row| row.contains("deep.txt")), "{text}");
    assert!(rows[..heading].iter().all(|row| !row.contains("scratch.txt")), "{text}");

    let deep = pane.files.files.iter().position(|file| file.path == "deep.txt").unwrap();
    pane.cursor = deep;
    assert_eq!(pane.key(Key::Enter), After::Stay);
    let rows = screen(&mut pane, 80, 20);
    let text = rows.join("\n");
    assert!(rows.iter().any(|row| row.contains("line 80 on the branch")), "{text}");
    assert!(!text.contains("uncommitted line 1"), "{text}");
    assert!(rows[0].contains(&format!("{}..{}", &rev(&f, "main~1")[..7], &rev(&f, "feature")[..7])), "{text}");
    assert!(rows[19].contains("first change line 80 at the tip"), "{text}");

    let next = (deep + 1) % pane.files.files.len();
    assert_eq!(pane.key(Key::Char(']')), After::Stay);
    assert_eq!(pane.reading.as_ref().unwrap().at, next);
    assert_eq!(pane.key(Key::Char('q')), After::Stay);
    assert!(pane.reading.is_none());
    assert_eq!(pane.key(Key::Char('q')), After::Leave);
}

#[test]
fn every_uncommitted_row_can_be_scrolled_to_with_or_without_files_to_compare() {
    let f = diverged();
    for n in 0..30 {
        f.write(&format!("wip/{n:02}.txt"), "untracked\n");
    }
    for base in ["main", CHECKOUT] {
        let mut pane = Compare::open(&f.root, base, CHECKOUT, Mode::Branch, None).unwrap();
        screen(&mut pane, 80, 12);
        for _ in 0..12 {
            pane.key(Key::Down);
            screen(&mut pane, 80, 12);
        }
        pane.key(Key::End);
        let rows = screen(&mut pane, 80, 12);
        assert!(rows.iter().any(|row| row.contains("wip/29.txt")), "{base}: {rows:#?}");
        if base == "main" {
            // Reading on to another file and going back shows that file selected.
            pane.key(Key::Enter);
            pane.key(Key::Char(']'));
            pane.key(Key::Char('q'));
            let mut s = Screen::sized(80, 12);
            pane.draw(&mut s);
            let name = pane.files.files[pane.cursor].path.as_str();
            let barred: Vec<usize> = (0..12).filter(|&y| s.bar_at(y)).collect();
            assert!(matches!(barred[..], [y] if s.text()[y].contains(name)), "{barred:?} {name} {:#?}", s.text());
            pane.key(Key::End);
            pane.key(Key::End);
            // Moving up selects files again and brings the selection back into view.
            pane.key(Key::Up);
            let rows = screen(&mut pane, 80, 12);
            let selected = &pane.files.files[pane.cursor].path;
            let name = selected.rsplit('/').next().unwrap();
            assert!(rows.iter().any(|row| row.contains(name)), "{rows:#?}");
        }
    }
}

#[test]
fn going_back_from_a_file_repaints_the_list_on_the_same_screen_at_any_width() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, None).unwrap();
    let deep = pane.files.files.iter().position(|file| file.path == "deep.txt").unwrap();
    let mut s = Screen::sized(100, 24);
    let fresh = |pane: &mut Compare, w, h| screen(pane, w, h);
    for (w, h) in [(100, 24), (44, 14), (100, 24), (30, 9)] {
        s.resize(w, h);
        pane.draw(&mut s);
        for key in [Key::Home, Key::Down, Key::Down] {
            pane.key(key);
        }
        pane.cursor = deep;
        for back in [Key::Esc, Key::Char('q')] {
            pane.key(Key::Enter);
            pane.draw(&mut s);
            assert!(s.text().iter().any(|row| row.contains("line 80 on the branch")) || h < 12, "{:#?}", s.text());
            pane.key(Key::Char(']'));
            pane.draw(&mut s);
            pane.key(back);
            pane.draw(&mut s);
            assert_eq!(pane.cursor, (deep + 1) % pane.files.files.len(), "the list selects the file read last");
            assert_eq!(s.text(), fresh(&mut pane, w, h), "{w}×{h} after {back:?}");
            assert!(s.text().iter().all(|row| !row.contains("line ")), "{:#?}", s.text());
            let barred: Vec<usize> = (0..h).filter(|&y| s.bar_at(y)).collect();
            let name = pane.files.files[pane.cursor].path.as_str();
            assert!(
                matches!(barred[..], [y] if s.text()[y].contains(name)),
                "{barred:?} for {name} in {:#?}",
                s.text()
            );
            pane.cursor = deep;
        }
    }
}

#[test]
fn a_file_without_a_line_to_go_to_says_so_in_place_of_a_place() {
    let f = diverged();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("moved.txt")).unwrap();
    let rows = screen(&mut pane, 80, 12);
    assert!(rows[11].contains("Moved without changing a line."), "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("kept as it was")), "{rows:#?}");
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("trim.txt")).unwrap();
    let rows = screen(&mut pane, 80, 12);
    assert!(rows[11].contains("first change removed at line 40 of the merge base"), "{rows:#?}");
    assert!(rows.iter().any(|row| row.contains("line 40")), "{rows:#?}");
    assert!(Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("main-only.txt")).is_err());
}

#[test]
fn printing_names_all_three_commits_and_keeps_uncommitted_work_apart() {
    let f = diverged();
    let out = print(&f.root, "main", CHECKOUT, Mode::Branch).unwrap();
    for hash in [rev(&f, "main"), rev(&f, "feature"), rev(&f, "main~1")] {
        assert!(out.contains(&hash), "{out}");
    }
    let (compared, apart) = out.split_once("Not compared").expect(&out);
    assert!(compared.contains("R  renamed.txt  from moved.txt") && compared.contains("M  logo.bin  not text"), "{out}");
    assert!(compared.contains("M  deep.txt  +1 -1") && !compared.contains("scratch.txt"), "{out}");
    assert!(apart.contains("A  scratch.txt") && apart.contains("M  deep.txt"), "{out}");

    let first = print_first(&f.root, "main", CHECKOUT, Mode::Branch, "trim.txt").unwrap();
    assert_eq!(
        first,
        format!("file    trim.txt\nside    merge base\ncommit  {}\nline    40\nat      trim.txt:40", rev(&f, "main~1"))
    );
    let first = print_first(&f.root, "main", CHECKOUT, Mode::Branch, "logo.bin").unwrap();
    assert!(first.ends_with("none    Not text, so there is no line to go to."), "{first}");
    assert!(print_first(&f.root, "main", CHECKOUT, Mode::Branch, "scratch.txt").is_err());
    assert!(print(&f.root, "nowhere", CHECKOUT, Mode::Branch).unwrap_err().contains("Milo does not fetch"));
}

#[test]
fn the_dirty_list_keeps_checkout_classifications_and_reloads_a_changed_index() {
    let f = diverged();
    f.git(&["switch", "-qc", "checkout"]);
    f.write("restore.txt", "upstream content\n");
    f.write("delete.txt", "to remove\n");
    f.write("move.txt", "to move\n");
    f.commit("tracking base");
    f.git(&["branch", "tracking"]);
    f.git(&["branch", "--set-upstream-to=tracking"]);
    f.write("restore.txt", "committed local content\n");
    f.write("only-committed.txt", "do not list\n");
    f.write("ahead-then-edited.txt", "added ahead of tracking\n");
    f.commit("ahead of tracking");
    f.write("restore.txt", "upstream content\n");
    f.write("ahead-then-edited.txt", "edited after the local commit\n");
    f.write("unstaged.txt", "intent to add\n");
    f.git(&["add", "-N", "unstaged.txt"]);
    f.write("staged.txt", "staged\n");
    f.git(&["add", "staged.txt"]);
    f.git(&["mv", "move.txt", "moved-locally.txt"]);
    std::fs::remove_file(f.root.join("delete.txt")).unwrap();
    f.write("untracked.txt", "loose\n");

    let mut pane = Compare::open_in_state(&f.root, "main", "feature", None, None, Mode::Branch).unwrap();
    let before = screen(&mut pane, 100, 30).join("\n");
    let out = print(&f.root, "main", "feature", Mode::Branch).unwrap();
    let (_, dirty) = out.split_once("Not compared").unwrap();
    for (kind, path) in [
        ("A", "ahead-then-edited.txt"),
        ("D", "delete.txt"),
        ("R", "moved-locally.txt"),
        ("M", "restore.txt"),
        ("A", "staged.txt"),
        ("A", "unstaged.txt"),
        ("A", "untracked.txt"),
    ] {
        assert!(dirty.lines().any(|line| line == format!("{kind}  {path}")), "{out}");
        assert!(before.contains(path), "{before}");
    }
    assert!(!out.contains("only-committed.txt") && !before.contains("only-committed.txt"));
    assert!(!dirty.lines().any(|line| line.ends_with("  move.txt")), "{dirty}");

    f.git(&["reset", "-q", "HEAD", "--", "moved-locally.txt", "move.txt"]);
    let index = std::fs::read(f.root.join(".git/index")).unwrap();
    pane.key(Key::Char('r'));
    let after = screen(&mut pane, 100, 30).join("\n");
    assert!(after.contains("Compared again: nothing moved."), "{after}");
    assert!(after.contains("D move.txt") && after.contains("A moved-locally.txt"), "{after}");
    assert!(!after.contains("R moved-locally.txt"), "{after}");
    let out = print(&f.root, "main", "feature", Mode::Branch).unwrap();
    assert!(out.contains("D  move.txt") && out.contains("A  moved-locally.txt"), "{out}");
    assert_eq!(std::fs::read(f.root.join(".git/index")).unwrap(), index);
}

#[test]
fn a_conflicted_checkout_can_list_its_dirty_rows_beside_pinned_refs() {
    let f = diverged();
    f.git(&["read-tree", "-i", "-m", "main~1", "feature", "main"]);
    let out = print(&f.root, "main", "feature", Mode::Branch).unwrap();
    let (compared, dirty) = out.split_once("Not compared").unwrap();
    assert!(compared.contains("M  deep.txt") && dirty.contains("U  deep.txt"), "{out}");
}

#[test]
fn an_unreadable_unpushed_blob_outside_the_review_and_dirty_list_is_not_needed() {
    let f = diverged();
    f.git(&["switch", "-qc", "checkout"]);
    f.git(&["branch", "--set-upstream-to=feature"]);
    f.write("unrelated.txt", "this blob only exists in the checkout commit\n");
    f.commit("unrelated branch work");
    f.write("deep.txt", "changed here, not for review\n");
    let modes = [Mode::Branch, Mode::Exact];
    let before = modes.map(|mode| print(&f.root, "main", "feature", mode).unwrap());
    for out in &before {
        assert_eq!(out.lines().last(), Some("M  deep.txt"), "{out}");
    }

    let blob = rev(&f, "checkout:unrelated.txt");
    std::fs::remove_file(f.root.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
    assert_eq!(modes.map(|mode| print(&f.root, "main", "feature", mode).unwrap()), before);
}

#[test]
fn a_dirty_read_failure_does_not_discard_the_comparison_and_can_recover() {
    let f = diverged();
    f.git(&["switch", "-qc", "checkout"]);
    f.write("only-here.txt", "base in the checkout only\n");
    f.commit("checkout work");
    f.write("only-here.txt", "a local edit\n");
    f.write("scratch.txt", "untracked\n");
    let mut pane = Compare::open_in_state(&f.root, "main", "feature", None, None, Mode::Branch).unwrap();
    let tree = rev(&f, "checkout^{tree}");
    let path = f.root.join(".git/objects").join(&tree[..2]).join(&tree[2..]);
    let hidden = path.with_extension("hidden");
    std::fs::rename(&path, &hidden).unwrap();
    pane.key(Key::Char('r'));
    let failed = screen(&mut pane, 100, 30).join("\n");
    assert!(failed.contains("Git could not list uncommitted files.") && failed.contains("renamed.txt"), "{failed}");
    let out = print(&f.root, "main", "feature", Mode::Branch).unwrap();
    assert!(out.contains("Git could not list this checkout's uncommitted files."), "{out}");

    std::fs::rename(&hidden, &path).unwrap();
    f.git(&["branch", "-f", "feature", "main~1"]);
    pane.key(Key::Char('r'));
    let moved = screen(&mut pane, 100, 30).join("\n");
    assert!(moved.contains("Compared again: the base or the tip moved.") && moved.contains("scratch.txt"), "{moved}");
    f.git(&["branch", "-D", "feature"]);
    pane.key(Key::Char('r'));
    let failed = screen(&mut pane, 100, 30).join("\n");
    assert!(failed.contains("Kept the last comparison:") && failed.contains("scratch.txt"), "{failed}");
}

#[test]
fn the_checkouts_own_attributes_do_not_decide_what_a_commit_shows() {
    let f = diverged();
    // Uncommitted, this would mark the file as not text if Git read the checkout's attributes.
    f.write(".gitattributes", "deep.txt -diff\n");
    let mut command = Command::new(&*crate::git::run::GIT);
    isolate_git(&mut command);
    let version = String::from_utf8(command.arg("version").output().unwrap().stdout).unwrap();
    let mut numbers = version.trim_start_matches("git version ").split('.').map(|n| n.parse::<u32>().unwrap_or(0));
    if (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)) < (2, 40) {
        // Older Git has no way to read attributes from a commit, and reads the checkout's.
        return;
    }
    let (repo, comparison, files) = opened(&f);
    let deep = file(&files, "deep.txt");
    assert!(!deep.binary);
    assert_eq!(first_change(deep, &comparison.lines(&repo, deep)), Ok(Place { side: Side::New, line: 80 }));
}

#[test]
fn comparing_reads_and_writes_nothing_in_the_checkout() {
    let f = diverged();
    let index = std::fs::read(f.root.join(".git/index")).unwrap();
    let head = std::fs::read(f.root.join(".git/HEAD")).unwrap();
    let mut pane = Compare::open(&f.root, "main", CHECKOUT, Mode::Branch, Some("deep.txt")).unwrap();
    screen(&mut pane, 80, 20);
    pane.key(Key::Char(']'));
    screen(&mut pane, 80, 20);
    print(&f.root, "main", CHECKOUT, Mode::Branch).unwrap();
    assert_eq!(std::fs::read(f.root.join(".git/index")).unwrap(), index);
    assert_eq!(std::fs::read(f.root.join(".git/HEAD")).unwrap(), head);
    assert_eq!(std::fs::read_to_string(f.root.join("scratch.txt")).unwrap(), "not committed\n");
}

#[test]
fn exact_endpoints_need_no_common_ancestor_and_distinguish_identical_trees() {
    let f = Fixture::new();
    f.write("config.txt", "one\n");
    f.commit("shared content");
    f.git(&["switch", "-q", "--orphan", "unrelated"]);
    f.write("config.txt", "one\n");
    f.commit("same content in unrelated history");
    let out = print(&f.root, "main", "unrelated", Mode::Exact).unwrap();
    assert!(out.contains("The old and new trees are identical."), "{out}");
    assert!(!out.contains("merge base") && !out.contains("already part"), "{out}");
    assert_ne!(rev(&f, "main"), rev(&f, "unrelated"));
    assert!(print(&f.root, "main", "unrelated", Mode::Branch).unwrap_err().contains("share no history"));

    f.git(&["tag", "main", "unrelated"]);
    assert!(print(&f.root, "main", "unrelated", Mode::Exact).unwrap_err().contains("lead to different commits"));
    assert!(print(&f.root, "missing", "unrelated", Mode::Exact).unwrap_err().contains("does not fetch"));
}

#[test]
fn an_exact_reader_never_uses_a_working_file_when_a_pinned_blob_disappears() {
    let f = diverged();
    let mut pane = Compare::open_in_state(&f.root, "main", "feature", None, None, Mode::Exact).unwrap();
    let blob = rev(&f, "feature:deep.txt");
    std::fs::remove_file(f.root.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
    let at = pane.files.files.iter().position(|file| file.path == "deep.txt").unwrap();
    pane.cursor = at;
    pane.key(Key::Enter);
    let frame = screen(&mut pane, 100, 20).join("\n");
    assert!(frame.contains("Git did not answer for this file."), "{frame}");
    assert!(!frame.contains("uncommitted line"), "{frame}");
}

#[test]
fn exact_comparison_reads_original_commits_and_blobs_even_when_replacement_refs_move() {
    let f = diverged();
    let repo = Repo::open(&f.root).unwrap();
    let exact = Comparison::pin(&repo, "main", "feature", Mode::Exact).unwrap();
    let files = exact.files(&repo).unwrap();
    let moved = file(&files, "renamed.txt");
    let old = rev(&f, "main");
    let parent = rev(&f, "main~1");
    let original = rev(&f, "feature:renamed.txt");
    let replacement = rev(&f, "feature:deep.txt");
    f.git(&["replace", &old, &parent]);
    f.git(&["replace", &original, &replacement]);

    assert_eq!(exact.files(&repo).unwrap(), files);
    assert_eq!(exact.lines(&repo, moved).unwrap()[0].text, "kept as it was");
    assert_eq!(Comparison::pin(&repo, "main~1", "feature", Mode::Exact).unwrap().base.hash, parent);
    assert!(Comparison::pin(&repo, "main~1", "feature", Mode::Branch).is_err());
}

#[test]
fn exact_comparison_ignores_staged_and_unstaged_attributes_in_a_linked_checkout() {
    let f = diverged();
    let linked = Fixture::folder();
    let root = linked.root.join("checkout");
    f.git(&["worktree", "add", "-q", "--detach", root.to_str().unwrap(), "feature"]);
    let attrs = root.join(".gitattributes");
    std::fs::write(&attrs, "deep.txt -diff\n").unwrap();
    let mut command = Command::new(&*crate::git::run::GIT);
    isolate_git(&mut command);
    assert!(command.arg("-C").arg(&root).args(["add", ".gitattributes"]).status().unwrap().success());
    for _ in 0..2 {
        let result = print_first(&root, "main", "feature", Mode::Exact, "deep.txt").unwrap();
        assert!(result.contains("side    new\n") && result.ends_with("at      deep.txt:5"), "{result}");
        if attrs.exists() {
            std::fs::remove_file(&attrs).unwrap();
        }
    }
}
