//! A local Markdown review, separate from the Reader and patch review.

mod model;
#[cfg(test)]
mod tests;
mod view;

use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::help::{self, Page};
use crate::keys::Key;
use crate::pane::{After, Pane};
use crate::review::compose::Draft;
use crate::review::notes::COPY_LIMIT;
use crate::screen::{Screen, Style};
use crate::ui::{self, FAINT, HEADING};
use crate::watch::Scope;
use crate::width::{byte_at_col, str_width};
use model::{NOTE_BYTES, NOTE_COUNT, Note, Round, Snapshot, Store, Verdict};
use view::{ChangesView, TextView};

pub const USAGE: &str = "\
Usage: milo plan-review FILE

Review one local UTF-8 .md or .markdown file without editing it.
Move with ↑/↓, use v to extend a line selection, and i to comment.
Enter saves the comment against the snapshot shown when you began typing.
r reloads the plan, d shows changes, and n shows saved notes and verdicts.
In Changes, [ jumps to the previous group and ] jumps to the next.
p previews revision feedback and a previews approval. Press c in the
preview to copy; Milo will refuse if the file changed before copying.
C then Enter clears this plan's two saved snapshots and their notes
and verdicts. Milo never edits the plan, sends feedback, or runs an agent.";

const MIN_WIDTH: usize = 28;
const MIN_HEIGHT: usize = 8;
const BODY: usize = 4;

#[derive(PartialEq, Eq)]
enum Disk {
    Current,
    Changed,
    Missing,
}

struct Writing {
    lines: Range<usize>,
    draft: Draft,
    discard: bool,
}

struct Receipt {
    verdict: Verdict,
    text: String,
    view: TextView,
}

enum Mode {
    Source,
    Changes(ChangesView),
    Notes(TextView),
    Write(Writing),
    Preview(Receipt),
    Clear,
}

pub struct PlanReview {
    path: PathBuf,
    name: String,
    store: Store,
    rounds: Vec<Round>,
    source: Option<Snapshot>,
    previous_open: Option<Snapshot>,
    disk: Disk,
    selected: usize,
    start: Option<usize>,
    pan: usize,
    pan_limit: usize,
    mode: Mode,
    shown: bool,
    width: usize,
    height: usize,
    message: String,
    to_copy: Option<(Snapshot, String)>,
}

impl PlanReview {
    pub fn open(path: &Path) -> Result<Self, String> {
        let state = crate::paths::state_dir().ok_or("Milo's local state directory is unavailable")?;
        Self::open_in(path, &state)
    }

    fn open_in(path: &Path, state: &Path) -> Result<Self, String> {
        let path = model::plan_path(path).map_err(|error| format!("Cannot open plan: {error}"))?;
        let store = Store::new(state, path.clone());
        let rounds = store.load().map_err(|error| format!("Cannot read saved plan review: {error}"))?;
        let (source, disk) = match Snapshot::read(&path) {
            Ok(source) => (Some(source), Disk::Current),
            Err(error) if rounds.is_empty() => return Err(format!("Cannot open plan: {error}")),
            Err(_) => (None, Disk::Missing),
        };
        let name =
            path.file_name().expect("plan has a name").to_string_lossy().chars().filter(|c| !c.is_control()).collect();
        let mut this = Self {
            path,
            name,
            store,
            rounds,
            source,
            previous_open: None,
            disk,
            selected: 0,
            start: None,
            pan: 0,
            pan_limit: 0,
            mode: Mode::Source,
            shown: false,
            width: 0,
            height: 0,
            message: String::new(),
            to_copy: None,
        };
        if this.rounds.last().is_some_and(|r| Some(&r.source) != this.source.as_ref()) {
            if this.source.is_some() {
                this.changes();
            } else {
                this.notes();
            }
        }
        Ok(this)
    }

    fn show(&mut self, mode: Mode) {
        self.mode = mode;
        self.shown = false;
        self.message.clear();
    }

    fn current_round(&self) -> Option<&Round> {
        self.rounds.last().filter(|round| Some(&round.source) == self.source.as_ref())
    }

