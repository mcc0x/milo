//! The branch review pane: the files of one comparison, and a reader over each
//! from its first change.

use std::path::{Path, PathBuf};

use super::notes::{Reading as Noting, Taking};
use super::queue::{Checkpoint, Mark, Progress, Store, same_review};
use super::{Comparison, Mode, Place, Side, first_change, letter, plain, project, short};
use crate::git::compare::ComparedFiles;
use crate::git::{PendingFile, Repo};
use crate::help::{self, HelpRow, Page, heading, key, note};
use crate::keys::Key;
use crate::pane::{After, Pane};
use crate::reader::Reader;
use crate::screen::{Screen, Style, Wash};
use crate::ui::{self, FAINT, HEADING};
use crate::width::str_width;

/// Rows above the list: what is compared, the pins and the queue actions.
const HEAD_ROWS: usize = 3;
const NOT_COMPARED: &str = "Not compared: uncommitted in this checkout";

/// A branch review. It reads the repository and saves marks only in Milo's state.
pub struct Compare {
    repo: Repo,
    /// The base and tip as the person named them, to compare again with on `r`.
    asked: [String; 2],
    pub(super) comparison: Comparison,
    pub(super) files: ComparedFiles,
    /// The checkout's uncommitted files, listed apart: none of them is compared.
    uncommitted: Option<Vec<PendingFile>>,
    pub(super) cursor: usize,
    top: usize,
    /// List rows the last frame had room for.
    shown: usize,
    /// The list was scrolled past the last file, so the selection need not stay in view.
    scrolled: bool,
    said: Option<String>,
    pub(super) reading: Option<Reading>,
    taking: Taking,
    /// Milo's state folder, where marks are kept.
    state: Option<PathBuf>,
    store: Option<std::io::Result<Store>>,
    progress: Progress,
    queue_error: Option<String>,
    confirm: Option<Confirm>,
    checkpoint: Checkpoint,
    checkpoint_error: Option<String>,
    /// The branch list to return to from the saved-tip delta.
    branch: Option<(Comparison, ComparedFiles, usize)>,
    delta_error: Option<String>,
}

enum Confirm {
    ClearMarks,
    ClearRound,
    Reload,
}

/// A file of the comparison being read, and where its first change was found.
pub(super) struct Reading {
    pub(super) at: usize,
    reader: Reader,
    first: Result<Place, &'static str>,
}

/// Says that marks saved for HEAD before reviews were kept by branch are not
/// shown, because more than one branch could own them. Branches are named only
/// when every one has a name that is text.
fn set_aside_note(branches: &[Option<String>]) -> String {
    let names: Option<Vec<String>> = branches
        .iter()
        .map(|branch| branch.as_deref().map(|branch| plain(branch.strip_prefix("refs/heads/").unwrap_or(branch))))
        .collect();
    match names.as_deref() {
        Some([one, two]) => format!("Earlier HEAD marks could belong to {one} or {two}, so they are not shown."),
        Some(names) => format!("Earlier HEAD marks could belong to {} branches, so they are not shown.", names.len()),
        None => "Earlier HEAD marks could belong to more than one branch, so they are not shown.".into(),
    }
}

/// The file being read, with what notes need of it.
fn noting<'a>(
    comparison: &'a Comparison,
    files: &'a ComparedFiles,
    reading: &'a mut Option<Reading>,
) -> Option<Noting<'a>> {
    let reading = reading.as_mut()?;
    let file = files.files.get(reading.at)?;
    Some(Noting { comparison, file, reader: &mut reading.reader })
}

