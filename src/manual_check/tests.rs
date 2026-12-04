use std::io::Cursor;
use std::sync::Barrier;

use super::*;
use crate::fixture::Fixture;

fn setup() -> (Fixture, Worktree, Store) {
    let fixture = Fixture::new();
    fixture.write("app.txt", "A\n");
    fixture.commit("A");
    let worktree = Worktree::find(&fixture.root).unwrap();
    let store = Store::new(fixture.root.parent().unwrap(), &worktree).unwrap();
    (fixture, worktree, store)
}

fn interact(
    action: Action,
    dir: &Path,
    worktree: &Worktree,
    store: &Store,
    answers: &str,
) -> Result<&'static str, String> {
    change(action, dir, worktree, store, store.load()?, &mut Cursor::new(answers), &mut Vec::new())
}

#[test]
fn reopening_at_another_revision_retains_earlier_observations() {
    let (fixture, worktree, store) = setup();
    let dir = &fixture.root;
    let revision_a = worktree.revision();
    assert_eq!(revision_a.changes, Changes::NoneReported);
    interact(Action::Define, dir, &worktree, &store, "Open Preferences; press Escape\nReturns to the same tab\n")
        .unwrap();
    interact(Action::Record, dir, &worktree, &store, "Preview A\nLinux terminal\nReturned to the same tab\n").unwrap();
    fixture.write("app.txt", "B\n");
    fixture.commit("B");
    let reopened = Worktree::find(dir).unwrap();
    let state = Store::new(dir.parent().unwrap(), &reopened).unwrap();
    let revision_b = reopened.revision();
    assert_ne!(revision_a.oid, revision_b.oid);
    let before = report(&revision_b, &state.load().unwrap().unwrap());
    assert!(before.contains("Not checked on this revision.\n\nEarlier observations"));
    assert!(before.contains("Returned to the same tab") && before.contains(revision_a.oid.as_deref().unwrap()));
    fixture.write("untracked.txt", "local edit");
    interact(Action::Record, dir, &reopened, &state, "\nLinux terminal\nOpened a new tab instead\n").unwrap();
    std::fs::remove_file(dir.join("untracked.txt")).unwrap();
    let after = report(&reopened.revision(), &state.load().unwrap().unwrap());
    assert!(after.contains("Build you stated (not verified): Unknown (not stated)"));
    assert!(after.contains("Checkout then: Dirty (uncommitted changes"));
    assert!(after.contains("Observed by you: Opened a new tab instead"));
    assert!(after.contains("Observed by you: Returned to the same tab"));
    assert!(after.contains("The checkout is not proof of the running build."));
    fixture.git(&["switch", "--detach", revision_a.oid.as_deref().unwrap()]);
    let restored = report(&worktree.revision(), &state.load().unwrap().unwrap());
    assert!(restored.find("Returned to the same tab").unwrap() < restored.find("Opened a new tab instead").unwrap());
    assert!(!restored.contains("Not checked on this revision"));
    assert_eq!(interact(Action::Clear, dir, &worktree, &state, "no\n").unwrap(), "Canceled. Nothing deleted.",);
    assert!(state.load().unwrap().is_some());
    interact(Action::Clear, dir, &worktree, &state, "delete\n").unwrap();
    assert!(state.load().unwrap().is_none());
}

