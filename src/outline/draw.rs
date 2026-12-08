//! Lays out and draws the project heading and file tree or strip.

use std::ops::Range;
use std::time::Instant;

use crate::git::{GIT_UNAVAILABLE, Kind, PendingFile};
use crate::help;
use crate::icons;
use crate::screen::{self, Screen, Style, Wash};
use crate::tree::{Node, Tree};
use crate::ui::{self, FAINT};
use crate::width::str_width;

use super::attention::{LIVE, PULSE};
use super::{ACTIONS_HINT, NATIVE_HINT, Note, Outline};

/// The shortest pane with room for the project heading.
const HEADING_ROWS: usize = 4;
/// At or below this height a git project shows as a strip of pending files.
const STRIP_ROWS: usize = 7;
/// From this height the last row can show the keys.
const HINT_ROWS: usize = 12;
/// From this outline width each file also says what happened to it.
const WIDE_COLS: usize = 52;
/// Up to a phone's width, the row above the keys names the selected entry.
const SELECTION_COLS: usize = 60;
const GIT_ERROR: &str = "git did not answer";
const FIND: &str = "/ find";
const HELP: &str = "? help";
const COPY_PATHS: &str = "Y copy uncommitted paths";

#[derive(Default)]
pub(super) struct Layout {
    pub(super) strip: bool,
    width: usize,
    body_top: usize,
    pub(super) body_rows: usize,
    /// Actual rows shown, empty when a layout change invalidates the click targets.
    pub(super) tree_rows: Range<usize>,
    /// The actual painted file entries, in column-major order.
    strip_hits: Vec<StripHit>,
    heading: bool,
    hint: bool,
    wide: bool,
    footer_y: Option<usize>,
    find: Range<usize>,
    actions: Range<usize>,
    copy_paths: Range<usize>,
    partial: bool,
}

struct StripHit {
    x: Range<usize>,
    file: usize,
}

impl Layout {
    /// Last column in a strip containing `files` pending files.
    pub(super) fn last_column(&self, files: usize) -> usize {
        files.div_ceil(self.body_rows).saturating_sub(1)
    }

    /// Which row of the visible tree, if any, is under this screen cell.
    pub(super) fn row_at(&self, x: usize, y: usize) -> Option<usize> {
        let offset = y.checked_sub(self.body_top)?;
        (x < self.width && offset < self.tree_rows.len()).then(|| self.tree_rows.start + offset)
    }

    pub(super) fn strip_file_at(&self, x: usize, y: usize) -> Option<usize> {
        let row = y.checked_sub(self.body_top)?;
        if row >= self.body_rows {
            return None;
        }
        self.strip_hits.get(row..)?.iter().step_by(self.body_rows).find(|hit| hit.x.contains(&x)).map(|hit| hit.file)
    }

    pub(super) fn clear_strip_targets(&mut self) {
        self.strip_hits.clear();
    }

    pub(super) fn find_at(&self, x: usize, y: usize) -> bool {
        self.footer_y == Some(y) && self.find.contains(&x)
    }

    pub(super) fn actions_at(&self, x: usize, y: usize) -> bool {
        self.footer_y == Some(y) && self.actions.contains(&x)
    }

    pub(super) fn copy_paths_at(&self, x: usize, y: usize) -> bool {
        self.footer_y == Some(y) && self.copy_paths.contains(&x)
    }

    pub(super) fn hover_span(&self, x: usize, y: usize) -> Option<Range<usize>> {
        if self.actions_at(x, y) {
            Some(self.actions.clone())
        } else if self.find_at(x, y) {
            Some(self.find.clone())
        } else if self.copy_paths_at(x, y) {
            Some(self.copy_paths.clone())
        } else {
            None
        }
    }

    pub(super) fn clear_tree_targets(&mut self) {
        self.tree_rows = 0..0;
        self.footer_y = None;
    }
}

fn arrange(w: usize, h: usize, git: bool, partial: bool) -> Layout {
    let strip = git && h <= STRIP_ROWS;
    if w < 3 || h == 0 {
        return Layout { strip, ..Layout::default() };
    }
    let heading = h >= HEADING_ROWS || partial && h > 1;
    let hint = h >= HINT_ROWS;
    let body_top = usize::from(heading);
    let body_rows = h - body_top - usize::from(hint);
    Layout { strip, width: w, body_top, body_rows, heading, hint, wide: w >= WIDE_COLS, partial, ..Layout::default() }
}

