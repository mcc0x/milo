use std::ops::Range;

use super::{Body, Reader};
use crate::diff::{Line, LineKind};
use crate::keys::{Direction, Key};
use crate::pane::After;
use crate::screen::{Screen, Style};
use crate::ui::FAINT;
use crate::width::{byte_at_col, str_width};

const QUERY_LIMIT: usize = 1024;

#[derive(Default)]
pub(super) struct Find {
    query: String,
    result: Option<Option<Hit>>,
}

pub(super) struct Hit {
    pub(super) row: usize,
    byte: usize,
    pub(super) columns: Range<usize>,
    number: u32,
}

impl Hit {
    pub(super) fn pan(&self, original: usize, width: usize) -> usize {
        if self.columns.start < original || self.columns.end > original.saturating_add(width) {
            self.columns.end.saturating_sub(width).min(self.columns.start)
        } else {
            original
        }
    }
}

impl Find {
    pub(super) fn hit(&self) -> Option<&Hit> {
        self.result.as_ref()?.as_ref()
    }

    fn extend(&mut self, text: impl Iterator<Item = char>) -> After {
        let before = self.query.len();
        for ch in text.take_while(|ch| !ch.is_control() || *ch == '\t') {
            if self.query.len() + ch.len_utf8() > QUERY_LIMIT {
                break;
            }
            self.query.push(ch);
        }
        if self.query.len() == before { After::Ignored } else { After::Stay }
    }

    fn search(&mut self, lines: &[Line], top: usize, direction: Direction) {
        let (row, byte) = self.hit().map_or((top.min(lines.len() - 1), 0), |hit| {
            let byte = match direction {
                Direction::Next => hit.byte + self.query.chars().next().map_or(0, char::len_utf8),
                Direction::Previous => hit.byte,
            };
            (hit.row, byte)
        });
        self.result = Some(locate(lines, &self.query, row, byte, direction));
    }

    pub(super) fn refresh(&mut self, lines: &[Line], top: usize) {
        if let Some(result) = &mut self.result {
            let still_here = result.as_ref().and_then(|hit| {
                let line = lines.get(hit.row)?;
                (line.kind != LineKind::Del
                    && line.number == hit.number
                    && line.source().get(hit.byte..)?.starts_with(&self.query))
                .then(|| hit_at(line, hit.row, hit.byte, self.query.len()))
            });
            *result = still_here.or_else(|| locate(lines, &self.query, top.min(lines.len() - 1), 0, Direction::Next));
        }
    }

    pub(super) fn draw(&self, s: &mut Screen, y: usize) {
        match &self.result {
            None => {
                let hint = "↵ Find · Esc";
                let room = s.w.saturating_sub(1);
                let right = if room >= 24 { room - s.put_right(room, y, hint, FAINT) - 2 } else { room };
                let x = s.put(1, y, right.saturating_sub(1), "Find: ", Style::PLAIN.bold()) + 1;
                let prompt = self.query.replace('\t', "⇥");
                let width = right.saturating_sub(x);
                let dropped = str_width(&prompt).saturating_sub(width);
                let start = byte_at_col(&prompt, dropped);
                s.put(x, y, width, &prompt[start..], Style::PLAIN);
            }
            Some(Some(hit)) => {
                let status = format!("Line {} · n/N · ↵ keep · Esc", hit.number);
                s.put(1, y, s.w.saturating_sub(1), &status, Style::PLAIN);
            }
            Some(None) => {
                s.put(1, y, s.w.saturating_sub(1), "No match · / retry · Esc", Style::PLAIN);
            }
        }
    }
}

fn hit_at(line: &Line, row: usize, byte: usize, len: usize) -> Hit {
    let start = line.source_column(byte);
    let end = line.source_column(byte + len);
    let columns = if end > start { start..end } else { start.saturating_sub(1)..start.max(1) };
    Hit { row, byte, columns, number: line.number }
}

fn locate(lines: &[Line], query: &str, row: usize, byte: usize, direction: Direction) -> Option<Hit> {
    let line = &lines[row];
    let source = line.source();
    let same = |at| (line.kind != LineKind::Del).then(|| hit_at(line, row, at, query.len()));
    let run = |mut range: Range<usize>, reverse| {
        let matched = |i: usize| {
            let line = &lines[i];
            if line.kind == LineKind::Del {
                return None;
            }
            let at = if reverse { line.source().rfind(query) } else { line.source().find(query) }?;
            Some(hit_at(line, i, at, query.len()))
        };
        if reverse { range.rev().find_map(matched) } else { range.find_map(matched) }
    };
    match direction {
        Direction::Next => source[byte..]
            .find(query)
            .and_then(|at| same(at + byte))
            .or_else(|| run(row + 1..lines.len(), false))
            .or_else(|| run(0..row + 1, false)),
        Direction::Previous => {
            let mut end = (byte + query.len() - 1).min(source.len());
            while !source.is_char_boundary(end) {
                end -= 1;
            }
            source[..end]
                .rfind(query)
                .and_then(same)
                .or_else(|| run(0..row, true))
                .or_else(|| run(row..lines.len(), true))
        }
    }
}

impl Reader {
    pub(super) fn find_available(&self) -> bool {
        !matches!(self.source, super::Source::Handed(_))
            && !self.review.is_compact()
            && (self.markdown_source || self.markdown_body().is_none())
            && matches!(&self.body, Body::Text(text) if text.lines.len() > text.removed as usize)
    }

    pub(super) fn find_key(&mut self, key: Key) -> After {
        let Some(find) = &mut self.find else { return After::Ignored };
        if matches!(key, Key::Esc | Key::Ctrl(b'c')) {
            self.find = None;
            return After::Stay;
        }
        match (find.result.is_some(), key) {
            (false, Key::Char(ch)) => find.extend(std::iter::once(ch)),
            (false, Key::Backspace) if find.query.pop().is_some() => After::Stay,
            (false, Key::Enter) if !find.query.is_empty() => {
                find.search(self.body.lines(), self.top, Direction::Next);
                After::Stay
            }
            (true, Key::Char('/')) => {
                find.result = None;
                After::Stay
            }
            (true, Key::Char('n' | 'N')) if find.hit().is_some() => {
                let direction = if key == Key::Char('n') { Direction::Next } else { Direction::Previous };
                find.search(self.body.lines(), self.top, direction);
                After::Stay
            }
            (true, Key::Enter) if find.hit().is_some() => {
                let hit = find.hit().expect("checked above");
                let row = hit.row;
                let columns = hit.columns.clone();
                let pan = hit.pan(self.pan, self.columns);
                let top = row.saturating_sub(self.lead()).min(self.last_top());
                self.find = None;
                if self.wrapping() {
                    self.reveal_wrapped(row, columns);
                } else {
                    self.top = top;
                }
                self.pan = pan;
                self.review.moved();
                self.clear_change();
                After::Stay
            }
            _ => After::Ignored,
        }
    }

    pub(super) fn paste_find(&mut self, text: Option<&str>) -> After {
        match (&mut self.find, text) {
            (Some(find), Some(text)) if find.result.is_none() => find.extend(text.chars()),
            _ => After::Ignored,
        }
    }
}
