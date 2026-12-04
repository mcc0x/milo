//! Reads one explicitly selected checkout. Listing checkouts never reads their indexes.

use std::path::{Component, Path, PathBuf};

use super::{Record, raw_list, records};
use crate::git::{DIFF_LIMIT, Repo, folder_identity, git_dirs, linked, run, same_folder};
use crate::read::{self, Content};

type Identity = (u64, u64);
const STALE: &str = "Worktree changed or is unavailable. Refresh the picker.";
const UNAVAILABLE: &str = "Git could not list the worktrees.";

fn checkout_id(path: &Path) -> Option<Identity> {
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(),
        std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    if !path.is_absolute() || path.to_str().is_none() || path.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    crate::sys::identity(&crate::fs_ops::open_dir(path).ok()?).ok()
}

pub(crate) struct Project {
    root: PathBuf,
    common: Identity,
    caller: Identity,
}

pub(crate) struct Choice {
    record: Record,
    root: Option<Identity>,
    pub here: bool,
}

impl Choice {
    pub fn path(&self) -> &Path {
        &self.record.tree.path
    }

    pub fn branch(&self) -> &str {
        self.record.tree.branch.as_deref().unwrap_or("Detached or unnamed HEAD")
    }

    pub fn unavailable(&self) -> Option<&'static str> {
        if self.record.locked {
            Some("Locked")
        } else if self.record.prunable || self.root.is_none() {
            Some("Missing or unavailable")
        } else if self.record.tree.branch.is_none() {
            Some("No checked-out branch")
        } else {
            None
        }
    }
}

impl Project {
    pub fn open(dir: &Path) -> Result<Self, &'static str> {
        let dirs = git_dirs(dir)?.ok_or("Run milo worktrees inside a Git checkout.")?;
        let common = dirs.common.as_deref().and_then(folder_identity).ok_or(UNAVAILABLE)?;
        let caller = folder_identity(&dirs.root).ok_or(UNAVAILABLE)?;
        Ok(Self { root: dirs.root, common, caller })
    }

    fn records(&self) -> Result<Vec<Record>, &'static str> {
        let dirs = git_dirs(&self.root)?.ok_or(STALE)?;
        if folder_identity(&dirs.root) != Some(self.caller)
            || dirs.common.as_deref().and_then(folder_identity) != Some(self.common)
        {
            return Err(STALE);
        }
        Ok(records(&raw_list(&self.root).ok_or(UNAVAILABLE)?))
    }

    pub fn choices(&self) -> Result<Vec<Choice>, &'static str> {
        Ok(self
            .records()?
            .into_iter()
            .map(|record| {
                let path = &record.tree.path;
                let root = checkout_id(path);
                Choice { record, root, here: root == Some(self.caller) }
            })
            .collect())
    }

    fn verify(&self, choice: &Choice) -> Result<Repo, &'static str> {
        if let Some(why) = choice.unavailable() {
            return Err(why);
        }
        let path = choice.path();
        let records = self.records()?;
        let mut at = records.iter().filter(|r| r.tree.path == path);
        if at.next() != Some(&choice.record) || at.next().is_some() || checkout_id(path) != choice.root {
            return Err(STALE);
        }
        let dirs = git_dirs(path)?.ok_or(STALE)?;
        let (git, common) = dirs.git.as_deref().zip(dirs.common.as_deref()).ok_or(STALE)?;
        if folder_identity(&dirs.root) != choice.root
            || folder_identity(common) != Some(self.common)
            || !registered(path, git, common)
        {
            return Err(STALE);
        }
        let head = run::limited_output(path, &[], &["symbolic-ref", "--quiet", "HEAD"], 1 << 16).map_err(|_| STALE)?;
        if head != format!("refs/heads/{}\n", choice.branch()).as_bytes() {
            return Err(STALE);
        }
        Repo::found(path, Ok(Some(dirs))).ok_or(STALE)
    }

    pub fn read<T>(
        &self,
        choice: &Choice,
        read: impl FnOnce(&Repo) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        let repo = self.verify(choice)?;
        let git = repo.git_dir.as_deref().and_then(folder_identity).ok_or(STALE)?;
        let output = read(&repo);
        if self.verify(choice)?.git_dir.as_deref().and_then(folder_identity) != Some(git) {
            return Err(STALE);
        }
        output
    }
}

fn registered(path: &Path, git: &Path, common: &Path) -> bool {
    if same_folder(git, common) {
        return same_folder(git, &path.join(".git"));
    }
    if !linked(git, common) {
        return false;
    }
    let Content::Bytes(raw) = read::file(&git.join("gitdir"), 1 << 16) else { return false };
    let Some(name) = crate::sys::os_str(raw.strip_suffix(b"\n").unwrap_or(&raw)) else { return false };
    let backlink = git.join(name);
    backlink.file_name().is_some_and(|name| name == ".git")
        && backlink.parent().is_some_and(|dir| same_folder(dir, path))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Layer {
    Staged,
    Unstaged,
    Untracked,
    Conflict,
}

impl Layer {
    pub fn label(self) -> &'static str {
        match self {
            Self::Staged => "Staged",
            Self::Unstaged => "Unstaged",
            Self::Untracked => "Untracked",
            Self::Conflict => "Conflict",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub path: String,
    pub layer: Layer,
    pub kind: char,
}

pub(crate) fn changes(repo: &Repo) -> Result<Vec<Change>, &'static str> {
    changes_at(repo, None)
}

fn changes_at(repo: &Repo, path: Option<&str>) -> Result<Vec<Change>, &'static str> {
    let guard = run::config(&repo.root).ok_or("Cannot verify Git settings.")?.guard;
    let mut args =
        vec!["status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all", "--ignore-submodules=dirty"];
    if let Some(path) = path {
        args.extend(["--", path]);
    }
    let raw = run::checkout_output(repo, &guard, &args, None, super::LIST_LIMIT)
        .map_err(|_| "Cannot read this worktree’s changes.")?;
    let mut changes = Vec::new();
    for row in raw.split(|&b| b == 0).filter(|row| !row.is_empty()) {
        let [x, y, b' ', rest @ ..] = row else { return Err("Unrecognized Git status.") };
        let path = std::str::from_utf8(rest).map_err(|_| "A changed path is not UTF-8. Cannot show the full list.")?;
        if path.is_empty() || !Path::new(path).components().all(|part| matches!(part, Component::Normal(_))) {
            return Err("Git returned a path outside the worktree.");
        }
        let mut push = |layer, k| changes.push(Change { path: path.into(), layer, kind: char::from(k) });
        match (*x, *y) {
            (b'?', b'?') => push(Layer::Untracked, b'?'),
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => push(Layer::Conflict, b'U'),
            (x, y) => {
                if x != b' ' {
                    push(Layer::Staged, x);
                }
                if y != b' ' {
                    push(Layer::Unstaged, y);
                }
            }
        }
    }
    Ok(changes)
}

impl Change {
    pub fn check(&self, repo: &Repo) -> Result<(), &'static str> {
        changes_at(repo, Some(&self.path))?.contains(self).then_some(()).ok_or("File status changed. Refresh the list.")
    }

    pub fn patch(&self, repo: &Repo) -> Result<Vec<u8>, &'static str> {
        let guard = run::config(&repo.root).ok_or("Cannot verify Git settings.")?.guard;
        let mut args = vec!["diff", "--no-renames"];
        if self.layer == Layer::Staged {
            args.push("--cached");
        }
        run::checkout_output(repo, &guard, &args, Some(&self.path), DIFF_LIMIT)
            .map_err(|_| "Could not read this diff within the size limit.")
    }
}
