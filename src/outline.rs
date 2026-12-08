//! Keeps the outline's tree, pending files and recent marks up to date.

mod attention;
mod copy;
mod draw;
mod input;
mod refresh;
mod search;
mod untracked;

use crate::sys::RawFd;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::actions::Menu;
use crate::git::{Kind, PendingFile, Repo};
use crate::help::{self, Page};
use crate::keys::Key;
use crate::link::Openable;
use crate::native;
use crate::pane::{After, Pane};
use crate::preferences::{FoldStore, IconMode, Preferences, ProjectMode};
use crate::reader::{OpenReader, Reader};
use crate::screen::{Screen, Style};
use crate::tree::{Folds, Tree, folders_above};
use crate::ui::{self, ADD, DEL};
use crate::walk;
use crate::watch::{Events, Ignored, Scope};

use self::attention::Attention;
use self::draw::{ChangeColumns, Layout};

/// How long something said in place of the key hint stays.
const NOTE: Duration = Duration::from_secs(4);
const NATIVE_HINT: &str = "Ctrl-O open · Ctrl-R reveal";
const ACTIONS_HINT: &str = "a Actions";

struct Actions {
    path: Rc<str>,
    same_project: bool,
    menu: Menu,
}

enum Note {
    Tree(String),
    StripFind,
    Copy(&'static str),
}

enum NativeSelection {
    Hidden,
    Changed,
    Ready,
}

impl NativeSelection {
    fn changed(&mut self) {
        if matches!(self, Self::Ready) {
            *self = Self::Changed;
        }
    }

    fn chosen(&mut self) {
        if !matches!(self, Self::Hidden) {
            *self = Self::Ready;
        }
    }
}

pub struct Outline {
    repo: Repo,
    root_identity: Option<(u64, u64)>,
    /// Pending files, with all uncommitted entries before the unpushed entries.
    /// A path can occur once in each group, and once more among the
    /// uncommitted when Git lists it as both tracked and untracked.
    pending: Vec<PendingFile>,
    untracked: untracked::Untracked,
    /// Without git, the listing the tree was built from, to notice changes.
    listing: walk::Listing,
    folder_filter: Option<Arc<Ignored>>,
    tree: Tree,
    /// The tracked path listing the current Git tree was built from.
    tree_paths: Option<Arc<str>>,
    /// Measured once per row layout, and only when there is room for details.
    change_columns: Option<ChangeColumns>,
    folds: Folds,
    fold_store: Option<FoldStore>,
    icons: IconMode,
    static_marks: bool,
    text_git_marks: bool,
    /// Whether file names are links that Rex can open.
    file_links: bool,
    /// Which of the files drawn Open would open, as last checked.
    openable: Openable,
    follow_activity: bool,
    remember: bool,
    peek: bool,
    promotion: Option<(ProjectMode, Option<&'static str>)>,
    /// Pending files, each once, most recently written first.
    recent: Vec<usize>,
    recent_dirty: bool,
    attention: Attention,
    pending_only: bool,
    sel: usize,
    /// Do not hand an unseen replacement row to the native opener.
    native_selection: NativeSelection,
    top: usize,
    /// The cursor was put where it is by a click, so the view stays put.
    by_click: bool,
    /// First column shown when the strip has more than fits.
    strip_col: usize,
    /// The layout last drawn, which clicks and paging refer to.
    painted: Layout,
    opener: OpenReader,
    clicked: Option<input::Click>,
    search: Option<search::Search>,
    actions: Option<Actions>,
    search_walk: Option<std::thread::JoinHandle<walk::Listing>>,
    /// Something to say in place of the key hint, and when it was said.
    note: Option<(Note, Instant)>,
    copy_request: Option<String>,
    /// A file being read here, in place of the outline, outside Rex.
    reading: Option<Reader>,
    /// Checks refresh away from the pane loop, which then takes them in when they finish.
    refresh_away: bool,
    refresh: Option<refresh::Running>,
    reload_queued: bool,
}

impl Outline {
    #[cfg(test)]
    pub(crate) fn new(repo: Repo, inside_rex: bool) -> Self {
        Self::build(repo, inside_rex, &Preferences::default(), false, None)
    }

    pub fn with_preferences(repo: Repo, inside_rex: bool, prefs: &Preferences) -> Self {
        let remember = !cfg!(test);
        let fold_store = if remember && repo.git { FoldStore::for_worktree(&repo.root) } else { None };
        Self::build(repo, inside_rex, prefs, remember, fold_store)
    }

    pub fn into_peek(mut self) -> Self {
        self.peek = true;
        self
    }

    /// For an outline run by the pane loop: a check no longer holds up its keys.
    pub fn refreshing_away(mut self) -> Self {
        self.refresh_away = true;
        self
    }

    fn build(repo: Repo, inside_rex: bool, prefs: &Preferences, remember: bool, fold_store: Option<FoldStore>) -> Self {
        let folds =
            fold_store.as_ref().and_then(|store| store.load().ok()).map_or_else(Folds::default, Folds::remembered);
        let pending_only = repo.git && prefs.changes_only;
        let icons = if cfg!(test) { prefs.icons } else { prefs.icons.effective() };
        let root_identity = native::identity(&repo.root);
        let mut outline = Outline {
            repo,
            root_identity,
            pending: Vec::new(),
            untracked: untracked::Untracked::default(),
            listing: walk::Listing::default(),
            folder_filter: None,
            tree: Tree::default(),
            tree_paths: None,
            change_columns: None,
            folds,
            fold_store,
            icons,
            static_marks: prefs.static_marks,
            text_git_marks: prefs.text_git_marks,
            file_links: prefs.file_links,
            openable: Openable::default(),
            follow_activity: prefs.follow_activity,
            remember,
            peek: false,
            promotion: None,
            recent: Vec::new(),
            recent_dirty: false,
            attention: Attention::new(Instant::now()),
            pending_only,
            sel: 0,
            native_selection: NativeSelection::Hidden,
            top: 0,
            by_click: false,
            strip_col: 0,
            painted: Layout::default(),
            opener: OpenReader::new(inside_rex),
            clicked: None,
            search: None,
            actions: None,
            search_walk: None,
            note: None,
            copy_request: None,
            reading: None,
            refresh_away: false,
            refresh: None,
            reload_queued: false,
        };
        if outline.repo.git {
            outline.load();
        } else {
            outline.refresh_folder(None);
        }
        // Start where the work is, not at the top of the tree.
        let first = outline.tree.rows.iter().position(|r| {
            let n = outline.tree.node(r.node);
            !n.dir && n.kind != Kind::None
        });
        outline.sel = first.unwrap_or(0);
        outline
    }

    fn refresh_folder(&mut self, selected: Option<Rc<str>>) {
        let listing = walk::list(&self.repo.root, |p| self.folds.is_open(p));
        let changed = listing.paths != self.listing.paths;
        if changed {
            self.tree.rebuild(listing.paths.iter().map(String::as_str), &[]);
            self.relayout(selected);
        }
        if cfg!(target_os = "macos") && (changed || self.folder_filter.is_none()) {
            let collapsed = listing
                .paths
                .iter()
                .filter(|p| {
                    p.ends_with('/')
                        && !self.folds.is_open(p)
                        // Git can begin sending descendant events before a new .git is valid.
                        && !p.eq_ignore_ascii_case(".git/")
                })
                .map(|p| self.repo.root.join(p))
                .collect();
            self.folder_filter = Some(Arc::new(Ignored { events: Events::Collapsed(collapsed), ..Ignored::default() }));
        }
        self.listing = listing;
    }

    fn active_folder_filter(&self) -> Option<&Arc<Ignored>> {
        // An inline Reader may need Git metadata inside a closed folder.
        self.folder_filter.as_ref().filter(|_| self.reading.is_none())
    }

    fn check_outline(&mut self, reader_settled: bool) {
        if self.repo.git {
            self.check_untracked(Instant::now());
            let away = self.refresh.is_some() || self.refresh_away && self.start_refresh(reader_settled);
            if !away && !self.reload_queued && self.repo.poll(&self.pending) {
                self.reload();
            }
        } else {
            self.check_folder();
        }
    }

    fn check_folder(&mut self) {
        let Some(repo) = self.repo.discover_git() else {
            self.refresh_folder(self.selected_path());
            return;
        };
        let (prefs, notice) = Preferences::for_pane(Some(&repo.root));
        self.promotion = Some((prefs.project_mode, notice));
        if self.remember {
            self.icons = prefs.icons.effective();
            self.static_marks = prefs.static_marks;
            self.text_git_marks = prefs.text_git_marks;
            self.file_links = prefs.file_links;
            self.follow_activity = prefs.follow_activity;
            self.pending_only = prefs.changes_only;
            self.fold_store = FoldStore::for_worktree(&repo.root);
            let choices = self.fold_store.as_ref().and_then(|store| store.load().ok());
            if let Some(choices) = choices.filter(|choices| !choices.is_empty()) {
                self.folds = Folds::remembered(choices);
            }
        }
        if repo.root != self.repo.root {
            self.root_identity = native::identity(&repo.root);
            if let Some(actions) = &mut self.actions {
                actions.same_project = false;
            }
            self.native_selection = NativeSelection::Hidden;
            self.painted.clear_tree_targets();
            self.tree = Tree::default();
            self.search = None;
            self.search_walk = None;
        }
        self.repo = repo;
        self.listing = walk::Listing::default();
        self.folder_filter = None;
        self.load();
    }

    /// Rebuilds what the outline shows, returning the old files so new work can be marked.
    fn load(&mut self) -> Option<Vec<PendingFile>> {
        self.repo.read();
        let files = self.repo.pending()?;
        Some(self.take_in(files))
    }

    /// Shows the pending files and tracked paths just read, returning the old files.
    fn take_in(&mut self, mut files: Vec<PendingFile>) -> Vec<PendingFile> {
        self.openable.forget();
        self.untracked.retain_details(&self.pending, &mut files);
        let old = std::mem::replace(&mut self.pending, files);
        let listed = self.repo.listed_paths();
        let same_rows = self.tree_paths.as_ref().is_some_and(|paths| Arc::ptr_eq(paths, listed))
            && old.len() == self.pending.len()
            && old.iter().zip(&self.pending).all(|(before, after)| {
                before.path == after.path && before.kind == after.kind && before.unpushed == after.unpushed
            });
        let selected = if same_rows {
            for (i, (before, after)) in old.iter().zip(&self.pending).enumerate() {
                self.tree.update_pending_lines(i, after, (before.add, before.del, before.lines_pending), |_| {});
            }
            self.painted.tree_rows = 0..0;
            self.change_columns = None;
            None
        } else {
            let selected = self.selected_path();
            self.tree_paths = Some(Arc::clone(listed));
            self.tree.rebuild(self.repo.listed(), &self.pending);
            self.folds.prune(|path| self.tree.has_folder(path));
            selected
        };
        self.update_recent();
        if !same_rows {
            self.relayout(selected);
        }
        old
    }

    fn update_recent(&mut self) {
        self.invalidate_strip_clicks();
        self.recent.clear();
        let mut once = HashSet::new();
        for (i, f) in self.pending.iter().enumerate() {
            if once.insert(f.path.as_str()) {
                self.recent.push(i);
            }
            // Pending work opens a folder unless the user closed it.
            // Suggested folds persist so committing work does not hide it.
            for dir in folders_above(&f.path) {
                self.folds.suggest(dir);
            }
        }
        self.recent_dirty = true;
    }

    /// Rebuilds the outline and marks changed pending files.
    fn reload(&mut self) {
        if let Some(old) = self.load() {
            self.mark_changes(&old);
        }
    }

    /// Marks what differs from the `old` files, and follows the newest when asked to.
    fn mark_changes(&mut self, old: &[PendingFile]) {
        let now = Instant::now();
        let following = self.follows_activity(now);
        let newest = self.mark_files(old, now).filter(|_| following).map(str::to_owned);
        if let Some(newest) = newest {
            self.follow(&newest);
        }
    }

    /// Marks files that changed, and finds the path written most recently.
    fn mark_files(&mut self, old: &[PendingFile], now: Instant) -> Option<&str> {
        /// A file removed from the index but kept on disk is listed as deleted
        /// and as untracked. Each is compared with its own earlier entry.
        fn entry(f: &PendingFile) -> (&str, bool, bool) {
            (f.path.as_str(), f.unpushed, f.kind == Kind::Untracked)
        }
        let before: HashMap<_, &PendingFile> = old.iter().map(|f| (entry(f), f)).collect();
        let mut newest: Option<&PendingFile> = None;
        for f in &self.pending {
            if before.get(&entry(f)).is_some_and(|old| *old == f) {
                continue;
            }
            self.attention.mark(&f.path, now);
            if newest.is_none_or(|n| n.stamp.map(|s| s.written) <= f.stamp.map(|s| s.written)) {
                newest = Some(f);
            }
        }
        newest.map(|f| f.path.as_str())
    }

