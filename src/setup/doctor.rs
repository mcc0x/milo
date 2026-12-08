//! Inspect the current installation without starting Rex. Repair and removal
//! are explicit operations using the same ownership checks as setup.

use crate::sys::{AsRawFd, RawFd};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{self, PipeReader};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use super::claude::Claude;
use super::install::{RunRex, Saved, Store, read};
use super::layout::{
    Layout, Side, TabPane, actions_template_current, launcher_matches, listener_template_current, probe_lua,
};
use super::profiles::{LayoutError, Scope};
use super::rex_files::{LISTENER_STATE_MISMATCH, LOADER_CONFLICT};
use super::{lock, rex_files};
use crate::git::discover_worktree;
use crate::host::Host;
use crate::preferences::{IconMode, Preferences, Show, Source, UsageAccount, UsageAccounts, UsageTool, UsageTools};
use crate::{preview, rex, usage};

pub(crate) const TITLE: &str = "Milo doctor";
pub(crate) const CHECKING: &str = "Checking…";

type Report = Result<String, String>;

const SHARED: &str = "Rex shared server: terminals run as one account. Milo settings, layouts and state in those terminals are shared. Use a Rex login server for separate accounts.";

#[derive(Default)]
pub(super) enum Health {
    #[default]
    Good,
    Warning(&'static str),
    Issue(&'static str),
}

impl Health {
    fn warn(&mut self, reason: &'static str) {
        if matches!(self, Self::Good) {
            *self = Self::Warning(reason);
        }
    }

    fn issue(&mut self, reason: &'static str) {
        if !matches!(self, Self::Issue(_)) {
            *self = Self::Issue(reason);
        }
    }
}
type Probe = Box<dyn FnOnce() -> Report + Send>;

/// The terminal owns one worker across Home and Settings. When a view leaves,
/// keep its worker until it finishes but discard its result. At most one new
/// request can wait behind it, and leaving again cancels that queued request.
#[derive(Default)]
pub(crate) struct Checks {
    job: Option<Job>,
    next: Option<Probe>,
}

struct Job {
    ready: PipeReader,
    result: Receiver<Report>,
    wanted: bool,
}

impl Checks {
    pub(crate) fn checking(&self) -> bool {
        self.next.is_some() || self.job.as_ref().is_some_and(|job| job.wanted)
    }

    pub(crate) fn start(&mut self, probe: impl FnOnce() -> Report + Send + 'static) -> Result<(), String> {
        if self.checking() {
            return Ok(());
        }
        if self.job.is_some() {
            self.next = Some(Box::new(probe));
            return Ok(());
        }
        self.launch(probe)
    }

    fn launch(&mut self, probe: impl FnOnce() -> Report + Send + 'static) -> Result<(), String> {
        let start = |err| format!("Could not start diagnostics: {err}");
        let (ready, done) = io::pipe().map_err(start)?;
        let (send, result) = mpsc::sync_channel(1);
        let _ = thread::Builder::new()
            .spawn(move || {
                let _ = send.send(probe());
                // Closing the writer wakes the event loop even if the probe failed.
                drop(done);
            })
            .map_err(start)?;
        self.job = Some(Job { ready, result, wanted: true });
        Ok(())
    }

    pub(crate) fn discard(&mut self) {
        self.next = None;
        if let Some(job) = &mut self.job {
            job.wanted = false;
        }
    }

    pub(crate) fn fd(&self) -> Option<RawFd> {
        self.job.as_ref().map(|job| job.ready.as_raw_fd())
    }

    pub(crate) fn collect(&mut self) -> Option<Report> {
        let job = self.job.as_ref()?;
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("Diagnostics ended unexpectedly.".into()),
        };
        let wanted = job.wanted;
        self.job = None;
        if let Some(probe) = self.next.take() {
            return self.launch(probe).err().map(Err);
        }
        wanted.then_some(result)
    }
}

fn store() -> Result<Store, String> {
    let check = if cfg!(windows) { "APPDATA and LOCALAPPDATA" } else { "HOME and XDG_CONFIG_HOME" };
    Store::real().ok_or_else(|| format!("Could not locate your settings folders. Check {check}."))
}

pub(crate) fn report() -> Result<String, String> {
    full_report(&store()?, None)
}

/// The report someone reads: the installation's health, then what the usage
/// tools saved. That look opens their files and databases, so health checks
/// alone do not run it.
pub(super) fn full_report(store: &Store, root: Option<&Path>) -> Result<String, String> {
    let (mut report, (tools, accounts)) = inspect(store, root)?;
    #[cfg(unix)]
    let programs = programs(crate::git::run::version().as_deref(), usage::programs());
    #[cfg(windows)]
    let programs = Vec::new();
    for line in programs.into_iter().chain(usage::doctor(tools, accounts)) {
        report.push('\n');
        report.push_str(&line);
    }
    Ok(report)
}

/// The oldest Git whose options Milo uses everywhere. 2.30 lacks `--diff-merges=first-parent`.
#[cfg(unix)]
const GIT_MINIMUM: (u32, u32) = (2, 31);
/// The oldest SQLite program that accepts `-safe`.
#[cfg(unix)]
const SQLITE_MINIMUM: (u32, u32) = (3, 37);

/// The programs Milo runs but does not ship, and what each one missing or too old costs.
#[cfg(unix)]
fn programs(git: Option<&str>, usage: usage::Programs) -> Vec<String> {
    let sqlite = usage.sqlite_at.display();
    let curl = usage.curl_at.display();
    vec![
        match git {
            None => "Git: could not be run. Outline still browses folders; History, change marks and branch review need Git 2.31 or later.".into(),
            Some(version) if older(version, GIT_MINIMUM) => {
                format!("Git: {version}, older than 2.31, so Outline and History can fail. Install Git 2.31 or later.")
            }
            Some(version) => format!("Git: {version}"),
        },
        match usage.sqlite {
            None => format!("SQLite: {sqlite} not found. OpenCode and OMP usage need SQLite 3.37 or later there."),
            Some(None) => format!("SQLite: {sqlite} reported no version. OpenCode and OMP usage need SQLite 3.37 or later."),
            Some(Some(version)) if older(&version, SQLITE_MINIMUM) => format!(
                "SQLite: {version} at {sqlite}, older than 3.37, so OpenCode and OMP usage cannot be read. Install SQLite 3.37 or later there."
            ),
            Some(Some(version)) => format!("SQLite: {version} at {sqlite}"),
        },
        if usage.curl {
            format!("curl: {curl}")
        } else {
            format!("curl: {curl} not found. Alerts and account usage need curl there.")
        },
    ]
}

/// Whether a dotted version such as `2.30.6` is known to be below `minimum`.
#[cfg(unix)]
fn older(version: &str, minimum: (u32, u32)) -> bool {
    let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor) < minimum,
        _ => false,
    }
}

#[cfg(test)]
pub(super) fn report_for(store: &Store, root: Option<&Path>) -> Result<String, String> {
    inspect(store, root).map(|(report, _)| report)
}

/// What the resolved preferences let the usage pane look at.
type Shown = (UsageTools, UsageAccounts);

fn inspect(store: &Store, root: Option<&Path>) -> Result<(String, Shown), String> {
    let target = rex::Target::current();
    let discovered;
    let worktree = if root.is_some() {
        Ok(root)
    } else {
        discovered = discover_worktree(Path::new("."));
        discovered.as_ref().map(|root| root.as_deref()).map_err(|&note| note)
    };
    let host = Host::probe(false, rex::viewers);
    #[cfg(windows)]
    let native = Some(rex::windows::diagnose(worktree));
    #[cfg(not(windows))]
    let native: Option<String> = None;
    let (report, _, tools) = report_with_worktree(store, worktree, target.as_ref(), host.as_ref(), native.as_deref())?;
    Ok((report, tools))
}

