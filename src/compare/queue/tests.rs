use std::fs;

use super::*;
use crate::compare::{CHECKOUT, Compare, Mode};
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
    let comparison = Comparison::pin(&repo, base, tip, Mode::Branch).unwrap();
    let files = comparison.files(&repo).unwrap().files;
    (Store::new(Some(state), &repo, &comparison).unwrap(), comparison, files)
}

impl Store {
    fn loaded(&self) -> io::Result<Loaded> {
        self.load(&Repo::open(&self.root).unwrap())
    }

    fn reviewed(&self, expected: &Progress, comparison: &Comparison, file: &ComparedFile) -> io::Result<Progress> {
        self.review(&Repo::open(&self.root).unwrap(), expected, comparison, file)
    }

    fn cleared(&self, expected: &Progress) -> io::Result<Progress> {
        self.clear(&Repo::open(&self.root).unwrap(), expected)
    }

    /// What this review's own file holds, without settling waiting marks.
    fn progress_on_disk(&self) -> Progress {
        read(&self.dir, &self.key).unwrap().unwrap_or_default()
    }

    fn progress(&self) -> Progress {
        self.loaded().unwrap().progress
    }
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
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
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
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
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
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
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
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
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

    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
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
    one.reviewed(&one.progress(), &comp, file(&files, "a")).unwrap();
    let (two, comp2, files2) = store(&linked, &state, "main", CHECKOUT);
    assert_eq!(two.progress().mark(file(&files2, "a")), Mark::Unread);
    let two_marks = two.reviewed(&two.progress(), &comp2, file(&files2, "b")).unwrap();
    let (spelled_out, _, _) = store(&f.root, &state, "refs/heads/main", "heads/topic");
    let (named_tip, _, _) = store(&f.root, &state, "main", "topic");
    assert_eq!(spelled_out.progress(), one.progress());
    assert_eq!(named_tip.progress(), one.progress());
    f.git(&["branch", "other-base", "main"]);
    let (other_base, _, _) = store(&f.root, &state, "other-base", CHECKOUT);
    assert!(!other_base.progress().has_marks());
    assert!(!one.cleared(&one.progress()).unwrap().has_marks());
    assert!(!named_tip.progress().has_marks());
    assert_eq!(two.progress(), two_marks);
}

#[test]
fn reanchoring_to_a_new_merge_base_rechecks_only_the_changed_pairs() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, original, files) = store(&f.root, &state, "main", CHECKOUT);
    for path in ["a", "b", "renamed"] {
        saved.reviewed(&saved.progress(), &original, file(&files, path)).unwrap();
    }
    f.git(&["checkout", "-q", "main"]);
    f.write("a", "updated a on main\n");
    f.commit("new base");
    let (_, changed_base, unchanged_files) = store(&f.root, &state, "main", "topic");
    assert_ne!(changed_base.base.hash, original.base.hash);
    assert_eq!(changed_base.old, original.old);
    for path in ["a", "b", "renamed"] {
        assert_eq!(saved.progress().mark(file(&unchanged_files, path)), Mark::Reviewed);
    }
    f.git(&["checkout", "-q", "-B", "topic"]);
    f.write("a", "changed a\n");
    f.write("b", "changed b\n");
    f.git(&["mv", "before", "elsewhere"]);
    f.commit("rebuilt topic");
    let (reopened, comparison, fresh) = store(&f.root, &state, "main", CHECKOUT);
    let state = reopened.progress();
    assert_ne!(comparison.old, original.old);
    assert!(state.different_pins(&comparison));
    assert_eq!(state.mark(file(&fresh, "a")), Mark::ChangedAgain);
    assert_eq!(state.mark(file(&fresh, "b")), Mark::Reviewed);
    assert_eq!(file(&fresh, "elsewhere").from.as_deref(), Some("before"));
    assert_eq!(state.mark(file(&fresh, "elsewhere")), Mark::Unread);
}

/// Two branches from `main` that change `a` differently; `topic-a` also changes `b`.
fn two_topics() -> Fixture {
    let f = Fixture::new();
    f.write("a", "a before\n");
    f.write("b", "b before\n");
    f.commit("base");
    f.git(&["checkout", "-q", "-b", "topic-b"]);
    f.write("a", "a on topic b\n");
    f.commit("topic b");
    f.git(&["checkout", "-q", "-b", "topic-a", "main"]);
    f.write("a", "a on topic a\n");
    f.write("b", "b on topic a\n");
    f.commit("topic a");
    f
}

fn row_says(text: &str, mark: &str, path: &str) -> bool {
    text.lines().any(|row| {
        let words: Vec<&str> = row.split_whitespace().collect();
        words.get(1..words.len()).is_some_and(|rest| rest.join(" ").starts_with(&format!("{mark} {path}")))
    })
}

