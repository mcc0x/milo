use std::fs;
use std::time::{Duration, SystemTime};

use super::*;

const A: &str = include_str!("../../tests/plan_review/rollout-a.md");
const B: &str = include_str!("../../tests/plan_review/rollout-b.md");

struct Lab {
    fixture: crate::fixture::Fixture,
    screen: Screen,
}

impl Lab {
    fn new() -> Self {
        let fixture = crate::fixture::Fixture::folder();
        fixture.write("rollout.md", A);
        Self { fixture, screen: Screen::sized(82, 23) }
    }

    fn state(&self) -> PathBuf {
        self.fixture.root.with_file_name("state")
    }

    fn plan(&self) -> PathBuf {
        self.fixture.root.join("rollout.md")
    }

    fn open(&self) -> PlanReview {
        PlanReview::open_in(&self.plan(), &self.state()).unwrap()
    }

    fn frame(&mut self, pane: &mut PlanReview) -> String {
        pane.draw(&mut self.screen);
        self.screen.text().join("\n")
    }

    fn keys(&mut self, pane: &mut PlanReview, keys: &[Key]) -> String {
        for &key in keys {
            self.screen.emitted();
            pane.key(key);
            pane.draw(&mut self.screen);
        }
        self.screen.text().join("\n")
    }

    fn packet(&mut self) -> Option<String> {
        let data = String::from_utf8_lossy(&self.screen.emitted()).into_owned();
        data.split_once("\x1b]52;c;").and_then(|(_, tail)| tail.split_once("\x1b\\")).map(|(payload, _)| payload.into())
    }
}

fn clipboard_packet(text: &str) -> String {
    let mut payload = Vec::new();
    crate::picture::append_base64(text.as_bytes(), &mut payload);
    String::from_utf8(payload).unwrap()
}

#[test]
fn the_second_duplicate_heading_owns_its_quote_and_copy_is_explicit() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    let id = pane.source.as_ref().unwrap().id();
    assert!(lab.frame(&mut pane).contains(&id));
    assert!(!lab.state().exists());
    let frame =
        lab.keys(&mut pane, &[Key::Down, Key::Down, Key::Down, Key::Down, Key::Char('v'), Key::Down, Key::Char('i')]);
    assert!(frame.contains("Lines 5–6"), "{frame}");
    assert!(frame.contains("> ## Verification"), "{frame}");
    pane.paste(Some("Separate this from rollout.\x1b"));
    lab.keys(&mut pane, &[Key::Enter]);
    assert_eq!(lab.packet(), None);
    let frame = lab.keys(&mut pane, &[Key::Char('p')]);
    assert!(frame.contains("Plan review: Revise"));
    assert!(frame.contains("> Roll back by dropping the old index."));
    assert!(!frame.contains("> Probe the read replica."));
    assert_eq!(lab.packet(), None);
    assert_eq!(pane.rounds[0].verdict, None);
    let frame = lab.keys(&mut pane, &[Key::Char('c')]);
    let expected = format!(
        "Plan review: Revise\nPlan: rollout.md\nSnapshot: {id}\n\nLines 5–6\n\n> ## Verification\n\
         > Roll back by dropping the old index.\n\nSeparate this from rollout.\n\n"
    );
    assert_eq!(lab.packet(), Some(clipboard_packet(&expected)), "{frame}");
    assert_eq!(fs::read_to_string(lab.plan()).unwrap(), A);
    let reopened = lab.open();
    assert_eq!(reopened.rounds[0].source.text, A);
    assert_eq!(reopened.rounds[0].verdict, Some(Verdict::Revise));
}

