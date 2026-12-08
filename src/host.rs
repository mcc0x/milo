//! Says which computer this Milo runs on, which Rex serves it, and whether
//! that Rex is one Milo was checked with.
//!
//! Someone with several Rex hosts sees the same Milo on each. The name here
//! is what tells them apart in `milo doctor` and in the browser editor,
//! above all when the editor of another host is open on this computer.

use std::fmt::Write as _;
use std::path::Path;

use crate::native::trusted::safe_path_text;
use crate::rex::program::{Search, Source};
use crate::rex::{self, ApiRange, CommandReport, ServerReport, Viewers};

/// The latest revision of Rex's control API that Milo's Lua files and calls were checked against.
pub(crate) const CHECKED_API: u64 = 37;
/// Rex 1.0.0 and 1.0.1 were also checked, before the revision 37 previews.
const STABLE_API: u64 = 31;

const OLDER: &str = "The reported Rex API range ends below Milo’s checked revision. Update Rex on this host.";
const NEWER: &str =
    "This Rex is newer than the one Milo was checked with. Milo’s checked revision is inside the reported API range.";
const MINIMUM_NEWER: &str = "The reported Rex API range starts above Milo’s checked revision.";
const NOT_FOUND: &str = if cfg!(target_os = "macos") {
    "not found on PATH, in REX_BIN_DIR or in /Applications/Rex.app"
} else {
    "not found on PATH or in REX_BIN_DIR"
};
const REX_UNSUPPORTED: &str = "Rex integration is not supported on Windows yet. The panes work without it.";
const DORMANT: &str = "Rex server: not running. systemd starts it at the first connection, so Milo did not ask it; any rex command starts it\n";
const COMMAND_DIFFERS: &str =
    "The rex command and the Rex server are different versions. Restart or update Rex before saving a layout.";
const RESTART_ENDS: &str = "A restart ends the programs running in Rex, and Milo restarts nothing";
const RESTART_SIDEBAR: &str =
    "Sidebar panes that Rex does not start again come back as shells; Arrange This Tab rebuilds them";

pub(crate) struct Host {
    /// This computer's own short name. It stays on this computer and in pages it serves.
    pub name: String,
    pub rex: Option<Rex>,
    /// Whether the Rex server here is dormant, and so was left unasked.
    pub(crate) dormant: bool,
    pub(crate) command: CommandReport,
    /// Where the `rex` command was looked for, and which one Milo runs.
    pub(crate) program: Search,
    /// Whether this editor was started to be opened from another computer.
    pub forwarded: bool,
    /// Whether the server asked is on this computer, so Milo can say how to restart it.
    /// How to restart the server asked, when it is this person's own on this computer.
    pub(crate) restart: Option<&'static str>,
}

/// A Rex server that answered, and what could be learned beside it.
pub(crate) struct Rex {
    pub server: ServerReport,
    pub viewers: Option<Viewers>,
}

/// How the Rex on this host compares with the one Milo was checked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compatibility {
    Checked(u64),
    /// Newer than the checked revision it names, and still covering it.
    Newer(u64),
    Older,
    MinimumNewer,
    Unknown,
}

impl Compatibility {
    fn name(self) -> &'static str {
        match self {
            Self::Checked(_) => "checked",
            Self::Newer(_) => "newer",
            Self::Older => "older",
            Self::MinimumNewer => "minimum_newer",
            Self::Unknown => "unknown",
        }
    }

    /// What Health and Doctor warn about, if anything.
    fn warning(self) -> Option<&'static str> {
        match self {
            Self::Checked(_) | Self::Newer(_) | Self::Unknown => None,
            Self::Older => Some(OLDER),
            Self::MinimumNewer => Some(MINIMUM_NEWER),
        }
    }

    fn checked_api(self) -> u64 {
        match self {
            Self::Checked(revision) | Self::Newer(revision) => revision,
            _ => CHECKED_API,
        }
    }

    fn note(self) -> &'static str {
        match self {
            Self::Checked(_) => "Milo’s checked revision is inside the reported API range.",
            Self::Newer(_) => NEWER,
            Self::Older => OLDER,
            Self::MinimumNewer => MINIMUM_NEWER,
            Self::Unknown => "Cannot tell whether the reported API range includes Milo’s checked revision.",
        }
    }
}

