//! One explicitly saved round per branch queue. The generation remains after
//! clear so that even a pane opened before the first save cannot resurrect it.

use std::fmt::Write as _;
#[cfg(unix)]
use std::fs;
use std::io::{self, Read as _};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
use std::path::{Path, PathBuf};

use super::{Store, blob, fields, hex, object, object_id, optional_text, unhex};
use crate::compare::notes::{Anchor, Taking};
use crate::compare::{Comparison, Mode, Side, letter, plain};
use crate::diff::LineKind;
use crate::git::Kind;
use crate::git::compare::{ComparedFile, Named};
use crate::reader::{Picked, PickedLine};
use crate::review::notes::{NOTE_LIMIT, NOTES_LIMIT, Note};
use crate::{fs_ops, preferences};

const LIMIT: usize = 1 << 20;

#[derive(Default)]
pub(in crate::compare) struct Checkpoint {
    pub(in crate::compare) generation: u64,
    pub(in crate::compare) pins: Option<Comparison>,
}

impl Store {
    fn checkpoint_path(&self) -> io::Result<PathBuf> {
        let original = self.record.with_extension("checkpoint");
        self.check_folder(&self.dir)?;
        #[cfg(unix)]
        {
            let dir = self.dir.with_file_name("branch-checkpoints");
            self.check_folder(&dir)?;
            let path = dir.join(original.file_name().expect("review has a file name"));
            if entry_exists(&path)? || !entry_exists(&original)? {
                return Ok(path);
            }
        }
        Ok(original)
    }

    fn checkpoint_header(&self) -> String {
        format!("milo checkpoint 1 {} {} {}", self.key.worktree, self.key.base.token(), self.key.tip.token())
    }

    pub(in crate::compare) fn checkpoint(&self) -> io::Result<(Checkpoint, Taking)> {
        self.read_checkpoint(&self.checkpoint_path()?)
    }

    fn read_checkpoint(&self, path: &Path) -> io::Result<(Checkpoint, Taking)> {
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid saved review; move {} aside, then refresh", path.display()),
            )
        };
        let file = match fs_ops::open_read(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Checkpoint::default(), Taking::new())),
            other => other?,
        };
        #[cfg(unix)]
        private_folder(path.parent().expect("review has a folder"))?;
        let info = file.metadata()?;
        #[cfg(unix)]
        // SAFETY: geteuid takes no arguments and cannot fail.
        let private = info.uid() == unsafe { libc::geteuid() } && info.mode() & 0o077 == 0;
        #[cfg(windows)]
        let private = crate::sys::file_security(&file)? == crate::sys::private_security()?;
        if !private || !info.is_file() || info.len() > LIMIT as u64 {
            return Err(invalid());
        }
        let mut text = String::new();
        file.take(LIMIT as u64 + 1).read_to_string(&mut text)?;
        if text.len() > LIMIT || !text.ends_with('\n') {
            return Err(invalid());
        }
        let mut lines = text.lines();
        if lines.next() != Some(self.checkpoint_header().as_str()) {
            return Err(invalid());
        }
        let generation = lines.next().and_then(|s| s.parse().ok()).filter(|n| *n > 0).ok_or_else(invalid)?;
        let pins = lines.next().map(|line| decode_pins(line).ok_or_else(invalid)).transpose()?;
        let mut taking = Taking::new();
        while let Some(line) = lines.next() {
            if taking.count() >= NOTES_LIMIT {
                return Err(invalid());
            }
            let (anchor, note) = decode_note(decode_pins(line).ok_or_else(invalid)?, &mut lines).ok_or_else(invalid)?;
            taking.anchors.push(anchor);
            taking.notes.push(note);
        }
        Ok((Checkpoint { pins, generation }, taking))
    }

    pub(in crate::compare) fn save_checkpoint(
        &self,
        expected: u64,
        round: Option<(&Comparison, &Taking)>,
    ) -> io::Result<Checkpoint> {
        let generation = expected.checked_add(1).ok_or_else(|| io::Error::other("checkpoint generation exhausted"))?;
        let mut text = format!("{}\n{generation}\n", self.checkpoint_header());
        if let Some((comparison, taking)) = round {
            encode_pins(&mut text, comparison);
            for (anchor, note) in taking.anchors.iter().zip(&taking.notes) {
                encode_note(&mut text, anchor, note);
                if text.len() > LIMIT {
                    return Err(io::Error::other("saved review would exceed 1 MiB; remove a note first"));
                }
            }
        }
        let path = self.checkpoint_path()?;
        #[cfg(unix)]
        fs::DirBuilder::new().mode(0o700).recursive(true).create(path.parent().expect("review has a folder"))?;
        preferences::locked(&path, |dir| {
            #[cfg(unix)]
            private_folder(dir)?;
            if self.checkpoint_path()? != path || self.read_checkpoint(&path)?.0.generation != expected {
                return Err(io::Error::other("saved review changed in another pane; refresh with r"));
            }
            preferences::replace(dir, &path, &text)
        })?;
        Ok(Checkpoint { generation, pins: round.map(|(comparison, _)| comparison.clone()) })
    }
}

