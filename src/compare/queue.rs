use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::Comparison;
use crate::git::compare::{Blob, ComparedFile, Named, stem};
use crate::git::worktrees::hex;
use crate::git::{CommitId, Repo};
use crate::{fs_ops, preferences, sys};

#[cfg(test)]
mod tests;

const HEADER: &str = "milo branch reviews 2";
/// The format that saved each side as it was typed, so that `HEAD` stood for
/// whichever branch was checked out.
const EARLIER_HEADER: &str = "milo branch reviews 1";
/// Every review is counted from the merge base. The word is saved with each
/// review so that one counted another way is never mistaken for it.
const FROM_MERGE_BASE: &str = "merge-base";
const LIMIT: u64 = 4 << 20;

type Pins = [String; 5];
type Reviews = BTreeMap<Key, Progress>;

/// Which review a set of marks belongs to: a checkout, a base and a tip. Each
/// side is named by what it is rather than how it was typed, so `HEAD` on a
/// branch and that branch's name are one review, and two branches checked out
/// in turn are two.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    worktree: String,
    base: Identity,
    tip: Identity,
}

/// What a side of a review is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Identity {
    /// A reference in full, then any walk from it such as `~1`.
    Reference(String),
    /// A commit no reference led to, such as a detached HEAD or a typed object name.
    Commit(String),
    /// A name the earlier format kept as typed, such as `HEAD`, whose branch it does not say.
    Typed(String),
}

impl Identity {
    fn of(side: &Named) -> Self {
        match &side.reference {
            Some(reference) => Self::Reference(format!("{reference}{}", &side.name[stem(&side.name).len()..])),
            None => Self::Commit(side.hash.clone()),
        }
    }

    /// A side the earlier format saved: as typed, with the reference it matched
    /// and its commit when marks were last saved. Only `HEAD` cannot be told.
    fn earlier(name: String, reference: Option<String>, hash: &str) -> Self {
        let walk = stem(&name).len();
        match reference {
            _ if matches!(&name[..walk], "HEAD" | "@") => Self::Typed(name),
            Some(reference) => Self::Reference(format!("{reference}{}", &name[walk..])),
            None => Self::Commit(hash.to_owned()),
        }
    }

    fn token(&self) -> String {
        match self {
            Self::Reference(name) => format!("ref:{}", hex(name.as_bytes())),
            Self::Commit(id) => format!("commit:{id}"),
            Self::Typed(name) => format!("typed:{}", hex(name.as_bytes())),
        }
    }

    fn parse(word: &str) -> Option<Self> {
        let (kind, value) = word.split_once(':')?;
        match kind {
            "ref" => unhex(value).map(Self::Reference),
            "commit" => object_id(value).then(|| Self::Commit(value.to_owned())),
            "typed" => unhex(value).map(Self::Typed),
            _ => None,
        }
    }
}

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

    /// Takes in marks of the same review saved apart, keeping its own where both have one.
    fn absorb(&mut self, other: Self) {
        if self.pins.is_none() {
            self.pins = other.pins;
        }
        for (path, change) in other.marks {
            self.marks.entry(path).or_insert(change);
        }
    }
}

/// A review's marks, and the branches that earlier marks for `HEAD` in this
/// checkout could belong to when more than one could.
pub(super) struct Loaded {
    pub(super) progress: Progress,
    pub(super) set_aside: Vec<String>,
}

/// Who earlier marks for `HEAD` belong to.
enum Owner {
    One(Identity),
    Several(Vec<String>),
}

impl Owner {
    /// The marks were saved while HEAD was at `commit`. The one local branch that
    /// holds it owns them; with none, the commit itself does. Where several hold
    /// it, none is chosen.
    fn of(repo: &Repo, commit: &str) -> Option<Self> {
        let mut branches = repo.branches_containing(commit)?;
        Some(match branches.len() {
            0 => Self::One(Identity::Commit(commit.to_owned())),
            1 => Self::One(Identity::Reference(branches.remove(0))),
            _ => Self::Several(branches),
        })
    }
}