fn draw_partial(s: &mut Screen, width: usize) -> usize {
    let text = match width {
        40.. => "Showing a partial listing",
        25.. => "Partial listing",
        16.. => "Partial",
        _ => "!",
    };
    s.put_right(width - 1, 0, text, ui::DEL)
}

/// Rows to keep between the cursor and the edge of the tree, when possible.
pub(super) fn margin(rows: usize) -> usize {
    2.min(rows.saturating_sub(1) / 2)
}

impl Outline {
    pub(super) fn draw_outline(&mut self, s: &mut Screen, now: Instant) {
        s.clear();
        self.expire(now);
        self.untracked.start_frame();
        let folder_partial = self.listing.truncated || self.listing.unreadable && !self.listing.paths.is_empty();
        let partial = self.repo.paths_incomplete() || folder_partial;
        let mut layout = arrange(s.w, s.h, self.repo.git, partial);
        if layout.strip && self.actions.is_some() {
            self.dismiss_actions();
            self.note = Some((Note::StripFind, now));
        }
        layout.strip_hits = std::mem::take(&mut self.painted.strip_hits);
        layout.clear_strip_targets();
        if layout.width == 0 {
            self.record_layout(layout);
            return;
        }
        if layout.heading {
            self.draw_heading(s, &layout);
        } else if partial {
            // Keep room for a file and the warning when there is only one row.
            layout.width -= draw_partial(s, layout.width) + 1;
            if layout.width < 3 {
                layout.body_rows = 0;
            }
        }
        let git_unavailable = !layout.strip && self.repo.git_unavailable();
        if (self.note_text(layout.strip).is_some() || git_unavailable) && !layout.hint {
            layout.body_rows = layout.body_rows.saturating_sub(1);
        }
        // A narrow tree cuts long names, and below `WIDE_COLS` has no room to
        // say what changed, so the row above the keys says both for the
        // selected entry. There is no wider pane to read them in on a phone.
        // The row is kept while focus is elsewhere, blank like the keys, so
        // the tree does not move under a finger on the tap that focuses it.
        let selection = !layout.strip
            && layout.width <= SELECTION_COLS
            && layout.hint
            && layout.body_rows > 1
            && self.sel < self.tree.rows.len();
        if selection {
            layout.body_rows -= 1;
        }
        if layout.strip {
            self.discover_untracked();
            if layout.body_rows > 0 {
                self.draw_strip(s, &mut layout);
            }
        } else {
            self.draw_tree(s, &mut layout, now);
            self.discover_untracked();
        }
        if selection && self.attention.show_controls() {
            self.draw_selection(s, layout.body_top + layout.body_rows, layout.width);
        }
        if let Some(note) = self.note_text(layout.strip) {
            s.put_fit(1, s.h - 1, layout.width.saturating_sub(2), note, Style::fg(screen::YELLOW));
        } else if git_unavailable {
            s.put_fit(1, s.h - 1, s.w - 2, GIT_UNAVAILABLE, ui::DEL);
        } else if layout.hint && self.attention.show_controls() {
            self.draw_hint(s, &mut layout);
        }
        self.record_layout(layout);
    }

    /// Names the project and branch beside the work that is waiting, if it fits.
    fn draw_heading(&self, s: &mut Screen, layout: &Layout) {
        let width = layout.width;
        let branch = self.repo.branch();
        let name_width = ui::project_heading_width(&self.repo.name, branch);
        let summary_width = if self.repo.git {
            let uncommitted = self.pending.partition_point(|file| !file.unpushed);
            if layout.partial {
                let warning = draw_partial(s, width);
                let known = if !self.pending.is_empty() || !self.repo.ok() {
                    self.draw_summary(s, width - warning - 1, name_width, uncommitted)
                } else {
                    0
                };
                warning + known + usize::from(known > 0)
            } else {
                self.draw_summary(s, width, name_width, uncommitted)
            }
        } else if self.listing.truncated {
            draw_partial(s, width)
        } else if self.listing.unreadable && !self.listing.paths.is_empty() {
            match width {
                45.. => s.put_right(width - 1, 0, "Some files could not be listed", ui::DEL),
                24.. => s.put_right(width - 1, 0, "Cannot list all files", ui::DEL),
                _ => draw_partial(s, width),
            }
        } else {
            0
        };
        let room = width.saturating_sub(summary_width + if branch.is_empty() { 2 } else { 3 });
        let x = 1 + ui::section_heading(s, 0, room, &self.repo.name);
        s.put_fit(x + 2, 0, room.saturating_sub(x + 1), branch, Style::fg(screen::MAGENTA));
    }