    fn observe(&mut self) -> bool {
        let disk = match Snapshot::read(&self.path) {
            Ok(source) if Some(&source) == self.source.as_ref() => Disk::Current,
            Ok(_) => Disk::Changed,
            Err(_) => Disk::Missing,
        };
        let changed = self.disk != disk;
        self.disk = disk;
        changed
    }

    fn reload(&mut self) {
        match Snapshot::read(&self.path) {
            Ok(source) => {
                self.disk = Disk::Current;
                if self.source.as_ref() != Some(&source) {
                    self.previous_open = self.source.replace(source);
                    self.selected = 0;
                    self.start = None;
                    self.pan = 0;
                    self.changes();
                }
            }
            Err(error) => {
                self.disk = Disk::Missing;
                self.message = format!("Cannot reload: {error}");
            }
        }
    }

    fn changes(&mut self) {
        let Some(source) = &self.source else {
            self.message = "Reload the plan to compare it.".into();
            return;
        };
        let before = self
            .rounds
            .iter()
            .rev()
            .find(|round| &round.source != source)
            .map(|round| (&round.source, "Saved"))
            .or_else(|| self.previous_open.as_ref().filter(|old| *old != source).map(|old| (old, "Previous")));
        match before {
            Some((old, label)) => self.show(Mode::Changes(view::changes(old, source, label))),
            None => self.message = "No earlier snapshot to compare.".into(),
        }
    }

    fn notes(&mut self) {
        let mut text = String::new();
        for round in self.rounds.iter().rev() {
            let _ = writeln!(text, "Saved snapshot {}", round.source.id());
            if let Some(verdict) = round.verdict {
                let _ = writeln!(text, "Saved verdict: {}", verdict.label());
            }
            text.push('\n');
            for note in &round.notes {
                view::note(&mut text, &round.source, note);
            }
        }
        if text.is_empty() {
            text = "No saved notes or verdicts.".into();
        }
        self.show(Mode::Notes(TextView::plain(&text)));
    }

    fn begin_note(&mut self) {
        if !self.shown {
            return;
        }
        self.observe();
        if self.disk != Disk::Current {
            self.message = "Reload before starting another comment.".into();
            return;
        }
        if self.current_round().is_some_and(|round| round.notes.len() == NOTE_COUNT) {
            self.message = "This snapshot already has 12 comments.".into();
            return;
        }
        let start = self.start.unwrap_or(self.selected);
        let lines = start.min(self.selected)..start.max(self.selected) + 1;
        if self.source.as_ref().and_then(|source| source.passage(lines.clone())).is_none() {
            self.message = "Select 1–20 source lines, at most 2 KiB.".into();
            return;
        }
        self.show(Mode::Write(Writing { lines, draft: Draft::new(""), discard: false }));
    }

    fn save_note(&mut self) {
        let Mode::Write(writing) = &self.mode else { return };
        let text = writing.draft.text();
        if text.is_empty() || text.len() > NOTE_BYTES {
            self.message = "Use 1–2000 bytes of comment text.".into();
            return;
        }
        let mut rounds = self.rounds.clone();
        let source = self.source.as_ref().expect("a comment has a frozen source");
        let round = model::newest(&mut rounds, source);
        round.notes.push(Note { lines: writing.lines.clone(), text: text.to_owned() });
        if self.save(rounds) {
            self.show(Mode::Source);
            self.start = None;
            self.observe();
            self.message =
                if self.disk == Disk::Current { "Comment saved." } else { "Comment saved to earlier snapshot." }.into();
        }
    }

    fn preview(&mut self, verdict: Verdict) {
        if !self.shown {
            return;
        }
        self.observe();
        if self.disk != Disk::Current {
            self.message = "Reload before previewing feedback.".into();
            return;
        }
        let source = self.source.as_ref().expect("current source can be read");
        let mut text = format!("Plan review: {}\nPlan: {}\nSnapshot: {}\n", verdict.label(), self.name, source.id());
        if verdict == Verdict::Revise {
            let Some(round) = self.current_round().filter(|round| !round.notes.is_empty()) else {
                self.message = "Add a comment before copying revision feedback.".into();
                return;
            };
            text.push('\n');
            for note in &round.notes {
                view::note(&mut text, source, note);
            }
        } else {
            text.push_str("\nApproved for this snapshot only.\n");
        }
        if text.len() > COPY_LIMIT {
            self.message = "This feedback exceeds the terminal clipboard limit.".into();
            return;
        }
        self.show(Mode::Preview(Receipt { verdict, view: TextView::plain(&text), text }));
    }