pub(super) struct Store {
    path: PathBuf,
    key: Key,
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
            key: Key {
                worktree: hex(&preferences::worktree_bytes(&root)),
                base: Identity::of(&comparison.base),
                tip: Identity::of(&comparison.tip),
            },
            root,
            common,
        })
    }

    /// The review's marks. Marks the earlier format saved for `HEAD` with this
    /// checkout and base are first given to the review that owns them, if one does.
    pub(super) fn load(&self, repo: &Repo) -> io::Result<Loaded> {
        self.check_folder()?;
        let (mut all, earlier_format) = self.all()?;
        let earlier = self.earlier();
        let seen_at = all.get(&earlier).and_then(|progress| Some(progress.pins.as_ref()?[3].clone()));
        let owner = seen_at.as_deref().and_then(|commit| Owner::of(repo, commit));
        let set_aside = match &owner {
            Some(Owner::Several(branches)) => branches.clone(),
            _ => Vec::new(),
        };
        let progress = match (owner, seen_at) {
            (Some(Owner::One(identity)), Some(commit)) => self.update(|all| {
                let Some(progress) = all.get(&earlier) else { return Ok(()) };
                if progress.pins.as_ref().is_some_and(|pins| pins[3] == commit) {
                    let progress = all.remove(&earlier).expect("present");
                    let owner = Key { tip: identity, ..earlier.clone() };
                    all.entry(owner).or_default().absorb(progress);
                }
                Ok(())
            })?,
            _ if earlier_format => self.update(|_| Ok(()))?,
            _ => all.remove(&self.key).unwrap_or_default(),
        };
        Ok(Loaded { progress, set_aside })
    }

    /// Where the earlier format kept this checkout's marks for `HEAD` against this base.
    fn earlier(&self) -> Key {
        Key { tip: Identity::Typed("HEAD".into()), ..self.key.clone() }
    }

    pub(super) fn review(
        &self,
        expected: &Progress,
        comparison: &Comparison,
        file: &ComparedFile,
    ) -> io::Result<Progress> {
        self.update(|all| {
            let change = Change { from: file.from.clone(), old: file.old.clone(), new: file.new.clone() };
            let progress = all.entry(self.key.clone()).or_default();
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
            if let Some(current) = all.get(&self.key) {
                if current != expected {
                    return Err(conflict());
                }
                all.remove(&self.key);
            }
            Ok(())
        })
    }

    fn update(&self, edit: impl FnOnce(&mut Reviews) -> io::Result<()>) -> io::Result<Progress> {
        self.check_folder()?;
        preferences::locked(&self.path, |dir| {
            let (mut all, _) = self.all()?;
            edit(&mut all)?;
            let text = encode(&all);
            if text.len() as u64 > LIMIT {
                return Err(io::Error::other("review storage is full; clear unused review marks"));
            }
            preferences::replace(dir, &self.path, &text)?;
            Ok(all.remove(&self.key).unwrap_or_default())
        })
    }

    /// Every saved review, and whether they were saved in the earlier format.
    fn all(&self) -> io::Result<(Reviews, bool)> {
        let dir = self.path.parent().expect("marks have a state folder");
        match fs_ops::open_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Reviews::new(), false)),
            other => other?,
        };
        match preferences::read(&self.path, LIMIT)? {
            None => Ok((Reviews::new(), false)),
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
    for (key, progress) in all {
        let pins = progress.pins.as_ref().expect("saved review has comparison pins");
        writeln!(
            text,
            "review {} {FROM_MERGE_BASE} {} {} {}",
            key.worktree,
            key.base.token(),
            key.tip.token(),
            pins.join(" ")
        )
        .expect("writing to a string");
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

/// Reviews in either format, and whether it was the earlier one. Earlier reviews
/// that name the same review now are taken in together.
fn decode(text: &str) -> Option<(Reviews, bool)> {
    text.ends_with('\n').then_some(())?;
    let mut lines = text.lines().peekable();
    let earlier = match lines.next()? {
        HEADER => false,
        EARLIER_HEADER => true,
        _ => return None,
    };
    let mut all = Reviews::new();
    while let Some(line) = lines.next() {
        let line = line.strip_prefix("review ")?;
        let (key, pins) = if earlier { earlier_review(line)? } else { review(line)? };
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
        if marks.is_empty() {
            return None;
        }
        let progress = Progress { pins: Some(pins), marks };
        if earlier {
            all.entry(key).or_default().absorb(progress);
        } else if all.insert(key, progress).is_some() {
            return None;
        }
    }
    Some((all, earlier))
}

fn review(line: &str) -> Option<(Key, Pins)> {
    let [worktree, counted, base, tip, base_ref, tip_ref, base_id, tip_id, merge_base] = fields(line)?;
    (hex_token(worktree) && counted == FROM_MERGE_BASE).then_some(())?;
    let key = Key { worktree: worktree.to_owned(), base: Identity::parse(base)?, tip: Identity::parse(tip)? };
    Some((key, saved_pins([base_ref, tip_ref, base_id, tip_id, merge_base])?))
}

/// A review in the earlier format, under the key it has now.
fn earlier_review(line: &str) -> Option<(Key, Pins)> {
    let [worktree, base, tip, base_ref, tip_ref, base_id, tip_id, merge_base] = fields(line)?;
    hex_token(worktree).then_some(())?;
    let pins = saved_pins([base_ref, tip_ref, base_id, tip_id, merge_base])?;
    let reference = |word: &str| if word == "-" { Some(None) } else { unhex(word).map(Some) };
    let key = Key {
        worktree: worktree.to_owned(),
        base: Identity::earlier(unhex(base)?, reference(base_ref)?, base_id),
        tip: Identity::earlier(unhex(tip)?, reference(tip_ref)?, tip_id),
    };
    Some((key, pins))
}

fn saved_pins(words: [&str; 5]) -> Option<Pins> {
    let [base_ref, tip_ref, base_id, tip_id, merge_base] = words;
    let valid = [base_ref, tip_ref].iter().all(|word| *word == "-" || unhex(word).is_some())
        && [base_id, tip_id, merge_base].iter().all(|word| object_id(word));
    valid.then(|| words.map(str::to_owned))
}
