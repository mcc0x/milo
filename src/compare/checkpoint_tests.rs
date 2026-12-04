use std::fs;
use std::path::{Path, PathBuf};

use super::note_tests::{note, note_lines, renamed};
use super::tests::{numbered, rev, screen};
use super::*;
use crate::fixture::Fixture;
use crate::keys::Key;
use crate::pane::{After, Pane};

fn open(root: &Path, tip: &str, state: &Path, path: Option<&str>) -> Compare {
    Compare::open_in_state(root, "main", tip, path, Some(state), Mode::Branch).unwrap()
}

fn frame(pane: &mut Compare) -> String {
    screen(pane, 110, 25).join("\n")
}

fn keys(pane: &mut Compare, chars: &str) {
    for c in chars.chars() {
        assert_eq!(pane.key(Key::Char(c)), After::Stay);
    }
}

fn record(state: &Path) -> PathBuf {
    fs::read_dir(state.join(if cfg!(unix) { "branch-checkpoints" } else { "branch-review" }))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|ext| ext == "checkpoint"))
        .unwrap()
}

#[test]
fn restarted_review_distinguishes_the_branch_from_a_saved_tip_even_after_rebase_and_prune() {
    let f = Fixture::new();
    f.write("base", "start\n");
    f.commit("base");
    f.git(&["checkout", "-qb", "topic"]);
    for name in ["retire", "stable", "change"] {
        f.write(name, &format!("review {name}\n"));
    }
    f.commit("A");
    let a = rev(&f, "topic");
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "HEAD", &state, Some("retire"));
    note(&mut pane, "should this be removed?");
    keys(&mut pane, "qm");
    pane.cursor = 0;
    keys(&mut pane, "m");
    pane.cursor = 2;
    keys(&mut pane, "ms");
    assert_eq!(pane.key(Key::Char('q')), After::Leave);
    drop(pane);

    f.write("fresh", "B only\n");
    f.write("change", "updated\n");
    f.commit("B");
    let b = rev(&f, "topic");
    let mut pane = open(&f.root, "topic", &state, None);
    assert!(frame(&mut pane).contains("Changed again"));
    keys(&mut pane, "v");
    assert_eq!(pane.comparison.old, a);
    assert!(pane.files.files.iter().any(|f| f.path == "fresh"));
    keys(&mut pane, "vs");
    let path = record(&state);
    let saved = fs::read(&path).unwrap();
    drop(pane);

    f.git(&["checkout", "-q", "main"]);
    f.write("upstream", "not agent feedback\n");
    f.commit("upstream");
    f.git(&["rebase", "main", "topic"]);
    f.git(&["rm", "-q", "retire"]);
    f.commit("C");
    f.write("base", "staged\n");
    f.git(&["add", "base"]);
    f.write("base", "unstaged\n");
    let index = fs::read(f.root.join(".git/index")).unwrap();
    let current = rev(&f, "HEAD");
    let mut pane = open(&f.root, "HEAD", &state, None);
    let branch = frame(&mut pane);
    for (name, label) in [("stable", "Reviewed"), ("change", "Changed again"), ("fresh", "Unread")] {
        assert!(branch.lines().any(|l| l.contains(name) && l.contains(label)), "{branch}");
    }
    assert!(pane.files.files.iter().all(|f| f.path != "upstream" && f.path != "retire"));
    keys(&mut pane, "v");
    assert_eq!((&pane.comparison.old, &pane.comparison.tip.hash), (&b, &current));
    let delta = frame(&mut pane);
    for text in ["Since saved review", "Net tree changes", "retire", "upstream"] {
        assert!(delta.contains(text), "{delta}");
    }
    assert!(!pane.files.files.iter().any(|f| f.path == "fresh"));
    keys(&mut pane, "p");
    let earlier = frame(&mut pane);
    for text in ["Earlier notes", "review retire", "should this be removed?", &a] {
        assert!(earlier.contains(text), "{earlier}");
    }
    keys(&mut pane, "v");
    assert!(screen(&mut pane, 30, 8).join("\n").contains("Feedback preview"));
    pane.key(Key::End);
    assert!(screen(&mut pane, 30, 8).join("\n").contains("should this be removed?"));
    keys(&mut pane, "v");
    keys(&mut pane, "qvr");
    assert_eq!(fs::read(&path).unwrap(), saved);

    f.git(&["reflog", "expire", "--expire=now", "--all"]);
    f.git(&["prune", "--expire=now"]);
    let mut pane = open(&f.root, "topic", &state, None);
    keys(&mut pane, "v");
    assert!(frame(&mut pane).contains("Delta unavailable"));
    keys(&mut pane, "p");
    assert!(frame(&mut pane).contains("review retire"));
    pane.key(Key::Down);
    keys(&mut pane, "o");
    let missing = frame(&mut pane);
    for text in ["Original source unavailable", "may have pruned it", "> 1 + review retire"] {
        assert!(missing.contains(text), "{missing}");
    }
    pane.key(Key::Esc);
    assert!(frame(&mut pane).contains("› 1. Earlier · retire"));
    assert_eq!(fs::read(path).unwrap(), saved);
    assert_eq!(fs::read(f.root.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read_to_string(f.root.join("base")).unwrap(), "unstaged\n");
    assert_eq!(rev(&f, "HEAD"), current);
}