    fn copy(&mut self) {
        if !self.shown {
            return;
        }
        self.observe();
        if self.disk != Disk::Current {
            self.message = "Nothing copied. Esc, then reload the plan.".into();
            return;
        }
        let Mode::Preview(receipt) = &self.mode else { return };
        let mut rounds = self.rounds.clone();
        let source = self.source.as_ref().expect("copy requires the current source").clone();
        model::newest(&mut rounds, &source).verdict = Some(receipt.verdict);
        let text = receipt.text.clone();
        if self.save(rounds) {
            self.show(Mode::Source);
            self.to_copy = Some((source, text));
        }
    }

    fn save(&mut self, rounds: Vec<Round>) -> bool {
        match self.store.save(&self.rounds, &rounds) {
            Ok(()) => {
                self.rounds = rounds;
                true
            }
            Err(error) => {
                self.message = error.to_string();
                false
            }
        }
    }

    fn source_key(&mut self, key: Key) -> After {
        match key {
            Key::Esc if self.start.take().is_some() => {}
            Key::Char('q') | Key::Esc => return After::Leave,
            Key::Char('r') => self.reload(),
            Key::Char('d') => self.changes(),
            Key::Char('n') => {
                self.observe();
                self.notes();
            }
            Key::Char('C') if self.shown && !self.rounds.is_empty() => self.show(Mode::Clear),
            Key::Char('C') => self.message = "No saved review to clear.".into(),
            Key::Char('v') if self.shown && self.source.is_some() => {
                self.start = self.start.is_none().then_some(self.selected);
            }
            Key::Char('i') => self.begin_note(),
            Key::Char('p') => self.preview(Verdict::Revise),
            Key::Char('a') => self.preview(Verdict::Approve),
            Key::Left | Key::Char('h') => self.pan = self.pan.saturating_sub(8),
            Key::Right | Key::Char('l') => self.pan = (self.pan + 8).min(self.pan_limit),
            _ => {
                let last = self.source.as_ref().map_or(0, |s| s.text.lines().count().saturating_sub(1));
                self.selected = match key {
                    Key::Home | Key::Char('g') => 0,
                    Key::End | Key::Char('G') => last,
                    _ => {
                        let Some(delta) = ui::selection_delta(key, self.height) else { return After::Ignored };
                        self.selected.saturating_add_signed(delta).min(last)
                    }
                }
            }
        }
        After::Stay
    }
}

impl Pane for PlanReview {
    fn watch_scope(&self) -> Scope {
        Scope { roots: Vec::new(), ignored: Default::default(), complete: false }
    }

    fn check(&mut self) -> bool {
        self.observe();
        true
    }

