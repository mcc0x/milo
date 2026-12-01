//! Resolves reader paths from a held project directory, never through an unguarded open.
//!
//! The Unix form follows directory links that stay inside the project; the Windows form
//! refuses every reparse point on the way, so `links` only counts on Unix.

use std::io;
use std::path::{Component, Path};

use crate::read::Content;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(super) use unix::{Entry, ReadTarget, Root, Stamp};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use windows::{Entry, ReadTarget, Root, Stamp};

pub(crate) fn check_selected_file(
    project: &Path,
    identity: Option<(u64, u64)>,
    relative: &Path,
) -> Result<(), &'static str> {
    let root = Root::open(project).map_err(|_| "Can't verify the original project folder")?;
    if Some(root.identity()) != identity {
        return Err("Can't verify the original project folder");
    }
    check_file(&root, project, relative)
}

pub(super) fn check_file(root: &Root, project: &Path, relative: &Path) -> Result<(), &'static str> {
    if root.at_path(project) != Ok(true) {
        return Err("Can't verify the original project folder");
    }
    if !relative.components().all(|part| matches!(part, Component::Normal(_))) {
        return Err("This is not a path inside the project");
    }
    let mut links = 0;
    match root.entry(project, relative, &mut links) {
        Ok(entry) if links == 0 && entry.is_regular() => Ok(()),
        Err(LookupError::Gone) => Err("The selected file no longer exists"),
        _ => Err("Can't verify the selected file"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum LookupError {
    Outside,
    Gone,
    Unreadable,
}

impl LookupError {
    fn of(error: io::Error) -> Self {
        #[cfg(windows)]
        if error.raw_os_error() == Some(crate::fs_ops::ERROR_REPARSE_POINT_ENCOUNTERED) {
            return Self::Outside;
        }
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Self::Gone,
            _ => Self::Unreadable,
        }
    }

    pub(super) fn content(self) -> Content {
        match self {
            Self::Gone => Content::Gone,
            Self::Outside | Self::Unreadable => Content::Unreadable,
        }
    }
}