#[test]
fn earlier_notes_open_both_original_sides_and_return_to_the_scrolled_list_in_either_review() {
    let f = renamed();
    let state = f.root.with_file_name("state");
    let old = rev(&f, "main");
    let tip = rev(&f, "feature");
    let mut pane = open(&f.root, "feature", &state, Some("src/new_name.rs"));
    for i in 1..=8 {
        note_lines(&mut pane, "fn old_three() {}", "fn new_three() {}", &format!("note {i}"));
    }
    keys(&mut pane, "qs");
    let path = record(&state);
    let saved = fs::read(&path).unwrap();
    drop(pane);

    f.write("src/new_name.rs", "today's committed source\n");
    f.commit("change the same path again");
    f.write("src/new_name.rs", "today's working source\n");
    let mut pane = open(&f.root, "feature", &state, None);
    for mode in ["Branch changes", "Since saved review"] {
        assert!(frame(&mut pane).contains(mode));
        keys(&mut pane, "p");
        let narrow = |pane: &mut Compare| screen(pane, 66, 12).join("\n");
        for _ in 0..8 {
            pane.key(Key::Down);
            narrow(&mut pane);
        }
        let list = narrow(&mut pane);
        assert!(list.contains("Earlier notes") && list.contains("› 8. Earlier · src/new_name.rs"), "{list}");
        assert!(!list.contains("The 8 waiting notes"), "{list}");
        keys(&mut pane, "o");
        for (side, hash, filename, present, absent) in [
            ("Old side", &old, "old_name.rs", "fn old_three() {}", "fn new_three() {}"),
            ("New side", &tip, "new_name.rs", "fn new_three() {}", "fn old_three() {}"),
        ] {
            let view = narrow(&mut pane);
            for text in [&format!("{side} · {}:3", short(hash)), filename, present, "line 4", "Tab other side"] {
                assert!(view.contains(text), "{view}");
            }
            assert!(!view.contains(absent) && !view.contains("today's"), "{view}");
            pane.help().assert_rows_fit(26);
            assert_eq!(pane.key(Key::Ctrl(b'i')), After::Stay);
        }
        pane.key(Key::Down);
        pane.key(Key::Esc);
        assert_eq!(narrow(&mut pane), list);
        keys(&mut pane, "q");
        assert!(frame(&mut pane).contains(mode));
        if mode == "Branch changes" {
            keys(&mut pane, "v");
        }
    }
    assert_eq!(fs::read(path).unwrap(), saved);
    assert_eq!(fs::read_to_string(f.root.join("src/new_name.rs")).unwrap(), "today's working source\n");
}

