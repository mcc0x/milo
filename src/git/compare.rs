//! Resolves local commit names and reads changes between two trees. Names are
//! resolved once; every later read is by object ID, so a
//! comparison holds still while branches move. None of it reads the index or the
//! work tree, and nothing is fetched.

use super::parse::{diff_kind, utf8_path};
use super::run::{self, OutputError, TreeDiff};
use super::{Kind, Repo};

/// The longest revision name taken.
const NAME_LIMIT: usize = 255;
/// Git's mode for a submodule's commit.
pub(crate) const SUBMODULE: u32 = 0o160000;

#[derive(Clone, Copy)]
pub(crate) enum Objects {
    WithReplacements,
    /// Exact snapshots do not follow replacement refs, which can change a
    /// commit's tree or blobs without changing its object ID.
    Original,
}

#[derive(Clone, Copy)]
pub(crate) struct Trees<'a> {
    pub old: &'a str,
    pub new: &'a str,
    pub objects: Objects,
}

/// A revision the person named and the commit it led to when the comparison was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// As it was typed.
    pub name: String,
    /// The full name of the branch, tag or remote branch it matched, or that a
    /// suffix such as `~1` started from, if any. For `HEAD` it is the branch
    /// checked out then, and none when HEAD was detached.
    pub reference: Option<String>,
    /// The commit's full object name.
    pub hash: String,
}

/// What one side of a comparison holds at a path: a blob, a link or a submodule's commit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Blob {
    /// The full object name.
    pub id: String,
    /// The file mode Git records, such as 0o100644.
    pub mode: u32,
}

/// One file of a comparison. The blobs on each side say which change this
/// is: a later comparison that lists the same path with the same two blobs shows
/// the same change, wherever the commits around it moved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComparedFile {
    /// The path at the new endpoint, or at the old one for a removed file.
    pub path: String,
    /// Where a moved file was at the old endpoint.
    pub from: Option<String>,
    pub kind: Kind,
    /// The file at the old endpoint; none for an added file.
    pub old: Option<Blob>,
    /// The file at the new endpoint; none for a removed file.
    pub new: Option<Blob>,
    pub add: u32,
    pub del: u32,
    /// Git counted no lines because the file is not text.
    pub binary: bool,
}

impl ComparedFile {
    pub fn submodule(&self) -> bool {
        [&self.old, &self.new].into_iter().flatten().any(|blob| blob.mode == SUBMODULE)
    }

    /// Only the file's mode changed, such as being made executable.
    pub fn mode_only(&self) -> bool {
        matches!((&self.old, &self.new), (Some(old), Some(new)) if old.id == new.id && old.mode != new.mode)
    }
}

/// The files of a comparison, and how many changed files have names the panes cannot show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComparedFiles {
    pub files: Vec<ComparedFile>,
    pub unrepresented: usize,
}

/// Why no comparison was made. Nothing is chosen in place of what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Empty, an option, a range or too long: not a name Milo passes to Git.
    Unusable(String),
    /// Nothing in this repository has that name. Milo does not fetch.
    Missing(String),
    /// The name could be several references that lead to different commits.
    Ambiguous {
        name: String,
        references: Vec<String>,
    },
    /// The two commits share no history this repository has.
    NoMergeBase {
        shallow: bool,
    },
    /// Criss-cross history: the commits have more than one best common ancestor.
    MergeBases(Vec<String>),
    Git,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let plain = |text: &str| -> String { text.chars().filter(|c| !c.is_control()).collect() };
        match self {
            Self::Unusable(name) if name.is_empty() => f.write_str("a revision name cannot be empty"),
            Self::Unusable(name) => {
                write!(f, "{} is not a branch, tag or commit name; ranges and options are not taken", plain(name))
            }
            Self::Missing(name) => {
                write!(f, "no branch, tag or commit is named {} here; Milo does not fetch", plain(name))
            }
            Self::Ambiguous { name, references } => write!(
                f,
                "{} could be {}, which lead to different commits; name one in full",
                plain(name),
                references.iter().map(|name| plain(name)).collect::<Vec<_>>().join(" or ")
            ),
            Self::NoMergeBase { shallow: false } => {
                f.write_str("the base and the tip share no history, so there is no merge base to compare from")
            }
            Self::NoMergeBase { shallow: true } => {
                f.write_str("the base and the tip share no history this shallow clone holds; Milo does not fetch more")
            }
            Self::MergeBases(bases) => write!(
                f,
                "the base and the tip have {} merge bases ({}); name one of them as the base to compare from it",
                bases.len(),
                bases.iter().map(|hash| &hash[..7]).collect::<Vec<_>>().join(", ")
            ),
            Self::Git => f.write_str(super::GIT_UNAVAILABLE),
        }
    }
}