    fn draw_summary(&self, s: &mut Screen, width: usize, name_width: usize, uncommitted: usize) -> usize {
        let count = |n: usize| if n == 0 { String::new() } else { n.to_string() };
        let (commit, push) = (count(uncommitted), count(self.pending.len() - uncommitted));
        let long = self.summary_parts(&commit, &push, Form::Long);
        let long_width = text_width(&long);
        let (parts, used) = if name_width + long_width <= width {
            (long, long_width)
        } else {
            let compact = self.summary_parts(&commit, &push, Form::Compact);
            let compact_width = text_width(&compact);
            (compact, compact_width)
        };
        if used + 12 > width && self.repo.ok() {
            return 0;
        }
        let mut end = width - 1;
        for (text, style) in parts.into_iter().rev() {
            if !text.is_empty() {
                end -= s.put_right(end, 0, text, style);
            }
        }
        used
    }

    fn summary_parts<'a>(&self, commit: &'a str, push: &'a str, form: Form) -> Summary<'a> {
        let mut parts = [("", Style::PLAIN); 5];
        if !self.repo.ok() {
            let text = match form {
                Form::Long => GIT_ERROR,
                Form::Compact => "! git",
            };
            parts[0] = (text, ui::DEL);
        } else if commit.is_empty() && push.is_empty() {
            let remote = self.repo.remote().is_some();
            let text = match (form, remote) {
                (Form::Long, true) => "✓ all committed and pushed",
                (Form::Long, false) => "✓ all committed",
                (Form::Compact, _) => "✓ clean",
            };
            parts[0] = (text, Style::fg(screen::GREEN));
        } else {
            parts = pending_parts(commit, push, form);
        }
        parts
    }

    /// Words the keys for what they would do, with shorter hints in narrow
    /// panes. On screen a pending file is simply one that changed.
    fn draw_hint(&self, s: &mut Screen, layout: &mut Layout) {
        let folders = if self.folds.all() { "e undo open all" } else { "e open all" };
        // Keep Find, the Git filter and Actions visible before advertising the two native shortcuts.
        let native_width = FIND.len() + "c changed only".len() + NATIVE_HINT.len() + ACTIONS_HINT.len() + HELP.len();
        let native = cfg!(target_os = "macos") && s.w >= native_width + 4 * 3 + 2;
        let last = if native { NATIVE_HINT } else { "q quit" };
        let filter = if self.pending_only { "c all files" } else { "c changed only" };
        let first = if self.pending.is_empty() { "Enter open" } else { "n next change" };
        let actions_width = FIND.len() + ACTIONS_HINT.len() + HELP.len() + 2;
        let copy = if s.w >= 74 && (!native || s.w >= native_width + COPY_PATHS.len() + 5 * 3 + 2) {
            COPY_PATHS
        } else {
            "Y copy paths"
        };
        let (git, copy_index) = if native {
            ([first, folders, copy, filter, last, ACTIONS_HINT], 3)
        } else {
            ([first, folders, last, copy, filter, ACTIONS_HINT], 4)
        };
        let folder = [first, folders, last, ACTIONS_HINT];
        let middle = if self.repo.git { git.as_slice() } else { folder.as_slice() };
        let can_act = layout.tree_rows.contains(&self.sel);
        let middle = if can_act { middle } else { &middle[..middle.len() - 1] };
        let hits = if can_act && (actions_width + 2..actions_width + 6).contains(&s.w) {
            help::draw_compact_hint(s, FIND, middle, HELP)
        } else {
            help::draw_hint(s, FIND, middle, HELP)
        };
        layout.footer_y = Some(s.h - 1);
        layout.find = hits.span(0).unwrap_or_default();
        if self.repo.git {
            layout.copy_paths = hits.span(copy_index).unwrap_or_default();
        }
        if can_act {
            layout.actions = hits.span(middle.len()).unwrap_or_default();
        }
    }

