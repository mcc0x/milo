use std::ops::Range;

use super::notes::COPY_LIMIT;
use crate::help;
use crate::keys::Key;
use crate::pane::After;
use crate::screen::{Screen, Style};
use crate::ui::{FAINT, HEADING};
use crate::width::{char_width, str_width};

pub(crate) struct Preview {
    text: String,
    rows: Vec<Range<usize>>,
    width: usize,
    height: usize,
    top: usize,
}

impl Preview {
    pub fn new(text: String) -> Self {
        Self { text, rows: Vec::new(), width: 0, height: 0, top: 0 }
    }

    fn wrap(&mut self, width: usize) {
        let anchor = self.rows.get(self.top).map_or(0, |row| row.start);
        self.rows.clear();
        let (mut start, mut used) = (0, 0);
        for (at, ch) in self.text.char_indices() {
            if ch == '\n' {
                self.rows.push(start..at);
                (start, used) = (at + 1, 0);
            } else {
                let wide = char_width(ch);
                if used > 0 && used + wide > width && wide > 0 {
                    self.rows.push(start..at);
                    (start, used) = (at, 0);
                }
                used += wide;
            }
        }
        if start < self.text.len() {
            self.rows.push(start..self.text.len());
        }
        self.width = width;
        self.top = self.rows.partition_point(|row| row.start <= anchor).saturating_sub(1);
    }

    fn last_top(&self) -> usize {
        self.rows.len().saturating_sub(self.height.max(1))
    }

    pub fn key(&mut self, key: Key) -> After {
        let Some(delta) = key.rows(self.height) else { return After::Ignored };
        let top = self.top.saturating_add_signed(delta).min(self.last_top());
        if top == self.top {
            return After::Ignored;
        }
        self.top = top;
        After::Stay
    }

    pub fn draw(&mut self, s: &mut Screen) {
        self.draw_as(s, "Feedback preview", &["PgUp/PgDn", "? help"]);
    }

    pub(crate) fn draw_as(&mut self, s: &mut Screen, title: &str, hints: &[&str]) {
        s.clear();
        if s.w == 0 || s.h == 0 {
            return;
        }
        let margin = usize::from(s.w >= 4);
        let width = s.w - 2 * margin;
        let warning = self.text.len() > COPY_LIMIT && s.h >= 4;
        let body = 1 + usize::from(warning);
        self.height = s.h.saturating_sub(body + 1);
        if self.width != width {
            self.wrap(width);
        }
        self.top = self.top.min(self.last_top());
        let used = s.put_fit(margin, 0, width, title, HEADING);
        if self.height > 0 {
            let end = (self.top + self.height).min(self.rows.len());
            let place = format!("{}–{end} of {}", self.top + 1, self.rows.len());
            if used + 2 + str_width(&place) <= width {
                s.put_right(s.w - margin, 0, &place, FAINT);
            }
        }
        if warning {
            s.put_fit(margin, 1, width, "Too long to copy at once", FAINT);
        }
        for (y, row) in self.rows.iter().skip(self.top).take(self.height).enumerate() {
            s.put(margin, body + y, width, &self.text[row.clone()], Style::PLAIN);
        }
        if s.h >= 2 {
            help::draw_hint(s, "↑↓ scroll", hints, "Esc notes");
        }
    }
}
