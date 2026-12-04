//! Compares committed trees, from a branch's merge base or between exact endpoints.
//!
//! A *comparison* pins both named commits, and for branch review their merge
//! base. Files are read by object ID, so a branch that moves afterwards changes nothing on
//! screen until the person asks to compare again. Uncommitted work in the
//! checkout is never part of a comparison; it is listed apart from it. Nothing is
//! fetched or checked out. Review marks are kept separately in Milo's local state.

#[cfg(test)]
mod checkpoint_tests;
#[cfg(test)]
mod note_tests;
mod notes;
mod pane;
mod queue;
#[cfg(test)]
mod tests;

use std::fmt::Write as _;
use std::path::Path;

use crate::diff::{Line, LineKind};
use crate::git::compare::{ComparedFile, ComparedFiles, Named, Objects, Refusal, Trees};
use crate::git::{Kind, Repo};
use crate::reader::{Reader, compared_lines};

pub use pane::Compare;

/// The tip a comparison reviews when the person names none.
pub const CHECKOUT: &str = "HEAD";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Branch,
    Exact,
}

impl Mode {
    fn objects(self) -> Objects {
        match self {
            Self::Branch => Objects::WithReplacements,
            Self::Exact => Objects::Original,
        }
    }

    fn label(self, side: Side) -> &'static str {
        match (self, side) {
            (Self::Branch, Side::Old) => "merge base",
            (Self::Branch, Side::New) => "tip",
            (Self::Exact, Side::Old) => "old",
            (Self::Exact, Side::New) => "new",
        }
    }

    fn range(self) -> &'static str {
        match self {
            Self::Branch => "the merge base and the tip",
            Self::Exact => "the old and new commits",
        }
    }

    fn unchanged_path(self, path: &str) -> String {
        format!("{} did not change between {}", plain(path), self.range())
    }
}

/// One side of a comparison. A removed line has a number only on the old side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// The file at the comparison's starting commit.
    Old,
    /// The file at the comparison's ending commit.
    New,
}

/// A line of one side of a comparison, counted from one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub side: Side,
    pub line: u32,
}

/// The named commits and the actual starting point of their comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    pub base: Named,
    pub tip: Named,
    pub mode: Mode,
    old: String,
}

impl Comparison {
    /// Resolves both names now, and refuses rather than choose when a name or the
    /// merge base is missing or could be more than one.
    pub fn pin(repo: &Repo, base: &str, tip: &str, mode: Mode) -> Result<Self, Refusal> {
        let base = repo.name_commit(base, mode.objects())?;
        let tip = repo.name_commit(tip, mode.objects())?;
        let old = match mode {
            Mode::Branch => repo.only_merge_base(&base.hash, &tip.hash)?,
            Mode::Exact => base.hash.clone(),
        };
        Ok(Self { base, tip, mode, old })
    }

    /// The commit a side of this comparison is read at.
    pub fn revision(&self, side: Side) -> &str {
        match side {
            Side::Old => &self.old,
            Side::New => &self.tip.hash,
        }
    }

    fn empty_message(&self) -> String {
        match self.mode {
            Mode::Exact => "The old and new trees are identical.".into(),
            Mode::Branch if self.old == self.tip.hash => {
                "Nothing to review: the tip is already part of the base.".into()
            }
            Mode::Branch => "No file differs between the merge base and the tip.".into(),
        }
    }

    pub fn files(&self, repo: &Repo) -> Result<ComparedFiles, Refusal> {
        repo.compared_files(self.trees()).ok_or(Refusal::Git)
    }

    /// The file as lines with its changes marked, or why it cannot be shown as text.
    pub fn lines(&self, repo: &Repo, file: &ComparedFile) -> Result<Vec<Line>, &'static str> {
        compared_lines(repo, self.trees(), file)
    }

    fn trees(&self) -> Trees<'_> {
        Trees { old: &self.old, new: &self.tip.hash, objects: self.mode.objects() }
    }

    /// A reader over the file at the new endpoint, with changes marked. Ordinary reader
    /// behaviour then shows its first change; `first_change` says where that is.
    pub fn reader(&self, repo: &Repo, file: &ComparedFile, lines: Result<Vec<Line>, &'static str>) -> Reader {
        Reader::compared(repo, file.path.clone(), &self.tip.hash, &self.old, lines)
    }

    /// Says where `place` is, naming the revision it is in.
    pub fn describe(&self, place: Place) -> String {
        let hash = short(self.revision(place.side));
        let label = self.mode.label(place.side);
        match (self.mode, place.side) {
            (Mode::Exact, _) => format!("{label} {hash}:{}", place.line),
            (Mode::Branch, Side::New) => format!("line {} at the {label} {hash}", place.line),
            (Mode::Branch, Side::Old) => format!("removed at line {} of the {label} {hash}", place.line),
        }
    }
}