    fn draw_tree(&mut self, s: &mut Screen, layout: &mut Layout, now: Instant) {
        let (y0, rows) = (layout.body_top, layout.body_rows);
        if rows == 0 {
            return;
        }
        let len = self.tree.rows.len();
        if len == 0 {
            // The heading already says why no tree could be loaded.
            if !self.repo.ok() {
                if !layout.heading {
                    s.put_fit(1, y0, layout.width - 2, GIT_ERROR, ui::DEL);
                }
                return;
            }
            if layout.partial {
                return;
            }
            let (text, style) = if self.listing.unreadable {
                ("Cannot read this folder.", ui::DEL)
            } else if self.pending_only {
                ("Nothing to commit or push.", FAINT)
            } else {
                ("No files.", FAINT)
            };
            s.put_fit(1, y0, layout.width - 2, text, style);
            return;
        }
        self.keep_in_view(rows);
        let end = len.min(self.top + rows);
        layout.tree_rows = self.top..end;
        self.count_shown_untracked(self.top..end, layout.wide);
        let details =
            layout.wide.then(|| *self.change_columns.get_or_insert_with(|| ChangeColumns::measure(&self.tree)));
        let columns = Columns { width: layout.width, details };
        for (y, i) in (y0..).zip(self.top..end) {
            self.draw_row(s, y, i, &columns, now);
        }
        ui::thumb(s, layout.width - 1, y0, rows, len, self.top);
    }

    fn keep_in_view(&mut self, rows: usize) {
        // A click keeps the rows still under the pointer for a second click.
        let margin = if self.by_click { 0 } else { margin(rows) };
        if self.sel < self.top + margin {
            self.top = self.sel.saturating_sub(margin);
        } else if self.sel + margin >= self.top + rows {
            self.top = self.sel + margin + 1 - rows;
        }
        self.top = self.top.min(self.tree.rows.len().saturating_sub(rows));
    }

    fn draw_row(&self, s: &mut Screen, y: usize, i: usize, columns: &Columns, now: Instant) {
        let row = self.tree.rows[i];
        let node = self.tree.node(row.node);
        let open = node.dir && self.folds.is_open(&node.path);
        let right = columns.draw_details(s, y, node);
        let indent = (row.depth as usize).saturating_mul(2).min(columns.width / 3);
        for guide in (0..indent).step_by(2) {
            s.put(1 + guide, y, 1, "│", FAINT);
        }
        self.draw_name(s, y, 1 + indent..right, node, open);
        self.draw_mark(s, y, node, open, now);
        if i == self.sel && self.attention.show_controls() {
            s.wash(0, y, columns.width - 1, Wash::Bar);
        }
    }

    fn draw_name(&self, s: &mut Screen, y: usize, columns: std::ops::Range<usize>, node: &Node, open: bool) {
        let (mut x, right) = (columns.start, columns.end);
        let start = x;
        let name = node.name();
        if self.text_git_marks {
            x += ui::git_mark(s, x, y, right.saturating_sub(x), node.kind, node.uncommitted);
        }
        let icon = if node.dir { icons::dir(self.icons, open) } else { icons::file(self.icons, name) };
        let room = right.saturating_sub(x);
        x += ui::icon(s, x, y, if self.text_git_marks && room < 4 { 0 } else { room }, icon);
        let colour = ui::kind_style(node.kind);
        let style = if node.uncommitted {
            colour.bold()
        } else if node.kind == Kind::None && !self.pending.is_empty() {
            colour.faint()
        } else {
            colour
        };
        let room = right.saturating_sub(x);
        if node.dir {
            let suffix = (!open && node.pending > 0)
                .then(|| node.pending.ilog10() as usize + 2)
                .filter(|&width| width < room)
                .unwrap_or(0);
            x += s.put_fit(x, y, room - suffix, name, style);
            if suffix > 0 {
                s.put_number(x + suffix, y, u64::from(node.pending), FAINT);
            }
        } else {
            let used = s.put_middle(x, y, room, name, style);
            if let Some(root) = self.link_root()
                && node.kind != Kind::Deleted
            {
                self.openable.link(s, start, y, x + used - start, root, std::path::Path::new(&*node.path));
            }
        }
    }