    /// Forgets marks and notes that have had their time.
    fn expire(&mut self, now: Instant) {
        self.attention.expire_marks(now);
        if self.note.as_ref().is_some_and(|(_, at)| now.saturating_duration_since(*at) >= NOTE) {
            self.note = None;
        }
    }

    fn selected_path(&self) -> Option<Rc<str>> {
        self.tree.row(self.sel).map(|n| n.path.clone())
    }

    fn choose_row(&mut self, row: usize) {
        if row != self.sel {
            self.sel = row;
            self.native_selection.chosen();
        }
    }

    /// Recomputes rows, returning whether the requested path is still selected exactly.
    fn relayout(&mut self, selected: Option<Rc<str>>) -> bool {
        self.tree.layout(|p| self.folds.is_open(p), self.pending_only);
        self.painted.tree_rows = 0..0;
        self.change_columns = None;
        let exact = selected.as_deref().and_then(|path| self.tree.row_of(path));
        let at = exact
            .or_else(|| selected.as_deref().and_then(|path| folders_above(path).find_map(|p| self.tree.row_of(p))))
            .unwrap_or(self.sel);
        self.sel = at.min(self.tree.rows.len().saturating_sub(1));
        if exact.is_none() {
            self.native_selection.changed();
        }
        exact.is_some()
    }

    fn visible_row(&self, path: &str) -> Option<usize> {
        std::iter::once(path).chain(folders_above(path)).find_map(|p| self.tree.row_of(p))
    }

    /// Applies the folder choices. A plain tree must list its open folders again
    /// because it does not keep the contents of closed folders.
    fn refold(&mut self, selected: Option<Rc<str>>) {
        if self.repo.git {
            self.relayout(selected);
        } else {
            // Even an empty folder changes coverage when opened or closed.
            self.folder_filter = None;
            self.refresh_folder(selected);
        }
    }

    /// Opens whatever folders hide `path` and puts the cursor on it.
    fn reveal(&mut self, path: Rc<str>) {
        if let Some(row) = self.tree.row_of(&path) {
            self.choose_row(row);
        } else if self.folds.open_above(&path) && self.relayout(Some(path)) {
            self.native_selection.chosen();
        }
    }

    /// Brings the latest marked file into view and says why the cursor moved.
    /// If the user closed a folder, stop at the nearest visible ancestor.
    fn follow(&mut self, path: &str) {
        let Some(row) = self.visible_row(path) else {
            return;
        };
        if row != self.sel {
            self.sel = row;
            self.native_selection.changed();
        }
        self.by_click = false;
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        self.say(format!("following {name}"));
    }

    fn follows_activity(&self, now: Instant) -> bool {
        self.search.is_none() && self.actions.is_none() && self.follow_activity && self.attention.following(now)
    }

    /// Shows a line in place of the key hint for a few seconds.
    fn say(&mut self, text: impl Into<String>) {
        self.note = Some((Note::Tree(text.into()), Instant::now()));
    }

    fn note_text(&self, strip: bool) -> Option<&str> {
        match (&self.note, strip) {
            (Some((Note::Tree(text), _)), false) => Some(text),
            (Some((Note::StripFind, _)), true) => Some("Use / to choose a file"),
            (Some((Note::Copy(text), _)), _) => Some(text),
            _ => None,
        }
    }

    fn draw_at(&mut self, screen: &mut Screen, now: Instant) {
        self.scan_untracked(now, false);
        if let Some(reader) = &mut self.reading {
            reader.draw(screen);
        } else if self.search.is_some() {
            self.draw_search(screen, now);
        } else {
            self.draw_outline(screen, now);
        }
        if let Some(actions) = &mut self.actions {
            actions.menu.draw(screen, &actions.path);
        }
        if let Some(text) = self.copy_request.take() {
            screen.copy(&text);
        }
    }
}

impl Pane for Outline {
    fn draw(&mut self, screen: &mut Screen) {
        self.draw_at(screen, Instant::now());
    }

    fn key(&mut self, key: Key) -> After {
        self.outline_key(key, Instant::now())
    }

    fn editing(&self) -> bool {
        self.reading.as_ref().map_or_else(|| self.search.is_some(), Pane::editing)
    }

    fn paste(&mut self, text: Option<&str>) -> After {
        if self.actions.is_some() {
            return After::Ignored;
        }
        if let Some(reader) = &mut self.reading {
            reader.paste(text)
        } else {
            self.search.as_mut().map_or(After::Ignored, |search| search.paste(text))
        }
    }

    fn tracks_hover(&self) -> bool {
        self.reading.as_ref().is_none_or(Pane::tracks_hover)
    }

    fn hover_span(&self, x: usize, y: usize) -> Option<Range<usize>> {
        if let Some(reader) = &self.reading {
            reader.hover_span(x, y)
        } else if let Some(actions) = &self.actions {
            actions.menu.hover_span(x, y)
        } else if let Some(search) = &self.search {
            search.hover_span(x, y)
        } else {
            self.painted.hover_span(x, y)
        }
    }

    fn notice(&self) -> Option<&'static str> {
        self.promotion.and_then(|(_, notice)| notice)
    }

    fn promoted_worktree(&self) -> Option<(&Path, ProjectMode)> {
        self.promotion.map(|(mode, _)| (self.repo.root.as_path(), mode))
    }

    fn watch_scope(&self) -> Scope {
        let mut scope = self.repo.watch_scope();
        if let Some(ignored) = self.active_folder_filter() {
            scope.ignored = Arc::clone(ignored);
        }
        scope
    }

    fn watch_scope_after_input(&self, current: &Scope) -> Option<Scope> {
        let changed = match self.active_folder_filter() {
            Some(ignored) => !Arc::ptr_eq(ignored, &current.ignored),
            None => matches!(current.ignored.events, Events::Collapsed(_)),
        };
        changed.then(|| self.watch_scope())
    }

    fn reader_opener(&mut self) -> Option<&mut OpenReader> {
        Some(&mut self.opener)
    }

    fn git_busy(&self) -> bool {
        self.repo.busy()
            || self
                .reading
                .as_ref()
                .and_then(Reader::working_repo)
                .is_some_and(|repo| repo.root != self.repo.root && repo.busy())
    }

    /// Checks both the outline and the reader when they share a pane.
    fn check(&mut self) -> bool {
        self.openable.forget();
        let reader_settled = self.reading.as_mut().is_none_or(Pane::check);
        self.check_outline(reader_settled);
        reader_settled
    }

    fn check_with_watcher(&mut self, watching: bool, started: Instant) -> bool {
        self.openable.forget();
        let reader_settled = self.reading.as_mut().is_none_or(|reader| reader.check_with_watcher(watching, started));
        if self.reading.as_ref().and_then(Pane::unfinished_check).is_none() {
            self.check_outline(reader_settled);
        }
        reader_settled
    }

    fn unfinished_check(&self) -> Option<RawFd> {
        self.reading
            .as_ref()
            .and_then(Pane::unfinished_check)
            .or_else(|| self.refresh.as_ref().map(refresh::Running::fd))
    }

    fn finish_check(&mut self) -> Option<bool> {
        if let Some(reader) = &mut self.reading
            && reader.unfinished_check().is_some()
        {
            let settled = reader.finish_check()?;
            if !self.git_busy() {
                self.check_outline(settled);
            }
            return Some(settled);
        }
        self.finish_refresh()
    }

    fn filesystem_changed(&mut self) {
        self.openable.forget();
        if self.repo.git {
            self.untracked.request_sweep();
        }
        if let Some(reader) = &mut self.reading {
            reader.filesystem_changed();
        }
    }

    fn next_frame(&self) -> Option<Duration> {
        let now = Instant::now();
        let sweep = self.untracked.next_sweep(now);
        if let Some(reader) = &self.reading {
            return [sweep, reader.next_frame()].into_iter().flatten().min();
        }
        if self.search.is_some() {
            return [sweep, self.search_walk.as_ref().map(|_| search::WALK_FRAME)].into_iter().flatten().min();
        }
        let mark = self.attention.next_mark_frame(now, self.static_marks);
        let note = self.note.as_ref().map(|(_, at)| NOTE.saturating_sub(now.saturating_duration_since(*at)));
        let counts = (self.painted.body_rows > 0).then(|| self.untracked.next_frame()).flatten();
        [mark, note, counts, sweep].into_iter().flatten().min()
    }

    fn cover(&mut self) {
        self.dismiss_actions();
        if let Some(reader) = &mut self.reading {
            reader.cover();
        }
    }

