//! Parses the command line and dispatches commands.

// Features not yet ported to Windows stay compiled there but cannot be reached, so their
// helpers count as unused. Unix builds still report dead code as usual.
#![cfg_attr(windows, allow(dead_code))]

mod actions;
mod alerts;
mod compare;
mod diff;
#[cfg(test)]
mod fixture;
mod format;
mod fs_ops;
mod git;
mod handoff;
mod help;
mod history;
mod home;
mod host;
mod icons;
mod interrupt;
mod json;
mod keys;
mod manual_check;
mod menubar;
mod native;
mod outline;
mod output;
mod pane;
mod paths;
mod picture;
mod plan_review;
mod preferences;
mod presence;
mod preview;
mod read;
mod reader;
mod review;
mod rex;
mod screen;
mod setup;
mod ssh;
mod syntax;
mod sys;
mod task;
mod telemetry;
mod term;
mod titles;
mod tree;
mod ui;
mod uninstall;
mod usage;
mod walk;
mod watch;
mod web;
mod when;
mod width;
mod workflow;
mod worktree_review;

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::Path;
use std::process::exit;

use git::{CommitId, Repo};
use history::History;
use outline::Outline;
use pane::{Open, Pane, Start};
use reader::{Reader, Spot, Tabs};
use ssh::helper::Role;

const USAGE: &str = "\
milo — file, history, usage, and reader panes for your terminal

Usage: milo
       milo outline [PATH]
       milo worktrees
       milo history [PATH]
       milo usage [--menu-stream]
       milo menubar install | uninstall
       milo menubar indicator quota | cpu | memory
       milo menubar attention [off | menu | dot | states LIST]
       milo setup
       milo web [--port PORT] [--no-open]
       milo web --host HOST [--project DIR] [--port PORT] [--no-open]
       milo settings export GROUPS | import FILE [--apply] | undo
       milo doctor
       milo setup --repair | --remove
       milo presence [status] | enable | disable
       milo presence details DETAILS | application ID
       milo view FILE [--edit | [--commit ID] [--line LINE[:COLUMN]]]
       milo review PATCH [--from NAME] [--float]
       milo plan-review FILE
       milo compare BASE [TIP] [--print | --first FILE | --open FILE]
       milo compare --between OLD NEW [--print | --first FILE | --open FILE]
       milo tabs [--last]
       milo manual-check [define | record | clear]
       milo task new --agent AGENT --branch NAME [--base REF] [--prompt TEXT]
       milo task new --agent AGENT --worktree DIR [--prompt TEXT]
       milo PATH
       milo [setup] --skip-onboarding
       milo listen [--stop]
       milo alerts [--help]
       milo claude-status
       milo --help [COMMAND] | --version

Outside Rex, bare milo opens Home: Outline and Git history for the current
  folder, plus Usage and Terminal settings. Move with ↑/↓, open with Enter,
  and use q to go back. Open browser settings launches your browser
  and prints its link; a Snap or Flatpak browser is sent a one-time link
  instead. If a browser reports File not found, paste the printed link
  into it.
milo PATH opens the outline at PATH.
milo COMMAND --help, or milo --help COMMAND, explains one command briefly.
On first launch, milo setup shows a short welcome guide. In Rex, bare milo
  shares that guide before opening Home.
--skip-onboarding marks the guide skipped and exits without opening a terminal
  or changing settings.
milo setup opens Terminal settings, where you can enable Claude Code usage
  limits or, in Rex, save a Rex layout.
milo web opens local Settings in your browser. Use --no-open to print the link
  without opening it.
milo web --host HOST opens the Settings of another Rex host here, through a Rex
  forward that ends with it.
milo doctor explains local preferences, integration health and usage sources.
milo alerts mirrors Rex alerts to a Telegram chat, Discord channel or ntfy topic
  you choose. It is off until you turn it on.
milo presence shows or changes the optional Discord Rich Presence, which is off
  until you turn it on.
milo settings copies chosen pane settings to another host as a file, shows what
  an import would change, and undoes it.
milo task new starts Claude Code, Codex, oh-my-pi or OpenCode on a task, in a
  Git worktree and a background Rex session of its own. See milo task --help.
milo ssh HOST logs in to HOST and lets this tab's Outline and History follow the
  shell there until you log out. See milo ssh --help.
milo listen and milo claude-status are used by Rex and Claude Code.
To open a directory named like a command, use a path such as ./history.
In a git repository the outline shows the whole project and history shows
its recent commits. Both stay up to date on their own. Elsewhere the outline
is a plain file tree. Short git outlines show a strip of changed files;
wider trees show line counts and what happened to each file.

Outline (tree):
  ↑↓ or k j     move
  Enter         toggle a folder or open a file
  /             find a file by its name or path
  Ctrl-A        actions for the selected path (also in Find)
  Ctrl-O/R      open in the default Mac app / reveal in Finder (also in Find)
  Space         toggle a folder
  ← or h        close an open folder or go to the parent
  → or l        open a closed folder
  { }           previous/next visible folder
  K J           previous/next item in the same folder
  p             go to the parent folder
  e             open every folder or restore earlier choices
  n N           next/previous changed file
  c             switch between all files and changed files only
  r             reload
  q             quit

In the strip, use ← → or h l to move between columns. In the tree, click a
folder to toggle it, click a file to select it, or double-click to open it.
Files open in a floating reader inside Rex and in the same pane elsewhere.

History:
  ↑↓ or k j     move
  Enter         show or hide files, show all, or read a file
  ← or h        go to the commit from its files, or close an open commit
  r             reload
  q             quit

Click a commit to show or hide its files, or click a file to select it.
Double-click a file to read it.

Reader (also opened by milo view):
  ↑↓ or k j     scroll by a line
  ←→ or h l     scroll sideways
  Space / b     page down/up
  g G           top/bottom
  n N           next/previous block of changed lines
  c             show only the changed lines, or the full file
  Tab Enter     choose the next run of hidden lines, show it
  m             rendered Markdown / source and changes
  Space, ←→     in an MP4: play/pause, seek back/forward five seconds
  e             edit a working text file
  Ctrl-A        file actions while reading a working file
  Ctrl-O/R      open the working file in its default Mac app / reveal in Finder
  q or Esc      close

Editing in the reader (also opened by milo view FILE --edit):
  Ctrl-S        save
  Ctrl-Z Ctrl-Y undo, redo
  Ctrl-F        format with an installed formatter; undo takes it back
  Esc           stop editing; asks first if there are unsaved changes
  Ctrl-G        help

Tabs in the reader, once the outline or history in Rex has opened a second file:
  Ctrl-N Ctrl-P next/previous tab
  Ctrl-W        close this tab; asks first if it has unsaved changes

Ctrl-C quits; while a file is being edited it stops editing, and asks first
if there are unsaved edits, in any tab. Press ? for help
when the pane has room. The outline, history and reader support the mouse
wheel, Page Up/Down and Home/End.

Changed files are those waiting to be committed or pushed. Yellow is edited,
green new, red removed, cyan moved, and magenta in conflict. Uncommitted
names are bold; unpushed names are regular. In history, bold dots still
need pushing, faint dots are pushed, and a hollow dot is uncommitted work.
The reader colours supported code and marks added and removed lines. It
shows a picture as a picture where the terminal can draw one.
Use milo view FILE --commit ID to see the file as of that commit, not as
it is now. ID is a full or abbreviated Git commit ID in hex. Add
--line LINE to mark a source line in the working file or the chosen commit.
milo review PATCH reads a unified diff that a coding agent wrote of its own
edits, and shows each file as it is now with only those edits marked. [ and ]
move between the patch's files and r reads them again. Milo checks that a
file still holds the patch's lines, not who wrote them, and shows no diff
for a file that no longer does. --from NAME says whose patch it is; --float
opens the review in a floating Rex pane from a program with no terminal.
milo compare BASE reviews this branch against BASE: the files changed from
their merge base to the tip, read at those commits, with uncommitted work
listed apart and never compared. TIP defaults to the checkout's HEAD. Enter
reads a file from its first change; [ and ] move between files. --print lists
the comparison and --first FILE says where that file's first change is.
milo compare --between OLD NEW compares the two named commits directly.
milo tabs lists the tabs the reader last had open in this worktree and the
sets you saved under a name, previews one and reopens the tabs you choose.
--last starts at the last tabs. In a reader, Ctrl-T shows the same lists.
i writes a note on its lines and p lists the notes to copy; Milo copies
them to the terminal's clipboard and sends them to no one.
The reader only reads until you press e. Edits are a draft until saved, and
a save never replaces a file that changed on disk without asking. Files at
a commit, links, pictures and files that are not UTF-8 text stay read-only.