#[test]
fn each_branch_checked_out_in_turn_keeps_its_own_marks() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    pane.key(Key::Char('m'));
    pane.key(Key::Down);
    pane.key(Key::Char('m'));
    drop(pane);

    f.git(&["checkout", "-q", "topic-b"]);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Unread", "a") && !text.contains("Changed again"), "{text}");
    assert!(!text.contains("differs from saved review"), "{text}");
    pane.key(Key::Char('m'));
    assert!(row_says(&frame(&mut pane, 80), "Reviewed", "a"));

    // The pane follows HEAD to the other branch on r, without carrying marks across.
    f.git(&["checkout", "-q", "topic-a"]);
    pane.key(Key::Char('r'));
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Reviewed", "a") && row_says(&text, "Reviewed", "b"), "{text}");
    drop(pane);

    let mut pane = Compare::open_in_state(&f.root, "main", "topic-b", None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Reviewed", "a"));
    let mut pane = Compare::open_in_state(&f.root, "main", "topic-a", None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Reviewed", "a") && row_says(&text, "Reviewed", "b"), "{text}");

    f.write("a", "a changed again on topic a\n");
    f.commit("follow-up");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Changed again", "a") && row_says(&text, "Reviewed", "b"), "{text}");
    f.git(&["checkout", "-q", "topic-b"]);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Reviewed", "a"));
}

#[test]
fn a_detached_head_is_the_review_of_its_commit() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (on_branch, comparison, files) = store(&f.root, &state, "main", CHECKOUT);
    on_branch.reviewed(&on_branch.progress(), &comparison, file(&files, "a")).unwrap();
    let tip = comparison.tip.hash.clone();
    f.git(&["checkout", "-q", "--detach"]);
    let (detached, comparison, files) = store(&f.root, &state, "main", CHECKOUT);
    assert_eq!(comparison.tip.reference, None);
    assert_eq!(detached.progress().mark(file(&files, "a")), Mark::Unread);
    let progress = detached.reviewed(&detached.progress(), &comparison, file(&files, "b")).unwrap();
    let (by_hash, _, _) = store(&f.root, &state, "main", &tip);
    assert_eq!(by_hash.progress(), progress);
    f.write("b", "b on a detached head\n");
    f.commit("detached");
    let (moved, _, files) = store(&f.root, &state, "main", CHECKOUT);
    assert_eq!(moved.progress().mark(file(&files, "b")), Mark::Unread);
    assert_eq!(on_branch.progress().mark(file(&files, "a")), Mark::Reviewed);
}

/// A review line of the earlier format, which kept each side as typed.
fn earlier_review(root: &Path, base: &str, tip: &str, comparison: &Comparison) -> String {
    earlier_review_in(&hex(&preferences::worktree_bytes(&sys::canonicalize(root).unwrap())), base, tip, comparison)
}

fn earlier_review_in(worktree: &str, base: &str, tip: &str, comparison: &Comparison) -> String {
    let reference = |side: &Named| {
        if names_checkout(&side.name) { "-".to_owned() } else { optional_text(side.reference.as_deref()) }
    };
    format!(
        "review {worktree} {} {} {} {} {} {} {}\n",
        hex(base.as_bytes()),
        hex(tip.as_bytes()),
        reference(&comparison.base),
        reference(&comparison.tip),
        comparison.base.hash,
        comparison.tip.hash,
        comparison.old
    )
}

fn earlier_mark(file: &ComparedFile) -> String {
    format!("file {} - {} {}\n", hex(file.path.as_bytes()), object(file.old.as_ref()), object(file.new.as_ref()))
}

#[test]
fn earlier_marks_move_to_the_review_that_owns_them_and_others_are_kept() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files_a) = store(&f.root, &state, "main", CHECKOUT);
    let (_, named_b, files_b) = store(&f.root, &state, "main", "topic-b");
    let other_worktree = earlier_review_in(&hex(b"/gone"), "main", CHECKOUT, &on_a);
    let text = format!(
        "milo branch reviews 1\n{}{}{}{}{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files_a, "a")),
        earlier_review(&f.root, "main", "topic-b", &named_b),
        earlier_mark(file(&files_b, "a")),
        other_worktree,
        earlier_mark(file(&files_a, "b")),
    );
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    fs::write(&marks, &text).unwrap();

    let mut pane = Compare::open_in_state(&f.root, "main", "topic-b", None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Reviewed", "a"));
    assert!(!marks.exists());
    assert_eq!(fs::read_to_string(marks.with_file_name("marks.moved")).unwrap(), text);
    // Opening any review in the checkout settles all of its earlier reviews.
    assert!(!waiting(&state, &f.root).exists());
    let gone = state.join("branch-review").join(waiting_name(&hex(b"/gone")));
    assert!(fs::read_to_string(&gone).unwrap().contains(&hex(b"/gone")));
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Reviewed", "a") && row_says(&text, "Unread", "b"), "{text}");
}

