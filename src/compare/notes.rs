//! Notes written during a branch review, each anchored to what the person was looking at.
//!
//! An [Anchor] is made once, when the lines are picked, and never changes. It keeps the
//! comparison's three pinned commits, the file's identity (its blobs on both sides), and for each
//! side the lines cover: the path on that side, the commit it was read at, the blob and the line
//! range. A removed line is on the old side, at the merge base, under the file's old name when it
//! was renamed; any other line is on the new side, at the tip.
//!
//! Nothing here looks at the checkout, and nothing maps an anchor onto another comparison. When a
//! later comparison pins other commits, or lists the file with other blobs, or shows other words
//! on those lines, the note is *detached*: it is kept, marks nothing, and is copied with the
//! commits it was written against. Only an explicit checkpoint saves the notes.

use std::ops::RangeInclusive;

use super::{Comparison, Side, plain, short};
use crate::git::Repo;
use crate::git::compare::{ComparedFile, ComparedFiles};
use crate::help::{self, Page};
use crate::keys::Key;
use crate::pane::{After, Pane};
use crate::reader::{Picked, Reader, Viewed};
use crate::review::Preview;
use crate::review::compose::Draft;
use crate::review::list::{self, Chosen, List};
use crate::review::notes::{self, COPY_LIMIT, NOTES_LIMIT, Note};
use crate::screen::{Screen, Style, Wash};
use crate::ui::HEADING;

/// The most rows of a note shown while it is written; a longer one scrolls.
const DRAFT_ROWS: usize = 6;

/// The lines a note covers on one side of the comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub side: Side,
    /// The file's name on this side: its old name, for the old side of a renamed file.
    pub path: String,
    /// The full commit this side is read at.
    pub revision: String,
    /// The file's blob on this side.
    pub blob: Option<String>,
    pub first: u32,
    pub last: u32,
}

/// What a note is about, as it was when the note was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub comparison: Comparison,
    pub file: ComparedFile,
    /// Old side first. Never empty.
    pub spans: Vec<Span>,
}

impl Anchor {
    /// Anchors a pick in file, or says why the lines have nothing to anchor to.
    pub fn capture(comparison: &Comparison, file: &ComparedFile, picked: &Picked) -> Result<Self, &'static str> {
        if comparison.mode != super::Mode::Branch {
            return Err("Notes are only in branch review.");
        }
        let span = |side: Side, lines: Option<(u32, u32)>| {
            let (first, last) = lines?;
            let (path, blob) = match side {
                Side::Old => (file.from.as_deref().unwrap_or(&file.path), &file.old),
                Side::New => (file.path.as_str(), &file.new),
            };
            Some(Span {
                side,
                path: path.to_owned(),
                revision: comparison.revision(side).to_owned(),
                blob: blob.as_ref().map(|blob| blob.id.clone()),
                first,
                last,
            })
        };
        let spans: Vec<Span> =
            [span(Side::Old, picked.removed), span(Side::New, picked.kept)].into_iter().flatten().collect();
        if spans.is_empty() {
            return Err("These lines have no number to anchor a note to");
        }
        Ok(Self { comparison: comparison.clone(), file: file.clone(), spans })
    }

    /// Whether the comparison and file on screen are the ones this note was written against.
    pub fn attached(&self, comparison: &Comparison, file: &ComparedFile) -> bool {
        self.comparison.mode == comparison.mode
            && self.comparison.base.hash == comparison.base.hash
            && self.comparison.tip.hash == comparison.tip.hash
            && self.comparison.old == comparison.old
            && self.file == *file
    }

    /// What a reader of the copied note is told about where it points, in full object names.
    pub fn context(&self) -> Vec<String> {
        let Comparison { base, tip, old: merge_base, .. } = &self.comparison;
        let mut out = vec![
            format!("Branch review: {} against {}", plain(&tip.name), plain(&base.name)),
            format!("Pinned: tip {}, merge base {}, base {}", tip.hash, merge_base, base.hash),
        ];
        for span in &self.spans {
            let (side, kind, at) = match span.side {
                Side::Old => ("old side", "removed ", "merge base"),
                Side::New => ("new side", "", "tip"),
            };
            let lines = if span.first == span.last {
                format!("{kind}line {}", span.first)
            } else {
                format!("{kind}lines {}-{}", span.first, span.last)
            };
            out.push(format!("{side}: {}, {lines}, at {at} {}", plain(&span.path), span.revision));
        }
        out
    }
}