/// A row of the list under the heading.
enum Row<'a> {
    File(usize),
    Gap,
    Heading(&'static str),
    Uncommitted(&'a PendingFile),
    Note(String),
}

impl Compare {
    /// Pins a comparison of `tip` against `base` in the repository holding `dir`,
    /// and opens `path` from its first change when one is named.
    pub fn open(dir: &Path, base: &str, tip: &str, mode: Mode, path: Option<&str>) -> Result<Self, String> {
        let state = (mode == Mode::Branch).then(crate::paths::state_dir).flatten();
        Self::open_in_state(dir, base, tip, path, state.as_deref(), mode)
    }

    pub(super) fn open_in_state(
        dir: &Path,
        base: &str,
        tip: &str,
        path: Option<&str>,
        state: Option<&Path>,
        mode: Mode,
    ) -> Result<Self, String> {
        let mut repo = project(dir)?;
        let comparison = Comparison::pin(&repo, base, tip, mode).map_err(|why| why.to_string())?;
        let files = comparison.files(&repo).map_err(|why| why.to_string())?;
        let store = (mode == Mode::Branch).then(|| Store::new(state, &repo, &comparison));
        let uncommitted = repo.read_uncommitted();
        let asked = [base.to_owned(), tip.to_owned()];
        let mut compare = Self {
            repo,
            asked,
            comparison,
            files,
            uncommitted,
            cursor: 0,
            top: 0,
            shown: 0,
            scrolled: false,
            said: None,
            reading: None,
            taking: Taking::new(),
            state: state.map(Path::to_path_buf),
            store,
            progress: Progress::default(),
            queue_error: None,
            confirm: None,
            checkpoint: Checkpoint::default(),
            checkpoint_error: None,
            branch: None,
            delta_error: None,
        };
        let set_aside = compare.reload_marks();
        if let Some(store) = compare.store.take() {
            compare.load_round(&store, true, false);
            compare.store = Some(store);
        }
        if !set_aside.is_empty() {
            compare.said = Some(set_aside_note(&set_aside));
        } else if compare.progress.different_pins(&compare.comparison) {
            compare.said =
                Some("Comparison differs from saved review marks. Identical changes keep their marks.".into());
        }
        if let Some(path) = path {
            let at = compare
                .files
                .files
                .iter()
                .position(|file| file.path == path || file.from.as_deref() == Some(path))
                .ok_or_else(|| mode.unchanged_path(path))?;
            compare.read(at);
        }
        Ok(compare)
    }

    /// Opens the file at `at` in a reader, which shows its first change.
    fn read(&mut self, at: usize) {
        let Some(file) = self.files.files.get(at) else { return };
        let lines = self.comparison.lines(&self.repo, file);
        let first = first_change(file, &lines);
        let reader = self.comparison.reader(&self.repo, file, lines);
        // The list selects the file read last, and shows it on the way back.
        self.cursor = at;
        self.scrolled = false;
        self.reading = Some(Reading { at, reader, first });
        if self.comparison.mode == Mode::Branch
            && let Some(reading) = &mut noting(&self.comparison, &self.files, &mut self.reading)
        {
            self.taking.mark(reading);
        }
    }

    /// Resolves the names again. A comparison that cannot be made keeps the last one.
    fn compare_again(&mut self, discard: bool) {
        let since = self.branch.is_some();
        let previous = self.branch.as_ref().map_or(&self.comparison, |(c, _, _)| c);
        let [base, tip] = &self.asked;
        let mode = previous.mode;
        let pinned = Comparison::pin(&self.repo, base, tip, mode).and_then(|comparison| {
            let files = comparison.files(&self.repo)?;
            Ok((comparison, files))
        });
        let (comparison, files) = match pinned {
            Ok(pinned) => pinned,
            Err(why) => {
                self.said = Some(format!("Kept the last comparison: {why}"));
                return;
            }
        };
        let moved = comparison != *previous;
        if mode == Mode::Branch {
            let same = same_review(previous, &comparison);
            let store = Store::new(self.state.as_deref(), &self.repo, &comparison);
            if !self.load_round(&store, same, discard) {
                return;
            }
            self.store = Some(store);
        }
        self.return_to_branch();
        let selected = self.files.files.get(self.cursor).map(|file| &file.path);
        self.cursor = selected
            .and_then(|path| files.files.iter().position(|file| &file.path == path))
            .unwrap_or_else(|| self.cursor.min(files.files.len().saturating_sub(1)));
        self.reading = None;
        self.comparison = comparison;
        self.files = files;
        self.uncommitted = self.repo.read_uncommitted();
        self.scrolled = false;
        self.reload_marks();
        let moved = match (moved, mode) {
            (false, _) => "Compared again: nothing moved.",
            (true, Mode::Branch) => "Compared again: the base or the tip moved.",
            (true, Mode::Exact) => "Compared again: an endpoint moved.",
        };
        let detached = self.taking.detached(&self.comparison, &self.files);
        let said = match detached {
            0 => moved.to_owned(),
            1 => format!("1 note keeps the commits it was written on. {moved}"),
            detached => format!("{detached} notes keep the commits they were written on. {moved}"),
        };
        self.said = Some(said);
        if since {
            self.since_checkpoint();
        }
    }

    fn load_round(&mut self, store: &std::io::Result<Store>, same: bool, discard: bool) -> bool {
        let saved = store.as_ref().map_err(ToString::to_string).and_then(|s| s.checkpoint().map_err(|e| e.to_string()));
        let changed = !same || saved.as_ref().is_ok_and(|(round, _)| round.generation != self.checkpoint.generation);
        if changed && self.taking.dirty && !discard {
            self.confirm = Some(Confirm::Reload);
            self.said = Some("Reload review and discard unsaved note changes? y reload · Esc keep".into());
            return false;
        }
        match saved {
            Ok((round, taking)) => {
                if changed || discard {
                    self.taking = taking;
                }
                self.checkpoint = round;
                self.checkpoint_error = None;
            }
            Err(e) => {
                self.checkpoint_error = Some(format!("Can't load saved review: {}", plain(&e)));
                if !same {
                    self.checkpoint = Checkpoint::default();
                    self.taking = Taking::new();
                }
            }
        }

        true
    }

    fn save_round(&mut self, clear: bool) {
        let Some(store) = &self.store else { return };
        if let Some(error) = &self.checkpoint_error {
            self.said = Some(format!("{error}; refresh with r"));
            return;
        }
        match store.as_ref().map_err(ToString::to_string).and_then(|s| {
            s.save_checkpoint(self.checkpoint.generation, (!clear).then_some((&self.comparison, &self.taking)))
                .map_err(|e| e.to_string())
        }) {
            Ok(round) => {
                self.checkpoint = round;
                self.taking.dirty = false;
                self.said = Some(if clear {
                    self.taking = Taking::new();
                    "Cleared checkpoint and notes. File marks kept.".into()
                } else {
                    let count = self.taking.count();
                    let noun = if count == 1 { "note" } else { "notes" };
                    format!("Saved review at {} with {count} {noun}. v changes since", short(&self.comparison.tip.hash))
                });
            }
            Err(e) => {
                self.said = Some(format!("Couldn't {} review: {}", if clear { "clear" } else { "save" }, plain(&e)))
            }
        }
    }

    fn since_checkpoint(&mut self) {
        let Some(saved) = &self.checkpoint.pins else {
            self.said = Some("No saved review. s saves this tip and its notes.".into());
            return;
        };
        let delta = Comparison {
            base: saved.tip.clone(),
            old: saved.tip.hash.clone(),
            tip: self.comparison.tip.clone(),
            mode: Mode::Exact,
        };
        let files = delta.files(&self.repo);
        self.delta_error = files.as_ref().err().map(|_| {
            format!(
                "Delta unavailable: cannot read saved {} and current {} locally.",
                short(&delta.old),
                short(&delta.tip.hash)
            )
        });
        self.branch = Some((
            std::mem::replace(&mut self.comparison, delta),
            std::mem::replace(&mut self.files, files.unwrap_or_default()),
            self.cursor,
        ));
        self.cursor = 0;
        self.top = 0;
        self.scrolled = false;
        self.said = None;
    }

    fn return_to_branch(&mut self) {
        if let Some((comparison, files, cursor)) = self.branch.take() {
            self.comparison = comparison;
            self.files = files;
            self.cursor = cursor;
            self.top = 0;
            self.scrolled = false;
            self.delta_error = None;
        }
    }

    /// Loads this review's marks, and gives the branches that earlier marks for
    /// HEAD could belong to when they could not be given to one, each none if
    /// its name is not text.
    fn reload_marks(&mut self) -> Vec<Option<String>> {
        let Some(store) = &self.store else { return Vec::new() };
        let store = store.as_ref().map_err(ToString::to_string);
        match store.and_then(|s| s.load(&self.repo).map_err(|e| e.to_string())) {
            Ok(loaded) => {
                self.progress = loaded.progress;
                self.queue_error = None;
                loaded.set_aside
            }
            Err(e) => {
                // Marks loaded for another review, or before the failure, are not this review's.
                self.progress = Progress::default();
                self.queue_error = Some(format!("Can't load review marks: {}", plain(&e)));
                Vec::new()
            }
        }
    }

    fn review(&mut self) {
        let Some(file) = self.files.files.get(self.cursor) else { return };
        let Some(store) = &self.store else { return };
        match store
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|s| s.review(&self.repo, &self.progress, &self.comparison, file).map_err(|e| e.to_string()))
        {
            Ok(progress) => {
                self.progress = progress;
                self.queue_error = None;
                self.said = Some("Marked reviewed.".into());
            }
            Err(e) => self.said = Some(format!("Couldn't mark reviewed: {e}")),
        }
    }

    fn clear_marks(&mut self) {
        let Some(store) = &self.store else { return };
        match store
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|s| s.clear(&self.repo, &self.progress).map_err(|e| e.to_string()))
        {
            Ok(progress) => {
                self.progress = progress;
                self.queue_error = None;
                self.said = Some("Cleared review marks for this comparison.".into());
            }
            Err(e) => self.said = Some(format!("Couldn't clear review marks: {e}")),
        }
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let mut rows: Vec<Row<'_>> = (0..self.files.files.len()).map(Row::File).collect();
        if rows.is_empty() && self.files.unrepresented == 0 {
            rows.push(Row::Note(self.delta_error.clone().unwrap_or_else(|| self.comparison.empty_message())));
        }
        if self.files.unrepresented > 0 {
            rows.push(Row::Note(format!("{} more with names Milo cannot show.", self.files.unrepresented)));
        }
        match &self.uncommitted {
            Some(files) if files.is_empty() => {}
            Some(files) => {
                rows.extend([Row::Gap, Row::Heading(NOT_COMPARED)]);
                rows.extend(files.iter().map(Row::Uncommitted));
            }
            None => rows.extend([Row::Gap, Row::Note("Git could not list uncommitted files.".into())]),
        }
        rows
    }

    fn draw_heading(&self, s: &mut Screen) {
        let room = s.w.saturating_sub(2);
        if self.branch.is_some() {
            let title =
                format!("Since saved review · {} → {}", short(&self.comparison.old), short(&self.comparison.tip.hash));
            s.put_fit(1, 0, room, &title, HEADING);
            s.put_fit(1, 1, room, "Net tree changes · may include upstream changes", FAINT);
            s.put_fit(1, 2, room, "v Branch changes · p notes · r refresh", FAINT);
            return;
        }
        if self.comparison.mode == Mode::Exact {
            for (y, label, endpoint) in [(0, "Old", &self.comparison.base), (1, "New", &self.comparison.tip)] {
                let text = format!("{label} {} · {}", short(&endpoint.hash), endpoint.name);
                s.put_fit(1, y, room, &text, HEADING);
            }
            s.put_fit(1, 2, room, "Exact · r refresh · no marks or notes", FAINT);
            return;
        }
        let mut x = 1 + s.put_fit(1, 0, room, "Branch changes", HEADING);
        let (tip, base) = (&self.comparison.tip.name, &self.comparison.base.name);
        if x + 2 < room {
            x += 2 + s.put_fit(x + 2, 0, room - x - 1, tip, Style::PLAIN.bold());
        }
        if x + 4 < room {
            s.put_fit(x + 1, 0, room - x, &format!("vs {base}"), Style::PLAIN);
        }
        if s.h > 1 {
            let pins = format!(
                "tip {} · merge base {} · base {}",
                short(&self.comparison.tip.hash),
                short(self.comparison.revision(Side::Old)),
                short(&self.comparison.base.hash)
            );
            s.put_fit(1, 1, room, &pins, FAINT);
        }
        if s.h > 2 {
            let hint = match &self.checkpoint.pins {
                Some(saved) => {
                    format!("v Since saved review ({}) · s save checkpoint · p notes", short(&saved.tip.hash))
                }
                None => "s save review checkpoint · p notes · r refresh".into(),
            };
            let text = self.queue_error.as_deref().or(self.checkpoint_error.as_deref()).unwrap_or(&hint);
            s.put_fit(1, 2, room, text, FAINT);
        }
    }

    fn draw_list(&mut self, s: &mut Screen) {
        // The reader may have drawn every row last time; nothing of it may stay.
        s.clear();
        self.draw_heading(s);
        let top = HEAD_ROWS.min(s.h);
        let hint = usize::from(s.h > HEAD_ROWS + 1);
        let shown = s.h.saturating_sub(top + hint);
        self.shown = shown;
        let total = self.rows().len();
        self.place(total, shown);
        let rows = self.rows();
        for (offset, row) in rows.iter().skip(self.top).take(shown).enumerate() {
            self.draw_row(s, top + offset, row);
        }
        ui::thumb(s, s.w.saturating_sub(1), top, shown, rows.len(), self.top);
        if hint == 0 {
            return;
        }
        match &self.said {
            Some(said) => {
                s.put_fit(1, s.h - 1, s.w.saturating_sub(2), said, Style::PLAIN);
            }
            None if self.files.files.is_empty() => {
                help::draw_hint(s, "", &["r compare again", "q quit"], "? help");
            }
            None if self.comparison.mode == Mode::Exact => {
                help::draw_hint(s, "Enter first change", &["q quit"], "? help");
            }
            None => {
                let next = if s.w >= 48 { "n next unread" } else { "n next" };
                help::draw_hint(s, "Enter first change", &["m mark", next], "? help");
            }
        }
    }

    /// Keeps the selected file in view, and what follows the last file once it is
    /// selected, unless the list was scrolled on past it.
    fn place(&mut self, total: usize, shown: usize) {
        let last = self.files.files.len().saturating_sub(1);
        if !self.scrolled {
            self.top = self.top.min(self.cursor);
            if self.cursor >= self.top + shown {
                self.top = (self.cursor + 1).saturating_sub(shown);
            }
            if self.cursor == last {
                self.top = self.top.max(total.saturating_sub(shown)).min(self.cursor);
            }
        }
        self.top = self.top.min(total.saturating_sub(shown));
    }

    fn draw_row(&self, s: &mut Screen, y: usize, row: &Row<'_>) {
        let room = s.w.saturating_sub(2);
        match row {
            Row::File(i) => {
                let file = &self.files.files[*i];
                s.put(1, y, 1, letter(file.kind), ui::kind_colour(file.kind));
                let x = if self.comparison.mode == Mode::Exact {
                    3
                } else if s.w >= 48 {
                    let mark = self.progress.mark(file);
                    s.put_fit(3, y, 13, mark.label(), Style::PLAIN);
                    17
                } else {
                    let symbol = match self.progress.mark(file) {
                        Mark::Unread => ".",
                        Mark::Reviewed => "*",
                        Mark::ChangedAgain => "!",
                    };
                    s.put(3, y, 1, symbol, Style::PLAIN);
                    5
                };
                let mut right = room;
                if file.binary {
                    right -= s.put_right(right, y, "not text", FAINT);
                } else {
                    right -= ui::size_right(s, right, y, file.add, file.del);
                }
                let room = right.saturating_sub(x + 1);
                let end = x + room;
                let (dir, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
                let mut x = x + s.put_middle(x, y, room, name, ui::kind_style(file.kind));
                if !dir.is_empty() && x + 2 < end {
                    x += 1 + s.put_fit(x + 1, y, end - x - 1, dir, FAINT);
                }
                if let Some(from) = file.from.as_deref().filter(|_| x + 7 < end) {
                    s.put_fit(x + 1, y, end - x - 1, &format!("from {from}"), FAINT);
                }
                if *i == self.cursor {
                    s.wash(0, y, s.w, Wash::Bar);
                }
            }
            Row::Gap => {}
            Row::Heading(text) => {
                s.put_fit(1, y, room, text, FAINT.bold());
            }
            Row::Uncommitted(file) => {
                s.put(1, y, 1, letter(file.kind), FAINT);
                s.put_fit(3, y, room.saturating_sub(2), &file.path, FAINT);
            }
            Row::Note(text) => {
                s.put_fit(1, y, room, text, FAINT);
            }
        }
    }

    fn draw_reading(&mut self, s: &mut Screen) {
        let (picking, count) = (self.taking.picking(), self.taking.count());
        let Some(reading) = &mut self.reading else { return };
        let bar = usize::from(s.h >= 3);
        s.above(bar, |s| reading.reader.draw(s));
        if bar == 0 {
            return;
        }
        let y = s.h - 1;
        let total = self.files.files.len();
        let place = match reading.first {
            Ok(place) if self.comparison.mode == Mode::Exact => {
                let label = self.comparison.describe(place);
                let file = &self.files.files[reading.at];
                match file.from.as_deref().filter(|_| place.side == Side::Old) {
                    Some(from) => format!("first: {label} · {from}"),
                    None => format!("first: {label}"),
                }
            }
            Ok(place) => format!("first change {}", self.comparison.describe(place)),
            Err(why) => why.to_string(),
        };
        s.put(0, y, s.w, &" ".repeat(s.w), Style::PLAIN);
        if picking {
            help::draw_hint(s, "↑↓ line", &["v range", "n N changes", "Esc back"], "Enter write");
            return;
        }
        let at = reading.at + 1;
        let text = if self.comparison.mode == Mode::Exact {
            format!("{at}/{total} · {place}")
        } else {
            let files = if total > 1 { " · [ ] other files" } else { "" };
            format!("{at} of {total} · {place}{files}")
        };
        let notes = match count {
            0 => "i note".to_owned(),
            1 => "i note · p 1 note".to_owned(),
            count => format!("i note · p {count} notes"),
        };
        let room = s.w.saturating_sub(2);
        let used = if self.comparison.mode == Mode::Branch && notes.chars().count() + 41 <= room {
            s.put_right(room, y, &notes, Style::PLAIN)
        } else if self.comparison.mode == Mode::Exact && total > 1 && str_width(&text) + "[ ] files".len() + 2 <= room {
            s.put_right(room, y, "[ ] files", Style::PLAIN)
        } else {
            0
        };
        s.put_fit(1, y, room.saturating_sub(used + usize::from(used > 0)), &text, Style::PLAIN);
        s.wash(0, y, s.w, Wash::Bar);
    }

    fn list_key(&mut self, key: Key) -> After {
        if let Some(confirm) = self.confirm.take() {
            match (confirm, key) {
                (Confirm::ClearMarks, Key::Char('y')) => self.clear_marks(),
                (Confirm::ClearMarks, _) => self.said = Some("Kept review marks.".into()),
                (Confirm::ClearRound, Key::Char('y')) => self.save_round(true),
                (Confirm::Reload, Key::Char('y')) => self.compare_again(true),
                _ => self.said = Some("Kept review and notes.".into()),
            }
            return After::Stay;
        }
        let files = self.files.files.len();
        if let Some(delta) = ui::selection_delta(key, self.shown) {
            match files.checked_sub(1) {
                // Below the last file, the keys scroll through what is listed after the files.
                Some(last) if delta < 0 || self.cursor < last => {
                    self.cursor = self.cursor.saturating_add_signed(delta).min(last);
                    self.scrolled = false;
                }
                _ => {
                    self.top = self.top.saturating_add_signed(delta);
                    self.scrolled = true;
                }
            }
            return After::Stay;
        }
        match key {
            Key::Enter | Key::Right | Key::Char('l') if files > 0 => {
                self.read(self.cursor);
                After::Stay
            }
            Key::Char('r') => {
                self.compare_again(false);
                After::Stay
            }
            Key::Char('v') if self.store.is_some() => {
                if self.branch.is_some() {
                    self.return_to_branch();
                } else {
                    self.since_checkpoint();
                }
                After::Stay
            }
            Key::Char('s') if self.comparison.mode == Mode::Branch => {
                self.save_round(false);
                After::Stay
            }
            Key::Char('X') if self.comparison.mode == Mode::Branch => {
                if self.checkpoint.pins.is_some() {
                    self.confirm = Some(Confirm::ClearRound);
                    self.said = Some("Clear checkpoint AND all notes? y clear · Esc keep (file marks stay)".into());
                } else {
                    self.said = Some("No saved review to clear.".into());
                }
                After::Stay
            }
            Key::Char('m' | 'n' | 'C') if self.comparison.mode == Mode::Exact => {
                self.said = Some("Review marks are only in branch review.".into());
                After::Stay
            }
            Key::Char('m') if files > 0 => {
                if self.scrolled && self.cursor < self.top {
                    self.scrolled = false;
                    self.said = Some("Back to the selected file. Press m to mark it reviewed.".into());
                } else {
                    self.review();
                }
                After::Stay
            }
            Key::Char('n') if files > 0 => {
                let next = (self.cursor + 1..files)
                    .chain(0..=self.cursor)
                    .find(|&i| self.progress.mark(&self.files.files[i]) != Mark::Reviewed);
                if let Some(at) = next {
                    self.read(at);
                } else {
                    self.said = Some("No unread files in this comparison.".into());
                }
                After::Stay
            }
            Key::Char('C') => {
                self.said = Some(
                    if self.progress.has_marks() {
                        self.confirm = Some(Confirm::ClearMarks);
                        "Clear marks? y clear · Esc cancel"
                    } else {
                        "No loaded review marks to clear."
                    }
                    .into(),
                );
                After::Stay
            }
            Key::Char('q') | Key::Esc | Key::Ctrl(b'c') if self.taking.may_leave(self.checkpoint.pins.is_some()) => {
                After::Leave
            }
            Key::Char('q') | Key::Esc | Key::Ctrl(b'c') => After::Stay,
            _ => self.begin_note(key).unwrap_or(After::Ignored),
        }
    }

    #[cfg(test)]
    pub(super) fn taking(&self) -> &Taking {
        &self.taking
    }

    fn begin_note(&mut self, key: Key) -> Option<After> {
        if self.reading.as_ref().is_some_and(|reading| reading.reader.editing()) {
            return None;
        }
        if self.comparison.mode == Mode::Exact && !(self.branch.is_some() && key == Key::Char('p')) {
            if matches!(key, Key::Char('i' | 'p')) {
                let message = "Notes are only in branch review.";
                match &mut self.reading {
                    Some(reading) => reading.reader.tell(message),
                    None => self.said = Some(message.into()),
                }
                return Some(After::Stay);
            }
            return None;
        }
        let mut reading = noting(&self.comparison, &self.files, &mut self.reading);
        match self.taking.begin(key, &mut reading) {
            Ok(false) => None,
            Ok(true) => Some(After::Stay),
            Err(said) => {
                match reading {
                    Some(reading) => reading.reader.tell(said),
                    None => self.said = Some(said.to_owned()),
                }
                Some(After::Stay)
            }
        }
    }

    fn reading_key(&mut self, key: Key) -> After {
        if let Some(after) = self.begin_note(key) {
            return after;
        }
        let Some(reading) = &self.reading else { return After::Ignored };
        let (at, total) = (reading.at, self.files.files.len());
        if !reading.reader.editing() && total > 1 {
            match key {
                Key::Char(']') => {
                    self.read((at + 1) % total);
                    return After::Stay;
                }
                Key::Char('[') => {
                    self.read((at + total - 1) % total);
                    return After::Stay;
                }
                _ => {}
            }
        }
        let Some(reading) = &mut self.reading else { return After::Ignored };
        match reading.reader.key(key) {
            After::Leave => {
                self.reading = None;
                After::Stay
            }
            after => after,
        }
    }
}