/// Where this checkout's reviews in the earlier format wait.
fn waiting(state: &Path, root: &Path) -> PathBuf {
    let worktree = hex(&preferences::worktree_bytes(&sys::canonicalize(root).unwrap()));
    state.join("branch-review").join(waiting_name(&worktree))
}

#[test]
fn earlier_head_marks_cleared_under_another_name_stay_cleared() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let text = format!(
        "milo branch reviews 1\n{}{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "a")),
        earlier_mark(file(&files, "b")),
    );
    fs::write(&marks, &text).unwrap();
    let mut pane =
        Compare::open_in_state(&f.root, "refs/heads/main", "topic-a", None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Reviewed", "a"));
    pane.key(Key::Char('C'));
    pane.key(Key::Char('y'));
    assert!(frame(&mut pane, 80).contains("Cleared review marks"));
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Unread", "a") && row_says(&text, "Unread", "b"), "{text}");
}

#[test]
fn earlier_reviews_under_two_names_keep_the_later_tips_marks() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, older, old_files) = store(&f.root, &state, "main", "topic-a");
    f.write("a", "a changed again on topic a\n");
    f.commit("follow-up");
    let (_, newer, new_files) = store(&f.root, &state, "refs/heads/main", "topic-a");
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let text = format!(
        "milo branch reviews 1\n{}{}{}{}",
        earlier_review(&f.root, "main", "topic-a", &older),
        earlier_mark(file(&old_files, "a")),
        earlier_review(&f.root, "refs/heads/main", "topic-a", &newer),
        earlier_mark(file(&new_files, "a")),
    );
    fs::write(&marks, &text).unwrap();
    let (saved, _, files) = store(&f.root, &state, "main", "topic-a");
    assert_eq!(saved.progress().mark(file(&files, "a")), Mark::Reviewed);
}

#[test]
fn combined_earlier_reviews_keep_the_mark_of_each_file_as_it_still_is() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, _, first) = store(&f.root, &state, "main", "topic-a");
    f.write("a", "a changed again on topic a\n");
    f.commit("second");
    let (_, at_second, second) = store(&f.root, &state, "refs/heads/main", "topic-a");
    f.write("b", "b changed again on topic a\n");
    f.commit("third");
    let (_, at_third, third) = store(&f.root, &state, "main", "topic-a");
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    // Spelled main, a was marked at the first tip and b at the third; spelled
    // refs/heads/main, a was marked at the second, as it still is.
    let text = format!(
        "milo branch reviews 1\n{}{}{}{}{}",
        earlier_review(&f.root, "main", "topic-a", &at_third),
        earlier_mark(file(&first, "a")),
        earlier_mark(file(&third, "b")),
        earlier_review(&f.root, "refs/heads/main", "topic-a", &at_second),
        earlier_mark(file(&second, "a")),
    );
    fs::write(&marks, &text).unwrap();
    let (saved, _, files) = store(&f.root, &state, "main", "topic-a");
    let progress = saved.progress();
    assert_eq!(progress.mark(file(&files, "a")), Mark::Reviewed);
    assert_eq!(progress.mark(file(&files, "b")), Mark::Reviewed);
}

#[test]
fn a_waiting_file_of_another_checkout_is_neither_merged_into_nor_blamed() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    let path = waiting(&state, &f.root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let foreign = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review_in(&hex(b"/elsewhere"), "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "b"))
    );
    fs::write(&path, &foreign).unwrap();
    let marks = state.join("branch-review").join("marks");
    let shared = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "a"))
    );
    fs::write(&marks, &shared).unwrap();
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    assert!(frame(&mut pane, 80).contains("Can't load review marks"));
    assert_eq!(fs::read_to_string(&path).unwrap(), foreign);
    assert_eq!(fs::read_to_string(&marks).unwrap(), shared);
}

