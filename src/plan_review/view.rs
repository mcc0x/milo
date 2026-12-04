use std::fmt::Write as _;
use std::ops::Range;

use super::model::{Note, Snapshot};
use crate::diff::matches;
use crate::keys::Key;
use crate::review::compose;
use crate::screen::{Screen, Style};
use crate::ui::{ADD, DEL, FAINT};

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
        let width = screen.w.saturating_sub(2).max(1);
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
        for (offset, (line, span)) in self.wrapped.iter().skip(self.top).take(height).enumerate() {
            let (text, style) = &self.lines[*line];
            screen.put(1, y + offset, width, &text[span.clone()], *style);
        }
        crate::ui::thumb(screen, screen.w - 1, y, height, self.wrapped.len(), self.top);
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

pub(super) fn changes(old: &Snapshot, new: &Snapshot, label: &str) -> TextView {
    let mut display = vec![
        (format!("{label}  {}", old.id()), DEL),
        (format!("Open   {}", new.id()), ADD),
        ("− old line   + open line".to_owned(), FAINT),
        (String::new(), FAINT),
    ];
    if old.text == new.text {
        display.push(("Same text; the file was rewritten.".to_owned(), Style::PLAIN));
        return TextView::new(display);
    }

    let old: Vec<_> = old.text.split_inclusive('\n').collect();
    let new: Vec<_> = new.text.split_inclusive('\n').collect();
    let shorter = old.len().min(new.len());
    let prefix = (0..shorter).take_while(|&i| old[i] == new[i]).count();
    let suffix = (0..shorter - prefix).take_while(|&i| old[old.len() - 1 - i] == new[new.len() - 1 - i]).count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    let middle = matches(old_end - prefix, new_end - prefix, |x, y| (old[prefix + x], new[prefix + y]));
    let (mut x, mut y) = (prefix, prefix);
    for (a, b, same) in middle.into_iter().rev().chain([(old_end - prefix, new_end - prefix, 0)]) {
        let (a, b) = (a + prefix, b + prefix);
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
        (x, y) = (a + same, b + same);
    }
    TextView::new(display)
}