pub(super) fn health_anchored(
    store: &Store,
    root: Option<&Path>,
    target: Result<Option<&rex::Target>, &'static str>,
    host: Option<&Host>,
) -> Result<Health, String> {
    let (_, health, _) = report_with_worktree(store, Ok(root), target.ok().flatten(), host, None)?;
    // The missing original tab matters more than other warnings, but it
    // shouldn't hide a definite problem with the installation.
    Ok(match target {
        Err(reason) if !matches!(health, Health::Issue(_)) => Health::Warning(reason),
        _ => health,
    })
}

fn report_with_worktree(
    store: &Store,
    worktree: Result<Option<&Path>, &'static str>,
    target: Option<&rex::Target>,
    host: Option<&Host>,
    native: Option<&str>,
) -> Result<(String, Health, Shown), String> {
    let mut health = Health::Good;
    let mut tools = Shown::default();
    let mut out = String::from(TITLE);
    out.push('\n');
    if let Some(host) = host {
        host.report(&mut out);
        if let Some(warning) = host.warning() {
            health.warn(warning);
        }
    }
    let shared = rex::shared_server();
    if shared {
        writeln!(out, "{SHARED}").unwrap();
    }
    if let Some(native) = native {
        writeln!(out, "{native}").unwrap();
    }
    match worktree {
        Ok(Some(path)) => writeln!(out, "Worktree: {path:?}").unwrap(),
        Ok(None) => out.push_str("Worktree: none detected\n"),
        Err(note) => writeln!(out, "Worktree: {note}").unwrap(),
    }
    let root = worktree.ok().flatten();
    let previewer = worktree.map(preview::installed);
    write_markdown_preview(
        &mut out,
        previewer.as_ref().map(|tool| tool.as_deref()).map_err(|&note| note),
        target.is_some(),
    );
    match Preferences::resolve_in(&store.config, root) {
        Ok((p, source)) => {
            let scope = match source {
                Source::Default => "built-in defaults",
                Source::Global => "global default",
                Source::Worktree => "worktree over global default",
            };
            writeln!(out, "Preferences: {scope}").unwrap();
            writeln!(
                out,
                "  Icons: {}{}; Git text marks: {}; activity marks: {}",
                p.icons.effective().label(),
                if IconMode::environment().is_some() { " (MILO_ICONS)" } else { "" },
                on(p.text_git_marks),
                if p.static_marks { "static" } else { "animated" }
            )
            .unwrap();
            writeln!(
                out,
                "  Project: {}; outline: {}; follow writes: {}; follow new commits: {}",
                p.project_mode.label(),
                if p.changes_only { "changes only" } else { "all files" },
                on(p.follow_activity),
                on(p.history_follow_new)
            )
            .unwrap();
            writeln!(out, "  Narrow usage: {}", if p.usage_large_figures { "large figures" } else { "text" }).unwrap();
            writeln!(out, "  Usage tools: {}", usage_tools(p.usage_tools)).unwrap();
            if p.usage_accounts.any() {
                writeln!(out, "  Usage accounts: {}", usage_accounts(p.usage_accounts)).unwrap();
            }
            tools = (p.usage_tools, p.usage_accounts);
            if !cfg!(windows) {
                writeln!(out, "  Rex tab titles: {}", on(p.tab_titles)).unwrap();
            }
        }
        Err(e) => {
            health.issue("Milo could not read your pane preferences.");
            writeln!(out, "Preferences: unreadable ({:?}). Correct the settings file before saving.", e.to_string())
                .unwrap()
        }
    }
    if cfg!(windows) {
        write_windows_integrations(&mut out, &mut health, store, root);
        if shared {
            health.warn(SHARED);
        }
        out.pop();
        return Ok((out, health, tools));
    }
    let layout = store.inspect_layout(root);
    match &layout {
        Ok((rail, true, scope)) => {
            let executable = rex_files::executable()?;
            let live = LiveSidebar::read(rail, &executable, target);
            if target.is_some() && matches!(live, LiveSidebar::NotObserved("could not read this Rex tab" | "could not find this Rex tab")) {
                health.warn("Milo could not inspect the original Rex tab.");
            }
            if matches!(live, LiveSidebar::Restored) {
                health.warn("Rex restored the Milo sidebar as shells.");
            }
            if write_sidebar(&mut out, rail, *scope, live) {
                health.warn("Live pane sizes differ from your saved layout.");
            }
            let actions = if host.is_some_and(|host| host.dormant) {
                ServerActions::Dormant
            } else {
                ServerActions::asked(rex::layout_available())
            };
            write_rex_installation(&mut out, &mut health, store, &executable, actions)?;
        }
        Ok(_) => out.push_str("Rex integration: not installed (optional). Run milo setup inside Rex to arrange panes.\n"),
        Err(LayoutError::Rex(LOADER_CONFLICT)) => writeln!(
            out,
            "Rex loader conflict ({:?}): {LOADER_CONFLICT} Restore a single copy of the original two lines at the top, after any interpreter line.",
            store.init
        )
        .unwrap(),
        Err(error) => write_profile_error(&mut out, store, error),
    }
    if layout.is_err() {
        health.issue("Milo could not load the Rex configuration. Run milo doctor for details.");
    }
    if store.rex_reload_pending() {
        health.warn("Rex has a pending configuration reload.");
        if matches!(layout, Err(LayoutError::Rex(LOADER_CONFLICT))) {
            out.push_str("Rex reload: pending; resolve the loader conflict first.\n");
        } else {
            out.push_str("Rex reload: pending; run milo setup --repair.\n");
        }
    }
    let expected = layout.map(|(_, active, _)| active).ok();
    let listener = if store.listener_state_matches() == Ok(false) {
        Err(LISTENER_STATE_MISMATCH)
    } else {
        lock::running(&store.state).map_err(|_| "unknown; check access to Milo's state directory")
    };
    match (&listener, expected) {
        (Ok(false), Some(true)) => health.issue("The layout listener is stopped. Run milo setup --repair."),
        (Ok(true), Some(false)) => health.warn("The layout listener is running unexpectedly."),
        (Err(_), _) => health.warn("Milo could not verify the layout listener."),
        _ => {}
    }
    writeln!(
        out,
        "Layout listener: {}",
        match (listener, expected) {
            (Ok(true), Some(true)) => "running",
            (Ok(false), Some(false)) => "off",
            (Ok(false), Some(true)) => "not running; run milo setup --repair",
            (Ok(true), Some(false)) => "running unexpectedly; run milo listen --stop",
            (Ok(true), None) => "running; expected state unknown because the Rex layout could not be read",
            (Ok(false), None) => "not running; expected state unknown because the Rex layout could not be read",
            (Err(why), _) => why,
        }
    )
    .unwrap();
    let presence = crate::presence::Control::at(store.config.clone(), store.state.clone());
    match presence.status() {
        Ok(status) if !status.setting.enabled => out.push_str("Discord presence: off\n"),
        Ok(status) => {
            let setting = status.setting;
            let application = match setting.application {
                Some(own) => format!("your own application {own}"),
                None => "Milo's application".to_owned(),
            };
            writeln!(
                out,
                "Discord presence: on, under {application}, details {}. {}",
                setting.details.value(),
                status.sentence()
            )
            .unwrap()
        }
        Err(_) => {
            health.warn("Milo could not read the Discord presence setting.");
            writeln!(
                out,
                "Discord presence: unreadable, so it will not start. milo presence disable stops a helper that is still running. Then correct or remove {:?}.",
                presence.file()
            )
            .unwrap();
        }
    }
    write_claude_status(&mut out, &mut health, store);
    // Raised last: Settings shows one reason, and the others say what to fix.
    if shared {
        health.warn(SHARED);
    }
    out.pop();
    Ok((out, health, tools))
}

