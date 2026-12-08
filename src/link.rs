//! Turns the files a pane names into links that Rex opens (OSC 8).
//!
//! Rex for Mac opens a `file://` link on ⌘-click and previews it with Quick
//! Look; from a terminal on another computer it downloads the file first. Each
//! link names this computer's host, so that a file on a remote host is never
//! taken for one on the computer Rex runs on.
//!
//! A file name comes from the checkout and may hold anything. Every byte of
//! the path and the host outside a small safe set is percent-encoded, so no
//! control character and no end of the link's sequence can reach the terminal
//! through it.

use std::collections::HashMap;
use std::path::Path;

/// More links than this, and the table is begun again with the next frame.
const KEPT: usize = 2048;

/// The links of the frames drawn so far, each with a number that stays the
/// same from frame to frame, so a cell compares with the last frame's by number.
pub(crate) struct Links {
    /// This computer's host name, percent-encoded.
    host: String,
    /// The link numbered `n` is `urls[n - 1]`; 0 is no link.
    urls: Vec<String>,
    numbers: HashMap<String, u32>,
}

impl Links {
    /// Links for this terminal, or `None` where they are not drawn: outside a
    /// Rex pane, or when this computer's name cannot be told.
    pub(crate) fn for_terminal() -> Option<Self> {
        if crate::term::host() != crate::term::Host::Rex || !crate::rex::inside() {
            return None;
        }
        Self::for_host(&host_name()?)
    }

    pub(crate) fn for_host(host: &[u8]) -> Option<Self> {
        if host.is_empty() {
            return None;
        }
        let mut encoded = String::new();
        encode(host, &mut encoded);
        Some(Self { host: encoded, urls: Vec::new(), numbers: HashMap::new() })
    }

    /// The number of the link to `path`, an absolute path on this computer,
    /// or `None` for a path no link is made for.
    pub(crate) fn number(&mut self, path: &Path) -> Option<u32> {
        let url = file_url(&self.host, path)?;
        if let Some(&number) = self.numbers.get(&url) {
            return Some(number);
        }
        self.urls.push(url.clone());
        let number = u32::try_from(self.urls.len()).ok()?;
        self.numbers.insert(url, number);
        Some(number)
    }

    /// The address of link `number`; `None` for 0.
    pub(crate) fn url(&self, number: u32) -> Option<&str> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        self.urls.get(index).map(String::as_str)
    }

    /// Whether the table has grown enough to be begun again. Every number
    /// given out before then stops meaning anything.
    pub(crate) fn full(&self) -> bool {
        self.urls.len() >= KEPT
    }

    pub(crate) fn forget(&mut self) {
        self.urls.clear();
        self.numbers.clear();
    }
}

/// Writes the sequence that makes the text after it a link to `url`, or with
/// `None` ends the link.
pub(crate) fn sequence(url: Option<&str>, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b]8;;");
    if let Some(url) = url {
        out.extend_from_slice(url.as_bytes());
    }
    out.extend_from_slice(b"\x1b\\");
}

/// `file://HOST/PATH` for an absolute path, with `host` already encoded.
fn file_url(host: &str, path: &Path) -> Option<String> {
    let mut url = String::with_capacity(8 + host.len() + path.as_os_str().len());
    url.push_str("file://");
    url.push_str(host);
    push_path(path, &mut url)?;
    Some(url)
}

#[cfg(unix)]
fn push_path(path: &Path, url: &mut String) -> Option<()> {
    use std::os::unix::ffi::OsStrExt as _;
    if !path.is_absolute() {
        return None;
    }
    encode(path.as_os_str().as_bytes(), url);
    Some(())
}