/// Everything the notes of one review need from the file being read.
pub(super) struct Reading<'a> {
    pub comparison: &'a Comparison,
    pub file: &'a ComparedFile,
    pub reader: &'a mut Reader,
}

enum Mode {
    Read,
    /// Moving the line cursor to what a note will be about.
    Pick,
    Write(Box<Writing>),
    List(List),
    Preview {
        list: List,
        view: Preview,
    },
    Original {
        list: List,
        source: Box<Original>,
    },
    /// Asked whether to close with notes that were never copied.
    Leaving,
}

struct Original {
    at: usize,
    view: Result<Reader, Preview>,
}

impl Original {
    fn place(span: &Span) -> String {
        let side = if span.side == Side::Old { "Old side" } else { "New side" };
        format!("{side} · {}:{}", short(&span.revision), span.first)
    }

    fn open(repo: &Repo, anchor: &Anchor, note: &Note, at: usize) -> Self {
        let span = &anchor.spans[at];
        let quote =
            note.lines.iter().filter(|line| (line.kind == crate::diff::LineKind::Del) == (span.side == Side::Old));
        let view = span
            .blob
            .as_deref()
            .ok_or("No original blob was recorded.")
            .and_then(|blob| {
                Reader::original_source(repo, &span.path, &span.revision, blob, span.first..=span.last, quote.cloned())
            })
            .map_err(|why| {
                let mut text = format!("{why}\n{} · {}\n\nSaved quote\n", Self::place(span), plain(&span.path));
                note.write_excerpt(&mut text);
                Preview::new(text)
            });
        Self { at, view }
    }

    fn draw(&mut self, s: &mut Screen, anchor: &Anchor) {
        let mixed = anchor.spans.len() > 1;
        match &mut self.view {
            Ok(reader) => {
                s.clear();
                let span = &anchor.spans[self.at];
                let title = format!("{} · Original source", Self::place(span));
                s.above(1, |s| s.below(1, |s| reader.draw(s)));
                s.put_fit(1, 0, s.w.saturating_sub(2), &title, HEADING);
                help::draw_hint(s, "", if mixed { &["Tab other side"] } else { &[] }, "Esc notes");
            }
            Err(quote) => {
                let hints: &[_] = if mixed { &["? help", "Tab other side"] } else { &["? help"] };
                quote.draw_as(s, "Original source unavailable", hints);
            }
        }
    }
}

struct Writing {
    draft: Draft,
    about: About,
    width: usize,
    discarding: bool,
}

enum About {
    Picked { anchor: Box<Anchor>, picked: Picked, from: Viewed },
    Listed { note: usize, list: List },
}

/// The notes of a branch review, and what the keys are for while they are written.
pub struct Taking {
    pub(super) anchors: Vec<Anchor>,
    pub(super) notes: Vec<Note>,
    pub(super) dirty: bool,
    mode: Mode,
    to_copy: Option<String>,
}

impl Taking {
    pub fn new() -> Self {
        Self { anchors: Vec::new(), notes: Vec::new(), dirty: false, mode: Mode::Read, to_copy: None }
    }

    pub fn waiting(&self) -> usize {
        self.notes.iter().filter(|note| !note.copied).count()
    }

    pub fn active(&self) -> bool {
        !matches!(self.mode, Mode::Read)
    }

    pub fn picking(&self) -> bool {
        matches!(self.mode, Mode::Pick)
    }

    pub fn writing(&self) -> bool {
        matches!(&self.mode, Mode::Write(writing) if !writing.discarding)
    }

    #[cfg(test)]
    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    #[cfg(test)]
    pub fn text(&self) -> Option<String> {
        notes::waiting(&self.notes)
    }

    pub fn count(&self) -> usize {
        self.notes.len()
    }

    /// How many notes the comparison and files now on screen do not hold.
    pub fn detached(&self, comparison: &Comparison, files: &ComparedFiles) -> usize {
        let held = |anchor: &&Anchor| files.files.iter().any(|file| anchor.attached(comparison, file));
        self.anchors.len() - self.anchors.iter().filter(held).count()
    }

