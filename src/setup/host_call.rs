//! Internal entry point for Milo's Rex actions in a session on another host.
//!
//! Rex for Mac runs an action on the computer in front, from that computer's
//! Rex file, even when the action's session is on another host. With
//! `rex.exec.session` the action runs this command on the session's host
//! instead, in a hidden terminal there, and reads back what the terminal
//! shows. A terminal turns tabs into spaces, trims the ends of lines and mixes
//! standard error into standard output, so the answer is a single line with
//! everything that is not a plain word written as hex.
//!
//! `host-call VERSION` answers `milo-host ready PATH`, where PATH is this
//! Milo's own executable, the one this host's panes are to run.
//! `host-call VERSION HELPER [ARG]...` runs one of the internal helpers of
//! the Rex actions, or `task new`, with standard input taken from
//! `MILO_HOST_INPUT`, and answers `milo-host done CODE STDOUT STDERR`. Either
//! answers `milo-host version VERSION` instead, and changes nothing, when the
//! action's Milo is another version: the helpers are internal and change
//! between releases.

use std::env;
use std::ffi::OsString;
use std::io::Write as _;
use std::process::{Command, Stdio};

/// Standard input for the helper, which a command run through Rex cannot be given directly.
const INPUT: &str = "MILO_HOST_INPUT";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The internal helpers that `actions.lua` runs, each with arguments of its own.
const HELPERS: [&str; 5] = ["layout-profile", "output-files", "tab-title", "task-options", "worktree-options"];

pub fn host_call(args: &[OsString]) -> i32 {
    let Some((expected, rest)) = args.split_first() else {
        eprintln!("Invalid host-call arguments.");
        return 1;
    };
    if expected != VERSION {
        println!("milo-host version {VERSION}");
        return 1;
    }
    let answer = match rest {
        [] => super::rex_files::executable()
            .map(|path| format!("milo-host ready {}", hex(path.as_os_str().as_encoded_bytes()))),
        _ if allowed(rest) => run(rest),
        _ => Err("Invalid host-call arguments."),
    };
    match answer {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

/// One of the internal helpers, or `task new`: never a pane, a server or anything else.
fn allowed(words: &[OsString]) -> bool {
    match words {
        [helper, ..] if HELPERS.iter().any(|name| helper == name) => true,
        [task, new, ..] => task == "task" && new == "new",
        _ => false,
    }
}

fn run(words: &[OsString]) -> Result<String, &'static str> {
    const FAILED: &str = "Milo could not run its helper on this host.";
    let input = env::var_os(INPUT);
    let mut child = Command::new(env::current_exe().map_err(|_| FAILED)?)
        .args(words)
        .env_remove(INPUT)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| FAILED)?;
    // A helper may stop reading before the end, so write from a thread of its own.
    let writer = child.stdin.take().zip(input).map(|(mut stdin, input)| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_encoded_bytes());
        })
    });
    let output = child.wait_with_output().map_err(|_| FAILED)?;
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    let code = output.status.code().unwrap_or(-1);
    Ok(format!("milo-host done {code} {} {}", hex(&output.stdout), hex(&output.stderr)))
}

/// Lowercase hex, or `-` for nothing, so that no field is ever empty.
fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".into();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_actions_helpers_and_task_new_are_run() {
        let words = |text: &str| text.split(' ').map(OsString::from).collect::<Vec<_>>();
        for good in [
            "layout-profile read /x",
            "output-files list /x",
            "tab-title name /x",
            "task-options /x",
            "worktree-options /x",
            "task new --project /x --agent claude",
        ] {
            assert!(allowed(&words(good)), "{good}");
        }
        for bad in ["outline", "task", "task list", "setup --repair", "web", "listen", "host-call 1", "ssh-helper x"] {
            assert!(!allowed(&words(bad)), "{bad}");
        }
    }

    #[test]
    fn every_field_is_a_plain_word() {
        assert_eq!(hex(b""), "-");
        assert_eq!(hex(b"a\tb\n"), "6109620a");
    }
}