#[cfg(unix)]
#[test]
fn earlier_marks_that_cannot_stop_waiting_block_the_checkout_until_they_can() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    let path = waiting(&state, &f.root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "a"))
    );
    fs::write(&path, &text).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let mut pane = Compare::open_in_state(&f.root, "main", "topic-a", None, Some(&state), Mode::Branch).unwrap();
    let shown = frame(&mut pane, 80);
    assert!(shown.contains("Can't load review marks") && row_says(&shown, "Unread", "a"), "{shown}");
    pane.key(Key::Char('m'));
    assert!(frame(&mut pane, 80).contains("Couldn't mark reviewed"));
    pane.key(Key::Char('C'));
    assert!(frame(&mut pane, 80).contains("No loaded review marks to clear"));
    let (named, _, _) = store(&f.root, &state, "main", "topic-a");
    assert!(named.cleared(&named.progress_on_disk()).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let mut pane = Compare::open_in_state(&f.root, "main", "topic-a", None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Reviewed", "a"));
    assert!(!path.exists());
    pane.key(Key::Char('C'));
    pane.key(Key::Char('y'));
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Unread", "a"));
}

/// Packs the branch `refs/heads/caf\xe9` at `at`, or drops it for none, and
/// gives its name. It is written into packed-refs because a file system that
/// keeps only text names, as macOS does, cannot hold it as a loose reference,
/// and Git would make one to change it.
#[cfg(unix)]
fn pack_unnamed_branch(f: &Fixture, at: Option<&str>) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt as _;
    const NAME: &[u8] = b"refs/heads/caf\xe9";
    let entry_end = [NAME, b"\n"].concat();
    f.git(&["pack-refs", "--all"]);
    let path = f.root.join(".git").join("packed-refs");
    let mut packed: Vec<u8> = fs::read(&path)
        .unwrap()
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| !line.starts_with(b"#") && !line.ends_with(&entry_end))
        .flatten()
        .copied()
        .collect();
    if let Some(at) = at {
        let commit = format!("{at}^{{commit}}");
        let out =
            std::process::Command::new("git").arg("-C").arg(&f.root).args(["rev-parse", "--verify", &commit]).output();
        let hash = String::from_utf8(out.unwrap().stdout).unwrap();
        packed.extend_from_slice(format!("{} ", hash.trim()).as_bytes());
        packed.extend_from_slice(&entry_end);
    }
    fs::write(&path, packed).unwrap();
    std::ffi::OsString::from_vec(NAME.to_vec())
}

#[cfg(unix)]
#[test]
fn a_branch_name_that_is_not_text_is_reviewed_by_its_commit() {
    let f = two_topics();
    let branch = pack_unnamed_branch(&f, Some("topic-a"));
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(&f.root)
        .args(["symbolic-ref".as_ref(), "HEAD".as_ref(), branch.as_os_str()])
        .status();
    assert!(head.unwrap().success());
    let repo = Repo::open(&f.root).unwrap();
    let comparison = Comparison::pin(&repo, "main", CHECKOUT, Mode::Branch).unwrap();
    let topic = Comparison::pin(&repo, "main", "topic-a", Mode::Branch).unwrap();
    assert_eq!((comparison.tip.reference, comparison.tip.hash), (None, topic.tip.hash));
}

#[test]
fn earlier_head_marks_that_several_branches_could_own_are_set_aside() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    f.git(&["branch", "topic-a-copy"]);
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let earlier = format!(
        "milo branch reviews 1\n{}{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "a")),
        earlier_mark(file(&files, "b")),
    );
    fs::write(&marks, &earlier).unwrap();

    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 100);
    assert!(text.contains("Earlier HEAD marks could belong to topic-a or topic-a-copy"), "{text}");
    assert!(row_says(&text, "Unread", "a") && row_says(&text, "Unread", "b"), "{text}");
    f.git(&["branch", "other-base", "main"]);
    let mut unrelated =
        Compare::open_in_state(&f.root, "other-base", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    assert!(!frame(&mut unrelated, 100).contains("Earlier HEAD marks"));
    pane.key(Key::Char('m'));
    pane.key(Key::Char('C'));
    pane.key(Key::Char('y'));
    assert!(waiting(&state, &f.root).exists());
    pane.key(Key::Down);
    pane.key(Key::Char('m'));
    drop(pane);

    // Once one branch holds the commit, it takes the marks in; its own come first.
    f.write("a", "a changed again on topic a\n");
    f.commit("follow-up");
    f.git(&["branch", "-D", "topic-a-copy"]);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 100);
    assert!(!text.contains("Earlier HEAD marks"), "{text}");
    assert!(row_says(&text, "Changed again", "a") && row_says(&text, "Reviewed", "b"), "{text}");
    assert!(!waiting(&state, &f.root).exists());
}

#[test]
fn earlier_head_marks_no_branch_holds_belong_to_their_commit() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let earlier = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "a"))
    );
    fs::write(&marks, &earlier).unwrap();
    f.git(&["checkout", "-q", "--detach"]);
    f.git(&["branch", "-D", "topic-a"]);
    f.git(&["checkout", "-q", "topic-b"]);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Unread", "a"));
    let mut pane = Compare::open_in_state(&f.root, "main", &on_a.tip.hash, None, Some(&state), Mode::Branch).unwrap();
    assert!(row_says(&frame(&mut pane, 80), "Reviewed", "a"));
}

