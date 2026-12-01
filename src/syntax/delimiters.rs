//! Delimiters that depend on the opener rather than a fixed table entry.

use std::sync::Arc;

use super::{Class, Escape, Quote, find_end, is_word, string_end, word_end};

#[derive(Clone, Copy)]
pub(super) enum Dialect {
    Plain,
    Rust,
    Cpp,
    Csharp,
    Php,
    Javascript,
    Lua,
    Swift,
    /// `<<LABEL` opens text that runs to a line holding only the label, as in Ruby and HCL.
    Heredoc,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Delimiter {
    RustRaw(u8),
    CppRaw(Arc<[u8]>),
    CsharpRaw(usize),
    Heredoc(Arc<[u8]>),
    /// A heredoc that ends only at a line holding its label and nothing else.
    Alone(Arc<[u8]>),
    Template(Template),
    /// A Lua long string and the number of `=` between its brackets.
    LuaString(u8),
    /// A Lua long comment, closed like a long string of its level.
    LuaComment(u8),
    /// A Swift multiline string that needs this many `#` after its closing quotes.
    SwiftRaw(u8),
}

impl Dialect {
    /// Returns where a string ends, and the delimiter to keep if it stays open.
    pub(super) fn string(self, b: &[u8], from: usize) -> Option<(usize, Option<Delimiter>)> {
        let rest = &b[from..];
        let (end, open) = match self {
            Self::Rust if matches!(b[from], b'b' | b'c' | b'r') => {
                let (start, hashes) = rust_hashes(rest)?;
                let end = repeated_end(b, from + start, b'"', b'#', hashes.into());
                (end, end.is_none().then_some(Delimiter::RustRaw(hashes)))
            }
            Self::Cpp if matches!(b[from], b'R' | b'u' | b'U' | b'L') => {
                let (start, marks) = cpp_open(rest)?;
                let end = cpp_end(b, from + start, marks);
                (end, end.is_none().then(|| Delimiter::CppRaw(marks.into())))
            }
            Self::Csharp if rest.starts_with(b"\"\"\"") => {
                let width = rest.iter().take_while(|&&c| c == b'"').count();
                let end = repeated_end(b, from + width, b'"', b'"', width - 1);
                (end, end.is_none().then_some(Delimiter::CsharpRaw(width)))
            }
            Self::Php if rest.starts_with(b"<<<") => (None, Some(Delimiter::Heredoc(php_label(&rest[3..])?.into()))),
            // After a value, `<<` shifts or appends.
            Self::Heredoc
                if rest.starts_with(b"<<")
                    && (from == 0 || !(is_word(b[from - 1]) || matches!(b[from - 1], b'<' | b')' | b']' | b'}'))) =>
            {
                let (len, label) = heredoc_open(&rest[2..])?;
                (Some(from + 2 + len), Some(Delimiter::Alone(label.into())))
            }
            Self::Javascript if b[from] == b'`' => {
                let mut template = Template::default();
                let end = template.end(b, from + 1);
                (end, end.is_none().then_some(Delimiter::Template(template)))
            }
            Self::Lua if b[from] == b'[' => {
                let level = lua_level(rest)?;
                let end = lua_end(b, from + usize::from(level) + 2, level.into());
                (end, end.is_none().then_some(Delimiter::LuaString(level)))
            }
            Self::Swift if b[from] == b'#' => {
                let (end, open) = swift_open(b, from)?;
                (end, open.map(Delimiter::SwiftRaw))
            }
            _ => return None,
        };
        Some((end.unwrap_or(b.len()), open))
    }

    /// Returns where a comment whose closer depends on its opener ends, and the delimiter to keep if it stays open.
    #[inline]
    pub(super) fn comment(self, b: &[u8], from: usize) -> Option<(usize, Option<Delimiter>)> {
        let Self::Lua = self else { return None };
        let level = lua_level(b[from..].strip_prefix(b"--")?)?;
        let end = lua_end(b, from + usize::from(level) + 4, level.into());
        Some((end.unwrap_or(b.len()), end.is_none().then_some(Delimiter::LuaComment(level))))
    }

    /// A bit for each ASCII byte at which `string` or `comment` can find an opener.
    pub(super) fn openers(self) -> u128 {
        let bytes: &[u8] = match self {
            Self::Plain => b"",
            Self::Rust => b"bcr",
            Self::Cpp => b"RuUL",
            Self::Csharp => b"\"",
            Self::Php | Self::Heredoc => b"<",
            Self::Javascript => b"`",
            Self::Lua => b"[-",
            Self::Swift => b"#",
        };
        bytes.iter().fold(0, |bits, &byte| bits | 1 << byte)
    }
}

impl Delimiter {
    pub(super) fn class(&self) -> Class {
        if matches!(self, Self::LuaComment(_)) { Class::Comment } else { Class::Str }
    }