/// The part of `name` that names a reference: all of it, unless a suffix such as
/// `~1`, `^2` or `@{u}` walks on from there. No reference name holds these
/// characters, so the reference a walk starts from is checked before Git walks
/// from whichever it would take.
pub(crate) fn stem(name: &str) -> &str {
    name.find(['~', '^', ':']).into_iter().chain(name.find("@{")).min().map_or(name, |at| &name[..at])
}

/// `HEAD` or `@`, or an ancestor reached from it with `~` and `^`: a name that
/// follows whichever branch is checked out. Reflog and upstream walks such as
/// `HEAD@{1}` are left to Git as typed.
pub(crate) fn names_checkout(name: &str) -> bool {
    let stem = stem(name);
    matches!(stem, "HEAD" | "@") && name[stem.len()..].bytes().all(|b| matches!(b, b'~' | b'^' | b'0'..=b'9'))
}

/// A name Milo passes to Git as one revision: not an option, a range or a control.
fn usable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_LIMIT
        && !name.starts_with('-')
        && !name.contains("..")
        && !name.chars().any(char::is_control)
}

impl Repo {
    /// The commit `name` leads to now, and the reference it matched.
    pub(crate) fn name_commit(&self, name: &str, objects: Objects) -> Result<Named, Refusal> {
        if !usable(name) {
            return Err(Refusal::Unusable(name.to_owned()));
        }
        if names_checkout(name) {
            return self.name_checkout(name, objects);
        }
        let stem = stem(name);
        let reference = if stem.is_empty() {
            None
        } else {
            let start = self.commit_named(name, &format!("{stem}^{{commit}}"), objects)?;
            self.reference_named(stem, &start, objects)?
        };
        let hash = self.commit_named(name, &format!("{name}^{{commit}}"), objects)?;
        Ok(Named { name: name.to_owned(), reference, hash })
    }

    /// `HEAD`, or an ancestor of it such as `HEAD~1`, by the branch checked out
    /// now. The branch is read first and the commit through it, so the two agree
    /// even if another branch is checked out meanwhile.
    fn name_checkout(&self, name: &str, objects: Objects) -> Result<Named, Refusal> {
        let branch = match self.checked_out()? {
            Some(branch) => branch,
            None => {
                let hash = self.commit_named(name, &format!("{name}^{{commit}}"), objects)?;
                // A branch checked out meanwhile would leave its commit filed as a detached one.
                match self.checked_out()? {
                    None => return Ok(Named { name: name.to_owned(), reference: None, hash }),
                    Some(branch) => branch,
                }
            }
        };
        let hash = self.commit_named(name, &format!("{branch}{}^{{commit}}", &name[stem(name).len()..]), objects)?;
        Ok(Named { name: name.to_owned(), reference: Some(branch), hash })
    }

    /// The branch HEAD points to, or none when it is detached.
    fn checked_out(&self) -> Result<Option<String>, Refusal> {
        self.require(run::symbolic_ref(&self.root, "HEAD")).ok_or(Refusal::Git)
    }

    fn commit_named(&self, name: &str, revision: &str, objects: Objects) -> Result<String, Refusal> {
        self.resolve_object(revision, objects).ok_or(Refusal::Git)?.ok_or_else(|| Refusal::Missing(name.to_owned()))
    }

    /// Whether `ancestor` is in the history of `commit`. None if Git could not say,
    /// as for a commit this repository does not have.
    pub(crate) fn is_ancestor(&self, ancestor: &str, commit: &str) -> Option<bool> {
        run::answer(&self.root, &["merge-base", "--is-ancestor", ancestor, commit])
    }

    /// The local branches whose history holds `commit`, each none if its name is
    /// not text; none for a commit this repository does not have. None if Git
    /// could not say.
    pub(crate) fn branches_containing(&self, commit: &str) -> Option<Vec<Option<String>>> {
        if self.resolve(&format!("{commit}^{{commit}}"))?.is_none() {
            return Some(Vec::new());
        }
        let raw = self.git(&["for-each-ref", "--format=%(refname)", "--contains", commit, "refs/heads/"])?;
        let lines = raw.strip_suffix(b"\n").unwrap_or(&raw);
        if lines.is_empty() {
            return Some(Vec::new());
        }
        Some(lines.split(|byte| *byte == b'\n').map(|line| String::from_utf8(line.to_vec()).ok()).collect())
    }