#[test]
fn a_note_on_a_deleted_file_opens_the_literal_old_path_at_the_noted_line() {
    let f = Fixture::new();
    let path = if cfg!(windows) { "-odd [abc];$(ignored).txt" } else { "-odd [*];$(ignored):\t\x1b.txt" };
    f.write(path, "before deletion\nquoted deleted line\nafter deletion\n");
    f.commit("base");
    f.git(&["checkout", "-qb", "topic"]);
    fs::remove_file(f.root.join(path)).unwrap();
    f.commit("delete the odd path");
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "topic", &state, Some(path));
    note_lines(&mut pane, "quoted deleted line", "quoted deleted line", "why delete this?");
    keys(&mut pane, "qsp");
    pane.key(Key::Down);
    keys(&mut pane, "o");
    let view = frame(&mut pane);
    for text in ["Old side", ":2 · Original source", "before deletion", "quoted deleted line", "after deletion"] {
        assert!(view.contains(text), "{view}");
    }
    assert!(!view.contains("Tab other side"), "{view}");
    assert!(!f.root.join(path).exists());
}

#[test]
fn original_source_jumps_to_the_saved_line_at_a_reused_path_and_ignores_replacement_refs() {
    let f = Fixture::new();
    f.write("same.txt", &numbered(1..=120, &[]));
    f.commit("base");
    f.git(&["checkout", "-qb", "topic"]);
    f.write("same.txt", &numbered(1..=120, &[(79, "original context"), (80, "original note target")]));
    f.commit("original topic");
    let original = rev(&f, "topic");
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "topic", &state, Some("same.txt"));
    note_lines(&mut pane, "original note target", "original note target", "check original");
    keys(&mut pane, "qs");
    drop(pane);

    f.write("same.txt", &numbered(1..=120, &[(79, "different context"), (80, "original note target")]));
    f.commit("keep the exact same quoted line but change its surroundings");
    f.git(&["checkout", "-qb", "replacement", "main"]);
    f.write("same.txt", &numbered(1..=120, &[(79, "replacement context"), (80, "original note target")]));
    f.commit("different history");
    f.git(&["replace", &original, "replacement"]);
    f.git(&["checkout", "-q", "topic"]);
    f.write("same.txt", "today's working source\n");
    let mut pane = open(&f.root, "topic", &state, None);
    keys(&mut pane, "p");
    pane.key(Key::Down);
    keys(&mut pane, "o");
    let view = frame(&mut pane);
    for text in [&format!("New side · {}:80", short(&original)), "original context", "original note target"] {
        assert!(view.contains(text), "{view}");
    }
    for text in ["line 1 ", "different context", "replacement context", "today's working source"] {
        assert!(!view.contains(text), "{view}");
    }
    keys(&mut pane, "e");
    assert!(frame(&mut pane).contains("Read-only"));
    assert_eq!(fs::read_to_string(f.root.join("same.txt")).unwrap(), "today's working source\n");
}

#[test]
fn a_stale_pane_cannot_overwrite_a_save_clear_or_recreate_and_reload_discards_nothing_silently() {
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut stale = open(&f.root, "feature", &state, Some("src/new_name.rs"));
    note(&mut stale, "unsaved in this pane");
    keys(&mut stale, "q");
    let mut first = open(&f.root, "HEAD", &state, Some("src/new_name.rs"));
    note_lines(&mut first, "fn old_three() {}", "fn new_three() {}", "keep both sides");
    let original = first.taking().text();
    keys(&mut first, "qms");
    let path = record(&state);
    let saved = fs::read(&path).unwrap();
    keys(&mut stale, "s");
    assert!(frame(&mut stale).contains("another pane"));
    keys(&mut stale, "r");
    assert!(frame(&mut stale).contains("discard unsaved note changes?"));
    stale.key(Key::Esc);
    assert!(stale.taking().text().unwrap().contains("unsaved in this pane"));
    assert_eq!(fs::read(&path).unwrap(), saved);
    keys(&mut stale, "ry");
    assert_eq!(stale.taking().text(), original);
    assert_eq!(stale.taking().anchors(), first.taking().anchors());
    keys(&mut first, "X");
    first.key(Key::Esc);
    assert_eq!(fs::read(&path).unwrap(), saved);
    keys(&mut first, "Xy");
    assert_eq!(first.taking().count(), 0);
    let cleared = fs::read(&path).unwrap();
    assert!(cleared.len() < saved.len());
    assert!(frame(&mut first).contains("Reviewed"));
    keys(&mut stale, "Xys");
    assert!(frame(&mut stale).contains("another pane"));
    assert_eq!(fs::read(&path).unwrap(), cleared);
    keys(&mut first, "s");
    keys(&mut stale, "s");
    assert!(frame(&mut stale).contains("another pane"));
    keys(&mut stale, "r");
    assert_eq!(stale.taking().count(), 0);
}