    fn help(&self) -> Page {
        use help::{HelpRow, heading, key, sample};

        if let Some(reader) = &self.reading {
            return reader.help();
        }
        let mut rows = Vec::new();
        if self.repo.git {
            let name = |kind| ui::kind_style(kind).bold();
            rows.extend([
                heading("Files"),
                sample("edited  ", name(Kind::Modified), "changed"),
                sample("new     ", name(Kind::Untracked), "added"),
                sample("removed ", name(Kind::Deleted), "deleted"),
                sample("moved   ", name(Kind::Renamed), "renamed"),
                sample("conflict", name(Kind::Conflict), "needs merging"),
                sample("bold    ", Style::PLAIN.bold(), "to commit"),
                sample("regular ", Style::PLAIN, "to push"),
                sample("docs 3  ", Style::PLAIN, "3 changed"),
                sample("+2      ", ADD, "lines added"),
                sample("?       ", ui::FAINT, "not counted"),
                sample("−1      ", DEL, "lines removed"),
                sample(if self.static_marks { "•       " } else { "● ○     " }, Style::PLAIN.bold(), "being written"),
                sample("•       ", Style::PLAIN, "just changed"),
                HelpRow::new(),
            ]);
            if self.text_git_marks {
                rows.extend([
                    sample("M A D R U", Style::PLAIN, "edit/new/delete/move/conflict"),
                    sample("C P      ", Style::PLAIN, "to commit / to push"),
                    HelpRow::new(),
                ]);
            }
        }
        rows.extend([
            heading("Tree keys"),
            key("↑↓   ", "move (k j)"),
            key("Enter", "toggle folder"),
            key("Enter", "read in Milo"),
            key("/    ", "find file or path"),
            key("a Ctrl-A", "item actions"),
            key("Space", "toggle folder"),
            key("←    ", "close or parent"),
            key("→    ", "open folder"),
            key("{ }  ", "prev/next folder"),
            key("K J  ", "prev/next sibling"),
            key("p    ", "parent folder"),
            key("e    ", "open all/restore"),
        ]);
        if self.repo.git {
            rows.extend([
                key("n N  ", "next/prev change"),
                key("c    ", "changed only"),
                key("Y", "copy uncommitted list"),
                help::note("Last read of Git status"),
                help::note("Staged, unstaged and new"),
                help::note("No ignored or committed"),
                help::note("Git rename: both paths"),
                help::note("One relative path / line"),
                help::note("Terminal may block copy"),
            ]);
        }
        rows.extend([key("r    ", "reload"), key("q    ", "quit")]);
        rows.extend([
            HelpRow::new(),
            heading("Find files"),
            key("↑↓   ", "select a result"),
            key("←→   ", "pan long paths"),
            key("Enter", "read in Milo"),
            key("Ctrl-T Ctrl-A", "actions"),
            key("Esc  ", "back to tree"),
        ]);
        rows.extend([
            HelpRow::new(),
            heading("Actions menu"),
            key("↑↓   ", "choose an action"),
            key("Enter", "run the action"),
            key("Esc  ", "cancel"),
            help::note("Preview: local Markdown"),
        ]);
        if cfg!(target_os = "macos") {
            rows.extend([
                HelpRow::new(),
                heading("macOS: tree and Find"),
                key("Ctrl-O", "open in macOS"),
                key("Ctrl-R", "reveal in Finder"),
            ]);
        }
        if self.repo.git {
            rows.extend([
                HelpRow::new(),
                heading("Strip keys"),
                key("←→   ", "scroll (h l)"),
                key("g G  ", "first/last"),
                key("/    ", "choose a file"),
            ]);
        }
        Page::new(rows)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fixture::Fixture;

    fn project() -> Fixture {
        let f = Fixture::new();
        f.write("src/main.rs", "fn main() {}\n");
        f.write("src/deep/util.rs", "fn util() {}\n");
        f.write("README.md", "# hello\n");
        f.commit("first");
        f.write("src/main.rs", "fn main() {\n    run();\n}\n");
        f.write("notes.txt", "one\ntwo\n");
        f
    }

    fn open(f: &Fixture) -> Outline {
        Outline::new(Repo::open(&f.root).unwrap(), false)
    }

    fn draw(o: &mut Outline, w: usize, h: usize) -> Screen {
        let mut screen = Screen::sized(w, h);
        o.draw(&mut screen);
        screen
    }

    /// Open opens nothing on Windows, so no file there is a link.
    #[cfg(unix)]
    #[test]
    fn file_rows_are_links_into_the_worktree_and_folders_are_not() {
        let f = project();
        let mut o = open(&f);
        let mut screen = Screen::linked(40, 10);
        o.draw(&mut screen);
        let rows = screen.text();
        let root = Repo::open(&f.root).unwrap().root;
        let links = |name: &str| {
            let y = rows.iter().position(|row| row.trim_end().ends_with(name)).expect(name);
            let x = crate::width::str_width(rows[y].split_once(name).unwrap().0);
            ((0..screen.w).filter(|&x| screen.link_at(x, y).is_some()).count(), screen.link_at(x, y).map(str::to_owned))
        };
        let mut expected = Screen::linked(1, 1);
        expected.link_file(0, 0, 1, &root.join("notes.txt"));
        // The icon and its gap belong to the name.
        assert_eq!(links("notes.txt"), (2 + "notes.txt".len(), expected.link_at(0, 0).map(str::to_owned)), "{rows:?}");
        assert_eq!(links("src").1, None, "a folder is no file: {rows:?}");
        assert_eq!(screen.text(), draw(&mut open(&f), 40, 10).text(), "the links change nothing drawn");
    }

    /// Every address linked to anywhere on the screen, each once, as paths in `root`.
    fn linked_files(screen: &Screen, root: &std::path::Path) -> std::collections::BTreeSet<String> {
        let prefix = {
            let mut probe = Screen::linked(1, 1);
            probe.link_file(0, 0, 1, &root.join("x"));
            probe.link_at(0, 0).unwrap().strip_suffix('x').unwrap().to_owned()
        };
        (0..screen.h)
            .flat_map(|y| (0..screen.w).filter_map(move |x| screen.link_at(x, y)))
            .map(|url| url.strip_prefix(&prefix).expect(url).to_owned())
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn scripts_links_and_files_outside_the_project_are_not_links() {
        let f = Fixture::new();
        crate::link::tests::write_refused_and_notes(&f);
        f.commit("first");
        f.write("notes.md", "# Notes\nmore\n");
        f.write("run.command", "#!/bin/sh\necho changed\n");
        let mut o = open(&f);
        let mut screen = Screen::linked(40, 16);
        o.draw(&mut screen);
        let rows = screen.text();
        for name in ["run.command", "link.md", "passwd.md", "linked", "notes.md"] {
            assert!(rows.iter().any(|row| row.ends_with(name)), "{name} is shown: {rows:?}");
        }
        let root = Repo::open(&f.root).unwrap().root;
        assert_eq!(linked_files(&screen, &root), ["notes.md".to_owned()].into(), "{rows:?}");
    }

    fn label_col(row: &str, label: &str) -> usize {
        crate::width::str_width(row.split_once(label).unwrap().0)
    }

    #[test]
    fn find_copy_uses_the_painted_match_and_cancel_does_not_request_the_clipboard() {
        let f = Fixture::new();
        f.write("a.txt", "tree selection");
        let path = "src/nested notes/Café.txt";
        f.write(path, "find selection");
        f.commit("fixture");
        let mut o = open(&f);
        draw(&mut o, 70, 8);
        o.key(Key::Char('/'));
        o.paste(Some("Café"));
        for key in [Key::Esc, Key::Enter] {
            draw(&mut o, 70, 8);
            o.key(Key::Ctrl(b't'));
            o.key(Key::End);
            let mut screen = draw(&mut o, 70, 8);
            assert!(!screen.emitted().windows(5).any(|bytes| bytes == b"\x1b]52;"));
            assert!(screen.text().iter().any(|row| row.contains("Copy Relative Path")));
            o.key(key);
            let mut screen = draw(&mut o, 70, 8);
            let output = screen.emitted();
            if key == Key::Enter {
                assert!(screen.text().iter().any(|row| row == &format!(" {path}")));
                let request = b"\x1b]52;c;c3JjL25lc3RlZCBub3Rlcy9DYWbDqS50eHQ=\x1b\\";
                assert!(output.windows(request.len()).any(|bytes| bytes == request));
                o.key(Key::Esc);
            } else {
                assert!(!output.windows(5).any(|bytes| bytes == b"\x1b]52;"));
            }
        }
        assert_eq!(o.search.as_ref().unwrap().selected_path(), Some(path));
    }

    #[test]
    fn outline_copy_refuses_a_removed_file_even_before_the_tree_refreshes() {
        let f = Fixture::folder();
        f.write("one.txt", "first");
        f.write("two.txt", "second");
        let mut o = open(&f);
        draw(&mut o, 70, 8);
        o.key(Key::Char('a'));
        o.key(Key::End);
        draw(&mut o, 70, 8);
        fs::remove_file(f.root.join("one.txt")).unwrap();
        o.key(Key::Enter);
        let mut screen = draw(&mut o, 70, 8);
        assert!(screen.text()[7].contains("file no longer exists"));
        assert!(!screen.emitted().windows(5).any(|bytes| bytes == b"\x1b]52;"));
    }

    #[test]
    fn tree_actions_are_clickable_and_read_the_selected_file_in_a_short_pane() {
        let f = Fixture::folder();
        f.write("page.txt", "hello from the tree");
        let mut o = open(&f);
        draw(&mut o, 28, 12);
        o.key(Key::Ctrl(b't'));
        assert!(o.actions.is_none());
        o.key(Key::Char('a'));
        assert!(o.actions.is_some());
        o.key(Key::Esc);
        let rows = draw(&mut o, 28, 12).text();
        let x = label_col(&rows[11], "a Actions");
        assert_eq!(o.hover_span(x, 11), Some(x..x + "a Actions".len()));
        assert_eq!(o.hover_span(x - 1, 11), None);
        o.key(Key::Click(x - 1, 11));
        assert!(o.actions.is_none());
        o.key(Key::Click(x, 11));
        assert!(o.actions.is_some());
        o.key(Key::Char('/'));
        let menu = draw(&mut o, 17, 2).text();
        assert!(menu[0].contains("Read in Milo"));
        assert!(menu[1].contains("Esc back"));
        assert!(o.search.is_none());
        o.key(Key::Enter);
        assert!(o.reading.is_some());
        assert!(draw(&mut o, 40, 8).text().iter().any(|row| row.contains("hello from the tree")));
        o.key(Key::Char('q'));
        draw(&mut o, 28, 12);
        o.key(Key::Enter);
        assert!(o.reading.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn tree_actions_never_retarget_a_missing_selection_after_refresh() {
        use crate::native::tests::with_fake;

        let f = Fixture::folder();
        f.write("a.txt", "first");
        f.write("b.txt", "second");
        let mut o = open(&f);
        draw(&mut o, 80, 12);
        let (_, calls) = with_fake(Ok(()), || {
            o.key(Key::Ctrl(b'a'));
            assert!(draw(&mut o, 80, 12).text()[0].contains("a.txt"));
            fs::remove_file(f.root.join("a.txt")).unwrap();
            o.check();
            assert_eq!(o.selected_path().as_deref(), Some("b.txt"));
            let rows = draw(&mut o, 80, 12).text();
            assert!(rows[0].contains("a.txt"));
            let reveal = rows.iter().position(|row| row.contains("Reveal in Finder")).unwrap();
            o.key(Key::Click(5, reveal));
        });
        assert!(calls.is_empty());
        assert!(o.actions.is_none());
        assert!(o.reading.is_none());
        assert!(draw(&mut o, 80, 12).text()[11].contains("Choose a visible item first"));
    }

    #[test]
    fn read_from_actions_refuses_a_replaced_project_with_the_same_path() {
        let f = Fixture::folder();
        f.write("page.txt", "original project");
        let mut o = open(&f);
        draw(&mut o, 80, 12);
        o.key(Key::Ctrl(b'a'));
        let menu = draw(&mut o, 80, 12).text();
        assert!(menu[0].contains("page.txt") && menu[1].contains("Read in Milo"));

        fs::rename(&f.root, f.root.with_file_name("moved")).unwrap();
        f.write("page.txt", "replacement project");
        o.key(Key::Enter);
        assert!(o.reading.is_none());
        assert!(draw(&mut o, 80, 12).text()[11].contains("The project folder changed"));
    }

    #[cfg(unix)]
    #[test]
    fn tree_actions_filter_folders_and_recheck_native_open_on_selection() {
        use std::os::unix::fs::PermissionsExt as _;

        use crate::native::{Action, tests::with_fake};

        let f = Fixture::folder();
        f.write("folder/note.txt", "nested");
        f.write("page.txt", "text");
        let mut o = open(&f);
        let (_, calls) = with_fake(Ok(()), || {
            o.choose_row(o.tree.row_of("folder/").unwrap());
            draw(&mut o, 80, 12);
            o.key(Key::Ctrl(b'a'));
            let menu = draw(&mut o, 80, 12).text();
            assert!(menu[1].contains("Reveal in Finder"));
            assert!(menu[2].is_empty());
            o.key(Key::Enter);
            assert!(!o.folds.is_open("folder/"));

            o.choose_row(o.tree.row_of("page.txt").unwrap());
            draw(&mut o, 80, 12);
            o.key(Key::Ctrl(b'a'));
            let menu = draw(&mut o, 80, 12).text();
            assert!(menu[1].contains("Read in Milo"));
            let open = menu.iter().position(|row| row.contains("Open in default app")).unwrap();
            fs::set_permissions(f.root.join("page.txt"), fs::Permissions::from_mode(0o755)).unwrap();
            o.key(Key::Click(5, open));
        });
        assert_eq!(calls, [(Action::Reveal, f.root.join("folder"))]);
        assert!(draw(&mut o, 80, 12).text()[11].contains("Use Reveal"));
        assert!(o.reading.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn find_actions_require_a_painted_result_and_preserve_the_query() {
        use crate::native::{Action, tests::with_fake};

        let f = Fixture::new();
        f.write("a.txt", "first");
        f.write("sub/bar.txt", "second");
        f.commit("first");
        let mut o = open(&f);
        o.key(Key::Char('/'));
        draw(&mut o, 52, 5);
        o.paste(Some("b"));
        o.key(Key::Char('a'));
        assert!(o.actions.is_none());
        o.paste(Some("r.txt"));
        o.key(Key::Ctrl(b't'));
        assert!(o.actions.is_none());
        // The query fits, but this one-row pane does not paint its matching path.
        let rows = draw(&mut o, 16, 1).text();
        assert!(rows[0].contains("bar.txt") && !rows[0].contains("sub/bar.txt"));
        assert_eq!(o.search.as_ref().unwrap().selected_path(), Some("sub/bar.txt"));
        o.key(Key::Ctrl(b't'));
        assert!(o.actions.is_none());

        let rows = draw(&mut o, 28, 5).text();
        let x = label_col(&rows[4], "Ctrl-T Actions");
        assert_eq!(o.hover_span(x, 4), Some(x..x + "Ctrl-T Actions".len()));
        let (_, calls) = with_fake(Ok(()), || {
            o.key(Key::Click(x, 4));
            assert_eq!(o.paste(Some("ignored")), After::Ignored);
            o.key(Key::Ctrl(b'o'));
            let rows = draw(&mut o, 52, 5).text();
            assert!(rows[0].contains("sub/bar.txt"));
            let reveal = rows.iter().position(|row| row.contains("Reveal in Finder")).unwrap();
            o.key(Key::Click(5, reveal));
        });
        assert_eq!(calls, [(Action::Reveal, f.root.join("sub/bar.txt"))]);
        let rows = draw(&mut o, 52, 5).text();
        assert!(rows[0].contains("bar.txt") && rows[1].contains("sub/bar.txt"));
        assert_eq!(o.search.as_ref().unwrap().selected_path(), Some("sub/bar.txt"));
        for key in [Key::Ctrl(b't'), Key::Ctrl(b'a')] {
            o.key(key);
            assert!(draw(&mut o, 52, 5).text()[0].contains("sub/bar.txt"));
            o.key(Key::Esc);
            assert!(o.search.is_some());
            assert_eq!(draw(&mut o, 52, 5).text(), rows);
        }
        o.key(Key::Enter);
        assert!(o.reading.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn find_offers_preview_only_for_eligible_working_markdown() {
        use std::os::unix::fs::symlink;

        use crate::native::tests::with_fake;

        let f = Fixture::new();
        f.write("working.md", "# notes");
        f.write("gone.md", "# notes");
        f.write("text.txt", "notes");
        symlink("working.md", f.root.join("linked.md")).unwrap();
        f.commit("first");
        fs::remove_file(f.root.join("gone.md")).unwrap();
        let mut o = open(&f);
        for (path, preview) in [("working.md", true), ("gone.md", false), ("text.txt", false), ("linked.md", false)] {
            o.key(Key::Char('/'));
            o.paste(Some(path));
            draw(&mut o, 80, 12);
            with_fake(Err("Not on the local desktop"), || o.key(Key::Ctrl(b'a')));
            let menu = draw(&mut o, 80, 12).text();
            assert!(menu[0].contains(path), "{menu:?}");
            assert!(menu[1].contains("Read in Milo"));
            // Preview can either be enabled or explain what's missing.
            assert_eq!(!menu[2].is_empty() && !menu[2].contains("Copy Relative Path"), preview, "{menu:?}");
            o.key(Key::Esc);
            o.key(Key::Esc);
        }
    }

    #[test]
    fn outline_search_respects_changes_only_and_can_start_in_the_strip() {
        let f = Fixture::new();
        f.write(".gitignore", "ignored.rs\n");
        f.write("src/clean.rs", "");
        f.write("src/dirty.rs", "");
        f.commit("first");
        f.write("src/dirty.rs", "pending\n");
        f.write("src/ignored.rs", "ignored\n");
        let mut o = open(&f);
        o.folds.set("src/", false, false);
        o.refold(o.selected_path());
        o.key(Key::Char('c'));
        assert!(!o.folds.is_open("src/"));
        assert!(draw(&mut o, 40, 7).text().iter().any(|row| row.contains("dirty.rs")));

        o.key(Key::Char('/'));
        o.paste(Some(".RS"));
        let matches = draw(&mut o, 40, 7).text();
        assert!(matches[0].contains(".RS"));
        assert!(matches.iter().any(|row| row.contains("src/dirty.rs")));
        assert!(!matches.iter().any(|row| row.contains("clean.rs") || row.contains("ignored.rs")));
        o.key(Key::Esc);
        assert_eq!(o.selected_path().as_deref(), Some("src/"));
        assert!(!o.folds.is_open("src/"));

        draw(&mut o, 40, 12);
        o.key(Key::Char('c'));
        o.key(Key::Char('/'));
        o.paste(Some(".rs"));
        let matches = draw(&mut o, 40, 12).text();
        assert!(matches.iter().any(|row| row.contains("src/clean.rs")));
        assert!(!matches.iter().any(|row| row.contains("ignored.rs")));
    }

    #[cfg(unix)]
    #[test]
    fn native_tree_actions_use_the_cursor_and_only_reveal_folders() {
        use crate::native::{Action, tests::with_fake};

        let f = Fixture::new();
        f.write("first/same name.txt", "first");
        f.write("second/same name.txt", "second");
        f.commit("first");
        let mut o = open(&f);
        o.key(Key::Char('e'));
        let rows = draw(&mut o, 100, 12).text();
        assert_eq!(rows[11].contains(NATIVE_HINT), cfg!(target_os = "macos"));
        if cfg!(target_os = "macos") {
            assert!(rows[11].contains("Y copy paths"));
        }
        let mut name_rows = rows.iter().enumerate().filter_map(|(y, row)| row.contains("same name.txt").then_some(y));
        let y = name_rows.nth(1).unwrap();
        o.key(Key::Click(4, y));

        let (after, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert_eq!(after, After::Stay);
        assert_eq!(calls, [(Action::Open, f.root.join("second/same name.txt"))]);
        assert!(o.reading.is_none());

        o.key(Key::Up);
        assert_eq!(o.selected_path().as_deref(), Some("second/"));
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'r')));
        assert_eq!(calls, [(Action::Reveal, f.root.join("second"))]);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        assert!(draw(&mut o, 100, 12).text()[11].contains("Use Reveal for folders"));
        assert!(o.folds.is_open("second/"));
        assert_eq!(o.selected_path().as_deref(), Some("second/"));
    }

    #[cfg(unix)]
    #[test]
    fn native_tree_actions_wait_for_a_replacement_row_to_be_shown_or_chosen() {
        use crate::native::{Action, tests::with_fake};

        let f = Fixture::folder();
        for path in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            f.write(path, path);
        }
        let mut o = open(&f);
        o.key(Key::Down);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        o.key(Key::Home);
        draw(&mut o, 80, 12);
        assert_eq!(o.selected_path().as_deref(), Some("a.txt"));

        fs::remove_file(f.root.join("a.txt")).unwrap();
        o.key(Key::Char('r'));
        assert_eq!(o.selected_path().as_deref(), Some("b.txt"));
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        assert!(draw(&mut o, 80, 12).text()[11].contains("Choose a visible item first"));
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert_eq!(calls, [(Action::Open, f.root.join("b.txt"))]);

        fs::remove_file(f.root.join("b.txt")).unwrap();
        o.key(Key::Char('r'));
        assert_eq!(o.selected_path().as_deref(), Some("c.txt"));
        o.key(Key::Down);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'r')));
        assert_eq!(calls, [(Action::Reveal, f.root.join("d.txt"))]);

        o.follow("c.txt");
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'r')));
        assert!(calls.is_empty());
        draw(&mut o, 80, 12);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'r')));
        assert_eq!(calls, [(Action::Reveal, f.root.join("c.txt"))]);
    }

    #[cfg(unix)]
    #[test]
    fn native_find_actions_filter_first_and_leave_the_query_and_result_alone() {
        use crate::native::{Action, tests::with_fake};

        let f = Fixture::new();
        f.write("00-other.txt", "other");
        f.write("first/same name.txt", "first");
        f.write("second/same name.txt", "second");
        f.commit("first");
        let mut o = open(&f);
        o.key(Key::Char('/'));
        let rows = draw(&mut o, 80, 12).text();
        assert_eq!(rows[11].contains(NATIVE_HINT), cfg!(target_os = "macos"));
        assert_eq!(o.search.as_ref().unwrap().selected_path(), Some("00-other.txt"));

        o.paste(Some("same name"));
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert_eq!(calls, [(Action::Open, f.root.join("first/same name.txt"))]);
        o.key(Key::Down);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'r')));
        assert_eq!(calls, [(Action::Reveal, f.root.join("second/same name.txt"))]);

        let refusal = "This file is on a remote host";
        let (after, calls) = with_fake(Err(refusal), || o.key(Key::Ctrl(b'r')));
        assert_eq!(after, After::Stay);
        assert!(calls.is_empty());
        let rows = draw(&mut o, 80, 3).text();
        assert!(rows[0].contains("same name"));
        assert!(rows[1].contains("second/same name.txt"));
        assert!(rows[2].contains(refusal));
        let rows = draw(&mut o, 80, 2).text();
        assert!(rows[0].contains(refusal));
        assert!(rows[1].contains("second/same name.txt"));
        assert!(draw(&mut o, 80, 1).text()[0].contains(refusal));
        assert_eq!(o.search.as_ref().unwrap().selected_path(), Some("second/same name.txt"));

        fs::remove_file(f.root.join("second/same name.txt")).unwrap();
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'r')));
        assert!(calls.is_empty());
        assert!(draw(&mut o, 80, 3).text()[2].contains("The selected path no longer exists"));

        for ch in "orjkGg/? q".chars() {
            assert_eq!(o.key(Key::Char(ch)), After::Stay);
        }
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        let rows = draw(&mut o, 80, 3).text();
        assert!(rows[0].contains("same nameorjkGg/? q"));
        assert!(rows[1].contains("No matches"));
        assert!(o.reading.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_find_viewport_must_have_room_for_the_match_before_native_actions_run() {
        use crate::native::{Action, tests::with_fake};

        let f = Fixture::new();
        f.write("selected.txt", "text");
        f.commit("first");
        let mut o = open(&f);
        o.key(Key::Char('/'));
        let rows = draw(&mut o, 16, 1).text();
        assert!(!rows[0].contains("selected.txt"));
        assert_eq!(o.search.as_ref().unwrap().selected_path(), Some("selected.txt"));
        for key in [Key::Ctrl(b'o'), Key::Ctrl(b'r')] {
            let (_, calls) = with_fake(Ok(()), || o.key(key));
            assert!(calls.is_empty());
        }
        assert!(draw(&mut o, 16, 1).text()[0].contains("Widen Find"));

        let rows = draw(&mut o, 64, 1).text();
        assert!(rows[0].contains("selected.txt"));
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'r')));
        assert_eq!(calls, [(Action::Reveal, f.root.join("selected.txt"))]);
    }

    #[cfg(unix)]
    #[test]
    fn changing_between_tree_find_and_inline_reader_needs_a_new_visible_target() {
        use crate::native::{Action, tests::with_fake};

        let f = Fixture::new();
        f.write("a.txt", "first");
        f.write("b.txt", "second");
        f.commit("first");
        let mut o = open(&f);
        draw(&mut o, 80, 12);

        o.key(Key::Char('/'));
        o.paste(Some("b.txt"));
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        assert!(draw(&mut o, 80, 12).text()[11].contains("Show a Find result first"));

        o.key(Key::Esc);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        draw(&mut o, 80, 12);

        o.key(Key::Char('/'));
        o.paste(Some("b.txt"));
        o.key(Key::Enter);
        assert!(o.reading.is_some());
        o.key(Key::Char('q'));
        assert!(o.reading.is_none());
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        draw(&mut o, 80, 12);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert_eq!(calls, [(Action::Open, f.root.join("b.txt"))]);
        o.key(Key::Esc);
        draw(&mut o, 80, 12);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert_eq!(calls, [(Action::Open, f.root.join("a.txt"))]);
    }

    #[test]
    fn closing_an_inline_reader_returns_to_the_find_query_and_selected_result() {
        let f = Fixture::new();
        f.write("alpha.txt", "tree selection");
        f.write("notes-a.txt", "first result");
        f.write("notes-b.txt", "second result");
        f.write("notes-c.txt", "third result");
        f.commit("files");

        for (w, h) in [(36, 12), (80, 24)] {
            for close in [Key::Esc, Key::Char('q')] {
                let mut o = open(&f);
                draw(&mut o, w, h);
                o.key(Key::Char('/'));
                o.paste(Some("notes"));
                draw(&mut o, w, h);
                o.key(Key::Down);
                o.key(Key::Enter);
                assert!(!o.editing());
                assert!(draw(&mut o, w, h).text().iter().any(|row| row.contains("second result")));

                o.key(close);
                assert!(o.editing());
                assert!(draw(&mut o, w, h).text()[0].contains("/ notes"));
                assert_eq!(o.search.as_ref().unwrap().selected_path(), Some("notes-b.txt"));
                o.key(Key::Down);
                o.key(Key::Enter);
                assert!(draw(&mut o, w, h).text().iter().any(|row| row.contains("third result")));
                o.key(close);
                o.key(Key::Esc);
                assert!(o.search.is_none());
                assert_eq!(o.selected_path().as_deref(), Some("alpha.txt"));
            }
        }
    }

    #[test]
    fn actions_shortcuts_on_the_strip_do_not_use_the_last_click_or_tree_cursor() {
        use crate::native::tests::with_fake;

        let f = project();
        let mut o = open(&f);
        let selected = o.selected_path();
        let rows = draw(&mut o, 60, 7).text();
        let y = rows.iter().position(|row| row.contains("notes.txt")).unwrap();
        o.key(Key::Click(2, y));
        for key in [Key::Char('a'), Key::Ctrl(b'a'), Key::Ctrl(b'o'), Key::Ctrl(b'r')] {
            let (after, calls) = with_fake(Ok(()), || o.key(key));
            assert_eq!(after, After::Stay);
            assert!(calls.is_empty());
        }
        assert!(o.actions.is_none());
        assert_eq!(o.selected_path(), selected);
        assert!(draw(&mut o, 60, 7).text()[6].contains("Use / to choose a file"));
        assert!(draw(&mut o, 60, 1).text()[0].contains("Use / to choose a file"));
        o.key(Key::Char('/'));
        assert!(draw(&mut o, 60, 7).text()[0].contains("Find files"));
        assert!(o.reading.is_none());
    }

    #[test]
    fn shrinking_outline_to_the_strip_dismisses_actions_and_points_to_find() {
        let f = project();
        let mut o = open(&f);
        draw(&mut o, 60, 8);
        o.key(Key::Ctrl(b'a'));
        assert!(draw(&mut o, 60, 8).text()[0].contains("Actions"));

        let strip = draw(&mut o, 60, 7).text();
        assert!(o.actions.is_none());
        assert!(strip[6].contains("Use / to choose a file"));
        o.key(Key::Enter);
        assert!(o.reading.is_none());

        o.key(Key::Char('/'));
        o.paste(Some("notes.txt"));
        draw(&mut o, 60, 7);
        o.key(Key::Ctrl(b'a'));
        let menu = draw(&mut o, 60, 7).text();
        assert!(menu[0].contains("notes.txt") && menu[0].contains("Actions"));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_refresh_does_not_reauthorize_a_replaced_project_root() {
        use crate::native::tests::with_fake;

        let f = Fixture::folder();
        f.write("page.txt", "original");
        let mut o = open(&f);
        draw(&mut o, 80, 12);
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert_eq!(calls.len(), 1);

        fs::rename(&f.root, f.root.with_file_name("moved")).unwrap();
        f.write("page.txt", "replacement");
        o.key(Key::Char('r'));
        let (_, calls) = with_fake(Ok(()), || o.key(Key::Ctrl(b'o')));
        assert!(calls.is_empty());
        assert!(draw(&mut o, 80, 12).text()[11].contains("Can't verify the original project folder"));
    }

    fn draw_at(o: &mut Outline, w: usize, h: usize, now: Instant) -> Screen {
        let mut screen = Screen::sized(w, h);
        o.draw_at(&mut screen, now);
        screen
    }

    fn file_row<'a>(rows: &'a [String], name: &str) -> &'a str {
        rows.iter().find(|row| row.split_whitespace().any(|word| word == name)).unwrap().as_str()
    }

    #[test]
    fn the_header_distinguishes_work_to_commit_from_work_to_push() {
        let f = Fixture::new();
        f.write("page.txt", "before\n");
        f.commit("first");
        let mut o = open(&f);
        assert!(draw(&mut o, 60, 10).text()[0].ends_with("✓ all committed"));

        f.push();
        assert!(o.check());
        assert!(draw(&mut o, 60, 10).text()[0].ends_with("✓ all committed and pushed"));

        f.write("page.txt", "after\n");
        assert!(o.check());
        assert!(o.tree.row(o.tree.row_of("page.txt").unwrap()).unwrap().uncommitted);
        f.commit("second");
        f.write("note.txt", "not committed\n");
        assert!(o.check());
        assert!(draw(&mut o, 60, 10).text()[0].ends_with("1 to commit · 1 to push"));
        assert!(draw(&mut o, 29, 10).text()[0].ends_with("○1 ↑1"));
        let pending: Vec<_> = o.pending.iter().map(|f| (f.path.as_str(), f.unpushed)).collect();
        assert_eq!(pending, [("note.txt", false), ("page.txt", true)]);
        assert!(o.tree.row(o.tree.row_of("note.txt").unwrap()).unwrap().uncommitted);
        assert!(!o.tree.row(o.tree.row_of("page.txt").unwrap()).unwrap().uncommitted);

        f.push();
        assert!(o.check());
        assert!(draw(&mut o, 60, 10).text()[0].ends_with("1 to commit"));
        let pending: Vec<_> = o.pending.iter().map(|f| (f.path.as_str(), f.unpushed)).collect();
        assert_eq!(pending, [("note.txt", false)]);
        assert_eq!(o.tree.row(o.tree.row_of("page.txt").unwrap()).unwrap().kind, Kind::None);
    }

    #[test]
    fn a_remote_without_a_branch_to_compare_does_not_look_missing() {
        let f = Fixture::new();
        f.write("page.txt", "a file\n");
        f.commit("first");
        f.git(&["remote", "add", "origin", "https://example.invalid/project.git"]);
        let mut o = open(&f);
        assert!(draw(&mut o, 80, 24).text()[0].ends_with("✓ all committed"));
    }

    #[test]
    fn file_rows_name_the_change_and_the_reader_agrees_on_its_size() {
        let f = Fixture::new();
        f.write("edit.txt", "before\nsame\n");
        f.write("gone.txt", "remove me\n");
        f.write("old.txt", "keep this text\n");
        f.commit("first");
        f.write("edit.txt", "after\nextra\nsame\n");
        f.write("staged.txt", "stage me\n");
        f.write("loose.txt", "not yet tracked\n");
        f.git(&["add", "staged.txt"]);
        f.git(&["mv", "old.txt", "moved.txt"]);
        fs::remove_file(f.root.join("gone.txt")).unwrap();

        let mut o = open(&f);
        let rows = draw(&mut o, 65, 12).text();
        for (name, label) in [
            ("edit.txt", "edited +2 −1"),
            ("staged.txt", "new +1"),
            ("gone.txt", "removed −1"),
            ("moved.txt", "moved"),
            ("loose.txt", "new +1"),
        ] {
            let row = file_row(&rows, name);
            let tail = row.split_once(name).unwrap().1.split_whitespace().collect::<Vec<_>>().join(" ");
            assert_eq!(tail, label, "{row}");
        }
        assert!(!rows.iter().any(|row| row.contains("old.txt")), "{rows:?}");

        let mut reader = Reader::open(&f.root.join("edit.txt")).unwrap();
        let mut screen = Screen::sized(65, 12);
        reader.draw(&mut screen);
        let counts = |row: &str| row.split_whitespace().rev().take(2).collect::<Vec<_>>().join(" ");
        assert_eq!(counts(file_row(&rows, "edit.txt")), counts(&screen.text()[0]));
    }

    #[test]
    fn untracked_line_counts_share_one_byte_budget_and_resume_on_the_next_frame() {
        let f = Fixture::new();
        let body = "x\n".repeat(128 << 10);
        for i in 0..6 {
            f.write(&format!("file{i}.txt"), &body);
        }
        f.write("zero.txt", "");

        let mut o = open(&f);
        assert!(o.pending.iter().all(|file| file.lines_pending && file.stamp.is_none()));
        let first = draw(&mut o, 80, 12).text();
        assert!(file_row(&first, "file0.txt").ends_with("+131072"));
        assert!(file_row(&first, "file3.txt").ends_with('?'));
        assert!(file_row(&first, "zero.txt").ends_with('?'));
        assert!(o.next_frame().is_some());

        let second = draw(&mut o, 80, 12).text();
        assert!(file_row(&second, "file5.txt").ends_with("+131072"));
        assert!(file_row(&second, "zero.txt").ends_with("new"));
        assert!(o.pending.iter().all(|file| !file.lines_pending));
    }

    #[test]
    fn untracked_counts_prioritize_the_scrolled_viewport() {
        let f = Fixture::new();
        for i in 0..96 {
            f.write(&format!("file{i:02}.txt"), "a line\nanother");
        }
        let mut o = open(&f);
        draw(&mut o, 40, 9);
        assert!(o.pending.iter().all(|file| file.lines_pending), "narrow trees have no count column");

        o.key(Key::End);
        let rows = draw(&mut o, 80, 9).text();
        let last = file_row(&rows, "file95.txt");
        assert!(last.trim_end_matches('▐').ends_with("+2"), "{last}");
        assert!(o.pending.iter().find(|f| f.path == "file00.txt").unwrap().lines_pending);
        assert_eq!(o.pending.iter().filter(|f| !f.lines_pending).count(), 8);
    }

    #[test]
    fn untracked_counts_survive_reload_and_are_invalidated_for_an_edited_path() {
        let f = Fixture::new();
        f.write("a.txt", "one\n");
        f.write("b.txt", "one\n");
        let mut o = open(&f);
        draw(&mut o, 80, 12);

        f.write("c.txt", "one\n");
        assert!(o.check());
        assert_eq!(o.pending.iter().map(|f| f.lines_pending).collect::<Vec<_>>(), [false, false, true]);
        let rows = draw(&mut o, 80, 12).text();
        assert!(file_row(&rows, "c.txt").ends_with("+1"));

        f.write("b.txt", "one\ntwo\n");
        assert!(!o.repo.poll(&o.pending), "Git does not report untracked content edits");
        assert!(o.check());
        assert_eq!(o.pending.iter().map(|f| f.lines_pending).collect::<Vec<_>>(), [false, true, false]);
        let rows = draw(&mut o, 80, 12).text();
        assert!(file_row(&rows, "a.txt").ends_with("+1"));
        assert!(file_row(&rows, "b.txt").ends_with("+2"));
        assert!(o.attention.marked_at("b.txt", false).is_some());
    }

    #[test]
    fn manual_reload_refreshes_an_offscreen_untracked_count_without_a_notification() {
        let f = Fixture::new();
        for i in 0..60 {
            f.write(&format!("file{i:02}.txt"), "one\n");
        }
        let mut o = open(&f);
        let tail = "file59.txt";
        o.key(Key::Focus(true));
        o.key(Key::End);
        assert!(file_row(&draw(&mut o, 80, 9).text(), tail).trim_end_matches('▐').ends_with("+1"));
        o.key(Key::Home);
        draw(&mut o, 80, 9);

        f.write(tail, "one\ntwo\n");
        let at = Instant::now();
        o.outline_key(Key::Char('r'), at);
        let wait = o.untracked.next_sweep(at).expect("reload should schedule an offscreen sweep");
        draw_at(&mut o, 80, 9, at + wait);
        o.outline_key(Key::End, at + wait);
        let rows = draw_at(&mut o, 80, 9, at + wait).text();
        assert!(file_row(&rows, tail).trim_end_matches('▐').ends_with("+2"));
    }

    #[test]
    fn one_notification_refreshes_a_large_offscreen_set_without_continued_checks() {
        const FILES: usize = 2_049;
        let f = Fixture::new();
        for i in 0..FILES {
            f.write(&format!("file{i:04}.txt"), "one\n");
        }
        let mut o = open(&f);
        let (head, tail) = ("file0000.txt", "file2048.txt");
        let tail_index = o.pending.iter().position(|f| f.path == tail).unwrap();
        let head_index = o.pending.iter().position(|f| f.path == head).unwrap();
        o.key(Key::Focus(true));
        o.key(Key::End);
        assert!(file_row(&draw(&mut o, 80, 9).text(), tail).trim_end_matches('▐').ends_with("+1"));
        o.key(Key::Home);
        assert!(file_row(&draw(&mut o, 80, 9).text(), head).trim_end_matches('▐').ends_with("+1"));
        for _ in 0..FILES {
            if o.untracked.next_frame().is_none() {
                break;
            }
            draw(&mut o, 80, 9);
        }
        assert_eq!(o.untracked.next_frame(), None, "initial timestamp discovery must finish");
        o.static_marks = true;

        f.write(head, "one\ntwo\n");
        f.write(tail, "one\ntwo\n");
        o.filesystem_changed();
        assert!(o.check());
        assert!(o.pending[head_index].lines_pending, "visible edits should be detected first");
        assert!(!o.pending[tail_index].lines_pending, "the first batch must not scan the whole set");
        let mut now = Instant::now();
        assert!(o.untracked.next_sweep(now).is_some());
        assert!(o.next_frame().is_some_and(|delay| delay < Duration::from_secs(1)));

        f.write("added-after-check", "not part of the timestamp sweep\n");
        let mut batches = 0;
        while let Some(wait) = o.untracked.next_sweep(now) {
            assert!(batches < 100, "the sweep must finish");
            now += wait;
            draw_at(&mut o, 80, 9, now);
            batches += 1;
        }
        assert!(batches >= 32, "offscreen work should stay in short batches");
        assert!(o.pending[tail_index].lines_pending);
        assert!(o.attention.marked_at(tail, false).is_some());
        assert_eq!(o.pending.len(), FILES, "timestamp batches should not refresh Git status");

        o.key(Key::End);
        let rows = draw_at(&mut o, 80, 9, now + Duration::from_secs(5)).text();
        assert!(file_row(&rows, tail).trim_end_matches('▐').ends_with("+2"));
        assert_eq!(o.next_frame(), None, "no further frames once sweep and marks have finished");
    }

    #[cfg(unix)]
    #[test]
    fn binary_and_large_files_are_not_retried_and_links_are_not_followed() {
        let f = Fixture::new();
        f.write("binary.txt", "a\0b");
        f.write("large.txt", &"x".repeat((256 << 10) + 1));
        std::os::unix::fs::symlink("missing.txt", f.root.join("link.txt")).unwrap();
        let mut o = open(&f);
        let rows = draw(&mut o, 80, 12).text();
        assert!(file_row(&rows, "link.txt").ends_with("+1"));
        assert!(file_row(&rows, "binary.txt").ends_with("new"));
        assert!(file_row(&rows, "large.txt").ends_with("new"));
        assert!(o.pending.iter().all(|f| !f.lines_pending));
    }

    #[test]
    fn a_folder_opens_for_pending_work_but_stays_closed_when_the_user_closes_it() {
        let f = project();
        let mut o = open(&f);
        let rows = draw(&mut o, 40, 12).text();
        assert!(rows.iter().any(|row| row == " ▾ src"));
        assert!(rows.iter().any(|row| row.contains("main.rs")));

        o.key(Key::Char('p'));
        o.key(Key::Enter);
        assert!(draw(&mut o, 40, 12).text().iter().any(|row| row.trim_start() == "▸ src 1"));
        f.write("src/deep/util.rs", "fn util() { more(); }\n");
        assert!(o.check());
        let rows = draw(&mut o, 40, 12).text();
        assert!(rows.iter().any(|row| row.contains("▸ src 2")), "{rows:?}");
        assert!(!rows.iter().any(|row| row.contains("main.rs") || row.contains("util.rs")), "{rows:?}");
    }

    #[test]
    fn remembered_folds_survive_a_branch_round_trip_and_pane_restart() {
        let f = Fixture::new();
        f.write("src/main.rs", "fn main() {}\n");
        f.commit("base");
        f.git(&["branch", "without-deep"]);
        f.write("src/deep/util.rs", "fn util() {}\n");
        f.commit("add deep folder");

        let state = Fixture::folder();
        let store = || FoldStore::in_state_dir(&state.root, &f.root);
        let open =
            || Outline::build(Repo::open(&f.root).unwrap(), false, &Preferences::default(), false, Some(store()));
        let mut outline = open();
        outline.sel = outline.tree.row_of("src/").unwrap();
        outline.key(Key::Right);
        outline.sel = outline.tree.row_of("src/deep/").unwrap();
        outline.key(Key::Right);
        assert!(outline.tree.row_of("src/deep/util.rs").is_some());

        f.git(&["switch", "without-deep"]);
        assert!(outline.check());
        assert!(!outline.tree.has_folder("src/deep/"));
        assert_eq!(store().load().unwrap().get("src/deep/"), Some(&true));
        let mut restarted_while_absent = open();
        assert!(!restarted_while_absent.tree.has_folder("src/deep/"));

        f.git(&["switch", "main"]);
        for pane in [&mut outline, &mut restarted_while_absent] {
            assert!(pane.check());
            assert!(pane.tree.row_of("src/deep/util.rs").is_some());
        }
        assert!(open().tree.row_of("src/deep/util.rs").is_some());
    }

    #[test]
    fn opening_every_folder_twice_restores_the_previous_folds() {
        let f = project();
        let mut o = open(&f);
        let before = draw(&mut o, 40, 12).text();
        assert!(before.iter().any(|row| row.contains("▸ deep")));
        o.key(Key::Char('e'));
        let all = draw(&mut o, 40, 12).text();
        assert!(all.iter().any(|row| row.contains("▾ deep")));
        assert!(all.iter().any(|row| row.contains("util.rs")));
        o.key(Key::Char('e'));
        assert_eq!(draw(&mut o, 40, 12).text(), before);
    }

    #[test]
    fn pending_only_hides_untouched_files_and_the_hint_says_how_to_show_them_again() {
        let f = project();
        let mut o = open(&f);
        let all = draw(&mut o, 65, 12).text();
        assert!(all.iter().any(|row| row.contains("README.md")));
        assert!(all[11].contains("c changed only"));

        o.key(Key::Char('c'));
        let pending = draw(&mut o, 65, 12).text();
        assert!(!pending.iter().any(|row| row.contains("README.md")));
        assert!(pending.iter().any(|row| row.contains("main.rs")));
        assert!(pending.iter().any(|row| row.contains("notes.txt")));
        assert!(pending[11].contains("c all files"));
        o.key(Key::Char('c'));
        assert_eq!(draw(&mut o, 65, 12).text(), all);
    }

    #[test]
    fn filtering_the_selected_file_keeps_the_cursor_in_its_nearest_visible_folder() {
        let f = project();
        let mut o = open(&f);
        o.key(Key::Char('e'));
        o.key(Key::Up);
        assert_eq!(o.selected_path().as_deref(), Some("src/deep/util.rs"));

        o.key(Key::Char('c'));
        assert_eq!(o.selected_path().as_deref(), Some("src/"));
    }

    #[test]
    fn restoring_closed_folders_keeps_the_cursor_on_the_folder_that_hides_it() {
        let f = Fixture::folder();
        f.write("a/b/c.txt", "a file\n");
        f.write("other.txt", "another file\n");
        let mut o = open(&f);
        o.key(Key::Enter);
        o.key(Key::Char('e'));
        o.key(Key::Down);
        o.key(Key::Down);
        assert_eq!(o.selected_path().as_deref(), Some("a/b/c.txt"));

        o.key(Key::Char('e'));
        assert_eq!(o.selected_path().as_deref(), Some("a/b/"));
    }

    #[test]
    fn a_phone_width_tree_names_the_selected_file_in_full_with_its_change() {
        let f = project();
        let long = "docs/guides/connections-on-a-slow-mobile-network.md";
        f.write(long, "# Slow networks\n");
        let mut o = open(&f);
        o.key(Key::Focus(true));
        let select = |o: &mut Outline, path: &str| {
            for _ in 0..20 {
                if o.selected_path().as_deref() == Some(path) {
                    return;
                }
                o.key(Key::Down);
            }
            panic!("{path} is not in the tree");
        };
        select(&mut o, long);
        let rows = draw(&mut o, 45, 16).text();
        let row = rows.iter().find(|row| row.contains("connections-on")).unwrap();
        assert!(row.contains('…'), "the tree row is cut: {rows:?}");
        assert_eq!(rows[14].trim_end(), " ↳ connections-on-a-slow-mobile-network.md", "{rows:?}");
        assert!(rows[15].contains("/ find"), "the keys stay on the last row: {rows:?}");

        o.key(Key::Home);
        select(&mut o, "src/main.rs");
        let rows = draw(&mut o, 45, 16).text();
        let line = rows[14].trim_end();
        assert!(line.starts_with(" ↳ main.rs") && line.ends_with("edited +3 −1"), "{rows:?}");

        // Shorter than the keys need, or wider than a phone, the tree keeps every row.
        assert!(!draw(&mut o, 45, 11).text().iter().any(|row| row.contains('↳')));
        assert!(!draw(&mut o, 61, 16).text().iter().any(|row| row.contains('↳')));
        o.key(Key::Focus(false));
        let rows = draw(&mut o, 45, 16).text();
        assert!(!rows.iter().any(|row| row.contains('↳')), "unfocused, the line is blank: {rows:?}");
    }

    #[test]
    fn the_first_tap_on_a_phone_width_tree_does_not_move_it() {
        let f = project();
        for i in 0..12 {
            f.write(&format!("notes/note-{i:02}.md"), "# Note\n");
        }
        let mut o = open(&f);
        o.key(Key::Focus(true));
        for _ in 0..12 {
            o.key(Key::Down);
        }
        // Coming from the shell, Outline is drawn unfocused, then focused by a tap.
        o.key(Key::Focus(false));
        let away = draw(&mut o, 45, 16).text();
        o.key(Key::Focus(true));
        let here = draw(&mut o, 45, 16).text();
        assert!(here[14].contains('↳'), "{here:?}");
        assert_eq!(away[..14], here[..14], "the tree stays where the finger landed");
    }

    #[test]
    fn the_outline_follows_writes_only_when_the_keyboard_is_elsewhere() {
        let f = project();
        let mut o = open(&f);
        o.key(Key::Focus(true));
        let before = o.selected_path().unwrap();
        assert_ne!(before.as_ref(), "src/deep/util.rs");
        f.write("src/deep/util.rs", "fn util() { more(); }\n");
        assert!(o.check());
        assert_eq!(o.selected_path().as_deref(), Some(before.as_ref()));
        let focused = draw(&mut o, 65, 12).text();
        assert!(focused.iter().any(|row| row.contains("util.rs")));
        assert!(!focused[11].contains("following"));

        o.key(Key::Focus(false));
        f.write("src/deep/util.rs", "fn util() { even_more(); }\n");
        assert!(o.check());
        assert_eq!(o.selected_path().as_deref(), Some("src/deep/util.rs"));
        let at = o.note.as_ref().unwrap().1;
        assert_eq!(draw_at(&mut o, 65, 12, at).text()[11].trim_start(), "following util.rs");
    }

    #[test]
    fn a_file_listed_as_removed_and_as_untracked_is_not_marked_when_another_file_changes() {
        let f = Fixture::new();
        f.write("kept.txt", "still on disk\n");
        f.commit("first");
        f.git(&["rm", "-q", "--cached", "kept.txt"]);
        let mut o = open(&f);
        o.key(Key::Focus(false));
        assert_eq!(o.pending.iter().filter(|file| file.path == "kept.txt").count(), 2);

        f.write("other.txt", "unrelated\n");
        assert!(o.check());
        assert!(o.attention.marked_at("other.txt", false).is_some());
        assert!(o.attention.marked_at("kept.txt", false).is_none());
        assert_eq!(o.selected_path().as_deref(), Some("other.txt"));
    }

    #[test]
    fn outline_preferences_keep_selection_and_render_static_git_marks() {
        let f = project();
        let mut o = Outline::with_preferences(
            Repo::open(&f.root).unwrap(),
            false,
            &Preferences {
                icons: IconMode::Off,
                static_marks: true,
                text_git_marks: true,
                follow_activity: false,
                changes_only: true,
                ..Preferences::default()
            },
        );
        o.key(Key::Focus(false));
        let before = o.selected_path().unwrap();
        f.write("src/deep/util.rs", "fn util() { more(); }\n");
        assert!(o.check());
        assert_eq!(o.selected_path().as_deref(), Some(before.as_ref()));
        let rows = draw(&mut o, 35, 12).text();
        let row = file_row(&rows, "util.rs");
        assert!(row.starts_with('•') && row.contains("M C util.rs"), "{row}");
        assert!(!rows.iter().any(|row| row.contains('▾') || row.contains("README.md")), "{rows:?}");
    }

    #[test]
    fn at_seven_rows_the_tree_becomes_a_strip_of_pending_files() {
        let f = project();
        let mut o = open(&f);
        let tree = draw(&mut o, 40, 8).text();
        assert!(tree.iter().any(|row| row.contains("▾ src")));
        assert!(tree.iter().any(|row| row.contains("README.md")));
        let strip = draw(&mut o, 40, 7).text();
        assert!(strip.iter().any(|row| row.contains("main.rs src")));
        assert!(strip.iter().any(|row| row.contains("notes.txt")));
        assert!(!strip.iter().any(|row| row.contains("▾ src") || row.contains("README.md")));
    }

    #[test]
    fn the_twelfth_row_shows_the_key_hint() {
        let f = project();
        let mut o = open(&f);
        assert!(!draw(&mut o, 65, 11).text().iter().any(|row| row.contains("? help")));
        let tall = draw(&mut o, 65, 12).text();
        assert!(tall[11].contains("? help"), "{tall:?}");
    }

    #[test]
    fn the_outline_hint_uses_key_names_and_keeps_help_last_when_narrow() {
        let f = Fixture::folder();
        f.write("page.txt", "a file\n");
        let mut o = open(&f);
        assert_eq!(draw(&mut o, 60, 12).text()[11], " / find · e open all · q quit · a Actions · ? help");
        assert_eq!(draw(&mut o, 28, 12).text()[11], " / find a Actions ? help");
        assert_eq!(draw(&mut o, 24, 12).text()[11], " / find · ? help");
        let help = o.help();
        help.assert_rows_fit(26);
        assert!(help.text().contains("a Ctrl-A  item actions"));
        assert!(help.text().contains("Ctrl-T Ctrl-A  actions"));
    }

    #[test]
    fn a_wide_tree_has_columns_for_the_kind_and_size_of_a_change() {
        let f = project();
        let mut o = open(&f);
        let narrow = draw(&mut o, 51, 10).text();
        let wide = draw(&mut o, 52, 10).text();
        assert!(file_row(&narrow, "main.rs").ends_with("main.rs"));
        let row = file_row(&wide, "main.rs");
        assert!(row.contains("edited") && row.ends_with("+3 −1"), "{row}");
    }

    #[test]
    fn clicks_refer_to_the_painted_layout_until_the_next_frame() {
        let f = project();
        let mut o = open(&f);
        let mut screen = draw(&mut o, 60, 11);
        let y = screen.text().iter().position(|row| row.contains("README.md")).unwrap();
        let before = o.selected_path();
        screen.resize(90, 11);
        o.key(Key::Click(65, y));
        assert_eq!(o.selected_path(), before);

        o.draw(&mut screen);
        o.key(Key::Click(65, y));
        assert_eq!(o.selected_path().as_deref(), Some("README.md"));
    }

    #[test]
    fn clicking_after_batched_scroll_still_selects_the_file_under_the_pointer() {
        let f = Fixture::folder();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt", "g.txt"] {
            f.write(name, name);
        }
        let mut o = open(&f);
        let at = Instant::now();
        assert!(draw_at(&mut o, 40, 4, at).text()[3].contains("c.txt"));

        o.outline_key(Key::WheelDown, at);
        o.outline_key(Key::Click(4, 3), at);
        assert_eq!(o.selected_path().as_deref(), Some("c.txt"));
        assert!(draw_at(&mut o, 40, 4, at).text()[3].contains("c.txt"));
        o.outline_key(Key::Click(4, 3), at);
        assert!(o.reading.is_some());
    }

    #[test]
    fn unrelated_input_breaks_a_file_double_click() {
        let f = Fixture::folder();
        f.write("page.txt", "a file\n");
        for intervening in [Key::Down, Key::Click(3, 3), Key::Click(15, 1)] {
            let mut o = open(&f);
            let at = Instant::now();
            draw_at(&mut o, 40, 4, at);
            let target = Key::Click(3, 1);
            o.outline_key(target, at);
            o.outline_key(intervening, at);
            o.outline_key(target, at);
            assert!(o.reading.is_none(), "{intervening:?}");
            o.outline_key(target, at);
            assert!(o.reading.is_some(), "{intervening:?}");
        }
    }

    #[test]
    fn a_click_after_the_reader_closes_waits_for_a_tree_frame() {
        let f = Fixture::folder();
        f.write("a.txt", "first\n");
        f.write("b.txt", "second\n");
        let mut o = open(&f);
        let at = Instant::now();
        draw_at(&mut o, 40, 4, at);
        o.outline_key(Key::Enter, at);
        o.outline_key(Key::Char('q'), at);
        o.outline_key(Key::Click(3, 2), at);
        assert_eq!(o.selected_path().as_deref(), Some("a.txt"));

        draw_at(&mut o, 40, 4, at);
        o.outline_key(Key::Click(3, 2), at);
        assert_eq!(o.selected_path().as_deref(), Some("b.txt"));
    }

    #[test]
    fn clicks_after_a_fold_wait_until_new_rows_are_painted() {
        let f = Fixture::folder();
        f.write("a/nested.txt", "nested\n");
        f.write("b.txt", "root\n");
        let mut o = open(&f);
        let at = Instant::now();
        assert!(draw_at(&mut o, 40, 8, at).text()[2].contains("b.txt"));
        o.outline_key(Key::Click(4, 1), at);
        o.outline_key(Key::Click(4, 2), at);
        assert_eq!(o.selected_path().as_deref(), Some("a/"));

        assert!(draw_at(&mut o, 40, 8, at).text()[2].contains("nested.txt"));
        o.outline_key(Key::Click(4, 2), at);
        assert_eq!(o.selected_path().as_deref(), Some("a/nested.txt"));
    }

    #[test]
    fn the_strip_can_step_back_from_its_last_column_before_redrawing() {
        let f = Fixture::new();
        for path in ["a.txt", "b.txt", "c.txt"] {
            f.write(path, "pending\n");
        }
        let mut o = open(&f);
        draw(&mut o, 20, 1);
        o.key(Key::End);
        assert_eq!(o.strip_col, 2);
        o.key(Key::Left);
        assert_eq!(o.strip_col, 1);
    }

    #[test]
    fn the_strip_double_click_opens_the_painted_file_without_single_click_scrolling() {
        let f = Fixture::new();
        for name in 'a'..='i' {
            f.write(&format!("{name}.txt"), &format!("contents of {name}\n"));
        }
        let mut o = open(&f);
        let at = Instant::now();
        draw_at(&mut o, 34, 5, at);
        o.outline_key(Key::Right, at);
        let strip = draw_at(&mut o, 34, 5, at).text();
        assert_eq!(o.strip_col, 1);
        assert_eq!(strip[1].match_indices(".txt").count(), 2, "{strip:?}");
        let start = strip[1].rfind(".txt").unwrap() - 1;
        let name = &strip[1][start..start + 5];
        let x = crate::width::str_width(&strip[1][..start]);
        assert!(x > 17, "{strip:?}");
        let click = Key::Click(x, 1);

        o.outline_key(click, at);
        assert!(o.reading.is_none());
        assert_eq!(o.strip_col, 1);
        assert_eq!(draw_at(&mut o, 34, 5, at).text(), strip);

        assert_eq!(o.outline_key(click, at + Duration::from_millis(10)), After::Stay);
        assert!(o.reading.is_some());
        assert!(draw_at(&mut o, 40, 8, at).text()[0].contains(name));
    }

    #[test]
    fn strip_padding_heading_and_scroll_indicators_cannot_arm_or_open_a_file() {
        let f = Fixture::new();
        for name in 'a'..='e' {
            f.write(&format!("{name}.txt"), "pending\n");
        }
        let mut o = open(&f);
        let at = Instant::now();
        let strip = draw_at(&mut o, 34, 5, at).text();
        assert_eq!(strip[1].match_indices(".txt").count(), 2, "{strip:?}");
        assert_eq!(strip[2].match_indices(".txt").count(), 1, "{strip:?}");
        let misses = [
            Key::Click(0, 1),  // Left margin.
            Key::Click(13, 1), // Beyond the end of the first entry.
            Key::Click(17, 1), // Between columns.
            Key::Click(20, 2), // Empty row in the second column.
            Key::Click(30, 0), // Project heading.
            Key::Click(34, 1), // Outside the pane.
        ];
        for click in misses {
            o.outline_key(click, at);
            o.outline_key(click, at);
            assert!(o.clicked.is_none() && o.reading.is_none(), "{click:?}");
        }

        assert!(draw_at(&mut o, 17, 5, at).text()[4].ends_with('›'));
        o.outline_key(Key::Click(16, 4), at);
        assert!(o.clicked.is_none());
        o.outline_key(Key::End, at);
        assert!(draw_at(&mut o, 17, 5, at).text()[1].starts_with('‹'));
        o.outline_key(Key::Click(0, 1), at);
        assert!(o.clicked.is_none());
    }

    #[test]
    fn strip_clicks_wait_for_a_new_frame_after_pending_files_change() {
        let f = Fixture::new();
        f.write("first.txt", "first\n");
        let mut o = open(&f);
        let at = Instant::now();
        let click = Key::Click(4, 1);
        assert!(draw_at(&mut o, 40, 5, at).text()[1].contains("first.txt"));
        o.outline_key(click, at);
        assert!(o.clicked.is_some());

        fs::remove_file(f.root.join("first.txt")).unwrap();
        f.write("other.txt", "replacement\n");
        o.reload();
        assert!(o.clicked.is_none());
        o.outline_key(click, at);
        o.outline_key(click, at);
        assert!(o.clicked.is_none() && o.reading.is_none());

        assert!(draw_at(&mut o, 40, 5, at).text()[1].contains("other.txt"));
        o.outline_key(click, at);
        assert!(o.reading.is_none());
        o.outline_key(click, at);
        assert!(o.reading.is_some());
        assert!(draw_at(&mut o, 40, 8, at).text()[0].contains("other.txt"));
    }

    #[test]
    fn a_strip_click_is_forgotten_when_its_file_leaves_the_cell() {
        let f = Fixture::new();
        f.write("tides.ts", "export const tides = [];\n");
        let mut o = open(&f);
        let at = Instant::now();
        let click = Key::Click(4, 1);
        draw_at(&mut o, 40, 5, at);
        o.outline_key(click, at);
        assert!(o.clicked.is_some());

        assert!(draw_at(&mut o, 40, 3, at).text()[0].contains("tides.ts"));
        assert!(o.clicked.is_none());
        draw_at(&mut o, 40, 5, at);
        o.outline_key(click, at);
        assert!(o.reading.is_none());
        o.outline_key(click, at);
        assert!(o.reading.is_some());

        o.outline_key(Key::Char('q'), at);
        o.outline_key(click, at);
        o.outline_key(click, at);
        assert!(o.clicked.is_none() && o.reading.is_none());
    }

    #[test]
    fn strip_clicks_after_batched_scroll_still_target_the_painted_column() {
        let f = Fixture::new();
        for name in ["a.txt", "b.txt", "c.txt"] {
            f.write(name, "pending\n");
        }
        let mut o = open(&f);
        let at = Instant::now();
        let strip = draw_at(&mut o, 17, 1, at).text();
        let name = strip[0].split_whitespace().find(|word| word.ends_with(".txt")).unwrap();
        let click = Key::Click(4, 0);

        o.outline_key(Key::End, at);
        o.outline_key(click, at);
        assert_eq!(o.strip_col, 2);
        assert!(o.reading.is_none());
        o.outline_key(click, at);
        assert!(o.reading.is_some());
        assert!(draw_at(&mut o, 40, 8, at).text()[0].contains(name));
    }

    #[test]
    fn next_and_previous_pending_follow_tree_order_open_folders_and_wrap() {
        let f = project();
        f.write("src/deep/util.rs", "fn util() { more(); }\n");
        let mut o = open(&f);
        assert_eq!(o.selected_path().as_deref(), Some("src/deep/util.rs"));
        o.key(Key::Char('p'));
        o.key(Key::Enter);
        assert!(!draw(&mut o, 40, 12).text().iter().any(|row| row.contains("util.rs")));
        o.key(Key::Char('n'));
        assert_eq!(o.selected_path().as_deref(), Some("src/deep/util.rs"));
        assert!(draw(&mut o, 40, 12).text().iter().any(|row| row.contains("util.rs")));
        for (key, paths) in [
            ('n', ["src/main.rs", "notes.txt", "src/deep/util.rs"]),
            ('N', ["notes.txt", "src/main.rs", "src/deep/util.rs"]),
        ] {
            for path in paths {
                o.key(Key::Char(key));
                assert_eq!(o.selected_path().as_deref(), Some(path));
            }
        }
    }

    #[test]
    fn a_pending_jump_in_a_clean_tree_shows_a_timed_notice() {
        let f = Fixture::new();
        f.write("clean.txt", "unchanged\n");
        f.commit("first");
        let mut o = open(&f);
        draw(&mut o, 40, 12);

        for changes_only in [false, true] {
            if changes_only {
                o.key(Key::Char('c'));
            }
            for key in ['n', 'N'] {
                let selected = o.selected_path();
                assert_eq!(selected.is_none(), changes_only);
                assert_eq!(o.key(Key::Char(key)), After::Stay);
                assert_eq!(o.selected_path(), selected);
                let at = o.note.as_ref().unwrap().1;
                let just_before = at + NOTE - Duration::from_millis(1);
                assert_eq!(draw_at(&mut o, 40, 12, just_before).text()[11], " No changed files");
                assert_ne!(draw_at(&mut o, 40, 12, at + NOTE).text()[11], " No changed files");
            }
        }
    }

    #[test]
    fn a_pending_jump_finds_a_folded_singleton_and_only_notices_on_the_file() {
        let f = Fixture::new();
        f.write("src/edit.txt", "before\n");
        f.write("clean.txt", "unchanged\n");
        f.commit("first");
        f.write("src/edit.txt", "after\n");

        for key in ['n', 'N'] {
            let mut o = open(&f);
            o.key(Key::Char('c'));
            o.key(Key::Char('p'));
            o.key(Key::Enter);
            assert_eq!(o.selected_path().as_deref(), Some("src/"));
            assert!(o.tree.row_of("src/edit.txt").is_none());
            draw(&mut o, 40, 12);

            assert_eq!(o.key(Key::Char(key)), After::Stay);
            assert_eq!(o.selected_path().as_deref(), Some("src/edit.txt"));
            assert!(o.note.is_none());
            assert_eq!(o.key(Key::Char(key)), After::Stay);
            assert_eq!(o.selected_path().as_deref(), Some("src/edit.txt"));
            assert_eq!(draw(&mut o, 40, 12).text()[11], " Only changed file");
        }
    }

    #[test]
    fn jumps_and_change_columns_follow_a_rename_into_a_closed_folder() {
        let f = Fixture::new();
        let original = "a long line that stays the same\n";
        f.write("a.txt", original);
        f.write("b.txt", "b\n");
        f.write("folder/keep.txt", "keep\n");
        f.commit("first");
        f.write("a.txt", &format!("{original}an edit\n"));
        let mut o = open(&f);
        let before = draw(&mut o, 80, 24).text();
        assert!(file_row(&before, "a.txt").ends_with("edited +1"));
        o.key(Key::Char('g'));
        o.key(Key::Enter);
        o.key(Key::Enter);
        o.key(Key::Focus(true));

        f.git(&["mv", "a.txt", "folder/moved.txt"]);
        fs::remove_file(f.root.join("b.txt")).unwrap();
        assert!(o.check());
        let closed = draw(&mut o, 80, 24).text();
        assert!(closed.iter().any(|row| row.contains("▸ folder 1")), "{closed:?}");
        assert!(file_row(&closed, "b.txt").contains("removed"));
        assert!(!closed.iter().any(|row| row.contains("a.txt") || row.contains("moved.txt")));
        o.key(Key::Char('n'));
        assert_eq!(o.selected_path().as_deref(), Some("folder/moved.txt"));
        let opened = draw(&mut o, 80, 24).text();
        let moved = file_row(&opened, "moved.txt");
        let removed = file_row(&opened, "b.txt");
        let col = |row: &str, label| crate::width::str_width(row.split_once(label).unwrap().0);
        assert_eq!(col(moved, "moved "), col(removed, "removed"));
        o.key(Key::Char('n'));
        assert_eq!(o.selected_path().as_deref(), Some("b.txt"));
    }

    #[test]
    fn a_new_file_can_be_read_when_it_replaces_a_folder() {
        let f = Fixture::new();
        f.write("shape/old.txt", "old contents\n");
        f.commit("first");
        let mut o = open(&f);
        o.key(Key::Focus(true));
        fs::remove_dir_all(f.root.join("shape")).unwrap();
        f.write("shape", "new contents\n");
        assert!(o.check());
        let rows = draw(&mut o, 80, 24).text();
        assert!(rows.iter().any(|row| row.contains("▾ shape")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("old.txt") && row.contains("removed")), "{rows:?}");

        o.key(Key::Char('n'));
        o.key(Key::Char('n'));
        o.key(Key::Enter);
        let reader = draw(&mut o, 80, 24).text();
        assert!(reader.iter().any(|row| row.contains("new contents")), "{reader:?}");
    }

    #[test]
    fn a_live_change_keeps_the_file_visible_in_a_one_row_strip() {
        let f = Fixture::new();
        let mut o = open(&f);
        o.key(Key::Focus(false));
        f.write("new.txt", "a new file\n");
        assert!(o.check());
        let rows = draw(&mut o, 80, 1).text();
        assert_eq!(rows, [" • new.txt"]);
    }

    #[test]
    fn a_tree_note_does_not_cover_the_cursor() {
        let f = Fixture::folder();
        for name in ["a.txt", "b.txt", "c.txt", "last.txt"] {
            f.write(name, "a file\n");
        }
        let mut o = open(&f);
        o.key(Key::End);
        o.say("Cannot open this file");
        let at = o.note.as_ref().unwrap().1;
        let frame = draw_at(&mut o, 80, 5, at);
        let rows = frame.text();
        assert_eq!(rows[4], " Cannot open this file");
        assert!(rows[3].contains("last.txt") && frame.bar_at(3), "{rows:?}");
    }

    #[test]
    fn reading_in_the_outline_pane_returns_to_the_same_cursor_on_quit() {
        let f = project();
        let mut o = open(&f);
        o.key(Key::Char('n'));
        let before = draw(&mut o, 65, 12);
        let rows = before.text();
        let cursor = rows.iter().position(|row| row.contains("notes.txt")).unwrap();
        assert!(before.bar_at(cursor));
        assert_eq!(o.key(Key::Enter), After::Stay);
        let reader = draw(&mut o, 65, 12).text();
        assert!(reader[0].contains("notes.txt"));
        assert_eq!(reader[1], " 1 + one");
        assert_eq!(o.key(Key::Char('q')), After::Stay);
        let back = draw(&mut o, 65, 12);
        assert_eq!(back.text(), rows);
        assert!(back.bar_at(cursor));
    }

    #[test]
    fn a_plain_folder_has_no_git_counts_and_picks_up_new_files_on_check() {
        let f = Fixture::folder();
        f.write("sub/a.txt", "a\n");
        f.write("b.txt", "b\n");
        let mut o = open(&f);
        assert_eq!(draw(&mut o, 40, 8).text(), [" project", " ▸ sub", " • b.txt", "", "", "", "", ""]);
        o.key(Key::Enter);
        assert!(draw(&mut o, 40, 8).text().iter().any(|row| row.contains("a.txt")));
        f.write("sub/new.txt", "new\n");
        assert!(o.check());
        let rows = draw(&mut o, 40, 8).text();
        assert_eq!(rows[0], " project");
        assert!(rows.iter().any(|row| row.contains("new.txt")), "{rows:?}");
    }

    #[test]
    fn a_giant_flat_folder_is_bounded_and_marks_the_partial_tree() {
        let f = Fixture::folder();
        for i in 0..walk::CAP {
            fs::File::create(f.root.join(format!("entry-{i:05}.txt"))).unwrap();
        }
        f.write(".DS_Store", "");
        let mut o = open(&f);
        assert_eq!(o.listing.paths.len(), walk::CAP);
        assert!(!o.listing.truncated, "exactly the limit is still a complete listing");

        f.write("one-more.txt", "");
        assert!(o.check());
        assert_eq!(o.listing.paths.len(), walk::CAP);
        assert!(o.listing.truncated);
        let views = [(60, 8, "Showing a partial listing"), (20, 2, "Partial"), (37, 1, "Partial listing")];
        for (width, height, notice) in views {
            let rows = draw(&mut o, width, height).text();
            assert!(rows[0].contains(notice), "{rows:?}");
            assert!(rows.iter().any(|row| row.contains("entry-")), "{rows:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unrepresentable_git_paths_are_not_reported_as_clean() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;

        let f = Fixture::new();
        fs::write(f.root.join(OsStr::from_bytes(b"invalid-\xff")), "unrepresentable\n").unwrap();
        let mut o = open(&f);
        let views = [(3, 1, "!"), (40, 1, "partial listing"), (40, 2, "partial listing"), (70, 8, "partial listing")];
        for (width, height, notice) in views {
            let rows = draw(&mut o, width, height).text();
            assert!(rows[0].contains(notice), "{rows:?}");
            assert!(rows.iter().all(|r| !r.contains("committed") && !r.contains("No files")), "{rows:?}");
            o.key(Key::End);
        }

        f.write("known.txt", "representable\n");
        o.key(Key::Char('r'));
        let rows = draw(&mut o, 80, 8).text();
        assert!(rows[0].contains("1 to commit") && rows[0].contains("partial listing"), "{rows:?}");
        assert!(rows[1].contains("known.txt"), "{rows:?}");
    }

    #[test]
    fn a_plain_folder_outline_promotes_on_explicit_refresh_even_with_a_gitfile() {
        let f = Fixture::folder();
        f.write("page.txt", "before\n");
        let mut outline = open(&f);
        let git_dir = f.root.with_file_name("metadata");
        f.git(&["init", "-q", "--template=", "-b", "main", "--separate-git-dir", git_dir.to_str().unwrap()]);
        f.commit("first");
        f.write("page.txt", "after\n");

        assert_eq!(outline.key(Key::Char('r')), After::Stay);
        assert!(draw(&mut outline, 60, 8).text()[0].ends_with("1 to commit"));
        assert_eq!(outline.watch_scope().roots, [f.root.clone(), git_dir]);
    }

    #[test]
    fn a_failed_git_read_keeps_the_tree_until_the_repository_answers_again() {
        let f = Fixture::new();
        f.write("page.txt", "first\n");
        f.commit("first");
        let mut o = open(&f);
        let before = draw(&mut o, 60, 10).text();
        let index = f.root.join(".git/index");
        let saved = fs::read(&index).unwrap();
        f.write(".git/index", "corrupt index");
        assert!(o.check());
        let failed = draw(&mut o, 60, 10).text();
        assert!(failed[0].ends_with("git did not answer"), "{failed:?}");
        assert_eq!(failed[1..], before[1..]);

        fs::write(index, saved).unwrap();
        assert!(o.check());
        assert_eq!(draw(&mut o, 60, 10).text(), before);
    }

    #[test]
    fn a_git_error_is_not_reported_as_clean_in_a_one_row_strip() {
        let f = project();
        let mut o = open(&f);
        f.write(".git/index", "corrupt index");
        assert!(o.check());
        assert_eq!(draw(&mut o, 80, 1).text(), [" git did not answer"]);
    }

    #[test]
    fn the_strip_overflow_arrow_leaves_the_last_filename_readable() {
        let f = Fixture::new();
        for path in ["a-long.txt", "b-long.txt", "c-long.txt"] {
            f.write(path, "pending\n");
        }
        let mut o = open(&f);
        let rows = draw(&mut o, 22, 1).text();
        assert!(rows[0].contains("-long.txt") && rows[0].ends_with('›'), "{rows:?}");
    }

    #[test]
    fn a_ten_column_pane_can_still_show_a_short_filename() {
        let f = Fixture::folder();
        f.write("猫.txt", "a file\n");
        let mut o = open(&f);
        let rows = draw(&mut o, 10, 20).text();
        assert!(rows.iter().any(|row| row.contains("猫.txt")), "{rows:?}");
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_not_reported_as_empty() {
        let f = Fixture::folder();
        f.write("page.txt", "a file\n");
        let mut o = open(&f);
        let away = f.root.with_file_name("moved");
        fs::rename(&f.root, &away).unwrap();
        assert!(o.check());
        let rows = draw(&mut o, 40, 8).text();
        assert_eq!(rows[1], " Cannot read this folder.");

        fs::rename(away, &f.root).unwrap();
        assert!(o.check());
        assert!(draw(&mut o, 40, 8).text()[1].contains("page.txt"));
    }

    #[test]
    fn an_incomplete_plain_listing_warns_even_in_a_short_pane() {
        let f = Fixture::folder();
        f.write("page.txt", "a file\n");
        let mut o = open(&f);
        o.listing.unreadable = true;
        let rows = draw(&mut o, 40, 1).text();
        assert!(rows[0].contains("page.txt") && rows[0].contains("partial listing"), "{rows:?}");
        let rows = draw(&mut o, 24, 2).text();
        assert!(rows[0].contains("Cannot list all files") && rows[1].contains("page.txt"), "{rows:?}");
    }

    #[test]
    fn a_narrow_tree_shows_the_whole_closed_folder_count() {
        let f = Fixture::new();
        for i in 0..16 {
            f.write(&format!("abcdefghijklmnopqrstuv/file-{i}.txt"), "changed\n");
        }
        let mut o = open(&f);
        o.key(Key::Char('p'));
        o.key(Key::Char(' '));
        let rows = draw(&mut o, 28, 20).text();
        assert!(rows[1].ends_with("… 16"), "{rows:?}");
    }

    #[test]
    fn a_mark_seen_in_the_outline_fades_after_focus_leaves() {
        let f = project();
        let mut o = open(&f);
        let now = Instant::now();
        o.attention.focus(true, now - Duration::from_secs(1));
        o.mark_files(&[], now);
        let rows = draw_at(&mut o, 65, 12, now).text();
        assert!(!file_row(&rows, "main.rs").starts_with(' '), "{rows:?}");

        o.attention.focus(false, now + Duration::from_secs(1));
        let rows = draw_at(&mut o, 65, 12, now + Duration::from_secs(4)).text();
        assert!(file_row(&rows, "main.rs").starts_with(' '), "{rows:?}");
    }

    #[test]
    fn an_initial_git_error_keeps_the_outline_usable_until_git_answers() {
        let f = project();
        let index = f.root.join(".git/index");
        let saved = fs::read(&index).unwrap();
        f.write(".git/index", "corrupt index");
        let mut o = open(&f);
        let rows = draw(&mut o, 80, 24).text();
        assert!(rows[0].ends_with("git did not answer"), "{rows:?}");
        assert!(rows[1].is_empty(), "{rows:?}");
        assert!(draw(&mut o, 10, 20).text()[0].contains("! git"));

        for key in ['c', 'e'] {
            assert_eq!(o.key(Key::Char(key)), After::Stay);
            assert!(draw(&mut o, 80, 24).text()[0].ends_with("git did not answer"));
        }

        fs::write(index, saved).unwrap();
        assert!(o.check());
        assert!(draw(&mut o, 80, 24).text()[0].ends_with("2 to commit"));
    }

    #[test]
    fn clicks_on_a_note_cannot_open_a_hidden_file() {
        let f = Fixture::folder();
        f.write("page.txt", "a file\n");
        let mut o = open(&f);
        o.say("Cannot open this file");
        let at = o.note.as_ref().unwrap().1;
        draw_at(&mut o, 40, 1, at);
        o.outline_key(Key::Click(3, 0), at);
        o.outline_key(Key::Click(3, 0), at);
        assert!(o.reading.is_none());
        assert_eq!(draw_at(&mut o, 40, 1, at).text(), [" Cannot open this file"]);
    }
}
