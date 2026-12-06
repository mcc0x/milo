use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::Comparison;
use crate::git::compare::{Blob, ComparedFile, Named, Objects, Trees, names_checkout, stem};
use crate::git::worktrees::hex;
use crate::git::{CommitId, Repo};
use crate::{preferences, sys};

mod checkpoint;
pub(super) use checkpoint::Checkpoint;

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
}

impl Identity {
    fn of(side: &Named) -> Self {
        match &side.reference {
            Some(reference) => Self::Reference(format!("{reference}{}", &side.name[stem(&side.name).len()..])),
            None => Self::Commit(side.hash.clone()),
        }
    }

    fn token(&self) -> String {
        match self {
            Self::Reference(name) => format!("ref:{}", hex(name.as_bytes())),
            Self::Commit(id) => format!("commit:{id}"),
        }
    }

    fn parse(word: &str) -> Option<Self> {
        let (kind, value) = word.split_once(':')?;
        match kind {
            "ref" => unhex(value).map(Self::Reference),
            "commit" => object_id(value).then(|| Self::Commit(value.to_owned())),
            _ => None,
        }
    }
}

pub(super) fn same_review(a: &Comparison, b: &Comparison) -> bool {
    Identity::of(&a.base) == Identity::of(&b.base) && Identity::of(&a.tip) == Identity::of(&b.tip)
}

/// A review as the earlier format saved it: the checkout, and each side as typed.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Typed {
    worktree: String,
    base: String,
    tip: String,
}

impl Typed {
    /// What each side of these names means now, worked out from the references
    /// and commits saved with the marks: one identity, or the identities it
    /// could have when several branches could own it. None if Git could not say.
    fn sides(&self, holders: &mut Holders<'_>, pins: &Pins) -> Option<[Side; 2]> {
        Some([
            owning_side(holders, &self.base, &pins[0], &pins[2])?,
            owning_side(holders, &self.tip, &pins[1], &pins[3])?,
        ])
    }
}

/// A side of a review saved in the earlier format: what it is now, or what it
/// could be.
type Side = Result<Identity, Vec<Identity>>;

/// A side saved with the reference it matched and the commit it led to. A name
/// that followed the checkout, such as `HEAD`, belongs to the one local branch
/// that holds that commit, or to the commit when no branch does or the branch's
/// name is not text, as a review of that branch is. Where several hold it, none
/// is chosen.
fn owning_side(holders: &mut Holders<'_>, name: &str, reference: &str, commit: &str) -> Option<Side> {
    let walk = &name[stem(name).len()..];
    if !names_checkout(name) {
        return Some(Ok(match reference {
            "-" => Identity::Commit(commit.to_owned()),
            reference => Identity::Reference(format!("{}{walk}", unhex(reference)?)),
        }));
    }
    let mut owners: Vec<Identity> = holders
        .of(commit)?
        .into_iter()
        .map(|branch| match branch {
            Some(branch) => Identity::Reference(format!("{branch}{walk}")),
            None => Identity::Commit(commit.to_owned()),
        })
        .collect();
    owners.sort();
    owners.dedup();
    Some(match owners.len() {
        0 => Ok(Identity::Commit(commit.to_owned())),
        1 => Ok(owners.pop().expect("one owner")),
        _ => Err(owners),
    })
}

/// The local branches that hold each commit asked about, asked of Git once a commit.
struct Holders<'a> {
    repo: &'a Repo,
    known: BTreeMap<String, Option<Vec<Option<String>>>>,
}

