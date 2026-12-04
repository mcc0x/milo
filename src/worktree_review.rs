//! Branch and path → uncommitted changes → read-only Reader, in one terminal.

#[cfg(test)]
mod tests;

use std::path::Path;

use crate::git::worktrees::review::{Change, Choice, Project, changes};
use crate::help::{self, Page, heading, key};
use crate::keys::Key;
use crate::pane::{After, Pane};
use crate::reader::Reader;
use crate::screen::{Screen, Style, Wash};
use crate::ui::{self, FAINT, HEADING};

pub(crate) struct Picker {
    project: Project,
    choices: Vec<Choice>,
    tree: usize,
    files: Option<Vec<Change>>,
    file: usize,
    reader: Option<Reader>,
    shown: usize,
    message: Option<&'static str>,
}

fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

impl Picker {
    pub fn open(dir: &Path) -> Result<Self, &'static str> {
        let project = Project::open(dir)?;
        let choices = project.choices()?;
        let tree = choices.iter().position(|choice| choice.here).unwrap_or_default();
        Ok(Self { project, choices, tree, files: None, file: 0, reader: None, shown: 0, message: None })
    }

    fn enter(&mut self) -> Result<(), &'static str> {
        let choice = self.choices.get(self.tree).ok_or("No worktree selected.")?;
        match &self.files {
            None => {
                self.files = Some(self.project.read(choice, changes)?);
                self.file = 0;
            }
            Some(files) => {
                if let Some(change) = files.get(self.file) {
                    self.reader = Some(self.project.read(choice, |repo| Reader::worktree_change(repo, change))?);
                }
            }
        }
        Ok(())
    }

    fn refresh(&mut self) -> Result<(), &'static str> {
        if self.files.is_some() {
            let choice = &self.choices[self.tree];
            self.files = None;
            let files = self.project.read(choice, changes)?;
            self.file = self.file.min(files.len().saturating_sub(1));
            self.files = Some(files);
        } else {
            let choices = self.project.choices()?;
            self.tree = self
                .choices
                .get(self.tree)
                .and_then(|selected| choices.iter().position(|choice| choice.path() == selected.path()))
                .unwrap_or_default();
            self.choices = choices;
        }
        Ok(())
    }

    fn draw_list(&mut self, s: &mut Screen) {
        s.clear();
        let room = s.w.saturating_sub(2);
        let choice = self.choices.get(self.tree);
        let (title, selected, total) = match &self.files {
            Some(files) => (
                format!("Changes · {}", choice.map_or_else(String::new, |c| visible(c.branch()))),
                self.file,
                files.len(),
            ),
            None => ("Local worktrees".into(), self.tree, self.choices.len()),
        };
        ui::section_heading(s, 0, room, &title);
        if let Some(choice) = choice {
            s.put_middle(1, 1, room, &visible(&choice.path().to_string_lossy()), FAINT);
        }
        let body = 3;
        self.shown = s.h.saturating_sub(body + 2);
        let start = ui::selection_start(selected, total, self.shown);
        for at in (start..total).take(self.shown) {
            let y = body + at - start;
            let cursor = if at == selected { "›" } else { " " };
            s.put(1, y, 1, cursor, HEADING);
            let (label, detail) = if let Some(files) = &self.files {
                let f = &files[at];
                (format!("{:<9} {}", f.layer.label(), f.kind), visible(&f.path))
            } else {
                let c = &self.choices[at];
                let state = c.unavailable().or(c.here.then_some("here")).map(|s| format!(" ({s})")).unwrap_or_default();
                (format!("{}{state}", visible(c.branch())), visible(&c.path().to_string_lossy()))
            };
            let used = s.put_fit(3, y, room.saturating_sub(2), &label, HEADING);
            s.put_middle(
                5 + used,
                y,
                room.saturating_sub(4 + used),
                &detail,
                if self.files.is_some() { Style::PLAIN } else { FAINT },
            );
            if at == selected {
                s.wash(0, y, s.w, Wash::Bar);
            }
        }
        if total == 0 {
            s.put_fit(
                1,
                body,
                room,
                if self.files.is_some() { "Clean · no uncommitted changes." } else { "No local worktrees." },
                Style::PLAIN,
            );
        }
        if let Some(message) = self.message {
            s.put_fit(1, s.h.saturating_sub(2), room, message, HEADING);
        }
        let (open, back) =
            if self.files.is_some() { ("Enter read", "Esc worktrees") } else { ("Enter changes", "q quit") };
        help::draw_hint(s, open, &["↑↓ select", "r refresh", back], "? help");
    }
}

impl Pane for Picker {
    fn draw(&mut self, s: &mut Screen) {
        if let Some(reader) = &mut self.reader {
            s.above(1, |s| reader.draw(s));
            let choice = &self.choices[self.tree];
            let layer = self.files.as_ref().unwrap()[self.file].layer;
            let text = format!(
                "{} · {} · {}",
                layer.label(),
                visible(choice.branch()),
                visible(&choice.path().to_string_lossy())
            );
            s.put_middle(1, s.h.saturating_sub(1), s.w.saturating_sub(2), &text, HEADING);
        } else {
            self.draw_list(s);
        }
    }

    fn editing(&self) -> bool {
        self.reader.as_ref().is_some_and(Pane::editing)
    }

    fn paste(&mut self, text: Option<&str>) -> After {
        self.reader.as_mut().map_or(After::Ignored, |reader| reader.paste(text))
    }

    fn help(&self) -> Page {
        if let Some(reader) = &self.reader {
            return reader.help();
        }
        let mut rows = vec![
            heading("Worktree review"),
            key("↑↓ j k", "select"),
            key("Enter", "changes / read"),
            key("r", "refresh list"),
            key("Esc q", "back / quit"),
        ];
        if self.files.is_some() {
            rows.extend([
                heading("Changes"),
                key("M", "modified"),
                key("A D", "added / deleted"),
                key("T", "type changed"),
                key("?", "untracked file"),
                key("U", "unresolved conflict"),
            ]);
        }
        Page::new(rows)
    }

    fn key(&mut self, key: Key) -> After {
        if let Some(reader) = &mut self.reader {
            return match reader.key(key) {
                After::Leave => {
                    self.reader = None;
                    After::Stay
                }
                after => after,
            };
        }
        if let Some(delta) = ui::selection_delta(key, self.shown) {
            let (cursor, len) = match &self.files {
                Some(files) => (&mut self.file, files.len()),
                None => (&mut self.tree, self.choices.len()),
            };
            *cursor = cursor.saturating_add_signed(delta).min(len.saturating_sub(1));
            self.message = None;
            return After::Stay;
        }
        match key {
            Key::Enter => self.message = self.enter().err(),
            Key::Char('r') => self.message = self.refresh().err(),
            Key::Esc | Key::Char('q') => {
                if self.files.take().is_none() {
                    return After::Leave;
                }
                self.message = None;
            }
            _ => return After::Ignored,
        }
        After::Stay
    }
}