impl ApiRange {
    /// A bound the server left out was read as 0, so a server that names only its newest
    /// revision covers everything up to it, and one that names neither is at revision 0: a Rex
    /// from before the fields existed, older than any Milo was checked with. Only a bound that
    /// was sent and could not be read, or a range that ends before it starts, is unknown.
    fn compatibility(self) -> Compatibility {
        match (self.min, self.max) {
            (Some(min), Some(max)) if min > max => Compatibility::Unknown,
            (_, Some(max)) if max < STABLE_API => Compatibility::Older,
            (Some(min), Some(max)) if max < CHECKED_API => {
                if min > STABLE_API {
                    Compatibility::Older
                } else if max == STABLE_API {
                    Compatibility::Checked(STABLE_API)
                } else {
                    // Between stable Rex and the preview Milo was checked with.
                    Compatibility::Newer(STABLE_API)
                }
            }
            (Some(min), _) if min > CHECKED_API => Compatibility::MinimumNewer,
            (Some(_), Some(max)) if max > CHECKED_API => Compatibility::Newer(CHECKED_API),
            (Some(_), Some(_)) => Compatibility::Checked(CHECKED_API),
            _ => Compatibility::Unknown,
        }
    }
}

/// A bound is missing here only where the server sent something that is not a revision, which
/// to the person reading is a revision it did not report.
impl std::fmt::Display for ApiRange {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.min, self.max) {
            (Some(min), Some(max)) if min == max => write!(out, "API {max}"),
            (Some(min), Some(max)) if min < max => write!(out, "API {min}–{max}"),
            (Some(min), Some(max)) => write!(out, "API {min}–{max} (invalid range)"),
            (None, Some(max)) => write!(out, "API {max} (minimum not reported)"),
            (Some(min), None) => write!(out, "API {min} (maximum not reported)"),
            (None, None) => out.write_str("API range not reported"),
        }
    }
}

impl Rex {
    /// Enough of Rex's host ID to tell two hosts apart at a glance.
    fn short_id(&self) -> Option<&str> {
        self.server.host_id.as_deref().map(|id| &id[..8])
    }
}

impl Host {
    /// Asks this computer and the Rex server of this terminal. It starts no server: one that
    /// systemd would start at the first connection is reported as dormant and not asked.
    /// A caller that already checked where the apps are can reuse that answer.
    /// Windows asks nothing: the bare `rex` command is searched in the working directory there, and
    /// Milo's Rex integration is not ported to Windows yet.
    pub(crate) fn probe(forwarded: bool, viewers: impl FnOnce() -> Option<Viewers>) -> Option<Self> {
        if cfg!(windows) {
            let (command, program) = (CommandReport::Unavailable, Search::default());
            let restart = None;
            return Some(Self {
                name: computer_name(),
                rex: None,
                dormant: false,
                command,
                program,
                forwarded,
                restart,
            });
        }
        if cfg!(test) {
            return None;
        }
        let rex = rex::server_report().map(|server| Rex { server, viewers: viewers() });
        let dormant = rex.is_none() && rex::dormant();
        let (command, program) = (rex::command_version(), rex::program::search());
        Some(Self { name: computer_name(), rex, dormant, command, program, forwarded, restart: rex::restart_steps() })
    }

