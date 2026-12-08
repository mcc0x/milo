//! The local browser edits a versioned draft and applies explicit changes to global integrations.

use std::cell::Cell;
use std::fmt::{self, Display, Write as _};

use super::claude::ClaudeSnapshot;
use super::*;
use crate::host::Host;
use crate::json::{self, Value};
use crate::menubar::{self, Indicator};
use crate::preferences::{Show, UsageAccount};
use crate::rex::PaneContext;
use crate::telemetry;

const BAD_ACTION: &str = "Unknown or invalid Settings action.";
const UNAVAILABLE: &str = "That choice is unavailable in this Settings session.";
const NOT_ON_WINDOWS: &str = "Not supported on Windows yet";
const LOST_TAB: &str = "The original Rex tab is no longer available. Reopen Settings in the tab you want to change.";

impl Display for doctor::Health {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (level, note) = match self {
            Self::Good => ("good", ""),
            Self::Warning(reason) => ("warning", *reason),
            Self::Issue(reason) => ("issue", *reason),
        };
        write!(f, "{{\"level\":\"{level}\",\"note\":{}}}", Quoted(note))
    }
}

pub(crate) struct Editor {
    setup: Setup,
    panes: PaneContext,
    claude: Option<ClaudeSnapshot>,
    doctor: Option<doctor::Health>,
    version: u64,
    // A local-only browser edit can dismiss this save without hiding a later reminder.
    reopen_panes: Option<u64>,
    directory: Option<String>,
    /// The computer and Rex this editor runs on, asked when it opened and again by a health check.
    host: Option<Host>,
    /// The Discord presence choice in the state last given to the page: what a person there
    /// has seen when they ask to change it.
    presence_shown: Cell<Option<presence::Setting>>,
}

pub(crate) enum HostedSaveError {
    Stale,
    Local(String),
    Discarded { cleanup_confirmed: bool },
    Pending,
    Relay(alerts::relay::ConnectError),
}

pub(crate) enum CloseError {
    Stale,
    Trial(&'static str),
}

/// What the editor answers to a request to move settings between hosts.
pub(crate) enum TransferReply {
    /// A bundle or a preview. The editor is as it was.
    Data(String),
    /// Saved settings changed; this is the editor's new state.
    Changed(String),
    /// The draft or the saved files are not what the request was made against.
    Stale(String),
    Refused(String),
}

impl Editor {
    /// `forwarded` says the page is opened from another computer, through a Rex forward.
    pub(crate) fn open(forwarded: bool, viewers: impl FnOnce() -> Option<rex::Viewers>) -> Self {
        // Host diagnostics do not decide which tab or settings files this editor owns.
        // Read both before publishing the first state, without making one wait for the other.
        let draft = std::thread::Builder::new().spawn(Self::open_draft);
        let host = Host::probe(forwarded, viewers);
        let mut editor = match draft {
            Ok(thread) => thread.join().expect("settings startup thread panicked"),
            Err(_) => Self::open_draft(),
        };
        editor.host = host;
        editor
    }

    fn open_draft() -> Self {
        let panes = PaneContext::current();
        let store = Store::real();
        let target = panes.managed().then(rex::Target::current).flatten();
        let anchor = store.as_ref().zip(target.as_ref()).and_then(|(store, target)| store.anchor_tab(target));
        let (root, window) = if panes.managed() {
            anchor.map_or((None, None), |(window, root, _)| (root, Some(window)))
        } else {
            (crate::preferences::worktree(Path::new(".")), None)
        };
        let mut editor = Self::new(store, panes, target, root, window, rex::run);
        editor.setup.alerts = Alerts::real();
        editor.setup.refresh_alerts();
        editor.setup.presence = editor.setup.presence.take().map(presence::Control::starting_helper);
        editor
    }

    pub(crate) fn telegram_chats(&self, token: &str) -> Result<String, alerts::TelegramChatsError> {
        let alerts = self.setup.alerts.as_ref().ok_or(alerts::TelegramChatsError::Unavailable)?;
        let chats = alerts.telegram_chats(token.trim())?;
        let mut out = String::from("{\"chats\":[");
        for (index, (id, title)) in chats.iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            write!(out, "{{\"id\":\"{id}\",\"title\":{}}}", Quoted(title)).expect("writing to a string");
        }
        out.push_str("]}");
        Ok(out)
    }

    pub(crate) fn check_telegram_reconnect(&mut self) -> Result<(), String> {
        let alerts = self.setup.alerts.as_ref().ok_or(UNAVAILABLE)?;
        let result = alerts.check_telegram_reconnect();
        if result.is_err() {
            self.setup.refresh_alerts();
        }
        result
    }

    pub(crate) fn save_hosted_connection(
        &mut self,
        version: u64,
        request: &alerts::relay::ConnectionRequest<'_>,
    ) -> Result<String, HostedSaveError> {
        use HostedSaveError::{Discarded, Local, Pending, Relay, Stale};
        use alerts::HostedConnectionError;

        if version != self.version {
            return Err(Stale);
        }
        let alerts = self.setup.alerts.as_ref().ok_or_else(|| Local(UNAVAILABLE.into()))?;
        let saved = alerts.save_hosted(request);
        self.setup.refresh_alerts();
        let text = saved.map_err(|error| match error {
            HostedConnectionError::Local(error) => Local(error),
            HostedConnectionError::Discarded { cleanup_confirmed } => Discarded { cleanup_confirmed },
            HostedConnectionError::Pending => Pending,
            HostedConnectionError::Relay(error) => Relay(error),
        })?;
        self.setup.message = None;
        if let Some(line) = text.lines().next() {
            self.setup.report_text(Ok(Cow::Owned(line.to_owned())));
        }
        self.version += 1;
        Ok(self.state())
    }

    fn new(
        store: Option<Store>,
        panes: PaneContext,
        target: Option<rex::Target>,
        root: Option<PathBuf>,
        window: Option<String>,
        run: fn(&[&OsStr]) -> bool,
    ) -> Self {
        let (status, claude) = account_at(store.as_ref());
        let mut setup = Setup::new_with_claude(store, panes.managed(), target, root, run, status);
        setup.web_window = window;
        if panes == PaneContext::Standalone
            && let Err(why) = setup.reload_layout()
        {
            setup.report(Err(why));
        }
        if panes.managed() && setup.web_window.is_none() && setup.message.is_none() {
            setup.report(Err(LOST_TAB));
        }
        let directory = std::env::current_dir().ok().map(|path| path.to_string_lossy().into_owned());
        if let Err(why) = setup.reload_prefs() {
            setup.report(Err(why));
        }
        let presence_shown = Cell::new(None);
        Self {
            setup,
            panes,
            claude,
            doctor: None,
            version: 1,
            reopen_panes: None,
            directory,
            host: None,
            presence_shown,
        }
    }

    fn load_account(&mut self) {
        let (status, snapshot) = account_at(self.setup.store.as_ref());
        self.setup.claude = status;
        self.setup.show_limits = status == Claude::On;
        self.claude = snapshot;
    }

    fn layout_editable(&self) -> bool {
        self.panes != PaneContext::TerminalOnly && self.setup.saved.is_some()
    }

    fn live(&self) -> bool {
        self.panes.managed() && self.setup.web_window.is_some()
    }