#[test]
fn changing_the_file_during_a_comment_keeps_its_deleted_quote_and_old_location() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    let old_id = pane.source.as_ref().unwrap().id();
    lab.frame(&mut pane);
    let frame = lab.keys(&mut pane, &[Key::Down, Key::Down, Key::Char('i')]);
    assert!(frame.contains("> Probe the read replica."), "{frame}");
    pane.paste(Some("Name the health endpoint."));
    fs::write(lab.plan(), B).unwrap();
    pane.check();
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("Plan changed"));
    assert!(frame.contains("> Probe the read replica."));
    let frame = lab.keys(&mut pane, &[Key::Enter]);
    assert!(frame.contains("Comment saved to earlier snapshot."));
    let mut pane = lab.open();
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("Plan changes"));
    assert!(frame.contains(&old_id));
    assert!(frame.contains("− 3  Probe the read replica."));
    assert!(frame.contains("+ 5  Check the new endpoint."));
    let frame = lab.keys(&mut pane, &[Key::Esc]);
    assert!(!frame.contains("*"), "{frame}");
    assert!(frame.contains("No decision on this snapshot"));
    let frame = lab.keys(&mut pane, &[Key::Char('p')]);
    assert!(frame.contains("Add a comment"));
    assert_eq!(lab.packet(), None);
    let frame = lab.keys(&mut pane, &[Key::Char('n')]);
    assert!(frame.contains(&format!("Saved snapshot {old_id}")));
    assert!(frame.contains("Line 3"));
    assert!(frame.contains("> Probe the read replica."));
    assert!(frame.contains("Name the health endpoint."));
    assert!(!frame.contains("> Check the new endpoint."));
    assert_eq!(fs::read_to_string(lab.plan()).unwrap(), B);
}

#[test]
fn approval_names_the_snapshot_and_a_changed_file_blocks_a_painted_preview() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    let id = pane.source.as_ref().unwrap().id();
    lab.frame(&mut pane);
    let frame = lab.keys(&mut pane, &[Key::Char('a')]);
    assert!(frame.contains("Approved for this snapshot only."));
    assert!(frame.contains(&id));
    assert_eq!(lab.packet(), None);
    assert!(!lab.state().exists());
    lab.keys(&mut pane, &[Key::Char('c')]);
    let receipt =
        format!("Plan review: Approved\nPlan: rollout.md\nSnapshot: {id}\n\nApproved for this snapshot only.\n");
    assert_eq!(lab.packet(), Some(clipboard_packet(&receipt)));
    lab.keys(&mut pane, &[Key::Char('a')]);
    fs::write(lab.plan(), B).unwrap();
    let frame = lab.keys(&mut pane, &[Key::Char('c')]);
    assert!(frame.contains("Copy blocked"));
    assert_eq!(lab.packet(), None);
    let mut pane = lab.open();
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("No decision on this snapshot"));
    assert!(!frame.contains("Saved verdict: Approved"));
    assert_eq!(pane.rounds[0].source.text, A);
    lab.keys(&mut pane, &[Key::Esc, Key::Char('n')]);
    assert!(lab.frame(&mut pane).contains(&format!("Saved snapshot {id}\n Saved verdict: Approved")));
}

#[test]
fn restoring_the_same_text_does_not_restore_its_approval_and_retention_is_bounded() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    let old = pane.source.as_ref().unwrap().clone();
    lab.frame(&mut pane);
    lab.keys(&mut pane, &[Key::Char('a'), Key::Char('c')]);

    fs::write(lab.plan(), B).unwrap();
    lab.keys(&mut pane, &[Key::Char('r'), Key::Esc, Key::Char('a'), Key::Char('c')]);
    assert_eq!(pane.rounds.len(), 2);
    fs::write(lab.plan(), A).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(lab.plan())
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(5))
        .unwrap();
    let mut pane = lab.open();
    assert_ne!(pane.source.as_ref().unwrap().id(), old.id());
    assert!(lab.frame(&mut pane).contains("No decision on this snapshot"));
    lab.keys(&mut pane, &[Key::Esc, Key::Char('a'), Key::Char('c')]);
    let reopened = lab.open();
    assert_eq!(reopened.rounds.len(), 2);
    assert_eq!(reopened.rounds[0].source.text, B);
    assert_eq!(reopened.rounds[1].source.text, A);
    assert!(!reopened.rounds.iter().any(|round| round.source == old));
}