    /// The one reference `name` means, if it means one. Where it could mean
    /// several, Git takes the first in a fixed order and only warns; a comparison
    /// refuses instead when they lead to different commits.
    fn reference_named(&self, name: &str, hash: &str, objects: Objects) -> Result<Option<String>, Refusal> {
        let mut candidates = vec![
            format!("refs/{name}"),
            format!("refs/tags/{name}"),
            format!("refs/heads/{name}"),
            format!("refs/remotes/{name}"),
            format!("refs/remotes/{name}/HEAD"),
        ];
        if name.starts_with("refs/") {
            candidates.insert(0, name.to_owned());
        }
        let mut args = vec!["for-each-ref", "--format=%(refname)"];
        args.extend(candidates.iter().map(String::as_str));
        let raw = self.git(&args).ok_or(Refusal::Git)?;
        let listed = String::from_utf8(raw).map_err(|_| Refusal::Git)?;
        // A pattern also matches references below it; only an exact name counts,
        // kept in the order Git tries them.
        let found: Vec<&str> =
            candidates.iter().map(String::as_str).filter(|c| listed.lines().any(|line| line == *c)).collect();
        if found.len() < 2 {
            return Ok(found.first().map(|reference| (*reference).to_owned()));
        }
        let mut leads = Vec::with_capacity(found.len());
        for reference in &found {
            leads.push(self.resolve_object(&format!("{reference}^{{commit}}"), objects).ok_or(Refusal::Git)?);
        }
        if leads.iter().any(|lead| lead.as_deref() != Some(hash)) {
            let references = found.into_iter().map(str::to_owned).collect();
            return Err(Refusal::Ambiguous { name: name.to_owned(), references });
        }
        Ok(found.first().map(|reference| (*reference).to_owned()))
    }

    /// The one best common ancestor of two commits.
    pub(crate) fn only_merge_base(&self, base: &str, tip: &str) -> Result<String, Refusal> {
        let bases = self.require(run::oids(&self.root, &["merge-base", "--all", base, tip])).ok_or(Refusal::Git)?;
        match <[String; 1]>::try_from(bases) {
            Ok([only]) => Ok(only),
            Err(bases) if bases.is_empty() => {
                Err(Refusal::NoMergeBase { shallow: self.shallow_file.as_deref().is_some_and(std::path::Path::exists) })
            }
            Err(bases) => Err(Refusal::MergeBases(bases)),
        }
    }

    /// Every file that differs between the commits `from` and `to`.
    pub(crate) fn compared_files(&self, trees: Trees<'_>) -> Option<ComparedFiles> {
        let raw = self.tree_diff(trees, TreeDiff::Files).ok();
        self.require(raw).map(|raw| parse(&raw))
    }

    /// One file's whole-file patch from `from` to `to`, using both paths when it moved.
    pub(crate) fn compared_patch(&self, trees: Trees<'_>, file: &ComparedFile) -> Result<Vec<u8>, OutputError> {
        let diff = TreeDiff::File { path: &file.path, moved_from: file.from.as_deref(), kind: file.kind };
        self.tree_diff(trees, diff)
    }

    pub(crate) fn compared_blob(&self, trees: Trees<'_>, path: &str) -> Result<Vec<u8>, OutputError> {
        run::blob_at(&self.root, trees.new, path, trees.objects)
    }

    pub(crate) fn original_blob(&self, commit: &str, path: &str, blob: &str) -> Result<Vec<u8>, &'static str> {
        let objects = Objects::Original;
        if super::CommitId::parse(commit).is_none() || !matches!(commit.len(), 40 | 64) {
            return Err("The original commit ID is invalid.");
        }
        let resolve = |spec| self.resolve_object(spec, objects).ok_or(super::GIT_UNAVAILABLE);
        match resolve(&format!("{commit}:{path}"))? {
            Some(id) if id == blob => {}
            Some(_) => return Err("The file does not match the saved blob."),
            None => {
                return Err(if resolve(&format!("{commit}^{{commit}}"))?.is_none() {
                    "Original commit not found; Git may have pruned it."
                } else {
                    "The original path is missing in that commit."
                });
            }
        }
        run::blob_at(&self.root, commit, path, objects).map_err(|error| match error {
            OutputError::TooLarge => "The original file is too large to show.",
            OutputError::Unavailable => super::GIT_UNAVAILABLE,
            OutputError::Failed => "Git could not read the original blob.",
        })
    }

    fn tree_diff(&self, trees: Trees<'_>, diff: TreeDiff<'_>) -> Result<Vec<u8>, OutputError> {
        let dir = match trees.objects {
            Objects::WithReplacements => &self.root,
            Objects::Original => self.git_dir.as_ref().ok_or(OutputError::Failed)?,
        };
        run::tree_diff(dir, trees, diff)
    }
}