    fn require_tab(&self) -> Result<(), &'static str> {
        let setup = &self.setup;
        let window = setup.web_window.as_deref().ok_or(LOST_TAB)?;
        if setup.store()?.tab_matches(setup.target()?, window) { Ok(()) } else { Err(LOST_TAB) }
    }

    fn groups(&self) -> (GroupState, GroupState, GroupState) {
        let setup = &self.setup;
        let layout_editable = self.layout_editable();
        let layout_save = layout_editable && (!setup.inside || self.live());
        let global_readable = setup.saved_global.as_ref().is_none_or(Result::is_ok);
        let preferences_editable = setup.saved_prefs.is_some();
        let account_editable = setup.claude.editable() && self.claude.is_some();
        (
            GroupState {
                scope: if setup.scope == Scope::Global { "global" } else { "worktree" },
                dirty: setup.layout_dirty(),
                editable: layout_editable,
                save_global: layout_save && global_readable,
                save_worktree: layout_save && setup.root.is_some() && !setup.only_auto_arrange_dirty(),
                inherit: layout_save && setup.scope == Scope::Worktree && global_readable && setup.trial.is_none(),
                save_account: false,
            },
            GroupState {
                scope: match setup.prefs_scope() {
                    Source::Default => "default",
                    Source::Global => "global",
                    Source::Worktree => "worktree",
                },
                dirty: setup.prefs_dirty(),
                editable: preferences_editable,
                save_global: preferences_editable,
                save_worktree: preferences_editable && setup.root.is_some(),
                inherit: preferences_editable && setup.prefs_scope() == Source::Worktree,
                save_account: false,
            },
            GroupState {
                scope: "account",
                dirty: setup.claude_dirty(),
                editable: account_editable,
                save_global: false,
                save_worktree: false,
                inherit: false,
                save_account: account_editable,
            },
        )
    }

    #[cfg(test)]
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn close(&mut self, version: u64) -> Result<(), CloseError> {
        if version != self.version {
            return Err(CloseError::Stale);
        }
        if self.setup.trial.is_some() {
            self.setup.undo().map_err(CloseError::Trial)?;
        }
        Ok(())
    }

    pub(crate) fn menu_indicator(&self) -> impl Display {
        let choice = self.setup.store.as_ref().and_then(|store| Indicator::load(&Indicator::file(&store.config)).ok());
        Optional(choice.map(|choice| Quoted(choice.value())))
    }

    pub(crate) fn state(&self) -> String {
        let setup = &self.setup;
        let layout = &setup.layout;
        let prefs = &setup.prefs;
        let [show_outline, show_history, show_usage] = layout.panes;
        let [first, second, third] = layout.geometry.order.map(TabPane::name);
        let (layout_state, prefs_state, account_state) = self.groups();
        let side = layout.geometry.side.name();
        let icons = match prefs.icons {
            IconMode::Nerd => "nerd",
            IconMode::Plain => "plain",
            IconMode::Off => "off",
        };
        let project = if prefs.project_mode == ProjectMode::Follow { "follow" } else { "pin" };
        let status = match setup.claude {
            Claude::On => "Managed by Milo",
            Claude::Off => "Not enabled",
            Claude::Foreign => "A user-managed status line is in use",
            Claude::NotOwned => "No matching ownership note; left alone",
            Claude::Invalid => "Claude Code settings could not be read",
        };
        let live = self.live();
        let trial = setup.trial.is_some();
        let capture = live && !trial && layout_state.editable;
        let try_layout = capture && layout.panes.contains(&true);
        let auto_arrange = live && layout_state.editable;
        let layout_unavailable = (self.panes == PaneContext::TerminalOnly).then_some(Quoted(UNSUPPORTED_LAYOUT));
        let root = setup.root.as_deref().map(Path::to_string_lossy);
        let [usage_codex, usage_claude, usage_opencode] = UsageTool::ALL.map(|tool| prefs.usage_tools[tool].value());
        let [usage_deepseek, usage_openrouter, usage_devin, usage_copilot] =
            UsageAccount::ALL.map(|account| prefs.usage_accounts[account].value());
        let mut out = String::with_capacity(1600);
        write!(out, concat!(
            "{{\"version\":{},\"milo_version\":\"", env!("CARGO_PKG_VERSION"), "\",",
            "\"context\":{{\"inside_rex\":{},\"worktree\":{},\"directory\":{},\"installed\":{}}},",
            "\"layout\":{{\"panes\":{{\"outline\":{},\"history\":{},\"usage\":{}}},\"side\":\"{}\",\"width\":{},",
            "\"order\":[\"{}\",\"{}\",\"{}\"],\"usage_rows\":{},\"ratios\":{},\"auto_arrange\":{}}},",
            "\"appearance\":{{\"icons\":\"{}\",\"static_marks\":{},\"text_git_marks\":{},\"file_links\":{},\"usage_large_figures\":{},",
            "\"usage_codex\":\"{}\",\"usage_claude\":\"{}\",\"usage_opencode\":\"{}\",",
            "\"usage_deepseek\":\"{}\",\"usage_openrouter\":\"{}\",\"usage_devin\":\"{}\",\"usage_copilot\":\"{}\"}},",
            "\"workflow\":{{\"project_mode\":\"{}\",\"follow_activity\":{},\"changes_only\":{},\"history_follow_new\":{},\"tab_titles\":{}}},",
            "\"menubar\":{{\"installed\":{},\"indicator\":{}}},",
            "\"account\":{{\"claude_limits\":{},\"claude_status\":{}}},",
            "\"groups\":{{\"layout\":{},\"preferences\":{},\"account\":{}}},",
            "\"capabilities\":{{\"capture\":{},\"try\":{},\"undo\":{},\"auto_arrange\":{},\"layout_unavailable\":{}}},",
            "\"dirty\":{},\"trial\":{},\"doctor\":{},\"message\":"),
            self.version, self.panes != PaneContext::Standalone, Optional(root.as_deref().map(Quoted)), Optional(self.directory.as_deref().map(Quoted)), setup.installed,
            show_outline, show_history, show_usage, side, layout.width.parse::<f64>().unwrap_or(0.2),
            first, second, third,
            layout.usage_rows.parse::<u32>().unwrap_or(super::layout::DEFAULT_USAGE_ROWS),
            Optional(layout.geometry.shares.map(Ratios)), layout.new_tabs,
            icons, prefs.static_marks, prefs.text_git_marks, prefs.file_links, prefs.usage_large_figures,
            usage_codex, usage_claude, usage_opencode,
            usage_deepseek, usage_openrouter, usage_devin, usage_copilot,
            project, prefs.follow_activity, prefs.changes_only, prefs.history_follow_new, prefs.tab_titles,
            Optional(menubar::installed()), self.menu_indicator(),
            setup.show_limits, Quoted(status), layout_state, prefs_state, account_state,
            capture, try_layout, trial, auto_arrange, Optional(layout_unavailable), setup.dirty(), trial,
            Optional(self.doctor.as_ref()),
        ).expect("writing to a string");
        if let Some((text, style)) = &setup.message {
            write!(out, "{{\"text\":{},\"error\":{}}}", Quoted(text), *style == DEL.bold())
                .expect("writing to a string");
        } else {
            out.push_str("null");
        }
        out.push_str(",\"reopen_panes\":");
        if let Some(version) = self.reopen_panes {
            write!(out, "{{\"version\":{version},\"text\":{}}}", Quoted(REOPEN_PANES)).expect("writing to a string");
        } else {
            out.push_str("null");
        }
        out.push_str(",\"host\":");
        match &self.host {
            Some(host) => host.json(&mut out),
            None => out.push_str("null"),
        }
        out.push_str(",\"alerts\":");
        match (&setup.alerts, &setup.alert_summary) {
            (Some(alerts), Some(summary)) => alerts_state(&mut out, alerts, summary),
            _ => out.push_str("null"),
        }
        out.push_str(",\"presence\":");
        // Read now, not when the editor opened: the helper's state changes on its own.
        let presence = setup.presence.as_ref().and_then(|control| control.status().ok());
        self.presence_shown.set(presence.as_ref().map(|status| status.setting));
        match presence {
            Some(status) => {
                let setting = status.setting;
                let own = setting.application.is_some();
                // An ID is text: it is too long a number for a browser to keep exact.
                write!(
                    out,
                    concat!(
                        "{{\"enabled\":{},\"details\":\"{}\",\"application_id\":{},\"official_id\":\"{}\",",
                        "\"status\":{},\"help\":{},\"public\":{{"
                    ),
                    setting.enabled,
                    setting.details.value(),
                    Optional(setting.application.map(|id| format!("\"{id}\""))),
                    presence::OFFICIAL_APPLICATION,
                    Quoted(&status.sentence()),
                    Quoted(presence::APPLICATION_HELP),
                )
                .expect("writing to a string");
                // What each choice of names would make public, to show before it is chosen.
                for (i, details) in presence::Details::ALL.into_iter().enumerate() {
                    let comma = if i == 0 { "" } else { "," };
                    write!(out, "{comma}\"{}\":{}", details.value(), Quoted(presence::public(details, own)))
                        .expect("writing to a string");
                }
                out.push_str("}}");
            }
            None => out.push_str("null"),
        }
        if cfg!(windows) {
            write!(
                out,
                ",\"unsupported\":{{\"alerts\":{0},\"presence\":{0},\"automation\":{0}}}",
                Quoted(NOT_ON_WINDOWS)
            )
            .expect("writing to a string");
        }
        // Whether an import is kept that the page can offer to take back.
        let undo = setup.store.as_ref().is_some_and(|store| transfer::undo_available(&store.state));
        write!(out, ",\"transfer\":{{\"undo\":{undo}}},\"telemetry\":{}}}", Optional(telemetry_state()))
            .expect("writing to a string");
        out
    }

    pub(crate) fn action(&mut self, body: &[u8]) -> Result<String, String> {
        let (version, action) = Action::parse(body).ok_or(BAD_ACTION)?;
        if version != self.version {
            return Err("This draft changed in another browser request. Reload the editor state and try again.".into());
        }
        let message = self.apply(action)?;
        self.setup.message = None;
        if let Some(message) = message {
            self.setup.report_text(message.map_err(Cow::Borrowed));
        }
        self.version += 1;
        Ok(self.state())
    }

    fn apply(&mut self, action: Action) -> Result<Option<SaveNotice>, String> {
        let (layout, preferences, account) = self.groups();
        let notice = match action {
            Action::Set(edit) => {
                let editable = match edit.group() {
                    Group::Layout => layout.editable,
                    Group::Preferences => preferences.editable,
                    Group::Account => account.editable,
                    Group::All => unreachable!("edits affect one group"),
                };
                if !editable || (matches!(edit, Edit::AutoArrange(_)) && !self.live()) {
                    return Err(UNAVAILABLE.into());
                }
                edit.apply(&mut self.setup);
                self.reopen_panes = None;
                None
            }
            Action::Discard(group) => {
                self.discard(group)?;
                self.reopen_panes = None;
                Some(Ok("Draft changes discarded. Saved settings were left alone.".into()))
            }
            Action::Save(Group::Layout, WriteScope::Global) if layout.save_global => {
                Some(self.save_layout(Scope::Global)?)
            }
            Action::Save(Group::Layout, WriteScope::Worktree) if layout.save_worktree => {
                Some(self.save_layout(Scope::Worktree)?)
            }
            Action::Save(Group::Preferences, WriteScope::Global) if preferences.save_global => {
                Some(self.save_preferences(Scope::Global)?)
            }
            Action::Save(Group::Preferences, WriteScope::Worktree) if preferences.save_worktree => {
                Some(self.save_preferences(Scope::Worktree)?)
            }
            Action::Save(Group::Account, WriteScope::Account) if account.save_account => Some(self.save_account()?),
            Action::Inherit(Group::Layout) if layout.inherit => Some(self.inherit_layout()?),
            Action::Inherit(Group::Preferences) if preferences.inherit => Some(self.inherit_preferences()?),
            Action::Capture if self.live() && layout.editable && self.setup.trial.is_none() => {
                let message = self.setup.capture()?;
                self.reopen_panes = None;
                Some(Ok(message.into()))
            }
            Action::Try if self.live() && layout.editable => {
                self.setup.try_layout()?;
                self.doctor = None;
                let message = if self.setup.trial.as_ref().is_some_and(|(trial, _)| trial.temporary()) {
                    "Previewing a temporary rail in the original Rex tab. Existing panes are untouched."
                } else {
                    "Trying this layout in the original Rex tab. Nothing was saved."
                };
                Some(Ok(message.into()))
            }
            Action::Undo if self.setup.trial.is_some() => {
                let message = self.setup.undo()?;
                self.doctor = None;
                Some(Ok(message.into()))
            }
            Action::Doctor => {
                self.doctor = None;
                if let Some(host) = &self.host {
                    self.host = Host::probe(host.forwarded, rex::viewers);
                }
                let setup = &self.setup;
                let target = if setup.inside { self.require_tab().map(|()| setup.target.as_ref()) } else { Ok(None) };
                let health =
                    doctor::health_anchored(setup.store()?, setup.root.as_deref(), target, self.host.as_ref())?;
                self.doctor = Some(health);
                None
            }
            Action::Presence(edit) if self.setup.presence.is_some() => {
                // One global choice, saved at once like the menu app, and no part of a draft.
                let result = match edit {
                    // Whatever was saved elsewhere since the page last had its state, the
                    // person there has not seen what it would make public.
                    Some(change) => self.setup.change_shown_presence(change, self.presence_shown.get()),
                    None => self.setup.disable_presence(),
                };
                Some(result.map(Cow::Owned))
            }
            Action::Menubar(action) if menubar::installed().is_some() => {
                // Install also opens an existing app, replacing it only when the bundled copy differs.
                return menubar::run(action).map(|text| Some(Ok(text.into())));
            }
            Action::MenubarIndicator(indicator) if menubar::installed().is_some() => {
                // An explicit choice can repair a malformed file without saving any draft.
                Some(Ok(indicator.save(&self.setup.store()?.config)?.into()))
            }
            Action::Alerts(change) => {
                // Like the menu app, alert choices are saved at once and are no part of the draft.
                let result = change.apply(self.setup.alerts.as_ref().ok_or(UNAVAILABLE)?);
                self.setup.refresh_alerts();
                // The page shows what is sent beside the controls; the notice says what happened.
                return result.map(|text| text.lines().next().map(|line| Ok(line.to_owned().into())));
            }
            Action::Telemetry(enabled) => {
                let config = crate::paths::config_dir().ok_or(UNAVAILABLE)?;
                telemetry::set_enabled(&config, enabled)
                    .map_err(|_| "Could not save your anonymous usage counts preference.")?;
                Some(Ok("Anonymous usage counts preference saved.".into()))
            }
            _ => return Err(UNAVAILABLE.into()),
        };
        Ok(notice)
    }

    fn discard(&mut self, group: Group) -> Result<(), &'static str> {
        let setup = &mut self.setup;
        // Read before changing anything, so an unreadable file leaves the draft and its snapshot as they were.
        let saved_prefs = if matches!(group, Group::Preferences | Group::All) {
            Some(PreferenceSnapshot::load(&setup.store()?.config, setup.root.as_deref()).map_err(|_| PREFS_READ)?)
        } else {
            None
        };
        if matches!(group, Group::Layout | Group::All) {
            if setup.trial.is_some() {
                setup.undo()?;
                self.doctor = None;
            }
            if let Some(saved) = &setup.saved {
                setup.layout.clone_from(saved);
            }
        }
        if let Some(saved) = saved_prefs {
            setup.prefs = saved.prefs;
            setup.saved_prefs = Some(saved);
        }
        if matches!(group, Group::Account | Group::All) {
            setup.show_limits = setup.claude == Claude::On;
        }
        Ok(())
    }

    fn save_layout(&mut self, scope: Scope) -> Result<SaveNotice, &'static str> {
        let inside = self.setup.inside;
        if inside {
            self.require_tab()?;
        } else if !self.setup.layout_dirty() {
            return Ok(Ok("No layout changes to save.".into()));
        }
        let notice = self.setup.persist_layout(scope, inside)?;
        self.doctor = None;
        Ok(notice)
    }

    fn inherit_layout(&mut self) -> Result<SaveNotice, &'static str> {
        if self.setup.inside {
            self.require_tab()?;
        }
        let notice = self.setup.inherit_layout()?;
        self.doctor = None;
        Ok(notice)
    }

    fn save_preferences(&mut self, scope: Scope) -> Result<SaveNotice, &'static str> {
        if !self.setup.prefs_dirty() {
            return Ok(Ok(NO_PREFS_CHANGES.into()));
        }
        let result = self.setup.persist_prefs(scope)?;
        Ok(self.finish_preferences(result))
    }

    fn inherit_preferences(&mut self) -> Result<SaveNotice, &'static str> {
        let result = self.setup.inherit_prefs()?;
        Ok(self.finish_preferences(result))
    }

    fn finish_preferences(&mut self, result: PreferenceSave) -> SaveNotice {
        self.doctor = None;
        self.reopen_panes = None;
        result.map(|feedback| {
            self.reopen_panes = feedback.reopen.then_some(self.version + 1);
            feedback.text
        })
    }

    fn save_account(&mut self) -> Result<SaveNotice, &'static str> {
        let setup = &self.setup;
        if !setup.claude_dirty() {
            return Ok(Ok("No Claude Code changes to save.".into()));
        }
        let expected = self.claude.as_ref().ok_or(UNAVAILABLE)?;
        setup.store()?.save_claude_draft(setup.show_limits, expected)?;
        self.doctor = None;
        self.load_account();
        Ok(self.setup.claude_save_feedback().map(Cow::Borrowed))
    }

    /// Exports chosen settings, previews an import, applies it, or takes the last one back.
    pub(crate) fn transfer(&mut self, body: &[u8]) -> TransferReply {
        use TransferReply::{Changed, Data, Refused, Stale};
        const DRAFT_OPEN: &str = "Save or discard your unsaved changes first, so an import does not replace them.";
        const STALE_DRAFT: &str = "The editor changed in another request. Reload it and try again.";

        let Some(request) = Value::parse(body) else { return Refused(BAD_ACTION.into()) };
        let [action, groups, scope, bundle, here, basis, version] =
            request.fields(["action", "groups", "scope", "bundle", "here", "basis", "version"]);
        let Some(action) = action.and_then(|action| action.string(8)) else { return Refused(BAD_ACTION.into()) };
        let Some(store) = self.setup.store.clone() else { return Refused(UNAVAILABLE.into()) };
        let home = paths::home();
        let root = self.setup.root.clone();
        let place = transfer::Place {
            config: &store.config,
            state: &store.state,
            home: home.as_deref(),
            worktree: root.as_deref(),
        };
        // A project of the bundle goes to this editor's worktree only when the page says which.
        let maps = || -> Result<Vec<(String, PathBuf)>, String> {
            let Some(name) = here.filter(|here| !here.null()) else { return Ok(Vec::new()) };
            let name = name.string(128).ok_or(BAD_ACTION)?.into_owned();
            let root = root.clone().ok_or("Open Settings from a Git worktree to apply a project's settings to it.")?;
            Ok(vec![(name, root)])
        };
        let plan = || -> Result<(transfer::Plan, String), String> {
            let bundle = bundle.and_then(|bundle| bundle.string(transfer::BUNDLE_LIMIT)).ok_or(BAD_ACTION)?;
            let plan = transfer::plan(&place, &bundle, &maps()?)?;
            let basis = plan.basis()?;
            Ok((plan, basis))
        };
        let current = |editor: &Self| version.and_then(Value::unsigned) == Some(editor.version);
        let result = match action.as_ref() {
            "export" => {
                let chosen: Option<Vec<transfer::Group>> = groups
                    .and_then(Value::elements)
                    .and_then(|names| names.map(|name| transfer::Group::parse(&name.string(16)?)).collect());
                let scopes = scope.and_then(|scope| transfer::Scopes::parse(&scope.string(8)?));
                let (Some(chosen), Some(scopes)) = (chosen, scopes) else { return Refused(BAD_ACTION.into()) };
                return match transfer::export(&place, &chosen, scopes) {
                    Ok(bundle) => Data(format!("{{\"bundle\":{}}}", Quoted(&bundle))),
                    Err(why) => Refused(why),
                };
            }
            "preview" => {
                return match plan() {
                    Ok((plan, basis)) => Data(plan.json(&basis)),
                    Err(why) => Refused(why),
                };
            }
            "apply" => {
                if !current(self) {
                    return Stale(STALE_DRAFT.into());
                }
                if self.setup.dirty() || self.setup.trial.is_some() {
                    return Refused(DRAFT_OPEN.into());
                }
                let (plan, basis_now) = match plan() {
                    Ok(plan) => plan,
                    Err(why) => return Refused(why),
                };
                let reviewed = basis.and_then(|basis| basis.string(16));
                if reviewed.as_deref() != Some(basis_now.as_str()) {
                    return Stale(transfer::STALE.into());
                }
                let repair = plan.repair;
                transfer::apply(&place, plan).map(|count| {
                    let settings = if count == 1 { "1 setting".to_owned() } else { format!("{count} settings") };
                    let mut text = format!("Imported {settings}. Undo is in Hosts if you change your mind.");
                    if repair {
                        text = format!("{text} {}", transfer::REPAIR_FOR_BELOW);
                    }
                    text
                })
            }
            "undo" => {
                if !current(self) {
                    return Stale(STALE_DRAFT.into());
                }
                if self.setup.dirty() || self.setup.trial.is_some() {
                    return Refused(DRAFT_OPEN.into());
                }
                transfer::undo(&place).map(|_| "The last import was taken back.".to_owned())
            }
            _ => return Refused(BAD_ACTION.into()),
        };
        match result {
            Ok(text) => {
                // The saved files changed underneath the draft, which was clean.
                let reloaded = self.setup.reload_prefs().and(self.setup.reload_layout());
                self.doctor = None;
                self.reopen_panes = Some(self.version + 1);
                self.setup.message = None;
                match reloaded {
                    Ok(()) => self.setup.report_text(Ok(text.into())),
                    Err(why) => self.setup.report(Err(why)),
                }
                self.version += 1;
                Changed(self.state())
            }
            Err(why) if why == transfer::STALE => Stale(why),
            Err(why) => Refused(why),
        }
    }
}

fn telemetry_state() -> Option<String> {
    let config = crate::paths::config_dir()?;
    let enabled = telemetry::enabled(&config).ok()?;
    let status = if telemetry::suppressed() {
        "suppressed"
    } else if !enabled {
        "off"
    } else if !telemetry::configured() {
        "unconfigured"
    } else {
        "on"
    };
    Some(format!("{{\"enabled\":{enabled},\"status\":\"{status}\"}}"))
}

fn account_at(store: Option<&Store>) -> (Claude, Option<ClaudeSnapshot>) {
    store
        .and_then(|store| store.claude_snapshot().ok())
        .map_or((Claude::Invalid, None), |(status, snapshot)| (status, Some(snapshot)))
}

#[derive(Clone, Copy)]
enum Group {
    Layout,
    Preferences,
    Account,
    All,
}

enum WriteScope {
    Global,
    Worktree,
    Account,
}