#[test]
fn subdirectories_share_a_check_but_linked_worktrees_do_not() {
    let (fixture, worktree, store) = setup();
    interact(Action::Define, &fixture.root, &worktree, &store, "Open app\nApp opens\n").unwrap();
    fixture.write("nested/ignored.txt", "nested");
    let nested = Worktree::find(&fixture.root.join("nested")).unwrap();
    assert_eq!(nested, worktree);
    let state = fixture.root.parent().unwrap();
    assert!(Store::new(state, &nested).unwrap().load().unwrap().is_some());
    let linked = state.join("linked");
    fixture.git(&["worktree", "add", "--detach", linked.to_str().unwrap()]);
    let linked = Worktree::find(&linked).unwrap();
    assert_eq!(linked.revision().oid, worktree.revision().oid);
    assert_ne!(linked.key, worktree.key);
    assert!(Store::new(state, &linked).unwrap().load().unwrap().is_none());
    assert!(Store::new(&fixture.root.join("local-state"), &worktree).is_err());
    assert!(Store::new(&worktree.git_dir, &worktree).is_err());
    let shared_metadata = worktree.git_dir.join("local-state");
    assert!(Store::new(&shared_metadata, &linked).is_err());
    assert!(!shared_metadata.exists());
}

#[test]
fn concurrent_results_survive_and_stale_edits_do_not_delete_or_resurrect_them() {
    let (fixture, worktree, store) = setup();
    let dir = &fixture.root;
    interact(Action::Define, dir, &worktree, &store, "Open app\nApp opens\n").unwrap();
    let old = store.load().unwrap().unwrap();
    let id = old.definition.id;
    let oid = worktree.revision().oid.unwrap();
    let observation = |result: &str| Observation {
        oid: oid.clone(),
        changes: Changes::Unknown,
        build: String::new(),
        environment: "Terminal".into(),
        result: result.into(),
    };
    let start = Barrier::new(2);
    std::thread::scope(|scope| {
        for result in ["Opened", "Did not open"] {
            let (start, store, observation) = (&start, &store, observation(result));
            scope.spawn(move || {
                start.wait();
                store.record(id, observation).unwrap();
            });
        }
    });
    assert!(store.clear(&old).unwrap_err().contains("Nothing deleted"));
    let saved = store.load().unwrap().unwrap();
    assert_eq!(saved.observations.len(), 2);
    let shown = report(&worktree.revision(), &saved);
    assert!(shown.contains("Observed by you: Opened") && shown.contains("Observed by you: Did not open"));
    assert!(shown.contains("Checkout then: Unknown (Git status could not be read)"));
    store.clear(&saved).unwrap();
    interact(Action::Define, dir, &worktree, &store, "Open app\nApp opens\n").unwrap();
    assert!(store.record(id, observation("Stale")).unwrap_err().contains("cleared or replaced"));
    assert!(store.load().unwrap().unwrap().observations.is_empty());
}

#[test]
fn input_is_bounded_and_terminal_controls_do_not_survive_storage_or_display() {
    let (fixture, worktree, store) = setup();
    let dir = &fixture.root;
    let detail = "x".repeat(TEXT_LIMIT);
    let over = format!("{detail}x");
    assert!(interact(Action::Define, dir, &worktree, &store, &format!("{over}\nunused\n")).is_err());
    assert!(interact(Action::Define, dir, &worktree, &store, "Steps\nInterrupted").is_err());
    assert!(store.load().unwrap().is_none());
    interact(Action::Define, dir, &worktree, &store, &format!("Open\tapp\r\n{detail}\r\n")).unwrap();
    let answers = "\x1b]52;test\x07\nLab\u{202e} terminal\nWorked\u{009b}0m\n";
    for _ in 0..OBSERVATION_LIMIT {
        interact(Action::Record, dir, &worktree, &store, answers).unwrap();
    }
    assert!(interact(Action::Record, dir, &worktree, &store, answers).unwrap_err().contains("16 observations"));
    let check = store.load().unwrap().unwrap();
    assert_eq!(check.definition.steps, "Open app");
    assert_eq!(check.definition.expected, detail);
    assert_eq!(check.observations.len(), OBSERVATION_LIMIT);
    let display = report(&worktree.revision(), &check);
    assert!(display.contains("Build you stated (not verified): ]52;test"));
    assert!(display.contains("Environment you stated: Lab terminal"));
    assert!(display.contains("Observed by you: Worked0m"));
    assert!(!display.contains(['\x1b', '\x07', '\u{202e}', '\u{009b}']));
}
