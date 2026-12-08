//! Tells Rex how to start a sidebar pane again after the Rex server restarts.
//!
//! This uses the [Program Resume Protocol (OSC 7577)][spec]. A terminal that
//! supports it gives the first program in each pane a random `OSC7577_TOKEN`.
//! The pane reports its own command, its process ID, the time and a hash of
//! the report with the token appended. Rex trusts a report only when one of the
//! user's resume rules names the command. Without a rule the report is kept
//! but never acted on, so sending it changes nothing until the user opts in.
//!
//! A pane reports the command it was started with, so the path Rex runs is
//! the stable launcher Milo saved in its Rex files, not the file that launcher
//! points to today. Rex drops the record a few seconds after the pane's process
//! exits, so quitting a pane needs no second report.
//!
//! [spec]: https://www.superlogical.com/rex/docs/build/program-resume.md

use std::ffi::OsStr;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const TOKEN: &str = "OSC7577_TOKEN";

/// Reports a sidebar pane started as `milo ROLE --shell SHELL` to the Rex
/// terminal it runs in. Does nothing outside Rex, without a token, in the
/// shell block itself, or when the command cannot be reported faithfully.
/// Call it from `main`'s thread before the pane starts: it removes the token
/// from the environment.
pub(crate) fn report(role: &str, shell: &OsStr) {
    // Unit tests open these panes too, from a test binary nobody should resume.
    if cfg!(test) {
        return;
    }
    let Some(token) = std::env::var_os(TOKEN) else { return };
    // Git, curl and anything else this pane starts must not be able to sign a
    // report for it, so the token stays only in memory from here on.
    // SAFETY: `main` calls this before the pane starts any other thread.
    unsafe { std::env::remove_var(TOKEN) };
    let Ok(token) = token.into_string() else { return };
    // A command typed in a shell names that shell; a sidebar pane is a block of its own.
    if std::env::var_os("REX_BLOCK").is_some_and(|block| block == shell) {
        return;
    }
    let Some(program) = std::env::args_os().next() else { return };
    let cwd = std::env::current_dir().ok();
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
    let Some(sequence) = sequence(&token, std::process::id(), time, &program, role, shell, cwd.as_deref()) else {
        return;
    };
    crate::term::rex_record(&sequence);
}

/// The whole escape sequence, or `None` when any part breaks the protocol's rules.
fn sequence(
    token: &str,
    pid: u32,
    time: u64,
    program: &OsStr,
    role: &str,
    shell: &OsStr,
    cwd: Option<&Path>,
) -> Option<Vec<u8>> {
    let token_fits = (22..=64).contains(&token.len())
        && token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    if !token_fits || pid == 0 || time == 0 {
        return None;
    }
    // A bare name is looked up on PATH when Rex resumes the pane; a relative
    // path would be resolved against whatever folder Rex starts it in.
    let program = program
        .to_str()
        .filter(|program| Path::new(program).is_absolute() || (!program.contains('/') && !program.starts_with('-')))?;
    let shell = shell.to_str()?;
    let mut body = format!("pid={pid}:time={time}:argv=").into_bytes();
    for (i, argument) in [program, role, "--shell", shell].into_iter().enumerate() {
        if argument.is_empty() || argument.chars().any(char::is_control) {
            return None;
        }
        if i > 0 {
            body.push(b',');
        }
        crate::picture::append_base64(argument.as_bytes(), &mut body);
    }
    // Rex starts the pane in its saved folder when the report leaves this out.
    if let Some(cwd) = cwd.and_then(Path::to_str).filter(|cwd| cwd.starts_with('/'))
        && !cwd.chars().any(char::is_control)
    {
        body.extend_from_slice(b":cwd=");
        crate::picture::append_base64(cwd.as_bytes(), &mut body);
    }
    let mut hashed = body.clone();
    hashed.push(b':');
    hashed.extend_from_slice(token.as_bytes());
    let mut out = b"\x1b]7577;".to_vec();
    out.extend_from_slice(&body);
    out.extend_from_slice(b":mac=");
    for byte in sha256(&hashed) {
        out.extend_from_slice(format!("{byte:02x}").as_bytes());
    }
    out.extend_from_slice(b"\x1b\\");
    Some(out)
}

/// SHA-256 (FIPS 180-4). The protocol's `mac` is a plain hash, not an HMAC.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(choice).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            [h, g, f, e, d, c, b, a] = [g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2)];
        }
        for (word, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *word = word.wrapping_add(add);
        }
    }
    let mut out = [0u8; 32];
    for (bytes, word) in out.chunks_exact_mut(4).zip(state) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(data: &[u8]) -> String {
        sha256(data).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn sha256_matches_the_standard_vectors() {
        assert_eq!(hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
        assert_eq!(hex(&[b'a'; 1000]), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    const TOKEN: &str = "dummy-token-replace-me";

    fn report(program: &str, cwd: Option<&str>) -> Option<String> {
        let shell = OsStr::new("block:01a25497-374f-7841-9c92-7b74d85d9703");
        sequence(TOKEN, 74877, 1795543200, OsStr::new(program), "outline", shell, cwd.map(Path::new))
            .map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn a_report_names_the_pane_and_proves_the_token() {
        let sequence = report("/opt/homebrew/opt/milo/bin/milo", Some("/Users/me/code/milo")).unwrap();
        let body = sequence.strip_prefix("\x1b]7577;").unwrap().strip_suffix("\x1b\\").unwrap();
        let (signed, mac) = body.rsplit_once(":mac=").unwrap();
        assert_eq!(
            signed,
            "pid=74877:time=1795543200:argv=L29wdC9ob21lYnJldy9vcHQvbWlsby9iaW4vbWlsbw==,b3V0bGluZQ==,LS1zaGVsbA==,\
             YmxvY2s6MDFhMjU0OTctMzc0Zi03ODQxLTljOTItN2I3NGQ4NWQ5NzAz:cwd=L1VzZXJzL21lL2NvZGUvbWlsbw=="
        );
        assert_eq!(mac, hex(format!("{signed}:{TOKEN}").as_bytes()));
    }

    #[test]
    fn a_bare_name_is_reported_and_a_relative_path_is_not() {
        assert!(report("milo", None).unwrap().contains(":argv=bWlsbw==,"));
        assert_eq!(report("./milo", None), None);
        assert_eq!(report("bin/milo", None), None);
        assert_eq!(report("-milo", None), None);
    }

    #[test]
    fn an_unusable_folder_is_left_out_and_rex_keeps_the_saved_one() {
        assert!(!report("milo", Some("relative")).unwrap().contains(":cwd="));
        assert!(!report("milo", Some("/tmp/a\nb")).unwrap().contains(":cwd="));
    }

    #[test]
    fn nothing_is_reported_for_a_token_or_argument_rex_would_refuse() {
        let shell = OsStr::new("block:1");
        let made = |token: &str, program: &str| sequence(token, 1, 1, OsStr::new(program), "usage", shell, None);
        assert!(made(TOKEN, "/usr/local/bin/milo").is_some());
        assert!(made("too-short", "milo").is_none());
        assert!(made(&"x".repeat(65), "milo").is_none());
        assert!(made("token-with-a-colon:aaaaaaaaaaaaaaa", "milo").is_none());
        assert!(made(TOKEN, "/opt/mi\u{1b}lo").is_none());
        assert!(sequence(TOKEN, 0, 1, OsStr::new("milo"), "usage", shell, None).is_none());
    }
}