#[test]
fn notes_and_checkpoints_never_cross_worktrees_or_branches_or_follow_a_recreated_path() {
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "HEAD", &state, Some("src/new_name.rs"));
    note(&mut pane, "original words");
    keys(&mut pane, "qms");
    let linked = f.root.with_file_name("linked");
    f.git(&["worktree", "add", "--detach", linked.to_str().unwrap(), "feature"]);
    assert_eq!(open(&linked, "feature", &state, None).taking().count(), 0);
    f.git(&["checkout", "-qb", "other"]);
    keys(&mut pane, "r");
    assert_eq!(pane.taking().count(), 0);
    keys(&mut pane, "v");
    assert!(frame(&mut pane).contains("No saved review"));
    f.git(&["checkout", "-q", "feature"]);
    f.git(&["rm", "src/new_name.rs"]);
    f.commit("remove");
    f.write("src/new_name.rs", "completely different\n");
    f.commit("recreate");
    keys(&mut pane, "r");
    assert!(frame(&mut pane).contains("Changed again"));
    keys(&mut pane, "p");
    assert!(frame(&mut pane).contains("Earlier notes"));
}

#[test]
fn failed_or_oversize_storage_preserves_the_saved_round_and_local_notes() {
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "HEAD", &state, Some("src/new_name.rs"));
    note(&mut pane, "keep local");
    keys(&mut pane, "qs");
    let path = record(&state);
    let saved = fs::read(&path).unwrap();
    let perms = fs::metadata(&path).unwrap().permissions();
    let mut ro = perms.clone();
    ro.set_readonly(true);
    fs::set_permissions(&path, ro).unwrap();
    keys(&mut pane, "Xy");
    assert!(frame(&mut pane).contains("Couldn't clear review"));
    assert_eq!(pane.taking().count(), 1);
    assert_eq!(fs::read(&path).unwrap(), saved);
    fs::set_permissions(&path, perms).unwrap();
    let oversize = vec![b'x'; (1 << 20) + 1];
    fs::write(&path, &oversize).unwrap();
    keys(&mut pane, "s");
    assert!(frame(&mut pane).contains("Couldn't save review"));
    assert_eq!(fs::read(&path).unwrap(), oversize);
    fs::write(&path, saved).unwrap();
    assert_eq!(open(&f.root, "HEAD", &state, None).taking().text(), pane.taking().text());
}

#[test]
fn too_many_excerpt_bytes_cannot_replace_the_previous_checkpoint() {
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "HEAD", &state, None);
    keys(&mut pane, "s");
    let saved = fs::read(record(&state)).unwrap();
    pane.key(Key::Enter);
    let long = "🌱".repeat(crate::review::notes::NOTE_LIMIT);
    for _ in 0..34 {
        screen(&mut pane, 80, 20);
        keys(&mut pane, "i");
        pane.key(Key::Enter);
        assert_eq!(pane.paste(Some(&long)), After::Stay);
        pane.key(Key::Enter);
    }
    keys(&mut pane, "qs");
    assert!(frame(&mut pane).contains("exceed 1 MiB"));
    assert!(pane.holds_drafts());
    assert_eq!(pane.taking().count(), 34);
    assert_eq!(fs::read(record(&state)).unwrap(), saved);
}