impl Pane for Compare {
    fn draw(&mut self, s: &mut Screen) {
        if !self.taking.covers() {
            if self.reading.is_some() {
                self.draw_reading(s);
            } else {
                self.draw_list(s);
            }
        }
        let reader = self.reading.as_mut().map(|reading| &mut reading.reader);
        let (comparison, files) =
            self.branch.as_ref().map(|(c, f, _)| (c, f)).unwrap_or((&self.comparison, &self.files));
        self.taking.draw(s, reader, self.checkpoint.pins.is_some(), comparison, files);
    }

    fn help(&self) -> Page {
        if let Some(page) = self.taking.help() {
            return page;
        }
        if let Some(reading) = &self.reading {
            let mut page = reading.reader.help();
            let mut lead = vec![
                heading(if self.comparison.mode == Mode::Exact { "Exact comparison" } else { "Branch review" }),
                key("[ ]  ", "prev/next file"),
            ];
            if self.comparison.mode == Mode::Branch {
                lead.extend([key("i    ", "note on lines"), key("p    ", "the notes")]);
            }
            lead.extend([key("q    ", "back to the files"), HelpRow::new()]);
            page.lead(lead);
            return page;
        }
        if self.branch.is_some() {
            return Page::new(vec![
                heading("Since saved review"),
                key("v", "Branch changes"),
                key("p", "the notes"),
                key("r", "refresh"),
                note("Saved tip → current tip."),
                note("May include upstream changes."),
                note("No file marks in this view."),
            ]);
        }
        if self.comparison.mode == Mode::Exact {
            return Page::new(vec![
                heading("Exact comparison"),
                key("↑↓   ", "move (k j)"),
                key("Enter", "first change"),
                key("r    ", "resolve refs again"),
                key("q Esc", "quit"),
                HelpRow::new(),
                note("Old and new commits"),
                note("stay pinned until r."),
                note("Uncommitted work is"),
                note("listed apart."),
                HelpRow::new(),
                note("No review marks or"),
                note("notes in this mode."),
            ]);
        }
        Page::new(vec![
            heading("Branch review"),
            key("↑↓   ", "move (k j)"),
            key("Enter", "first change"),
            key("r    ", "compare again"),
            key("m    ", "mark reviewed"),
            key("n    ", "open next unread"),
            key("C    ", "clear marks"),
            key("p    ", "the notes"),
            key("s    ", "save tip and notes"),
            key("v    ", "since saved review"),
            key("X    ", "clear tip and notes"),
            key("q Esc", "quit"),
            HelpRow::new(),
            note(". unread  * reviewed"),
            note("! changed again"),
            HelpRow::new(),
            note("Files changed from the"),
            note("merge base to the tip,"),
            note("pinned to the commits"),
            note("named at the top."),
            note("Uncommitted work is"),
            note("listed apart and never"),
            note("compared."),
        ])
    }