/// `C:\Users\me\a b.txt` becomes `/C:/Users/me/a%20b.txt`, as Rex writes a Windows path.
#[cfg(windows)]
fn push_path(path: &Path, url: &mut String) -> Option<()> {
    use std::path::{Component, Prefix};
    let mut parts = path.components();
    let letter = match parts.next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return None,
        },
        _ => return None,
    };
    if !letter.is_ascii_alphabetic() || parts.next()? != Component::RootDir {
        return None;
    }
    url.push('/');
    url.push(char::from(letter.to_ascii_uppercase()));
    url.push(':');
    for part in parts {
        let Component::Normal(name) = part else { return None };
        url.push('/');
        encode(name.to_str()?.as_bytes(), url);
    }
    Some(())
}

/// Percent-encodes every byte but letters, digits, `-._~` and `/`.
fn encode(bytes: &[u8], out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
}

/// This computer's host name as the system gives it.
fn host_name() -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME").ok().map(String::into_bytes)
    }
    #[cfg(unix)]
    {
        let mut buffer = [0u8; 256];
        // SAFETY: The buffer is writable for the length given, and one byte is
        // kept back so that the name always ends in a NUL.
        let failed = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) } != 0;
        let len = buffer.iter().position(|&byte| byte == 0)?;
        (!failed).then(|| buffer[..len].to_vec())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const KEPT: usize = super::KEPT;

    fn link_to(path: &str) -> Option<String> {
        let mut links = Links::for_host(b"studio.local").unwrap();
        let number = links.number(Path::new(path))?;
        links.url(number).map(str::to_owned)
    }

    #[cfg(unix)]
    #[test]
    fn a_file_url_names_this_host_and_encodes_the_path() {
        assert_eq!(link_to("/Users/me/src/main.rs").unwrap(), "file://studio.local/Users/me/src/main.rs");
        assert_eq!(link_to("/w/a b#1?.txt").unwrap(), "file://studio.local/w/a%20b%231%3F.txt");
        assert_eq!(link_to("/w/100%.md").unwrap(), "file://studio.local/w/100%25.md");
        assert_eq!(link_to("/w/réd:2.rs").unwrap(), "file://studio.local/w/r%C3%A9d%3A2.rs");
        assert_eq!(link_to("relative/path.rs"), None, "only an absolute path is a link");
        assert_eq!(
            link_to("/w/;,=&+$!'()*@[]").unwrap(),
            "file://studio.local/w/%3B%2C%3D%26%2B%24%21%27%28%29%2A%40%5B%5D"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_cannot_end_the_link_or_send_a_control() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        let hostile: &[&[u8]] = &[
            b"/w/a\x1b\\b",
            b"/w/a\x07b",
            b"/w/a\x1b]8;;https://example.com\x1b\\",
            b"/w/\xc2\x9c\xc2\x9b[31m",
            b"/w/\x9c\x1b[2J\r\n\t\x7f",
            b"/w/\xff\xfe",
        ];
        let mut links = Links::for_host(b"evil\x1b]host\x07").unwrap();
        for name in hostile {
            let number = links.number(Path::new(OsStr::from_bytes(name))).unwrap();
            let url = links.url(number).unwrap();
            assert!(url.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-._~/%:".contains(&byte)), "{url:?}");
            let mut out = Vec::new();
            sequence(Some(url), &mut out);
            assert_eq!(out.iter().filter(|&&byte| byte == 0x1b).count(), 2, "{out:?}");
            assert!(out.ends_with(b"\x1b\\") && !out.contains(&0x07), "{out:?}");
        }
        assert!(links.url(1).unwrap().starts_with("file://evil%1B%5Dhost%07/w/"));
    }

    #[test]
    fn the_same_file_keeps_its_number() {
        let mut links = Links::for_host(b"studio").unwrap();
        let root = std::env::temp_dir();
        let a = links.number(&root.join("a.rs")).unwrap();
        let b = links.number(&root.join("b.rs")).unwrap();
        assert_ne!(a, b);
        assert_eq!(links.number(&root.join("a.rs")), Some(a));
        assert_eq!(links.url(0), None);
        links.forget();
        assert_eq!(links.url(a), None);
        assert!(Links::for_host(b"").is_none(), "no link without a host to name");
    }
}