impl Holders<'_> {
    fn of(&mut self, commit: &str) -> Option<Vec<Option<String>>> {
        let repo = self.repo;
        self.known.entry(commit.to_owned()).or_insert_with(|| repo.branches_containing(commit)).clone()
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

impl Change {
    /// The same change as `file`: both paths, and both blobs with their modes.
    fn is(&self, file: &ComparedFile) -> bool {
        self.from == file.from && self.old == file.old && self.new == file.new
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Progress {
    pins: Option<Pins>,
    marks: BTreeMap<String, Change>,
}

impl Progress {
    pub(super) fn mark(&self, file: &ComparedFile) -> Mark {
        match self.marks.get(&file.path) {
            None => Mark::Unread,
            Some(seen) if seen.is(file) => Mark::Reviewed,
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

/// Earlier reviews that are one review now, taken in together. Where they
/// marked a file differently, the mark of the change as it still is in the
/// latest of their comparisons wins; failing that, the mark of the review whose
/// tip came after the others'.
fn combine(repo: &Repo, reviews: Vec<Progress>) -> Progress {
    let tips: Vec<String> = reviews
        .iter()
        .map(|progress| progress.pins.as_ref().map_or_else(String::new, |pins| pins[3].clone()))
        .collect();
    let after =
        |i: usize| tips.iter().filter(|tip| **tip != tips[i] && repo.is_ancestor(tip, &tips[i]) == Some(true)).count();
    let mut ordered: Vec<(usize, Progress)> =
        reviews.into_iter().enumerate().map(|(i, progress)| (after(i), progress)).collect();
    ordered.sort_by_key(|(after, _)| std::cmp::Reverse(*after));
    let latest = ordered.first().and_then(|(_, progress)| progress.pins.clone());
    let mut latest_files = None;
    let mut combined = Progress::default();
    for (_, progress) in ordered {
        if combined.pins.is_none() {
            combined.pins.clone_from(&progress.pins);
        }
        for (path, change) in progress.marks {
            let replace = match combined.marks.get(&path) {
                None => true,
                Some(kept) if *kept == change => false,
                Some(kept) => {
                    let files = latest_files.get_or_insert_with(|| {
                        latest
                            .as_ref()
                            .and_then(|pins| {
                                repo.compared_files(Trees {
                                    old: &pins[4],
                                    new: &pins[3],
                                    objects: Objects::WithReplacements,
                                })
                            })
                            .map(|files| files.files)
                    });
                    let now = files.iter().flatten().find(|file| file.path == path);
                    let current = |change: &Change| now.is_some_and(|file| change.is(file));
                    !current(kept) && current(&change)
                }
            };
            if replace {
                combined.marks.insert(path, change);
            }
        }
    }
    combined
}

/// What settling a checkout's waiting reviews left: the branches that waiting
/// marks which could be this review's could belong to, each none if its name is
/// not text, and the waiting file's text.
#[derive(Default)]
struct Settled {
    set_aside: Vec<Option<String>>,
    waiting: Option<String>,
}

/// A review's marks, and the branches that set-aside marks which could be this
/// review's could belong to, each none if its name is not text.
pub(super) struct Loaded {
    pub(super) progress: Progress,
    pub(super) set_aside: Vec<Option<String>>,
}

/// Saved reviews. Each review's marks are a file of their own, named after its
/// key, so marking a file reads and writes only that review. Reviews that
/// earlier versions saved together in one shared file wait, a file for each
/// checkout, until a review in that checkout is opened and can tell whose they are.
pub(super) struct Store {
    /// The folder of review files, locked while any of them changes.
    dir: PathBuf,
    key: Key,
    record: PathBuf,
    root: PathBuf,
    common: Option<PathBuf>,
}

impl Store {
    pub(super) fn new(state: Option<&Path>, repo: &Repo, comparison: &Comparison) -> io::Result<Self> {
        if comparison.mode != super::Mode::Branch {
            return Err(io::Error::other("review marks are only available in branch review"));
        }
        let root = sys::canonicalize(&repo.root)?;
        let common = repo.common_dir().map(sys::canonicalize).transpose()?;
        let state = state.filter(|path| path.is_absolute()).ok_or_else(|| io::Error::other("no Milo state folder"))?;
        let dir = state.join("branch-review");
        let key = Key {
            worktree: hex(&preferences::worktree_bytes(&root)),
            base: Identity::of(&comparison.base),
            tip: Identity::of(&comparison.tip),
        };
        Ok(Self { record: dir.join(key.file_name()), dir, key, root, common })
    }

    /// The review's marks, after giving reviews saved in the earlier format for
    /// this checkout to the reviews that own them now.
    pub(super) fn load(&self, repo: &Repo) -> io::Result<Loaded> {
        self.check_folder(&self.dir)?;
        if fs::symlink_metadata(self.shared()).is_ok() {
            self.locked(|| Ok(()))?;
        }
        let settled = self.settle(repo)?;
        Ok(Loaded { progress: read(&self.dir, &self.key)?.unwrap_or_default(), set_aside: settled.set_aside })
    }

    /// Gives each waiting review of this checkout to the review that owns it now,
    /// whatever names this review was opened with, and keeps the rest waiting.
    /// The waiting file is rewritten only after their owners are saved, so marks
    /// are never in neither place; a review cleared meanwhile in another pane is
    /// refused as changed. Fails if this review could not take its marks, or if
    /// the waiting file keeps changing while it is settled.
    fn settle(&self, repo: &Repo) -> io::Result<Settled> {
        for _ in 0..3 {
            if let Some(settled) = self.settle_once(repo)? {
                return Ok(settled);
            }
        }
        Err(conflict())
    }

    /// One attempt at `settle`; none if the waiting file changed before it was locked.
    fn settle_once(&self, repo: &Repo) -> io::Result<Option<Settled>> {
        let path = self.waiting();
        let Some(text) = read_text(&path)? else { return Ok(Some(Settled::default())) };
        let waiting = decode_earlier(&text)
            .filter(|reviews| reviews.iter().all(|(typed, _)| typed.worktree == self.key.worktree))
            .ok_or_else(|| invalid(&path))?;
        let mut owned: BTreeMap<Key, Vec<(Typed, Progress)>> = BTreeMap::new();
        let mut kept = Vec::new();
        let mut set_aside = Vec::new();
        let mut holders = Holders { repo, known: BTreeMap::new() };
        for (typed, progress) in waiting {
            match progress.pins.as_ref().and_then(|pins| typed.sides(&mut holders, pins)) {
                Some([Ok(base), Ok(tip)]) => {
                    let key = Key { worktree: typed.worktree.clone(), base, tip };
                    owned.entry(key).or_default().push((typed, progress));
                }
                Some(sides) => {
                    if self.could_be(&sides) {
                        let candidates = sides.into_iter().filter_map(Result::err).flatten();
                        set_aside.extend(candidates.map(|candidate| match candidate {
                            Identity::Reference(name) => Some(name),
                            Identity::Commit(_) => None,
                        }));
                    }
                    kept.push((typed, progress));
                }
                None => kept.push((typed, progress)),
            }
        }
        set_aside.sort();
        set_aside.dedup();
        if owned.is_empty() {
            return Ok(Some(Settled { set_aside, waiting: Some(text) }));
        }
        let mut own_failed = None;
        let waiting = self.locked(|| {
            let now = read_text(&path)?;
            if now.as_deref() != Some(text.as_str()) {
                return Ok(None);
            }
            for (key, reviews) in owned {
                let saved = read(&self.dir, &key).and_then(|own| {
                    let mut own = own.unwrap_or_default();
                    own.absorb(combine(repo, reviews.iter().map(|(_, progress)| progress.clone()).collect()));
                    write(&self.dir, &key, &own)
                });
                if let Err(e) = saved {
                    if key == self.key {
                        own_failed = Some(e);
                    }
                    kept.extend(reviews);
                }
            }
            if kept.is_empty() {
                remove_path(&path)?;
                return Ok(Some(None));
            }
            let text = encode_earlier(&kept);
            write_text(&self.dir, &path, &text)?;
            Ok(Some(Some(text)))
        })?;
        let Some(waiting) = waiting else { return Ok(None) };
        match own_failed {
            Some(e) => Err(e),
            None => Ok(Some(Settled { set_aside, waiting })),
        }
    }

    /// Where this checkout's reviews in the earlier format wait.
    fn waiting(&self) -> PathBuf {
        self.dir.join(waiting_name(&self.key.worktree))
    }

    /// This review is one that `sides` could mean.
    fn could_be(&self, sides: &[Side; 2]) -> bool {
        [&self.key.base, &self.key.tip].into_iter().zip(sides).all(|(mine, side)| match side {
            Ok(identity) => identity == mine,
            Err(candidates) => candidates.contains(mine),
        })
    }

    /// Marks `file` reviewed.
    pub(super) fn review(
        &self,
        repo: &Repo,
        expected: &Progress,
        comparison: &Comparison,
        file: &ComparedFile,
    ) -> io::Result<Progress> {
        self.change(repo, || {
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

    pub(super) fn clear(&self, repo: &Repo, expected: &Progress) -> io::Result<Progress> {
        self.change(repo, || {
            if read(&self.dir, &self.key)?.is_some_and(|current| current != *expected) {
                return Err(conflict());
            }
            remove_path(&self.record)?;
            Ok(Progress::default())
        })
    }

    /// Runs `change` on this review's file once marks waiting for this checkout,
    /// which may be this review's, are settled. Marks that came to wait since,
    /// as from an earlier version of Milo, are refused as a change in another pane.
    fn change<T>(&self, repo: &Repo, change: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let settled = self.settle(repo)?;
        self.locked(|| {
            if read_text(&self.waiting())? != settled.waiting {
                return Err(conflict());
            }
            change()
        })
    }

    /// Runs `change` with the folder locked, after moving any shared file's
    /// reviews into the waiting files of their checkouts.
    fn locked<T>(&self, change: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        self.check_folder(&self.dir)?;
        preferences::locked(&self.record, |_| {
            self.move_shared()?;
            change()
        })
    }

    /// The file earlier versions kept every review in.
    fn shared(&self) -> PathBuf {
        self.dir.join("marks")
    }

    /// Moves the shared file's reviews into a waiting file for each checkout,
    /// replacing any earlier copy of the same review, then keeps the shared file
    /// under another name. A shared file that cannot be read is left as it is.
    fn move_shared(&self) -> io::Result<()> {
        let shared = self.shared();
        let Some(text) = read_text(&shared)? else { return Ok(()) };
        let reviews = decode_earlier(&text).ok_or_else(|| invalid(&shared))?;
        let mut checkouts: BTreeMap<String, Vec<(Typed, Progress)>> = BTreeMap::new();
        for (typed, progress) in reviews {
            checkouts.entry(typed.worktree.clone()).or_default().push((typed, progress));
        }
        // Every waiting file is read, and must hold only its own checkout's
        // reviews, before any is written.
        let mut files = Vec::new();
        for (worktree, reviews) in checkouts {
            let path = self.dir.join(waiting_name(&worktree));
            let waiting = match read_text(&path)? {
                None => Vec::new(),
                Some(text) => decode_earlier(&text)
                    .filter(|waiting| waiting.iter().all(|(typed, _)| typed.worktree == worktree))
                    .ok_or_else(|| invalid(&path))?,
            };
            files.push((path, waiting, reviews));
        }
        for (path, mut waiting, reviews) in files {
            for (typed, progress) in reviews {
                waiting.retain(|(other, _)| *other != typed);
                waiting.push((typed, progress));
            }
            write_text(&self.dir, &path, &encode_earlier(&waiting))?;
        }
        fs::rename(&shared, self.dir.join("marks.moved"))
    }

    fn check_folder(&self, dir: &Path) -> io::Result<()> {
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
        compared.old.clone(),
    ]
}

fn optional_text(text: Option<&str>) -> String {
    text.map_or_else(|| "-".to_owned(), |s| hex(s.as_bytes()))
}

fn object(blob: Option<&Blob>) -> String {
    blob.map_or_else(|| "-".to_owned(), |b| format!("{:o}:{}", b.mode, b.id))
}

fn encode_marks(text: &mut String, progress: &Progress) {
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

fn encode(key: &Key, progress: &Progress) -> String {
    let pins = progress.pins.as_ref().expect("saved review has comparison pins");
    let mut text = format!(
        "{HEADER}\nreview {} {FROM_MERGE_BASE} {} {} {}\n",
        key.worktree,
        key.base.token(),
        key.tip.token(),
        pins.join(" ")
    );
    encode_marks(&mut text, progress);
    text
}

fn encode_earlier(reviews: &[(Typed, Progress)]) -> String {
    let mut text = format!("{EARLIER_HEADER}\n");
    for (typed, progress) in reviews {
        let pins = progress.pins.as_ref().expect("saved review has comparison pins");
        let (base, tip) = (hex(typed.base.as_bytes()), hex(typed.tip.as_bytes()));
        writeln!(text, "review {} {base} {tip} {}", typed.worktree, pins.join(" ")).expect("writing to a string");
        encode_marks(&mut text, progress);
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
    let bytes: Option<Vec<u8>> = word
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok())
        .collect();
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

/// The reviews of a file: its header, then each review line, read by `review`,
/// followed by the marks of its files.
fn decode<T>(text: &str, header: &str, review: impl Fn(&str) -> Option<(T, Pins)>) -> Option<Vec<(T, Progress)>> {
    text.ends_with('\n').then_some(())?;
    let mut lines = text.lines().peekable();
    (lines.next()? == header).then_some(())?;
    let mut reviews = Vec::new();
    while let Some(line) = lines.next() {
        let (saved, pins) = review(line.strip_prefix("review ")?)?;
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
        reviews.push((saved, Progress { pins: Some(pins), marks }));
    }
    Some(reviews)
}

/// Reviews in the earlier format, each saved once.
fn decode_earlier(text: &str) -> Option<Vec<(Typed, Progress)>> {
    let reviews = decode(text, EARLIER_HEADER, earlier_review)?;
    let mut seen = BTreeSet::new();
    reviews.iter().all(|(typed, _)| seen.insert(typed)).then_some(reviews)
}

fn review(line: &str) -> Option<(Key, Pins)> {
    let [worktree, counted, base, tip, base_ref, tip_ref, base_id, tip_id, merge_base] = fields(line)?;
    (hex_token(worktree) && counted == FROM_MERGE_BASE).then_some(())?;
    let key = Key { worktree: worktree.to_owned(), base: Identity::parse(base)?, tip: Identity::parse(tip)? };
    Some((key, saved_pins([base_ref, tip_ref, base_id, tip_id, merge_base])?))
}

fn earlier_review(line: &str) -> Option<(Typed, Pins)> {
    let [worktree, base, tip, base_ref, tip_ref, base_id, tip_id, merge_base] = fields(line)?;
    hex_token(worktree).then_some(())?;
    let typed = Typed { worktree: worktree.to_owned(), base: unhex(base)?, tip: unhex(tip)? };
    Some((typed, saved_pins([base_ref, tip_ref, base_id, tip_id, merge_base])?))
}

fn saved_pins(words: [&str; 5]) -> Option<Pins> {
    let [base_ref, tip_ref, base_id, tip_id, merge_base] = words;
    let valid = [base_ref, tip_ref].iter().all(|word| *word == "-" || unhex(word).is_some())
        && [base_id, tip_id, merge_base].iter().all(|word| object_id(word));
    valid.then(|| words.map(str::to_owned))
}

/// The 64-bit FNV-1a of `text`, for naming files.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

impl Key {
    /// The name of the review's file: a hash of the key, which the file repeats
    /// in full so that two keys with one hash are told apart.
    fn file_name(&self) -> String {
        format!("review-{:016x}", fnv(&format!("{} {} {}", self.worktree, self.base.token(), self.tip.token())))
    }
}

/// The name of the file where a checkout's reviews in the earlier format wait.
fn waiting_name(worktree: &str) -> String {
    format!("earlier-{:016x}", fnv(worktree))
}

/// A review's marks from its own file, if it has one. A file holding another
/// review is refused rather than replaced.
fn read(dir: &Path, key: &Key) -> io::Result<Option<Progress>> {
    let path = dir.join(key.file_name());
    let Some(text) = read_text(&path)? else { return Ok(None) };
    let reviews = decode(&text, HEADER, review).ok_or_else(|| invalid(&path))?;
    match <[_; 1]>::try_from(reviews) {
        Ok([(saved, progress)]) if saved == *key => Ok(Some(progress)),
        Ok(_) => Err(io::Error::other(format!("{} holds marks of another comparison", path.display()))),
        Err(_) => Err(invalid(&path)),
    }
}

fn read_text(path: &Path) -> io::Result<Option<String>> {
    match preferences::read(path, LIMIT) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Err(invalid(path)),
        other => other,
    }
}

fn write(dir: &Path, key: &Key, progress: &Progress) -> io::Result<()> {
    write_text(dir, &dir.join(key.file_name()), &encode(key, progress))
}

fn write_text(dir: &Path, path: &Path, text: &str) -> io::Result<()> {
    if text.len() as u64 > LIMIT {
        return Err(io::Error::other("too many review marks for this comparison"));
    }
    preferences::replace(dir, path, text)
}

/// Removes a saved file. Like a change, it is refused when the file is
/// read-only, although unlinking needs only a writable folder.
fn remove_path(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(info) if info.permissions().readonly() => {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{} is read-only", path.display())))
        }
        Ok(_) => fs::remove_file(path),
    }
}

fn invalid(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid review marks in {}; move it away to start again", path.display()),
    )
}