enum Action {
    Set(Edit),
    Save(Group, WriteScope),
    Inherit(Group),
    Discard(Group),
    Capture,
    Try,
    Undo,
    Doctor,
    Menubar(menubar::Action),
    MenubarIndicator(Indicator),
    Alerts(AlertChange),
    /// Change Discord presence, or with `None` turn it off.
    Presence(Option<presence::Change>),
    Telemetry(bool),
}

impl Action {
    fn parse(body: &[u8]) -> Option<(u64, Self)> {
        let names = ["action", "version", "field", "value", "group", "scope"];
        let mut fields = [None; 6];
        let mut valid = true;
        json::settings_object(std::str::from_utf8(body).ok()?, |member| {
            if let Some(index) = names.iter().position(|name| member.key.is(name)) {
                valid &= fields[index].replace(member.value).is_none();
            } else {
                valid = false;
            }
        })?;
        let [Some(action), Some(version), field, value, group, scope] = fields else { return None };
        if !valid {
            return None;
        }
        let command = match [field, value, group, scope] {
            [Some(field), Some(value), None, None] if action.is("set") => Self::Set(Edit::parse(field, value)?),
            [None, None, Some(group), Some(scope)] if action.is("save") => {
                match (Group::parse(group)?, scope.string(8)?.as_ref()) {
                    (group @ (Group::Layout | Group::Preferences), "global") => Self::Save(group, WriteScope::Global),
                    (group @ (Group::Layout | Group::Preferences), "worktree") => {
                        Self::Save(group, WriteScope::Worktree)
                    }
                    (Group::Account, "account") => Self::Save(Group::Account, WriteScope::Account),
                    _ => return None,
                }
            }
            [None, None, Some(group), None] if action.is("inherit") => match Group::parse(group)? {
                group @ (Group::Layout | Group::Preferences) => Self::Inherit(group),
                _ => return None,
            },
            [None, None, Some(group), None] if action.is("discard") => Self::Discard(Group::parse(group)?),
            [None, Some(value), None, None] if action.is("menubar") => Self::Menubar(match value.string(9)?.as_ref() {
                "install" => menubar::Action::Install,
                "uninstall" => menubar::Action::Uninstall,
                _ => return None,
            }),
            [Some(field), Some(value), None, None] if action.is("menubar") && field.is("indicator") => {
                Self::MenubarIndicator(Indicator::parse(&value.string(6)?)?)
            }
            [Some(field), Some(value), None, None] if action.is("alerts") => {
                Self::Alerts(AlertChange::parse(field, value)?)
            }
            [None, Some(value), None, None] if action.is("telemetry") => Self::Telemetry(value.boolean()?),
            [None, Some(value), None, None] if action.is("presence") => {
                Self::Presence(match value.string(3)?.as_ref() {
                    "on" => Some(presence::Change::Enable),
                    "off" => None,
                    _ => return None,
                })
            }
            [Some(field), Some(value), None, None] if action.is("presence") => {
                let value = value.string(19)?;
                Self::Presence(Some(match field.string(11)?.as_ref() {
                    "details" => presence::Change::Details(presence::Details::parse(&value)?),
                    "application" if value == "official" => presence::Change::Application(None),
                    "application" => presence::Change::Application(Some(presence::application_id(&value)?)),
                    _ => return None,
                }))
            }
            [None, None, None, None] => match action.string(7)?.as_ref() {
                "capture" => Self::Capture,
                "try" => Self::Try,
                "undo" => Self::Undo,
                "doctor" => Self::Doctor,
                _ => return None,
            },
            _ => return None,
        };
        Some((version.unsigned()?, command))
    }
}

/// One change to the mirroring of Rex alerts. These actions can save manual credentials only.
enum AlertChange {
    Enable(alerts::ConsentFor, alerts::ConsentToken),
    Disable(Option<alerts::Destination>),
    EnableNotices(alerts::Destination, alerts::ConsentToken),
    DisableNotices(alerts::Destination),
    Kind(alerts::Kind, bool),
    Content(alerts::Content),
    Origin(bool),
    Telegram {
        token: String,
        chat: String,
    },
    Discord(String),
    Ntfy {
        link: String,
        token: Option<String>,
    },
    Test(Option<alerts::Destination>),
    Forget(alerts::Destination),
    ForgetTelegramLocally,
    /// Reads again whether mirroring is running and what it last noted.
    Refresh,
}

impl AlertChange {
    fn parse(field: Value<'_>, value: Value<'_>) -> Option<Self> {
        let destination = |value: Value<'_>| alerts::Destination::parse(value.string(8)?.as_ref());
        let consent = |value: Value<'_>| alerts::ConsentToken::parse(&value.string(32)?);
        Some(match field.string(32)?.as_ref() {
            "enabled" if value.boolean() == Some(false) => Self::Disable(None),
            "enabled" => {
                let [enabled, token] = value.fields(["enabled", "consent"]);
                if !enabled?.boolean()? {
                    return None;
                }
                Self::Enable(alerts::ConsentFor::All, consent(token?)?)
            }
            "forwarding" => {
                let [target, enabled, token] = value.fields(["destination", "enabled", "consent"]);
                let target = destination(target?)?;
                if enabled?.boolean()? {
                    Self::Enable(alerts::ConsentFor::Destination(target), consent(token?)?)
                } else {
                    Self::Disable(Some(target))
                }
            }
            "notices" => {
                let [target, enabled, token] = value.fields(["destination", "enabled", "consent"]);
                let target = destination(target?)?;
                if enabled?.boolean()? {
                    Self::EnableNotices(target, consent(token?)?)
                } else {
                    Self::DisableNotices(target)
                }
            }
            "content" => Self::Content(alerts::Content::parse(value.string(8)?.as_ref())?),
            "origin" => Self::Origin(value.boolean()?),
            "telegram" => {
                let [token, chat, hosted] = value.fields(["token", "chat", "hosted"]);
                if hosted.is_some() {
                    return None;
                }
                Self::Telegram { token: token?.string(128)?.into_owned(), chat: chat?.string(64)?.into_owned() }
            }
            "discord" => Self::Discord(value.string(256)?.into_owned()),
            "ntfy" => {
                let [link, token] = value.fields(["link", "token"]);
                // An empty or absent token is a topic anyone may publish to.
                let token = match token {
                    Some(token) if !token.null() => Some(token.string(128)?.trim().to_owned()),
                    _ => None,
                };
                Self::Ntfy { link: link?.string(512)?.into_owned(), token: token.filter(|token| !token.is_empty()) }
            }
            "test" => Self::Test(if value.null() { None } else { Some(destination(value)?) }),
            "forget" => Self::Forget(destination(value)?),
            "forget_local" if destination(value)? == alerts::Destination::Telegram => Self::ForgetTelegramLocally,
            "refresh" if value.null() => Self::Refresh,
            field => Self::Kind(alerts::Kind::parse(field.strip_prefix("events.")?)?, value.boolean()?),
        })
    }

    fn apply(self, alerts: &Alerts) -> Result<String, String> {
        match self {
            Self::Enable(scope, reviewed) => alerts.enable_reviewed(scope, reviewed),
            Self::Disable(None) => alerts.disable(),
            Self::Disable(Some(destination)) => alerts.set_forwarding(destination, false),
            Self::EnableNotices(destination, reviewed) => alerts.set_notices_reviewed(destination, reviewed),
            Self::DisableNotices(destination) => alerts.locked(|edit| edit.set_notices(destination, false)),
            Self::Kind(kind, on) => alerts.set_kind(kind, on),
            Self::Content(content) => alerts.set_content(content),
            Self::Origin(on) => alerts.set_origin(on),
            Self::Telegram { token, chat } => alerts.set_telegram(token.trim(), chat.trim()),
            Self::Discord(webhook) => alerts.set_discord(webhook.trim()),
            Self::Ntfy { link, token } => alerts.set_ntfy(link.trim(), token.as_deref()),
            Self::Test(Some(destination)) => alerts.test_destination(destination),
            Self::Test(None) => alerts.test(),
            Self::Forget(destination) => alerts.forget(destination),
            Self::ForgetTelegramLocally => alerts.forget_incompatible_telegram(),
            Self::Refresh => Ok(String::new()),
        }
    }
}

struct QuotedConsent(alerts::ConsentToken);

impl Display for QuotedConsent {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "\"{}\"", self.0)
    }
}

/// What the browser shows about mirroring. Whether a secret is saved, never the secret.
fn alerts_state(out: &mut String, alerts: &Alerts, summary: &alerts::Summary) {
    let settings = &summary.settings;
    let [telegram, discord, ntfy] = alerts::Destination::ALL.map(|destination| summary.saved(destination));
    let consent = |scope| Optional(summary.consent.token(scope).map(QuotedConsent));
    write!(
        out,
        concat!(
            "{{\"enabled\":{},\"running\":{},\"health\":{},\"destination\":{},\"consent\":{},",
            "\"telegram\":{{\"saved\":{},\"active\":{},\"notices\":{},\"chat\":{},\"consent\":{},\"needs_local_forget\":{}}},",
            "\"discord\":{{\"saved\":{},\"active\":{},\"notices\":{},\"consent\":{}}},",
            "\"ntfy\":{{\"saved\":{},\"active\":{},\"notices\":{},\"consent\":{}}},\"events\":{{"
        ),
        settings.enabled,
        summary.running,
        Quoted(summary.health.label()),
        Optional(settings.destination.map(|destination| Quoted(destination.name()))),
        consent(alerts::ConsentFor::All),
        telegram,
        settings.active(alerts::Destination::Telegram),
        settings.notices[alerts::Destination::Telegram as usize],
        Quoted(&settings.telegram_chat),
        consent(alerts::ConsentFor::Destination(alerts::Destination::Telegram)),
        summary.telegram_needs_local_forget,
        discord,
        settings.active(alerts::Destination::Discord),
        settings.notices[alerts::Destination::Discord as usize],
        consent(alerts::ConsentFor::Destination(alerts::Destination::Discord)),
        ntfy,
        settings.active(alerts::Destination::Ntfy),
        settings.notices[alerts::Destination::Ntfy as usize],
        consent(alerts::ConsentFor::Destination(alerts::Destination::Ntfy)),
    )
    .expect("writing to a string");
    for (index, kind) in alerts::Kind::ALL.into_iter().enumerate() {
        let comma = if index == 0 { "" } else { "," };
        write!(out, "{comma}\"{}\":{}", kind.name(), settings.mirrors(kind)).expect("writing to a string");
    }
    write!(
        out,
        "}},\"content\":\"{}\",\"origin\":{},\"place\":{},\"disclosure\":{},\"note\":{}}}",
        settings.content.name(),
        settings.origin,
        Quoted(alerts.place()),
        Quoted(&alerts::sends(settings)),
        Quoted(&summary.note),
    )
    .expect("writing to a string");
}

impl Group {
    fn parse(value: Value<'_>) -> Option<Self> {
        Some(match value.string(11)?.as_ref() {
            "layout" => Self::Layout,
            "preferences" => Self::Preferences,
            "account" => Self::Account,
            "all" => Self::All,
            _ => return None,
        })
    }
}

enum Edit {
    Pane(TabPane, bool),
    Side(Side),
    Width(f64),
    Order([TabPane; 3]),
    UsageRows(u32),
    Ratios(Option<[u32; 3]>),
    AutoArrange(bool),
    Icons(IconMode),
    StaticMarks(bool),
    TextGitMarks(bool),
    FileLinks(bool),
    UsageLargeFigures(bool),
    UsageTool(UsageTool, Show),
    UsageAccount(UsageAccount, Show),
    ProjectMode(ProjectMode),
    FollowActivity(bool),
    ChangesOnly(bool),
    HistoryFollowNew(bool),
    TabTitles(bool),
    ClaudeLimits(bool),
}

impl Edit {
    fn parse(field: Value<'_>, value: Value<'_>) -> Option<Self> {
        Some(match field.string(32)?.as_ref() {
            "layout.side" => {
                let name = value.string(5)?;
                Self::Side(Side::ALL.into_iter().find(|side| side.name() == name.as_ref())?)
            }
            "layout.width" => Self::Width(value.number().filter(|n| 0.0 < *n && *n < 1.0)?),
            "layout.order" => {
                let order = triplet(value, |value| pane_named(value.string(7)?.as_ref()))?;
                let [a, b, c] = order;
                if a == b || b == c || c == a {
                    return None;
                }
                Self::Order(order)
            }
            "layout.usage_rows" => Self::UsageRows(value.unsigned()?.try_into().ok().filter(|&rows| rows > 0)?),
            "layout.ratios" if value.null() => Self::Ratios(None),
            "layout.ratios" => {
                let ratios = triplet(value, |value| value.unsigned().filter(|n| *n <= 1_000_000)?.try_into().ok())?;
                if ratios.iter().sum::<u32>() != 1_000_000 {
                    return None;
                }
                Self::Ratios(Some(ratios))
            }
            "layout.auto_arrange" => Self::AutoArrange(value.boolean()?),
            "appearance.icons" => Self::Icons(match value.string(5)?.as_ref() {
                "nerd" => IconMode::Nerd,
                "plain" => IconMode::Plain,
                "off" => IconMode::Off,
                _ => return None,
            }),
            "appearance.static_marks" => Self::StaticMarks(value.boolean()?),
            "appearance.text_git_marks" => Self::TextGitMarks(value.boolean()?),
            "appearance.file_links" => Self::FileLinks(value.boolean()?),
            "appearance.usage_large_figures" => Self::UsageLargeFigures(value.boolean()?),
            "workflow.project_mode" => Self::ProjectMode(match value.string(6)?.as_ref() {
                "follow" => ProjectMode::Follow,
                "pin" => ProjectMode::Pin,
                _ => return None,
            }),
            "workflow.follow_activity" => Self::FollowActivity(value.boolean()?),
            "workflow.changes_only" => Self::ChangesOnly(value.boolean()?),
            "workflow.history_follow_new" => Self::HistoryFollowNew(value.boolean()?),
            "workflow.tab_titles" => Self::TabTitles(value.boolean()?),
            "account.claude_limits" => Self::ClaudeLimits(value.boolean()?),
            field if field.starts_with("appearance.usage_") => {
                let key = &field["appearance.".len()..];
                let show = || Show::parse(value.string(6)?.as_ref());
                if let Some(tool) = UsageTool::ALL.into_iter().find(|tool| tool.key() == key) {
                    Self::UsageTool(tool, show()?)
                } else {
                    let account = UsageAccount::ALL.into_iter().find(|account| account.key() == key)?;
                    Self::UsageAccount(account, show()?)
                }
            }
            field => Self::Pane(pane_named(field.strip_prefix("layout.panes.")?)?, value.boolean()?),
        })
    }

    fn group(&self) -> Group {
        match self {
            Self::Pane(..)
            | Self::Side(_)
            | Self::Width(_)
            | Self::Order(_)
            | Self::UsageRows(_)
            | Self::Ratios(_)
            | Self::AutoArrange(_) => Group::Layout,
            Self::ClaudeLimits(_) => Group::Account,
            _ => Group::Preferences,
        }
    }

