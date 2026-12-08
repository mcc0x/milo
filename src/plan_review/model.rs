use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, Read, Write};
use std::ops::Range;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::fs_ops::{self, Temp};

const PLAN_LIMIT: usize = 128 * 1024;
const LINE_LIMIT: usize = 4000;
const PATH_LIMIT: usize = 32 * 1024;
const STATE_LIMIT: usize = 384 * 1024;
const PLAN_COUNT: usize = 16;
const MAGIC: &[u8] = b"milo-plan-review\x01";
pub(super) const NOTE_COUNT: usize = 12;
pub(super) const NOTE_BYTES: usize = 2000;
pub(super) const QUOTE_BYTES: usize = 2048;
const QUOTE_LINES: usize = 20;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Snapshot {
    pub text: String,
    stamp: String,
}

impl Snapshot {
    pub fn read(path: &Path) -> io::Result<Self> {
        let mut file = fs_ops::open_read(path)?;
        let stamp = source_stamp(&file)?;
        let text = read_bytes(&mut file, PLAN_LIMIT)
            .map_err(|err| if err.kind() == ErrorKind::InvalidData { invalid("plan exceeds 128 KiB") } else { err })?;
        let latest = fs_ops::open_read(path)?;
        if stamp != source_stamp(&file)? || stamp != source_stamp(&latest)? {
            return Err(io::Error::new(ErrorKind::WouldBlock, "plan changed while it was being read"));
        }
        let text = String::from_utf8(text).map_err(|_| invalid("plan must be UTF-8 text"))?;
        if !valid_plan(&text) {
            return Err(invalid("plan exceeds 4000 lines or contains non-text controls"));
        }
        Ok(Self { text, stamp })
    }

    pub fn id(&self) -> String {
        format!("{:016x}", hash(self.stamp.bytes().chain(self.text.bytes())))
    }

    pub fn passage(&self, lines: Range<usize>) -> Option<&str> {
        if !(1..=QUOTE_LINES).contains(&lines.len()) || lines.end > LINE_LIMIT {
            return None;
        }
        let first = if lines.start == 0 { 0 } else { self.text.match_indices('\n').nth(lines.start - 1)?.0 + 1 };
        let end =
            self.text[first..].split_inclusive('\n').take(lines.len()).try_fold((0, 0), |(count, bytes), row| {
                let total = bytes + row.len();
                (total <= QUOTE_BYTES).then_some((count + 1, total))
            })?;
        (end.0 == lines.len() && end.1 != 0).then_some(&self.text[first..first + end.1])
    }
}

fn source_stamp(file: &File) -> io::Result<String> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid("plan must be a regular file"));
    }
    #[cfg(unix)]
    return Ok(format!(
        "{}:{}:{}:{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec()
    ));
    #[cfg(windows)]
    {
        let (volume, index) = crate::sys::identity(file)?;
        return Ok(format!(
            "{volume}:{index}:{}:{}:{}",
            metadata.creation_time(),
            metadata.last_write_time(),
            metadata.len()
        ));
    }
}

fn valid_plan(text: &str) -> bool {
    text.split_inclusive('\n').count() <= LINE_LIMIT
        && text.char_indices().all(|(at, ch)| {
            !ch.is_control() || matches!(ch, '\n' | '\t') || (ch == '\r' && text.as_bytes().get(at + 1) == Some(&b'\n'))
        })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Note {
    pub lines: Range<usize>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Verdict {
    Revise,
    Approve,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Revise => "Revise",
            Self::Approve => "Approved",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Round {
    pub source: Snapshot,
    pub notes: Vec<Note>,
    pub verdict: Option<Verdict>,
}

pub(super) fn newest<'a>(rounds: &'a mut Vec<Round>, source: &Snapshot) -> &'a mut Round {
    if rounds.last().is_none_or(|round| round.source != *source) {
        if rounds.len() == 2 {
            rounds.remove(0);
        }
        rounds.push(Round { source: source.clone(), notes: Vec::new(), verdict: None });
    }
    rounds.last_mut().expect("round was saved or just added")
}

pub(super) struct Store {
    dir: PathBuf,
    file: PathBuf,
    key: PathBuf,
}

impl Store {
    pub fn new(state: &Path, key: PathBuf) -> Self {
        let dir = state.join("plan-review");
        let file = dir.join(format!("{:016x}.review", hash(key.as_os_str().as_encoded_bytes().iter().copied())));
        Self { dir, file, key }
    }

    fn dir(&self) -> io::Result<File> {
        let file = fs_ops::open_dir(&self.dir)?;
        #[cfg(unix)]
        if file.metadata()?.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(ErrorKind::PermissionDenied, "plan review state directory is not private"));
        }
        Ok(file)
    }

    pub fn load(&self) -> io::Result<Vec<Round>> {
        match self.dir() {
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        }
        match fs_ops::open_read(&self.file) {
            Ok(mut file) if file.metadata()?.is_file() => {
                let bytes = read_bytes(&mut file, STATE_LIMIT)?;
                decode(&bytes, &self.key)
                    .ok_or_else(|| invalid("saved review is invalid or belongs to a different plan"))
            }
            Ok(_) => Err(invalid("saved review is not a regular file")),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(err),
        }
    }

    pub fn save(&self, before: &[Round], after: &[Round]) -> io::Result<()> {
        if before.is_empty() && after.is_empty() {
            return Ok(());
        }
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&self.dir)?;
        self.dir()?;
        let lock = fs_ops::dir_lock(&self.dir)?;
        lock.try_lock().map_err(|err| match err {
            fs::TryLockError::WouldBlock => io::Error::new(ErrorKind::WouldBlock, "another pane is saving; try again"),
            fs::TryLockError::Error(err) => err,
        })?;
        let _lock = fs_ops::UnlockOnDrop(lock);
        if self.load()? != before {
            return Err(io::Error::new(ErrorKind::AlreadyExists, "another pane changed this review; reopen it"));
        }
        let pending = self.dir.join(".pending");
        match fs::remove_file(&pending) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        if after.is_empty() {
            return fs::remove_file(&self.file);
        }
        if before.is_empty() {
            let mut count = 0;
            for entry in fs::read_dir(&self.dir)? {
                if Path::new(&entry?.file_name()).extension().is_some_and(|ext| ext == "review") {
                    count += 1;
                    if count == PLAN_COUNT {
                        return Err(invalid("16 saved plan reviews; clear one before saving another"));
                    }
                }
            }
        }
        let data = encode(&self.key, after);
        if data.len() > STATE_LIMIT {
            return Err(invalid("saved review exceeds its storage limit"));
        }
        let (temp, mut file) = Temp::create(pending)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        temp.replace(&self.file)
    }
}

