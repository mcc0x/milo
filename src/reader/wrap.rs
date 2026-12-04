//! Soft wraps index display text without changing source rows or byte offsets.

use std::collections::HashMap;
use std::ops::Range;

use super::{Body, Reader, Source, Text};
use crate::diff::Line;
use crate::pane::After;
use crate::syntax::{Span, State};
use crate::width::char_width;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Wrap {
    pub(super) enabled: bool,
    pub(super) column: usize,
}

pub(super) struct Layout {
    width: usize,
    pub(super) total: usize,
    splits: Vec<Split>,
    colours: HashMap<usize, Vec<Span>>,
}

struct Split {
    line: usize,
    first: usize,
    count: usize,
    points: Vec<Point>,
}

#[derive(Clone, Copy, Default)]
struct Point {
    byte: usize,
    column: usize,
}

pub(super) struct Fragment {
    pub(super) line: usize,
    pub(super) bytes: Range<usize>,
    pub(super) column: usize,
}

impl Layout {
    fn new(lines: &[Line], width: usize) -> Self {
        let mut total = 0;
        let mut splits = Vec::new();
        for (line, text) in lines.iter().enumerate() {
            if text.width <= width {
                total += 1;
                continue;
            }
            // When every byte is one cell the splits need no offset table.
            let (points, count) = if text.text.len() == text.width {
                (Vec::new(), text.width.div_ceil(width))
            } else {
                let mut points = vec![Point::default()];
                let mut column = 0;
                for (byte, ch) in text.text.char_indices() {
                    let cells = char_width(ch);
                    if cells > 0
                        && column > points.last().unwrap().column
                        && column - points.last().unwrap().column + cells > width
                    {
                        points.push(Point { byte, column });
                    }
                    column += cells;
                }
                let count = points.len();
                (points, count)
            };
            splits.push(Split { line, first: total, count, points });
            total += count;
        }
        Self { width, total, splits, colours: HashMap::new() }
    }

    fn row(&self, line: usize, column: usize) -> usize {
        let i = self.splits.partition_point(|split| split.line < line);
        if let Some(split) = self.splits.get(i).filter(|split| split.line == line) {
            let part = if split.points.is_empty() {
                (column / self.width).min(split.count - 1)
            } else {
                split.points.partition_point(|point| point.column <= column) - 1
            };
            return split.first + part;
        }
        self.splits[..i].last().map_or(line, |split| split.first + split.count + (line - split.line - 1))
    }

    pub(super) fn fragment(&self, lines: &[Line], row: usize) -> Fragment {
        let i = self.splits.partition_point(|split| split.first <= row);
        let line = if let Some(split) = self.splits[..i].last() {
            let part = row - split.first;
            if part < split.count {
                let text = &lines[split.line].text;
                let start = split.points.get(part).copied().unwrap_or_else(|| {
                    let column = part * self.width;
                    Point { byte: column, column }
                });
                let end = if split.points.is_empty() {
                    (start.byte + self.width).min(text.len())
                } else {
                    split.points.get(part + 1).map_or(text.len(), |point| point.byte)
                };
                return Fragment { line: split.line, bytes: start.byte..end, column: start.column };
            }
            split.line + 1 + (part - split.count)
        } else {
            row
        };
        Fragment { line, bytes: 0..lines[line].text.len(), column: 0 }
    }

    pub(super) fn viewport(&self, top: usize, rows: usize) -> Range<usize> {
        let start = top.min(self.total.saturating_sub(rows.max(1)));
        start..(start + rows).min(self.total)
    }
}

impl Text {
    pub(super) fn layout(&mut self, width: usize) -> &Layout {
        if self.wrapped.as_ref().is_none_or(|layout| layout.width != width) {
            let mut layout = if self.widest > width {
                Layout::new(&self.lines, width)
            } else {
                Layout { width, total: self.lines.len(), splits: Vec::new(), colours: HashMap::new() }
            };
            if let Some(previous) = self.wrapped.take() {
                layout.colours = previous.colours;
            }
            self.wrapped = Some(layout);
        }
        self.wrapped.as_ref().unwrap()
    }

    pub(super) fn keep_wrap_colours(&mut self, lines: Range<usize>) {
        self.wrapped.as_mut().unwrap().colours.retain(|line, _| lines.contains(line));
    }

    pub(super) fn wrapped_line(&mut self, line: usize) -> (&Line, &[Span]) {
        let Some(lang) = self.lang else { return (&self.lines[line], &[]) };
        let spans = self.wrapped.as_mut().unwrap().colours.entry(line).or_insert_with(|| {
            let at = self.starts.partition_point(|(at, _)| *at <= line);
            let state = self.starts[..at].last().map_or(&State::Code, |(_, state)| state);
            let text = &self.lines[line].text;
            let mut spans = Vec::new();
            lang.scan_shown(text, text.len(), state, &mut spans);
            spans
        });
        (&self.lines[line], spans)
    }
}

impl Reader {
    pub(super) fn toggle_wrap(&mut self) -> After {
        if !self.wrap_available() {
            return After::Ignored;
        }
        self.wrap.enabled = !self.wrap.enabled;
        self.wrap.column = if self.wrap.enabled { self.pan } else { 0 };
        if self.wrap.enabled
            && self.rows > 0
            && let Body::Text(text) = &mut self.body
        {
            text.layout(self.columns + usize::from(self.columns < 2));
        }
        self.clear_change();
        self.clear_hits();
        After::Stay
    }

    pub(super) fn wrap_available(&self) -> bool {
        !matches!(self.source, Source::Handed(_) | Source::Committed { since: Some(_), .. })
            && !self.review.is_compact()
            && !self
                .path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
            && matches!(&self.body, Body::Text(text) if !text.lines.is_empty() && text.changes.is_empty())
    }

    pub(super) fn wrapping(&self) -> bool {
        self.wrap.enabled && self.wrap_available()
    }

    pub(super) fn wrap_top(&self, layout: &Layout) -> usize {
        layout.row(self.top, self.wrap.column)
    }

    pub(super) fn wrap_reveal(&self, layout: &Layout, line: usize, columns: Range<usize>) -> usize {
        let start = layout.row(line, columns.start);
        let end = layout.row(line, columns.end.saturating_sub(1).max(columns.start));
        start.saturating_sub(self.lead()).max((end + 1).saturating_sub(self.rows).min(start))
    }

    pub(super) fn reveal_wrapped(&mut self, line: usize, columns: Range<usize>) {
        let Body::Text(text) = &self.body else { return };
        let Some(layout) = &text.wrapped else {
            self.set_source_top(line.saturating_sub(self.lead()));
            return;
        };
        let line = line.min(text.lines.len() - 1);
        self.set_wrap_top(self.wrap_reveal(layout, line, columns));
    }

    pub(super) fn set_wrap_top(&mut self, row: usize) {
        let Body::Text(text) = &self.body else { return };
        let Some(layout) = &text.wrapped else { return };
        let at = layout.fragment(&text.lines, layout.viewport(row, self.rows).start);
        self.top = at.line;
        self.wrap.column = at.column;
    }

    pub(super) fn scroll_wrap(&mut self, delta: isize) {
        if delta == 0 {
            return;
        }
        let Body::Text(text) = &self.body else { return };
        if let Some(layout) = &text.wrapped {
            let at = self.wrap_top(layout);
            let next = layout.viewport(at.saturating_add_signed(delta), self.rows).start;
            if next != at {
                self.set_wrap_top(next);
                self.clear_change();
            }
        }
    }
}
