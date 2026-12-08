//! The coding agents a task can start, where each is installed, and how each takes its first prompt.
//!
//! A *harness* is a coding agent's own terminal program. Each is started the
//! way its documentation starts an interactive session with a first prompt.
//! Never use a print, headless or one-shot mode here: the person must find
//! the agent's full screen in the session and be able to answer it.

use std::cell::OnceCell;
use std::ffi::OsString;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(unix)]
use std::time::{Duration, Instant};

use crate::format;

/// How a harness is given the prompt of an interactive session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prompt {
    /// As one word after these, the last of which ends the harness's options.
    After(&'static [&'static str]),
    /// As the value of this option, joined to it with `=` so that it cannot be read as another option.
    Option(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Harness {
    /// The word `--agent` takes, which is also the program's name.
    pub id: &'static str,
    /// The name people know the agent by.
    pub name: &'static str,
    prompt: Prompt,
    /// A prompt the harness would not read as a message, though it is given as one word.
    misread: Misread,
}

/// A prompt a harness reads as something other than its first message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Misread {
    /// Every prompt is the message.
    Never,
    /// One bare word runs the harness's own command of that name, even after the end of its options.
    OneWord,
    /// A word that begins with `@` names a file to attach, even after the end of its options.
    LeadingAt,
}

/// Every harness a task can start, in the order they are offered.
pub(crate) const HARNESSES: [Harness; 7] = [
    // `claude -- doctor` runs Claude Code's `doctor`, checked with 2.1.311.
    Harness { id: "claude", name: "Claude Code", prompt: Prompt::After(&["--"]), misread: Misread::OneWord },
    Harness { id: "codex", name: "Codex", prompt: Prompt::After(&["--"]), misread: Misread::Never },
    // Without `launch`, a first word such as `models` is routed to that command.
    Harness { id: "omp", name: "oh-my-pi", prompt: Prompt::After(&["launch", "--"]), misread: Misread::Never },
    Harness { id: "opencode", name: "OpenCode", prompt: Prompt::Option("--prompt"), misread: Misread::Never },
    // Pi 1.8.0 reads a command such as `install` only as its first word, so `--` keeps the
    // prompt a message; every word after it that begins with `@` is a file to attach.
    Harness { id: "pi", name: "Pi", prompt: Prompt::After(&["--"]), misread: Misread::LeadingAt },
    // Gemini CLI 0.72.1: `--prompt-interactive` runs the prompt and stays interactive; `--prompt` exits.
    Harness {
        id: "gemini",
        name: "Gemini CLI",
        prompt: Prompt::Option("--prompt-interactive"),
        misread: Misread::Never,
    },
    // Copilot CLI 1.0.122: `--interactive` runs the prompt and stays interactive; `--prompt` exits.
    Harness {
        id: "copilot",
        name: "GitHub Copilot CLI",
        prompt: Prompt::Option("--interactive"),
        misread: Misread::Never,
    },
];

impl Harness {
    pub(crate) fn named(id: &str) -> Option<&'static Self> {
        HARNESSES.iter().find(|harness| harness.id == id)
    }

    /// The words after the program's name that open an interactive session,
    /// with `prompt` as its first message when there is one. The prompt is
    /// always a whole word of its own: no shell and no option parser reads it.
    pub(crate) fn arguments(&self, prompt: Option<&str>) -> Result<Vec<OsString>, String> {
        let Some(prompt) = prompt else { return Ok(Vec::new()) };
        let bare_word = prompt.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        match self.misread {
            Misread::OneWord if bare_word => {
                return Err(format!(
                    "{} would run the one-word prompt {prompt} as its own command; describe the task in a few words",
                    self.name
                ));
            }
            Misread::LeadingAt if prompt.starts_with('@') => {
                return Err(format!(
                    "{} would read a prompt that begins with @ as a file to attach; start it with a word, then name the file",
                    self.name
                ));
            }
            _ => {}
        }
        Ok(match self.prompt {
            Prompt::After(words) => words.iter().map(OsString::from).chain([OsString::from(prompt)]).collect(),
            Prompt::Option(option) => vec![OsString::from(format!("{option}={prompt}"))],
        })
    }
}

/// How long the login shell may take to say its search path.
#[cfg(unix)]
const SHELL_WAIT: Duration = Duration::from_secs(8);
/// A search path is a line of folders, never this long.
#[cfg(unix)]
const PATH_LIMIT: u64 = 1 << 16;

/// Where harnesses are looked for: this process's search path, then the one
/// the person's shell sets up. Rex starts actions with a short system path,
/// so a launch from the command palette finds an agent only on the second.
pub(crate) struct SearchPath {
    own: OsString,
    shell: OnceCell<Option<OsString>>,
}