/// Where a file's first change is, or why it has no line to go to. A change that
/// replaces lines is placed at its first new line; one that only removes lines,
/// at the first removed line in the old commit, never at a line of the tip or of
/// the checkout that happens to have the same number.
pub fn first_change(file: &ComparedFile, lines: &Result<Vec<Line>, &'static str>) -> Result<Place, &'static str> {
    if file.binary {
        return Err("Not text, so there is no line to go to.");
    }
    let lines = lines.as_ref().map_err(|why| *why)?;
    let Some(start) = lines.iter().position(|line| line.kind != LineKind::Same) else {
        return Err(if file.from.is_some() {
            "Moved without changing a line."
        } else if file.mode_only() {
            "Only its mode changed."
        } else {
            "No line changed."
        });
    };
    let block = lines[start..].iter().take_while(|line| line.kind != LineKind::Same);
    Ok(match block.clone().find(|line| line.kind == LineKind::Add) {
        Some(added) => Place { side: Side::New, line: added.number },
        None => Place { side: Side::Old, line: lines[start].number },
    })
}

fn short(hash: &str) -> &str {
    &hash[..hash.len().min(7)]
}

/// Text from Git or a person, safe to print: control characters are written as escapes.
fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

/// What happened to a file, as one letter.
fn letter(kind: Kind) -> &'static str {
    match kind {
        Kind::Added | Kind::Untracked => "A",
        Kind::Deleted => "D",
        Kind::Renamed => "R",
        Kind::Conflict => "U",
        Kind::Modified | Kind::None => "M",
    }
}

/// The repository holding `dir`, or why there is none to compare in.
fn project(dir: &Path) -> Result<Repo, String> {
    let repo = Repo::open_to_read(dir).ok_or("the current directory cannot be read")?;
    if repo.git_unavailable() {
        return Err(crate::git::GIT_UNAVAILABLE.to_string());
    }
    if !repo.git {
        return Err("not in a Git repository; run milo compare inside one".to_string());
    }
    Ok(repo)
}

/// The comparison and its files as text, for `milo compare --print`.
pub fn print(dir: &Path, base: &str, tip: &str, mode: Mode) -> Result<String, String> {
    let mut repo = project(dir)?;
    let comparison = Comparison::pin(&repo, base, tip, mode).map_err(|why| why.to_string())?;
    let files = comparison.files(&repo).map_err(|why| why.to_string())?;
    let mut out = String::new();
    let width = comparison.base.name.chars().count().max(comparison.tip.name.chars().count());
    let old_label = if mode == Mode::Branch { "base" } else { "old" };
    for (label, named) in [(old_label, &comparison.base), (mode.label(Side::New), &comparison.tip)] {
        let _ = writeln!(out, "{label:<10}  {:<width$}  {}", plain(&named.name), named.hash);
    }
    if mode == Mode::Branch {
        let _ = writeln!(out, "{:<10}  {:<width$}  {}", "merge base", "", comparison.old);
    }
    out.push('\n');
    if files.files.is_empty() && files.unrepresented == 0 {
        let _ = writeln!(out, "{}", comparison.empty_message());
    } else if !files.files.is_empty() {
        let count = files.files.len();
        let suffix = if count == 1 { "" } else { "s" };
        let range = match mode {
            Mode::Branch => "the merge base to the tip",
            Mode::Exact => "old to new",
        };
        let _ = writeln!(out, "{count} file{suffix} changed from {range}:");
        for file in &files.files {
            let _ = write!(out, "{}  {}", letter(file.kind), plain(&file.path));
            if let Some(from) = &file.from {
                let _ = write!(out, "  from {}", plain(from));
            }
            if file.binary {
                out.push_str("  not text");
            } else if file.add > 0 || file.del > 0 {
                let _ = write!(out, "  +{} -{}", file.add, file.del);
            }
            out.push('\n');
        }
    }
    if files.unrepresented > 0 {
        let _ = writeln!(out, "{} more with names Milo cannot show.", files.unrepresented);
    }
    match repo.read_uncommitted() {
        Some(files) if files.is_empty() => {}
        Some(files) => {
            let _ = writeln!(out, "\nNot compared, uncommitted in this checkout:");
            for file in files {
                let _ = writeln!(out, "{}  {}", letter(file.kind), plain(&file.path));
            }
        }
        None => out.push_str("\nGit could not list this checkout's uncommitted files.\n"),
    }
    Ok(out.trim_end().to_string())
}

/// Where one file's first change is, for `milo compare --first`: the side, the
/// commit and the line, or why there is no line.
pub fn print_first(dir: &Path, base: &str, tip: &str, mode: Mode, path: &str) -> Result<String, String> {
    let repo = project(dir)?;
    let comparison = Comparison::pin(&repo, base, tip, mode).map_err(|why| why.to_string())?;
    let files = comparison.files(&repo).map_err(|why| why.to_string())?;
    let file = files
        .files
        .iter()
        .find(|file| file.path == path || file.from.as_deref() == Some(path))
        .ok_or_else(|| mode.unchanged_path(path))?;
    let lines = comparison.lines(&repo, file);
    let mut out = format!("file    {}\n", plain(&file.path));
    match first_change(file, &lines) {
        Ok(place) => {
            let side = mode.label(place.side);
            let path = if place.side == Side::Old { file.from.as_deref().unwrap_or(&file.path) } else { &file.path };
            let _ = write!(
                out,
                "side    {side}\ncommit  {}\nline    {}\nat      {}:{}",
                comparison.revision(place.side),
                place.line,
                plain(path),
                place.line
            );
        }
        Err(why) => {
            let side = if mode == Mode::Exact && file.kind == Kind::Deleted { Side::Old } else { Side::New };
            let _ = write!(out, "commit  {}\nnone    {why}", comparison.revision(side));
        }
    }
    Ok(out)
}
