use std::fs;

use super::*;
use crate::compare::{CHECKOUT, Compare};
use crate::fixture::Fixture;
use crate::keys::Key;
use crate::pane::Pane as _;
use crate::screen::Screen;

fn history() -> Fixture {
    let f = Fixture::new();
    for path in ["a", "b", "before", "other"] {
        f.write(path, &format!("{path} before\n"));
    }
    f.commit("base");
    f.git(&["checkout", "-q", "-b", "topic"]);
    f.write("a", "changed a\n");
    f.write("b", "changed b\n");
    f.git(&["mv", "before", "renamed"]);
    f.commit("topic");
    f
}

fn store(dir: &Path, state: &Path, base: &str, tip: &str) -> (Store, Comparison, Vec<ComparedFile>) {
    let repo = Repo::open(dir).unwrap();
    let comparison = Comparison::pin(&repo, base, tip).unwrap();
    let files = comparison.files(&repo).unwrap().files;
    (Store::new(Some(state), &repo, &comparison).unwrap(), comparison, files)
}

fn file<'a>(files: &'a [ComparedFile], path: &str) -> &'a ComparedFile {
    files.iter().find(|file| file.path == path).unwrap()
}

fn frame(pane: &mut Compare, width: usize) -> String {
    let mut s = Screen::sized(width, 15);
    pane.draw(&mut s);
    s.text().join("\n")
}

#[test]
fn next_unread_and_clear_work_across_refresh_and_restart() {
    let f = history();
    let state = f.root.with_file_name("state");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state)).unwrap();
    assert!(!state.exists(), "opening must not write state");
    for key in [Key::Enter, Key::Char('q'), Key::Char('m'), Key::Char('n')] {
        pane.key(key);
    }
    assert_eq!(pane.reading.as_ref().unwrap().at, 1);
    assert!(frame(&mut pane, 80).contains("changed b"));
    pane.key(Key::Char('q'));
    pane.key(Key::Char('m'));
    let before = frame(&mut pane, 80);
    for path in ["a", "b"] {
        assert!(before.lines().any(|row| row.split_whitespace().take(3).eq(["M", "Reviewed", path])), "{before}");
    }

    f.write("a", "changed a again\n");
    f.commit("follow-up");
    let index = fs::read(f.root.join(".git/index")).unwrap();
    pane.key(Key::Char('r'));
    let after = frame(&mut pane, 80);
    assert!(after.contains("the base or the tip moved"), "{after}");
    assert!(after.lines().any(|row| row.split_whitespace().take(4).eq(["M", "Changed", "again", "a"])), "{after}");
    assert!(after.lines().any(|row| row.split_whitespace().take(3).eq(["M", "Reviewed", "b"])), "{after}");
    drop(pane);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state)).unwrap();
    let reopened = frame(&mut pane, 80);
    assert!(reopened.contains("differs from saved review"), "{reopened}");
    assert!(reopened.contains("Changed again") && reopened.contains("Reviewed"), "{reopened}");

    pane.key(Key::Char('C'));
    assert!(frame(&mut pane, 35).contains("Clear marks? y clear"));
    pane.key(Key::Esc);
    assert!(frame(&mut pane, 80).contains("Kept review marks"));
    pane.key(Key::Char('m'));
    pane.key(Key::Char('n'));
    assert_eq!(pane.reading.as_ref().unwrap().at, 2);
    pane.key(Key::Char('q'));
    pane.key(Key::Char('m'));
    pane.key(Key::Char('n'));
    assert!(frame(&mut pane, 80).contains("No unread files"));
    let mut screen = Screen::sized(80, 15);
    pane.draw(&mut screen);
    pane.key(Key::Char('C'));
    pane.key(Key::Char('y'));
    pane.draw(&mut screen);
    let rows = screen.text();
    assert_eq!(rows.iter().filter(|row| row.split_whitespace().nth(1) == Some("Unread")).count(), 3, "{rows:?}");
    assert_eq!(rows[14].trim(), "Cleared review marks for this comparison.");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state)).unwrap();
    assert_eq!(frame(&mut pane, 80).lines().filter(|row| row.contains("Unread")).count(), 3);
    assert_eq!(fs::read(f.root.join(".git/index")).unwrap(), index);
}

