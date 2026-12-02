use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::Comparison;
use crate::git::compare::{Blob, ComparedFile};
use crate::git::worktrees::hex;
use crate::git::{CommitId, Repo};
use crate::{fs_ops, preferences, sys};

#[cfg(test)]
mod tests;

const HEADER: &str = "milo branch reviews 1";
const LIMIT: u64 = 4 << 20;

type Scope = [String; 3];
type Pins = [String; 5];
type Reviews = BTreeMap<Scope, Progress>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mark {
    Unread,
    Reviewed,
    ChangedAgain,
}

impl Mark {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Unread => "Unread",
            Self::Reviewed => "Reviewed",
            Self::ChangedAgain => "Changed again",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    from: Option<String>,
    old: Option<Blob>,
    new: Option<Blob>,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Progress {
    pins: Option<Pins>,
    marks: BTreeMap<String, Change>,
}

impl Progress {
    pub(super) fn mark(&self, file: &ComparedFile) -> Mark {
        match self.marks.get(&file.path) {
            None => Mark::Unread,
            Some(seen) if seen.from == file.from && seen.old == file.old && seen.new == file.new => Mark::Reviewed,
            Some(_) => Mark::ChangedAgain,
        }
    }

    pub(super) fn has_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    pub(super) fn different_pins(&self, comparison: &Comparison) -> bool {
        self.pins.as_ref().is_some_and(|seen| *seen != pins(comparison))
    }
}

pub(super) struct Store {
    path: PathBuf,
    scope: Scope,
    root: PathBuf,
    common: Option<PathBuf>,
}

impl Store {
    pub(super) fn new(state: Option<&Path>, repo: &Repo, comparison: &Comparison) -> io::Result<Self> {
        let root = sys::canonicalize(&repo.root)?;
        let common = repo.common_dir().map(sys::canonicalize).transpose()?;
        let state = state.filter(|path| path.is_absolute()).ok_or_else(|| io::Error::other("no Milo state folder"))?;
        Ok(Self {
            path: state.join("branch-review").join("marks"),
            scope: [
                hex(&preferences::worktree_bytes(&root)),
                hex(comparison.base.name.as_bytes()),
                hex(comparison.tip.name.as_bytes()),
            ],
            root,
            common,
        })
    }

    pub(super) fn load(&self) -> io::Result<Progress> {
        self.check_folder()?;
        Ok(self.all()?.remove(&self.scope).unwrap_or_default())
    }

    pub(super) fn review(
        &self,
        expected: &Progress,
        comparison: &Comparison,
        file: &ComparedFile,
    ) -> io::Result<Progress> {
        self.update(|all| {
            let change = Change { from: file.from.clone(), old: file.old.clone(), new: file.new.clone() };
            let progress = all.entry(self.scope.clone()).or_default();
            let current = progress.marks.get(&file.path);
            if current != Some(&change) && current != expected.marks.get(&file.path) {
                return Err(conflict());
            }
            progress.marks.insert(file.path.clone(), change);
            progress.pins = Some(pins(comparison));
            Ok(())
        })
    }

    pub(super) fn clear(&self, expected: &Progress) -> io::Result<Progress> {
        self.update(|all| {
            if let Some(current) = all.get(&self.scope) {
                if current != expected {
                    return Err(conflict());
                }
                all.remove(&self.scope);
            }
            Ok(())
        })
    }

    fn update(&self, edit: impl FnOnce(&mut Reviews) -> io::Result<()>) -> io::Result<Progress> {
        self.check_folder()?;
        preferences::locked(&self.path, |dir| {
            let mut all = self.all()?;
            edit(&mut all)?;
            let text = encode(&all);
            if text.len() as u64 > LIMIT {
                return Err(io::Error::other("review storage is full; clear unused review marks"));
            }
            preferences::replace(dir, &self.path, &text)?;
            Ok(all.remove(&self.scope).unwrap_or_default())
        })
    }

    fn all(&self) -> io::Result<Reviews> {
        let dir = self.path.parent().expect("marks have a state folder");
        match fs_ops::open_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Reviews::new()),
            other => other?,
        };
        match preferences::read(&self.path, LIMIT)? {
            None => Ok(Reviews::new()),
            Some(text) => {
                decode(&text).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid review marks"))
            }
        }
    }

    fn check_folder(&self) -> io::Result<()> {
        let dir = self.path.parent().expect("marks have a state folder");
        let real = prospective(dir)?;
        let real = preferences::worktree_bytes(&real);
        let inside = |root: &Path| {
            let root = preferences::worktree_bytes(root);
            real.strip_prefix(root.as_ref())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/") || root.ends_with(b"/"))
        };
        if inside(&self.root) || self.common.as_deref().is_some_and(inside) {
            return Err(io::Error::other("Milo state must be outside this checkout and its Git directory"));
        }
        Ok(())
    }
}