Choose icons in setup, or override them for one launch with MILO_ICONS=plain
or MILO_ICONS=off.

https://usemilo.net
";

fn command_help(name: &str) -> Option<&'static str> {
    Some(match name {
        "outline" => "Usage: milo outline [PATH]\n\nBrowse files and changes. PATH defaults to the current directory.",
        "worktrees" => {
            "Usage: milo worktrees\n\nPick a local checkout by branch and path. Enter shows its staged, unstaged and untracked changes; Enter again reads a snapshot of one change. Esc goes back, r refreshes the list, and ? shows keys. Locked, missing and detached worktrees cannot be opened. No shell or Rex needed; nothing is checked out or written."
        }
        "history" => "Usage: milo history [PATH]\n\nBrowse recent commits. PATH defaults to the current directory.",
        "usage" => {
            "Usage: milo usage [--menu-stream]\n\nSee Codex and Claude Code limits and OpenCode activity.\n--menu-stream prints one JSON snapshot per line using global preferences. It refreshes about every 30 seconds or on a newline from stdin, and exits at EOF."
        }
        "menubar" => {
            "Usage: milo menubar install | uninstall\n       milo menubar indicator quota | cpu | memory\n       milo menubar attention [off | menu | dot | states LIST]\n\nInstall and open the optional macOS usage app, or remove it without changing Milo settings.\nThe indicator command saves what the menu bar shows without opening the app.\n\nattention saves whether the menu lists Rex panes whose program waits for you, failed or finished: off (the default), menu, or dot for a dot in the menu bar as well. states takes the ones to list, from waiting, errors and done, separated by commas. Without a word it prints the choice. While off, Milo does not watch Rex for it."
        }
        "view" => {
            "Usage: milo view FILE [--edit | [--commit ID] [--line LINE[:COLUMN]]]\n\nRead a file now or as it was at a Git commit. --edit starts editing a working text file; in the reader, e does the same. --line opens the working file or read-only snapshot at that source line, counted from one, with its number marked."
        }
        "review" => {
            "Usage: milo review PATCH [--from NAME] [--float]\n\nRead the edits in PATCH, a unified diff that a coding agent wrote of its own edits. Each file is shown as it is now with only those edits marked; other uncommitted work reads as unchanged. Milo checks that the file still holds the patch's lines, not who wrote them. A file that no longer holds them shows no diff.\n--from NAME shows whose patch it is said to be.\n--float opens the review in a floating Rex pane and prints what it shows, for a program with no terminal of its own."
        }
        "plan-review" => plan_review::USAGE,
        "compare" => COMPARE_HELP,
        "manual-check" => manual_check::HELP,
        "tabs" => {
            "Usage: milo tabs [--last]\n\nReopen reader tabs in this worktree: the tabs the reader last had open, or a set saved under a name. A list is previewed first, with each working file and each file at a commit named as such, and only the tabs you select are reopened. A missing file or a commit the repository no longer has is marked and stays closed. --last starts at the preview of the last tabs.\nIn a reader, Ctrl-T shows the same lists over the open tabs, and saves, renames, replaces or deletes a named set."
        }
        "setup" => {
            "Usage: milo setup\n       milo setup --skip-onboarding | --repair | --remove\n\nOpen Settings, skip the welcome guide without a terminal, or maintain managed integrations."
        }
        "web" => {
            "Usage: milo web [--port PORT] [--no-open]\n       milo web --host HOST [--project DIR] [--port PORT] [--no-open]\n\nEdit local settings in your browser. The default port is 6110; use --port 0 for a free port. --no-open prints the private link without launching a browser.\n\n--host opens the settings of another Rex host on this computer. HOST is a label from `rex hosts` or a server address, as for `rex -S`. Milo starts its editor on that host, carries it here with `rex forward` on 127.0.0.1 only, and closes both when you choose Done or press Ctrl-C. --project names a folder on the host, to edit that worktree's settings. The host needs this version of milo on the search path of its login shell."
        }
        "doctor" => {
            "Usage: milo doctor\n\nShow effective preferences, integration health and local usage sources without changing anything."
        }
        "presence" => presence::HELP,
        "settings" => setup::transfer::HELP,
        "task" => task::HELP,
        "ssh" => ssh::HELP,
        "listen" => {
            "Usage: milo listen [--stop]\n\nStart or stop the Rex listener that remembers sidebar sizes, arranges new tabs and titles tabs."
        }
        "alerts" => alerts::HELP,
        "claude-status" => "Usage: milo claude-status\n\nRead usage from Claude Code's status line input.",
        _ => return None,
    })
}

const COMPARE_HELP: &str = "Usage: milo compare BASE [TIP] [--print | --first FILE | --open FILE]
       milo compare --between OLD NEW [--print | --first FILE | --open FILE]

Review a branch against BASE without fetching, checking out or writing to the checkout. BASE and TIP name a local branch, tag, remote branch or commit; TIP defaults to HEAD. Milo resolves both once and shows what changed from their merge base to the tip, read from those commits. Uncommitted work in this checkout is listed apart and is never part of the comparison. Press r in the file list to resolve the names again.
Use --between OLD NEW to see the net difference between two exact local commits, without using their merge base. Both names are required. This mode ignores Git replacement refs and has no review marks or notes.
Either mode refuses missing or ambiguous names. Branch review also refuses two commits with no merge base or more than one.
Enter reads a file from its first change; [ and ] move between files.
In branch review, m marks a file reviewed, n opens the next unread or changed-again file, and C asks to clear the marks. Marks stay in Milo's local state for this worktree and the resolved base and tip identities. A mark only applies to the same paths, blobs and modes.
--print lists the pinned commits in full and each changed file.
--first FILE says where FILE first changed: a line at the new endpoint, a line at the old endpoint where lines were only removed, or why there is no line.
--open FILE starts reading FILE from its first change.";

/// Every word `command_help` knows, in the order `--help` lists them.
const COMMANDS: [&str; 21] = [
    "outline", "worktrees", "history", "usage", "menubar", "setup", "web", "settings", "doctor", "presence", "view",
    "review", "plan-review", "compare", "tabs", "manual-check", "task", "ssh", "listen", "alerts", "claude-status",
];
const OPTIONS: [&str; 3] = ["--help", "--version", "--skip-onboarding"];