    fn draw(&mut self, screen: &mut Screen) {
        screen.clear();
        if let Some((source, text)) = self.to_copy.take() {
            self.observe();
            self.message = if self.disk == Disk::Current && self.source.as_ref() == Some(&source) {
                screen.copy(&text);
                "Sent to terminal clipboard."
            } else {
                "Plan changed. Nothing copied."
            }
            .into();
        }
        self.shown = screen.w >= MIN_WIDTH && screen.h >= MIN_HEIGHT;
        if !self.shown {
            screen.put_fit(0, 0, screen.w, "Plan review: enlarge pane", HEADING);
            return;
        }

        self.width = screen.w - 2;
        self.height = screen.h - BODY - 3;
        screen.put_fit(1, 0, self.width, &format!("Plan review  ·  {}", self.name), HEADING);
        let snapshot = self.source.as_ref().map(|s| format!("Snapshot {}", s.id()));
        screen.put_fit(1, 1, self.width, snapshot.as_deref().unwrap_or("No open snapshot"), FAINT);

        let (state, style) = match self.disk {
            Disk::Changed => ("Plan changed · r reload".into(), ui::DEL.bold()),
            Disk::Missing => ("Plan unavailable · r retry".into(), ui::DEL.bold()),
            Disk::Current => {
                let status = self.current_round().map_or_else(
                    || "No decision on this snapshot".into(),
                    |round| match round.verdict {
                        Some(verdict) => format!("Saved verdict: {}", verdict.label()),
                        None => format!("{} saved comment(s)", round.notes.len()),
                    },
                );
                (status, Style::PLAIN)
            }
        };
        screen.put_fit(1, 2, self.width, &state, style);

        let (title, keys, more) = match &mut self.mode {
            Mode::Source => {
                let mut title = "Source".to_owned();
                if let Some(source) = &self.source {
                    let total = source.text.lines().count();
                    let start = self.start.unwrap_or(self.selected);
                    if total > 0 {
                        title = format!(
                            "Source · {} of {total}",
                            view::place(&(start.min(self.selected)..start.max(self.selected) + 1))
                        );
                    }
                    let top = ui::selection_start(self.selected, total, self.height);
                    let left = (total.max(1).ilog10() as usize + 5).min(self.width);
                    let room = self.width - left;
                    let mut widest = 0;
                    let round =
                        self.rounds.last().filter(|round| self.disk == Disk::Current && &round.source == source);
                    for (offset, raw) in source.text.split_inclusive('\n').skip(top).take(self.height).enumerate() {
                        let index = top + offset;
                        let active = (start.min(self.selected)..=start.max(self.selected)).contains(&index);
                        let marked =
                            round.is_some_and(|round| round.notes.iter().any(|note| note.lines.contains(&index)));
                        let style = if active { Style::PLAIN.reverse() } else { Style::PLAIN };
                        let y = BODY + offset;
                        if active {
                            screen.paint(1, y, self.width, style);
                        }
                        screen.put(
                            1,
                            y,
                            left,
                            &format!("{} {:>width$}", if marked { "*" } else { " " }, index + 1, width = left - 3),
                            style,
                        );
                        let text = view::shown_line(raw);
                        let wide = str_width(&text);
                        widest = widest.max(wide);
                        let pan = self.pan.min(wide.saturating_sub(room));
                        let text = &text[byte_at_col(&text, pan)..];
                        screen.put_fit(1 + left, y, room, text, style);
                    }
                    self.pan_limit = widest.saturating_sub(room);
                    ui::thumb(screen, screen.w - 1, BODY, self.height, total, top);
                }
                let more = if self.width >= 50 {
                    "d changes  n notes  p revise  a approve  C clear"
                } else {
                    "d/n review  p/a copy  C clr"
                };
                (title, "v mark  i comment  q quit", more)
            }
            Mode::Changes(view) => {
                view.draw(screen, BODY, self.height);
                if let Some((at, total)) = view.position() {
                    (format!("Plan changes · {at}/{total}"), "[ prev  ] next  Esc back", "↑↓ scroll r reload ? help")
                } else {
                    ("Plan changes · None".into(), "↑↓ scroll   Esc source", "r reload   ? help")
                }
            }
            Mode::Notes(view) => {
                view.draw(screen, BODY, self.height);
                ("Saved notes and verdicts".into(), "↑↓ scroll   Esc source", "")
            }
            Mode::Write(writing) => {
                let title = format!("Comment · {}", view::place(&writing.lines));
                let source = self.source.as_ref().expect("a comment has a source");
                let raw = source.passage(writing.lines.clone()).expect("draft started on a valid range");
                let quote_rows = (self.height / 2).min(raw.lines().count());
                for (i, line) in raw.split_inclusive('\n').take(quote_rows).enumerate() {
                    screen.put_fit(1, BODY + i, self.width, &format!("> {}", view::shown_line(line)), FAINT);
                }
                writing.draft.draw(screen, 1, BODY + quote_rows, self.width, self.height - quote_rows);
                if writing.discard {
                    (title, "Esc discard   Enter keep", "Discard this unsaved comment?")
                } else {
                    (title, "Enter save   Esc cancel", "Ctrl-N adds a line")
                }
            }
            Mode::Preview(receipt) => {
                receipt.view.draw(screen, BODY, self.height);
                let keys = if self.disk == Disk::Current { "c copy   Esc back" } else { "Copy blocked   Esc back" };
                (format!("Preview · {}", receipt.verdict.label()), keys, "↑↓ scroll feedback")
            }
            Mode::Clear => (
                "Clear this plan's saved review?".into(),
                "Enter clear   Esc cancel",
                "Deletes snapshots, notes and verdicts.",
            ),
        };
        screen.put_fit(1, 3, self.width, &title, HEADING);
        screen.put_fit(1, screen.h - 3, self.width, &self.message, Style::PLAIN);
        screen.put_fit(1, screen.h - 2, self.width, more, FAINT);
        screen.put_fit(1, screen.h - 1, self.width, keys, Style::PLAIN);
    }