    /// Tells the reader which of its lines have a note and how many notes there are. A note
    /// of another comparison, or whose lines are not word for word here, marks nothing.
    pub fn mark(&self, reading: &mut Reading<'_>) {
        let mut here: Vec<&Note> = Vec::new();
        for (anchor, note) in self.anchors.iter().zip(&self.notes) {
            if anchor.attached(reading.comparison, reading.file) && reading.reader.holds(note.at, &note.lines) {
                here.push(note);
            }
        }
        here.sort_by_key(|note| note.at);
        let mut noted: Vec<RangeInclusive<usize>> = Vec::new();
        for note in here {
            let end = note.at + note.len - 1;
            match noted.last_mut() {
                Some(last) if *last.end() + 1 >= note.at => *last = *last.start()..=end.max(*last.end()),
                _ => noted.push(note.at..=end),
            }
        }
        reading.reader.mark_noted(noted);
        reading.reader.count_notes((!self.notes.is_empty()).then(|| self.waiting()));
    }

    fn remark(&self, reading: &mut Option<Reading<'_>>) {
        if let Some(reading) = reading {
            self.mark(reading);
        }
    }

    fn copy(&mut self, text: String) -> bool {
        let fits = text.len() <= COPY_LIMIT;
        if fits {
            self.to_copy = Some(text);
        }
        fits
    }