#[cfg(unix)]
#[test]
fn earlier_head_marks_only_a_branch_without_a_text_name_holds_belong_to_its_commit() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let earlier = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "a"))
    );
    fs::write(&marks, &earlier).unwrap();
    let branch = pack_unnamed_branch(&f, Some("topic-a"));
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(&f.root)
        .args(["symbolic-ref".as_ref(), "HEAD".as_ref(), branch.as_os_str()])
        .status();
    assert!(head.unwrap().success());
    f.git(&["branch", "-D", "topic-a"]);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Reviewed", "a") && !text.contains("Earlier HEAD marks"), "{text}");
    assert!(!waiting(&state, &f.root).exists());
}

#[cfg(unix)]
#[test]
fn earlier_head_marks_a_named_and_an_unnamed_branch_could_own_are_set_aside_without_a_count() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let earlier = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "a"))
    );
    fs::write(&marks, &earlier).unwrap();
    pack_unnamed_branch(&f, Some("topic-a"));

    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 100);
    assert!(text.contains("Earlier HEAD marks could belong to more than one branch, so they are not shown."), "{text}");
    assert!(!text.contains("1 branches") && row_says(&text, "Unread", "a"), "{text}");
    assert!(waiting(&state, &f.root).exists());

    pack_unnamed_branch(&f, None);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 100);
    assert!(!text.contains("Earlier HEAD marks") && row_says(&text, "Reviewed", "a"), "{text}");
    assert!(!waiting(&state, &f.root).exists());
}

#[test]
fn invalid_earlier_marks_are_refused_and_left_alone() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let broken = "milo branch reviews 1\nreview 2f zz\n";
    fs::write(&marks, broken).unwrap();
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(text.contains("Can't load review marks: invalid review marks"), "{text}");
    pane.key(Key::Char('m'));
    assert!(frame(&mut pane, 80).contains("Couldn't mark reviewed"));
    assert_eq!(fs::read_to_string(&marks).unwrap(), broken);
}

#[test]
fn marking_reads_and_writes_only_the_reviews_own_file() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (other, comparison_b, files_b) = store(&f.root, &state, "main", "topic-b");
    other.reviewed(&other.progress(), &comparison_b, file(&files_b, "a")).unwrap();
    let dir = state.join("branch-review");
    // Neither file is a review this checkout has; reading either would fail.
    fs::write(dir.join("review-0000000000000000"), "not a review\n").unwrap();
    fs::write(dir.join("review-ffffffffffffffff"), "x".repeat(usize::try_from(LIMIT).unwrap() + 1)).unwrap();
    let untouched = |path: &Path| (fs::read(path).unwrap(), fs::metadata(path).unwrap().modified().unwrap());
    let before: Vec<_> = ["review-0000000000000000", "review-ffffffffffffffff"]
        .iter()
        .map(|name| dir.join(name))
        .chain([other.record.clone()])
        .map(|path| untouched(&path))
        .collect();

    let (active, comparison, files) = store(&f.root, &state, "main", CHECKOUT);
    let mut progress = active.progress();
    for path in ["a", "b"] {
        progress = active.reviewed(&progress, &comparison, file(&files, path)).unwrap();
    }
    assert_eq!(active.progress(), progress);
    assert!(!active.cleared(&progress).unwrap().has_marks());
    assert!(!active.record.exists());
    let after: Vec<_> = ["review-0000000000000000", "review-ffffffffffffffff"]
        .iter()
        .map(|name| dir.join(name))
        .chain([other.record.clone()])
        .map(|path| untouched(&path))
        .collect();
    assert_eq!(before, after);
    assert_eq!(other.progress().mark(file(&files_b, "a")), Mark::Reviewed);
}

#[test]
fn panes_marking_at_once_keep_every_mark_of_every_review() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let stores: Vec<_> = ["topic-a", "topic-b"].map(|tip| store(&f.root, &state, "main", tip)).into();
    std::thread::scope(|scope| {
        for (saved, comparison, files) in &stores {
            for path in ["a", "b"] {
                let Some(file) = files.iter().find(|file| file.path == path) else { continue };
                scope.spawn(move || {
                    for _ in 0..20 {
                        saved.reviewed(&Progress::default(), comparison, file).unwrap();
                    }
                });
            }
        }
    });
    for (saved, _, files) in &stores {
        let progress = saved.progress();
        assert!(files.iter().all(|file| progress.mark(file) == Mark::Reviewed), "{progress:?}");
    }
}

#[test]
fn a_file_holding_another_review_is_refused_and_kept() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (other, comparison_b, files_b) = store(&f.root, &state, "main", "topic-b");
    other.reviewed(&other.progress(), &comparison_b, file(&files_b, "a")).unwrap();
    let (active, comparison, files) = store(&f.root, &state, "main", CHECKOUT);
    fs::copy(&other.record, &active.record).unwrap();
    let error = active.loaded().err().unwrap().to_string();
    assert!(error.contains("holds marks of another comparison"), "{error}");
    assert!(active.reviewed(&Progress::default(), &comparison, file(&files, "b")).is_err());
    assert!(active.cleared(&Progress::default()).is_err());
    assert_eq!(fs::read(&active.record).unwrap(), fs::read(&other.record).unwrap());
}