    pub(crate) fn warning(&self) -> Option<&'static str> {
        self.rex.as_ref().and_then(|rex| rex.server.api.compatibility().warning()).or_else(|| self.build_warning())
    }

    fn build_warning(&self) -> Option<&'static str> {
        let server = self.rex.as_ref()?.server.version.as_ref()?;
        let CommandReport::Reported(command) = &self.command else { return None };
        (server != command.version.as_ref()?).then_some(COMMAND_DIFFERS)
    }

    fn report_command(&self, out: &mut String) {
        match &self.command {
            CommandReport::Missing => match &self.program.shells {
                Some(shells) => write!(
                    out,
                    "not found. {} is on PATH, but Milo runs no rex from the current project or folder, \
                     or from a PATH entry that is not written in full",
                    shown(shells)
                )
                .unwrap(),
                None => out.push_str(NOT_FOUND),
            },
            CommandReport::Unavailable => out.push_str("version and API unavailable"),
            CommandReport::Reported(command) => {
                let version = command.version.as_deref().unwrap_or("version not reported");
                if command.version.is_some()
                    && command.api.max.is_some()
                    && self
                        .rex
                        .as_ref()
                        .is_some_and(|rex| rex.server.version == command.version && rex.server.api == command.api)
                {
                    out.push_str("same reported version and API");
                } else {
                    write!(out, "{version}, {}", command.api).unwrap();
                }
            }
        }
    }

    /// Names the `rex` Milo runs, when it is not the one a shell would run from `PATH`.
    fn report_program(&self, out: &mut String) {
        let Some(found) = self.program.found.as_ref().filter(|_| !self.program.found_the_shells()) else { return };
        let place = match found.source {
            Source::BinDir => "named by REX_BIN_DIR",
            Source::Path => "on PATH",
            Source::Server => "the Rex server that started Milo",
            Source::App => "inside Rex for Mac",
        };
        write!(out, "Rex command used: {} ({place}; ", shown(&found.path)).unwrap();
        match &self.program.shells {
            Some(shells) => writeln!(out, "a shell would run {} from PATH)", shown(shells)).unwrap(),
            None => out.push_str("no rex is on PATH)\n"),
        }
    }

    /// The lines `milo doctor` prints about the host.
    pub(crate) fn report(&self, out: &mut String) {
        let Some(rex) = &self.rex else {
            writeln!(out, "Host: {}", self.name).unwrap();
            out.push_str(if cfg!(windows) {
                "Managed Rex panes: not supported on Windows; standalone panes are available\n"
            } else if self.dormant {
                DORMANT
            } else {
                "Rex server: none answered; the panes work without it\n"
            });
            if !cfg!(windows) {
                out.push_str("Rex command: ");
                self.report_command(out);
                out.push('\n');
                self.report_program(out);
            }
            return;
        };
        write!(out, "Host: {}", self.name).unwrap();
        if let Some(id) = rex.short_id() {
            write!(out, " (Rex host {id})").unwrap();
        }
        out.push('\n');
        let version = rex.server.version.as_deref().unwrap_or("version not reported");
        write!(out, "Rex server: {version}, {}; rex command: ", rex.server.api).unwrap();
        self.report_command(out);
        out.push('\n');
        self.report_program(out);
        let compatibility = rex.server.api.compatibility();
        writeln!(out, "Rex compatibility: checked with API {}. {}", compatibility.checked_api(), compatibility.note())
            .unwrap();
        if let Some(warning) = self.build_warning() {
            writeln!(out, "Rex builds: {warning}").unwrap();
            // A server on another host is restarted there, which this computer cannot say how to do.
            if let Some(steps) = self.restart {
                writeln!(out, "Rex restart: {steps}. {RESTART_ENDS}. {RESTART_SIDEBAR}.").unwrap();
            }
        }
        out.push_str(match rex.viewers {
            Some(Viewers::Here) => "Rex apps: open on this computer\n",
            Some(Viewers::Elsewhere) => {
                "Rex apps: connected from another device only; on that computer, milo web --host LABEL opens these settings\n"
            }
            Some(Viewers::Nobody) => "Rex apps: none connected\n",
            None => "Rex apps: unknown\n",
        });
    }

    /// What the browser editor shows about the host.
    pub(crate) fn json(&self, out: &mut String) {
        write!(out, "{{\"name\":{},\"forwarded\":{},\"rex\":", rex::json(&self.name), self.forwarded).unwrap();
        let Some(rex) = &self.rex else {
            if cfg!(windows) {
                write!(out, "null,\"rex_unsupported\":{}}}", rex::json(REX_UNSUPPORTED)).unwrap();
            } else {
                out.push_str("null,\"rex_command\":");
                self.command_json(out);
                write!(out, ",\"rex_command_status\":\"{}\"}}", self.command_status()).unwrap();
            }
            return;
        };
        let compatibility = rex.server.api.compatibility();
        let viewers = match rex.viewers {
            Some(Viewers::Here) => "\"here\"",
            Some(Viewers::Elsewhere) => "\"elsewhere\"",
            Some(Viewers::Nobody) => "\"nobody\"",
            None => "null",
        };
        write!(
            out,
            "{{\"host_id\":{},\"version\":{},\"api\":{},\"api_min\":{},\"checked_api\":{},\"command\":",
            json_string(rex.short_id()),
            json_string(rex.server.version.as_deref()),
            json_bound(rex.server.api.max),
            json_bound(rex.server.api.min),
            compatibility.checked_api(),
        )
        .unwrap();
        self.command_json(out);
        write!(
            out,
            ",\"compatibility\":\"{}\",\"warning\":{},\"note\":{},\"build_warning\":{},\"viewers\":{viewers}}},\"rex_command_status\":\"{}\"}}",
            compatibility.name(),
            self.warning().is_some(),
            rex::json(compatibility.note()),
            json_string(self.build_warning()),
            self.command_status(),
        )
        .unwrap();
    }

    fn command_status(&self) -> &'static str {
        match self.command {
            CommandReport::Missing => "missing",
            CommandReport::Unavailable => "unavailable",
            CommandReport::Reported(_) => "reported",
        }
    }

    fn command_json(&self, out: &mut String) {
        if let CommandReport::Reported(command) = &self.command {
            write!(
                out,
                "{{\"version\":{},\"api\":{},\"api_min\":{}}}",
                json_string(command.version.as_deref()),
                json_bound(command.api.max),
                json_bound(command.api.min),
            )
            .unwrap();
        } else {
            out.push_str("null");
        }
    }
}

