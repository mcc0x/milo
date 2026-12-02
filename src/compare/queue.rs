use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::Comparison;
use crate::git::compare::{Blob, ComparedFile, Named, names_checkout, stem};
use crate::git::worktrees::hex;
use crate::git::{CommitId, Repo};
use crate::{preferences, sys};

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
    /// A name the earlier format kept as typed, such as `HEAD`, which does not
    /// say what it named then. Marks kept under it are set aside.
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
    /// and its commit when marks were last saved. Only a name that followed the
    /// checkout, such as `HEAD`, cannot be told.
    fn earlier(name: String, reference: Option<String>, hash: &str) -> Self {
        let walk = stem(&name).len();
        match reference {
            _ if names_checkout(&name) => Self::Typed(name),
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

/// A review's marks, and the branches that set-aside marks for the same names
/// could belong to when more than one could.
pub(super) struct Loaded {
    pub(super) progress: Progress,
    pub(super) set_aside: Vec<String>,
}

/// The review that marks set aside under `earlier` belong to, or the branches
/// that could own them when more than one could. None if Git could not say.
fn owner(repo: &Repo, earlier: &Key, pins: &Pins) -> Option<Result<Key, Vec<String>>> {
    let (Identity::Typed(base), Identity::Typed(tip)) = (&earlier.base, &earlier.tip) else { return None };
    let base = owning_side(repo, base, &pins[0], &pins[2])?;
    let tip = owning_side(repo, tip, &pins[1], &pins[3])?;
    Some(match (base, tip) {
        (Ok(base), Ok(tip)) => Ok(Key { worktree: earlier.worktree.clone(), base, tip }),
        (base, tip) => Err(base.err().into_iter().chain(tip.err()).flatten().collect()),
    })
}

/// A side of set-aside marks, saved with its reference and the commit it led to.
/// A name that followed the checkout belongs to the one local branch that holds
/// that commit, or to the commit when no branch does. Where several hold it,
/// none is chosen.
fn owning_side(repo: &Repo, name: &str, reference: &str, commit: &str) -> Option<Result<Identity, Vec<String>>> {
    if !names_checkout(name) {
        let reference = if reference == "-" { None } else { Some(unhex(reference)?) };
        return Some(Ok(Identity::earlier(name.to_owned(), reference, commit)));
    }
    let mut branches = repo.branches_containing(commit)?;
    let walk = &name[stem(name).len()..];
    Some(match branches.len() {
        0 => Ok(Identity::Commit(commit.to_owned())),
        1 => Ok(Identity::Reference(format!("{}{walk}", branches.remove(0)))),
        _ => Err(branches),
    })
}

/// Saved reviews. Each review's marks are a file of their own, named after its
/// key, so marking a file reads and writes only that review. Reviews saved
/// together in one shared file by earlier versions are moved into files of
/// their own on first use.
pub(super) struct Store {
    /// The folder of review files, locked while any of them changes.
    dir: PathBuf,
    key: Key,
    /// Where marks the earlier format saved for these names as typed are set
    /// aside, when a name followed the checkout.
    earlier: Option<Key>,
    record: PathBuf,
    root: PathBuf,
    common: Option<PathBuf>,
}

impl Store {
    pub(super) fn new(state: Option<&Path>, repo: &Repo, comparison: &Comparison) -> io::Result<Self> {
        let root = sys::canonicalize(&repo.root)?;
        let common = repo.common_dir().map(sys::canonicalize).transpose()?;
        let state = state.filter(|path| path.is_absolute()).ok_or_else(|| io::Error::other("no Milo state folder"))?;
        let dir = state.join("branch-review");
        let key = Key {
            worktree: hex(&preferences::worktree_bytes(&root)),
            base: Identity::of(&comparison.base),
            tip: Identity::of(&comparison.tip),
        };
        let (base, tip) = (&comparison.base.name, &comparison.tip.name);
        let earlier = (names_checkout(base) || names_checkout(tip)).then(|| Key {
            worktree: key.worktree.clone(),
            base: Identity::Typed(base.clone()),
            tip: Identity::Typed(tip.clone()),
        });
        Ok(Self { record: dir.join(key.file_name()), dir, key, earlier, root, common })
    }

    /// The review's marks. Marks the earlier format saved for the same names as
    /// typed are first given to the review that owns them, if one does.
    pub(super) fn load(&self, repo: &Repo) -> io::Result<Loaded> {
        self.check_folder()?;
        if fs::symlink_metadata(self.shared()).is_ok() {
            self.locked(|| Ok(()))?;
        }
        let mut set_aside = Vec::new();
        // Set-aside marks that cannot be read stay as they are, and are not this review's.
        let pinned = self.earlier.as_ref().and_then(|earlier| Some((earlier, read(&self.dir, earlier).ok()??.pins?)));
        if let Some((earlier, pins)) = pinned {
            match owner(repo, earlier, &pins) {
                Some(Ok(owner)) => {
                    let adopted = self.locked(|| self.adopt(earlier, &pins, &owner));
                    // Another review's file that cannot take them leaves them set aside.
                    if owner == self.key {
                        adopted?;
                    }
                }
                Some(Err(branches)) => set_aside = branches,
                None => {}
            }
        }
        Ok(Loaded { progress: read(&self.dir, &self.key)?.unwrap_or_default(), set_aside })
    }

    /// Gives the marks set aside under `earlier` to `owner`, unless they have
    /// changed since their owner was found from `pins`.
    fn adopt(&self, earlier: &Key, pins: &Pins, owner: &Key) -> io::Result<()> {
        let Some(progress) = read(&self.dir, earlier)? else { return Ok(()) };
        if progress.pins.as_ref() != Some(pins) {
            return Ok(());
        }
        let mut owned = read(&self.dir, owner)?.unwrap_or_default();
        owned.absorb(progress);
        write(&self.dir, owner, &owned)?;
        remove(&self.dir, earlier)
    }

    pub(super) fn review(
        &self,
        expected: &Progress,
        comparison: &Comparison,
        file: &ComparedFile,
    ) -> io::Result<Progress> {
        self.locked(|| {
            let mut progress = read(&self.dir, &self.key)?.unwrap_or_default();
            let change = Change { from: file.from.clone(), old: file.old.clone(), new: file.new.clone() };
            let current = progress.marks.get(&file.path);
            if current != Some(&change) && current != expected.marks.get(&file.path) {
                return Err(conflict());
            }
            progress.marks.insert(file.path.clone(), change);
            progress.pins = Some(pins(comparison));
            write(&self.dir, &self.key, &progress)?;
            Ok(progress)
        })
    }

    pub(super) fn clear(&self, expected: &Progress) -> io::Result<Progress> {
        self.locked(|| {
            if read(&self.dir, &self.key)?.is_some_and(|current| current != *expected) {
                return Err(conflict());
            }
            remove(&self.dir, &self.key)?;
            Ok(Progress::default())
        })
    }

    /// Runs `change` with the folder locked, after moving any shared file's
    /// reviews into files of their own.
    fn locked<T>(&self, change: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        self.check_folder()?;
        preferences::locked(&self.record, |_| {
            self.move_shared()?;
            change()
        })
    }

    /// The file earlier versions kept every review in.
    fn shared(&self) -> PathBuf {
        self.dir.join("marks")
    }

    /// Moves each review of the shared file into a file of its own, taking in
    /// any marks a review's own file already has first, then keeps the shared
    /// file under another name. A shared file that cannot be read is left as it is.
    fn move_shared(&self) -> io::Result<()> {
        let shared = self.shared();
        let text = match preferences::read(&shared, LIMIT) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(invalid(&shared)),
            other => other?,
        };
        let Some(text) = text else { return Ok(()) };
        let (reviews, _) = decode(&text).ok_or_else(|| invalid(&shared))?;
        for (key, progress) in reviews {
            let mut own = read(&self.dir, &key)?.unwrap_or_default();
            own.absorb(progress);
            write(&self.dir, &key, &own)?;
        }
        fs::rename(&shared, self.dir.join("marks.moved"))
    }

    fn check_folder(&self) -> io::Result<()> {
        let real = prospective(&self.dir)?;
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

fn encode<'a>(reviews: impl IntoIterator<Item = (&'a Key, &'a Progress)>) -> String {
    let mut text = format!("{HEADER}\n");
    for (key, progress) in reviews {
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
    let (base, tip) = (unhex(base)?, unhex(tip)?);
    let worktree = worktree.to_owned();
    // A review that named the checkout keeps both names as typed until it is
    // known whose it is, so that no two such reviews are taken in together.
    let key = if names_checkout(&base) || names_checkout(&tip) {
        Key { worktree, base: Identity::Typed(base), tip: Identity::Typed(tip) }
    } else {
        Key {
            worktree,
            base: Identity::earlier(base, reference(base_ref)?, base_id),
            tip: Identity::earlier(tip, reference(tip_ref)?, tip_id),
        }
    };
    Some((key, pins))
}

fn saved_pins(words: [&str; 5]) -> Option<Pins> {
    let [base_ref, tip_ref, base_id, tip_id, merge_base] = words;
    let valid = [base_ref, tip_ref].iter().all(|word| *word == "-" || unhex(word).is_some())
        && [base_id, tip_id, merge_base].iter().all(|word| object_id(word));
    valid.then(|| words.map(str::to_owned))
}

impl Key {
    /// The name of the review's file: a hash of the key, which the file repeats
    /// in full so that two keys with one hash are told apart.
    fn file_name(&self) -> String {
        let text = format!("{} {} {}", self.worktree, self.base.token(), self.tip.token());
        let hash = text
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
        format!("review-{hash:016x}")
    }
}

/// A review's marks from its own file, if it has one. A file holding another
/// review is refused rather than replaced.
fn read(dir: &Path, key: &Key) -> io::Result<Option<Progress>> {
    let path = dir.join(key.file_name());
    let text = match preferences::read(&path, LIMIT) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(invalid(&path)),
        other => other?,
    };
    let Some(text) = text else { return Ok(None) };
    let Some((mut reviews, false)) = decode(&text) else { return Err(invalid(&path)) };
    match (reviews.remove(key), reviews.is_empty()) {
        (Some(progress), true) => Ok(Some(progress)),
        (None, true) => Err(invalid(&path)),
        _ => Err(io::Error::other(format!("{} holds marks of another comparison", path.display()))),
    }
}

fn write(dir: &Path, key: &Key, progress: &Progress) -> io::Result<()> {
    let text = encode([(key, progress)]);
    if text.len() as u64 > LIMIT {
        return Err(io::Error::other("too many review marks for this comparison"));
    }
    preferences::replace(dir, &dir.join(key.file_name()), &text)
}

/// Removes a review's file. Like a change, it is refused when the file is
/// read-only, although unlinking needs only a writable folder.
fn remove(dir: &Path, key: &Key) -> io::Result<()> {
    let path = dir.join(key.file_name());
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(info) if info.permissions().readonly() => {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{} is read-only", path.display())))
        }
        Ok(_) => fs::remove_file(&path),
    }
}

fn invalid(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid review marks in {}; move it away to start again", path.display()),
    )
}