    fn apply(self, setup: &mut Setup) {
        let layout = &mut setup.layout;
        let prefs = &mut setup.prefs;
        match self {
            Self::Pane(role, on) => layout.panes[role as usize] = on,
            Self::Side(side) => layout.set_side(side),
            Self::Width(width) => {
                let presets = layout.presets().map(|width| width.proportion);
                set_number(&mut layout.width, width, &presets);
            }
            Self::Order(order) => layout.geometry.order = order,
            Self::UsageRows(rows) => {
                if layout.usage_rows.parse() != Ok(rows) {
                    layout.usage_rows = rows.to_string();
                }
                layout.geometry.shares = None;
            }
            Self::Ratios(ratios) => layout.geometry.shares = ratios,
            Self::AutoArrange(on) => layout.new_tabs = on,
            Self::Icons(mode) => prefs.icons = mode,
            Self::StaticMarks(on) => prefs.static_marks = on,
            Self::TextGitMarks(on) => prefs.text_git_marks = on,
            Self::FileLinks(on) => prefs.file_links = on,
            Self::UsageLargeFigures(on) => prefs.usage_large_figures = on,
            Self::UsageTool(tool, show) => prefs.usage_tools[tool] = show,
            Self::UsageAccount(account, show) => prefs.usage_accounts[account] = show,
            Self::ProjectMode(mode) => prefs.project_mode = mode,
            Self::FollowActivity(on) => prefs.follow_activity = on,
            Self::ChangesOnly(on) => prefs.changes_only = on,
            Self::HistoryFollowNew(on) => prefs.history_follow_new = on,
            Self::TabTitles(on) => prefs.tab_titles = on,
            Self::ClaudeLimits(on) => setup.show_limits = on,
        }
    }
}

fn pane_named(name: &str) -> Option<TabPane> {
    TabPane::ALL.into_iter().find(|pane| pane.name() == name)
}

fn set_number(destination: &mut String, next: f64, presets: &[&str]) {
    if destination.parse() != Ok(next) {
        destination.clear();
        if let Some(preset) = presets.iter().find(|preset| preset.parse() == Ok(next)) {
            destination.push_str(preset);
        } else {
            write!(destination, "{next}").expect("writing to a string");
        }
    }
}

fn triplet<'a, T>(value: Value<'a>, mut parse: impl FnMut(Value<'a>) -> Option<T>) -> Option<[T; 3]> {
    let mut values = value.elements()?;
    let result = [parse(values.next()?)?, parse(values.next()?)?, parse(values.next()?)?];
    values.next().is_none().then_some(result)
}

struct GroupState {
    scope: &'static str,
    dirty: bool,
    editable: bool,
    save_global: bool,
    save_worktree: bool,
    inherit: bool,
    save_account: bool,
}

impl Display for GroupState {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            concat!(
                "{{\"scope\":\"{}\",\"dirty\":{},\"editable\":{},\"save_global\":{},",
                "\"save_worktree\":{},\"inherit\":{},\"save_account\":{}}}"
            ),
            self.scope,
            self.dirty,
            self.editable,
            self.save_global,
            self.save_worktree,
            self.inherit,
            self.save_account
        )
    }
}

struct Optional<T>(Option<T>);

impl<T: Display> Display for Optional<T> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(value) => value.fmt(out),
            None => out.write_str("null"),
        }
    }
}

struct Ratios([u32; 3]);

impl Display for Ratios {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [outline, history, usage] = self.0;
        write!(out, "[{outline},{history},{usage}]")
    }
}

struct Quoted<'a>(&'a str);