    /// Takes a key that starts notes from reading or from the files. Ok(false) if it is not one of those.
    pub fn begin(&mut self, key: Key, reading: &mut Option<Reading<'_>>) -> Result<bool, &'static str> {
        match key {
            Key::Char('i') => {
                let Some(reading) = reading else { return Ok(false) };
                if self.notes.len() >= NOTES_LIMIT {
                    return Err("Too many notes; remove one first");
                }
                if !reading.reader.start_pick() {
                    return Err("No lines to note here");
                }
                self.mode = Mode::Pick;
                Ok(true)
            }
            Key::Char('p') => {
                if self.notes.is_empty() {
                    return Err("No notes yet");
                }
                self.mode = Mode::List(List::open(&self.notes));
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Asks before closing when notes were never copied. True if there is nothing to ask.
    pub fn may_leave(&mut self, saved: bool) -> bool {
        if (saved && !self.dirty) || (!saved && self.waiting() == 0) {
            return true;
        }
        self.mode = Mode::Leaving;
        false
    }

    pub fn key(&mut self, key: Key, mut reading: Option<Reading<'_>>, repo: &Repo) -> After {
        match self.mode {
            Mode::Read => After::Ignored,
            Mode::Pick => self.pick_key(key, &mut reading),
            Mode::Write(_) => self.write_key(key, &mut reading),
            Mode::List(_) => self.list_key(key, &mut reading, repo),
            Mode::Preview { list, ref mut view } => match key {
                Key::Esc | Key::Char('v' | 'q') | Key::Ctrl(b'c') => {
                    self.mode = Mode::List(list);
                    After::Stay
                }
                _ => view.key(key),
            },
            Mode::Original { list, ref mut source } => {
                let Chosen::Note(note) = list.chosen else { unreachable!() };
                let anchor = &self.anchors[note];
                if key == Key::Ctrl(b'i') && anchor.spans.len() > 1 {
                    **source = Original::open(repo, anchor, &self.notes[note], (source.at + 1) % anchor.spans.len());
                    return After::Stay;
                }
                let after = match (&mut source.view, key) {
                    (_, Key::Ctrl(b'c')) | (Err(_), Key::Esc | Key::Char('q')) => After::Leave,
                    (Ok(reader), Key::Click(x, y)) if y > 0 => reader.key(Key::Click(x, y - 1)),
                    (Ok(_), Key::Click(..)) => After::Ignored,
                    (Ok(reader), _) => reader.key(key),
                    (Err(quote), _) => quote.key(key),
                };
                if after == After::Leave {
                    self.mode = Mode::List(list);
                    After::Stay
                } else {
                    after
                }
            }
            Mode::Leaving => match key {
                Key::Char('y') | Key::Ctrl(b'c') => After::Leave,
                Key::Focus(_) => After::Ignored,
                Key::Char('p') if !self.notes.is_empty() => {
                    self.mode = Mode::List(List::open(&self.notes));
                    After::Stay
                }
                _ => {
                    self.mode = Mode::Read;
                    After::Stay
                }
            },
        }
    }

    fn pick_key(&mut self, key: Key, reading: &mut Option<Reading<'_>>) -> After {
        let Some(reading) = reading else {
            self.mode = Mode::Read;
            return After::Stay;
        };
        match key {
            Key::Enter | Key::Char('i') => {
                let Some(picked) = reading.reader.picked() else { return After::Stay };
                match Anchor::capture(reading.comparison, reading.file, &picked) {
                    Ok(anchor) => {
                        let about = About::Picked { anchor: Box::new(anchor), picked, from: reading.reader.place() };
                        let writing = Writing { draft: Draft::new(""), about, width: 0, discarding: false };
                        self.mode = Mode::Write(Box::new(writing));
                    }
                    Err(why) => reading.reader.tell(why),
                }
                After::Stay
            }
            Key::Esc | Key::Char('q') | Key::Ctrl(b'c') => {
                reading.reader.end_pick();
                self.mode = Mode::Read;
                After::Stay
            }
            _ if reading.reader.pick_key(key) => After::Stay,
            _ => After::Ignored,
        }
    }

    fn write_key(&mut self, key: Key, reading: &mut Option<Reading<'_>>) -> After {
        let Mode::Write(writing) = &mut self.mode else { return After::Ignored };
        if writing.discarding {
            return match key {
                Key::Char('y') => self.close_draft(None, reading),
                Key::Focus(_) => After::Ignored,
                _ => {
                    writing.discarding = false;
                    After::Stay
                }
            };
        }
        match key {
            Key::Enter | Key::Ctrl(b'y') if writing.draft.text().is_empty() => After::Ignored,
            Key::Enter => self.keep_draft(false, reading),
            Key::Ctrl(b'y') => self.keep_draft(true, reading),
            Key::Esc | Key::Ctrl(b'c') => {
                let unchanged = match &writing.about {
                    About::Picked { .. } => writing.draft.text().is_empty(),
                    About::Listed { note, .. } => self.notes[*note].text == writing.draft.text(),
                };
                if unchanged {
                    return self.close_draft(None, reading);
                }
                writing.discarding = true;
                After::Stay
            }
            _ if writing.draft.key(key, writing.width) => After::Stay,
            _ => After::Ignored,
        }
    }

    pub fn paste(&mut self, text: &str) -> bool {
        let Mode::Write(writing) = &mut self.mode else { return false };
        writing.draft.paste(text);
        true
    }

    fn keep_draft(&mut self, copy: bool, reading: &mut Option<Reading<'_>>) -> After {
        let Mode::Write(writing) = &mut self.mode else { return After::Ignored };
        let text = writing.draft.text().to_owned();
        let at = match &mut writing.about {
            About::Picked { anchor, picked, .. } => {
                self.dirty = true;
                let picked = Picked { lines: std::mem::take(&mut picked.lines), ..*picked };
                let path = plain(&anchor.file.path);
                self.notes.push(Note::new(path, picked, text).with_context(anchor.context()));
                self.anchors.push((**anchor).clone());
                self.notes.len() - 1
            }
            About::Listed { note, .. } => {
                let kept = &mut self.notes[*note];
                self.dirty |= kept.text != text;
                kept.copied &= kept.text == text;
                kept.text = text;
                *note
            }
        };
        let copied = copy && self.copy(notes::one(&self.notes[at]));
        self.dirty |= copied && !self.notes[at].copied;
        self.notes[at].copied |= copied;
        self.close_draft(
            Some(match (copy, copied) {
                (true, true) => "Copied this note",
                (true, false) => "Too long to copy; kept for review",
                (false, _) => "Kept for review",
            }),
            reading,
        )
    }

    fn close_draft(&mut self, said: Option<&'static str>, reading: &mut Option<Reading<'_>>) -> After {
        let Mode::Write(writing) = std::mem::replace(&mut self.mode, Mode::Read) else { return After::Ignored };
        match writing.about {
            About::Picked { from, .. } => {
                if let Some(reading) = reading {
                    reading.reader.end_pick();
                    reading.reader.return_to(from);
                    if let Some(said) = said {
                        reading.reader.tell(said);
                    }
                }
            }
            About::Listed { mut list, .. } => {
                list.said = said;
                list.settle(&self.notes);
                self.mode = Mode::List(list);
            }
        }
        self.remark(reading);
        After::Stay
    }

    fn list_key(&mut self, key: Key, reading: &mut Option<Reading<'_>>, repo: &Repo) -> After {
        let Mode::List(list) = &mut self.mode else { return After::Ignored };
        if matches!(key, Key::Focus(_)) {
            return After::Ignored;
        }
        let removing = std::mem::take(&mut list.removing);
        list.said = None;
        match (key, list.chosen) {
            (Key::Char('y'), Chosen::Note(at)) if removing => {
                self.notes.remove(at);
                self.anchors.remove(at);
                self.dirty = true;
                list.said = Some("Removed");
            }
            _ if removing => {}
            (Key::Char('v'), _) => {
                let Some(text) = list.text(&self.notes) else { return After::Ignored };
                self.mode = Mode::Preview { list: *list, view: Preview::new(text) };
            }
            (Key::Char('o'), Chosen::Note(note)) => {
                let source = Original::open(repo, &self.anchors[note], &self.notes[note], 0);
                self.mode = Mode::Original { list: *list, source: Box::new(source) };
            }
            (Key::Char('o'), Chosen::Waiting) => list.said = Some("Choose one note to open its original source."),
            (Key::Esc | Key::Char('q' | 'p') | Key::Ctrl(b'c'), _) => self.mode = Mode::Read,
            (Key::Char('y'), _) | (Key::Enter, Chosen::Waiting) => return self.copy_chosen(reading),
            (Key::Char('e') | Key::Enter, Chosen::Note(note)) => {
                let (draft, about) = (Draft::new(&self.notes[note].text), About::Listed { note, list: *list });
                self.mode = Mode::Write(Box::new(Writing { draft, about, width: 0, discarding: false }));
            }
            (Key::Char('d') | Key::Delete | Key::Backspace, Chosen::Note(_)) => list.removing = true,
            _ => {
                let moved = key.rows(self.notes.len()).is_some_and(|delta| list.step(&self.notes, delta));
                return if moved { After::Stay } else { After::Ignored };
            }
        }
        if let Mode::List(list) = &mut self.mode {
            list.settle(&self.notes);
            if self.notes.is_empty() {
                self.mode = Mode::Read;
            }
        }
        self.remark(reading);
        After::Stay
    }

    fn copy_chosen(&mut self, reading: &mut Option<Reading<'_>>) -> After {
        let Mode::List(list) = &self.mode else { return After::Ignored };
        let (mut list, text) = (*list, list.text(&self.notes));
        let copied = text.is_some_and(|text| self.copy(text));
        list.said = Some(match (copied, list.chosen) {
            (false, _) => "Too long to copy at once; copy notes one by one",
            (true, Chosen::Waiting) => "Copied the waiting notes as one message",
            (true, Chosen::Note(_)) => "Copied this note",
        });
        if copied {
            let chosen = list.chosen;
            let sent = self.notes.iter_mut().enumerate().filter(|(at, _)| match chosen {
                Chosen::Waiting => true,
                Chosen::Note(note) => note == *at,
            });
            for (_, note) in sent {
                self.dirty |= !note.copied;
                note.copied = true;
            }
        }
        list.settle(&self.notes);
        self.mode = Mode::List(list);
        self.remark(reading);
        After::Stay
    }

    /// Whether the notes' own screen takes the place of reading and the files.
    pub fn covers(&self) -> bool {
        matches!(self.mode, Mode::List(_) | Mode::Write(_) | Mode::Preview { .. } | Mode::Original { .. })
    }

    pub fn next_frame(&self) -> Option<std::time::Duration> {
        match &self.mode {
            Mode::Original { source, .. } => source.view.as_ref().ok()?.next_frame(),
            _ => None,
        }
    }

    /// Draws what the notes show: their list or the note being written, which take the screen,
    /// or the question over the hints when closing. Reading and the files are drawn first
    /// unless the notes cover them.
    pub fn draw(
        &mut self,
        screen: &mut Screen,
        reader: Option<&mut Reader>,
        saved: bool,
        comparison: &Comparison,
        files: &ComparedFiles,
    ) {
        if let Some(text) = self.to_copy.take() {
            screen.copy(&text);
        }
        match &mut self.mode {
            Mode::Read | Mode::Pick => {}
            Mode::List(list) => {
                let earlier: Vec<bool> =
                    self.anchors.iter().map(|a| !files.files.iter().any(|f| a.attached(comparison, f))).collect();
                list.draw_earlier(screen, &self.notes, &earlier, true);
            }
            Mode::Write(_) => self.draw_writing(screen, reader),
            Mode::Preview { view, .. } => view.draw(screen),
            Mode::Original { list, source } => {
                let Chosen::Note(note) = list.chosen else { unreachable!() };
                source.draw(screen, &self.anchors[note]);
            }
            Mode::Leaving => {
                if screen.h == 0 {
                    return;
                }
                let (y, waiting) = (screen.h - 1, self.waiting());
                let notes = if waiting == 1 { "note was" } else { "notes were" };
                let ask = if saved {
                    "Unsaved note changes. y discard · Esc stay, then s save".to_owned()
                } else {
                    format!("{waiting} {notes} not copied. y close anyway · Esc stay, then s save")
                };
                screen.put(0, y, screen.w, &" ".repeat(screen.w), Style::PLAIN);
                screen.put_fit(1, y, screen.w.saturating_sub(2), &ask, Style::PLAIN);
            }
        }
    }

    fn draw_writing(&mut self, screen: &mut Screen, reader: Option<&mut Reader>) {
        let Mode::Write(writing) = &mut self.mode else { return };
        let width = screen.w.saturating_sub(2);
        writing.width = width;
        let text_rows = writing.draft.height(width).clamp(1, DRAFT_ROWS);
        let panel = (text_rows + 2).min(screen.h);
        let left = if panel >= 3 { panel - 1 } else { panel };
        let (path, place) = match &mut writing.about {
            About::Picked { anchor, picked, .. } => {
                if let Some(reader) = reader {
                    screen.above(left, |screen| reader.draw(screen));
                }
                (plain(&anchor.file.path), notes::place(picked.kept, picked.removed))
            }
            About::Listed { note, list } => {
                screen.above(left, |screen| list.draw(screen, &self.notes));
                (self.notes[*note].path.clone(), self.notes[*note].place())
            }
        };
        let top = screen.h - panel;
        let text_at = top + usize::from(panel >= 3);
        if panel >= 3 {
            screen.put(0, top, screen.w, &" ".repeat(screen.w), Style::PLAIN);
            list::put_place(screen, (1, top), width, "Note on ", &path, &place, Style::PLAIN.bold());
            screen.wash(0, top, screen.w, Wash::Bar);
        }
        let hint = usize::from(panel >= 2);
        writing.draft.draw(screen, 1, text_at, width, screen.h - text_at - hint);
        if hint == 1 && writing.discarding {
            screen.put_fit(1, screen.h - 1, width, "Discard this note? y discard · n keep writing", Style::PLAIN);
        } else if hint == 1 {
            help::draw_hint(screen, "Enter keep for review", &["^N new line", "^Y copy now"], "Esc cancel");
        }
    }

    pub fn help(&self) -> Option<Page> {
        use help::{heading, key, note};
        Some(match self.mode {
            Mode::Read | Mode::Leaving => return None,
            Mode::Pick => Page::new(vec![
                heading("Lines for a note"),
                key("↑↓   ", "move (k j)"),
                key("n N  ", "next/prev change"),
                key("v    ", "range start/end"),
                key("Enter", "write the note"),
                key("Esc  ", "back to reading"),
                note("A removed line is on"),
                note("the merge base's side."),
            ]),
            Mode::Write(_) => Page::new(vec![
                heading("Writing a note"),
                key("Enter", "keep for review"),
                key("^Y   ", "copy this one now"),
                key("^N   ", "new line"),
                key("Esc  ", "cancel"),
                note("Copying one note"),
                note("leaves the others."),
            ]),
            Mode::List(_) => Page::new(vec![
                heading("Notes"),
                key("↑↓   ", "choose (k j)"),
                key("o    ", "original source"),
                key("v    ", "read full preview"),
                key("y    ", "copy the choice"),
                key("e    ", "edit (Enter)"),
                key("d    ", "remove"),
                key("Esc  ", "back"),
                note("A copy goes to the"),
                note("terminal's clipboard"),
                note("with the commits the"),
                note("note was written on."),
                note("Milo sends nothing:"),
                note("paste it. From the"),
                note("file list, s saves"),
                note("the tip and notes."),
            ]),
            Mode::Preview { .. } => {
                Page::new(vec![heading("Feedback preview"), key("↑↓", "scroll"), key("Esc", "back to notes")])
            }
            Mode::Original { ref source, list } => {
                let Chosen::Note(at) = list.chosen else { unreachable!() };
                let mut rows = vec![heading("Original source"), key("Esc", "back to same note")];
                if self.anchors[at].spans.len() > 1 {
                    rows.push(key("Tab", "other diff side"));
                }
                match &source.view {
                    Ok(reader) => {
                        rows.push(note("Read-only snapshot."));
                        let mut page = reader.help();
                        page.lead(rows);
                        page
                    }
                    Err(_) => {
                        rows.push(key("↑↓", "scroll saved quote"));
                        Page::new(rows)
                    }
                }
            }
        })
    }
}