    /// Names the selected entry in full where its row may have cut it, with
    /// what happened to it when that fits beside the name.
    fn draw_selection(&self, s: &mut Screen, y: usize, width: usize) {
        let node = self.tree.node(self.tree.rows[self.sel].node);
        let (left, right) = (3, width.saturating_sub(1));
        if right <= left {
            return;
        }
        s.put(1, y, 1, "↳", FAINT);
        let name = node.name();
        let room = right - left;
        let add = if node.uncounted == 0 { node.add } else { 0 };
        let word = if node.dir { "" } else { ui::kind_word(node.kind) };
        let size = ui::size_width(add, node.del) + if node.uncounted > 0 { 1 + usize::from(node.del > 0) } else { 0 };
        let details = word.len() + usize::from(!word.is_empty() && size > 0) + size;
        let mut end = right;
        if node.kind != Kind::None && details > 0 && str_width(name) + 1 + details <= room {
            let used = ui::size_right(s, end, y, add, node.del);
            if node.uncounted > 0 {
                s.put(end - used - 1 - usize::from(used > 0), y, 1, "?", FAINT);
            }
            end -= size;
            if !word.is_empty() {
                end -= usize::from(size > 0) + word.len();
                s.put(end, y, word.len(), word, ui::kind_colour(node.kind));
            }
            end -= 1;
        }
        s.put_middle(left, y, end - left, name, ui::kind_style(node.kind));
    }

    /// The worktree that file names are links into, when they are drawn as links.
    fn link_root(&self) -> Option<&std::path::Path> {
        self.file_links.then_some(self.repo.root.as_path())
    }

    fn draw_mark(&self, s: &mut Screen, y: usize, node: &Node, open: bool, now: Instant) {
        let Some(at) = self.attention.marked_at(&node.path, node.dir && !open) else { return };
        if self.static_marks {
            s.put(0, y, 1, "•", ui::kind_style(node.kind));
            return;
        }
        let age = now.saturating_duration_since(at);
        let live = age < LIVE;
        let glyph = match (live, age.as_millis() / PULSE.as_millis() % 2) {
            (true, 0) => "●",
            (true, _) => "○",
            (false, _) => "•",
        };
        let colour = ui::kind_style(node.kind);
        s.put(0, y, 1, glyph, if live { colour.bold() } else { colour });
    }

    /// Shows pending files, most recent first, filling columns top to bottom.
    fn draw_strip(&mut self, s: &mut Screen, layout: &mut Layout) {
        let (w, y0, rows) = (layout.width, layout.body_top, layout.body_rows);
        if !layout.heading && !self.repo.ok() {
            s.put_fit(1, 0, w - 2, GIT_ERROR, ui::DEL);
            return;
        }
        if self.recent.is_empty() {
            if !layout.heading && !layout.partial {
                s.put_fit(1, 0, w - 2, "Nothing to commit or push.", FAINT);
            }
            return;
        }
        if std::mem::take(&mut self.recent_dirty) {
            self.recent.sort_by_key(|&i| std::cmp::Reverse(self.pending[i].stamp.map(|s| s.written)));
        }
        let first = self.strip_col.min(layout.last_column(self.recent.len()));
        let mut x = 0;
        let mut shown = first * rows;
        let files = &self.pending;
        for column in self.recent.chunks(rows).skip(first) {
            let width = strip_width(column.iter().map(|&i| &files[i])).min(w);
            if x > 0 && x + width > w {
                break;
            }
            for (row, &i) in column.iter().enumerate() {
                if files[i].kind == Kind::Untracked {
                    self.untracked.show(i);
                }
                let left = x + 1;
                let used = ui::file_name(s, left, y0 + row, width - 2, &files[i], self.icons, self.text_git_marks);
                ui::link_file_name(s, (left, y0 + row, used), &files[i], &self.openable, self.link_root());
                layout.strip_hits.push(StripHit { x: left..left + used, file: i });
            }
            x += width;
            shown += column.len();
        }
        if first > 0 {
            s.put(0, y0, 1, "‹", FAINT);
        }
        let after = self.recent.len() - shown;
        if after > 0 {
            let label = format!("+{after} more ›");
            let y = y0 + rows - 1;
            if str_width(&label) < w - x {
                s.put_right(w - 1, y, &label, FAINT);
            } else {
                s.put(w - 1, y, 1, "›", FAINT);
            }
        }
        self.strip_col = first;
    }
}