fn write_claude_status(out: &mut String, health: &mut Health, store: &Store) {
    out.push_str("Claude status line: ");
    let claude = store.claude_files();
    match claude.as_ref().map_or(Claude::Invalid, |files| files.status()) {
        Claude::Off => out.push_str("not installed\n"),
        Claude::On if claude.is_ok_and(|files| !files.launcher_matches()) => {
            out.push_str("managed by Milo, but uses an old launcher; turn limits off and back on in setup.\n");
            health.warn("Claude Code uses an old Milo launcher.");
        }
        Claude::On => out.push_str("managed by Milo\n"),
        Claude::Foreign => out.push_str("user-managed; left alone\n"),
        Claude::NotOwned => {
            health.warn("Claude Code’s status line has no matching ownership note.");
            let state = if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_STATE_HOME" };
            writeln!(out, "no matching ownership note; left alone. If Milo was installed with a different {state}, rerun with that value.").unwrap();
        }
        Claude::Invalid if read(&store.claude_note()).is_err() => {
            health.warn("Milo could not verify Claude Code’s ownership note.");
            writeln!(
                out,
                "unknown; check the Claude Code ownership note in Milo's state directory ({:?})",
                store.claude_state_dir()
            )
            .unwrap()
        }
        Claude::Invalid => {
            health.issue("Milo could not read Claude Code’s settings.");
            writeln!(out, "unreadable; check Claude settings ({:?})", store.claude).unwrap()
        }
    }
}

/// What this computer can still show about the layout while Milo's Rex integration is not ported:
/// a layout saved in the browser editor, read from its own file without looking at Rex's.
fn write_windows_integrations(out: &mut String, health: &mut Health, store: &Store, root: Option<&Path>) {
    match store.saved_profile(root) {
        Ok(Some((layout, scope))) => {
            let live = LiveSidebar::NotObserved("Rex integration is not supported on Windows yet");
            write_sidebar(out, &layout, scope, live);
        }
        Ok(None) => out.push_str("Saved sidebar: none saved\n"),
        Err(error) => {
            health.issue("Milo could not read your saved layout. Run milo doctor for details.");
            write_profile_error(out, store, &error);
        }
    }
    out.push_str(
        "Rex integration: not supported on Windows yet; the panes work on their own.\n\
         Layout listener: not supported on Windows yet\n\
         Discord presence: not supported on Windows yet\n",
    );
    write_claude_status(out, health, store);
}

fn write_profile_error(out: &mut String, store: &Store, error: &LayoutError) {
    match error {
        LayoutError::ProfileDirectory(why) => {
            writeln!(out, "Rex layout profiles: {why} Check the directory {:?}.", store.config.join("layouts")).unwrap()
        }
        LayoutError::Profile { path, reason } => writeln!(
            out,
            "Saved layout profile {path:?}: {reason} Restore a known-good copy, or back up and move this file aside, then reopen Milo Settings to save a layout."
        )
        .unwrap(),
        LayoutError::Rex(why) => {
            writeln!(out, "Rex: {why} Check the managed loader and run milo setup --repair.").unwrap()
        }
    }
}

fn write_markdown_preview(out: &mut String, tool: Result<Option<&Path>, &'static str>, in_rex: bool) {
    if cfg!(windows) {
        out.push_str("Markdown preview: built into the Reader; the separate preview pane needs Rex and is not supported on Windows yet.\n");
        return;
    }
    match tool {
        Ok(Some(tool)) => writeln!(out, "Markdown preview: optional tkmp found at {tool:?}.").unwrap(),
        Ok(None) => {
            writeln!(out, "Markdown preview: optional tkmp not found on a safe PATH. {}.", preview::MISSING_TOOL)
                .unwrap();
        }
        Err(_) => out.push_str("Markdown preview: optional tkmp was not checked because the worktree is unknown.\n"),
    }
    if !in_rex {
        out.push_str("  Open Milo in a local Rex pane to use Markdown preview.\n");
    }
}

/// What Doctor learned about the actions the Rex server has loaded.
#[derive(Clone, Copy)]
enum ServerActions {
    /// Whether the server's catalog holds all of Milo's current actions.
    Answered(bool),
    Unanswered,
    /// The server is dormant, and Doctor does not start it to ask.
    Dormant,
}

impl ServerActions {
    fn asked(available: Option<bool>) -> Self {
        available.map_or(Self::Unanswered, Self::Answered)
    }
}

fn write_rex_installation(
    out: &mut String,
    health: &mut Health,
    store: &Store,
    executable: &Path,
    loaded: ServerActions,
) -> Result<(), &'static str> {
    let rex_file = store.rex_file();
    let file = read(&rex_file)?;
    let text = file.as_ref().and_then(|f| std::str::from_utf8(&f.bytes).ok()).unwrap_or("");
    let current = actions_template_current(text);
    let launcher = match launcher_matches(text, executable) {
        Some(true) => "matches this binary",
        Some(false) if current.is_some() => {
            health.warn("Rex points to a different Milo binary.");
            "points elsewhere; run milo setup --repair with the binary you want"
        }
        _ => {
            health.warn("Rex uses a custom Milo launcher.");
            "custom launcher; inspect the local milo declaration in rex.lua"
        }
    };
    writeln!(out, "Rex launcher: {launcher} ({executable:?})").unwrap();
    let actions = match current {
        Some(true) => "current",
        Some(false) => {
            health.issue("The managed Rex actions are out of date. Run milo setup --repair.");
            "out of date; run milo setup --repair"
        }
        None => "custom; left alone",
    };
    writeln!(out, "Rex actions file (rex.lua): {actions}").unwrap();
    let listener = match read(&store.listener_file()) {
        Ok(Some(file)) => {
            let current =
                std::str::from_utf8(&file.bytes).ok().and_then(|text| listener_template_current(text, &rex_file));
            match current {
                Some(true) => "current",
                Some(false) => {
                    health.issue("The managed Rex listener is out of date. Run milo setup --repair.");
                    "out of date; run milo setup --repair"
                }
                None => "custom; left alone",
            }
        }
        Ok(None) => {
            health.issue("The Rex listener file is missing. Run milo setup --repair.");
            "missing; run milo setup --repair"
        }
        Err(_) => {
            health.warn("Milo could not read the Rex listener file.");
            "unreadable; check listener.lua"
        }
    };
    writeln!(out, "Rex listener file (listener.lua): {listener}").unwrap();
    let loaded = match loaded {
        ServerActions::Answered(true) => "loaded",
        ServerActions::Answered(false) if current.is_none() => {
            health.warn("Not all Milo actions are loaded from your custom Rex configuration.");
            "not all Milo actions are loaded; inspect your custom rex.lua"
        }
        ServerActions::Answered(false) => {
            health.issue("Rex did not load all current Milo actions. Run milo setup --repair.");
            "not current; run milo setup --repair"
        }
        ServerActions::Unanswered => {
            health.warn("Rex actions could not be checked. Check rex whoami and PATH.");
            "unavailable; check rex whoami and PATH"
        }
        ServerActions::Dormant => "not checked; the Rex server is not running",
    };
    writeln!(out, "Server actions: {loaded}").unwrap();
    Ok(())
}