impl Display for Quoted<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_char('"')?;
        for c in self.0.chars() {
            match c {
                '"' | '\\' => {
                    out.write_char('\\')?;
                    out.write_char(c)?;
                }
                '\n' => out.write_str("\\n")?,
                '\r' => out.write_str("\\r")?,
                '\t' => out.write_str("\\t")?,
                '\0'..='\u{1f}' => write!(out, "\\u{:04x}", u32::from(c))?,
                _ => out.write_char(c)?,
            }
        }
        out.write_char('"')
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::fixture::Fixture;
    use std::fs;

    fn fixture_store(folder: &Fixture) -> Store {
        Store {
            init: folder.root.join("init.lua"),
            config: folder.root.join("config"),
            state: folder.root.join("state"),
            claude: folder.root.join("claude.json"),
            claude_state: None,
        }
    }

    fn outside(store: Store, root: Option<&Path>) -> Editor {
        Editor::new(Some(store), PaneContext::Standalone, None, root.map(Path::to_path_buf), None, |_| {
            panic!("outside Rex must never run an integration command")
        })
    }

    impl Editor {
        pub(crate) fn test_outside(folder: &Fixture) -> Self {
            outside(fixture_store(folder), None)
        }
    }

    fn action(editor: &mut Editor, fields: &str) -> Result<String, String> {
        editor.action(format!("{{\"version\":{}, {fields}}}", editor.version).as_bytes())
    }

    fn set(editor: &mut Editor, field: &str, value: &str) -> String {
        action(editor, &format!("\"action\":\"set\",\"field\":{field:?},\"value\":{value}")).unwrap()
    }

    fn field<'a>(json: Value<'a>, name: &str) -> Value<'a> {
        json.fields([name])[0].unwrap()
    }

    #[test]
    fn a_mapped_import_must_review_the_checkout_that_will_receive_it() {
        let host = Fixture::folder();
        let original = Fixture::new();
        let replacement = Fixture::new(); // Unborn worktrees can still be mapped by hand.
        original.git(&["commit", "-qm", "first", "--allow-empty"]);
        original.git(&["remote", "add", "origin", "https://example.invalid/first.git"]);

        let store = fixture_store(&host);
        let global = crate::preferences::layer_file(&store.config, None);
        let layer = |root: &Path| crate::preferences::layer_file(&store.config, Some(root));
        fs::create_dir(&store.config).unwrap();
        fs::write(&global, "icons = plain\n").unwrap();
        let mut editor = outside(store.clone(), Some(&original.root));
        let bundle = Quoted("milo-settings 1\n[project]\nname = project\nicons = off\n");
        let preview = |editor: &mut Editor| {
            let request = format!(r#"{{"action":"preview","bundle":{bundle},"here":"project"}}"#);
            let TransferReply::Data(json) = editor.transfer(request.as_bytes()) else {
                panic!("explicit preview was refused")
            };
            field(Value::parse(json.as_bytes()).unwrap(), "basis").string(16).unwrap().into_owned()
        };
        let apply = |editor: &mut Editor, basis: &str| {
            let request = format!(
                r#"{{"action":"apply","bundle":{bundle},"here":"project","basis":"{basis}","version":{}}}"#,
                editor.version
            );
            editor.transfer(request.as_bytes())
        };

        let reviewed = preview(&mut editor);
        original.git(&["remote", "set-url", "origin", "https://example.invalid/renamed.git"]);
        original.git(&["commit", "-qm", "next", "--allow-empty"]);
        assert_eq!(preview(&mut editor), reviewed, "new tips and remote URLs do not change the checkout");

        original.git(&["checkout", "--orphan", "unrelated"]);
        original.git(&["commit", "-qm", "another root", "--allow-empty"]);
        assert!(matches!(apply(&mut editor, &reviewed), TransferReply::Stale(_)));
        assert!(!layer(&original.root).exists() && !transfer::undo_available(&store.state));

        // Neither checkout has a root commit on this branch; the directory changed instead.
        original.git(&["checkout", "--orphan", "fresh"]);
        let reviewed = preview(&mut editor);
        // Reinitializing the repository can replace only its Git directory.
        let reinitialized = Fixture::new();
        fs::rename(original.root.join(".git"), original.root.with_file_name("old-git")).unwrap();
        fs::rename(reinitialized.root.join(".git"), original.root.join(".git")).unwrap();
        assert!(matches!(apply(&mut editor, &reviewed), TransferReply::Stale(_)));
        assert!(!layer(&original.root).exists() && !transfer::undo_available(&store.state));
        let reviewed = preview(&mut editor);

        let moved = original.root.with_file_name("moved");
        fs::rename(&original.root, &moved).unwrap();
        fs::rename(&replacement.root, &original.root).unwrap();
        assert!(matches!(apply(&mut editor, &reviewed), TransferReply::Stale(_)));
        assert!(!layer(&original.root).exists() && !transfer::undo_available(&store.state));

        let reviewed = preview(&mut editor);
        assert!(matches!(apply(&mut editor, &reviewed), TransferReply::Changed(_)));
        assert_eq!(fs::read_to_string(layer(&original.root)).unwrap(), "icons = off\n");
        assert!(!layer(&moved).exists() && !layer(&replacement.root).exists());
        assert_eq!(fs::read_to_string(global).unwrap(), "icons = plain\n");
    }

    fn change_alert(editor: &mut Editor, name: &str, value: &str) -> Result<String, String> {
        action(editor, &format!("\"action\":\"alerts\",\"field\":{name:?},\"value\":{value}"))
    }

    fn alert_consent(editor: &Editor, destination: Option<&str>) -> String {
        let state = editor.state();
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        let review = destination.map_or(alerts, |name| field(alerts, name));
        field(review, "consent").string(32).unwrap().into_owned()
    }

    fn enable_alerts(editor: &mut Editor, destination: Option<&str>, consent: &str) -> Result<String, String> {
        if let Some(destination) = destination {
            change_alert(
                editor,
                "forwarding",
                &format!(r#"{{"destination":{destination:?},"enabled":true,"consent":{consent:?}}}"#),
            )
        } else {
            change_alert(editor, "enabled", &format!(r#"{{"enabled":true,"consent":{consent:?}}}"#))
        }
    }

    fn assert_feedback(json: &str, text: &str, reopen: bool) {
        let state = Value::parse(json.as_bytes()).unwrap();
        let message = field(state, "message");
        assert!(field(message, "text").is(text), "{json}");
        assert_eq!(field(message, "error").boolean(), Some(false));
        let instruction = field(state, "reopen_panes");
        if reopen {
            assert!(field(instruction, "text").is(REOPEN_PANES));
            assert_eq!(field(instruction, "version").unsigned(), field(state, "version").unsigned());
        } else {
            assert!(instruction.null(), "{json}");
        }
    }

    #[test]
    fn menu_app_status_and_actions_respect_availability_and_draft_version() {
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        let old_version = editor.version;
        let before = set(&mut editor, "workflow.project_mode", "\"pin\"");
        let state = Value::parse(before.as_bytes()).unwrap();
        let status = field(field(state, "menubar"), "installed");
        match menubar::installed() {
            Some(installed) => assert_eq!(status.boolean(), Some(installed)),
            None => assert!(status.null()),
        }
        for (operation, expected) in [("install", menubar::Action::Install), ("uninstall", menubar::Action::Uninstall)]
        {
            let request = format!(r#""action":"menubar","value":"{operation}""#);
            let body = format!(r#"{{"version":{},{request}}}"#, editor.version);
            assert!(matches!(Action::parse(body.as_bytes()), Some((_, Action::Menubar(parsed))) if parsed == expected));
            if status.null() {
                assert_eq!(action(&mut editor, &request).unwrap_err(), UNAVAILABLE);
            }
        }
        for request in [
            r#""action":"menubar""#,
            r#""action":"menubar","value":"toggle""#,
            r#""action":"menubar","value":true"#,
            r#""action":"menubar","value":"install","group":"preferences""#,
        ] {
            assert_eq!(action(&mut editor, request).unwrap_err(), BAD_ACTION);
        }
        let stale = format!(r#"{{"version":{old_version},"action":"menubar","value":"uninstall"}}"#);
        assert!(editor.action(stale.as_bytes()).unwrap_err().contains("draft changed"));
        assert_eq!(editor.state(), before);
        assert!(!editor.setup.store().unwrap().config.exists());
    }

    #[test]
    fn menu_indicator_is_global_and_does_not_replace_or_stale_a_preferences_draft() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), Some(&f.root));
        let draft = set(&mut editor, "workflow.project_mode", "\"pin\"");
        let state = Value::parse(draft.as_bytes()).unwrap();
        assert!(field(field(state, "menubar"), "indicator").is("quota"));
        for request in [
            r#""action":"menubar","field":"indicator","value":"icon""#,
            r#""action":"menubar","field":"indicator","value":true"#,
            r#""action":"menubar","field":"indicator","value":"cpu","scope":"worktree""#,
            r#""action":"set","field":"menubar.indicator","value":"cpu""#,
        ] {
            assert_eq!(action(&mut editor, request).unwrap_err(), BAD_ACTION);
        }
        let request = r#""action":"menubar","field":"indicator","value":"cpu""#;
        let stale = format!(r#"{{"version":{},{request}}}"#, editor.version - 1);
        assert!(editor.action(stale.as_bytes()).unwrap_err().contains("draft changed"));
        if menubar::installed().is_some() {
            action(&mut editor, request).unwrap();
        } else {
            assert_eq!(action(&mut editor, request).unwrap_err(), UNAVAILABLE);
            assert_eq!(editor.state(), draft);
            // A save by the CLI also reaches the open editor, even without a bundled installer.
            Indicator::Cpu.save(&store.config).unwrap();
        }
        let saved = editor.state();
        let state = Value::parse(saved.as_bytes()).unwrap();
        assert!(field(field(state, "menubar"), "indicator").is("cpu"));
        assert!(field(field(state, "workflow"), "project_mode").is("pin"));
        assert_eq!(field(state, "dirty").boolean(), Some(true));
        assert!(!crate::preferences::layer_file(&store.config, None).exists());

        action(&mut editor, r#""action":"save","group":"preferences","scope":"worktree""#).unwrap();
        let reopened = outside(store, None).state();
        let state = Value::parse(reopened.as_bytes()).unwrap();
        assert!(field(field(state, "menubar"), "indicator").is("cpu"));
        assert!(field(field(state, "workflow"), "project_mode").is("follow"));
    }

    #[test]
    fn menu_indicator_read_errors_are_unknown_until_an_explicit_repair() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), None);
        let file = Indicator::file(&store.config);
        let malformed = b"indicator = invalid\n";
        Indicator::Cpu.save(&store.config).unwrap();
        for invalid in [b"\xff".as_slice(), malformed] {
            fs::write(&file, invalid).unwrap();
            let state = editor.state();
            let state = Value::parse(state.as_bytes()).unwrap();
            assert!(field(field(state, "menubar"), "indicator").null());
            assert_eq!(fs::read(&file).unwrap(), invalid);
        }

        let request = r#""action":"menubar","field":"indicator","value":"quota""#;
        if menubar::installed().is_some() {
            let saved = action(&mut editor, request).unwrap();
            let state = Value::parse(saved.as_bytes()).unwrap();
            assert!(field(field(state, "menubar"), "indicator").is("quota"));
            assert_eq!(fs::read_to_string(&file).unwrap(), "indicator = quota\n");
        } else {
            assert_eq!(action(&mut editor, request).unwrap_err(), UNAVAILABLE);
            assert_eq!(fs::read(&file).unwrap(), malformed.as_slice());
        }
    }

    #[test]
    fn layout_edits_stay_in_the_draft_until_a_scoped_save() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let root = f.root.join("it's a \"worktree\"");
        let mut editor = outside(store.clone(), Some(&root));
        let defaults = editor.state();
        let state = Value::parse(defaults.as_bytes()).unwrap();
        let context = field(state, "context");
        assert_eq!(field(context, "inside_rex").boolean(), Some(false));
        assert!(field(context, "worktree").is(root.to_str().unwrap()));
        assert_eq!(field(field(state, "capabilities"), "try").boolean(), Some(false));

        set(&mut editor, "layout.side", "\"right\"");
        set(&mut editor, "layout.width", "0.35");
        set(&mut editor, "layout.order", "[\"usage\",\"history\",\"outline\"]");
        set(&mut editor, "layout.panes.history", "false");
        set(&mut editor, "layout.usage_rows", "10");
        let state = set(&mut editor, "layout.ratios", "[750000,0,250000]");
        let layout = field(Value::parse(state.as_bytes()).unwrap(), "layout");
        assert!(field(layout, "side").is("right"));
        assert_eq!(field(layout, "width").number(), Some(0.35));
        assert_eq!(field(layout, "usage_rows").unsigned(), Some(10));
        assert_eq!(triplet(field(layout, "ratios"), Value::unsigned), Some([750_000, 0, 250_000]));
        assert!(!store.config.exists());

        let saved = action(&mut editor, r#""action":"save","group":"layout","scope":"worktree""#).unwrap();
        assert_feedback(&saved, "Saved layout for “it's a \"worktree\"”. Rex integration unchanged.", false);
        let (remembered, installed, scope) = store.layout_for(Some(&root)).unwrap();
        assert_eq!(scope, Scope::Worktree);
        assert!(!installed);
        assert_eq!(remembered.geometry.side, Side::Right);
        assert_eq!(remembered.geometry.order, [TabPane::Usage, TabPane::History, TabPane::Outline]);
        assert_eq!(remembered.geometry.shares, Some([750_000, 0, 250_000]));
        assert_eq!(remembered.width, "0.35");
        assert_eq!(remembered.usage_rows, "10");
        assert!(!remembered.chosen(TabPane::History));
        assert!(!editor.setup.dirty());
        assert!(!store.init.exists() && !store.rex_file().exists() && !store.state.exists());

        let reset = set(&mut editor, "layout.ratios", "null");
        assert!(field(field(Value::parse(reset.as_bytes()).unwrap(), "layout"), "ratios").null());
        assert_eq!(store.layout_for(Some(&root)).unwrap().0.geometry.shares, remembered.geometry.shares);
        set(&mut editor, "layout.side", "\"left\"");
        set(&mut editor, "workflow.changes_only", "true");
        action(&mut editor, r#""action":"discard","group":"layout""#).unwrap();
        assert_eq!(editor.setup.layout.geometry.side, Side::Right);
        assert_eq!(editor.setup.layout.geometry.shares, remembered.geometry.shares);
        assert!(editor.setup.prefs_dirty());
        action(&mut editor, r#""action":"inherit","group":"layout""#).unwrap();
        assert_eq!(store.layout_for(Some(&root)).unwrap().2, Scope::Global);
        assert_eq!(editor.setup.layout.geometry.side, Side::Left);
        assert!(editor.setup.prefs_dirty());
    }

    #[test]
    fn a_rail_below_the_shell_is_saved_with_its_height_and_nothing_else_is_accepted() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), None);
        // Thin beside the shell becomes Short below it, not a 20% strip.
        let state = set(&mut editor, "layout.side", "\"below\"");
        let layout = field(Value::parse(state.as_bytes()).unwrap(), "layout");
        assert!(field(layout, "side").is("below"));
        assert_eq!(field(layout, "width").number(), Some(0.3));
        set(&mut editor, "layout.width", "0.4");
        assert_eq!(editor.setup.layout.width, "0.40", "a preset keeps its spelling");
        set(&mut editor, "layout.panes.history", "false");
        set(&mut editor, "layout.panes.usage", "false");
        assert!(editor.setup.layout == Layout::phone(false));

        let before = editor.state();
        for side in ["\"above\"", "\"Below\"", "\"bottom\"", "\"b\""] {
            let request = format!(r#""action":"set","field":"layout.side","value":{side}"#);
            assert_eq!(action(&mut editor, &request).unwrap_err(), BAD_ACTION, "{side}");
        }
        assert_eq!(editor.state(), before);

        action(&mut editor, r#""action":"save","group":"layout","scope":"global""#).unwrap();
        let (remembered, _, scope) = store.layout_for(None).unwrap();
        assert_eq!(scope, Scope::Global);
        assert!(remembered == Layout::phone(false));
        assert_eq!(remembered.rail_code(), "v1 b 0.40 0.70 2 ohu 100");

        // Back beside the shell, Medium stays Medium.
        set(&mut editor, "layout.side", "\"left\"");
        assert_eq!(editor.setup.layout.width, "0.30");
    }

    #[test]
    fn invalid_stale_and_disabled_requests_leave_the_draft_unchanged() {
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        let before = editor.state();
        for request in [
            r#""action":"set","field":"layout.unknown","value":0"#,
            r#""action":"set","field":"layout.width","value":1"#,
            r#""action":"set","field":"layout.width","value":"0.20""#,
            r#""action":"set","field":"layout.order","value":["usage","usage","outline"]"#,
            r#""action":"set","field":"layout.ratios","value":[600000,200000,199999]"#,
            r#""action":"set","field":"layout.usage_rows","value":0"#,
            r#""action":"set","field":"layout.usage_rows","value":4294967296"#,
            r#""action":"set","field":"appearance.static_marks","value":1"#,
            r#""action":"set","field":"layout.side","value":"left","extra":1"#,
            r#""action":"set","field":"layout.side","f\u0069eld":"layout.side","value":"right""#,
            r#""action":"set","field":"layout.auto_arrange","value":true"#,
            r#""action":"save","group":"account","scope":"global""#,
            r#""action":"try""#,
            r#""action":"capture""#,
            r#""action":"undo""#,
            r#""action":"remove""#,
        ] {
            assert!(action(&mut editor, request).is_err(), "{request}");
            assert_eq!(editor.state(), before, "{request}");
        }
        let old_version = field(Value::parse(before.as_bytes()).unwrap(), "version").unsigned().unwrap();
        let after = set(&mut editor, "layout.side", "\"right\"");
        assert_eq!(field(Value::parse(after.as_bytes()).unwrap(), "version").unsigned(), Some(old_version + 1));
        let stale = format!(r#"{{"version":{old_version},"action":"set","field":"layout.side","value":"left"}}"#);
        assert!(editor.action(stale.as_bytes()).unwrap_err().contains("draft changed"));
        assert_eq!(editor.state(), after);
        assert!(!editor.setup.store().unwrap().config.exists());
    }

    #[test]
    fn unused_controls_are_neither_advertised_nor_accepted() {
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        let before = editor.state();
        let state = Value::parse(before.as_bytes()).unwrap();
        assert!(state.fields(["preview", "app_version"]).into_iter().all(|field| field.is_none()));
        assert!(field(state, "layout").fields(["outline_share"])[0].is_none());
        assert!(field(state, "capabilities").fields(["refresh"])[0].is_none());
        for request in [
            r#""action":"preset","preset":"tree""#,
            r#""action":"refresh""#,
            r#""action":"set","field":"layout.outline_share","value":0.6"#,
        ] {
            assert_eq!(action(&mut editor, request).unwrap_err(), BAD_ACTION, "{request}");
        }
        assert_eq!(editor.state(), before);
    }

    #[test]
    fn stale_layout_save_and_inherit_cannot_replace_a_newer_profile() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let root = &f.root;
        let mut a = outside(store.clone(), Some(root));
        let mut b = outside(store.clone(), Some(root));
        set(&mut a, "layout.width", "0.4");
        action(&mut a, r#""action":"save","group":"layout","scope":"worktree""#).unwrap();
        let mut stale_override = outside(store.clone(), Some(root));

        set(&mut b, "layout.width", "0.5");
        let latest = b.state();
        assert!(
            action(&mut b, r#""action":"save","group":"layout","scope":"worktree""#).unwrap_err().contains("changed")
        );
        assert_eq!(b.state(), latest);
        set(&mut a, "layout.width", "0.6");
        action(&mut a, r#""action":"save","group":"layout","scope":"worktree""#).unwrap();
        assert!(action(&mut stale_override, r#""action":"inherit","group":"layout""#).unwrap_err().contains("changed"));
        assert_eq!(store.layout_for(Some(root)).unwrap().0.width, "0.6");
    }

    #[test]
    fn preferences_share_scope_and_guard_stale_saves_and_inheritance() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let root = &f.root;
        let mut first = outside(store.clone(), Some(root));
        let mut stale = outside(store.clone(), Some(root));
        set(&mut first, "appearance.icons", "\"off\"");
        set(&mut first, "workflow.project_mode", "\"pin\"");
        action(&mut first, r#""action":"save","group":"preferences","scope":"worktree""#).unwrap();
        assert_eq!(first.setup.prefs_scope(), Source::Worktree);
        assert!(!first.setup.prefs_dirty());

        set(&mut stale, "appearance.static_marks", "true");
        assert_eq!(
            action(&mut stale, r#""action":"save","group":"preferences","scope":"worktree""#).unwrap_err(),
            PREFS_CHANGED
        );
        let mut newer = outside(store.clone(), Some(root));
        set(&mut newer, "workflow.changes_only", "true");
        action(&mut newer, r#""action":"save","group":"preferences","scope":"worktree""#).unwrap();
        assert_eq!(action(&mut first, r#""action":"inherit","group":"preferences""#).unwrap_err(), PREFS_CHANGED);
        let kept = PreferenceSnapshot::load(&store.config, Some(root)).unwrap();
        assert_eq!(kept.prefs.icons, IconMode::Off);
        assert_eq!(kept.prefs.project_mode, ProjectMode::Pin);
        assert!(kept.prefs.changes_only);

        action(&mut newer, r#""action":"inherit","group":"preferences""#).unwrap();
        assert_eq!(newer.setup.prefs_scope(), Source::Default);
        assert_eq!(newer.setup.prefs, Preferences::default());
    }

    #[test]
    fn discarding_a_stale_preferences_draft_shows_what_is_saved_and_lets_a_new_edit_save() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let root = &f.root;
        let save_global = r#""action":"save","group":"preferences","scope":"global""#;
        let save_worktree = r#""action":"save","group":"preferences","scope":"worktree""#;
        let discard = r#""action":"discard","group":"preferences""#;
        let mut page = outside(store.clone(), Some(root));
        let mut other = outside(store.clone(), Some(root));

        set(&mut other, "workflow.changes_only", "true");
        action(&mut other, save_global).unwrap();
        set(&mut page, "appearance.static_marks", "true");
        assert_eq!(action(&mut page, save_global).unwrap_err(), PREFS_CHANGED);
        assert!(page.setup.prefs.static_marks, "a refused save keeps the draft");
        assert!(!page.setup.prefs.changes_only);

        action(&mut page, discard).unwrap();
        assert!(page.setup.prefs.changes_only, "discard shows what is saved now");
        assert!(!page.setup.prefs.static_marks);
        assert!(!page.setup.prefs_dirty());

        set(&mut page, "appearance.static_marks", "true");
        action(&mut page, save_global).unwrap();
        let saved = PreferenceSnapshot::load(&store.config, Some(root)).unwrap();
        assert!(saved.prefs.changes_only && saved.prefs.static_marks);

        let mut other = outside(store.clone(), Some(root));
        set(&mut other, "appearance.icons", "\"off\"");
        action(&mut other, save_worktree).unwrap();
        set(&mut page, "workflow.project_mode", "\"pin\"");
        assert_eq!(action(&mut page, save_global).unwrap_err(), PREFS_CHANGED);
        action(&mut page, discard).unwrap();
        assert_eq!(page.setup.prefs.icons, IconMode::Off);
        assert_eq!(page.setup.prefs_scope(), Source::Worktree);
        set(&mut page, "workflow.project_mode", "\"pin\"");
        action(&mut page, save_worktree).unwrap();
        let saved = PreferenceSnapshot::load(&store.config, Some(root)).unwrap();
        assert_eq!((saved.prefs.icons, saved.prefs.project_mode), (IconMode::Off, ProjectMode::Pin));
    }

    #[test]
    fn discarding_preferences_keeps_other_drafts_and_never_hides_an_unreadable_change() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let root = &f.root;
        let file = store.config.join("preferences.conf");
        let save_global = r#""action":"save","group":"preferences","scope":"global""#;
        let discard = r#""action":"discard","group":"preferences""#;
        let mut page = outside(store.clone(), Some(root));

        set(&mut page, "workflow.changes_only", "true");
        action(&mut page, save_global).unwrap();
        set(&mut page, "layout.side", "\"left\"");
        set(&mut page, "appearance.static_marks", "true");
        action(&mut page, discard).unwrap();
        assert!(!page.setup.prefs.static_marks && page.setup.prefs.changes_only);
        assert_eq!(page.setup.layout.geometry.side, Side::Left, "the layout draft is not a preference");

        fs::write(&file, [0xff, 0xfe, b'\n']).unwrap();
        set(&mut page, "appearance.static_marks", "true");
        let broken = fs::read(&file).unwrap();
        assert!(action(&mut page, save_global).is_err(), "a save over an unreadable file is refused");
        assert_eq!(action(&mut page, discard).unwrap_err(), PREFS_READ);
        assert!(page.setup.prefs.static_marks, "an unreadable file does not erase the draft");
        assert_eq!(page.setup.layout.geometry.side, Side::Left);
        assert!(action(&mut page, save_global).is_err());
        assert_eq!(fs::read(&file).unwrap(), broken, "nothing was written over the file");

        fs::write(&file, "workflow.changes_only = false\n").unwrap();
        action(&mut page, discard).unwrap();
        assert!(!page.setup.prefs.changes_only);
        set(&mut page, "appearance.static_marks", "true");
        action(&mut page, save_global).unwrap();
        assert!(PreferenceSnapshot::load(&store.config, Some(root)).unwrap().prefs.static_marks);
    }

    #[test]
    fn pane_reopen_reminder_is_only_set_when_effective_pane_preferences_change() {
        let f = Fixture::folder();
        let root = f.root.join("checkout");
        let mut editor = outside(fixture_store(&f), Some(&root));
        let save_global = r#""action":"save","group":"preferences","scope":"global""#;
        let save_worktree = r#""action":"save","group":"preferences","scope":"worktree""#;

        assert_feedback(&action(&mut editor, save_worktree).unwrap(), NO_PREFS_CHANGES, false);
        set(&mut editor, "workflow.changes_only", "true");
        let saved = action(&mut editor, save_worktree).unwrap();
        assert_feedback(&saved, "Saved pane preferences for “checkout”. Reopen panes to apply.", true);

        let version = editor.version();
        let checked = action(&mut editor, r#""action":"doctor""#).unwrap();
        let checked = Value::parse(checked.as_bytes()).unwrap();
        assert!(field(checked, "message").null());
        assert_eq!(field(field(checked, "reopen_panes"), "version").unsigned(), Some(version));

        let edited = set(&mut editor, "workflow.tab_titles", "true");
        assert!(field(Value::parse(edited.as_bytes()).unwrap(), "reopen_panes").null());
        let saved = action(&mut editor, save_global).unwrap();
        assert_feedback(
            &saved,
            "Saved global pane preferences. Milo uses the title setting when naming Rex tabs.",
            false,
        );

        set(&mut editor, "workflow.history_follow_new", "true");
        let saved = action(&mut editor, save_global).unwrap();
        assert_feedback(&saved, "Saved global pane preferences. Reopen panes to apply.", true);

        set(&mut editor, "workflow.changes_only", "false");
        let saved = action(&mut editor, save_global).unwrap();
        assert_feedback(&saved, "Saved global pane preferences. “checkout” keeps its preferences.", false);

        let inherited = action(&mut editor, r#""action":"inherit","group":"preferences""#).unwrap();
        assert_feedback(&inherited, "“checkout” now uses global pane preferences. Reopen panes to apply.", true);
    }

    #[test]
    fn usage_tool_choices_are_reported_edited_and_saved_with_the_other_preferences() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let root = &f.root;
        let mut editor = outside(store.clone(), Some(root));
        let before = editor.state();
        let appearance = field(Value::parse(before.as_bytes()).unwrap(), "appearance");
        for key in ["usage_codex", "usage_claude", "usage_opencode"] {
            assert!(field(appearance, key).is("auto"), "{key}");
        }
        for request in [
            r#""action":"set","field":"appearance.usage_opencode","value":"sometimes""#,
            r#""action":"set","field":"appearance.usage_opencode","value":true"#,
            r#""action":"set","field":"appearance.usage_gemini","value":"auto""#,
        ] {
            assert_eq!(action(&mut editor, request).unwrap_err(), BAD_ACTION, "{request}");
            assert_eq!(editor.state(), before, "{request}");
        }

        set(&mut editor, "appearance.usage_claude", "\"always\"");
        let draft = set(&mut editor, "appearance.usage_opencode", "\"hide\"");
        let draft = Value::parse(draft.as_bytes()).unwrap();
        assert!(field(field(draft, "appearance"), "usage_opencode").is("hide"));
        assert_eq!(field(field(field(draft, "groups"), "preferences"), "dirty").boolean(), Some(true));
        assert!(!store.config.exists(), "a draft writes nothing");
        action(&mut editor, r#""action":"save","group":"preferences","scope":"global""#).unwrap();
        let choices = |prefs: Preferences| UsageTool::ALL.map(|tool| prefs.usage_tools[tool]);
        let saved = PreferenceSnapshot::load(&store.config, Some(root)).unwrap();
        assert_eq!((choices(saved.prefs), saved.source), ([Show::Auto, Show::Always, Show::Hide], Source::Global));

        // A later session starts from the saved choices, and a worktree can differ from them.
        let mut later = outside(store.clone(), Some(root));
        let appearance = later.state();
        let appearance = field(Value::parse(appearance.as_bytes()).unwrap(), "appearance");
        assert!(field(appearance, "usage_claude").is("always") && field(appearance, "usage_opencode").is("hide"));
        set(&mut later, "appearance.usage_opencode", "\"auto\"");
        action(&mut later, r#""action":"save","group":"preferences","scope":"worktree""#).unwrap();
        let local = PreferenceSnapshot::load(&store.config, Some(root)).unwrap();
        assert_eq!((choices(local.prefs), local.source), ([Show::Auto, Show::Always, Show::Auto], Source::Worktree));
        let global = PreferenceSnapshot::load(&store.config, None).unwrap();
        assert_eq!(choices(global.prefs), [Show::Auto, Show::Always, Show::Hide]);
    }

    #[test]
    fn online_accounts_start_hidden_in_the_editor_and_a_choice_is_saved_without_touching_the_tools() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), None);
        let before = editor.state();
        let appearance = field(Value::parse(before.as_bytes()).unwrap(), "appearance");
        for key in ["usage_deepseek", "usage_openrouter", "usage_devin", "usage_copilot"] {
            assert!(field(appearance, key).is("hide"), "{key}");
        }
        let request = r#""action":"set","field":"appearance.usage_deepseek","value":"on""#;
        assert_eq!(action(&mut editor, request).unwrap_err(), BAD_ACTION);

        set(&mut editor, "appearance.usage_deepseek", "\"auto\"");
        set(&mut editor, "appearance.usage_copilot", "\"always\"");
        assert!(!store.config.exists(), "a draft writes nothing");
        action(&mut editor, r#""action":"save","group":"preferences","scope":"global""#).unwrap();
        let saved = PreferenceSnapshot::load(&store.config, None).unwrap().prefs;
        let accounts = UsageAccount::ALL.map(|account| saved.usage_accounts[account]);
        assert_eq!(accounts, [Show::Auto, Show::Hide, Show::Hide, Show::Always]);
        assert!(UsageTool::ALL.into_iter().all(|tool| saved.usage_tools[tool] == Show::Auto));

        // Hiding it again is saved too, so the provider is no longer contacted.
        let mut later = outside(store.clone(), None);
        set(&mut later, "appearance.usage_deepseek", "\"hide\"");
        action(&mut later, r#""action":"save","group":"preferences","scope":"global""#).unwrap();
        let saved = PreferenceSnapshot::load(&store.config, None).unwrap().prefs;
        assert_eq!(saved.usage_accounts[UsageAccount::DeepSeek], Show::Hide);
    }

    #[test]
    fn account_saves_are_separate_and_never_overwrite_a_changed_status_line() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), None);
        set(&mut editor, "account.claude_limits", "true");
        set(&mut editor, "workflow.history_follow_new", "true");
        assert!(!store.claude.exists());
        let foreign = r#"{"statusLine":{"type":"command","command":"user-status"}}"#;
        fs::write(&store.claude, foreign).unwrap();
        let before = editor.state();
        assert!(
            action(&mut editor, r#""action":"save","group":"account","scope":"account""#)
                .unwrap_err()
                .contains("changed")
        );
        assert_eq!(editor.state(), before);
        assert_eq!(fs::read_to_string(&store.claude).unwrap(), foreign);
        let mut readonly = outside(store.clone(), None);
        assert!(action(&mut readonly, r#""action":"set","field":"account.claude_limits","value":true"#).is_err());

        fs::remove_file(&store.claude).unwrap();
        let saved = action(&mut editor, r#""action":"save","group":"account","scope":"account""#).unwrap();
        assert_feedback(&saved, "Saved Claude Code account settings. Milo's status line is enabled.", false);
        assert!(store.claude() == Claude::On);
        assert!(editor.setup.prefs_dirty());
        assert!(!store.config.exists() && !store.init.exists());
    }

    #[test]
    fn a_rex_launch_without_the_original_target_can_edit_the_draft_but_cannot_install() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = Editor::new(Some(store.clone()), PaneContext::Managed, None, None, None, |_| {
            panic!("a lost original tab must not perform integration commands")
        });
        let state = editor.state();
        let state = Value::parse(state.as_bytes()).unwrap();
        let message = field(state, "message");
        assert_eq!(field(message, "error").boolean(), Some(true));
        assert!(field(message, "text").is(LOST_TAB));
        assert!(field(field(state, "capabilities"), "layout_unavailable").null());
        set(&mut editor, "layout.width", "0.4");
        assert!(action(&mut editor, r#""action":"save","group":"layout","scope":"global""#).is_err());
        assert!(action(&mut editor, r#""action":"try""#).is_err());
        assert!(!store.config.exists() && !store.init.exists() && !store.state.exists());
    }

    #[test]
    fn a_rex_terminal_without_managed_layout_support_can_save_local_preferences() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor =
            Editor::new(Some(store.clone()), PaneContext::TerminalOnly, None, Some(f.root.clone()), None, |_| {
                panic!("an unsupported terminal must not run integration commands")
            });
        let state = editor.state();
        let state = Value::parse(state.as_bytes()).unwrap();
        assert_eq!(field(field(state, "context"), "inside_rex").boolean(), Some(true));
        assert!(field(state, "message").null());
        let capabilities = field(state, "capabilities");
        assert!(field(capabilities, "layout_unavailable").is(UNSUPPORTED_LAYOUT));
        for name in ["capture", "try", "undo", "auto_arrange"] {
            assert_eq!(field(capabilities, name).boolean(), Some(false));
        }
        for request in [
            r#""action":"try""#,
            r#""action":"capture""#,
            r#""action":"save","group":"layout","scope":"global""#,
            r#""action":"set","field":"layout.width","value":0.4"#,
        ] {
            assert_eq!(action(&mut editor, request).unwrap_err(), UNAVAILABLE);
        }
        let checked = action(&mut editor, r#""action":"doctor""#).unwrap();
        assert!(!checked.contains(LOST_TAB));

        set(&mut editor, "workflow.changes_only", "true");
        let saved = action(&mut editor, r#""action":"save","group":"preferences","scope":"global""#).unwrap();
        assert_feedback(&saved, "Saved global pane preferences. Reopen panes to apply.", true);
        let saved = Value::parse(saved.as_bytes()).unwrap();
        assert!(field(field(saved, "capabilities"), "layout_unavailable").is(UNSUPPORTED_LAYOUT));
        assert!(PreferenceSnapshot::load(&store.config, None).unwrap().prefs.changes_only);
        assert!(!store.init.exists());
        assert!(editor.close(editor.version()).is_ok());
    }

    #[test]
    fn browser_health_distinguishes_a_lost_rex_tab_from_an_offline_launch() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut offline = outside(store.clone(), None);
        let checked = action(&mut offline, r#""action":"doctor""#).unwrap();
        let verdict = field(Value::parse(checked.as_bytes()).unwrap(), "doctor");
        assert!(field(verdict, "level").is("good"));

        let mut lost = Editor::new(Some(store.clone()), PaneContext::Managed, None, None, None, |_| {
            panic!("Health must not change the integration")
        });
        let checked = action(&mut lost, r#""action":"doctor""#).unwrap();
        let verdict = field(Value::parse(checked.as_bytes()).unwrap(), "doctor");
        assert!(field(verdict, "level").is("warning"));
        assert!(field(verdict, "note").is(LOST_TAB));

        fs::write(&store.claude, "{").unwrap();
        let checked = action(&mut lost, r#""action":"doctor""#).unwrap();
        let verdict = field(Value::parse(checked.as_bytes()).unwrap(), "doctor");
        assert!(field(verdict, "level").is("issue"));
        assert!(field(verdict, "note").is("Milo could not read Claude Code’s settings."));
    }

    #[test]
    fn saved_changes_invalidate_browser_health_but_draft_edits_do_not() {
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), Some(&f.root));
        for (draft, operation) in [
            (Some(("layout.width", "0.4")), r#""action":"save","group":"layout","scope":"worktree""#),
            (None, r#""action":"inherit","group":"layout""#),
            (Some(("appearance.static_marks", "true")), r#""action":"save","group":"preferences","scope":"worktree""#),
            (None, r#""action":"inherit","group":"preferences""#),
            (Some(("account.claude_limits", "true")), r#""action":"save","group":"account","scope":"account""#),
        ] {
            action(&mut editor, r#""action":"doctor""#).unwrap();
            if let Some((field, value)) = draft {
                set(&mut editor, field, value);
            }
            assert!(action(&mut editor, r#""action":"try""#).is_err());
            assert!(editor.doctor.is_some(), "draft edits and rejected actions must not clear Health");
            let saved = action(&mut editor, operation).unwrap();
            assert!(field(Value::parse(saved.as_bytes()).unwrap(), "doctor").null(), "{operation}");
        }
    }

    #[test]
    fn failed_browser_health_rerun_clears_the_previous_verdict() {
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        action(&mut editor, r#""action":"doctor""#).unwrap();
        assert!(editor.doctor.is_some());

        editor.setup.store = None;
        assert!(action(&mut editor, r#""action":"doctor""#).is_err());
        let state = editor.state();
        assert!(field(Value::parse(state.as_bytes()).unwrap(), "doctor").null());
    }

    #[test]
    fn browser_alert_choices_are_saved_at_once_and_a_secret_never_comes_back() {
        const TOKEN: &str = "123456:SYNTHETICsyntheticSYNTHETIC00";
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        assert!(field(Value::parse(editor.state().as_bytes()).unwrap(), "alerts").null());
        let change = change_alert;
        assert!(change(&mut editor, "enabled", "true").is_err());

        editor.setup.alerts = Some(Alerts::at(&f.root.join("alerts"), &f.root.join("alert-state")));
        editor.setup.refresh_alerts();
        let saved = |editor: &Editor| editor.setup.alerts.as_ref().unwrap().settings().unwrap();
        let state = editor.state();
        assert!(field(field(Value::parse(state.as_bytes()).unwrap(), "alerts"), "consent").null());
        assert!(enable_alerts(&mut editor, None, "00000000000000000000000000000000").is_err());
        for (name, value) in
            [("telegram", "{\"token\":\"x\",\"chat\":\"1\"}"), ("discord", "\"https://example.org/x\"")]
        {
            assert!(change(&mut editor, name, value).is_err(), "{name}");
        }
        for (name, value) in [
            ("events.everything", "true"),
            ("content", "\"all\""),
            ("origin", "\"true\""),
            ("test", "true"),
            ("test", "\"other\""),
            ("forget", "\"x\""),
            ("forget_local", "\"discord\""),
            ("enabled", "true"),
            ("destination", "\"telegram\""),
            ("forwarding", r#"{"destination":"telegram","enabled":true}"#),
            ("forwarding", r#"{"destination":"telegram","enabled":true,"consent":"invalid"}"#),
            ("forwarding", r#"{"destination":"telegram"}"#),
            ("forwarding", r#"{"destination":"other","enabled":true}"#),
            ("notices", r#"{"destination":"telegram","enabled":true}"#),
            ("notices", r#"{"destination":"discord","enabled":"true"}"#),
            ("notices", r#"{"destination":"other","enabled":false}"#),
        ] {
            assert_eq!(change(&mut editor, name, value).unwrap_err(), BAD_ACTION, "{name}");
        }

        let telegram = format!("{{\"token\":\"{TOKEN}\",\"chat\":\"-1001234567890\"}}");
        let state = change(&mut editor, "telegram", &telegram).unwrap();
        assert!(!state.contains("SYNTHETIC"), "{state}");
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert!(field(alerts, "destination").is("telegram"));
        assert_eq!(field(field(alerts, "telegram"), "saved").boolean(), Some(true));
        assert_eq!(field(field(alerts, "telegram"), "active").boolean(), Some(false));
        assert_eq!(field(alerts, "enabled").boolean(), Some(false));
        assert!(field(alerts, "disclosure").string(600).unwrap().contains("No text from the program"));
        assert_eq!(field(alerts, "origin").boolean(), Some(false));
        assert!(field(alerts, "disclosure").string(600).unwrap().contains("Origin label: off."));

        let state = change(&mut editor, "origin", "true").unwrap();
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert_eq!(field(alerts, "origin").boolean(), Some(true));
        assert!(field(alerts, "content").is("metadata"));
        let disclosure = field(alerts, "disclosure").string(600).unwrap();
        assert!(disclosure.contains("No text from the program") && disclosure.contains("Rex session label"));

        change(&mut editor, "events.bell", "true").unwrap();
        change(&mut editor, "content", "\"text\"").unwrap();
        let consent = alert_consent(&editor, None);
        let state = enable_alerts(&mut editor, None, &consent).unwrap();
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert_eq!(field(alerts, "enabled").boolean(), Some(true));
        assert_eq!(field(field(alerts, "telegram"), "active").boolean(), Some(true));
        assert_eq!(field(field(alerts, "events"), "bell").boolean(), Some(true));
        assert!(field(alerts, "disclosure").string(600).unwrap().contains("up to 300 characters"));
        assert!(saved(&editor).enabled && saved(&editor).content == alerts::Content::Text);
        assert!(saved(&editor).origin);
        let state = change(&mut editor, "origin", "false").unwrap();
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert_eq!(field(alerts, "origin").boolean(), Some(false));
        assert!(field(alerts, "content").is("text"));
        // Alert choices are no draft: there is nothing to save or discard.
        assert_eq!(field(Value::parse(state.as_bytes()).unwrap(), "dirty").boolean(), Some(false));

        change(&mut editor, "enabled", "false").unwrap();
        assert!(!saved(&editor).enabled);
        let state = change(&mut editor, "forget", "\"telegram\"").unwrap();
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert!(field(alerts, "destination").null());
        assert_eq!(field(field(alerts, "telegram"), "saved").boolean(), Some(false));
        assert_eq!(field(field(alerts, "telegram"), "active").boolean(), Some(false));
    }

    #[cfg(unix)]
    #[test]
    fn a_browser_ntfy_topic_is_saved_without_coming_back_and_turned_on_only_after_review() {
        const TOPIC: &str = "https://ntfy.example.org/milo_SYNTHETIC-topic";
        const NTFY_TOKEN: &str = "tk_SYNTHETICsyntheticSYNTHETIC0";
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        editor.setup.alerts = Some(Alerts::at(&f.root.join("alerts"), &f.root.join("alert-state")));
        editor.setup.refresh_alerts();
        fn ntfy(state: &str) -> Value<'_> {
            field(field(Value::parse(state.as_bytes()).unwrap(), "alerts"), "ntfy")
        }
        assert_eq!(field(ntfy(&editor.state()), "saved").boolean(), Some(false));
        for value in [r#"{"token":"tk_x"}"#, &format!("{TOPIC:?}"), r#"{"link":7}"#, r#"{"link":"x","token":7}"#] {
            assert_eq!(change_alert(&mut editor, "ntfy", value).unwrap_err(), BAD_ACTION, "{value}");
        }
        let error = change_alert(&mut editor, "ntfy", r#"{"link":"http://ntfy.example.org/topic"}"#).unwrap_err();
        assert!(error.contains("not an ntfy topic link"), "{error}");

        let protected = format!("{{\"link\":{TOPIC:?},\"token\":\" {NTFY_TOKEN} \"}}");
        let state = change_alert(&mut editor, "ntfy", &protected).unwrap();
        assert!(!state.contains("SYNTHETIC") && !state.contains("example.org"), "{state}");
        let saved = ntfy(&state);
        assert_eq!(field(saved, "saved").boolean(), Some(true));
        assert_eq!(field(saved, "active").boolean(), Some(false));
        let secrets = f.root.join("alert-state/alerts-secrets");
        assert_eq!(fs::read_to_string(&secrets).unwrap(), format!("ntfy = {NTFY_TOKEN}:{TOPIC}\n"));

        assert!(enable_alerts(&mut editor, Some("ntfy"), "00000000000000000000000000000000").is_err());
        let reviewed = alert_consent(&editor, Some("ntfy"));
        let state = enable_alerts(&mut editor, Some("ntfy"), &reviewed).unwrap();
        assert_eq!(field(ntfy(&state), "active").boolean(), Some(true));
        assert!(!state.contains("SYNTHETIC") && !state.contains("example.org"), "{state}");

        // An empty token is a topic anyone may publish to, and a new connection to review.
        let open = format!("{{\"link\":{TOPIC:?},\"token\":\"\"}}");
        let state = change_alert(&mut editor, "ntfy", &open).unwrap();
        assert_eq!(field(ntfy(&state), "active").boolean(), Some(false));
        assert_eq!(fs::read_to_string(&secrets).unwrap(), format!("ntfy = {TOPIC}\n"));
        let state = change_alert(&mut editor, "forget", "\"ntfy\"").unwrap();
        assert_eq!(field(ntfy(&state), "saved").boolean(), Some(false));
    }

    #[cfg(unix)]
    #[test]
    fn browser_telegram_reconnect_reports_an_incompatible_binding_and_accepts_local_forget() {
        use std::os::unix::fs::PermissionsExt as _;

        const CAPABILITY: &str =
            concat!("milorelay_prod_", "0123456789", "abcdefghij", "ABCDEFGHIJ", "9876543210", "_-x");
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        let config = f.root.join("alerts");
        let state_dir = f.root.join("alert-state");
        let alerts = Alerts::at(&config, &state_dir);
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&state_dir).unwrap();
        fs::write(config.join("alerts.conf"), "enabled = false\ndestination = telegram\ntelegram_chat = 42\n").unwrap();
        let secrets = state_dir.join("alerts-secrets");
        fs::write(&secrets, format!("telegram = {CAPABILITY}:42\n")).unwrap();
        fs::set_permissions(&secrets, fs::Permissions::from_mode(0o600)).unwrap();
        editor.setup.alerts = Some(alerts);
        assert!(editor.check_telegram_reconnect().unwrap_err().contains("local-only Forget action"));
        let state = editor.state();
        assert!(state.contains(r#""needs_local_forget":true"#) && !state.contains(CAPABILITY));
        let state = change_alert(&mut editor, "forget_local", "\"telegram\"").unwrap();
        assert!(state.contains(r#""needs_local_forget":false"#) && state.contains("locally saved Telegram connection"));
        editor.check_telegram_reconnect().unwrap();
    }

    #[test]
    fn browser_alert_enables_reject_stale_destinations_credentials_and_disclosures() {
        const TOKEN: &str = "123456:SYNTHETICsyntheticSYNTHETIC00";
        const ROTATED_TOKEN: &str = "123456:SYNTHETICsyntheticSYNTHETIC01";
        const WEBHOOK: &str = "https://discord.com/api/webhooks/12345/SYNTHETICsyntheticSYNTHETIC00";
        const ROTATED_WEBHOOK: &str = "https://discord.com/api/webhooks/12345/SYNTHETICsyntheticSYNTHETIC01";
        let f = Fixture::folder();
        let open_alerts = || Alerts::at(&f.root.join("alerts"), &f.root.join("alert-state"));
        let open_editor = || {
            let mut editor = outside(fixture_store(&f), None);
            editor.setup.alerts = Some(open_alerts());
            editor.setup.refresh_alerts();
            editor
        };
        let cli = open_alerts();
        cli.set_discord(WEBHOOK).unwrap();
        cli.set_telegram(TOKEN, "42").unwrap();
        let mut editor = open_editor();
        let mut second = open_editor();
        let reject = |editor: &mut Editor, dest, token: &str| {
            let error = enable_alerts(editor, dest, token).unwrap_err();
            assert!(error.contains("Review them again"), "{error}");
            assert!(!cli.settings().unwrap().enabled);
        };

        // A new token for the same bot and chat still requires a new review.
        let reviewed = alert_consent(&editor, Some("telegram"));
        cli.set_telegram(ROTATED_TOKEN, "42").unwrap();
        reject(&mut editor, Some("telegram"), &reviewed);

        let reviewed = alert_consent(&editor, Some("telegram"));
        cli.set_telegram(ROTATED_TOKEN, "43").unwrap();
        reject(&mut editor, Some("telegram"), &reviewed);

        // A second Settings session can replace a webhook without changing its ID.
        let reviewed = alert_consent(&editor, Some("discord"));
        change_alert(&mut second, "discord", &format!("{ROTATED_WEBHOOK:?}")).unwrap();
        reject(&mut editor, Some("discord"), &reviewed);

        // Resuming the selected destination may not turn on a different one.
        let reviewed = alert_consent(&editor, None);
        cli.choose(alerts::Destination::Telegram).unwrap();
        reject(&mut editor, None, &reviewed);

        let reviewed = alert_consent(&editor, Some("telegram"));
        cli.set_kind(alerts::Kind::Bell, true).unwrap();
        reject(&mut editor, Some("telegram"), &reviewed);

        let reviewed = alert_consent(&editor, None);
        cli.set_content(alerts::Content::Text).unwrap();
        reject(&mut editor, None, &reviewed);

        // Both forwarding review scopes include the independent origin choice.
        let all = alert_consent(&editor, None);
        let discord = alert_consent(&editor, Some("discord"));
        cli.set_origin(true).unwrap();
        reject(&mut editor, None, &all);
        reject(&mut editor, Some("discord"), &discord);

        // Restoring the old disclosure still requires a new review.
        let before_opt_out = alert_consent(&editor, Some("discord"));
        cli.set_origin(false).unwrap();
        cli.set_origin(true).unwrap();
        reject(&mut editor, Some("discord"), &before_opt_out);

        let reviewed = alert_consent(&editor, Some("telegram"));
        reject(&mut editor, Some("discord"), &reviewed);
        enable_alerts(&mut editor, Some("telegram"), &reviewed).unwrap();
        let settings = cli.settings().unwrap();
        assert!(settings.active(alerts::Destination::Telegram) && !settings.active(alerts::Destination::Discord));
        assert!(settings.mirrors(alerts::Kind::Bell) && settings.content == alerts::Content::Text);
    }

    #[test]
    fn browser_lifecycle_notice_preferences_are_scoped_to_a_reviewed_connection() {
        const WEBHOOK: &str = "https://discord.com/api/webhooks/12345/SYNTHETICsyntheticSYNTHETIC00";
        const REPLACEMENT: &str = "https://discord.com/api/webhooks/12345/SYNTHETICsyntheticSYNTHETIC01";
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        let open_alerts = || Alerts::at(&f.root.join("alerts"), &f.root.join("alert-state"));
        editor.setup.alerts = Some(open_alerts());
        let cli = open_alerts();
        cli.set_telegram("123456:SYNTHETICsyntheticSYNTHETIC00", "42").unwrap();
        cli.set_discord(WEBHOOK).unwrap();
        let opt_in = |editor: &mut Editor, consent: &str| {
            change_alert(
                editor,
                "notices",
                &format!(r#"{{"destination":"discord","enabled":true,"consent":{consent:?}}}"#),
            )
        };

        editor.setup.refresh_alerts();
        let reviewed = alert_consent(&editor, Some("discord"));
        cli.set_discord(REPLACEMENT).unwrap();
        assert!(opt_in(&mut editor, &reviewed).is_err());
        assert_eq!(cli.settings().unwrap().notices, [false, false, false]);

        // A provider token cannot opt another provider into lifecycle notices.
        let telegram = alert_consent(&editor, Some("telegram"));
        assert!(opt_in(&mut editor, &telegram).is_err());
        assert_eq!(cli.settings().unwrap().notices, [false, false, false]);

        let forwarding = alert_consent(&editor, Some("discord"));
        let state = opt_in(&mut editor, &forwarding).unwrap();
        let state = Value::parse(state.as_bytes()).unwrap();
        let alerts = field(state, "alerts");
        assert!(field(alerts, "health").is("Paused"));
        assert_eq!(field(alerts, "enabled").boolean(), Some(false));
        assert_eq!(field(field(alerts, "telegram"), "notices").boolean(), Some(false));
        assert_eq!(field(field(alerts, "discord"), "notices").boolean(), Some(true));
        assert_eq!(field(state, "dirty").boolean(), Some(false));
        assert_eq!(cli.settings().unwrap().notices, [false, true, false]);

        let error = enable_alerts(&mut editor, Some("discord"), &forwarding).unwrap_err();
        assert!(error.contains("Review them again"), "{error}");
        assert!(!cli.settings().unwrap().enabled, "forwarding cannot start from a review without the notice");

        change_alert(&mut editor, "notices", r#"{"destination":"discord","enabled":false}"#).unwrap();
        assert_eq!(cli.settings().unwrap().notices, [false, false, false]);
    }

    #[test]
    fn saving_hosted_destinations_is_explicit_and_disarms_the_replaced_destination() {
        const CAPABILITY: &str = concat!("milorelay_", "0123456789", "abcdefghij", "ABCDEFGHIJ", "9876543210", "_-x");
        const MANUAL: &str = "123456:syntheticSYNTHETICsynthetic00";
        const WEBHOOK: &str = "https://discord.com/api/webhooks/1234567891/synthetic_SYNTHETICsynthetic-01";
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), None);
        editor.setup.alerts = Some(Alerts::at(&f.root.join("alerts"), &f.root.join("alert-state")));
        editor.setup.refresh_alerts();
        let change = change_alert;
        let active = |alerts| ["telegram", "discord"].map(|target| field(field(alerts, target), "active").boolean());
        let forward = |editor: &mut Editor, destination: &str, enabled: bool| {
            if enabled {
                let consent = alert_consent(editor, Some(destination));
                enable_alerts(editor, Some(destination), &consent).unwrap()
            } else {
                change(editor, "forwarding", &format!(r#"{{"destination":{destination:?},"enabled":false}}"#)).unwrap()
            }
        };
        change(&mut editor, "telegram", &format!(r#"{{"token":"{MANUAL}","chat":"-1001234567890"}}"#)).unwrap();
        let consent = alert_consent(&editor, None);
        enable_alerts(&mut editor, None, &consent).unwrap();
        let error = change(&mut editor, "test", "\"discord\"").unwrap_err();
        assert!(error.contains("No Discord destination is saved"), "{error}");
        let telegram = format!(r#"{{"token":"{CAPABILITY}","chat":"42","hosted":true}}"#);
        let discord = format!(r#"{{"webhook":"{WEBHOOK}","hosted":true}}"#);
        assert_eq!(change(&mut editor, "telegram", &telegram).unwrap_err(), BAD_ACTION);
        assert_eq!(change(&mut editor, "discord", &discord).unwrap_err(), BAD_ACTION);

        let save_hosted = |editor: &mut Editor, destination| {
            let saved = editor.setup.alerts.as_ref().unwrap();
            match destination {
                alerts::Destination::Telegram => saved.set_hosted_telegram(CAPABILITY, "42"),
                alerts::Destination::Discord => saved.set_hosted_discord(WEBHOOK),
                alerts::Destination::Ntfy => unreachable!("no relay connects ntfy"),
            }
            .unwrap();
            change(editor, "refresh", "null").unwrap()
        };
        let state = save_hosted(&mut editor, alerts::Destination::Discord);
        assert!(!state.contains(WEBHOOK));
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert!(field(alerts, "destination").is("telegram"));
        assert_eq!(field(alerts, "enabled").boolean(), Some(true));
        assert_eq!(active(alerts), [Some(true), Some(false)]);

        let state = forward(&mut editor, "discord", true);
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert!(field(alerts, "destination").is("telegram"));
        assert_eq!(active(alerts), [Some(true), Some(true)]);

        let state = forward(&mut editor, "telegram", false);
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert_eq!(active(alerts), [Some(false), Some(true)]);
        forward(&mut editor, "telegram", true);

        let state = save_hosted(&mut editor, alerts::Destination::Telegram);
        assert!(!state.contains(CAPABILITY));
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert_eq!(active(alerts), [Some(false), Some(true)]);
        assert_eq!(field(field(alerts, "telegram"), "saved").boolean(), Some(true));

        editor.setup.alerts.as_ref().unwrap().choose(alerts::Destination::Discord).unwrap();
        change(&mut editor, "refresh", "null").unwrap();
        let consent = alert_consent(&editor, None);
        enable_alerts(&mut editor, None, &consent).unwrap();
        let state = save_hosted(&mut editor, alerts::Destination::Discord);
        let alerts = field(Value::parse(state.as_bytes()).unwrap(), "alerts");
        assert!(field(alerts, "destination").is("discord"));
        assert_eq!(field(alerts, "enabled").boolean(), Some(false));
        assert_eq!(active(alerts), [Some(false), Some(false)]);
    }

    #[test]
    fn discord_presence_is_one_saved_choice_that_only_an_explicit_action_changes() {
        const ID: &str = "1234567890123456789";
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let file = store.config.join("discord.conf");
        let mut editor = outside(store, None);
        // Enabled, the details, the person's own application, the status line, and what a choice makes public.
        let presence = |json: &str, shown: &str| {
            let state = Value::parse(json.as_bytes()).unwrap();
            let presence = field(state, "presence");
            let id = field(presence, "application_id");
            (
                field(presence, "enabled").boolean().unwrap(),
                field(presence, "details").string(8).unwrap().into_owned(),
                (!id.null()).then(|| id.string(19).unwrap().into_owned()),
                field(presence, "status").string(400).unwrap().into_owned(),
                field(field(presence, "public"), shown).string(900).unwrap().into_owned(),
            )
        };
        let start = editor.state();
        let (enabled, details, id, status, public) = presence(&start, "generic");
        assert!(!enabled && id.is_none());
        assert_eq!(details, "generic");
        assert_eq!(status, "Milo is not connected to Discord and shows nothing there.");
        assert_eq!(public, presence::public(presence::Details::Generic, false));
        // The page holds what every choice would make public before any is turned on.
        for choice in presence::Details::ALL {
            assert_eq!(presence(&start, choice.value()).4, presence::public(choice, false));
        }
        let official = field(field(Value::parse(start.as_bytes()).unwrap(), "presence"), "official_id");
        assert!(official.is("1573574411418599586"));

        let draft = set(&mut editor, "workflow.tab_titles", "true");
        for request in [
            r#""action":"presence""#,
            r#""action":"presence","value":"yes""#,
            r#""action":"presence","value":true"#,
            r#""action":"presence","value":"1234567890123456789""#,
            r#""action":"presence","field":"details","value":"titles""#,
            r#""action":"presence","field":"details","value":true"#,
            r#""action":"presence","field":"application","value":1234567890123456789"#,
            r#""action":"presence","field":"application","value":"12345678901234567890""#,
            r#""action":"presence","field":"token","value":"secret""#,
            r#""action":"presence","value":"off","group":"preferences""#,
        ] {
            assert_eq!(action(&mut editor, request).unwrap_err(), BAD_ACTION, "{request}");
        }
        assert_eq!(editor.state(), draft);
        assert!(!file.exists());

        // Turning it on needs no application ID: Milo's own is used.
        let on = action(&mut editor, r#""action":"presence","value":"on""#).unwrap();
        let (enabled, details, id, ..) = presence(&on, "generic");
        assert!(enabled && id.is_none());
        assert_eq!(details, "generic");
        assert_eq!(fs::read_to_string(&file).unwrap(), "presence = true\n");
        let state = Value::parse(on.as_bytes()).unwrap();
        assert!(field(field(state, "message"), "text").string(400).unwrap().starts_with("Discord presence is on."));
        assert_eq!(field(state, "dirty").boolean(), Some(true), "the pane preference draft is kept");
        assert!(!editor.setup.store().unwrap().config.join("preferences.conf").exists());

        let both = action(&mut editor, r#""action":"presence","field":"details","value":"both""#).unwrap();
        assert_eq!(presence(&both, "both").1, "both");
        let own = action(&mut editor, &format!(r#""action":"presence","field":"application","value":"{ID}""#)).unwrap();
        let (_, _, id, _, public) = presence(&own, "both");
        assert_eq!(id.as_deref(), Some(ID), "the ID survives as text");
        assert_eq!(
            public,
            presence::public(presence::Details::Both, true),
            "the notice names the person's own application"
        );
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!("presence = true\napplication_id = {ID}\ndetails = both\n")
        );

        let off = action(&mut editor, r#""action":"presence","value":"off""#).unwrap();
        let (enabled, details, id, status, _) = presence(&off, "both");
        assert!(!enabled);
        assert_eq!((details.as_str(), id.as_deref()), ("both", Some(ID)), "the choices are remembered for next time");
        assert_eq!(status, "Milo is not connected to Discord and shows nothing there.");

        let reset = action(&mut editor, r#""action":"presence","field":"application","value":"official""#).unwrap();
        assert!(presence(&reset, "generic").2.is_none());
        action(&mut editor, r#""action":"presence","field":"details","value":"generic""#).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "presence = false\n");

        // Another surface changed the choice; the page shows what is saved now.
        fs::write(&file, "presence = true\ndetails = project\n").unwrap();
        let (enabled, details, ..) = presence(&editor.state(), "project");
        assert!(enabled);
        assert_eq!(details, "project");
    }

    #[test]
    fn discord_presence_changes_only_from_the_choice_the_page_showed() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let file = store.config.join("discord.conf");
        let mut editor = outside(store, None);
        let presence = |state: &str| {
            let presence = field(Value::parse(state.as_bytes()).unwrap(), "presence");
            (field(presence, "enabled").boolean().unwrap(), field(presence, "details").string(8).unwrap().into_owned())
        };
        // The page asked "Turn on?" beside the words for no names. Meanwhile, as milo presence
        // details both does, another surface chose both names.
        assert_eq!(presence(&editor.state()), (false, "generic".to_owned()));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "presence = false\ndetails = both\n").unwrap();
        let refused = action(&mut editor, r#""action":"presence","value":"on""#).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "presence = false\ndetails = both\n");
        assert_eq!(presence(&refused), (false, "both".to_owned()));
        let state = Value::parse(refused.as_bytes()).unwrap();
        assert!(field(field(state, "message"), "text").string(400).unwrap().contains("changed elsewhere"));
        // Now the page shows both names, and turning on beside those words is an answer.
        assert!(presence(&action(&mut editor, r#""action":"presence","value":"on""#).unwrap()).0);

        // The page believes presence is off, so it adds a name without asking. It is on.
        fs::write(&file, "presence = false\n").unwrap();
        assert_eq!(presence(&editor.state()), (false, "generic".to_owned()));
        fs::write(&file, "presence = true\n").unwrap();
        action(&mut editor, r#""action":"presence","field":"details","value":"both""#).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "presence = true\n");
        // Turning off never waits for a review.
        fs::write(&file, "presence = true\ndetails = both\n").unwrap();
        assert!(!presence(&action(&mut editor, r#""action":"presence","value":"off""#).unwrap()).0);
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::layout::Side;
    use super::*;
    use crate::fixture::Fixture;
    use std::fs;

    fn fixture_store(folder: &Fixture) -> Store {
        Store {
            init: folder.root.join("init.lua"),
            config: folder.root.join("config"),
            state: folder.root.join("state"),
            claude: folder.root.join("claude.json"),
            claude_state: None,
        }
    }

    fn outside(store: Store, root: Option<&Path>) -> Editor {
        Editor::new(Some(store), PaneContext::Standalone, None, root.map(Path::to_path_buf), None, |_| {
            panic!("outside Rex must never run an integration command")
        })
    }

    impl Editor {
        pub(crate) fn test_outside(folder: &Fixture) -> Self {
            outside(fixture_store(folder), None)
        }
    }

    fn action(editor: &mut Editor, fields: &str) -> Result<String, String> {
        editor.action(format!("{{\"version\":{}, {fields}}}", editor.version).as_bytes())
    }

    #[test]
    fn preferences_saved_in_the_browser_are_read_after_a_restart() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut first = outside(store.clone(), Some(&f.root));
        action(&mut first, r#""action":"set","field":"appearance.icons","value":"off""#).unwrap();
        action(&mut first, r#""action":"set","field":"workflow.project_mode","value":"pin""#).unwrap();
        assert!(!store.config.exists(), "a draft writes nothing");
        action(&mut first, r#""action":"save","group":"preferences","scope":"global""#).unwrap();
        drop(first);

        let second = outside(store.clone(), Some(&f.root));
        assert!(!second.setup.prefs_dirty());
        assert_eq!(second.setup.prefs.icons, IconMode::Off);
        assert_eq!(second.setup.prefs.project_mode, ProjectMode::Pin);
        let saved = std::fs::File::open(crate::preferences::layer_file(&store.config, None)).unwrap();
        assert_eq!(crate::sys::file_security(&saved).unwrap(), crate::sys::private_security().unwrap());
    }

    #[test]
    fn a_worktree_layout_saved_in_the_browser_is_read_after_a_restart() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut first = outside(store.clone(), Some(&f.root));
        action(&mut first, r#""action":"set","field":"layout.side","value":"left""#).unwrap();
        action(&mut first, r#""action":"set","field":"layout.width","value":0.41"#).unwrap();
        let saved = action(&mut first, r#""action":"save","group":"layout","scope":"worktree""#).unwrap();
        assert!(saved.contains("Rex integration unchanged."), "{saved}");
        drop(first);

        let second = outside(store.clone(), Some(&f.root));
        assert!(!second.setup.dirty());
        assert_eq!(second.setup.layout.geometry.side, Side::Left);
        assert_eq!(second.setup.layout.width, "0.41");
        assert!(!store.init.exists(), "a layout saved outside Rex leaves Rex's settings alone");
    }

    #[test]
    fn settings_move_between_hosts_and_the_import_can_be_taken_back() {
        let (first, second) = (Fixture::folder(), Fixture::folder());
        let (from, to) = (fixture_store(&first), fixture_store(&second));
        for (store, icons) in [(&from, "plain"), (&to, "off")] {
            fs::create_dir(&store.config).unwrap();
            fs::write(crate::preferences::layer_file(&store.config, None), format!("icons = {icons}\n")).unwrap();
        }
        let mut editor = outside(from, None);
        let TransferReply::Data(json) =
            editor.transfer(br#"{"action":"export","groups":["appearance"],"scope":"global"}"#)
        else {
            panic!("the export was refused")
        };
        let bundle = Value::parse(json.as_bytes()).unwrap().fields(["bundle"])[0].unwrap().string(4096).unwrap();
        assert!(bundle.contains("icons = plain"), "{bundle}");

        let global = crate::preferences::layer_file(&to.config, None);
        let mut editor = outside(to, None);
        let bundle = Quoted(&bundle);
        let TransferReply::Data(json) =
            editor.transfer(format!(r#"{{"action":"preview","bundle":{bundle}}}"#).as_bytes())
        else {
            panic!("the preview was refused")
        };
        let basis = Value::parse(json.as_bytes()).unwrap().fields(["basis"])[0].unwrap().string(16).unwrap();
        assert_eq!(fs::read_to_string(&global).unwrap(), "icons = off\n", "a preview changed a file");
        let apply = format!(r#"{{"action":"apply","bundle":{bundle},"basis":"{basis}","version":{}}}"#, editor.version);
        assert!(matches!(editor.transfer(apply.as_bytes()), TransferReply::Changed(_)));
        assert_eq!(fs::read_to_string(&global).unwrap(), "icons = plain\n");

        let undo = format!(r#"{{"action":"undo","version":{}}}"#, editor.version);
        assert!(matches!(editor.transfer(undo.as_bytes()), TransferReply::Changed(_)));
        assert_eq!(fs::read_to_string(&global).unwrap(), "icons = off\n");
        assert!(crate::alerts::Alerts::real().is_none());
        assert!(editor.state().contains(r#""alerts":null"#));
    }

    #[test]
    fn the_page_is_told_why_alerts_presence_and_rex_are_missing() {
        let f = Fixture::folder();
        let mut editor = outside(fixture_store(&f), Some(&f.root));
        editor.host = Host::probe(false, || None);
        let state = editor.state();
        let page = Value::parse(state.as_bytes()).unwrap_or_else(|| panic!("{state}"));
        let [alerts, presence, unsupported, host] = page.fields(["alerts", "presence", "unsupported", "host"]);
        assert!(alerts.unwrap().null() && presence.unwrap().null(), "{state}");
        let [alerts, presence, automation] = unsupported.unwrap().fields(["alerts", "presence", "automation"]);
        for reason in [alerts, presence, automation] {
            assert_eq!(reason.unwrap().string(64).as_deref(), Some("Not supported on Windows yet"), "{state}");
        }
        let [rex, reason] = host.unwrap().fields(["rex", "rex_unsupported"]);
        assert!(rex.unwrap().null(), "{state}");
        let expected = "Rex integration is not supported on Windows yet. The panes work without it.";
        assert_eq!(reason.unwrap().string(128).as_deref(), Some(expected), "{state}");
    }

    #[test]
    fn doctor_reads_the_layout_saved_in_the_browser_and_says_the_rest_is_not_supported() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), Some(&f.root));
        action(&mut editor, r#""action":"set","field":"layout.side","value":"left""#).unwrap();
        action(&mut editor, r#""action":"set","field":"layout.width","value":0.41"#).unwrap();
        action(&mut editor, r#""action":"save","group":"layout","scope":"worktree""#).unwrap();
        let report = doctor::report_for(&store, Some(&f.root)).unwrap();
        assert!(report.contains("\nSaved sidebar: 41.0% wide, left (worktree override)\n"), "{report}");
        assert!(
            report.contains("\nLive sidebar: not observed (Rex integration is not supported on Windows yet)\n"),
            "{report}"
        );
        assert!(report.ends_with("\nClaude status line: not installed"), "{report}");
        assert!(!store.init.exists(), "doctor wrote Rex's settings");
    }

    #[test]
    fn the_claude_status_line_is_written_for_git_bash_and_taken_out_again() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), Some(&f.root));
        assert!(editor.state().contains(r#""claude_status":"Not enabled""#), "{}", editor.state());
        action(&mut editor, r#""action":"set","field":"account.claude_limits","value":true"#).unwrap();
        action(&mut editor, r#""action":"save","group":"account","scope":"account""#).unwrap();
        let settings = fs::read_to_string(&store.claude).unwrap();
        let exe = rex_files::executable().unwrap();
        let exe = crate::sys::plain_path(exe).to_str().unwrap().replace('\\', "/");
        assert!(settings.contains(&format!(r#""command": "'{exe}' claude-status""#)), "{settings}");
        assert!(exe.as_bytes()[1..].starts_with(b":/"), "{exe}");
        assert!(editor.state().contains(r#""claude_status":"Managed by Milo""#), "{}", editor.state());
        let report = doctor::report_for(&store, Some(&f.root)).unwrap();
        assert!(report.ends_with("\nClaude status line: managed by Milo"), "{report}");

        action(&mut editor, r#""action":"set","field":"account.claude_limits","value":false"#).unwrap();
        action(&mut editor, r#""action":"save","group":"account","scope":"account""#).unwrap();
        assert!(!store.claude.exists() && !store.claude_note().exists(), "Milo left its status line behind");
    }

    #[test]
    fn a_layout_save_refuses_while_another_save_holds_the_lock() {
        let f = Fixture::folder();
        let store = fixture_store(&f);
        let mut editor = outside(store.clone(), Some(&f.root));
        action(&mut editor, r#""action":"set","field":"layout.side","value":"right""#).unwrap();
        let profiles = store.config.join("layouts");
        std::fs::create_dir_all(&profiles).unwrap();
        let busy = lock::setup(&profiles).unwrap();
        let refused = action(&mut editor, r#""action":"save","group":"layout","scope":"worktree""#).unwrap_err();
        assert!(refused.contains("Another setup is saving"), "{refused}");
        drop(busy);
        action(&mut editor, r#""action":"save","group":"layout","scope":"worktree""#).unwrap();
    }
}