/// How many slips turn `typed` into `word`: a letter added, dropped,
/// changed, or swapped with the one beside it.
fn slips(typed: &str, word: &str) -> usize {
    let (typed, word): (Vec<char>, Vec<char>) = (typed.chars().collect(), word.chars().collect());
    // Three rows of the usual table: the one being filled and the two above it.
    let (mut before, mut above) = (vec![0; word.len() + 1], (0..=word.len()).collect::<Vec<_>>());
    let mut row = before.clone();
    for i in 1..=typed.len() {
        row[0] = i;
        for j in 1..=word.len() {
            let same = typed[i - 1] == word[j - 1];
            row[j] = (above[j] + 1).min(row[j - 1] + 1).min(above[j - 1] + usize::from(!same));
            if i > 1 && j > 1 && typed[i - 1] == word[j - 2] && typed[i - 2] == word[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        std::mem::swap(&mut before, &mut above);
        std::mem::swap(&mut above, &mut row);
    }
    above[word.len()]
}

/// The one word of `known` that `typed` is a slip or two from, if exactly
/// one is nearest. A word of four letters or fewer is allowed one slip.
fn meant<'a>(typed: &str, known: &[&'a str]) -> Option<&'a str> {
    let allowed = if typed.chars().count() <= 4 { 1 } else { 2 };
    let mut near = known.iter().map(|word| (slips(typed, word), *word)).filter(|(slips, _)| *slips <= allowed);
    let best = near.clone().map(|(slips, _)| slips).min()?;
    let word = near.find(|(slips, _)| *slips == best)?.1;
    near.all(|(slips, _)| slips != best).then_some(word)
}

const SEE_COMMANDS: &str = "see milo --help for commands";

/// Where to go from a word that reads as a command and is not one, or
/// nothing for a word that does not.
fn instead_of(word: &OsStr) -> Option<String> {
    match word.to_str()? {
        "help" => Some("for the guide: milo --help".to_string()),
        "version" => Some("for the version: milo --version".to_string()),
        typed => {
            meant(typed, &COMMANDS).map(|command| format!("did you mean milo {command}? Otherwise {SEE_COMMANDS}"))
        }
    }
}

/// The guide to name in an error about `name`: the command's own short one where it has one.
fn guide(name: Option<&str>) -> String {
    match name.filter(|name| command_help(name).is_some()) {
        Some(command) => format!("milo {command} --help"),
        None => "milo --help".to_string(),
    }
}

/// Ends the program with a message. A path in it may hold anything, so
/// control characters are left out.
fn fail(message: &str) -> ! {
    let safe: String = message.chars().filter(|c| !c.is_control()).collect();
    eprintln!("milo: {safe}");
    exit(1);
}

fn project_path(path: Option<&OsStr>) -> &Path {
    path.map_or(Path::new("."), Path::new)
}