/// Only a choice someone made is spelled out, so a tool left alone goes unnamed.
fn usage_tools(tools: UsageTools) -> String {
    let mut out = String::new();
    for tool in UsageTool::ALL {
        let choice = match tools[tool] {
            Show::Auto => continue,
            Show::Always => "always shown",
            Show::Hide => "hidden",
        };
        write!(out, "{} {choice}; ", tool.label()).unwrap();
    }
    out.push_str(match out.len() {
        0 => "automatic",
        _ if UsageTool::ALL.into_iter().any(|tool| tools[tool] == Show::Auto) => "others automatic",
        _ => "",
    });
    out.truncate(out.trim_end_matches("; ").len());
    out
}

/// The accounts someone turned on. A hidden account is the default and goes unnamed.
fn usage_accounts(accounts: UsageAccounts) -> String {
    let mut out = String::new();
    for account in UsageAccount::ALL {
        let choice = match accounts[account] {
            Show::Hide => continue,
            Show::Auto => "shown once it has a figure",
            Show::Always => "always shown",
        };
        write!(out, "{} {choice}; ", account.label()).unwrap();
    }
    out.truncate(out.trim_end_matches("; ").len());
    out
}

enum LiveUsage {
    Absent,
    Unmeasured,
    Rows(u32),
}

/// What Rex would do with the sidebar's panes if its server restarted now.
#[derive(Debug, PartialEq)]
enum Resume {
    /// This Rex keeps no resume records.
    Unknown,
    /// A pane has not told Rex how to start it again.
    NotReported,
    /// A resume rule trusts every pane.
    Trusted,
    /// Rex's reason for not trusting a pane, such as `no_rule`.
    Untrusted(String),
}

impl Resume {
    fn parse(field: &str) -> Option<Self> {
        Some(match field {
            "-" => Self::Unknown,
            "none" => Self::NotReported,
            "trusted" => Self::Trusted,
            reason if !reason.is_empty() && reason.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_') => {
                Self::Untrusted(reason.to_owned())
            }
            _ => return None,
        })
    }

    fn report(&self, out: &mut String) {
        let line = match self {
            Self::Unknown => return,
            Self::Trusted => "Rex starts these panes again".into(),
            Self::NotReported => "shells; these panes have not told Rex how to start them again".into(),
            Self::Untrusted(reason) if reason == "no_rule" => {
                "shells; no Rex resume rule trusts these panes (see Milo's setup guide)".into()
            }
            Self::Untrusted(reason) => format!("shells; Rex does not trust these panes ({reason})"),
        };
        writeln!(out, "After a Rex restart: {line}").unwrap();
    }
}

enum LiveSidebar {
    NotObserved(&'static str),
    Restored,
    Observed {
        side: Side,
        width: f64,
        usage: LiveUsage,
        expected_rows: Option<u32>,
        usage_differs: bool,
        resume: Resume,
    },
}

impl LiveSidebar {
    fn read(saved: &Layout, executable: &Path, target: Option<&rex::Target>) -> Self {
        let Some(target) = target else {
            return Self::NotObserved("run Doctor in the Rex tab you want to check");
        };
        let Some(block) = target.block.to_str().filter(|id| id.starts_with("block:")) else {
            return Self::NotObserved("could not find this Rex tab");
        };
        let caller = format!("caller={block}");
        let lua = probe_lua(saved, executable);
        rex::diagnostic_script(target, &lua, &caller)
            .as_deref()
            .and_then(Self::parse)
            .unwrap_or(Self::NotObserved("could not read this Rex tab"))
    }

    fn parse(reply: &str) -> Option<Self> {
        let reason = match reply {
            "no_tab" => "could not find this Rex tab",
            "restored" => return Some(Self::Restored),
            "unverified" => "pane processes could not be verified; inspect them before closing any panes",
            "no_rail" => "no Milo sidebar in this tab",
            "mixed" => "Milo panes are not in one sidebar",
            "trial" => "a setup trial is active",
            "zoomed" => "unzoom this tab and try again",
            _ => {
                let mut fields = reply.split_ascii_whitespace();
                if fields.next()? != "ok" {
                    return None;
                }
                let side = match fields.next()? {
                    "l" => Side::Left,
                    "r" => Side::Right,
                    "b" => Side::Below,
                    _ => return None,
                };
                let width: f64 = fields.next()?.parse().ok()?;
                if !(width > 0.0 && width < 1.0) {
                    return None;
                }
                let usage = match fields.next()? {
                    "absent" => LiveUsage::Absent,
                    "-" => LiveUsage::Unmeasured,
                    rows => LiveUsage::Rows(rows.parse::<std::num::NonZeroU32>().ok()?.get()),
                };
                let expected_rows = match fields.next()? {
                    "-" => None,
                    rows => Some(rows.parse::<std::num::NonZeroU32>().ok()?.get()),
                };
                let usage_differs = match fields.next()? {
                    "different" if matches!(usage, LiveUsage::Rows(_)) && expected_rows.is_some() => true,
                    "ok" => false,
                    _ => return None,
                };
                let resume = Resume::parse(fields.next()?)?;
                return fields.next().is_none().then_some(Self::Observed {
                    side,
                    width,
                    usage,
                    expected_rows,
                    usage_differs,
                    resume,
                });
            }
        };
        Some(Self::NotObserved(reason))
    }
}

/// Where a rail is and how much of the tab it takes, such as "20.0% wide, left".
fn placement(side: Side, share: f64) -> String {
    let percent = share * 100.0;
    match side {
        Side::Left | Side::Right => format!("{percent:.1}% wide, {}", side.name()),
        Side::Below => format!("{percent:.1}% high, below the shell"),
    }
}

fn row_unit(rows: u32) -> &'static str {
    if rows == 1 { "row" } else { "rows" }
}

fn write_sidebar(out: &mut String, saved: &Layout, scope: Scope, live: LiveSidebar) -> bool {
    let scope = match scope {
        Scope::Global => "global default",
        Scope::Worktree => "worktree override",
    };
    let width = saved.width.parse::<f64>().unwrap_or_default();
    let has_saved_sidebar = saved.panes.contains(&true);
    if has_saved_sidebar {
        writeln!(out, "Saved sidebar: {} ({scope})", placement(saved.geometry.side, width)).unwrap();
        out.push_str("  Panes:");
        for role in saved.geometry.order.into_iter().filter(|role| saved.chosen(*role)) {
            write!(out, " {}", role.name()).unwrap();
        }
        out.push('\n');
    } else {
        writeln!(out, "Saved sidebar: none ({scope})").unwrap();
    }

    let expected_rows = match &live {
        LiveSidebar::Observed { expected_rows, .. } => *expected_rows,
        LiveSidebar::NotObserved(_) | LiveSidebar::Restored => None,
    };
    out.push_str("Saved Usage: ");
    if !saved.chosen(TabPane::Usage) {
        out.push_str("not included");
    } else if !saved.chosen(TabPane::Outline) && !saved.chosen(TabPane::History) {
        out.push_str("fills the sidebar");
    } else if saved.geometry.shares.is_some() {
        out.push_str("captured height");
        if let Some(rows) = expected_rows {
            write!(out, " (about {rows} {} here)", row_unit(rows)).unwrap();
        }
    } else {
        let saved_rows = saved.usage_rows.parse().unwrap_or_default();
        write!(out, "{} {}", saved.usage_rows, row_unit(saved_rows)).unwrap();
        if let Some(rows) = expected_rows.filter(|&rows| rows != saved_rows) {
            write!(out, " (about {rows} here)").unwrap();
        }
    }
    out.push('\n');

    let (live_side, live_width, usage_differs) = match live {
        LiveSidebar::NotObserved(reason) => {
            writeln!(out, "Live sidebar: not observed ({reason})").unwrap();
            return false;
        }
        LiveSidebar::Restored => {
            out.push_str(
                "Live sidebar: restored shells, not Milo panes.\n\
                 Finish any work in those shells, then run Milo: Arrange This Tab in Rex and confirm the rebuild.\n",
            );
            return false;
        }
        LiveSidebar::Observed { side, width, usage, usage_differs, resume, .. } => {
            writeln!(out, "Live sidebar: {}", placement(side, width)).unwrap();
            match usage {
                LiveUsage::Absent => out.push_str("Live Usage: not in this sidebar\n"),
                LiveUsage::Unmeasured => out.push_str("Live Usage: row count unavailable\n"),
                LiveUsage::Rows(rows) => {
                    writeln!(out, "Live Usage: {rows} {}", row_unit(rows)).unwrap();
                }
            }
            resume.report(out);
            (side, width, usage_differs)
        }
    };
    // A rail below the shell is sized by height and one beside it by width, so
    // their sizes are not compared: the rail is simply not where it was saved.
    if has_saved_sidebar && live_side.below() != saved.geometry.side.below() {
        out.push_str(
            "The live sidebar is not where the saved layout puts it.\n\
             Run Milo: Arrange This Tab in Rex to rebuild it as saved.\n",
        );
        return true;
    }
    // Ignore tiny changes in the width fraction that are beneath display precision.
    if has_saved_sidebar && ((width - live_width).abs() > 0.0005 || usage_differs) {
        out.push_str(
            "Sidebar sizes differ from the saved layout.\n\
             Rex's Autobalance splits can resize panes when they open or close.\n\
             If enabled, turn it off in Rex Settings → Interface → Splits & Focus.\n\
             Then close and re-add the Milo panes to apply the saved sizes.\n",
        );
        return true;
    }
    false
}