impl SearchPath {
    pub(crate) fn new() -> Self {
        Self { own: std::env::var_os("PATH").unwrap_or_default(), shell: OnceCell::new() }
    }

    /// A search path for a test, which must not ask the shell of whoever runs it.
    #[cfg(test)]
    pub(crate) fn with(own: OsString, shell: Option<OsString>) -> Self {
        Self { own, shell: OnceCell::from(shell) }
    }

    /// The harness's program, by its fixed name in a folder named in full.
    /// The shell is asked at most once, and only when this process's own
    /// path does not have the program.
    pub(crate) fn find(&self, harness: &Harness) -> Option<PathBuf> {
        format::find(harness.id, &self.own)
            .or_else(|| format::find(harness.id, self.shell.get_or_init(shell_path).as_ref()?))
    }
}

/// The search path of the person's login shell with its interactive startup
/// files read, which is where installers of these agents add their folders.
/// The shell runs apart from this terminal, so it cannot take the terminal over.
#[cfg(unix)]
fn shell_path() -> Option<OsString> {
    path_from(&login_shell()?, SHELL_WAIT)
}

/// There is no login shell to ask on Windows, so only this process's own path is searched.
#[cfg(windows)]
fn shell_path() -> Option<OsString> {
    None
}

#[cfg(unix)]
fn path_from(shell: &Path, wait: Duration) -> Option<OsString> {
    use std::io::Read as _;
    use std::os::unix::ffi::OsStringExt as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};

    let mut command = Command::new(shell);
    command.args(["-lic", "/usr/bin/printenv PATH"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let leave_session = || {
        // SAFETY: setsid takes no arguments and touches no memory of this process.
        unsafe { libc::setsid() };
        Ok(())
    };
    // SAFETY: The closure runs in the child between fork and exec and calls
    // only setsid, which is async-signal-safe and allocates nothing.
    unsafe { command.pre_exec(leave_session) };
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = (&mut stdout).take(PATH_LIMIT).read_to_end(&mut said);
        said
    });
    let deadline = Instant::now() + wait;
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => break false,
        }
    };
    if !ended {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    // A startup file may print before the path does. The path is the last line.
    let said = reader.join().ok()?;
    let line = said.split(|&b| b == b'\n').rev().find(|line| !line.is_empty())?;
    Some(OsString::from_vec(line.to_vec()))
}

/// The shell named by `SHELL`, or else the one the account was given.
#[cfg(unix)]
fn login_shell() -> Option<PathBuf> {
    let named = std::env::var_os("SHELL").map(PathBuf::from).filter(|shell| shell.is_absolute());
    named.or_else(account_shell).filter(|shell| shell.is_file())
}

#[cfg(unix)]
fn account_shell() -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStringExt as _;

    let mut buffer = vec![0; 4096];
    // SAFETY: A zeroed passwd is a valid value for getpwuid_r to fill in.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // SAFETY: geteuid has no preconditions.
    let user = unsafe { libc::geteuid() };
    // SAFETY: The entry, the buffer and the result pointer are live for the
    // call, and the length given is the buffer's own.
    let status = unsafe { libc::getpwuid_r(user, &raw mut entry, buffer.as_mut_ptr(), buffer.len(), &raw mut found) };
    if status != 0 || found.is_null() || entry.pw_shell.is_null() {
        return None;
    }
    // SAFETY: On success pw_shell points at a terminated string inside `buffer`, which is still live.
    let shell = unsafe { CStr::from_ptr(entry.pw_shell) };
    let shell = PathBuf::from(OsString::from_vec(shell.to_bytes().to_vec()));
    shell.is_absolute().then_some(shell)
}

/// The programs found, for the harnesses a picker may offer.
pub(crate) fn installed(path: &SearchPath) -> Vec<&'static Harness> {
    HARNESSES.iter().filter(|harness| path.find(harness).is_some()).collect()
}

