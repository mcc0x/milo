//! Refreshes the outline away from the pane loop, so that keys are answered
//! while Git reads a large project.

use crate::sys::RawFd;
use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::git::run::RefreshTask;
use crate::git::{Kind, PendingFile, Refreshed, Repo};

use super::Outline;

/// One refresh on its own thread. Its descriptor becomes readable when the answer is ready.
pub(super) struct Running {
    ready: RefreshTask,
    answer: Receiver<Refreshed>,
    /// What the reader sharing the pane said of itself when this started.
    reader_settled: bool,
    reload: bool,
}

impl Running {
    fn start(repo: Repo, files: Vec<PendingFile>, reader_settled: bool, reload: bool) -> io::Result<Self> {
        let (send, answer) = mpsc::sync_channel(1);
        let ready = RefreshTask::spawn(move || {
            let _ = send.send(repo.refreshed(&files, reload));
        })?;
        Ok(Self { ready, answer, reader_settled, reload })
    }

    pub(super) fn fd(&self) -> RawFd {
        self.ready.fd()
    }
}

impl Outline {
    pub(super) fn queue_reload(&mut self) {
        self.reload_queued = true;
        if self.refresh.is_none() {
            self.start_refresh(true);
        }
    }

    /// Starts a refresh from what is on screen. False if it could not be started.
    pub(super) fn start_refresh(&mut self, reader_settled: bool) -> bool {
        // A poll compares the stamps of tracked files only.
        let files = if self.reload_queued {
            Vec::new()
        } else {
            self.pending.iter().filter(|file| file.kind != Kind::Untracked).cloned().collect()
        };
        self.refresh = Running::start(self.repo.clone(), files, reader_settled, self.reload_queued).ok();
        self.reload_queued &= self.refresh.is_none();
        self.refresh.is_some()
    }