#[test]
fn earlier_head_marks_against_two_spellings_of_a_base_stay_apart() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files_a) = store(&f.root, &state, "main", CHECKOUT);
    f.git(&["checkout", "-q", "topic-b"]);
    let (_, on_b, files_b) = store(&f.root, &state, "refs/heads/main", CHECKOUT);
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let text = format!(
        "milo branch reviews 1\n{}{}{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files_a, "a")),
        earlier_review(&f.root, "refs/heads/main", CHECKOUT, &on_b),
        earlier_mark(file(&files_b, "a")),
    );
    fs::write(&marks, &text).unwrap();
    let (on_b_now, _, _) = store(&f.root, &state, "refs/heads/main", CHECKOUT);
    assert_eq!(on_b_now.progress().mark(file(&files_b, "a")), Mark::Reviewed);
    f.git(&["checkout", "-q", "topic-a"]);
    let (on_a_now, _, _) = store(&f.root, &state, "main", CHECKOUT);
    assert_eq!(on_a_now.progress().mark(file(&files_a, "a")), Mark::Reviewed);
    assert_eq!(on_b_now.progress().mark(file(&files_b, "a")), Mark::Reviewed);
}

#[test]
fn earlier_marks_for_other_names_of_the_checkout_are_kept_for_the_same_names() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    f.write("b", "b again on topic a\n");
    f.commit("second on topic a");
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let mut text = "milo branch reviews 1\n".to_owned();
    let reviews = [("main", "@", "a"), ("main", "HEAD~1", "a"), ("HEAD~1", CHECKOUT, "b"), ("HEAD~2", CHECKOUT, "a")];
    for (base, tip, path) in reviews {
        let repo = Repo::open(&f.root).unwrap();
        let comparison = Comparison::pin(&repo, base, tip, Mode::Branch).unwrap();
        let files = comparison.files(&repo).unwrap().files;
        text.push_str(&earlier_review(&f.root, base, tip, &comparison));
        text.push_str(&earlier_mark(file(&files, path)));
    }
    fs::write(&marks, &text).unwrap();
    for (base, tip, path) in &reviews[..3] {
        let (saved, _, files) = store(&f.root, &state, base, tip);
        assert_eq!(saved.progress().mark(file(&files, path)), Mark::Reviewed, "{base} {tip}");
    }
    let (named, _, files) = store(&f.root, &state, "main", "topic-a~1");
    assert_eq!(named.progress().mark(file(&files, "a")), Mark::Reviewed);
    // Every branch holds the commit two below topic-a, so no branch is chosen for it.
    let (shared_base, _, _) = store(&f.root, &state, "HEAD~2", CHECKOUT);
    let loaded = shared_base.loaded().unwrap();
    assert!(!loaded.progress.has_marks());
    let set_aside: Vec<_> = loaded.set_aside.iter().map(Option::as_deref).collect();
    assert_eq!(set_aside, [Some("refs/heads/main~2"), Some("refs/heads/topic-a~2"), Some("refs/heads/topic-b~2")]);
}

#[test]
fn reflog_and_upstream_walks_from_head_resolve_as_git_does() {
    let f = two_topics();
    f.git(&["checkout", "-q", "topic-b"]);
    f.git(&["checkout", "-q", "topic-a"]);
    f.git(&["branch", "-q", "--set-upstream-to=topic-b"]);
    let repo = Repo::open(&f.root).unwrap();
    for name in ["HEAD@{1}", "HEAD@{u}", "@{u}", "HEAD~1", "@^"] {
        let comparison = Comparison::pin(&repo, "main", name, Mode::Branch).unwrap();
        let git = std::process::Command::new("git")
            .arg("-C")
            .arg(&f.root)
            .args(["rev-parse", &format!("{name}^{{commit}}")])
            .output()
            .unwrap();
        assert_eq!(comparison.tip.hash, String::from_utf8(git.stdout).unwrap().trim(), "{name}");
    }
    let walked = Comparison::pin(&repo, "main", "HEAD~1", Mode::Branch).unwrap();
    assert_eq!(walked.tip.reference.as_deref(), Some("refs/heads/topic-a"));
    assert_eq!(Comparison::pin(&repo, "main", "HEAD@{1}", Mode::Branch).unwrap().tip.reference, None);
}