#[cfg(unix)]
fn entry_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
fn private_folder(dir: &Path) -> io::Result<()> {
    let info = fs_ops::open_dir(dir)?.metadata()?;
    // SAFETY: geteuid takes no arguments and cannot fail.
    if info.uid() != unsafe { libc::geteuid() } || info.mode() & 0o022 != 0 {
        return Err(io::Error::other("review folder must not be writable by other users"));
    }
    Ok(())
}

fn encode_pins(out: &mut String, c: &Comparison) {
    writeln!(
        out,
        "pins {} {} {} {} {} {} {}",
        hex(c.base.name.as_bytes()),
        optional_text(c.base.reference.as_deref()),
        c.base.hash,
        hex(c.tip.name.as_bytes()),
        optional_text(c.tip.reference.as_deref()),
        c.tip.hash,
        c.old
    )
    .unwrap();
}

fn optional(word: &str) -> Option<Option<String>> {
    if word == "-" { Some(None) } else { unhex(word).map(Some) }
}

fn decode_pins(line: &str) -> Option<Comparison> {
    let [base, base_ref, base_id, tip, tip_ref, tip_id, old] = fields(line.strip_prefix("pins ")?)?;
    [base_id, tip_id, old].iter().all(|id| object_id(id)).then_some(())?;
    let named = |word, reference, id: &str| {
        Some(Named { name: unhex(word)?, reference: optional(reference)?, hash: id.to_owned() })
    };
    Some(Comparison {
        base: named(base, base_ref, base_id)?,
        tip: named(tip, tip_ref, tip_id)?,
        old: old.to_owned(),
        mode: Mode::Branch,
    })
}

fn encode_note(out: &mut String, anchor: &Anchor, note: &Note) {
    encode_pins(out, &anchor.comparison);
    let f = &anchor.file;
    writeln!(
        out,
        "file {} {} {} {} {} {} {}",
        hex(f.path.as_bytes()),
        optional_text(f.from.as_deref()),
        letter(f.kind),
        object(f.old.as_ref()),
        object(f.new.as_ref()),
        f.add,
        f.del
    )
    .unwrap();
    let range = |side| {
        anchor.spans.iter().find(|s| s.side == side).map_or_else(|| "-".into(), |s| format!("{}:{}", s.first, s.last))
    };
    writeln!(
        out,
        "note {} {} {} {} {} {} {}",
        note.at,
        note.len,
        range(Side::Old),
        range(Side::New),
        note.copied,
        note.lines.len(),
        hex(note.text.as_bytes())
    )
    .unwrap();
    for line in &note.lines {
        let sign = match line.kind {
            LineKind::Add => "+",
            LineKind::Del => "-",
            LineKind::Same => "=",
        };
        writeln!(out, "{sign} {} {}", line.number, hex(line.text.as_bytes())).unwrap();
    }
}

fn range(word: &str) -> Option<Option<(u32, u32)>> {
    if word == "-" {
        return Some(None);
    }
    let (first, last) = word.split_once(':')?;
    let (first, last) = (first.parse().ok()?, last.parse().ok()?);
    (first > 0 && last >= first).then_some(Some((first, last)))
}

fn decode_note<'a>(comparison: Comparison, lines: &mut impl Iterator<Item = &'a str>) -> Option<(Anchor, Note)> {
    let [path, from, kind, old, new, add, del] = fields(lines.next()?.strip_prefix("file ")?)?;
    let kind = match kind {
        "A" => Kind::Added,
        "D" => Kind::Deleted,
        "R" => Kind::Renamed,
        "M" => Kind::Modified,
        _ => return None,
    };
    let file = ComparedFile {
        path: unhex(path)?,
        from: optional(from)?,
        kind,
        old: blob(old)?,
        new: blob(new)?,
        add: add.parse().ok()?,
        del: del.parse().ok()?,
        binary: false,
    };
    let [at, len, removed, kept, copied, count, text] = fields(lines.next()?.strip_prefix("note ")?)?;
    let (at, len, count) = (at.parse::<usize>().ok()?, len.parse().ok()?, count.parse().ok()?);
    if !(1..=12).contains(&count) || count > len || at.checked_add(len).is_none() {
        return None;
    }
    let text = unhex(text)?;
    if text.chars().count() > NOTE_LIMIT || text.chars().any(|c| c.is_control() && c != '\n') {
        return None;
    }
    let mut picked = Picked { at, len, kept: range(kept)?, removed: range(removed)?, lines: Vec::new() };
    for _ in 0..count {
        let [sign, number, quote] = fields(lines.next()?)?;
        let number = number.parse().ok().filter(|n| *n > 0)?;
        let kind = match sign {
            "+" => LineKind::Add,
            "-" => LineKind::Del,
            "=" => LineKind::Same,
            _ => return None,
        };
        let text = if quote.is_empty() { String::new() } else { unhex(quote)? };
        picked.lines.push(PickedLine { kind, number, text });
    }
    let anchor = Anchor::capture(&comparison, &file, &picked).ok()?;
    let mut note = Note::new(plain(&file.path), picked, text).with_context(anchor.context());
    note.copied = copied.parse().ok()?;
    Some((anchor, note))
}