#[test]
fn a_mode_change_after_saving_needs_review_even_with_the_same_paths_and_blob_ids() {
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "feature", &state, None);
    keys(&mut pane, "ms");
    f.git(&["update-index", "--chmod=+x", "src/new_name.rs"]);
    f.git(&["commit", "-qm", "mode change"]);
    let mut pane = open(&f.root, "HEAD", &state, None);
    assert!(frame(&mut pane).contains("Changed again"));
    keys(&mut pane, "v");
    assert!(pane.files.files.iter().any(|f| f.mode_only()));
}

#[cfg(unix)]
#[test]
fn checkpoint_is_private_and_a_link_cannot_redirect_a_save_into_the_checkout() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "HEAD", &state, None);
    keys(&mut pane, "s");
    let path = record(&state);
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let mut reopened = open(&f.root, "HEAD", &state, None);
    assert!(frame(&mut reopened).contains("invalid saved review"));
    let target = f.root.join("src/new_name.rs");
    let original = fs::read(&target).unwrap();
    fs::remove_file(&path).unwrap();
    symlink(&target, &path).unwrap();
    keys(&mut pane, "s");
    assert!(frame(&mut pane).contains("Couldn't save review"));
    assert!(fs::symlink_metadata(path).unwrap().is_symlink());
    assert_eq!(fs::read(target).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn a_checkpoint_after_file_marks_leaves_the_marks_and_their_permissions_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "HEAD", &state, None);
    keys(&mut pane, "m");
    let marks = state.join("branch-review");
    fs::set_permissions(&marks, fs::Permissions::from_mode(0o775)).unwrap();
    let mark = fs::read_dir(&marks).unwrap().next().unwrap().unwrap().path();
    let bytes = fs::read(&mark).unwrap();
    let mut pane = open(&f.root, "HEAD", &state, Some("src/new_name.rs"));
    note(&mut pane, "keep the original quote");
    keys(&mut pane, "qs");
    assert!(frame(&mut pane).contains("with 1 note"));
    let path = record(&state);
    assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(&marks).unwrap().permissions().mode() & 0o777, 0o775);
    assert_eq!(fs::read(&mark).unwrap(), bytes);
    let mut pane = open(&f.root, "HEAD", &state, None);
    assert!(frame(&mut pane).contains("Reviewed"));
    assert!(pane.taking().text().unwrap().contains("keep the original quote"));
}

#[cfg(unix)]
#[test]
fn an_existing_shared_or_linked_checkpoint_directory_is_not_used_or_repermissioned() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let f = renamed();
    let state = f.root.with_file_name("state");
    let dir = state.join("branch-checkpoints");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o775)).unwrap();
    let mut pane = open(&f.root, "HEAD", &state, None);
    keys(&mut pane, "s");
    assert!(frame(&mut pane).contains("writable by other users"));
    assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o775);
    let empty = state.join("empty");
    fs::rename(&dir, &empty).unwrap();
    symlink(&empty, &dir).unwrap();
    keys(&mut pane, "s");
    assert!(frame(&mut pane).contains("Couldn't save review"));
    assert_eq!(empty.read_dir().unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn an_existing_private_checkpoint_keeps_its_location_and_generation() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = renamed();
    let state = f.root.with_file_name("state");
    let mut pane = open(&f.root, "HEAD", &state, None);
    keys(&mut pane, "sm");
    let path = record(&state);
    let marks = state.join("branch-review");
    fs::set_permissions(&marks, fs::Permissions::from_mode(0o700)).unwrap();
    let original = marks.join(path.file_name().unwrap());
    fs::rename(&path, &original).unwrap();
    let mut first = open(&f.root, "HEAD", &state, None);
    let mut stale = open(&f.root, "HEAD", &state, None);
    assert!(frame(&mut first).contains("Since saved review"));
    keys(&mut first, "Xy");
    keys(&mut stale, "s");
    assert!(frame(&mut stale).contains("another pane"));
    assert!(!path.exists());
    assert_eq!(fs::read_to_string(original).unwrap().lines().count(), 2);
}