#[test]
fn a_review_loads_when_set_aside_marks_cannot_reach_their_owner() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files_a) = store(&f.root, &state, "main", CHECKOUT);
    let (owner, owner_comparison, _) = store(&f.root, &state, "main", "topic-a");
    owner.reviewed(&owner.progress(), &owner_comparison, file(&files_a, "b")).unwrap();
    fs::write(&owner.record, "broken\n").unwrap();
    f.git(&["checkout", "-q", "topic-b"]);
    let (on_b, comparison_b, files_b) = store(&f.root, &state, "main", CHECKOUT);
    let progress = on_b.reviewed(&on_b.progress(), &comparison_b, file(&files_b, "a")).unwrap();
    let marks = state.join("branch-review").join("marks");
    let text = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files_a, "a"))
    );
    fs::write(&marks, &text).unwrap();
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let text = frame(&mut pane, 80);
    assert!(row_says(&text, "Reviewed", "a") && !text.contains("Can't load"), "{text}");
    assert_eq!(on_b.progress(), progress);
    assert_eq!(fs::read_to_string(&owner.record).unwrap(), "broken\n");
}

#[test]
fn a_review_that_cannot_load_after_a_switch_shows_no_marks_of_the_last() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    pane.key(Key::Char('m'));
    f.git(&["checkout", "-q", "topic-b"]);
    let (on_b, _, _) = store(&f.root, &state, "main", CHECKOUT);
    fs::create_dir_all(on_b.record.parent().unwrap()).unwrap();
    fs::write(&on_b.record, "broken\n").unwrap();
    pane.key(Key::Char('r'));
    let text = frame(&mut pane, 80);
    assert!(text.contains("Can't load review marks") && row_says(&text, "Unread", "a"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_read_only_review_is_not_cleared() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (saved, comparison, files) = store(&f.root, &state, "main", CHECKOUT);
    let progress = saved.reviewed(&saved.progress(), &comparison, file(&files, "a")).unwrap();
    fs::set_permissions(&saved.record, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(saved.cleared(&progress).is_err());
    assert_eq!(saved.progress(), progress);
}

#[test]
fn combined_earlier_reviews_keep_a_mark_of_the_mode_as_it_still_is() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, _, first) = store(&f.root, &state, "main", "topic-a");
    f.git(&["update-index", "--chmod=+x", "a"]);
    f.git(&["commit", "-qm", "executable"]);
    let (_, at_second, second) = store(&f.root, &state, "refs/heads/main", "topic-a");
    f.write("b", "b changed again on topic a\n");
    f.commit("third");
    let (_, at_third, third) = store(&f.root, &state, "main", "topic-a");
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let text = format!(
        "milo branch reviews 1\n{}{}{}{}{}",
        earlier_review(&f.root, "main", "topic-a", &at_third),
        earlier_mark(file(&first, "a")),
        earlier_mark(file(&third, "b")),
        earlier_review(&f.root, "refs/heads/main", "topic-a", &at_second),
        earlier_mark(file(&second, "a")),
    );
    fs::write(&marks, &text).unwrap();
    let (saved, _, files) = store(&f.root, &state, "main", "topic-a");
    assert_eq!(saved.progress().mark(file(&files, "a")), Mark::Reviewed);
}

#[cfg(unix)]
#[test]
fn a_review_that_cannot_take_its_waiting_marks_cannot_be_changed() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (own, comparison, files) = store(&f.root, &state, "main", "topic-a");
    let progress = own.reviewed(&own.progress(), &comparison, file(&files, "b")).unwrap();
    fs::set_permissions(&own.record, fs::Permissions::from_mode(0o400)).unwrap();
    let path = waiting(&state, &f.root);
    let text = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &comparison),
        earlier_mark(file(&files, "a"))
    );
    fs::write(&path, &text).unwrap();
    let error = own.loaded().err().unwrap().to_string();
    assert!(error.contains("read-only"), "{error}");
    assert!(own.cleared(&progress).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    fs::set_permissions(&own.record, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(own.progress().mark(file(&files, "a")), Mark::Reviewed);
    assert!(!path.exists());
}

#[test]
fn marks_that_arrive_to_wait_while_a_pane_is_open_refuse_its_changes() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    pane.key(Key::Char('m'));
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    let marks = state.join("branch-review").join("marks");
    let text = format!(
        "milo branch reviews 1\n{}{}",
        earlier_review(&f.root, "main", CHECKOUT, &on_a),
        earlier_mark(file(&files, "b"))
    );
    fs::write(&marks, &text).unwrap();
    pane.key(Key::Char('C'));
    pane.key(Key::Char('y'));
    assert!(frame(&mut pane, 80).contains("marks changed in another pane"));
    pane.key(Key::Char('r'));
    let shown = frame(&mut pane, 80);
    assert!(row_says(&shown, "Reviewed", "a") && row_says(&shown, "Reviewed", "b"), "{shown}");
}

