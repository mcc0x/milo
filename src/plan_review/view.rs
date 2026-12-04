use std::fmt::Write as _;
use std::ops::Range;

use super::model::{Note, Snapshot};
use crate::diff::matches;
use crate::keys::Key;
use crate::review::compose;
use crate::screen::{Screen, Style};
use crate::ui::{ADD, DEL, FAINT, HEADING};

pub(super) struct TextView {
    lines: Vec<(String, Style)>,
    wrapped: Vec<(usize, Range<usize>)>,
    width: usize,
    top: usize,
    shown: usize,
}

impl TextView {
    pub fn new(lines: Vec<(String, Style)>) -> Self {
        Self { lines, wrapped: Vec::new(), width: 0, top: 0, shown: 0 }
    }

    pub fn plain(text: &str) -> Self {
        Self::new(text.lines().map(|line| (line.to_owned(), Style::PLAIN)).collect())
    }

    pub fn draw(&mut self, screen: &mut Screen, y: usize, height: usize) {
        self.layout(screen.w.saturating_sub(2).max(1), height);
        self.paint(screen, y, None);
    }

    fn layout(&mut self, width: usize, height: usize) {
        if self.width != width {
            let anchor = self.wrapped.get(self.top).map_or((0, 0), |(line, span)| (*line, span.start));
            self.wrapped.clear();
            for (i, (line, _)) in self.lines.iter().enumerate() {
                self.wrapped.extend(compose::rows(line, width).into_iter().map(|span| (i, span)));
            }
            self.top = self.wrapped.partition_point(|(line, span)| (*line, span.start) <= anchor).saturating_sub(1);
            self.width = width;
        }
        self.shown = height;
        self.top = self.top.min(self.last_top());
    }

    fn visible(&self) -> &[(usize, Range<usize>)] {
        &self.wrapped[self.top..(self.top + self.shown).min(self.wrapped.len())]
    }

    fn shows(&self, group: &Range<usize>) -> bool {
        let visible = self.visible();
        matches!((visible.first(), visible.last()), (Some((first, _)), Some((last, _)))
            if *last >= group.start && *first < group.end)
    }

    fn paint(&self, screen: &mut Screen, y: usize, marked: Option<&Range<usize>>) {
        for (offset, (line, span)) in self.visible().iter().enumerate() {
            let (text, style) = &self.lines[*line];
            if marked.is_some_and(|group| group.contains(line)) {
                screen.put(0, y + offset, 1, ">", HEADING);
            }
            screen.put(1, y + offset, self.width, &text[span.clone()], *style);
        }
        crate::ui::thumb(screen, screen.w - 1, y, self.shown, self.wrapped.len(), self.top);
    }

    fn seek(&mut self, line: usize) {
        self.top = self.wrapped.partition_point(|(i, _)| *i < line).min(self.last_top());
    }

    fn last_top(&self) -> usize {
        self.wrapped.len().saturating_sub(self.shown.max(1))
    }

    pub fn scroll(&mut self, key: Key) -> bool {
        let top = match key {
            Key::Home | Key::Char('g') => 0,
            Key::End | Key::Char('G') => self.last_top(),
            _ => {
                let Some(delta) = crate::ui::selection_delta(key, self.shown) else { return false };
                self.top.saturating_add_signed(delta).min(self.last_top())
            }
        };
        let moved = self.top != top;
        self.top = top;
        moved
    }
}

pub(super) struct ChangesView {
    view: TextView,
    groups: Vec<Range<usize>>,
    active: usize,
    opened: bool,
}

impl ChangesView {
    pub fn draw(&mut self, screen: &mut Screen, y: usize, height: usize) {
        let keep_active = self.groups.get(self.active).is_some_and(|group| self.view.shows(group));
        self.view.layout(screen.w.saturating_sub(2).max(1), height);
        if !self.opened {
            if let Some(first) = self.groups.first() {
                self.view.seek(first.start);
            }
            self.opened = true;
        }
        if let Some(group) = self.groups.get(self.active)
            && !self.view.shows(group)
        {
            if keep_active {
                self.view.seek(group.start);
            } else if let Some((first, _)) = self.view.visible().first() {
                let next_visible = self.groups.partition_point(|group| group.end <= *first);
                if self.groups.get(next_visible).is_some_and(|group| self.view.shows(group)) {
                    self.active = next_visible;
                }
            }
        }
        self.view.paint(screen, y, self.groups.get(self.active));
    }