#[test]
fn clear_is_confirmed_local_to_this_path_and_refuses_to_resurrect_in_another_pane() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    lab.frame(&mut pane);
    lab.keys(&mut pane, &[Key::Char('a'), Key::Char('c')]);
    let mut other = lab.open();
    lab.frame(&mut other);
    lab.keys(&mut other, &[Key::Char('i')]);
    other.paste(Some("Uncommitted comment."));
    lab.fixture.write("nested/rollout.md", A);
    let other_path = lab.fixture.root.join("nested/rollout.md");
    let mut different_plan = PlanReview::open_in(&other_path, &lab.state()).unwrap();
    assert!(different_plan.rounds.is_empty());
    lab.frame(&mut different_plan);
    lab.keys(&mut different_plan, &[Key::Char('a'), Key::Char('c')]);

    lab.keys(&mut pane, &[Key::Char('C'), Key::Esc]);
    assert_eq!(lab.open().rounds.len(), 1);
    let frame = lab.keys(&mut pane, &[Key::Char('C'), Key::Enter]);
    assert!(frame.contains("Saved review cleared. Plan unchanged."), "{frame}");
    assert_eq!(lab.packet(), None);
    assert_eq!(fs::read_to_string(lab.plan()).unwrap(), A);
    assert!(lab.open().rounds.is_empty());
    assert_eq!(PlanReview::open_in(&other_path, &lab.state()).unwrap().rounds.len(), 1);

    let frame = lab.keys(&mut other, &[Key::Enter]);
    assert!(frame.contains("another pane changed this review"), "{frame}");
    assert!(frame.contains("Uncommitted comment."));
    assert!(lab.open().rounds.is_empty());
}

#[test]
fn a_deleted_plan_keeps_its_saved_note_but_cannot_copy_approval() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    lab.frame(&mut pane);
    lab.keys(&mut pane, &[Key::Char('i')]);
    pane.paste(Some("Mention the staging run."));
    lab.keys(&mut pane, &[Key::Enter, Key::Char('a')]);
    fs::remove_file(lab.plan()).unwrap();
    let frame = lab.keys(&mut pane, &[Key::Char('c')]);
    assert!(frame.contains("Plan unavailable"));
    assert_eq!(lab.packet(), None);
    let mut pane = lab.open();
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("Mention the staging run."));
    assert_eq!(pane.rounds[0].verdict, None);
}

#[test]
fn a_reload_before_the_clipboard_frame_cannot_validate_an_older_receipt() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    lab.frame(&mut pane);
    lab.keys(&mut pane, &[Key::Char('a')]);
    pane.key(Key::Char('c'));
    fs::write(lab.plan(), B).unwrap();
    pane.key(Key::Char('r'));
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("Plan changed. Nothing copied."));
    assert!(frame.contains("No decision on this snapshot"));
    assert_eq!(lab.packet(), None);
    assert_eq!(pane.rounds[0].source.text, A);
}

#[test]
fn diff_numbers_the_old_and_new_locations_without_moving_notes() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    lab.frame(&mut pane);
    lab.keys(&mut pane, &[Key::End, Key::Char('i')]);
    pane.paste(Some("This is the old maintenance wording."));
    lab.keys(&mut pane, &[Key::Enter]);
    fs::write(lab.plan(), B).unwrap();
    let mut pane = lab.open();
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("− 7  Turn off maintenance mode."));
    assert!(frame.contains("+ 2  Turn off maintenance mode."));
    let frame = lab.keys(&mut pane, &[Key::Esc]);
    assert!(!frame.contains("*"));
    let frame = lab.keys(&mut pane, &[Key::Char('n')]);
    assert!(frame.contains("Line 7"));
    assert!(frame.contains("> Turn off maintenance mode."));
}