/// A path as Doctor prints it. One with a control character in it is not shown.
fn shown(path: &Path) -> std::borrow::Cow<'_, str> {
    if safe_path_text(path) { path.to_string_lossy() } else { "a path that cannot be shown".into() }
}

fn json_string(value: Option<&str>) -> String {
    value.map_or_else(|| "null".into(), rex::json)
}

fn json_bound(value: Option<u64>) -> String {
    value.map_or_else(|| "null".into(), |value| value.to_string())
}

/// The first label of this computer's host name, kept to letters a page or a
/// terminal shows as they are.
fn computer_name() -> String {
    // A development build can be shown with a made-up name, for a test or a screenshot.
    #[cfg(debug_assertions)]
    if let Some(name) = std::env::var_os("MILO_TEST_HOST_NAME").and_then(|name| name.into_string().ok()) {
        return short_name(name.as_bytes());
    }
    #[cfg(windows)]
    {
        short_name(std::env::var("COMPUTERNAME").unwrap_or_default().as_bytes())
    }
    #[cfg(unix)]
    {
        let mut buffer = [0u8; 256];
        // SAFETY: The buffer is writable for the length given, and one byte is
        // kept back so that the name always ends in a NUL.
        let failed = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) } != 0;
        let len = buffer.iter().position(|&byte| byte == 0).unwrap_or(0);
        short_name(if failed { &[] } else { &buffer[..len] })
    }
}

fn short_name(full: &[u8]) -> String {
    let label = full.split(|&byte| byte == b'.').next().unwrap_or_default();
    let name: String = label
        .iter()
        .take(63)
        .map(|&byte| char::from(byte))
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    if name.is_empty() { "this computer".into() } else { name }
}

#[cfg(test)]
mod tests {
    const STEPS: &str = "run rex server stop, then rex server start";
    #[cfg(unix)]
    use super::NOT_FOUND;
    use super::{
        CHECKED_API, COMMAND_DIFFERS, Compatibility, Host, OLDER, RESTART_ENDS, RESTART_SIDEBAR, Rex, short_name,
    };
    use crate::rex::program::Search;
    #[cfg(unix)]
    use crate::rex::program::{Found, Source};
    use crate::rex::{ApiRange, CommandReport, CommandVersion, ServerReport, Viewers};