fn on(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

pub(crate) fn repair() -> Result<String, String> {
    if cfg!(windows) {
        return Err("milo doctor --repair is not supported on Windows yet.".into());
    }
    let store = store()?;
    let active = store.has_layout()?;
    if !store.listener_state_matches()? {
        return Err(LISTENER_STATE_MISMATCH.into());
    }
    if !active && !store.rex_reload_pending() {
        return Err("No managed Rex integration to repair. Run milo setup inside Rex first.".into());
    }
    let before = store.layout();
    let layout = match &before {
        Ok((layout, _)) => layout.clone(),
        // A missing loader target can be regenerated. Never replace an unreadable or edited file.
        Err(_) if read(&store.rex_file())?.is_none() => Layout::default(),
        Err(why) => return Err((*why).into()),
    };
    let saved = store.save_with(Some(&layout), None, &rex::run, |_| {
        if (!store.has_layout()? && !store.rex_reload_pending()) || store.layout() != before {
            return Err("The Rex layout changed while preparing repair. Run milo doctor again.");
        }
        Ok(())
    })?;
    check_listener(saved)?;
    if layout.enabled() {
        let file = read(&store.rex_file())?.ok_or("Rex layout is missing.")?;
        let text = std::str::from_utf8(&file.bytes).unwrap_or("");
        if launcher_matches(text, &rex_files::executable()?) != Some(true) {
            return Err(
                "Rex uses a custom launcher. Update its local milo path in rex.lua; Milo left that code alone.".into(),
            );
        }
        if actions_template_current(text).is_some()
            && rex::layout_available() != Some(true)
            && (!rex::run(&[OsStr::new("config"), OsStr::new("reload")]) || rex::layout_available() != Some(true))
        {
            return Err(
                "Rex did not load Milo's current actions. Check for actions that override Milo's in init.lua and run rex config check."
                    .into(),
            );
        }
    }
    Ok("Repaired the managed Rex integration. Your preferences were kept.".into())
}

pub(crate) fn remove() -> Result<String, String> {
    if cfg!(windows) {
        return Err("milo setup --remove is not supported on Windows yet.".into());
    }
    crate::alerts::remove()?;
    remove_from(&store()?, &rex::run)
}

fn remove_from(store: &Store, run: &RunRex<'_>) -> Result<String, String> {
    let disable = Layout { panes: [false; 3], new_tabs: false, ..Layout::default() };
    let rex = store.has_layout()?
        || store.rex_file().try_exists().map_err(|e| e.to_string())?
        || store.listener_file().try_exists().map_err(|e| e.to_string())?
        || store.rex_reload_pending()
        || lock::running(&store.state).map_err(|e| e.to_string())?;
    if rex && !store.listener_state_matches()? {
        return Err(LISTENER_STATE_MISMATCH.into());
    }
    let (claude, has_valid_note) =
        store.claude_files().map_or((Claude::Invalid, false), |files| files.status_with_ownership());
    let claude = match claude {
        Claude::On | Claude::Off | Claude::Foreign => has_valid_note.then_some(false),
        Claude::Invalid => {
            let note = read(&store.claude_note())
                .map_err(|_| "Could not verify Claude Code ownership. Check access to Milo's state directory.")?;
            if note.is_some() {
                return Err(format!(
                    "Could not remove Milo's Claude Code status line. Make sure {:?} is readable and contains valid JSON, then try again.",
                    store.claude
                ));
            }
            None
        }
        Claude::NotOwned => {
            return Err(concat!(
                "Could not verify ownership of the Milo command in Claude Code settings. ",
                "Rerun with the original XDG_STATE_HOME or remove the status line in Claude Code yourself.",
            )
            .into());
        }
    };
    if !rex && claude.is_none() {
        return Ok("No managed integration to remove. Preferences and user settings were left alone.".into());
    }
    let saved = store.save(rex.then_some(&disable), claude, run)?;
    check_listener(saved.listener)?;
    let mut message = String::from(
        "Removed managed integrations. Saved preferences, user-owned settings and open panes were left alone.",
    );
    if saved.reload_failed {
        message.push_str("\nRex was not reloaded. Restart Rex or run milo setup --repair to unload Milo's actions.");
    }
    Ok(message)
}

fn check_listener(result: Saved) -> Result<(), String> {
    match result {
        Saved::Ready => Ok(()),
        Saved::ListenerDidNotStart => Err("Settings saved, but the listener did not start. Run milo doctor.".into()),
        Saved::ListenerDidNotStop => {
            Err("Settings saved, but the listener did not stop. Run milo listen --stop.".into())
        }
    }
}

#[cfg(test)]
pub(crate) fn wait_ready(fd: Option<RawFd>) {
    let mut poll = [crate::sys::pollfd {
        fd: fd.expect("diagnostics should have a wake pipe"),
        events: crate::sys::POLLIN,
        revents: 0,
    }];
    assert_eq!(crate::term::wait_ready(&mut poll, 5_000), 1, "diagnostics did not complete");
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::fixture::Fixture;

    fn fixture_store(fixture: &Fixture) -> Store {
        Store {
            init: fixture.root.join("init.lua"),
            config: fixture.root.join("config"),
            state: fixture.root.join("state"),
            claude: fixture.root.join("settings.json"),
            claude_state: None,
        }
    }

    #[test]
    fn doctor_reports_optional_markdown_preview_without_starting_it() {
        let mut report = String::new();
        write_markdown_preview(&mut report, Ok(None), false);
        assert!(report.contains("optional tkmp not found on a safe PATH."), "{report}");
        assert!(report.contains("add its absolute directory to PATH"), "{report}");
        assert!(report.contains("Open Milo in a local Rex pane"), "{report}");

        report.clear();
        let path = Path::new("/trusted path/bin/tkmp");
        write_markdown_preview(&mut report, Ok(Some(path)), true);
        assert_eq!(report, format!("Markdown preview: optional tkmp found at {path:?}.\n"));

        report.clear();
        write_markdown_preview(&mut report, Err("unknown worktree"), true);
        assert!(report.contains("optional tkmp was not checked"), "{report}");
    }

    #[test]
    fn doctor_still_recommends_repair_when_the_active_loader_target_is_missing() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        let marker = std::str::from_utf8(rex_files::MANAGED).unwrap();
        let contents = format!("{marker}\n{}\n", rex_files::loader(&store.rex_file()));
        std::fs::write(&store.init, &contents).unwrap();

        let report = report_for(&store, Some(&fixture.root)).unwrap();
        assert!(report.contains("Rex: Could not read the saved Rex layout."), "{report}");
        assert!(report.contains("run milo setup --repair"), "{report}");
        assert!(!report.contains("Saved layout profile"), "{report}");
        assert_eq!(std::fs::read_to_string(store.init).unwrap(), contents);
    }

    #[test]
    fn doctor_separates_managed_templates_on_disk_from_loaded_actions() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        store.save(Some(&Layout::default()), None, &|_| true).unwrap();
        let executable = rex_files::executable().unwrap();
        let actions_path = store.rex_file();
        let listener_path = store.listener_file();
        let current_actions = std::fs::read_to_string(&actions_path).unwrap();
        let current_listener = std::fs::read_to_string(&listener_path).unwrap();
        let check = |available: Option<bool>| {
            let mut report = String::new();
            let mut health = Health::Good;
            let actions = available.map_or(ServerActions::Dormant, ServerActions::Answered);
            write_rex_installation(&mut report, &mut health, &store, &executable, actions).unwrap();
            (report, health)
        };

        let (report, health) = check(Some(false));
        assert!(report.contains("Rex actions file (rex.lua): current"), "{report}");
        assert!(report.contains("Rex listener file (listener.lua): current"), "{report}");
        assert!(report.contains("Server actions: not current"), "{report}");
        assert!(matches!(health, Health::Issue(_)));

        // A server Doctor may not start is not a fault, and no advice is given that would start it.
        let (report, health) = check(None);
        assert!(report.contains("Server actions: not checked; the Rex server is not running\n"), "{report}");
        assert!(!report.contains("whoami") && matches!(health, Health::Good), "{report}");

        let before = current_listener.strip_suffix(include_str!("listener.lua")).unwrap();
        let old_listener = format!("{before}{}", include_str!("listener_0_1_2.lua"));
        std::fs::write(&listener_path, &old_listener).unwrap();
        let (report, health) = check(Some(true));
        assert!(report.contains("Rex listener file (listener.lua): out of date"), "{report}");
        assert!(report.contains("Server actions: loaded"), "{report}");
        assert!(matches!(health, Health::Issue(_)));
        assert_eq!(std::fs::read_to_string(&listener_path).unwrap(), old_listener);

        let custom_actions = current_actions + "\n-- my own Rex actions\n";
        let custom_listener = old_listener + "\n-- my own listener\n";
        std::fs::write(&actions_path, &custom_actions).unwrap();
        std::fs::write(&listener_path, &custom_listener).unwrap();
        let (report, health) = check(Some(false));
        assert!(report.contains("Rex actions file (rex.lua): custom; left alone"), "{report}");
        assert!(report.contains("Rex listener file (listener.lua): custom; left alone"), "{report}");
        assert!(report.contains("Server actions: not all Milo actions are loaded"), "{report}");
        assert!(!report.contains("repair"), "{report}");
        assert!(matches!(health, Health::Warning(_)));
        assert_eq!(std::fs::read_to_string(&actions_path).unwrap(), custom_actions);
        assert_eq!(std::fs::read_to_string(&listener_path).unwrap(), custom_listener);
    }

    #[test]
    fn doctor_names_a_usage_tool_only_when_a_choice_was_made_for_it() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        let report = report_for(&store, Some(&fixture.root)).unwrap();
        assert!(report.contains("\n  Usage tools: automatic\n"), "{report}");
        assert!(!report.contains("OpenCode") && !report.contains("limits:"), "{report}");

        let mut tools = UsageTools::default();
        tools[UsageTool::OpenCode] = Show::Hide;
        assert_eq!(usage_tools(tools), "OpenCode hidden; others automatic");
        tools[UsageTool::Codex] = Show::Always;
        tools[UsageTool::Claude] = Show::Always;
        assert_eq!(usage_tools(tools), "Codex always shown; Claude Code always shown; OpenCode hidden");
    }

    #[test]
    fn removal_reports_that_rex_was_not_reloaded() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        store.save(Some(&Layout::default()), None, &|_| true).unwrap();
        let message = remove_from(&store, &|_| false).unwrap();
        assert!(message.contains("Removed managed integrations"));
        assert!(message.contains("Rex was not reloaded"));
        assert!(!store.init.exists());
    }

    #[test]
    fn removal_clears_a_stale_claude_note_when_the_status_line_is_absent() {
        let kept = b"{\n  \"keep\" : [1, 2]\n}\n";
        for settings in [None, Some(kept.as_slice())] {
            let fixture = Fixture::folder();
            let store = fixture_store(&fixture);
            let no_rex = |_: &[&OsStr]| panic!("Claude settings do not need Rex");
            store.save(None, Some(true), &no_rex).unwrap();
            if let Some(settings) = settings {
                std::fs::write(&store.claude, settings).unwrap();
            } else {
                std::fs::remove_file(&store.claude).unwrap();
            }
            let before = read(&store.claude).unwrap();

            assert!(remove_from(&store, &no_rex).unwrap().contains("Removed managed integrations"));
            assert!(!store.claude_note().exists());
            assert!(read(&store.claude).unwrap() == before);
            assert!(remove_from(&store, &no_rex).unwrap().contains("No managed integration"));
        }
    }

    #[test]
    fn removal_clears_only_the_active_profiles_stale_claude_note() {
        let fixture = Fixture::folder();
        let default = fixture_store(&fixture);
        let active = Store {
            claude: fixture.root.join("alternate/settings.json"),
            claude_state: Some(default.state.join("alternate")),
            ..default.clone()
        };
        let no_rex = |_: &[&OsStr]| panic!("Claude settings do not need Rex");
        for store in [&default, &active] {
            store.save(None, Some(true), &no_rex).unwrap();
        }
        let foreign = "{\r\n   \"statusLine\": {\"type\":\"command\",\"command\":\"my-status\"}, \"keep\" : 7\r\n}\r\n";
        std::fs::write(&active.claude, foreign).unwrap();
        let default_settings = std::fs::read(&default.claude).unwrap();
        let default_note = std::fs::read(default.claude_note()).unwrap();

        assert!(remove_from(&active, &no_rex).unwrap().contains("Removed managed integrations"));
        assert!(!active.claude_note().exists());
        assert_eq!(std::fs::read_to_string(&active.claude).unwrap(), foreign);
        assert_eq!(std::fs::read(&default.claude).unwrap(), default_settings);
        assert_eq!(std::fs::read(default.claude_note()).unwrap(), default_note);
    }

    #[test]
    fn removal_leaves_an_unrecognized_claude_note_alone() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        let no_rex = |_: &[&OsStr]| panic!("Claude settings do not need Rex");
        let foreign = br#"{"statusLine":{"type":"command","command":"my-status"}}"#;
        std::fs::write(&store.claude, foreign).unwrap();
        std::fs::create_dir_all(&store.state).unwrap();
        let changed = b"updated\nmy-status";
        std::fs::write(store.claude_note(), changed).unwrap();

        assert!(remove_from(&store, &no_rex).unwrap().contains("No managed integration"));
        assert_eq!(std::fs::read(store.claude_note()).unwrap(), changed);
        assert_eq!(std::fs::read(&store.claude).unwrap(), foreign);
    }

    #[test]
    fn invalid_claude_settings_block_removal_only_if_milo_might_own_the_status_line() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        let run = |_: &[&OsStr]| panic!("Claude settings do not need Rex");
        store.save(None, Some(true), &run).unwrap();
        let valid = std::fs::read_to_string(&store.claude).unwrap();
        let invalid = format!("{valid}{{");
        std::fs::write(&store.claude, &invalid).unwrap();
        let note = store.claude_note();

        let error = remove_from(&store, &run).unwrap_err();
        assert!(error.contains("Could not remove Milo's Claude Code status line"));
        assert_eq!(std::fs::read_to_string(&store.claude).unwrap(), invalid);
        assert!(note.exists());

        std::fs::remove_file(&note).unwrap();
        assert!(remove_from(&store, &run).unwrap().contains("No managed integration"));
        assert_eq!(std::fs::read_to_string(&store.claude).unwrap(), invalid);
    }

    #[test]
    fn doctor_names_the_state_directory_when_claude_ownership_cannot_be_read() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        std::fs::write(&store.claude, b"{}").unwrap();
        std::fs::create_dir_all(store.claude_note()).unwrap(); // Not a readable note, even when run as root.

        let report = report_for(&store, None).unwrap();
        assert!(report.contains(&format!(
            "Claude status line: unknown; check the Claude Code ownership note in Milo's state directory ({:?})",
            store.state
        )));
        assert!(!report.contains("unreadable; check Claude settings"));
    }

    #[test]
    fn removal_and_repair_save_refuse_to_switch_state_directories() {
        let fixture = Fixture::folder();
        let installed = fixture_store(&fixture);
        installed.save(Some(&Layout::default()), Some(true), &|_| true).unwrap();
        let elsewhere = Store { state: fixture.root.join("elsewhere/milo"), ..installed.clone() };
        let not_rex = |_: &[&OsStr]| panic!("the XDG mismatch must be detected before invoking Rex");

        assert_eq!(remove_from(&elsewhere, &not_rex).unwrap_err(), LISTENER_STATE_MISMATCH);
        assert_eq!(
            elsewhere.save_with(Some(&Layout::default()), None, &not_rex, |_| Ok(())).unwrap_err(),
            LISTENER_STATE_MISMATCH,
        );
        assert!(!elsewhere.state.parent().unwrap().exists());
        assert!(installed.has_layout().unwrap() && installed.listener_file().exists());
        assert!(installed.claude() == Claude::On);
        remove_from(&installed, &|_| true).unwrap();
        assert!(!installed.has_layout().unwrap() && !installed.listener_file().exists());
        assert!(installed.claude() == Claude::Off);
    }

    #[test]
    fn removal_reports_the_missing_note_for_a_claude_only_installation() {
        let fixture = Fixture::folder();
        let installed = fixture_store(&fixture);
        let not_rex = |_: &[&OsStr]| panic!("Claude settings do not need Rex");
        installed.save(None, Some(true), &not_rex).unwrap();
        let elsewhere = Store { state: fixture.root.join("elsewhere/milo"), ..installed.clone() };

        let error = remove_from(&elsewhere, &not_rex).unwrap_err();
        assert!(error.contains("original XDG_STATE_HOME"), "{error}");
        let report = report_for(&elsewhere, None).unwrap();
        assert!(report.contains("no matching ownership note"), "{report}");
        assert!(installed.claude() == Claude::On);
    }

    #[test]
    fn replacing_a_discarded_diagnostic_runs_only_the_latest_request() {
        let mut checks = Checks::default();
        let (release, gate) = mpsc::channel();
        checks
            .start(move || {
                gate.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
                Ok("abandoned".into())
            })
            .unwrap();
        checks.discard();
        assert!(!checks.checking());

        let (cancelled, was_cancelled) = mpsc::channel();
        checks
            .start(move || {
                cancelled.send(()).unwrap();
                Ok(String::new())
            })
            .unwrap();
        checks.discard();
        assert_eq!(was_cancelled.try_recv(), Err(TryRecvError::Disconnected));

        let (started, did_start) = mpsc::channel();
        checks
            .start(move || {
                started.send(()).unwrap();
                Ok("fresh".into())
            })
            .unwrap();
        checks.start(|| panic!("refresh should reuse the queued check")).unwrap();
        assert!(checks.checking());
        assert_eq!(did_start.try_recv(), Err(TryRecvError::Empty));
        assert!(checks.collect().is_none());

        release.send(()).unwrap();
        wait_ready(checks.fd());
        assert!(checks.collect().is_none(), "the previous screen's result must not be shown");
        wait_ready(checks.fd());
        assert_eq!(checks.collect(), Some(Ok("fresh".into())));
        assert!(did_start.try_recv().is_ok());
        assert!(!checks.checking());
        assert!(checks.fd().is_none());
    }

    fn sidebar(saved: &Layout, scope: Scope, response: &str) -> String {
        let mut report = String::new();
        write_sidebar(&mut report, saved, scope, LiveSidebar::parse(response).unwrap());
        report
    }

    #[test]
    fn doctor_compares_width_and_usage_against_the_effective_layout() {
        let saved = Layout::default();
        let matching = sidebar(&saved, Scope::Worktree, "ok l 0.20001 2 2 ok -");
        assert!(matching.contains("Saved sidebar: 20.0% wide, left (worktree override)"));
        assert!(matching.contains("Live sidebar: 20.0% wide, left"));
        assert!(matching.contains("Saved Usage: 2 rows"));
        assert!(matching.contains("Live Usage: 2 rows"));
        assert!(!matching.contains("Autobalance"));

        let phone = Layout::phone(false);
        let below = sidebar(&phone, Scope::Global, "ok b 0.4 absent - ok -");
        assert!(below.contains("Saved sidebar: 40.0% high, below the shell (global default)"));
        assert!(below.contains("  Panes: outline\n"));
        assert!(below.contains("Live sidebar: 40.0% high, below the shell"));
        assert!(!below.contains("Autobalance"));
        // A saved rail below the shell and a live one beside it, or the reverse,
        // differ in where they are, not in size, whatever their shares.
        for (saved, reply) in [(&phone, "ok l 0.4 absent - ok -"), (&phone, "ok r 0.2 absent - ok -")] {
            let moved = sidebar(saved, Scope::Global, reply);
            assert!(moved.contains("not where the saved layout puts it"), "{moved}");
            assert!(!moved.contains("Autobalance"), "{moved}");
        }

        for reply in ["ok r 0.33 2 2 ok -", "ok l 0.2 10 2 different -"] {
            let different = sidebar(&saved, Scope::Global, reply);
            assert!(different.contains("global default"));
            assert!(different.contains("Autobalance splits can resize panes"));
            assert!(different.contains("Interface → Splits & Focus"));
        }
    }

    #[test]
    fn doctor_does_not_infer_dimensions_when_the_sidebar_or_size_is_missing() {
        let saved = Layout::default();
        for response in ["no_tab", "no_rail", "mixed", "trial", "zoomed"] {
            let report = sidebar(&saved, Scope::Global, response);
            assert!(report.contains("Live sidebar: not observed"));
            assert!(!report.contains("Autobalance"));
        }

        let no_usage = sidebar(&saved, Scope::Global, "ok l 0.2 absent - ok -");
        assert!(no_usage.contains("Live Usage: not in this sidebar"));
        let no_size = sidebar(&saved, Scope::Global, "ok l 0.2 - - ok -");
        assert!(no_size.contains("Live Usage: row count unavailable"));
        assert!(!no_usage.contains("Autobalance"));
        assert!(!no_size.contains("Autobalance"));
    }

    #[test]
    fn doctor_distinguishes_restored_shells_from_an_unverified_sidebar() {
        let saved = Layout::default();
        let restored = sidebar(&saved, Scope::Global, "restored");
        assert!(restored.contains("Live sidebar: restored shells, not Milo panes."));
        assert!(restored.contains("Milo: Arrange This Tab in Rex and confirm the rebuild."));
        assert!(!restored.contains("Autobalance"));
        let unknown = sidebar(&saved, Scope::Global, "unverified");
        assert!(unknown.contains("pane processes could not be verified"));
        assert!(!unknown.contains("confirm the rebuild"));
    }

    #[test]
    fn doctor_says_what_a_rex_restart_would_do_to_the_sidebar() {
        let saved = Layout::default();
        let line = |resume: &str| {
            let report = sidebar(&saved, Scope::Global, &format!("ok l 0.2 2 2 ok {resume}"));
            report.lines().find_map(|line| line.strip_prefix("After a Rex restart: ")).map(str::to_owned)
        };
        assert_eq!(line("-"), None, "a Rex without resume records gets no line");
        assert_eq!(line("trusted").as_deref(), Some("Rex starts these panes again"));
        assert!(line("none").unwrap().contains("have not told Rex"));
        assert!(line("no_rule").unwrap().contains("no Rex resume rule trusts these panes"));
        assert!(line("program_differs").unwrap().contains("(program_differs)"));
        for reply in ["ok l 0.2 2 2 ok", "ok l 0.2 2 2 ok Trusted", "ok l 0.2 2 2 ok no-rule", "ok l 0.2 2 2 ok - x"] {
            assert!(LiveSidebar::parse(reply).is_none(), "{reply}");
        }
    }

    #[test]
    fn doctor_describes_proportional_usage_without_showing_a_stale_row_setting() {
        let mut saved = Layout::default();
        saved.geometry.shares = Some([500_000, 250_000, 250_000]);
        let report = sidebar(&saved, Scope::Global, "ok l 0.2 10 10 ok -");
        assert!(report.contains("Saved Usage: captured height (about 10 rows here)"));
        assert!(!report.contains("Saved Usage: 2 rows"));

        saved.panes = [false, false, true];
        let report = sidebar(&saved, Scope::Global, "ok l 0.2 40 - ok -");
        assert!(report.contains("Saved Usage: fills the sidebar"));
        assert!(!report.contains("Autobalance"));
    }

    fn found(sqlite: Option<Option<&str>>, curl: bool) -> usage::Programs {
        usage::Programs {
            sqlite_at: "/usr/bin/sqlite3".into(),
            sqlite: sqlite.map(|version| version.map(str::to_owned)),
            curl_at: "/usr/bin/curl".into(),
            curl,
        }
    }

    #[test]
    fn doctor_names_each_program_milo_runs_and_what_a_missing_or_old_one_costs() {
        assert_eq!(
            programs(Some("2.43.0"), found(Some(Some("3.45.1")), true)),
            ["Git: 2.43.0", "SQLite: 3.45.1 at /usr/bin/sqlite3", "curl: /usr/bin/curl"]
        );
        let missing = programs(None, found(None, false));
        assert!(missing[0].starts_with("Git: could not be run.") && missing[0].contains("Git 2.31 or later"));
        assert_eq!(
            missing[1],
            "SQLite: /usr/bin/sqlite3 not found. OpenCode and OMP usage need SQLite 3.37 or later there."
        );
        assert_eq!(missing[2], "curl: /usr/bin/curl not found. Alerts and account usage need curl there.");
        // The newest releases measured to fail, as Debian 11 and Rocky Linux 9 ship them.
        let old = programs(Some("2.30.6"), found(Some(Some("3.34.1")), true));
        assert!(old[0].starts_with("Git: 2.30.6, older than 2.31"));
        assert!(old[1].starts_with("SQLite: 3.34.1 at /usr/bin/sqlite3, older than 3.37"));
        let silent = programs(Some("2.31.0"), found(Some(None), true));
        assert_eq!(silent[0], "Git: 2.31.0");
        assert!(silent[1].starts_with("SQLite: /usr/bin/sqlite3 reported no version."));
    }

    #[test]
    fn only_a_version_known_to_be_below_the_minimum_counts_as_old() {
        for (version, old) in [
            ("2.30.6", true),
            ("1.99", true),
            ("2.31", false),
            ("2.32.7", false),
            ("3.0", false),
            ("2", false),
            ("x.y", false),
        ] {
            assert_eq!(older(version, GIT_MINIMUM), old, "{version}");
        }
        assert!(older("3.36.0", SQLITE_MINIMUM));
        assert!(!older("3.37.2", SQLITE_MINIMUM));
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use crate::fixture::Fixture;

    fn fixture_store(fixture: &Fixture) -> Store {
        Store {
            init: fixture.root.join("init.lua"),
            config: fixture.root.join("config"),
            state: fixture.root.join("state"),
            claude: fixture.root.join("claude.json"),
            claude_state: None,
        }
    }

    #[test]
    fn doctor_names_what_is_not_supported_and_reports_no_missing_rex_piece_as_a_problem() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        std::fs::write(&store.init, "-- Rex settings Milo does not manage\n").unwrap();
        let (command, program) = (rex::CommandReport::Unavailable, rex::program::Search::default());
        let host = Host {
            name: "studio".into(),
            rex: None,
            dormant: false,
            command,
            program,
            forwarded: false,
            restart: None,
        };
        let (report, health, _) =
            report_with_worktree(&store, Ok(Some(&fixture.root)), None, Some(&host), None).unwrap();
        assert!(
            report.starts_with(
                "Milo doctor\nHost: studio\nManaged Rex panes: not supported on Windows; standalone panes are available\nWorktree: "
            ),
            "{report}"
        );
        assert!(
            report.contains("\nMarkdown preview: built into the Reader; the separate preview pane needs Rex and is not supported on Windows yet.\nPreferences: built-in defaults\n"),
            "{report}"
        );
        assert!(
            report.ends_with(
                "\nSaved sidebar: none saved\n\
                 Rex integration: not supported on Windows yet; the panes work on their own.\n\
                 Layout listener: not supported on Windows yet\n\
                 Discord presence: not supported on Windows yet\n\
                 Claude status line: not installed"
            ),
            "{report}"
        );
        for fragment in ["tkmp", "milo setup", "Rex launcher", "Rex actions", "Server actions", "Rex tab titles"] {
            assert!(!report.contains(fragment), "{fragment}: {report}");
        }
        assert!(matches!(health, Health::Good));
        assert!(!store.config.exists() && !store.state.exists(), "doctor wrote into Milo's folders");
    }

    #[test]
    fn doctor_does_not_hide_a_saved_layout_that_cannot_be_read() {
        let fixture = Fixture::folder();
        let store = fixture_store(&fixture);
        std::fs::create_dir(&store.config).unwrap();
        let path = store.config.join("layouts");
        std::fs::write(&path, "Keep this").unwrap();
        let (report, health, _) = report_with_worktree(&store, Ok(Some(&fixture.root)), None, None, None).unwrap();
        assert!(report.contains(&format!("Check the directory {path:?}.")), "{report}");
        assert!(
            report.contains("Rex integration: not supported on Windows yet; the panes work on their own."),
            "{report}"
        );
        assert!(matches!(health, Health::Issue("Milo could not read your saved layout. Run milo doctor for details.")));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "Keep this");
    }
}