#[test]
fn jumps_follow_displayed_changes_and_leave_the_saved_snapshot_alone() {
    let mut lab = Lab::new();
    let gap: String = (1..=250).map(|i| format!("Unchanged checkpoint {i}.\n")).collect();
    let old = format!("# Rollout\n## Verification\nRetire the old alarm.\n{gap}## Verification\n");
    let new = format!(
        "# Rollout\n## Verification\n{gap}## Verification\nProbe the read replica and record the peak latency.\n"
    );
    fs::write(lab.plan(), &old).unwrap();
    let mut pane = lab.open();
    lab.frame(&mut pane);
    lab.keys(&mut pane, &[Key::Down, Key::Down, Key::Char('i')]);
    pane.paste(Some("Keep the original alarm until rollout."));
    let frame = lab.keys(&mut pane, &[Key::Enter, Key::Char('a'), Key::Char('c')]);
    assert!(lab.packet().is_some(), "{frame}");
    let saved = pane.rounds.clone();
    assert_eq!(saved[0].verdict, Some(Verdict::Approve));
    let state = fs::read_dir(lab.state().join("plan-review"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "review"))
        .unwrap();
    let bytes = fs::read(&state).unwrap();
    let modified = fs::metadata(&state).unwrap().modified().unwrap();

    fs::write(lab.plan(), &new).unwrap();
    lab.screen = Screen::sized(MIN_WIDTH, MIN_HEIGHT);
    let frame = lab.keys(&mut pane, &[Key::Char('r')]);
    assert!(frame.contains("Plan changes · 1/2"), "{frame}");
    assert!(frame.contains(">− 3  Retire the old alarm"), "{frame}");
    assert!(frame.contains("[ prev  ] next  Esc back"), "{frame}");
    assert!(!frame.contains("Probe the read replica"), "{frame}");
    let opened = pane.source.clone();

    let frame = lab.keys(&mut pane, &[Key::Char('[')]);
    assert!(frame.contains("First change"), "{frame}");
    let frame = lab.keys(&mut pane, &[Key::Down]);
    assert!(frame.contains("Plan changes · 1/2"), "{frame}");
    assert!(frame.lines().nth(BODY).unwrap().trim_matches([' ', '▐']).is_empty(), "{frame}");
    let frame = lab.keys(&mut pane, &[Key::Char(']')]);
    assert!(frame.contains("Plan changes · 2/2"), "{frame}");
    assert!(frame.contains(">+ 254  Probe the read"), "{frame}");
    assert!(!frame.contains("First change"), "{frame}");
    let frame = lab.keys(&mut pane, &[Key::Down]);
    assert!(frame.contains(">replica and record"), "{frame}");
    assert!(frame.contains("Plan changes · 2/2"), "{frame}");

    lab.screen = Screen::sized(82, 23);
    assert!(lab.frame(&mut pane).contains(">+ 254  Probe the read replica"));
    lab.screen = Screen::sized(MIN_WIDTH, MIN_HEIGHT);
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("Plan changes · 2/2"), "{frame}");
    assert!(frame.contains(">+ 254  Probe the read"), "{frame}");

    fs::write(lab.plan(), "# Concurrent edit\n").unwrap();
    assert!(pane.check());
    let frame = lab.keys(&mut pane, &[Key::Char(']')]);
    assert!(frame.contains("Plan changed · r reload"), "{frame}");
    assert!(frame.contains("Last change"), "{frame}");
    assert_eq!(pane.source, opened);
    let frame = lab.keys(&mut pane, &[Key::Char('[')]);
    assert!(frame.contains(">− 3  Retire the old alarm"), "{frame}");
    assert_eq!(lab.packet(), None);
    lab.screen = Screen::sized(82, 23);
    let frame = lab.frame(&mut pane);
    assert!(frame.contains("Plan changes · 1/2"), "{frame}");
    assert!(frame.contains(">− 3  Retire the old alarm."), "{frame}");
    assert!(!frame.contains(">+ 254"), "{frame}");

    for key in [Key::Char(']'), Key::Char('c'), Key::Char('a'), Key::Enter, Key::Char('r')] {
        lab.keys(&mut pane, &[key]);
        assert_eq!(lab.packet(), None);
    }
    assert_eq!(pane.source.as_ref().unwrap().text, "# Concurrent edit\n");
    assert_eq!(fs::read_to_string(lab.plan()).unwrap(), "# Concurrent edit\n");
    assert_eq!(fs::read(&state).unwrap(), bytes);
    assert_eq!(fs::metadata(&state).unwrap().modified().unwrap(), modified);
    assert_eq!(lab.open().rounds, saved);
    let frame = lab.keys(&mut pane, &[Key::Esc, Key::Char('n')]);
    assert!(frame.contains("Saved verdict: Approved"), "{frame}");
    assert!(frame.contains("> Retire the old alarm."), "{frame}");
}