    pub(super) fn end(&mut self, b: &[u8]) -> Option<usize> {
        match self {
            Self::RustRaw(hashes) => repeated_end(b, 0, b'"', b'#', (*hashes).into()),
            Self::CsharpRaw(width) => repeated_end(b, 0, b'"', b'"', *width - 1),
            Self::CppRaw(marks) => cpp_end(b, 0, marks),
            Self::Heredoc(label) => {
                let line = b.trim_ascii_start();
                let after = line.strip_prefix(&**label)?;
                if after.first().is_some_and(|&c| is_word(c)) {
                    return None;
                }
                Some(b.len() - after.len() + usize::from(after.starts_with(b";")))
            }
            Self::Alone(label) => (b.trim_ascii() == &**label).then_some(b.len()),
            Self::Template(template) => template.end(b, 0),
            Self::LuaString(level) | Self::LuaComment(level) => lua_end(b, 0, (*level).into()),
            Self::SwiftRaw(hashes) => swift_end(b, 0, (*hashes).into(), 3),
        }
    }
}

fn rust_hashes(rest: &[u8]) -> Option<(usize, u8)> {
    let prefix = usize::from(matches!(rest.first(), Some(b'b' | b'c')));
    let after = rest.get(prefix..)?.strip_prefix(b"r")?;
    let count = after.iter().take_while(|&&c| c == b'#').count();
    (after.get(count) == Some(&b'"')).then_some(())?;
    Some((prefix + count + 2, u8::try_from(count).ok()?))
}

/// The number of `=` in a long bracket opener such as `[==[`.
fn lua_level(rest: &[u8]) -> Option<u8> {
    let after = rest.strip_prefix(b"[")?;
    let level = after.iter().take_while(|&&c| c == b'=').count();
    (after.get(level) == Some(&b'[')).then_some(())?;
    u8::try_from(level).ok()
}

/// Where a Swift string that starts with `#` ends, and the number of `#` that close it if it stays open.
fn swift_open(b: &[u8], from: usize) -> Option<(Option<usize>, Option<u8>)> {
    // Only the first `#` of a run opens a string, so a long run is counted once, not from each of its bytes.
    if from > 0 && b[from - 1] == b'#' {
        return None;
    }
    let hashes = b[from..].iter().take_while(|&&c| c == b'#').count();
    let marks = u8::try_from(hashes).ok()?;
    let quotes = b[from + hashes..].iter().take(3).take_while(|&&c| c == b'"').count();
    if quotes == 0 {
        return None;
    }
    // A closer on the same line makes one string of it, even when that string starts with two quotes.
    let end = swift_end(b, from + hashes + 1, hashes, 1);
    Some((end, (end.is_none() && quotes == 3).then_some(marks)))
}

/// Where a `]`, `level` `=` and another `]` end.
fn lua_end(b: &[u8], from: usize, level: usize) -> Option<usize> {
    let mut i = from;
    while i < b.len() {
        if b[i] != b']' {
            i += 1;
            continue;
        }
        let marks = b[i + 1..].iter().take(level).take_while(|&&c| c == b'=').count();
        // The byte after a failed run may be the `]` that starts the real closer.
        i += 1 + marks;
        if marks == level && b.get(i) == Some(&b']') {
            return Some(i + 1);
        }
    }
    None
}

/// Finds the matching raw Swift closer, skipping escaped characters such as `\#"`.
fn swift_end(b: &[u8], from: usize, hashes: usize, quotes: usize) -> Option<usize> {
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'\\' => {
                i += 1;
                let marks = b[i..].iter().take(hashes).take_while(|&&c| c == b'#').count();
                i += marks + usize::from(marks == hashes);
            }
            b'"' => {
                let count = b[i..].iter().take_while(|&&c| c == b'"').count();
                i += count;
                if count >= quotes {
                    let marks = b[i..].iter().take(hashes).take_while(|&&c| c == b'#').count();
                    i += marks;
                    if marks == hashes {
                        return Some(i);
                    }
                }
            }
            _ => i += 1,
        }
    }
    None
}

fn repeated_end(b: &[u8], from: usize, first: u8, repeat: u8, count: usize) -> Option<usize> {
    // A failed run contains fewer than `count` repeats. Skip it rather than
    // trying the same bytes again for delimiters made of repeated quotes.
    let mut i = from;
    while i < b.len() {
        if b[i] != first {
            i += 1;
            continue;
        }
        i += 1;
        let n = b[i..].iter().take(count).take_while(|&&c| c == repeat).count();
        i += n;
        if n == count {
            return Some(i);
        }
    }
    None
}

fn cpp_open(rest: &[u8]) -> Option<(usize, &[u8])> {
    let prefix = [b"R\"".as_slice(), b"u8R\"", b"uR\"", b"UR\"", b"LR\""]
        .iter()
        .find(|&&prefix| rest.starts_with(prefix))?
        .len();
    let marks = &rest[prefix..];
    let end = marks.iter().take(17).position(|&c| c == b'(')?;
    let marks = &marks[..end];
    marks.iter().all(|&c| c.is_ascii_graphic() && !matches!(c, b')' | b'\\')).then_some((prefix + end + 1, marks))
}

