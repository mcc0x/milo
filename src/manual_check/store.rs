use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Component, Path, PathBuf};

use super::{OBSERVATION_LIMIT, TEXT_LIMIT, below_limit, clean_text};
use crate::fs_ops;
use crate::git::manual_check::{Changes, Worktree, is_oid};

const FILE_LIMIT: u64 = 64 * 1024;
const VERSION: &str = "milo-manual-check-v1";
const INVALID: &str = "Saved manual check is invalid or too large; it was not changed.";

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Check {
    pub definition: Definition,
    pub observations: Vec<Observation>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Definition {
    pub id: u128,
    pub steps: String,
    pub expected: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Observation {
    pub oid: String,
    pub changes: Changes,
    pub build: String,
    pub environment: String,
    pub result: String,
}

pub(super) struct Store {
    dir: PathBuf,
    path: PathBuf,
}

impl Store {
    pub fn new(state: &Path, worktree: &Worktree) -> Result<Self, String> {
        let dir = state.join("manual-checks");
        let ancestor = existing_ancestor(&dir)?;
        for folder in [&worktree.root, &worktree.git_dir, &worktree.common_dir] {
            if ancestor.starts_with(folder.canonicalize().map_err(state_error)?) {
                return Err("Milo's manual check state must be outside the Git worktree and its Git folder.".into());
            }
        }
        let path = dir.join(format!("{}.tsv", worktree.key));
        Ok(Self { dir, path })
    }

    pub fn load(&self) -> Result<Option<Check>, String> {
        match fs_ops::open_dir(&self.dir) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(state_error(e)),
        }
        let file = match fs_ops::open_read(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(state_error(e)),
        };
        let meta = file.metadata().map_err(state_error)?;
        if !meta.is_file() || meta.len() > FILE_LIMIT {
            return Err(INVALID.into());
        }
        let mut raw = Vec::new();
        file.take(FILE_LIMIT + 1).read_to_end(&mut raw).map_err(state_error)?;
        if raw.len() as u64 > FILE_LIMIT {
            return Err(INVALID.into());
        }
        decode(std::str::from_utf8(&raw).map_err(|_| INVALID)?).map(Some).ok_or_else(|| INVALID.into())
    }

    pub fn define(&self, definition: Definition) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(state_error)?;
        let _lock = self.lock()?;
        if self.load()?.is_some() {
            return Err("A manual check was already saved in this worktree. Nothing replaced.".into());
        }
        self.save(&Check { definition, observations: Vec::new() })
    }

    pub fn record(&self, definition_id: u128, observation: Observation) -> Result<(), String> {
        let _lock = self.lock()?;
        let mut saved = self
            .load()?
            .filter(|saved| saved.definition.id == definition_id)
            .ok_or("The manual check was cleared or replaced. Nothing saved; open it again.")?;
        below_limit(&saved)?;
        saved.observations.push(observation);
        self.save(&saved)
    }

    pub fn clear(&self, expected: &Check) -> Result<(), String> {
        let _lock = self.lock()?;
        if self.load()?.as_ref() != Some(expected) {
            return Err("The manual check changed. Nothing deleted; open it again before clearing.".into());
        }
        fs::remove_file(&self.path).map_err(state_error)
    }

    fn lock(&self) -> Result<fs::File, String> {
        let lock = fs_ops::dir_lock(&self.dir).map_err(state_error)?;
        fs_ops::lock_dir(&lock).map_err(state_error)?;
        Ok(lock)
    }

    fn save(&self, check: &Check) -> Result<(), String> {
        let raw = encode(check);
        let (temp, mut file) =
            fs_ops::Temp::create(self.dir.join(format!(".manual-check-{:032x}", stamp()?))).map_err(state_error)?;
        file.write_all(raw.as_bytes()).and_then(|()| file.sync_all()).map_err(state_error)?;
        drop(file);
        temp.replace(&self.path).map_err(state_error)
    }
}

fn state_error(error: io::Error) -> String {
    format!("Could not access Milo's local manual check state: {error}")
}

fn existing_ancestor(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err("Milo's manual check state needs an absolute path without parent steps.".into());
    }
    for ancestor in path.ancestors() {
        match ancestor.symlink_metadata() {
            Ok(_) => return ancestor.canonicalize().map_err(state_error),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(state_error(e)),
        }
    }
    Err("Milo's manual check state directory is unavailable.".into())
}

pub(super) fn stamp() -> Result<u128, String> {
    let mut bytes = [0; 16];
    #[cfg(unix)]
    let result = fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes));
    #[cfg(windows)]
    let result = crate::sys::random(&mut bytes);
    result.map_err(state_error)?;
    Ok(u128::from_ne_bytes(bytes))
}

fn encode(check: &Check) -> String {
    let Definition { id, steps, expected } = &check.definition;
    let mut out = format!("{VERSION}\t{id:032x}\t{steps}\t{expected}\n");
    for Observation { oid, changes, build, environment, result } in &check.observations {
        let status = match changes {
            Changes::NoneReported => "reported-clean",
            Changes::Dirty => "dirty",
            Changes::Unknown => "unknown",
        };
        let _ = writeln!(out, "{oid}\t{status}\t{build}\t{environment}\t{result}");
    }
    out
}

fn decode(raw: &str) -> Option<Check> {
    let mut lines = raw.strip_suffix('\n')?.split('\n');
    let [VERSION, id, steps, expected] = row(lines.next()?)? else { return None };
    let definition = Definition {
        id: u128::from_str_radix(id, 16).ok().filter(|_| id.len() == 32)?,
        steps: field(steps, false)?,
        expected: field(expected, false)?,
    };
    let mut observations = Vec::new();
    for line in lines {
        let [oid, status, build, environment, result] = row(line)?;
        if observations.len() == OBSERVATION_LIMIT || !is_oid(oid) {
            return None;
        }
        observations.push(Observation {
            oid: oid.to_owned(),
            changes: match status {
                "reported-clean" => Changes::NoneReported,
                "dirty" => Changes::Dirty,
                "unknown" => Changes::Unknown,
                _ => return None,
            },
            build: field(build, true)?,
            environment: field(environment, false)?,
            result: field(result, false)?,
        });
    }
    Some(Check { definition, observations })
}

fn row<const N: usize>(line: &str) -> Option<[&str; N]> {
    let mut fields = line.split('\t');
    let mut row = [""; N];
    for field in &mut row {
        *field = fields.next()?;
    }
    match fields.next() {
        Some(_) => None,
        None => Some(row),
    }
}

fn field(text: &str, optional: bool) -> Option<String> {
    if text.len() > TEXT_LIMIT || (!optional && text.is_empty()) {
        return None;
    }
    let clean = clean_text(text);
    (clean == text).then_some(clean)
}