    fn help(&self) -> Page {
        if matches!(self.mode, Mode::Changes(_)) {
            return Page::new(vec![
                help::heading("Plan changes"),
                help::key("[", "previous change"),
                help::key("]", "next change"),
                help::key("↑↓", "scroll changes"),
                help::key("Home", "comparison details"),
                help::key("r", "reload the plan"),
                help::key("Esc", "return to source"),
                help::note("> current change"),
                help::note("− old line, + open line"),
            ]);
        }
        Page::new(vec![
            help::heading("Plan review"),
            help::key("↑↓", "choose a line"),
            help::key("←→", "pan a long line"),
            help::key("v", "mark a range start"),
            help::key("i", "comment on selection"),
            help::key("n", "notes and verdicts"),
            help::key("d", "changes"),
            help::key("r", "reload the plan"),
            help::key("p", "preview revise"),
            help::key("a", "preview approval"),
            help::key("c", "copy from preview"),
            help::key("C", "clear saved review"),
            help::key("q", "quit"),
        ])
    }

    fn editing(&self) -> bool {
        matches!(&self.mode, Mode::Write(writing) if !writing.discard)
    }

    fn holds_drafts(&self) -> bool {
        matches!(&self.mode, Mode::Write(_))
    }

    fn paste(&mut self, text: Option<&str>) -> After {
        if let Mode::Write(writing) = &mut self.mode
            && !writing.discard
            && let Some(text) = text
        {
            writing.draft.paste(text);
            self.message.clear();
            return After::Stay;
        }
        After::Ignored
    }

    fn key(&mut self, key: Key) -> After {
        match &mut self.mode {
            Mode::Source => return self.source_key(key),
            Mode::Write(writing) => match key {
                Key::Esc | Key::Ctrl(b'c') if writing.discard || writing.draft.text().is_empty() => {
                    self.show(Mode::Source)
                }
                Key::Esc | Key::Ctrl(b'c') => writing.discard = true,
                Key::Enter if !self.shown => return After::Ignored,
                Key::Enter if writing.discard => writing.discard = false,
                Key::Enter => self.save_note(),
                _ if !writing.discard && writing.draft.key(key, self.width) => self.message.clear(),
                _ => return After::Ignored,
            },
            Mode::Preview(_) if key == Key::Char('c') => self.copy(),
            Mode::Clear if key == Key::Enter && self.shown => {
                if self.save(Vec::new()) {
                    self.previous_open = None;
                    self.show(Mode::Source);
                    self.message = "Saved review cleared. Plan unchanged.".into();
                }
            }
            _ if key == Key::Esc || key == Key::Char('q') => self.show(Mode::Source),
            Mode::Changes(_) if key == Key::Char('r') => self.reload(),
            Mode::Changes(view) => {
                if matches!(key, Key::Char('[' | ']')) {
                    let Some(message) = view.jump(key == Key::Char(']')) else { return After::Ignored };
                    self.message = message.into();
                } else if view.scroll(key) {
                    self.message.clear();
                } else {
                    return After::Ignored;
                }
            }
            mode => {
                let view = match mode {
                    Mode::Preview(receipt) => &mut receipt.view,
                    Mode::Notes(view) => view,
                    _ => return After::Ignored,
                };
                if !view.scroll(key) {
                    return After::Ignored;
                }
            }
        }
        After::Stay
    }
}
