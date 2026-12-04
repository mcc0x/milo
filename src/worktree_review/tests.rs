use std::fs;

use super::*;
use crate::fixture::Fixture;

fn sample() -> Fixture {
    let f = Fixture::new();
    f.write("shared.txt", "base text\n");
    f.write("gone.txt", "original deleted text\n");
    f.commit("base");
    f.git(&["worktree", "add", "-qb", "topic", "../other tree"]);
    f
}

fn linked_picker(f: &Fixture) -> Picker {
    let subdir = f.root.join("subdir");
    fs::create_dir_all(&subdir).unwrap();
    let mut p = Picker::open(&subdir).unwrap();
    p.tree = p.choices.iter().position(|c| c.branch() == "topic").unwrap();
    p
}

fn frame(p: &mut Picker) -> String {
    let mut screen = Screen::sized(100, 16);
    p.draw(&mut screen);
    screen.text().join("\n")
}

#[test]
fn reviews_each_layer_in_the_chosen_worktree_and_returns_without_writing() {
    let f = sample();
    f.write("shared.txt", "caller only\n");
    f.git(&["add", "shared.txt"]);
    let other = f.root.with_file_name("other tree");
    fs::write(other.join("shared.txt"), "target index\n").unwrap();
    f.git(&["-C", "../other tree", "add", "shared.txt"]);
    fs::write(other.join("shared.txt"), "target working file\n").unwrap();
    fs::remove_file(other.join("gone.txt")).unwrap();
    fs::write(other.join("new file.txt"), "target untracked\n").unwrap();
    let snapshot =
        || [".git/HEAD", ".git/index", ".git/refs/heads/main", "shared.txt"].map(|p| fs::read(f.root.join(p)).unwrap());
    let before = snapshot();
    let mut p = linked_picker(&f);
    p.help().assert_rows_fit(26);
    p.enter().unwrap();
    assert_eq!(p.files.as_ref().unwrap().len(), 4);
    for (layer, name, yes, no) in [
        ("Staged", "shared.txt", "target index", "target working file"),
        ("Unstaged", "shared.txt", "target working file", "base text"),
        ("Unstaged", "gone.txt", "original deleted text", "caller only"),
        ("Untracked", "new file.txt", "target untracked", "caller only"),
    ] {
        p.file = p.files.as_ref().unwrap().iter().position(|f| f.layer.label() == layer && f.path == name).unwrap();
        p.enter().unwrap();
        let text = frame(&mut p);
        assert!(text.contains(yes) && !text.contains(no) && text.contains("topic"), "{text}");
        p.key(Key::Char('e'));
        assert!(!p.editing());
        p.key(Key::Esc);
        assert!(p.reader.is_none());
    }
    p.key(Key::Esc);
    assert!(p.files.is_none());
    assert_eq!(p.choices[p.tree].branch(), "topic");
    let mut screen = Screen::sized(100, 16);
    p.draw(&mut screen);
    p.enter().unwrap();
    p.draw(&mut screen);
    assert!(!screen.text().join("\n").contains("(here)"));
    assert_eq!(snapshot(), before);
}

#[test]
fn clean_locked_detached_and_removed_targets_never_fall_back_to_the_caller() {
    let f = sample();
    f.write("shared.txt", "caller only\n");
    let mut p = linked_picker(&f);
    p.enter().unwrap();
    assert!(frame(&mut p).contains("Clean"));
    p.key(Key::Esc);
    f.git(&["worktree", "lock", "../other tree"]);
    assert!(p.enter().is_err());
    p.refresh().unwrap();
    assert_eq!(p.choices[p.tree].unavailable(), Some("Locked"));
    f.git(&["worktree", "unlock", "../other tree"]);
    p.refresh().unwrap();
    f.git(&["-C", "../other tree", "checkout", "-q", "--detach"]);
    assert!(p.enter().is_err());
    p.refresh().unwrap();
    assert_eq!(p.choices[p.tree].unavailable(), Some("No checked-out branch"));
    assert!(p.enter().is_err());
    f.git(&["-C", "../other tree", "checkout", "-q", "topic"]);
    p.refresh().unwrap();
    let other = f.root.with_file_name("other tree");
    fs::rename(&other, other.with_file_name("moved")).unwrap();
    assert!(p.enter().is_err());
    p.refresh().unwrap();
    assert_eq!(p.choices[p.tree].unavailable(), Some("Missing or unavailable"));
    assert!(p.files.is_none());
}

#[test]
fn rechecks_branch_and_worktree_membership_before_reading_the_selected_file() {
    let f = sample();
    let other = f.root.with_file_name("other tree");
    fs::write(other.join("shared.txt"), "target only\n").unwrap();
    let mut p = linked_picker(&f);
    p.enter().unwrap();
    f.git(&["-C", "../other tree", "switch", "-qc", "renamed"]);
    assert!(p.enter().is_err());
    assert!(p.reader.is_none());
    f.git(&["-C", "../other tree", "switch", "-q", "topic"]);
    fs::rename(other.join(".git"), other.join("registration")).unwrap();
    f.git(&["-C", "../other tree", "init", "-q", "-b", "topic"]);
    assert!(p.enter().is_err());
    assert!(p.reader.is_none());
}

#[test]
fn a_linked_caller_can_select_the_main_checkout() {
    let f = sample();
    let mut p = Picker::open(&f.root.with_file_name("other tree")).unwrap();
    assert!(p.choices[p.tree].here);
    assert_eq!(p.choices[p.tree].branch(), "topic");
    p.tree = p.choices.iter().position(|choice| choice.branch() == "main").unwrap();
    p.enter().unwrap();
    assert!(frame(&mut p).contains("Clean"));
}

#[test]
fn paste_goes_only_to_the_active_reader_prompt() {
    let f = sample();
    fs::write(f.root.with_file_name("other tree").join("shared.txt"), "lookup\n").unwrap();
    let mut p = linked_picker(&f);
    assert_eq!(p.paste(Some("lookup")), After::Ignored);
    p.enter().unwrap();
    p.enter().unwrap();
    p.key(Key::Char('/'));
    assert_eq!(p.paste(Some("lookup")), After::Stay);
    assert!(frame(&mut p).contains("Find: lookup"));
    p.key(Key::Esc);
    p.key(Key::Char(':'));
    assert_eq!(p.paste(Some("1")), After::Stay);
    assert!(p.editing());
    p.key(Key::Enter);
    assert!(!p.editing());
}

#[cfg(unix)]
#[test]
fn an_untracked_link_cannot_read_an_outside_file() {
    let f = sample();
    let other = f.root.with_file_name("other tree");
    let outside = f.root.with_file_name("outside");
    fs::write(&outside, "not part of this review\n").unwrap();
    std::os::unix::fs::symlink(outside, other.join("link.txt")).unwrap();
    let mut p = linked_picker(&f);
    p.enter().unwrap();
    p.enter().unwrap();
    let text = frame(&mut p);
    assert!(text.contains("Not a regular file") && !text.contains("not part of this review"), "{text}");
}