    fn host(max: u64, viewers: Viewers) -> Host {
        let version = Some("0.1.0".into());
        let api = ApiRange { min: Some(0), max: Some(max) };
        let server = ServerReport { version, api, host_id: Some("d4744373-81e8-4cdb-a5be-9a5be80c2c4a".into()) };
        let command = CommandReport::Reported(CommandVersion { version: server.version.clone(), api });
        let rex = Some(Rex { server, viewers: Some(viewers) });
        Host {
            name: "studio".into(),
            rex,
            dormant: false,
            command,
            program: Search::default(),
            forwarded: false,
            restart: Some(STEPS),
        }
    }

    #[test]
    fn compatibility_uses_only_reported_api_bounds() {
        for (min, max, expected) in [
            (Some(0), Some(31), Compatibility::Checked(31)),
            (Some(31), Some(31), Compatibility::Checked(31)),
            // Between stable Rex and the preview: newer than the stable revision it covers.
            (Some(0), Some(34), Compatibility::Newer(31)),
            (Some(31), Some(36), Compatibility::Newer(31)),
            (Some(32), Some(36), Compatibility::Older),
            (Some(32), Some(37), Compatibility::Checked(37)),
            (Some(37), Some(40), Compatibility::Newer(37)),
            (Some(38), Some(40), Compatibility::MinimumNewer),
            (Some(38), None, Compatibility::MinimumNewer),
            (None, Some(30), Compatibility::Older),
            (Some(0), Some(30), Compatibility::Older),
            (Some(0), None, Compatibility::Unknown),
            (None, Some(31), Compatibility::Unknown),
            (None, Some(40), Compatibility::Unknown),
            (None, None, Compatibility::Unknown),
            (Some(0), Some(0), Compatibility::Older),
            (Some(32), Some(30), Compatibility::Unknown),
        ] {
            assert_eq!(ApiRange { min, max }.compatibility(), expected, "{min:?} to {max:?}");
        }
    }

    /// What Doctor says of a server that answered `reply` to `rex whoami --json`.
    fn doctor_for(reply: &str) -> String {
        let server = crate::rex::parse_server(reply.as_bytes()).unwrap();
        let command = CommandReport::Reported(CommandVersion { version: server.version.clone(), api: server.api });
        let rex = Some(Rex { server, viewers: Some(Viewers::Nobody) });
        let mut out = String::new();
        Host {
            name: "studio".into(),
            rex,
            dormant: false,
            command,
            program: Search::default(),
            forwarded: false,
            restart: Some(STEPS),
        }
        .report(&mut out);
        out
    }