#[test]
fn refreshing_a_review_queue_preserves_detached_notes_without_marking_new_lines() {
    let f = Fixture::new();
    f.write("base", "base\n");
    f.commit("base");
    f.git(&["checkout", "-q", "-b", "topic"]);
    f.write("a", "original line\n");
    f.write("b", "other file\n");
    f.commit("topic");
    let state = f.root.with_file_name("state");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state)).unwrap();
    let original_tip = pane.comparison.tip.hash.clone();
    let mut screen = Screen::sized(96, 18);
    pane.key(Key::Char('m'));
    pane.key(Key::Down);
    pane.key(Key::Char('m'));
    pane.key(Key::Up);
    pane.key(Key::Enter);
    pane.draw(&mut screen);
    pane.key(Key::Char('i'));
    pane.key(Key::Enter);
    for ch in "mnCpr".chars() {
        pane.key(Key::Char(ch));
    }
    pane.key(Key::Enter);
    pane.draw(&mut screen);
    assert!(screen.text().iter().any(|row| row.starts_with('•')));
    let original_note = pane.taking().text().unwrap();
    assert!(original_note.contains(&format!("new side: a, line 1, at tip {original_tip}")));
    assert!(original_note.contains("mnCpr") && original_note.contains("original line"));
    pane.key(Key::Char('q'));

    f.write("a", "new line unrelated to the note\n");
    f.commit("external change");
    pane.key(Key::Char('r'));
    pane.draw(&mut screen);
    let text = screen.text().join("\n");
    assert!(text.lines().any(|row| row.split_whitespace().take(4).eq(["A", "Changed", "again", "a"])), "{text}");
    assert!(text.lines().any(|row| row.split_whitespace().take(3).eq(["A", "Reviewed", "b"])), "{text}");
    assert!(text.contains("1 note keeps the commits it was written on"), "{text}");
    assert!(!text.contains("original line"), "{text}");
    pane.key(Key::Char('n'));
    pane.draw(&mut screen);
    let rows = screen.text();
    assert!(rows.iter().any(|row| row.contains("new line unrelated to the note")), "{rows:?}");
    assert!(rows.iter().all(|row| !row.starts_with('•')), "{rows:?}");
    assert_eq!(pane.taking().text().as_deref(), Some(original_note.as_str()));
    pane.key(Key::Char('q'));
    pane.key(Key::Char('p'));
    pane.key(Key::Enter);
    pane.draw(&mut screen);
    assert_eq!(pane.taking().waiting(), 0);
    let mut bytes = Vec::new();
    screen
        .flush(|out| {
            bytes.extend_from_slice(out);
            Ok(())
        })
        .unwrap();
    let mut expected = b"\x1b]52;c;".to_vec();
    crate::picture::append_base64(original_note.as_bytes(), &mut expected);
    assert!(bytes.windows(expected.len()).any(|part| part == expected));

    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state)).unwrap();
    assert_eq!(pane.taking().count(), 0);
    let text = frame(&mut pane, 44);
    assert!(text.lines().any(|row| row.split_whitespace().take(3).eq(["A", "!", "a"])), "{text}");
    assert!(text.lines().any(|row| row.split_whitespace().take(3).eq(["A", "*", "b"])), "{text}");
    pane.help().draw(&mut screen);
    let help = screen.text().join("\n");
    for hint in ["mark reviewed", "open next unread", "clear marks", "the notes"] {
        assert!(help.contains(hint), "{hint}: {help}");
    }
}

#[test]
fn base_names_and_linked_worktrees_keep_separate_marks() {
    let f = history();
    let state = f.root.with_file_name("state");
    let linked = f.root.with_file_name("linked");
    f.git(&["worktree", "add", "--detach", linked.to_str().unwrap(), "topic"]);
    let (one, comp, files) = store(&f.root, &state, "main", CHECKOUT);
    one.review(&one.load().unwrap(), &comp, file(&files, "a")).unwrap();
    let (two, comp2, files2) = store(&linked, &state, "main", CHECKOUT);
    assert_eq!(two.load().unwrap().mark(file(&files2, "a")), Mark::Unread);
    let two_marks = two.review(&two.load().unwrap(), &comp2, file(&files2, "b")).unwrap();
    let (other_base, _, _) = store(&f.root, &state, "refs/heads/main", CHECKOUT);
    let (other_tip, _, _) = store(&f.root, &state, "main", "topic");
    assert!(!other_base.load().unwrap().has_marks());
    assert!(!other_tip.load().unwrap().has_marks());
    assert!(!one.clear(&one.load().unwrap()).unwrap().has_marks());
    assert_eq!(two.load().unwrap(), two_marks);
}

