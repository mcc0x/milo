use super::{Body, CHANGE_NOTICE, JumpNotice, Reader, Spot};
use crate::diff::LineKind;
use crate::keys::Key;
use crate::pane::After;
use crate::screen::{Screen, Style};
use crate::ui::FAINT;
use crate::width::str_width;
use std::time::Instant;

const DIGITS: usize = 9;

/// A line number being typed. Nothing is stored beyond the prompt that holds it.
#[derive(Default)]
pub(super) struct Goto {
    digits: String,
    zero: bool,
}

impl Goto {
    fn extend(&mut self, text: impl Iterator<Item = char>) -> After {
        let before = self.digits.len();
        for ch in text.filter(char::is_ascii_digit) {
            if self.digits.len() == DIGITS {
                break;
            }
            self.digits.push(ch);
        }
        self.zero = false;
        if self.digits.len() == before { After::Ignored } else { After::Stay }
    }

    pub(super) fn draw(&self, s: &mut Screen, y: usize) {
        let room = s.w.saturating_sub(1);
        let hint = if self.zero { "Lines start at 1" } else { "↵ Go · Esc" };
        let right = if room >= 9 + self.digits.len() + str_width(hint) + 2 {
            room - s.put_right(room, y, hint, FAINT) - 2
        } else {
            room
        };
        let x = s.put(1, y, right.saturating_sub(1), "Line: ", Style::PLAIN.bold()) + 1;
        s.put(x, y, right.saturating_sub(x), &self.digits, Style::PLAIN);
    }
}

impl Reader {
    pub(super) fn goto_available(&self) -> bool {
        self.find_available()
    }

    pub(super) fn goto_key(&mut self, key: Key, now: Instant) -> After {
        let Some(goto) = &mut self.goto else { return After::Ignored };
        match key {
            Key::Esc | Key::Ctrl(b'c') => {
                self.goto = None;
                After::Stay
            }
            Key::Char(ch) => goto.extend(std::iter::once(ch)),
            Key::Backspace if goto.digits.pop().is_some() => {
                goto.zero = false;
                After::Stay
            }
            Key::Enter if !goto.digits.is_empty() => {
                let Some(spot) = Spot::parse(&goto.digits) else {
                    goto.zero = true;
                    return After::Stay;
                };
                self.goto = None;
                self.go_to(spot, now);
                let last = self
                    .body
                    .lines()
                    .iter()
                    .rev()
                    .find(|line| line.kind != LineKind::Del)
                    .map_or(0, |line| line.number);
                if spot.line > last && matches!(self.body, Body::Text(_)) {
                    self.change_notice =
                        Some((JumpNotice::Said { lead: "", text: "Past the end" }, now + CHANGE_NOTICE));
                }
                After::Stay
            }
            _ => After::Ignored,
        }
    }

    pub(super) fn paste_goto(&mut self, text: Option<&str>) -> After {
        match (&mut self.goto, text) {
            (Some(goto), Some(text)) => goto.extend(text.chars()),
            _ => After::Ignored,
        }
    }
}