#[test]
fn empty_plans_have_no_phantom_change_but_all_deleted_is_one_group() {
    let mut lab = Lab::new();
    fs::write(lab.plan(), "").unwrap();
    let mut pane = lab.open();
    lab.frame(&mut pane);
    let frame = lab.keys(&mut pane, &[Key::Char('d')]);
    assert!(frame.contains("No earlier snapshot to compare."), "{frame}");

    fs::OpenOptions::new()
        .write(true)
        .open(lab.plan())
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(5))
        .unwrap();
    let frame = lab.keys(&mut pane, &[Key::Char('r')]);
    assert!(frame.contains("Plan changes · None"), "{frame}");
    assert!(frame.contains("Same text; the file was rewritten."), "{frame}");
    assert_eq!(lab.keys(&mut pane, &[Key::Char('['), Key::Char(']')]), frame);

    fs::write(lab.plan(), "One line.\nTwo lines.\n").unwrap();
    let frame = lab.keys(&mut pane, &[Key::Char('r')]);
    assert!(frame.contains("Plan changes · 1/1"), "{frame}");
    assert!(frame.contains(">+ 1  One line."), "{frame}");
    assert!(frame.contains(">+ 2  Two lines."), "{frame}");
    fs::write(lab.plan(), "").unwrap();
    let frame = lab.keys(&mut pane, &[Key::Char('r'), Key::Char(']')]);
    assert!(frame.contains("Plan changes · 1/1"), "{frame}");
    assert!(frame.contains(">− 1  One line."), "{frame}");
    assert!(frame.contains(">− 2  Two lines."), "{frame}");
    assert!(frame.contains("Last change"), "{frame}");
    assert_eq!(lab.packet(), None);
    assert!(!lab.state().exists());
    assert_eq!(fs::read(lab.plan()).unwrap(), b"");
}

#[test]
fn opening_a_non_text_or_unbounded_plan_does_not_create_review_state() {
    let lab = Lab::new();
    let bad_path = lab.fixture.root.join("plan.txt");
    fs::write(&bad_path, A).unwrap();
    assert!(PlanReview::open_in(&bad_path, &lab.state()).is_err());
    for bytes in [b"\xff".to_vec(), b"hide\x1bnow".to_vec(), vec![b'a'; 128 * 1024 + 1], vec![b'\n'; 4001]] {
        fs::write(lab.plan(), bytes).unwrap();
        assert!(PlanReview::open_in(&lab.plan(), &lab.state()).is_err());
    }
    assert!(!lab.state().exists());
}

#[test]
fn the_small_pane_and_unpainted_previews_cannot_activate_copy_or_clear() {
    let mut lab = Lab::new();
    let mut pane = lab.open();
    lab.frame(&mut pane);
    pane.key(Key::Char('a'));
    pane.key(Key::Char('c'));
    assert_eq!(lab.packet(), None);
    assert!(pane.rounds.is_empty());
    lab.screen.resize(28, 8);
    assert!(lab.frame(&mut pane).contains("c copy"));
    lab.screen.resize(27, 7);
    assert!(lab.frame(&mut pane).contains("enlarge pane"));
    pane.key(Key::Char('c'));
    assert!(pane.rounds.is_empty());
    lab.screen.resize(45, 12);
    lab.frame(&mut pane);
    lab.keys(&mut pane, &[Key::Char('c')]);
    pane.key(Key::Char('C'));
    pane.key(Key::Enter);
    assert_eq!(lab.open().rounds.len(), 1);
}