#[test]
fn reanchoring_to_a_new_merge_base_rechecks_only_the_changed_pairs() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, original, files) = store(&f.root, &state, "main", CHECKOUT);
    for path in ["a", "b", "renamed"] {
        saved.review(&saved.load().unwrap(), &original, file(&files, path)).unwrap();
    }
    f.git(&["checkout", "-q", "main"]);
    f.write("a", "updated a on main\n");
    f.commit("new base");
    let (_, changed_base, unchanged_files) = store(&f.root, &state, "main", "topic");
    assert_ne!(changed_base.base.hash, original.base.hash);
    assert_eq!(changed_base.merge_base, original.merge_base);
    for path in ["a", "b", "renamed"] {
        assert_eq!(saved.load().unwrap().mark(file(&unchanged_files, path)), Mark::Reviewed);
    }
    f.git(&["checkout", "-q", "-b", "rebuilt"]);
    f.write("a", "changed a\n");
    f.write("b", "changed b\n");
    f.git(&["mv", "before", "elsewhere"]);
    f.commit("rebuilt topic");
    let (reopened, comparison, fresh) = store(&f.root, &state, "main", CHECKOUT);
    let state = reopened.load().unwrap();
    assert_ne!(comparison.merge_base, original.merge_base);
    assert!(state.different_pins(&comparison));
    assert_eq!(state.mark(file(&fresh, "a")), Mark::ChangedAgain);
    assert_eq!(state.mark(file(&fresh, "b")), Mark::Reviewed);
    assert_eq!(file(&fresh, "elsewhere").from.as_deref(), Some("before"));
    assert_eq!(state.mark(file(&fresh, "elsewhere")), Mark::Unread);
}

#[test]
fn snapshot_identity_includes_the_mode_and_both_paths() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, comp, files) = store(&f.root, &state, "main", CHECKOUT);
    let b = file(&files, "b");
    let renamed = file(&files, "renamed");
    saved.review(&saved.load().unwrap(), &comp, b).unwrap();
    let progress = saved.review(&saved.load().unwrap(), &comp, renamed).unwrap();
    let mut different_origin = renamed.clone();
    different_origin.from = Some("another origin".into());
    assert_eq!(progress.mark(&different_origin), Mark::ChangedAgain);
    assert_eq!(progress.mark(renamed), Mark::Reviewed);
    f.git(&["update-index", "--chmod=+x", "b"]);
    f.git(&["commit", "-qm", "mode only"]);
    let (_, _, files) = store(&f.root, &state, "main", CHECKOUT);
    let after_mode = file(&files, "b");
    assert_eq!(b.new.as_ref().unwrap().id, after_mode.new.as_ref().unwrap().id);
    assert_ne!(b.new.as_ref().unwrap().mode, after_mode.new.as_ref().unwrap().mode);
    assert_eq!(progress.mark(after_mode), Mark::ChangedAgain);
}

#[test]
fn failed_comparison_keeps_the_pinned_files_and_their_marks() {
    let f = history();
    let state = f.root.with_file_name("state");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state)).unwrap();
    pane.key(Key::Char('m'));
    f.git(&["branch", "-m", "main", "renamed-base"]);
    pane.key(Key::Char('r'));
    let text = frame(&mut pane, 90);
    assert!(text.contains("Kept the last comparison") && text.contains("Reviewed"), "{text}");
    f.git(&["branch", "-m", "renamed-base", "main"]);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state)).unwrap();
    assert!(frame(&mut pane, 90).contains("Reviewed"));
}

#[test]
fn stale_panes_merge_marks_on_different_files_but_cannot_replace_newer_marks_or_clear_them() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, comp, files) = store(&f.root, &state, "main", CHECKOUT);
    let empty = saved.load().unwrap();
    let before = saved.review(&empty, &comp, file(&files, "a")).unwrap();
    let second = saved.review(&empty, &comp, file(&files, "b")).unwrap();
    assert_eq!(second.mark(file(&files, "a")), Mark::Reviewed);
    assert_eq!(second.mark(file(&files, "b")), Mark::Reviewed);
    f.write("a", "new a\n");
    f.commit("later");
    let (current, comp2, fresh) = store(&f.root, &state, "main", CHECKOUT);
    let newest = current.review(&second, &comp2, file(&fresh, "a")).unwrap();
    assert!(saved.review(&before, &comp, file(&files, "a")).is_err());
    assert!(saved.clear(&before).is_err());
    assert_eq!(saved.load().unwrap(), newest);
}

#[test]
fn invalid_or_full_state_is_not_replaced_and_no_checkout_state_is_written() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, comp, files) = store(&f.root, &state, "main", CHECKOUT);
    let mark = file(&files, "a");
    let progress = saved.review(&saved.load().unwrap(), &comp, mark).unwrap();
    let good = fs::read(&saved.path).unwrap();
    let mut huge = mark.clone();
    huge.path = "x".repeat(usize::try_from(LIMIT / 2).unwrap());
    assert!(saved.review(&progress, &comp, &huge).is_err());
    assert_eq!(fs::read(&saved.path).unwrap(), good);
    fs::write(&saved.path, "unknown review format").unwrap();
    assert!(saved.load().is_err());
    assert!(saved.review(&progress, &comp, mark).is_err());
    assert!(saved.clear(&progress).is_err());
    assert_eq!(fs::read_to_string(&saved.path).unwrap(), "unknown review format");

    let checkout = f.root.join("state");
    let (saved, _, _) = store(&f.root, &checkout, "main", CHECKOUT);
    assert!(saved.review(&Progress::default(), &comp, mark).is_err());
    assert!(!checkout.exists());
}