    pub fn position(&self) -> Option<(usize, usize)> {
        (!self.groups.is_empty()).then_some((self.active + 1, self.groups.len()))
    }

    pub fn jump(&mut self, next: bool) -> Option<&'static str> {
        if self.groups.is_empty() || !self.opened {
            return None;
        }
        let target = if next { Some(self.active + 1) } else { self.active.checked_sub(1) };
        let Some((i, group)) = target.and_then(|i| self.groups.get(i).map(|group| (i, group))) else {
            return Some(if next { "Last change" } else { "First change" });
        };
        self.active = i;
        self.view.seek(group.start);
        Some("")
    }

    pub fn scroll(&mut self, key: Key) -> bool {
        self.view.scroll(key)
    }
}

pub(super) fn line(raw: &str) -> &str {
    raw.strip_suffix("\r\n").or_else(|| raw.strip_suffix('\n')).unwrap_or(raw)
}

pub(super) fn shown_line(raw: &str) -> String {
    line(raw).replace('\t', "    ").replace('\u{feff}', "[BOM]")
}

pub(super) fn place(range: &Range<usize>) -> String {
    if range.len() == 1 { format!("Line {}", range.end) } else { format!("Lines {}–{}", range.start + 1, range.end) }
}

pub(super) fn quote(out: &mut String, raw: &str) {
    for row in raw.split_inclusive('\n') {
        let _ = writeln!(out, "> {}", line(row));
    }
}

pub(super) fn note(out: &mut String, snapshot: &Snapshot, note: &Note) {
    let _ = writeln!(out, "{}\n", place(&note.lines));
    quote(out, snapshot.passage(note.lines.clone()).expect("saved note has a valid passage"));
    let _ = writeln!(out, "\n{}\n", note.text);
}

pub(super) fn changes(old: &Snapshot, new: &Snapshot, label: &str) -> ChangesView {
    let mut display = vec![
        (format!("{label}  {}", old.id()), DEL),
        (format!("Open   {}", new.id()), ADD),
        ("− old line   + open line".to_owned(), FAINT),
        (String::new(), FAINT),
    ];
    if old.text == new.text {
        display.push(("Same text; the file was rewritten.".to_owned(), Style::PLAIN));
        return ChangesView { view: TextView::new(display), groups: Vec::new(), active: 0, opened: false };
    }

    let old: Vec<_> = old.text.split_inclusive('\n').collect();
    let new: Vec<_> = new.text.split_inclusive('\n').collect();
    let shorter = old.len().min(new.len());
    let prefix = (0..shorter).take_while(|&i| old[i] == new[i]).count();
    let suffix = (0..shorter - prefix).take_while(|&i| old[old.len() - 1 - i] == new[new.len() - 1 - i]).count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    let middle = matches(old_end - prefix, new_end - prefix, |x, y| (old[prefix + x], new[prefix + y]));
    let (mut x, mut y) = (prefix, prefix);
    let mut groups = Vec::new();
    for (a, b, same) in middle.into_iter().rev().chain([(old_end - prefix, new_end - prefix, 0)]) {
        let (a, b) = (a + prefix, b + prefix);
        if x == a && y == b {
            (x, y) = (a + same, b + same);
            continue;
        }
        if !groups.is_empty() {
            display.push((String::new(), FAINT));
        }
        let start = display.len();
        for (sign, source, range, style) in [('−', &old, x..a, DEL), ('+', &new, y..b, ADD)] {
            for i in range {
                let raw = source[i];
                let ending = if raw.ends_with("\r\n") {
                    " [CRLF]"
                } else if raw.ends_with('\n') {
                    ""
                } else {
                    " [no LF]"
                };
                display.push((format!("{sign} {}  {}{ending}", i + 1, shown_line(raw)), style));
            }
        }
        groups.push(start..display.len());
        (x, y) = (a + same, b + same);
    }
    ChangesView { view: TextView::new(display), groups, active: 0, opened: false }
}