#[derive(Clone, Copy)]
enum Form {
    Long,
    Compact,
}

type Summary<'a> = [(&'a str, Style); 5];

fn text_width(parts: &Summary<'_>) -> usize {
    parts.iter().map(|(text, _)| str_width(text)).sum()
}

fn pending_parts<'a>(commit: &'a str, push: &'a str, form: Form) -> Summary<'a> {
    let (to_commit, to_push) = (!commit.is_empty(), !push.is_empty());
    let bold = Style::PLAIN.bold();
    let plain = Style::PLAIN;
    let when = |shown, text| if shown { text } else { "" };
    match form {
        Form::Long => [
            (commit, bold),
            (when(to_commit, " to commit"), bold),
            (when(to_commit && to_push, " · "), FAINT),
            (push, plain),
            (when(to_push, " to push"), plain),
        ],
        Form::Compact => [
            (when(to_commit, "○"), bold),
            (commit, bold),
            (when(to_commit && to_push, " "), FAINT),
            (when(to_push, "↑"), plain),
            (push, plain),
        ],
    }
}

struct Columns {
    width: usize,
    details: Option<ChangeColumns>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ChangeColumns {
    word: usize,
    size: usize,
}

impl ChangeColumns {
    fn measure(tree: &Tree) -> Self {
        let mut widths = Self::default();
        for row in &tree.rows {
            let node = tree.node(row.node);
            if !node.dir {
                widths.word = widths.word.max(ui::kind_word(node.kind).len());
            }
            widths.include_size(node);
        }
        widths
    }

    pub(super) fn include_size(&mut self, node: &Node) {
        let size = if node.uncounted == 0 {
            ui::size_width(node.add, node.del)
        } else {
            ui::size_width(0_u64, node.del) + 1 + usize::from(node.del > 0)
        };
        self.size = self.size.max(size);
    }
}

impl Columns {
    /// Draws the change and its size when there is room, returning where the name ends.
    fn draw_details(&self, s: &mut Screen, y: usize, node: &Node) -> usize {
        let right = self.width - 1; // The last column belongs to the scroll thumb.
        let Some(details) = self.details.filter(|_| node.kind != Kind::None) else { return right };
        let word_at = right.saturating_sub(details.size + usize::from(details.size > 0) + details.word);
        if word_at <= 1 {
            return right;
        }
        let add = if node.uncounted == 0 { node.add } else { 0 };
        let used = ui::size_right(s, right, y, add, node.del);
        if node.uncounted > 0 {
            s.put(right - used - 1 - usize::from(used > 0), y, 1, "?", FAINT);
        }
        if !node.dir {
            s.put(word_at, y, details.word, ui::kind_word(node.kind), ui::kind_colour(node.kind));
        }
        word_at - 1
    }
}

/// Each strip column is only as wide as its own names need.
fn strip_width<'a>(files: impl Iterator<Item = &'a PendingFile>) -> usize {
    let longest =
        files.map(|file| str_width(file.path.rsplit_once('/').map_or(&file.path, |(_, name)| name))).max().unwrap_or(0);
    (longest + 12).clamp(16, 34)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortest_panes_spend_their_rows_on_files() {
        let short = arrange(40, 3, true, false);
        assert!(!short.heading);
        assert_eq!((short.body_top, short.body_rows), (0, 3));
        let headed = arrange(40, 4, true, false);
        assert!(headed.heading);
        assert_eq!((headed.body_top, headed.body_rows), (1, 3));
        assert!(arrange(40, 7, true, false).strip);
        assert!(!arrange(40, 8, true, false).strip);
        assert!(!arrange(40, 7, false, false).strip);
    }

    #[test]
    fn the_twelfth_row_can_show_a_hint() {
        let before = arrange(52, 11, true, false);
        let after = arrange(52, 12, true, false);
        assert!(!before.hint && after.hint);
        assert_eq!(before.body_rows, 10);
        assert_eq!(after.body_rows, 10);
    }

    #[test]
    fn extra_columns_require_enough_width() {
        assert!(!arrange(51, 8, true, false).wide);
        assert!(arrange(52, 8, true, false).wide);
    }
}