#[test]
fn waiting_marks_replaced_while_they_settle_are_settled_as_they_are_now() {
    let f = two_topics();
    let state = f.root.with_file_name("state");
    let (_, on_a, files) = store(&f.root, &state, "main", CHECKOUT);
    f.git(&["branch", "topic-a-copy"]);
    let marks = state.join("branch-review").join("marks");
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    let review = earlier_review(&f.root, "main", CHECKOUT, &on_a);
    fs::write(&marks, format!("milo branch reviews 1\n{review}{}", earlier_mark(file(&files, "a")))).unwrap();
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    pane.key(Key::Char('m'));
    assert!(waiting(&state, &f.root).exists());

    f.git(&["branch", "-D", "topic-a-copy"]);
    let both = format!("{}{}", earlier_mark(file(&files, "a")), earlier_mark(file(&files, "b")));
    fs::write(&marks, format!("milo branch reviews 1\n{review}{both}")).unwrap();
    pane.key(Key::Char('C'));
    pane.key(Key::Char('y'));
    assert!(frame(&mut pane, 80).contains("marks changed in another pane"));
    pane.key(Key::Char('r'));
    let shown = frame(&mut pane, 80);
    assert!(row_says(&shown, "Reviewed", "a") && row_says(&shown, "Reviewed", "b"), "{shown}");
    assert!(!waiting(&state, &f.root).exists());
    pane.key(Key::Char('C'));
    pane.key(Key::Char('y'));
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    let shown = frame(&mut pane, 80);
    assert!(row_says(&shown, "Unread", "a") && row_says(&shown, "Unread", "b"), "{shown}");
}

#[test]
fn snapshot_identity_includes_the_mode_and_both_paths() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, comp, files) = store(&f.root, &state, "main", CHECKOUT);
    let b = file(&files, "b");
    let renamed = file(&files, "renamed");
    saved.reviewed(&saved.progress(), &comp, b).unwrap();
    let progress = saved.reviewed(&saved.progress(), &comp, renamed).unwrap();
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
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    pane.key(Key::Char('m'));
    f.git(&["branch", "-m", "main", "renamed-base"]);
    pane.key(Key::Char('r'));
    let text = frame(&mut pane, 90);
    assert!(text.contains("Kept the last comparison") && text.contains("Reviewed"), "{text}");
    f.git(&["branch", "-m", "renamed-base", "main"]);
    let mut pane = Compare::open_in_state(&f.root, "main", CHECKOUT, None, Some(&state), Mode::Branch).unwrap();
    assert!(frame(&mut pane, 90).contains("Reviewed"));
}

#[test]
fn stale_panes_merge_marks_on_different_files_but_cannot_replace_newer_marks_or_clear_them() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, comp, files) = store(&f.root, &state, "main", CHECKOUT);
    let empty = saved.progress();
    let before = saved.reviewed(&empty, &comp, file(&files, "a")).unwrap();
    let second = saved.reviewed(&empty, &comp, file(&files, "b")).unwrap();
    assert_eq!(second.mark(file(&files, "a")), Mark::Reviewed);
    assert_eq!(second.mark(file(&files, "b")), Mark::Reviewed);
    f.write("a", "new a\n");
    f.commit("later");
    let (current, comp2, fresh) = store(&f.root, &state, "main", CHECKOUT);
    let newest = current.reviewed(&second, &comp2, file(&fresh, "a")).unwrap();
    assert!(saved.reviewed(&before, &comp, file(&files, "a")).is_err());
    assert!(saved.cleared(&before).is_err());
    assert_eq!(saved.progress(), newest);
}

#[test]
fn invalid_or_full_state_is_not_replaced_and_no_checkout_state_is_written() {
    let f = history();
    let state = f.root.with_file_name("state");
    let (saved, comp, files) = store(&f.root, &state, "main", CHECKOUT);
    let mark = file(&files, "a");
    let progress = saved.reviewed(&saved.progress(), &comp, mark).unwrap();
    let good = fs::read(&saved.record).unwrap();
    let mut huge = mark.clone();
    huge.path = "x".repeat(usize::try_from(LIMIT / 2).unwrap());
    assert!(saved.reviewed(&progress, &comp, &huge).is_err());
    assert_eq!(fs::read(&saved.record).unwrap(), good);
    fs::write(&saved.record, "unknown review format").unwrap();
    assert!(saved.loaded().is_err());
    assert!(saved.reviewed(&progress, &comp, mark).is_err());
    assert!(saved.cleared(&progress).is_err());
    assert_eq!(fs::read_to_string(&saved.record).unwrap(), "unknown review format");

    let checkout = f.root.join("state");
    let (saved, _, _) = store(&f.root, &checkout, "main", CHECKOUT);
    assert!(saved.reviewed(&Progress::default(), &comp, mark).is_err());
    assert!(!checkout.exists());
}
