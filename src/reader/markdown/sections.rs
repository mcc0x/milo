use super::{Document, Matches, Preview};
use crate::help::{Page, heading, key};
use crate::keys::Key;
use crate::pane::After;
use crate::screen::{Screen, Style};
use crate::ui::{self, FAINT};
use crate::width::str_width;

pub(in crate::reader) const OPEN: Key = Key::Char('s');
pub(in crate::reader) const HINT: &str = "s sections";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Heading {
    pub(super) block: usize,
    pub(super) level: usize,
}

impl Heading {
    fn title(self, doc: &Document) -> &str {
        doc.key(self.block).1
    }

    fn line(self, doc: &Document) -> usize {
        let at = doc.sources.partition_point(|source| source.position.0 < self.block);
        doc.sources[at].line
    }
}

pub(super) struct Picker {
    selected: Option<usize>,
    top: usize,
    rows: usize,
}

impl Picker {
    pub(super) fn update(&mut self, old: &Document, new: &Document, matches: &Matches) {
        self.selected = self.selected.and_then(|selected| {
            let before = old.headings[selected];
            let same = |doc: &Document, heading: Heading| {
                heading.level == before.level && heading.title(doc) == before.title(old)
            };
            let block = matches.exact(before.block, old, new)?;
            let at = new.headings.binary_search_by_key(&block, |heading| heading.block).ok()?;
            if !same(new, new.headings[at]) {
                return None;
            }
            let count = |doc: &Document| doc.headings.iter().filter(|&&heading| same(doc, heading)).count();
            (count(old) == count(new)).then_some(at)
        });
    }

    fn visible_selection(&self, len: usize) -> Option<usize> {
        self.selected.filter(|&index| index < len)
    }

    fn draw(&mut self, s: &mut Screen, doc: &Document, len: usize) {
        s.clear();
        self.rows = s.h.saturating_sub(1 + usize::from(s.h >= 3));
        s.put_fit(0, 0, s.w, if s.w >= 15 { "Jump to section" } else { "Sections" }, Style::PLAIN.bold());
        if self.rows == 0 || s.w == 0 {
            return;
        }
        let selected = self.visible_selection(len);
        self.top = self.top.min(len.saturating_sub(self.rows));
        if let Some(at) = selected {
            self.top = self.top.clamp(at.saturating_sub(self.rows - 1), at);
        }
        if len == 0 {
            s.put_fit(0, 1, s.w, "No headings in this preview.", FAINT);
        }
        let width = s.w - usize::from(s.w > 1 && len > self.rows);
        for (row, &item) in doc.headings[..len].iter().skip(self.top).take(self.rows).enumerate() {
            item.draw(s, row + 1, width, selected == Some(self.top + row), doc);
        }
        ui::thumb(s, width, 1, self.rows, len, self.top);
        if s.h >= 3 {
            let hint = match (selected, len, s.w) {
                (_, 0, _) => "Esc back",
                (None, _, 34..) => "Choose again  ·  ↑↓ move  Esc back",
                (None, _, _) => "Choose ↑↓ · Esc",
                (Some(_), _, 34..) => "↑↓ move  Enter jump  Esc back  ?",
                _ => "↑↓  Enter  Esc",
            };
            s.put_fit(0, s.h - 1, s.w, hint, FAINT);
        }
    }
}

impl Heading {
    fn draw(self, s: &mut Screen, y: usize, width: usize, selected: bool, doc: &Document) {
        let style = if selected { Style::PLAIN.reverse() } else { Style::PLAIN };
        s.put(0, y, 1, if selected { "›" } else { " " }, style);
        let number = (self.line(doc) + 1).to_string();
        let label = if width >= 24 { format!("line {number}") } else { number };
        let tag = if width >= str_width(&label) + 5 { width - str_width(&label) } else { width };
        let room = tag.saturating_sub(if tag < width { 3 } else { 2 });
        let indent = (self.level - 1).min(room / 3);
        let title = self.title(doc);
        s.put_fit(2 + indent, y, room - indent, if title.is_empty() { "(untitled)" } else { title }, style);
        if tag < width {
            s.put(tag, y, width - tag, &label, if selected { style } else { FAINT });
        }
    }
}

impl Preview {
    pub(in crate::reader) fn sections_open(&self) -> bool {
        self.sections.is_some()
    }

    pub(in crate::reader) fn open_sections(&mut self) {
        let block = self.top_row().map_or(0, |row| row.block);
        let headings = &self.doc.headings[..self.reachable_headings()];
        let at = headings.partition_point(|heading| heading.block <= block).saturating_sub(1);
        self.sections = Some(Picker { selected: (!headings.is_empty()).then_some(at), top: 0, rows: self.height });
    }

    pub(in crate::reader) fn close_sections(&mut self) {
        self.sections = None;
    }

    fn reachable_headings(&self) -> usize {
        if self.layout.trimmed {
            self.layout
                .rows
                .last()
                .map_or(0, |row| self.doc.headings.partition_point(|heading| heading.block <= row.block))
        } else {
            self.doc.headings.len()
        }
    }

    pub(in crate::reader) fn draw_sections(&mut self, s: &mut Screen, rows: usize) {
        if s.w != 0 && rows != 0 {
            self.prepare(s.w - usize::from(s.w > 1), rows);
        }
        let len = self.reachable_headings();
        if let Some(picker) = &mut self.sections {
            picker.draw(s, &self.doc, len);
        }
    }

    pub(in crate::reader) fn section_key(&mut self, key: Key) -> After {
        let len = self.reachable_headings();
        let Some(picker) = &mut self.sections else { return After::Ignored };
        match key {
            Key::Esc | Key::Char('q' | 's') => self.close_sections(),
            Key::Enter if picker.rows != 0 => {
                let Some(at) = picker.visible_selection(len) else { return After::Ignored };
                self.go_to_line(self.doc.headings[at].line(&self.doc));
                self.close_sections();
            }
            _ => {
                let Some(delta) = key.rows(picker.rows).filter(|_| len != 0) else { return After::Ignored };
                let at = match delta {
                    isize::MIN => 0,
                    isize::MAX => len - 1,
                    _ => picker
                        .visible_selection(len)
                        .map_or(if delta < 0 { len - 1 } else { 0 }, |at| at.saturating_add_signed(delta).min(len - 1)),
                };
                picker.selected = Some(at);
            }
        }
        After::Stay
    }

    pub(in crate::reader) fn sections_help() -> Page {
        Page::new(vec![
            heading("Jump to section"),
            key("↑↓   ", "choose (k j)"),
            key("PgUp ", "previous page"),
            key("PgDn ", "next page"),
            key("g G  ", "first/last"),
            key("Enter", "jump to heading"),
            key("Esc  ", "back (no jump)"),
        ])
    }
}