    fn tracks_hover(&self) -> bool {
        self.reading.as_ref().is_some_and(|reading| reading.reader.tracks_hover())
    }

    fn hover_span(&self, x: usize, y: usize) -> Option<std::ops::Range<usize>> {
        self.reading.as_ref().and_then(|reading| reading.reader.hover_span(x, y))
    }

    fn editing(&self) -> bool {
        self.taking.writing() || self.reading.as_ref().is_some_and(|reading| reading.reader.editing())
    }

    fn holds_drafts(&self) -> bool {
        self.taking.active()
            || if self.checkpoint.pins.is_some() { self.taking.dirty } else { self.taking.waiting() > 0 }
    }

    fn paste(&mut self, text: Option<&str>) -> After {
        if let Some(text) = text
            && self.taking.paste(text)
        {
            return After::Stay;
        }
        match &mut self.reading {
            Some(reading) => reading.reader.paste(text),
            None => After::Ignored,
        }
    }

    fn next_frame(&self) -> Option<std::time::Duration> {
        self.taking.next_frame().or_else(|| self.reading.as_ref().and_then(|reading| reading.reader.next_frame()))
    }

    fn key(&mut self, key: Key) -> After {
        if matches!(key, Key::Focus(_)) {
            return After::Ignored;
        }
        if self.taking.active() {
            let reading = noting(&self.comparison, &self.files, &mut self.reading);
            return self.taking.key(key, reading, &self.repo);
        }
        if self.reading.is_some() {
            return self.reading_key(key);
        }
        let had_said = self.said.take().is_some();
        match self.list_key(key) {
            After::Ignored if had_said => After::Stay,
            after => after,
        }
    }
}