/// Reads `diff-tree --raw --numstat -z --no-abbrev`: a record for each file with
/// both modes and objects, then the line counts in the same order.
pub(super) fn parse(raw: &[u8]) -> ComparedFiles {
    let mut out = ComparedFiles::default();
    let mut tokens = raw.split(|&b| b == 0).filter(|token| !token.is_empty());
    let mut next = 0;
    while let Some(token) = tokens.next() {
        if let Some(head) = token.strip_prefix(b":") {
            let fields: Vec<&[u8]> = head.split(|&b| b == b' ').collect();
            let [old_mode, new_mode, old_id, new_id, status] = fields[..] else { break };
            let code = status.first().copied().unwrap_or(b'M');
            let old_path = if matches!(code, b'R' | b'C') { tokens.next() } else { None };
            let Some(path) = tokens.next() else { break };
            let from = old_path.map(utf8_path);
            let (Some(path), false) = (utf8_path(path), from == Some(None)) else {
                out.unrepresented += 1;
                continue;
            };
            let from = from.flatten();
            out.files.push(ComparedFile {
                path: path.to_owned(),
                from: from.filter(|_| code == b'R').map(str::to_owned),
                kind: diff_kind(code),
                old: blob(old_id, old_mode),
                new: blob(new_id, new_mode),
                add: 0,
                del: 0,
                binary: false,
            });
            continue;
        }
        let mut fields = token.splitn(3, |&b| b == b'\t');
        let (Some(add), Some(del), Some(path)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let (old, path) =
            if path.is_empty() { (tokens.next(), tokens.next().unwrap_or_default()) } else { (None, path) };
        let Some(path) = utf8_path(path) else { continue };
        let matches = |file: &ComparedFile| {
            file.path == path && (file.from.is_none() || file.from.as_deref().map(str::as_bytes) == old)
        };
        // Both lists come in the same order, so the match is normally `next`.
        let at = if out.files.get(next).is_some_and(matches) { Some(next) } else { out.files.iter().position(matches) };
        if let Some(i) = at {
            next = i + 1;
            let number = |digits: &[u8]| std::str::from_utf8(digits).ok().and_then(|text| text.parse().ok());
            let file = &mut out.files[i];
            match (number(add), number(del)) {
                (Some(add), Some(del)) => (file.add, file.del) = (add, del),
                _ => file.binary = true,
            }
        }
    }
    out
}

fn blob(id: &[u8], mode: &[u8]) -> Option<Blob> {
    let mode = u32::from_str_radix(std::str::from_utf8(mode).ok()?, 8).ok().filter(|&mode| mode != 0)?;
    let id = std::str::from_utf8(id).ok().filter(|id| id.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some(Blob { id: id.to_owned(), mode })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_keep_both_blobs_and_modes_and_counts_find_their_file() {
        let old = "1".repeat(40);
        let new = "2".repeat(40);
        let zero = "0".repeat(40);
        let raw = format!(
            ":100644 100755 {old} {old} M\0run.sh\0:100644 100644 {old} {old} R100\0a.txt\0b.txt\0\
             :000000 100644 {zero} {new} A\0pic.png\0:100644 100644 {old} {new} M\0BAD.txt\0\
             0\t0\trun.sh\x000\t0\t\0a.txt\0b.txt\0-\t-\tpic.png\0"
        );
        let mut bytes = raw.into_bytes();
        // A name that is not UTF-8 cannot be shown, and is counted instead.
        let bad = bytes.windows(3).position(|name| name == b"BAD").unwrap();
        bytes.splice(bad..bad + 3, [0xff]);
        let parsed = parse(&bytes);
        assert_eq!(parsed.unrepresented, 1);
        let [run, moved, picture] = &parsed.files[..] else { panic!("{parsed:?}") };
        assert!(run.mode_only() && !run.binary);
        assert_eq!(run.old, Some(Blob { id: old.clone(), mode: 0o100644 }));
        assert_eq!((moved.kind, moved.from.as_deref(), moved.path.as_str()), (Kind::Renamed, Some("a.txt"), "b.txt"));
        assert_eq!((picture.kind, picture.old.as_ref(), picture.binary), (Kind::Added, None, true));
    }
}