    #[test]
    fn a_rex_that_reports_no_minimum_is_read_as_starting_at_revision_0() {
        // Rex 1.0 answers with its newest revision and no minimum.
        let preview = doctor_for(r#"{"rex_version":"1.0.2-preview.2","api_revision":37}"#);
        assert!(
            preview.contains(
                "Rex server: 1.0.2-preview.2, API 0–37; rex command: same reported version and API\n\
                 Rex compatibility: checked with API 37. Milo’s checked revision is inside the reported API range.\n"
            ),
            "{preview}"
        );
        let stable = doctor_for(r#"{"rex_version":"1.0.1","api_revision":31}"#);
        assert!(
            stable.contains(
                "Rex compatibility: checked with API 31. Milo’s checked revision is inside the reported API range."
            ),
            "{stable}"
        );
        for said in [&preview, &stable] {
            assert!(!said.contains("not reported") && !said.contains("Cannot tell"), "{said}");
        }
    }

    #[test]
    fn a_rex_from_before_the_revision_fields_is_older_and_an_unreadable_one_is_unknown() {
        let before = doctor_for(r#"{"rex_version":"0.0.9"}"#);
        assert!(before.contains("Rex server: 0.0.9, API 0; ") && before.contains(OLDER), "{before}");
        for unreadable in [r#"{"api_revision":"37"}"#, r#"{"api_revision":37,"api_min_revision":null}"#] {
            let said = doctor_for(unreadable);
            assert!(said.contains(Compatibility::Unknown.note()) && said.contains("not reported"), "{said}");
            assert!(!said.contains(OLDER), "{said}");
        }
    }

    #[test]
    fn doctor_names_the_host_its_rex_and_where_it_is_seen_from() {
        let mut out = String::new();
        let mut host = host(CHECKED_API, Viewers::Elsewhere);
        host.report(&mut out);
        assert_eq!(
            out,
            format!(
                "Host: studio (Rex host d4744373)\n\
                 Rex server: 0.1.0, API 0–{CHECKED_API}; rex command: same reported version and API\n\
                 Rex compatibility: checked with API {CHECKED_API}. Milo’s checked revision is inside the reported API range.\n\
                 Rex apps: connected from another device only; on that computer, milo web --host LABEL opens these settings\n"
            )
        );
        let CommandReport::Reported(command) = &mut host.command else { panic!() };
        command.api.max = Some(CHECKED_API + 9);
        assert_eq!(host.warning(), None, "a different maximum alone does not imply a different build");
        let CommandReport::Reported(command) = &mut host.command else { panic!() };
        command.api.max = Some(CHECKED_API);
        command.version = Some("0.1.1".into());
        assert_eq!(host.warning(), Some(COMMAND_DIFFERS));
        out.clear();
        host.report(&mut out);
        assert!(out.contains(&format!("rex command: 0.1.1, API 0–{CHECKED_API}")), "{out}");
        assert!(out.contains(&format!("Rex builds: {COMMAND_DIFFERS}")), "{out}");
        assert!(out.contains(&format!("Rex restart: {STEPS}. {RESTART_ENDS}. {RESTART_SIDEBAR}.\n")), "{out}");
        // A server on another host is restarted there; this computer gives no steps for it.
        host.restart = None;
        out.clear();
        host.report(&mut out);
        assert!(out.contains("Rex builds: ") && !out.contains("Rex restart"), "{out}");
        host.restart = Some(STEPS);
        host.rex.as_mut().unwrap().server.api = ApiRange { min: Some(CHECKED_API + 1), max: Some(CHECKED_API + 9) };
        assert_eq!(host.warning(), Compatibility::MinimumNewer.warning());
        assert_eq!(host.build_warning(), Some(COMMAND_DIFFERS), "both warnings are available");
        host.rex.as_mut().unwrap().server.version = None;
        assert_eq!(host.build_warning(), None, "unknown build identity does not imply skew");
        #[cfg(unix)]
        {
            let mut without = String::new();
            host.rex = None;
            host.report(&mut without);
            assert!(without.contains("Rex server: none answered; the panes work without it\nRex command: 0.1.1"));
            host.command = CommandReport::Unavailable;
            without.clear();
            host.report(&mut without);
            assert!(without.ends_with("Rex command: version and API unavailable\n"));
            host.command = CommandReport::Missing;
            without.clear();
            host.report(&mut without);
            assert!(without.ends_with(&format!("Rex command: {NOT_FOUND}\n")), "{without}");
            assert!(NOT_FOUND.starts_with("not found on PATH"), "the editor's Health page says the same");
            // A server that systemd holds back was not asked, and Doctor does not say it failed to answer.
            host.dormant = true;
            without.clear();
            host.report(&mut without);
            assert!(!without.contains("none answered"), "{without}");
            assert!(
                without.contains(
                    "Rex server: not running. systemd starts it at the first connection, so Milo did not ask it; \
                     any rex command starts it\nRex command: "
                ),
                "{without}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn doctor_names_the_rex_it_runs_when_a_shell_would_not_find_the_same_one() {
        let app = "/Applications/Rex.app/Contents/Helpers/Rex Server.rex/Contents/MacOS/rex";
        let found = |path: &str, source| Some(Found { path: path.into(), source });
        let said = |program: Search, answered: bool| {
            let mut host = host(CHECKED_API, Viewers::Here);
            host.program = program;
            if !answered {
                host.rex = None;
            }
            let mut out = String::new();
            host.report(&mut out);
            out
        };
        // Rex for Mac from a login shell: the server answers through the command inside the app.
        let outside_rex = said(Search { found: found(app, Source::App), shells: None }, true);
        assert!(
            outside_rex.contains(&format!(
                "; rex command: same reported version and API\n\
                 Rex command used: {app} (inside Rex for Mac; no rex is on PATH)\nRex compatibility: "
            )),
            "{outside_rex}"
        );
        let stopped = said(Search { found: found(app, Source::App), shells: None }, false);
        assert!(stopped.contains(&format!("Rex command: 0.1.0, API 0–{CHECKED_API}\nRex command used: {app} (")));
        // A Rex terminal whose shell put another copy first on the search path.
        let other =
            Search { found: found("/opt/rex/bin/rex", Source::BinDir), shells: Some("/usr/local/bin/rex".into()) };
        assert!(
            said(other, true).contains(
                "Rex command used: /opt/rex/bin/rex (named by REX_BIN_DIR; a shell would run /usr/local/bin/rex from PATH)\n"
            )
        );
        // The ordinary case says nothing more.
        let shells = std::env::current_exe().unwrap();
        let usual = Search { found: Some(Found { path: shells.clone(), source: Source::Path }), shells: Some(shells) };
        assert!(!said(usual, true).contains("Rex command used"));
        // A rex that is only in the project is named, never run and never shown with its controls.
        let mut host = host(CHECKED_API, Viewers::Here);
        (host.rex, host.command) = (None, CommandReport::Missing);
        host.program = Search { found: None, shells: Some("/work/project/bin/rex".into()) };
        let mut refused = String::new();
        host.report(&mut refused);
        assert!(refused.contains("Rex command: not found. /work/project/bin/rex is on PATH, but Milo runs no rex"));
        host.program.shells = Some("/work/\u{1b}[31m/rex".into());
        refused.clear();
        host.report(&mut refused);
        assert!(refused.contains("not found. a path that cannot be shown is on PATH") && !refused.contains('\u{1b}'));
    }

    #[cfg(windows)]
    #[test]
    fn windows_never_asks_rex_and_says_its_integration_is_not_supported() {
        let host = Host::probe(true, || panic!("Windows must not ask which Rex apps are open")).unwrap();
        assert!(host.rex.is_none() && host.forwarded);
        let mut out = String::new();
        host.report(&mut out);
        assert!(
            out.ends_with("Managed Rex panes: not supported on Windows; standalone panes are available\n"),
            "{out}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_page_is_told_when_windows_has_no_rex_integration() {
        let mut out = String::new();
        Host::probe(false, || None).unwrap().json(&mut out);
        assert!(crate::json::Value::parse(out.as_bytes()).is_some(), "{out}");
        assert!(
            out.ends_with(
                r#""rex":null,"rex_unsupported":"Rex integration is not supported on Windows yet. The panes work without it."}"#
            ),
            "{out}"
        );
    }

    #[test]
    fn the_page_gets_a_short_host_id_and_whether_to_warn() {
        let mut out = String::new();
        let mut older = host(super::STABLE_API - 1, Viewers::Here);
        older.forwarded = true;
        older.json(&mut out);
        assert!(
            out.starts_with(r#"{"name":"studio","forwarded":true,"rex":{"host_id":"d4744373","version":"0.1.0""#),
            "{out}"
        );
        assert!(
            out.contains(r#""compatibility":"older","warning":true"#) && out.contains(r#""viewers":"here""#),
            "{out}"
        );
        assert!(crate::json::Value::parse(out.as_bytes()).is_some(), "{out}");
        assert!(!out.contains("81e8"), "the whole host ID stays out of the page: {out}");
    }

    #[test]
    fn a_computer_name_is_one_plain_label() {
        assert_eq!(short_name(b"studio.example.com"), "studio");
        assert_eq!(short_name(b"build\x1b[31m-box"), "build31m-box");
        assert_eq!(short_name(b""), "this computer");
        assert_eq!(short_name(&[b'a'; 200]).len(), 63);
    }
}