pub(super) fn plan_path(path: &Path) -> io::Result<PathBuf> {
    let markdown = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ["md", "markdown"].iter().any(|candidate| candidate.eq_ignore_ascii_case(ext)));
    if !markdown {
        return Err(invalid("expected one .md or .markdown file"));
    }
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let full = crate::sys::canonicalize(parent)?.join(path.file_name().expect("a path with an extension has a name"));
    if full.as_os_str().as_encoded_bytes().len() > PATH_LIMIT {
        return Err(invalid("plan path is too long"));
    }
    Ok(full)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

fn read_bytes(file: &mut File, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(u64::try_from(limit + 1).expect("bounded file size")).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("file exceeds its size limit"));
    }
    Ok(bytes)
}

fn hash(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

fn encode(key: &Path, rounds: &[Round]) -> Vec<u8> {
    fn number(out: &mut Vec<u8>, value: usize) {
        out.extend(u32::try_from(value).expect("bounded review field").to_le_bytes());
    }

    fn field(out: &mut Vec<u8>, bytes: &[u8]) {
        number(out, bytes.len());
        out.extend_from_slice(bytes);
    }

    let mut out = MAGIC.to_vec();
    field(&mut out, key.as_os_str().as_encoded_bytes());
    number(&mut out, rounds.len());
    for round in rounds {
        field(&mut out, round.source.stamp.as_bytes());
        field(&mut out, round.source.text.as_bytes());
        out.push(match round.verdict {
            None => 0,
            Some(Verdict::Revise) => 1,
            Some(Verdict::Approve) => 2,
        });
        number(&mut out, round.notes.len());
        for note in &round.notes {
            number(&mut out, note.lines.start);
            number(&mut out, note.lines.end);
            field(&mut out, note.text.as_bytes());
        }
    }
    out
}

fn decode(bytes: &[u8], key: &Path) -> Option<Vec<Round>> {
    fn number(input: &mut &[u8]) -> Option<usize> {
        let (field, rest) = input.split_first_chunk::<4>()?;
        *input = rest;
        usize::try_from(u32::from_le_bytes(*field)).ok()
    }

    fn field<'a>(input: &mut &'a [u8], limit: usize) -> Option<&'a [u8]> {
        let len = number(input)?;
        let (value, rest) = input.split_at_checked(len)?;
        *input = rest;
        (len <= limit).then_some(value)
    }

    fn text(input: &mut &[u8], limit: usize) -> Option<String> {
        Some(std::str::from_utf8(field(input, limit)?).ok()?.to_owned())
    }

    let mut input = bytes.strip_prefix(MAGIC)?;
    if field(&mut input, PATH_LIMIT)? != key.as_os_str().as_encoded_bytes() {
        return None;
    }
    let count = number(&mut input)?;
    if !(1..=2).contains(&count) {
        return None;
    }
    let mut rounds = Vec::with_capacity(count);
    for _ in 0..count {
        let stamp = text(&mut input, 160)?;
        let contents = text(&mut input, PLAN_LIMIT)?;
        if stamp.is_empty()
            || !stamp.bytes().all(|b| b.is_ascii_digit() || matches!(b, b':' | b'-'))
            || !valid_plan(&contents)
        {
            return None;
        }
        let source = Snapshot { stamp, text: contents };
        let (verdict, rest) = input.split_first()?;
        input = rest;
        let verdict = match verdict {
            0 => None,
            1 => Some(Verdict::Revise),
            2 => Some(Verdict::Approve),
            _ => return None,
        };
        let count = number(&mut input)?;
        if count > NOTE_COUNT || (count == 0 && verdict != Some(Verdict::Approve)) {
            return None;
        }
        let mut notes = Vec::with_capacity(count);
        for _ in 0..count {
            let lines = number(&mut input)?..number(&mut input)?;
            let text = text(&mut input, NOTE_BYTES)?;
            if text.trim().is_empty() || text.chars().any(|ch| ch != '\n' && ch.is_control()) {
                return None;
            }
            source.passage(lines.clone())?;
            notes.push(Note { lines, text });
        }
        rounds.push(Round { source, verdict, notes });
    }
    input.is_empty().then_some(rounds)
}