/// The words `--agent` takes, for a message that lists them.
pub(crate) fn ids() -> String {
    HARNESSES.map(|harness| harness.id).join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(id: &str, prompt: Option<&str>) -> Vec<String> {
        let args = Harness::named(id).unwrap().arguments(prompt).unwrap();
        args.into_iter().map(|word| word.into_string().unwrap()).collect()
    }

    #[test]
    fn each_harness_gets_its_documented_interactive_invocation_with_the_prompt_as_one_word() {
        let prompt = "--print $(touch x); `id` 'q' \"q\"\nsecond line";
        assert_eq!(words("claude", Some(prompt)), ["--", prompt]);
        assert_eq!(words("codex", Some(prompt)), ["--", prompt]);
        assert_eq!(words("omp", Some(prompt)), ["launch", "--", prompt]);
        assert_eq!(words("opencode", Some(prompt)), [format!("--prompt={prompt}")]);
        assert_eq!(words("pi", Some(prompt)), ["--", prompt]);
        assert_eq!(words("gemini", Some(prompt)), [format!("--prompt-interactive={prompt}")]);
        assert_eq!(words("copilot", Some(prompt)), [format!("--interactive={prompt}")]);
        for harness in &HARNESSES {
            assert!(words(harness.id, None).is_empty(), "{} opens idle without a prompt", harness.id);
            let args = words(harness.id, Some("fix it"));
            let one_shot = ["-p", "--print", "--prompt", "exec", "run", "--mode", "--bg"];
            assert!(!args.iter().any(|word| one_shot.contains(&word.as_str())), "{args:?}");
            // Only OpenCode's --prompt is interactive; Gemini CLI's and Copilot CLI's exit after one reply.
            assert!(harness.id == "opencode" || !args.iter().any(|word| word.starts_with("--prompt=")), "{args:?}");
        }
    }

    #[test]
    fn a_prompt_a_harness_would_run_as_its_own_command_is_refused_and_never_changed() {
        let claude = Harness::named("claude").unwrap();
        for word in ["doctor", "update", "auto-mode"] {
            let why = claude.arguments(Some(word)).unwrap_err();
            assert!(why.contains("Claude Code") && why.contains(word), "{why}");
        }
        assert_eq!(words("claude", Some("run doctor")), ["--", "run doctor"]);
        assert_eq!(words("codex", Some("doctor")), ["--", "doctor"]);
        assert_eq!(words("omp", Some("models")), ["launch", "--", "models"]);
        assert_eq!(words("pi", Some("install")), ["--", "install"]);
        assert_eq!(words("gemini", Some("mcp")), ["--prompt-interactive=mcp"]);
        assert_eq!(words("copilot", Some("update")), ["--interactive=update"]);

        // Pi attaches a word that begins with @ as a file, so such a prompt is refused rather than reworded.
        let pi = Harness::named("pi").unwrap();
        let why = pi.arguments(Some("@README.md summarize this")).unwrap_err();
        assert!(why.contains("Pi") && why.contains('@'), "{why}");
        assert_eq!(words("pi", Some("summarize @README.md")), ["--", "summarize @README.md"]);
        for other in ["claude", "codex", "omp", "opencode", "gemini", "copilot"] {
            assert!(Harness::named(other).unwrap().arguments(Some("@README.md fix it")).is_ok(), "{other}");
        }
    }

    #[test]
    fn only_the_seven_local_harnesses_are_known() {
        assert_eq!(ids(), "claude, codex, omp, opencode, pi, gemini, copilot");
        // Crush has no interactive start with a first message: `crush run` exits and its `--prompt` is a system prompt.
        for other in ["openrouter", "crush", "gh", "Claude", "", "claude "] {
            assert!(Harness::named(other).is_none(), "{other:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_harness_is_found_only_by_its_own_name_in_a_folder_named_in_full() {
        let f = crate::fixture::Fixture::folder();
        let bin = f.root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        format::tests::stand_in(&bin, "codex", "exit 0");
        let path = |own: OsString| SearchPath::with(own, None);
        let found = installed(&path(bin.clone().into_os_string()));
        assert_eq!(found.iter().map(|harness| harness.id).collect::<Vec<_>>(), ["codex"]);
        assert_eq!(path(bin.clone().into_os_string()).find(found[0]), Some(bin.join("codex")));
        // A folder named from wherever the command runs is never searched.
        assert!(installed(&path("bin:.".into())).is_empty());

        // What this process cannot find, the shell's path may still have.
        let shell = SearchPath::with(OsString::new(), Some(bin.clone().into_os_string()));
        assert_eq!(shell.find(Harness::named("codex").unwrap()), Some(bin.join("codex")));
        assert_eq!(shell.find(Harness::named("claude").unwrap()), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_shells_search_path_is_its_last_line_and_a_shell_that_stalls_is_given_up_on() {
        let f = crate::fixture::Fixture::folder();
        // A stand-in that shows how it was asked, after a startup file's greeting.
        format::tests::stand_in(&f.root, "noisy", "echo 'welcome back'\necho \"/asked:$1:$2\"\n");
        let said = path_from(&f.root.join("noisy"), Duration::from_secs(30)).unwrap();
        assert_eq!(said, "/asked:-lic:/usr/bin/printenv PATH");
        format::tests::stand_in(&f.root, "stalls", "exec sleep 60\n");
        assert_eq!(path_from(&f.root.join("stalls"), Duration::from_millis(200)), None);
        format::tests::stand_in(&f.root, "fails", "echo /bin\nexit 1\n");
        assert_eq!(path_from(&f.root.join("fails"), Duration::from_secs(30)), None);
    }
}