fn cpp_end(b: &[u8], from: usize, marks: &[u8]) -> Option<usize> {
    let offset = marks.len() + 1;
    (from..b.len().saturating_sub(offset))
        .find(|&i| b[i] == b')' && b[i + 1..i + offset] == *marks && b[i + offset] == b'"')
        .map(|i| i + offset + 1)
}

fn php_label(after: &[u8]) -> Option<&[u8]> {
    // Check the label first so overlapping `<<<` candidates cannot all scan the line's trailing whitespace.
    let after = after.trim_ascii_start();
    let (label, quote) = match after {
        [quote @ (b'\'' | b'"'), inner @ ..] => (inner, Some(quote)),
        _ => (after, None),
    };
    if !label.first().is_some_and(|&c| is_word(c) && !c.is_ascii_digit()) {
        return None;
    }
    let (label, tail) = label.split_at(word_end(label, 1));
    let tail = match quote {
        Some(quote) => tail.strip_prefix(&[*quote])?,
        None => tail,
    };
    tail.trim_ascii_start().is_empty().then_some(label)
}

/// The length and label of what follows `<<`: an optional `~` or `-`, then a
/// label that is quoted or all capitals, which a value added to a list seldom is.
fn heredoc_open(after: &[u8]) -> Option<(usize, &[u8])> {
    let squiggle = usize::from(matches!(after.first(), Some(b'~' | b'-')));
    let (quote, start) = match after.get(squiggle) {
        Some(&quote @ (b'\'' | b'"' | b'`')) => (Some(quote), squiggle + 1),
        _ => (None, squiggle),
    };
    let first = *after.get(start)?;
    let shouted = || after[start..word_end(after, start)].iter().all(|c| !c.is_ascii_lowercase());
    let named = if quote.is_some() { is_word(first) } else { shouted() && is_word(first) };
    if !named || first.is_ascii_digit() {
        return None;
    }
    let end = word_end(after, start);
    let label = &after[start..end];
    match quote {
        Some(quote) => (after.get(end) == Some(&quote)).then_some((end + 1, label)),
        None => Some((end, label)),
    }
}

/// Inside `${…}` we only track what can hide a closing brace or backtick.
#[derive(Clone, Debug, Default)]
pub struct Template {
    /// Brace depth inside `${…}`, or `None` while in the text of a template.
    braces: Option<usize>,
    parent: Option<Arc<Parent>>,
    barrier: Option<Barrier>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Barrier {
    Comment,
    Quote(u8),
}

impl Barrier {
    fn end(self, b: &[u8], i: usize) -> Option<usize> {
        match self {
            Self::Comment => find_end(b, i, "*/"),
            Self::Quote(mark) => {
                let close = if mark == b'\'' { "'" } else { "\"" };
                let q = Quote { open: close, close, multiline: false, escape: Escape::Backslash, extra_quotes: 0 };
                string_end(b, i, &q)
            }
        }
    }
}

/// Share unchanged ancestors between line starts rather than copying the stack.
#[derive(Debug)]
struct Parent {
    braces: usize,
    parent: Option<Arc<Self>>,
}

impl Drop for Parent {
    fn drop(&mut self) {
        // A file can contain deeply nested templates. Drop unique ancestors iteratively.
        let mut next = self.parent.take();
        while let Some(mut parent) = next.and_then(Arc::into_inner) {
            next = parent.parent.take();
        }
    }
}

impl PartialEq for Template {
    fn eq(&self, other: &Self) -> bool {
        self.braces == other.braces
            && self.barrier == other.barrier
            && match (&self.parent, &other.parent) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

impl Template {
    fn end(&mut self, b: &[u8], mut i: usize) -> Option<usize> {
        if let Some(barrier) = self.barrier {
            i = barrier.end(b, i)?;
            self.barrier = None;
        }
        while i < b.len() {
            let rest = &b[i..];
            let barrier = if let Some(braces) = self.braces {
                match rest {
                    [b'/', b'/', ..] => return None,
                    [b'/', b'*', ..] => Some((Barrier::Comment, i + 2)),
                    [mark @ (b'\'' | b'"'), ..] => Some((Barrier::Quote(*mark), i + 1)),
                    _ => {
                        match b[i] {
                            b'{' => self.braces = Some(braces + 1),
                            b'}' => self.braces = braces.checked_sub(1),
                            b'`' => {
                                self.parent = Some(Arc::new(Parent { braces, parent: self.parent.take() }));
                                self.braces = None;
                            }
                            _ => {}
                        }
                        None
                    }
                }
            } else {
                match rest {
                    [b'`', ..] => {
                        let Some(parent) = self.parent.take() else { return Some(i + 1) };
                        self.braces = Some(parent.braces);
                        self.parent = parent.parent.clone();
                    }
                    [b'$', b'{', ..] => {
                        self.braces = Some(0);
                        i += 1;
                    }
                    [b'\\', ..] => i += 1,
                    _ => {}
                }
                None
            };
            if let Some((barrier, from)) = barrier {
                let Some(end) = barrier.end(b, from) else {
                    self.barrier = Some(barrier);
                    return None;
                };
                i = end;
            } else {
                i += 1;
            }
        }
        None
    }
}