fn file_dir(path: &Path) -> &Path {
    path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

fn open_repo(path: Option<&OsStr>) -> Result<Repo, String> {
    let dir = project_path(path);
    Repo::open_to_read(dir).ok_or_else(|| {
        if dir.is_file() {
            format!("{0} is a file; to read it: milo view {0}", dir.display())
        } else {
            format!("{} is not a directory", dir.display())
        }
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Command<'a> {
    Outline(Option<&'a OsStr>),
    Worktrees,
    History(Option<&'a OsStr>),
    ShellOutline(&'a OsStr),
    ShellHistory(&'a OsStr),
    ShellUsage(&'a OsStr),
    Ssh(ssh::Request<'a>),
    SshHelper(ssh::helper::Request<'a>),
    PeekOutline { origin: &'a OsStr, shell: Option<&'a OsStr> },
    View { file: &'a OsStr, commit: Option<CommitId<'a>>, spot: Option<Spot> },
    Review { patch: &'a OsStr, from: Option<&'a str>, float: bool },
    PlanReview(&'a OsStr),
    Compare { base: &'a str, tip: &'a str, mode: compare::Mode, then: CompareThen<'a> },
    Edit(&'a OsStr),
    Tabs { last: bool },
    ManualCheck(manual_check::Action),
    Path(&'a OsStr),
    Usage,
    UsageMenuStream,
    MenuBar(menubar::Action),
    MenuIndicator(menubar::Indicator),
    MenuAttention(menubar::AttentionCommand),
    Home,
    Setup,
    Web(web::Start<'a>),
    SkipOnboarding,
    Doctor,
    Repair,
    Remove,
    Listen(bool),
    Alerts(Option<&'a OsStr>, &'a [OsString]),
    Presence(presence::Request),
    Settings(setup::transfer::Request<'a>),
    Task(task::Request<'a>),
    ClaudeStatus,
    Help(&'static str),
    Version,
}

/// What `milo compare` does with the comparison once it is made.
#[derive(Debug, PartialEq, Eq)]
enum CompareThen<'a> {
    Pane,
    Print,
    First(&'a str),
    Open(&'a str),
}

/// Reads either compare form followed by at most one output option.
fn compare_command<'a>(first: &'a OsStr, rest: &'a [OsString]) -> Result<Command<'a>, String> {
    const EXPECTED: &str = "expected milo compare BASE [TIP] or milo compare --between OLD NEW, with [--print | --first FILE | --open FILE]";
    let text = |word: &'a OsStr| word.to_str().ok_or("names must be UTF-8 text");
    let is_option = |word: &OsStr| word.as_encoded_bytes().starts_with(b"--");
    let (base, tip, mode, rest) = if first == "--between" {
        match rest {
            [old, new, rest @ ..] if !is_option(old) && !is_option(new) => {
                (text(old)?, text(new)?, compare::Mode::Exact, rest)
            }
            _ => return Err(EXPECTED.to_string()),
        }
    } else {
        let (tip, rest) = match rest {
            [tip, rest @ ..] if !is_option(tip) => (text(tip)?, rest),
            _ => (compare::CHECKOUT, rest),
        };
        (text(first)?, tip, compare::Mode::Branch, rest)
    };
    let then = match rest {
        [] => CompareThen::Pane,
        [flag] if flag == "--print" => CompareThen::Print,
        [flag, file] if flag == "--first" => CompareThen::First(text(file)?),
        [flag, file] if flag == "--open" => CompareThen::Open(text(file)?),
        _ => return Err(EXPECTED.to_string()),
    };
    Ok(Command::Compare { base, tip, mode, then })
}

/// Commands that take more words than a command and an option.
const TAKES_WORDS: [&str; 11] =
    ["view", "review", "compare", "web", "alerts", "presence", "settings", "menubar", "task", "ssh", "ssh-helper"];

/// Only known command words are text; a path can hold arbitrary bytes.
fn command<'a>(
    first: Option<&'a OsStr>,
    second: Option<&'a OsStr>,
    rest: &'a [OsString],
) -> Result<Command<'a>, String> {
    let name = first.and_then(OsStr::to_str);
    let option = second.and_then(OsStr::to_str);
    if matches!(
        (name, option),
        (Some("outline" | "history" | "usage"), Some("--shell")) | (Some("outline"), Some("--peek-origin"))
    ) {
        let (block, shell) = match rest {
            [block] => (block, None),
            [origin, flag, shell] if option == Some("--peek-origin") && flag == "--shell" => (origin, Some(shell)),
            _ => return Err("expected a Rex block ID".into()),
        };
        let valid = |block: &OsString| {
            block
                .to_str()
                .and_then(|id| id.strip_prefix("block:"))
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
        };
        if !valid(block) || shell.is_some_and(|id| !valid(id)) {
            return Err("expected a Rex block ID".into());
        }
        return Ok(if option == Some("--peek-origin") {
            Command::PeekOutline { origin: block, shell: shell.map(OsString::as_os_str) }
        } else if name == Some("history") {
            Command::ShellHistory(block)
        } else if name == Some("usage") {
            Command::ShellUsage(block)
        } else {
            Command::ShellOutline(block)
        });
    }
    if !rest.is_empty() && !name.is_some_and(|name| TAKES_WORDS.contains(&name)) {
        return Err(format!("too many arguments; see {}", guide(name)));
    }
    if rest.is_empty()
        && second.is_some_and(|arg| arg == "--help" || arg == "-h")
        && let Some(help) = name.and_then(command_help)
    {
        return Ok(Command::Help(help));
    }
    Ok(match (name, second) {
        (Some("menubar"), _) => match (option, rest) {
            (Some("install"), []) => Command::MenuBar(menubar::Action::Install),
            (Some("uninstall"), []) => Command::MenuBar(menubar::Action::Uninstall),
            (Some("indicator"), args) => {
                let indicator = match args {
                    [value] => value.to_str().and_then(menubar::Indicator::parse),
                    _ => None,
                };
                Command::MenuIndicator(indicator.ok_or("expected milo menubar indicator quota | cpu | memory")?)
            }
            (Some("attention"), args) => {
                Command::MenuAttention(menubar::AttentionCommand::parse(args).ok_or(menubar::ATTENTION_USAGE)?)
            }
            _ => return Err("see milo menubar --help for commands".into()),
        },
        (Some("outline"), path) => Command::Outline(path),
        (Some("worktrees"), None) => Command::Worktrees,
        (Some("worktrees"), _) => return Err("see milo worktrees --help".into()),
        (Some("history"), path) => Command::History(path),
        (Some("view"), Some(file)) => {
            const EXPECTED: &str = "expected milo view FILE [--edit | [--commit ID] [--line LINE[:COLUMN]]]";
            let (id, line) = match rest {
                [] => (None, None),
                [flag] if flag == "--edit" => return Ok(Command::Edit(file)),
                [flag, id] if flag == "--commit" => (Some(id), None),
                [flag, line] if flag == "--line" => (None, Some(line)),
                [flag, id, other, line] if flag == "--commit" && other == "--line" => (Some(id), Some(line)),
                [flag, line, other, id] if flag == "--line" && other == "--commit" => (Some(id), Some(line)),
                _ => return Err(EXPECTED.to_string()),
            };
            let commit = id
                .map(|id| id.to_str().and_then(CommitId::parse).ok_or("commit ID must be 4 to 64 hex digits"))
                .transpose()?;
            let spot = line
                .map(|line| {
                    line.to_str().and_then(Spot::parse).ok_or("--line requires LINE or LINE:COLUMN, counted from 1")
                })
                .transpose()?;
            Command::View { file, commit, spot }
        }
        (Some("view"), None) => {
            return Err("missing file; use milo view FILE [--edit | [--commit ID] [--line LINE[:COLUMN]]]".to_string());
        }
        (Some("review"), Some(patch)) => {
            let (mut from, mut float) = (None, false);
            let mut flags = rest.iter();
            while let Some(flag) = flags.next() {
                match flag.to_str() {
                    Some("--float") if !float => float = true,
                    Some("--from") if from.is_none() => {
                        let name = flags.next().and_then(|name| name.to_str()).and_then(review::name);
                        from = Some(name.ok_or("--from requires a name of at most 40 characters")?);
                    }
                    _ => return Err("expected milo review PATCH [--from NAME] [--float]".to_string()),
                }
            }
            Command::Review { patch, from, float }
        }
        (Some("review"), None) => {
            return Err("missing patch; use milo review PATCH [--from NAME] [--float]".to_string());
        }
        (Some("plan-review"), Some(file)) => Command::PlanReview(file),
        (Some("plan-review"), None) => return Err("expected milo plan-review FILE".to_string()),
        (Some("compare"), Some(base)) => compare_command(base, rest)?,
        (Some("compare"), None) => {
            return Err("missing base; use milo compare BASE [TIP] or milo compare --between OLD NEW".to_string());
        }
        (Some("tabs"), None) => Command::Tabs { last: false },
        (Some("tabs"), Some(flag)) if flag == "--last" => Command::Tabs { last: true },
        (Some("tabs"), Some(_)) => return Err("expected milo tabs [--last]".to_string()),
        (Some("manual-check"), action) => Command::ManualCheck(manual_check::Action::parse(action)?),
        (Some("setup"), None) => Command::Setup,
        (Some("web"), first_flag) => {
            const EXPECTED: &str = "expected milo web [--host HOST [--project DIR]] [--port PORT] [--no-open]";
            let mut open_browser = true;
            let (mut port, mut forwarded_port, mut host, mut project) = (None, None, None, None);
            let mut flags = first_flag.into_iter().chain(rest.iter().map(OsString::as_os_str));
            while let Some(flag) = flags.next() {
                let mut number = |least: u16, why: &'static str| {
                    flags
                        .next()
                        .and_then(OsStr::to_str)
                        .and_then(|s| s.parse::<u16>().ok())
                        .filter(|n| *n >= least)
                        .ok_or(why)
                };
                match flag.to_str() {
                    Some("--no-open") if open_browser => open_browser = false,
                    Some("--port") if port.is_none() => {
                        port = Some(number(0, "--port requires a number from 0 to 65535")?)
                    }
                    Some("--forwarded-port") if forwarded_port.is_none() => {
                        forwarded_port = Some(number(1, "--forwarded-port requires a number from 1 to 65535")?);
                    }
                    Some("--host") if host.is_none() => {
                        // A label or an address, never something Rex would read as an option.
                        let named =
                            flags.next().filter(|name| !name.is_empty() && !name.as_encoded_bytes().starts_with(b"-"));
                        host = Some(named.ok_or("--host requires a host label from rex hosts, or a server address")?);
                    }
                    Some("--project") if project.is_none() => {
                        project = Some(
                            flags
                                .next()
                                .filter(|dir| !dir.is_empty())
                                .ok_or("--project requires a folder on the host")?,
                        );
                    }
                    _ => return Err(EXPECTED.into()),
                }
            }
            Command::Web(match (host, forwarded_port) {
                (Some(host), None) => web::Start::Host { host, project, open_browser, port: port.unwrap_or(0) },
                (None, Some(forwarded_port)) if project.is_none() && open_browser => {
                    web::Start::Forwarded { port: port.unwrap_or(0), forwarded_port }
                }
                (None, None) if project.is_none() => {
                    web::Start::Local { open_browser, port: port.unwrap_or(web::DEFAULT_PORT) }
                }
                _ => return Err(EXPECTED.into()),
            })
        }
        (Some("--skip-onboarding"), None) => Command::SkipOnboarding,
        (Some("setup"), Some(flag)) if flag == "--skip-onboarding" => Command::SkipOnboarding,
        (Some("doctor"), None) => Command::Doctor,
        (Some("setup"), Some(flag)) if flag == "--repair" => Command::Repair,
        (Some("setup"), Some(flag)) if flag == "--remove" => Command::Remove,
        (Some("usage"), None) => Command::Usage,
        (Some("usage"), Some(flag)) if flag == "--menu-stream" => Command::UsageMenuStream,
        (Some("presence"), action) => Command::Presence(presence::Request::parse(action, rest)?),
        (Some("settings"), action) => Command::Settings(setup::transfer::Request::parse(action, rest)?),
        (Some("task"), action) => Command::Task(task::Request::parse(action, rest)?),
        (Some("ssh"), first) => Command::Ssh(ssh::Request::parse(first, rest)?),
        (Some("ssh-helper"), Some(first)) => {
            let words: Option<Vec<&str>> =
                std::iter::once(first).chain(rest.iter().map(OsString::as_os_str)).map(OsStr::to_str).collect();
            let words = words.ok_or("expected an internal ssh-helper request")?;
            Command::SshHelper(ssh::helper::Request::parse(&words).ok_or("expected an internal ssh-helper request")?)
        }
        (Some("listen"), None) => Command::Listen(false),
        (Some("listen"), Some(flag)) if flag == "--stop" => Command::Listen(true),
        (Some("listen"), _) => return Err("expected milo listen [--stop]".to_string()),
        (Some("alerts"), action) => Command::Alerts(action, rest),
        (Some("claude-status"), None) => Command::ClaudeStatus,
        (Some("setup" | "usage" | "claude-status" | "doctor"), Some(_)) => {
            return Err(format!("unexpected argument; see {}", guide(name)));
        }
        (Some("-h" | "--help"), None) => Command::Help(USAGE),
        (Some("-V" | "--version"), None) => Command::Version,
        (Some("-h" | "--help"), Some(word)) => match word.to_str().and_then(command_help) {
            Some(help) => Command::Help(help),
            None => {
                let instead = instead_of(word).unwrap_or_else(|| SEE_COMMANDS.to_string());
                return Err(format!("{} is not a command; {instead}", word.display()));
            }
        },
        (Some("-v"), _) => return Err("no option -v; for the version: milo --version".to_string()),
        (Some(option), _) if option.starts_with('-') => {
            return Err(match meant(option, &OPTIONS) {
                Some(known) => format!("no option {option}; did you mean {known}? See milo --help"),
                None => format!("no option {option}; see milo --help"),
            });
        }
        (_, None) => match first {
            Some(path) => Command::Path(path),
            None => Command::Home,
        },
        _ => {
            let word = first.unwrap_or_default();
            let known = second.and_then(OsStr::to_str).filter(|name| command_help(name).is_some());
            return Err(match (word.to_str(), known, instead_of(word)) {
                (Some("help"), Some(command), _) => {
                    format!("help is not a command; for that guide: milo {command} --help")
                }
                (Some(typed), _, Some(instead)) => format!("{typed} is not a command; {instead}"),
                _ => "expected a command or path; see milo --help".to_string(),
            });
        }
    })
}

/// The runner opens panes after installing signal handlers; tests draw without a terminal.
fn dispatch(command: Command<'_>, run: impl FnOnce(Start<'_>, &Open<'_>) -> Result<(), String>) -> Result<(), String> {
    match command {
        Command::MenuBar(action) => print_report(menubar::run(action)),
        Command::MenuIndicator(indicator) => {
            let config = paths::config_dir().ok_or("Milo's configuration directory is unavailable")?;
            print_line(indicator.save(&config)?)
        }
        Command::MenuAttention(command) => menubar::attention(command),
        Command::Outline(path) => run(Start::Reading(project_path(path)), &|| open_outline(path)),
        Command::Worktrees => {
            run(Start::Reading(Path::new(".")), &|| Ok(Box::new(worktree_review::Picker::open(Path::new("."))?)))
        }
        Command::Path(path) => run(Start::Reading(Path::new(path)), &|| {
            open_outline(Some(path)).map_err(|why| match instead_of(path) {
                Some(instead) => format!("{why}; {instead}"),
                None => format!("{why}; {SEE_COMMANDS}"),
            })
        }),
        Command::ShellOutline(shell) => {
            rex::preview_anchor(shell);
            #[cfg(unix)]
            rex::resume::report("outline", shell);
            run(Start::Reading(Path::new(".")), &|| {
                Ok(workflow::project(open_repo(None)?, Some(shell), Role::Outline, outline))
            })
        }
        Command::History(path) => run(Start::Reading(project_path(path)), &|| open_history(path)),
        Command::ShellHistory(shell) => {
            #[cfg(unix)]
            rex::resume::report("history", shell);
            run(Start::Reading(Path::new(".")), &|| {
                Ok(workflow::project(open_repo(None)?, Some(shell), Role::History, history))
            })
        }
        Command::ShellUsage(shell) => {
            #[cfg(unix)]
            rex::resume::report("usage", shell);
            run(Start::Check, &|| {
                let anchor = shell.to_str().unwrap_or_default().to_owned();
                Ok(Box::new(ssh::usage::Scoped::new(Box::new(usage::Usage::open()), anchor, paths::state_dir())))
            })
        }
        Command::Ssh(request) => exit(ssh::connect(&request)?),
        Command::SshHelper(request) => match request {
            ssh::helper::Request::Probe => exit(ssh::helper::probe()),
            ssh::helper::Request::Shell(token) => exit(ssh::helper::shell(token)),
            ssh::helper::Request::Pane { role, token, host } => {
                let make = if role == Role::History { history } else { outline };
                run(Start::Reading(Path::new(".")), &|| ssh::helper::pane(role, token, host, make))
            }
        },
        Command::PeekOutline { origin, shell } => {
            if let Some(shell) = shell {
                rex::preview_anchor(shell);
            }
            let result = run(Start::Reading(Path::new(".")), &|| {
                Ok(workflow::project(open_repo(None)?, None, Role::Outline, |repo, prefs| {
                    Box::new(
                        Outline::with_preferences(repo, rex::PaneContext::current().managed(), prefs)
                            .into_peek()
                            .refreshing_away(),
                    )
                }))
            });
            setup::return_from_peek(origin);
            result
        }
        Command::Review { patch, from, float: true } => {
            print_report(review::float(Path::new("."), Path::new(patch), from))
        }
        Command::Review { patch, from, float: false } => run(Start::Reading(Path::new(".")), &|| {
            Ok(Box::new(review::Review::open(Path::new("."), Path::new(patch), from)?))
        }),
        Command::PlanReview(file) => run(Start::Reading(file_dir(Path::new(file))), &|| {
            Ok(Box::new(plan_review::PlanReview::open(Path::new(file))?))
        }),
        Command::Compare { base, tip, mode, then: CompareThen::Print } => {
            print_report(compare::print(Path::new("."), base, tip, mode))
        }
        Command::Compare { base, tip, mode, then: CompareThen::First(file) } => {
            print_report(compare::print_first(Path::new("."), base, tip, mode, file))
        }
        Command::Compare { base, tip, mode, then } => run(Start::Reading(Path::new(".")), &|| {
            let open = match then {
                CompareThen::Open(file) => Some(file),
                _ => None,
            };
            Ok(Box::new(compare::Compare::open(Path::new("."), base, tip, mode, open)?))
        }),
        Command::View { file, commit, spot } => run(Start::Reading(file_dir(Path::new(file))), &|| {
            let path = Path::new(file);
            let mut reader = if let Some(id) = commit {
                Reader::at_commit(path, id)?
            } else {
                Reader::open(path).ok_or_else(|| format!("{} is not in a directory", path.display()))?
            };
            if let Some(spot) = spot {
                reader.go_to(spot, std::time::Instant::now());
            }
            Ok(Box::new(Tabs::new(reader).with_owned_float()))
        }),
        Command::Edit(file) => run(Start::Reading(file_dir(Path::new(file))), &|| {
            let path = Path::new(file);
            let mut reader = Reader::open(path).ok_or_else(|| format!("{} is not in a directory", path.display()))?;
            // A file that cannot be edited opens for reading and says why.
            reader.edit(std::time::Instant::now());
            Ok(Box::new(Tabs::new(reader)))
        }),
        Command::Tabs { last } => {
            run(Start::Reading(Path::new(".")), &|| Ok(Box::new(reader::TabSets::open(Path::new("."), last)?)))
        }
        Command::Usage => run(Start::Check, &|| Ok(Box::new(usage::Usage::open()))),
        Command::UsageMenuStream => usage::menu_stream().map_err(|e| format!("could not stream usage: {e}")),
        Command::ManualCheck(action) => manual_check::run(action),
        Command::Web(start) => web::run(start),
        Command::Doctor => print_report(setup::doctor::report()),
        Command::Repair => print_report(setup::doctor::repair()),
        Command::Remove => print_report(setup::doctor::remove()),
        Command::SkipOnboarding => setup::skip_welcome(),
        Command::Home | Command::Setup => {
            let destination: fn() -> Result<Box<dyn Pane>, String> = if command == Command::Home {
                || Ok(Box::new(home::Home::new()))
            } else {
                || Ok(Box::new(setup::Setup::open()))
            };
            if (command == Command::Setup || rex::PaneContext::current().managed()) && setup::needs_welcome()? {
                run(Start::Welcome(destination), &|| Ok(Box::new(setup::Welcome::open()?)))
            } else {
                run(Start::Loaded, &destination)
            }
        }
        Command::Alerts(action, rest) => alerts::command(action, rest),
        Command::Presence(request) => print_report(presence::command(request)),
        Command::Settings(request) => print_report(setup::transfer::command(request)),
        Command::Task(request) => print_report(task::command(&request)),
        Command::Listen(stop) => {
            if !stop {
                // Rex runs this as it starts, which is when presence should come up too.
                presence::start_with_rex();
            }
            exit(setup::listen(stop))
        }
        Command::ClaudeStatus => exit(usage::claude_status()),
        Command::Help(text) => match term::output_columns() {
            Some(columns) => print_line(&wrapped(text.trim_end(), columns.clamp(GUIDE_LEAST, GUIDE_MOST))),
            // A pipe or a file gets the lines as they are written, whatever reads them.
            None => print_line(text.trim_end()),
        },
        Command::Version => print_line(concat!("milo ", env!("CARGO_PKG_VERSION"))),
    }
}

/// The widest a guide's prose is left for a person to read, and the narrowest it is broken to.
const GUIDE_MOST: usize = 80;
const GUIDE_LEAST: usize = 40;

/// A guide with its prose broken at spaces to fit `columns`. A usage line
/// and an indented row are a command or a table, and stay as written.
fn wrapped(text: &str, columns: usize) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / columns);
    for (i, line) in text.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if line.starts_with([' ', '\t']) || line.starts_with("Usage:") || width::str_width(line) <= columns {
            out.push_str(line);
            continue;
        }
        let mut used = 0;
        for word in line.split(' ') {
            let wide = width::str_width(word);
            if used > 0 && used + 1 + wide > columns {
                out.push('\n');
                used = 0;
            } else if used > 0 {
                out.push(' ');
                used += 1;
            }
            out.push_str(word);
            used += wide;
        }
    }
    out
}

fn print_report(report: Result<String, String>) -> Result<(), String> {
    print_line(&report?)
}

fn print_line(text: &str) -> Result<(), String> {
    match writeln!(io::stdout().lock(), "{text}") {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(format!("cannot write output: {e}")),
    }
}

fn open_outline(path: Option<&OsStr>) -> Result<Box<dyn Pane>, String> {
    Ok(workflow::project(open_repo(path)?, None, Role::Outline, outline))
}

fn open_history(path: Option<&OsStr>) -> Result<Box<dyn Pane>, String> {
    Ok(workflow::project(open_repo(path)?, None, Role::History, history))
}

fn outline(repo: Repo, prefs: &preferences::Preferences) -> Box<dyn Pane> {
    Box::new(Outline::with_preferences(repo, rex::PaneContext::current().managed(), prefs).refreshing_away())
}

fn history(repo: Repo, prefs: &preferences::Preferences) -> Box<dyn Pane> {
    Box::new(
        History::new(repo, rex::PaneContext::current().managed())
            .refreshing_away()
            .with_follow_new(prefs.history_follow_new)
            .with_appearance(prefs.icons.effective(), prefs.text_git_marks),
    )
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    // Helpers for the installed Rex files. None opens a pane.
    if first.as_deref() == Some(OsStr::new("layout-profile")) {
        exit(setup::layout_profile(&args.collect::<Vec<_>>()));
    }
    if first.as_deref() == Some(OsStr::new("output-files")) {
        exit(output::command(&args.collect::<Vec<_>>()));
    }
    if first.as_deref() == Some(OsStr::new("tab-title")) {
        exit(titles::command(&args.collect::<Vec<_>>()));
    }
    if first.as_deref() == Some(OsStr::new("task-options")) {
        exit(task::options(&args.collect::<Vec<_>>()));
    }
    if first.as_deref() == Some(OsStr::new("worktree-options")) {
        exit(git::worktrees::options(&args.collect::<Vec<_>>()));
    }
    if first.as_deref() == Some(OsStr::new("host-call")) {
        exit(setup::host_call(&args.collect::<Vec<_>>()));
    }
    if first.as_deref() == Some(OsStr::new(presence::HELPER_COMMAND)) {
        exit(presence::helper(&args.collect::<Vec<_>>()));
    }
    #[cfg(windows)]
    if first.as_deref() == Some(OsStr::new(picture::DECODER_COMMAND)) {
        exit(picture::decoder(&args.collect::<Vec<_>>()));
    }
    let second = args.next();
    let rest: Vec<_> = args.collect();
    let command = command(first.as_deref(), second.as_deref(), &rest).unwrap_or_else(|why| fail(&why));
    let count_launch = match command {
        Command::Home | Command::Setup => true,
        // Restored Rex rails and floating readers can use the same argv as a typed command.
        Command::Outline(_)
        | Command::Path(_)
        | Command::History(_)
        | Command::Usage
        | Command::View { .. }
        | Command::Edit(_)
        | Command::Tabs { .. }
        | Command::Review { float: false, .. } => !rex::inside(),
        _ => false,
    };
    let result = dispatch(command, |start, open| pane::run(start, open, count_launch));
    if term::TERMINATED.load(std::sync::atomic::Ordering::Relaxed) {
        exit(1);
    }
    result.unwrap_or_else(|why| fail(&why));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Screen;

    fn open_pane(command: Command<'_>) -> Result<Box<dyn Pane>, String> {
        let mut pane = None;
        dispatch(command, |_, open| {
            pane = Some(open()?);
            Ok(())
        })?;
        Ok(pane.expect("tests dispatch only pane commands"))
    }

    fn command_frame(first: Option<&OsStr>, second: Option<&OsStr>) -> Vec<String> {
        let command = command(first, second, &[]).unwrap();
        let mut pane = open_pane(command).unwrap();
        let mut screen = Screen::sized(65, 12);
        pane.draw(&mut screen);
        screen.text()
    }

    #[test]
    fn each_command_opens_its_own_pane() {
        let f = fixture::Fixture::new();
        f.write("page.txt", "a file\n");
        f.commit("first commit");
        let dir = f.root.as_os_str();
        let outline = command_frame(Some(OsStr::new("outline")), Some(dir));
        assert!(outline.iter().any(|row| row.contains("page.txt")));
        assert!(!outline.iter().any(|row| row.contains("first commit")));
        assert_eq!(command_frame(Some(dir), None), outline);

        let history = command_frame(Some(OsStr::new("history")), Some(dir));
        assert!(history.iter().any(|row| row.contains("first commit")));
        assert!(!history.iter().any(|row| row.contains("page.txt")));
        let file = f.root.join("page.txt");
        let reader = command_frame(Some(OsStr::new("view")), Some(file.as_os_str()));
        assert!(reader[0].contains("page.txt"));
        assert!(reader[1].ends_with("a file"));
    }

    #[test]
    fn the_view_command_reads_a_dash_named_file_at_an_abbreviated_commit_id() {
        let f = fixture::Fixture::new();
        f.write("-notes.txt", "stored content\n");
        f.commit("first");
        let mut repo = Repo::open(&f.root).unwrap();
        repo.read();
        let commits = repo.history(1).unwrap();
        let id = &commits[0].hash[..12];
        f.write("-notes.txt", "working content\n");

        let file = f.root.join("-notes.txt");
        let args = ["--commit".into(), id.into()];
        let command = command(Some(OsStr::new("view")), Some(file.as_os_str()), &args).unwrap();
        let mut pane = open_pane(command).unwrap();
        assert!(pane.watch_scope().roots.is_empty());
        let mut screen = Screen::sized(65, 12);
        pane.draw(&mut screen);
        let rows = screen.text();
        assert!(rows[0].contains("-notes.txt") && rows[0].contains(&format!("commit {}", &id[..7])));
        assert_eq!(rows[1], " 1 + stored content");
        assert!(!rows.iter().any(|row| row.contains("working content")));
    }

    #[test]
    fn every_project_help_row_fits_a_28_column_pane() {
        let f = fixture::Fixture::new();
        let plain = fixture::Fixture::folder();
        f.write("page.txt", "a file\n");
        f.commit("first");
        let file = f.root.join("page.txt");
        let mut repo = Repo::open(&f.root).unwrap();
        repo.read();
        let commits = repo.history(1).unwrap();
        let commands = [
            Command::Outline(Some(f.root.as_os_str())),
            Command::Outline(Some(plain.root.as_os_str())),
            Command::History(Some(f.root.as_os_str())),
            Command::View { file: file.as_os_str(), commit: None, spot: None },
            Command::View { file: file.as_os_str(), commit: CommitId::parse(&commits[0].hash), spot: None },
        ];
        for command in commands {
            open_pane(command).unwrap().help().assert_rows_fit(26);
        }
    }

    #[test]
    fn the_view_command_rejects_non_hex_ids_in_argument_parsing() {
        for id in ["--all", "HEAD", "123", "b...e", "abc\n", &"f".repeat(65)] {
            let args = ["--commit".into(), id.into()];
            let command = command(Some(OsStr::new("view")), Some(OsStr::new("-notes")), &args);
            assert_eq!(command, Err("commit ID must be 4 to 64 hex digits".to_string()));
        }
    }

    #[test]
    fn the_compare_command_takes_a_base_an_optional_tip_and_one_way_to_show_it() {
        let compare = |words: &[&str]| {
            let rest: Vec<OsString> = words[1..].iter().map(OsString::from).collect();
            command(Some(OsStr::new("compare")), Some(OsStr::new(words[0])), &rest)
                .map(|command| format!("{command:?}"))
        };
        let expect =
            |base, tip, then| Ok(format!("{:?}", Command::Compare { base, tip, mode: compare::Mode::Branch, then }));
        assert_eq!(compare(&["main"]), expect("main", "HEAD", CompareThen::Pane));
        assert_eq!(compare(&["main", "feature"]), expect("main", "feature", CompareThen::Pane));
        assert_eq!(compare(&["main", "--print"]), expect("main", "HEAD", CompareThen::Print));
        assert_eq!(compare(&["main", "topic", "--first", "a.rs"]), expect("main", "topic", CompareThen::First("a.rs")));
        assert_eq!(compare(&["main", "--open", "a.rs"]), expect("main", "HEAD", CompareThen::Open("a.rs")));
        for bad in
            [&["main", "--first"][..], &["main", "--print", "--open", "a.rs"], &["main", "a", "b"], &["main", "--edit"]]
        {
            assert!(compare(bad).is_err(), "{bad:?}");
        }
        assert!(command(Some(OsStr::new("compare")), None, &[]).is_err_and(|why| why.starts_with("missing base")));
    }

    #[test]
    fn compare_between_requires_two_names_before_its_output_option() {
        for (tail, expected) in [
            (&[][..], CompareThen::Pane),
            (&["--print"][..], CompareThen::Print),
            (&["--first", "a.rs"][..], CompareThen::First("a.rs")),
            (&["--open", "a.rs"][..], CompareThen::Open("a.rs")),
        ] {
            let mut words = vec!["before", "after"];
            words.extend_from_slice(tail);
            let args: Vec<OsString> = words.iter().map(OsString::from).collect();
            assert!(matches!(
                compare_command(OsStr::new("--between"), &args),
                Ok(Command::Compare { base: "before", tip: "after", mode: compare::Mode::Exact, then }) if then == expected
            ));
        }
        for words in [&[][..], &["a"], &["a", "--print"], &["--first", "b"], &["a", "b", "--between"]] {
            let args: Vec<OsString> = words.iter().map(OsString::from).collect();
            assert!(compare_command(OsStr::new("--between"), &args).unwrap_err().contains("--between OLD NEW"));
        }
    }

    #[test]
    fn a_commit_and_line_are_independent_but_neither_combines_with_edit() {
        let file = OsStr::new("-notes");
        let view = |args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(Into::into).collect();
            command(Some(OsStr::new("view")), Some(file), &args).map(|command| format!("{command:?}"))
        };
        let expected =
            Ok(format!("{:?}", Command::View { file, commit: CommitId::parse("a123"), spot: Spot::parse("38:4") }));
        assert_eq!(view(&["--commit", "a123", "--line", "38:4"]), expected);
        assert_eq!(view(&["--line", "38:4", "--commit", "a123"]), expected);
        for bad in [
            &["--commit", "a123", "--line"][..],
            &["--line", "38", "--commit"],
            &["--commit", "a123", "--commit", "b234"],
            &["--line", "38", "--line", "39"],
            &["--commit", "a123", "--edit"],
            &["--edit", "--line", "38"],
            &["--commit", "a123", "--line", "38", "extra"],
        ] {
            assert!(view(bad).is_err_and(|why| why.starts_with("expected milo view FILE")), "{bad:?}");
        }
        for line in ["0", "-1", "38:x", "38:"] {
            assert!(view(&["--commit", "a123", "--line", line]).is_err_and(|why| why.starts_with("--line requires")));
        }
        assert!(view(&["--line", "38", "--commit", "HEAD"]).is_err_and(|why| why.starts_with("commit ID must")));
    }

    #[test]
    fn the_review_command_takes_a_patch_then_a_name_and_float_in_either_order() {
        let patch = OsStr::new("--odd.patch");
        let review = |rest: &[&str]| {
            let rest: Vec<OsString> = rest.iter().map(Into::into).collect();
            command(Some(OsStr::new("review")), Some(patch), &rest).map(|command| format!("{command:?}"))
        };
        let both = format!("{:?}", Command::Review { patch, from: Some("omp"), float: true });
        assert_eq!(review(&["--from", "omp", "--float"]), Ok(both.clone()));
        assert_eq!(review(&["--float", "--from", "omp"]), Ok(both));
        assert_eq!(review(&[]), Ok(format!("{:?}", Command::Review { patch, from: None, float: false })));
        // The word after --from is a name, whatever it looks like.
        let named_float = format!("{:?}", Command::Review { patch, from: Some("--float"), float: false });
        assert_eq!(review(&["--from", "--float"]), Ok(named_float));
        for bad in [&["--from"][..], &["--from", "a\u{1b}[2J"], &["--float", "--float"], &["extra"]] {
            assert!(review(bad).is_err(), "{bad:?}");
        }
        assert!(command(Some(OsStr::new("review")), None, &[]).is_err_and(|why| why.starts_with("missing patch")));
    }

    #[test]
    fn home_and_explicit_paths_have_separate_destinations() {
        assert_eq!(command(None, None, &[]), Ok(Command::Home));
        let directory = OsStr::new("./work");
        assert_eq!(command(Some(directory), None, &[]), Ok(Command::Path(directory)));
    }

    #[test]
    fn setup_usage_and_helper_commands_reach_separate_destinations() {
        for (name, arg, expected) in [
            ("setup", None, Command::Setup),
            ("web", None, Command::Web(web::Start::Local { open_browser: true, port: web::DEFAULT_PORT })),
            (
                "web",
                Some("--no-open"),
                Command::Web(web::Start::Local { open_browser: false, port: web::DEFAULT_PORT }),
            ),
            ("--skip-onboarding", None, Command::SkipOnboarding),
            ("setup", Some("--skip-onboarding"), Command::SkipOnboarding),
            ("usage", None, Command::Usage),
            ("usage", Some("--menu-stream"), Command::UsageMenuStream),
            ("claude-status", None, Command::ClaudeStatus),
            ("listen", None, Command::Listen(false)),
            ("listen", Some("--stop"), Command::Listen(true)),
        ] {
            assert_eq!(command(Some(OsStr::new(name)), arg.map(OsStr::new), &[]), Ok(expected));
        }
    }

    #[test]
    fn web_names_another_host_or_serves_a_forward_but_never_both() {
        let parse = |flags: &[&str]| {
            let flags: Vec<OsString> = flags.iter().map(OsString::from).collect();
            command(Some(OsStr::new("web")), flags.first().map(OsString::as_os_str), flags.get(1..).unwrap_or(&[]))
                .map(|command| format!("{command:?}"))
        };
        let host = web::Start::Host {
            host: OsStr::new("studio"),
            project: Some(OsStr::new("/srv/app")),
            open_browser: false,
            port: 0,
        };
        assert_eq!(
            parse(&["--host", "studio", "--project", "/srv/app", "--no-open"]),
            Ok(format!("{:?}", Command::Web(host)))
        );
        let forwarded = web::Start::Forwarded { port: 0, forwarded_port: 7001 };
        assert_eq!(parse(&["--forwarded-port", "7001"]), Ok(format!("{:?}", Command::Web(forwarded))));
        for refused in [
            &["--host", "-S"][..],
            &["--host", ""],
            &["--host"],
            &["--host", "studio", "--forwarded-port", "7001"],
            &["--forwarded-port", "0"],
            &["--forwarded-port", "7001", "--no-open"],
            &["--project", "/srv/app"],
        ] {
            assert!(parse(refused).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn a_directory_named_like_a_command_is_reachable_by_path() {
        let f = fixture::Fixture::folder();
        f.write("history/page.txt", "a file\n");
        let path = f.root.join("./history");
        let rows = command_frame(Some(path.as_os_str()), None);
        assert_eq!(rows[0], " history");
        assert!(rows.iter().any(|row| row.contains("page.txt")));
    }

    #[test]
    fn an_unknown_word_points_to_the_commands() {
        let f = fixture::Fixture::folder();
        let missing = f.root.join("not-a-milo-command");
        let command = command(Some(missing.as_os_str()), None, &[]).unwrap();
        let Err(why) = open_pane(command) else {
            panic!("unknown word opened a pane");
        };
        assert!(why.contains("not-a-milo-command") && why.contains("milo --help for commands"), "{why}");
        assert_eq!(why.lines().count(), 1);
    }

    fn refused(words: &[&str]) -> String {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        let (first, second) = (words.first().map(OsString::as_os_str), words.get(1).map(OsString::as_os_str));
        match command(first, second, words.get(2..).unwrap_or(&[])) {
            Ok(command) => open_pane(command).err().expect("the words opened a pane"),
            Err(why) => why,
        }
    }

    #[test]
    fn a_mistyped_command_is_answered_with_the_command_it_is_nearest() {
        const OTHERWISE: &str = "Otherwise see milo --help for commands";
        for (typed, command) in [
            ("histroy", "history"),
            ("outlin", "outline"),
            ("veiw", "view"),
            ("revew", "review"),
            ("docter", "doctor"),
            ("claude_status", "claude-status"),
        ] {
            let expected = format!("{typed} is not a directory; did you mean milo {command}? {OTHERWISE}");
            assert_eq!(refused(&[typed]), expected);
            // With an argument it cannot be a path, so it is not called one.
            let with_argument = format!("{typed} is not a command; did you mean milo {command}? {OTHERWISE}");
            assert_eq!(refused(&[typed, "."]), with_argument);
        }
        // A word far from every command is given no guess, and a short word is allowed one slip.
        for word in ["src-main", "sett", "branch", "x"] {
            assert_eq!(refused(&[word]), format!("{word} is not a directory; see milo --help for commands"));
            assert_eq!(refused(&[word, "."]), "expected a command or path; see milo --help");
        }
        // Nor is a word as near to two.
        assert_eq!(meant("lisen", &["listen", "linen"]), None);
        assert_eq!(meant("lisen", &["listen", "liner"]), Some("listen"));
    }

    #[test]
    fn every_spelling_of_asking_for_help_says_where_the_guide_is() {
        assert_eq!(refused(&["help"]), "help is not a directory; for the guide: milo --help");
        assert_eq!(refused(&["help", "view"]), "help is not a command; for that guide: milo view --help");
        assert_eq!(refused(&["help", "veiw"]), "help is not a command; for the guide: milo --help");
        assert_eq!(refused(&["version"]), "version is not a directory; for the version: milo --version");
        assert_eq!(refused(&["-v"]), "no option -v; for the version: milo --version");
        assert_eq!(refused(&["--hlep"]), "no option --hlep; did you mean --help? See milo --help");
        assert_eq!(refused(&["--verison"]), "no option --verison; did you mean --version? See milo --help");
        assert_eq!(refused(&["--json"]), "no option --json; see milo --help");
        for flag in ["-h", "--help"] {
            let asked = [OsStr::new(flag), OsStr::new("review")];
            assert_eq!(
                command(Some(asked[0]), Some(asked[1]), &[]),
                Ok(Command::Help(command_help("review").unwrap()))
            );
            assert_eq!(
                refused(&[flag, "reveiw"]),
                "reveiw is not a command; did you mean milo review? Otherwise see milo --help for commands"
            );
            assert_eq!(refused(&[flag, "nothing"]), "nothing is not a command; see milo --help for commands");
        }
    }

    #[test]
    fn an_error_about_a_command_names_that_commands_own_guide() {
        assert_eq!(refused(&["outline", "a", "b"]), "too many arguments; see milo outline --help");
        assert_eq!(refused(&["usage", "--json"]), "unexpected argument; see milo usage --help");
        assert_eq!(refused(&["doctor", "--fix"]), "unexpected argument; see milo doctor --help");
        assert_eq!(refused(&["some", "path", "more"]), "too many arguments; see milo --help");
        // Every command the guesses can name has a guide of its own to be sent to.
        assert!(COMMANDS.iter().all(|name| command_help(name).is_some()));
        let listed = USAGE.lines().skip(2).take_while(|line| !line.is_empty());
        for line in listed.filter_map(|line| line.trim_start_matches("Usage:").trim_start().strip_prefix("milo ")) {
            let word = line.split(' ').next().unwrap();
            let listed = COMMANDS.contains(&word) || word.starts_with(['-', '[']) || word == "PATH";
            assert!(listed, "{word} is in --help and not among the commands a guess can name");
        }
    }

    #[test]
    fn a_guide_shown_in_a_terminal_breaks_prose_between_words_and_leaves_commands_whole() {
        let guide = "Usage: milo web --host HOST [--project DIR] [--port PORT]\n\n\
                     Edit local settings in your browser. The default port is 6110.\n  \
                     Ctrl-S        save the draft into the file it was read from\n\
                     “Quoted” words are measured in columns, not bytes.";
        let lines: Vec<String> = wrapped(guide, 40).lines().map(str::to_owned).collect();
        assert_eq!(
            lines,
            [
                "Usage: milo web --host HOST [--project DIR] [--port PORT]",
                "",
                "Edit local settings in your browser. The",
                "default port is 6110.",
                "  Ctrl-S        save the draft into the file it was read from",
                "“Quoted” words are measured in columns,",
                "not bytes.",
            ]
        );
        // Nothing a guide says is dropped or reordered, at any width a terminal is given.
        let every = std::iter::once(USAGE).chain(COMMANDS.iter().map(|name| command_help(name).unwrap()));
        for (text, columns) in every.flat_map(|text| [GUIDE_LEAST, 57, GUIDE_MOST].map(|columns| (text, columns))) {
            let shown = wrapped(text, columns);
            assert_eq!(shown.split_whitespace().collect::<Vec<_>>(), text.split_whitespace().collect::<Vec<_>>());
            for line in shown.lines().filter(|line| !line.starts_with(' ') && !line.starts_with("Usage:")) {
                let one_word = !line.contains(' ');
                assert!(width::str_width(line) <= columns || one_word, "{columns}: {line}");
            }
        }
        // The full guide is written to 80 columns, so a pipe gets it at that width too.
        assert_eq!(USAGE.lines().find(|line| width::str_width(line) > GUIDE_MOST), None);
    }
}