fn prospective(path: &Path) -> io::Result<PathBuf> {
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(io::Error::other("Milo state folder must not contain '..'"));
    }
    for parent in path.ancestors() {
        match sys::canonicalize(parent) {
            Ok(real) => return Ok(real.join(path.strip_prefix(parent).expect("an ancestor"))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

fn conflict() -> io::Error {
    io::Error::other("marks changed in another pane; compare again with r")
}

fn pins(compared: &Comparison) -> Pins {
    [
        optional_text(compared.base.reference.as_deref()),
        optional_text(compared.tip.reference.as_deref()),
        compared.base.hash.clone(),
        compared.tip.hash.clone(),
        compared.merge_base.clone(),
    ]
}

fn optional_text(text: Option<&str>) -> String {
    text.map_or_else(|| "-".to_owned(), |s| hex(s.as_bytes()))
}

fn object(blob: Option<&Blob>) -> String {
    blob.map_or_else(|| "-".to_owned(), |b| format!("{:o}:{}", b.mode, b.id))
}

fn encode(all: &Reviews) -> String {
    let mut text = format!("{HEADER}\n");
    for (scope, progress) in all {
        let pins = progress.pins.as_ref().expect("saved review has comparison pins");
        writeln!(text, "review {} {}", scope.join(" "), pins.join(" ")).expect("writing to a string");
        for (path, change) in &progress.marks {
            writeln!(
                text,
                "file {} {} {} {}",
                hex(path.as_bytes()),
                optional_text(change.from.as_deref()),
                object(change.old.as_ref()),
                object(change.new.as_ref()),
            )
            .expect("writing to a string");
        }
    }
    text
}

fn hex_token(word: &str) -> bool {
    !word.is_empty() && word.len().is_multiple_of(2) && word.bytes().all(|b| b.is_ascii_hexdigit())
}

fn unhex(word: &str) -> Option<String> {
    if !hex_token(word) {
        return None;
    }
    let bytes: Option<Vec<u8>> =
        word.as_bytes().chunks_exact(2).map(|pair| u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok()).collect();
    String::from_utf8(bytes?).ok().filter(|text| !text.contains('\0'))
}

fn object_id(word: &str) -> bool {
    matches!(word.len(), 40 | 64) && CommitId::parse(word).is_some()
}

fn blob(word: &str) -> Option<Option<Blob>> {
    if word == "-" {
        return Some(None);
    }
    let (mode, id) = word.split_once(':')?;
    object_id(id).then_some(())?;
    Some(Some(Blob { id: id.to_owned(), mode: u32::from_str_radix(mode, 8).ok()? }))
}

fn fields<const N: usize>(line: &str) -> Option<[&str; N]> {
    let mut parts = line.split(' ');
    let mut fields = [""; N];
    for field in &mut fields {
        *field = parts.next()?;
    }
    parts.next().is_none().then_some(fields)
}

fn decode(text: &str) -> Option<Reviews> {
    text.ends_with('\n').then_some(())?;
    let mut lines = text.lines().peekable();
    (lines.next()? == HEADER).then_some(())?;
    let mut all = Reviews::new();
    while let Some(line) = lines.next() {
        let [root, base, tip, base_ref, tip_ref, base_id, tip_id, merge_base] = fields(line.strip_prefix("review ")?)?;
        if !hex_token(root)
            || [base, tip].iter().any(|word| unhex(word).is_none())
            || [base_ref, tip_ref].iter().any(|word| *word != "-" && unhex(word).is_none())
            || [base_id, tip_id, merge_base].iter().any(|word| !object_id(word))
        {
            return None;
        }
        let mut marks = BTreeMap::new();
        while let Some(file) = lines.peek().and_then(|line| line.strip_prefix("file ")) {
            lines.next();
            let [path, from, old, new] = fields(file)?;
            let from = if from == "-" { None } else { Some(unhex(from)?) };
            let (old, new) = (blob(old)?, blob(new)?);
            if old.is_none() && new.is_none() || marks.insert(unhex(path)?, Change { from, old, new }).is_some() {
                return None;
            }
        }
        let pins = Some([base_ref, tip_ref, base_id, tip_id, merge_base].map(str::to_owned));
        if marks.is_empty() || all.insert([root, base, tip].map(str::to_owned), Progress { pins, marks }).is_some() {
            return None;
        }
    }
    Some(all)
}