    /// Takes in a finished refresh as a check in the loop would have.
    /// `None` while it is still running or when there is none.
    pub(super) fn finish_refresh(&mut self) -> Option<bool> {
        let running = self.refresh.as_ref()?;
        let found = match running.answer.try_recv() {
            Ok(found) => Some(found),
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => return None,
        };
        let settled = running.reader_settled;
        let busy = self.repo.busy();
        self.reload_queued |= busy && running.reload;
        self.refresh = None;
        if self.reload_queued {
            return if !busy && self.start_refresh(settled) { None } else { Some(false) };
        }
        let Some(found) = found.filter(|_| !busy) else { return Some(false) };
        self.repo = found.repo;
        if let Some(files) = found.pending {
            let old = self.take_in(files);
            self.mark_changes(&old);
        }
        Some(settled)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fixture::Fixture;
    use crate::keys::Key;
    use crate::pane::Pane;
    use crate::preferences::Preferences;
    use crate::screen::Screen;
    use crate::term;

    fn project() -> Fixture {
        let f = Fixture::new();
        f.write("src/main.rs", "fn main() {}\n");
        f.write("src/old.rs", "fn old() {}\n");
        f.write("gone.txt", "soon gone\n");
        f.commit("first");
        f
    }

    /// Marks that do not pulse, so that two outlines drawn at different moments can be compared.
    fn open(f: &Fixture) -> Outline {
        let prefs = Preferences { static_marks: true, ..Preferences::default() };
        Outline::with_preferences(Repo::open(&f.root).unwrap(), false, &prefs)
    }

    fn rows(o: &mut Outline) -> Vec<String> {
        let mut screen = Screen::sized(60, 14);
        o.draw(&mut screen);
        screen.text()
    }

    fn shows(o: &mut Outline, name: &str) -> bool {
        rows(o).iter().any(|row| row.contains(name))
    }

    /// Waits for the running refresh to have its answer, then takes it in.
    fn finish(o: &mut Outline) -> Option<bool> {
        let fd = o.unfinished_check().expect("a refresh is running");
        let mut fds = [crate::sys::pollfd { fd, events: crate::sys::POLLIN, revents: 0 }];
        assert_eq!(term::wait_ready(&mut fds, 60_000), 1);
        o.finish_check()
    }

    /// Times the part of an automatic Git refresh during which Outline cannot
    /// answer a key, separately from the time the background worker takes.
    #[test]
    #[ignore = "a benchmark; run alone with --release --ignored --nocapture"]
    fn adopting_edits_in_a_large_worktree() {
        use std::time::{Duration, Instant};

        let f = Fixture::new();
        for folder in 0..100 {
            let dir = f.root.join(format!("pkg{folder:03}"));
            fs::create_dir(&dir).unwrap();
            for file in 0..500 {
                fs::write(dir.join(format!("file{file:03}")), "base\n").unwrap();
            }
        }
        f.commit("base");
        let mut o = open(&f).refreshing_away();
        let mut samples = [Vec::new(), Vec::new(), Vec::new()];
        for lines in 1..=21 {
            f.write("pkg000/file000", &"edit\n".repeat(lines));
            let start = Instant::now();
            o.check();
            let away = Instant::now();
            let fd = o.unfinished_check().unwrap();
            let mut fds = [crate::sys::pollfd { fd, events: crate::sys::POLLIN, revents: 0 }];
            assert_eq!(term::wait_ready(&mut fds, 60_000), 1);
            let ready = Instant::now();
            assert_eq!(o.finish_check(), Some(true));
            let done = Instant::now();
            let row = o.tree.row_of("pkg000/file000").and_then(|at| o.tree.row(at)).unwrap();
            assert_eq!((row.add, row.del), (lines as u64, 1));
            // The first edit makes a previously clean file pending.
            if lines > 1 {
                for (samples, elapsed) in samples.iter_mut().zip([away - start, ready - away, done - ready]) {
                    samples.push(elapsed);
                }
            }
        }
        for (label, mut samples) in ["launch", "worker", "adopt"].into_iter().zip(samples) {
            samples.sort_unstable();
            let us = |d: Duration| d.as_micros();
            println!("{label}\t20 samples\tp50={} us\tp95={} us", us(samples[9]), us(samples[18]));
        }
    }

    #[test]
    fn a_refresh_away_from_the_loop_shows_what_a_check_in_the_loop_shows() {
        let f = project();
        let (mut away, mut inside) = (open(&f).refreshing_away(), open(&f));
        let before = rows(&mut away);
        f.write("src/main.rs", "fn main() {\n    run();\n}\n");
        f.write("notes.txt", "one\ntwo\n");
        f.git(&["mv", "src/old.rs", "src/new.rs"]);
        fs::remove_file(f.root.join("gone.txt")).unwrap();

        assert!(away.check());
        // Nothing of a refresh is shown until all of it can be.
        assert_eq!(rows(&mut away), before);
        assert_eq!(finish(&mut away), Some(true));
        assert!(away.unfinished_check().is_none());

        inside.check();
        let shown = rows(&mut away);
        assert_eq!(shown, rows(&mut inside));
        assert!(shown[0].ends_with("4 to commit"), "{shown:?}");
        for name in ["main.rs", "notes.txt", "new.rs", "gone.txt"] {
            assert!(shown.iter().any(|row| row.contains(name)), "{name} in {shown:?}");
        }
    }

    #[test]
    fn a_recount_keeps_the_tree_until_git_reports_a_structural_change() {
        let f = project();
        let path = "src/nested/main.rs";
        f.write(path, "keep\nold-1\nold-2\nold-3\n");
        f.commit("nested file");
        f.write(path, "keep\nedit\nold-2\nold-3\n");
        let mut o = open(&f).refreshing_away();
        assert_eq!(o.selected_path().as_deref(), Some(path));
        let totals = |o: &Outline| {
            [path, "src/nested/", "src/"].map(|path| {
                let node = o.tree.row(o.tree.row_of(path).unwrap()).unwrap();
                (node.kind, node.add, node.del, node.pending)
            })
        };
        let refresh = |o: &mut Outline| {
            assert!(o.check());
            assert_eq!(finish(o), Some(true));
        };

        // Vary the file size as well as the contents: Git may cache stat times at second resolution.
        f.write(path, "keep\nreplacement-1\nreplacement-2\nold-3\n");
        refresh(&mut o);
        assert_eq!(o.selected_path().as_deref(), Some(path));
        assert_eq!(totals(&o), [(Kind::Modified, 2, 2, 1); 3]);
        let before = rows(&mut o);

        let index = f.root.join(".git/index");
        let saved = fs::read(&index).unwrap();
        fs::write(&index, "corrupt index").unwrap();
        f.write(path, "keep\nreplacement-1\nreplacement-2\nreplacement-3\n");
        refresh(&mut o);
        let failed = rows(&mut o);
        assert!(failed[0].ends_with("git did not answer"), "{failed:?}");
        assert_eq!(failed[1..], before[1..]);

        fs::write(index, saved).unwrap();
        f.write("src/clean.rs", "tracked separately\n");
        f.git(&["add", "src/clean.rs"]);
        f.git(&["commit", "-qm", "add a clean path"]);
        refresh(&mut o);
        assert!(shows(&mut o, "clean.rs"));
        assert_eq!(o.selected_path().unwrap().as_ref(), path);
        assert_eq!(totals(&o), [(Kind::Modified, 3, 3, 1); 3]);

        fs::remove_file(f.root.join(path)).unwrap();
        refresh(&mut o);
        assert_eq!(totals(&o), [(Kind::Deleted, 0, 4, 1); 3]);
    }

    #[test]
    fn staging_an_edit_updates_counts_without_replacing_the_tree() {
        let f = project();
        let path = "src/main.rs";
        f.write(path, "first edit\n");
        let mut o = open(&f).refreshing_away();
        let selected = o.selected_path().unwrap();
        assert_eq!(&*selected, path);

        f.write(path, "second edit\nnew line\n");
        f.git(&["add", "--", path]);
        assert!(o.check());
        assert_eq!(finish(&mut o), Some(true));
        let row = o.tree.row(o.tree.row_of(path).unwrap()).unwrap();
        assert_eq!((row.kind, row.add, row.del), (Kind::Modified, 2, 1));
        assert!(std::rc::Rc::ptr_eq(&selected, &row.path));

        f.git(&["mv", "src/old.rs", "src/new.rs"]);
        f.git(&["commit", "--only", "-qm", "rename a clean file", "--", "src/old.rs", "src/new.rs"]);
        assert!(o.check());
        assert_eq!(finish(&mut o), Some(true));
        assert!(shows(&mut o, "new.rs"));
        assert!(!shows(&mut o, "old.rs"));
        assert_eq!(o.selected_path().as_deref(), Some(path));
    }

    #[test]
    fn a_check_does_not_start_a_second_refresh_beside_one_that_is_running() {
        let f = project();
        let mut o = open(&f).refreshing_away();
        f.write("notes.txt", "one\n");
        o.check();
        let first = o.unfinished_check();
        o.check();
        assert_eq!(o.unfinished_check(), first);
        assert_eq!(finish(&mut o), Some(true));
        assert!(shows(&mut o, "notes.txt"));
    }

    #[test]
    fn repeated_reloads_queue_one_new_scan_and_do_not_show_the_superseded_answer() {
        let f = project();
        let mut o = open(&f).refreshing_away();
        f.write("notes.txt", "one\n");
        o.check();
        let first = o.unfinished_check();
        let before = rows(&mut o);
        f.write("later.txt", "two\n");
        o.key(Key::Char('r'));
        o.key(Key::Char('r'));
        assert_eq!(o.unfinished_check(), first);
        assert_eq!(finish(&mut o), None);
        assert_eq!(rows(&mut o), before);
        assert_eq!(finish(&mut o), Some(true));
        assert!(o.unfinished_check().is_none());
        assert!(shows(&mut o, "notes.txt") && shows(&mut o, "later.txt"));
    }

    #[test]
    fn a_manual_reload_recounts_after_attributes_change_and_keeps_the_selected_file() {
        let f = project();
        let path = "src/main.rs";
        f.write(path, "one\ntwo\n");
        let mut o = open(&f).refreshing_away();
        let counts = |o: &Outline| {
            let row = o.tree.row(o.tree.row_of(path).unwrap()).unwrap();
            (row.add, row.del)
        };
        assert_eq!(o.selected_path().as_deref(), Some(path));
        assert_eq!(counts(&o), (2, 1));
        f.write(".git/info/attributes", "src/main.rs -diff\n");
        assert!(o.check());
        assert_eq!(finish(&mut o), Some(true));
        assert_eq!(counts(&o), (2, 1));

        o.key(Key::Char('r'));
        assert_eq!(finish(&mut o), Some(true));
        assert_eq!(counts(&o), (0, 0));
        assert_eq!(o.selected_path().as_deref(), Some(path));
    }

    #[test]
    fn a_manual_recount_is_retried_if_git_holds_the_index_when_it_finishes() {
        let f = project();
        let mut o = open(&f).refreshing_away();
        let before = rows(&mut o);
        f.write("notes.txt", "one\n");
        o.key(Key::Char('r'));
        let lock = f.root.join(".git/index.lock");
        fs::write(&lock, "").unwrap();
        assert_eq!(finish(&mut o), Some(false));
        assert_eq!(rows(&mut o), before);

        fs::remove_file(lock).unwrap();
        assert!(o.check());
        assert_eq!(finish(&mut o), Some(true));
        assert!(shows(&mut o, "notes.txt"));
    }

    #[test]
    fn a_refresh_that_ends_while_git_holds_the_index_is_not_taken_in() {
        let f = project();
        let mut o = open(&f).refreshing_away();
        let before = rows(&mut o);
        f.write("notes.txt", "one\n");
        o.check();
        let lock = f.root.join(".git/index.lock");
        fs::write(&lock, "").unwrap();
        assert_eq!(finish(&mut o), Some(false));
        assert_eq!(rows(&mut o), before);

        fs::remove_file(lock).unwrap();
        o.check();
        assert_eq!(finish(&mut o), Some(true));
        assert!(shows(&mut o, "notes.txt"));
    }

    #[test]
    fn line_counts_made_while_a_refresh_runs_are_kept_when_it_is_taken_in() {
        let f = project();
        f.write("notes.txt", "one\ntwo\n");
        let mut o = open(&f).refreshing_away();
        let counted = |o: &Outline| {
            let notes = o.pending.iter().find(|file| file.path == "notes.txt").unwrap();
            (notes.add, notes.lines_pending)
        };
        assert_eq!(counted(&o), (0, true));
        f.write("later.txt", "three\n");
        o.check();
        rows(&mut o);
        assert_eq!(counted(&o), (2, false));
        assert_eq!(finish(&mut o), Some(true));
        assert_eq!(counted(&o), (2, false));
        assert!(o.pending.iter().any(|file| file.path == "later.txt"));
    }

    #[test]
    fn a_refresh_git_cannot_answer_keeps_the_tree_and_says_so() {
        let f = project();
        let mut o = open(&f).refreshing_away();
        let before = rows(&mut o);
        let index = f.root.join(".git/index");
        let saved = fs::read(&index).unwrap();
        fs::write(&index, "corrupt index").unwrap();
        o.check();
        assert_eq!(finish(&mut o), Some(true));
        let failed = rows(&mut o);
        assert!(failed[0].ends_with("git did not answer"), "{failed:?}");
        assert_eq!(failed[1..], before[1..]);

        fs::write(index, saved).unwrap();
        o.check();
        assert_eq!(finish(&mut o), Some(true));
        assert_eq!(rows(&mut o), before);
    }
}
