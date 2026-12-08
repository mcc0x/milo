//! Asks systemd whether the Rex server it starts on demand is running.
//!
//! On Linux, `rex server install` and Rex's packages turn on a socket unit:
//! systemd holds the server's socket and starts the server at the first
//! connection. `--autostart=false` does not prevent that, because the `rex`
//! command starts nothing there: connecting does, whatever is asked. A server
//! in that state is *dormant*. Rex's documentation says to ask systemd about
//! it instead, so Milo does, and leaves a dormant server unasked.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{output_within, socket_path};

/// systemd answers from memory. A manager that takes longer is not waited for.
const WAIT: Duration = Duration::from_secs(1);
/// Where a distribution installs `systemctl`. It is never looked for by name.
const SYSTEMCTL: [&str; 3] = ["/usr/bin/systemctl", "/bin/systemctl", "/run/current-system/sw/bin/systemctl"];
/// The Rex units and the systemd instance that owns them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Service {
    Personal,
    Shared,
    Login,
}

impl Service {
    fn units(self) -> [&'static str; 2] {
        match self {
            Self::Personal | Self::Shared => ["rex.socket", "rex.service"],
            Self::Login => ["rex-login-server.socket", "rex-login-server.service"],
        }
    }
}

/// What decides which server a `rex` command reaches, and where its systemd is.
struct Surroundings {
    /// `REX_SERVER`, which a call without `-S` follows.
    server: Option<OsString>,
    /// `REX_RUNTIME_DIR` takes precedence over the personal socket.
    rex_runtime: Option<PathBuf>,
    /// The person's runtime folder, where the personal socket and their systemd are.
    runtime: Option<PathBuf>,
}

impl Surroundings {
    fn current() -> Self {
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let runtime = set("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute()).or_else(login_runtime);
        Self { server: set("REX_SERVER"), rex_runtime: set("REX_RUNTIME_DIR").map(PathBuf::from), runtime }
    }

    /// `endpoint` is what the call gives `-S`. Only the packaged socket paths
    /// identify which units to ask.
    fn service(&self, endpoint: Option<&str>) -> Option<Service> {
        let endpoint = match (endpoint, &self.server) {
            (Some(endpoint), _) => endpoint,
            (None, Some(server)) => server.to_str()?,
            (None, None) => "localhost",
        };
        if endpoint == "localhost" {
            return match &self.rex_runtime {
                Some(dir) => system_service(&dir.join("server.sock")),
                None => Some(Service::Personal),
            };
        }
        let socket = socket_path(endpoint)?;
        system_service(&socket).or_else(|| {
            (socket.as_ref() == self.runtime.as_ref()?.join("rex/server.sock")).then_some(Service::Personal)
        })
    }
}

impl Surroundings {
    /// The shared server's own terminals keep `REX_RUNTIME_DIR` at `/run/rex` even when
    /// the server listens on a custom socket there. Account terminals of the login
    /// server use a folder under `accounts`.
    fn shared(&self) -> bool {
        match self.service(None) {
            Some(service) => service == Service::Shared,
            None => self.rex_runtime.as_deref().is_some_and(|dir| {
                system_service(&dir.join("server.sock")) == Some(Service::Shared)
                    && !self
                        .server
                        .as_deref()
                        .and_then(|server| socket_path(server.to_str()?))
                        .is_some_and(|socket| socket.starts_with(dir.join("accounts")))
            }),
        }
    }
}

fn system_service(socket: &Path) -> Option<Service> {
    let name = socket.strip_prefix("/run/rex").or_else(|_| socket.strip_prefix("/var/run/rex")).ok()?;
    match name.to_str()? {
        "server.sock" => Some(Service::Shared),
        "login-server.sock" => Some(Service::Login),
        _ => None,
    }
}

/// Whether Rex uses the packaged shared server, including from its own shells.
pub(super) fn shared() -> bool {
    Surroundings::current().shared()
}

/// How to restart the server at `endpoint`, a server on this computer: the person's own
/// systemd service, or one started by hand. Nothing for the shared or login server under
/// `/run/rex`, which the system runs: a user's restart would reach their own server instead.
pub(super) fn restart_steps(endpoint: &str) -> Option<&'static str> {
    restart_for(Surroundings::current().service(Some(endpoint)), endpoint)
}

fn restart_for(service: Option<Service>, endpoint: &str) -> Option<&'static str> {
    match service {
        Some(Service::Personal) => Some("run systemctl --user restart rex"),
        Some(Service::Shared | Service::Login) => None,
        None if socket_path(endpoint).is_some_and(|socket| socket.starts_with("/run/rex")) => None,
        None => Some("run rex server stop, then rex server start"),
    }
}

/// The runtime folder a login gives this user, for a process started without `XDG_RUNTIME_DIR`.
fn login_runtime() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        // SAFETY: Getting our own effective user ID touches no memory.
        let uid = unsafe { libc::geteuid() };
        Some(PathBuf::from(format!("/run/user/{uid}")))
    }
    #[cfg(windows)]
    None
}

/// The `systemctl` to ask, on Linux only. A development build asks the
/// stand-in that `MILO_TEST_SYSTEMCTL` names instead, on any system, so that
/// a test needs no systemd. A release build does not read that variable.
fn systemctl() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(stand_in) = std::env::var_os("MILO_TEST_SYSTEMCTL").map(PathBuf::from) {
        return stand_in.is_absolute().then_some(stand_in);
    }
    if !cfg!(target_os = "linux") {
        return None;
    }
    SYSTEMCTL.iter().map(Path::new).find(|path| path.is_file()).map(Path::to_owned)
}

/// What `systemctl is-active rex.socket rex.service` printed: a state a line.
/// The server is dormant while its socket is held and its service is not
/// running or on its way up. A service on its way down counts: the socket
/// outlives it, and the next connection starts another.
fn dormant_states(output: &[u8]) -> bool {
    let Ok(output) = std::str::from_utf8(output) else { return false };
    let mut states = output.lines();
    let (socket, service) = (states.next(), states.next());
    states.next().is_none()
        && socket == Some("active")
        && matches!(service, Some("inactive" | "failed" | "deactivating"))
}

fn ask(systemctl: &Path, service: Service, runtime: Option<&Path>) -> bool {
    let mut command = Command::new(systemctl);
    // Nothing inherited can choose another manager, a pager or a search path.
    command.env_clear().current_dir("/");
    if service == Service::Personal {
        let Some(runtime) = runtime else { return false };
        command.env("XDG_RUNTIME_DIR", runtime).arg("--user");
    }
    command.arg("is-active").args(service.units());
    // `is-active` succeeds when either unit is active, which a dormant server's socket is.
    output_within(&mut command, None, WAIT).ok().flatten().is_some_and(|output| dormant_states(&output))
}

/// Whether the local server a `rex` call would reach is dormant, so that
/// asking it anything would start it. `endpoint` is what the call gives `-S`;
/// with none, the call follows `REX_SERVER`. False wherever that cannot be
/// told: off Linux, without `systemctl`, or for a socket that is not one of
/// Rex's units'. There `--autostart=false` is what keeps a call from starting a server.
pub(super) fn dormant(endpoint: Option<&str>) -> bool {
    let Some(systemctl) = systemctl() else { return false };
    let surroundings = Surroundings::current();
    surroundings.service(endpoint).is_some_and(|service| ask(&systemctl, service, surroundings.runtime.as_deref()))
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use super::{Service, Surroundings, ask, dormant_states, restart_for};
    use crate::fixture::Fixture;

    fn surroundings(server: Option<&str>, rex_runtime: Option<&str>) -> Surroundings {
        Surroundings {
            server: server.map(Into::into),
            rex_runtime: rex_runtime.map(Into::into),
            runtime: Some("/run/user/1000".into()),
        }
    }

    #[test]
    fn a_server_is_dormant_only_while_its_socket_waits_without_a_service() {
        assert!(dormant_states(b"active\ninactive\n"));
        assert!(dormant_states(b"active\nfailed\n"));
        assert!(dormant_states(b"active\ndeactivating\n"));
        for running in ["active\nactive\n", "active\nactivating\n", "active\nreloading\n"] {
            assert!(!dormant_states(running.as_bytes()), "{running}");
        }
        // With no socket unit, nothing but a `rex` command could start a server.
        for unheld in ["inactive\ninactive\n", "inactive\nactive\n", "failed\ninactive\n"] {
            assert!(!dormant_states(unheld.as_bytes()), "{unheld}");
        }
        for unknown in ["", "active\n", "active\ninactive\nactive\n", "active\nunknown\n"] {
            assert!(!dormant_states(unknown.as_bytes()), "{unknown:?}");
        }
        assert!(!dormant_states(b"active\n\xff\n"));
    }

    #[test]
    fn a_restart_is_suggested_only_for_this_persons_own_server() {
        let runtime = "unix:///run/user/1000/rex/server.sock";
        assert_eq!(restart_for(Some(Service::Personal), "localhost"), Some("run systemctl --user restart rex"));
        assert_eq!(restart_for(Some(Service::Personal), runtime), Some("run systemctl --user restart rex"));
        // The shared and login servers are the system's to restart.
        assert_eq!(restart_for(Some(Service::Shared), "/run/rex/server.sock"), None);
        assert_eq!(restart_for(Some(Service::Login), "unix:///run/rex/login-server.sock"), None);
        assert_eq!(restart_for(None, "/tmp/mine.sock"), Some("run rex server stop, then rex server start"));
        assert_eq!(restart_for(None, "localhost"), Some("run rex server stop, then rex server start"));
    }

    #[test]
    fn only_the_sockets_of_rex_units_identify_a_service() {
        let personal = surroundings(None, None);
        assert_eq!(personal.service(None), Some(Service::Personal));
        assert_eq!(surroundings(Some("localhost"), None).service(None), Some(Service::Personal));
        assert_eq!(personal.service(Some("unix:///run/user/1000/rex/server.sock")), Some(Service::Personal));
        assert_eq!(personal.service(Some("/run/user/1000/rex/server.sock")), Some(Service::Personal));
        assert_eq!(surroundings(Some("/run/rex/server.sock"), None).service(None), Some(Service::Shared));
        assert_eq!(personal.service(Some("unix:///run/rex/server.sock")), Some(Service::Shared));
        assert_eq!(personal.service(Some("unix:///run/rex/login-server.sock")), Some(Service::Login));
        assert_eq!(surroundings(None, Some("/run/rex")).service(None), Some(Service::Shared));
        assert_eq!(surroundings(Some("localhost"), Some("/var/run/rex")).service(None), Some(Service::Shared));
        assert_eq!(surroundings(None, Some("/run/rex/accounts/alice")).service(None), None);
        // What a call gives `-S` wins over the variable.
        assert_eq!(surroundings(Some("studio"), None).service(Some("/run/rex/server.sock")), Some(Service::Shared));
        // A socket moved by REX_RUNTIME_DIR is not the one systemd holds.
        assert_eq!(surroundings(None, Some("/tmp/rex")).service(None), None);
        for other in ["studio", "ssh://studio", "127.0.0.1:2411", "/tmp/lab/rex.sock", "/run/user/1001/rex/server.sock"]
        {
            assert_eq!(surroundings(Some(other), None).service(None), None, "{other}");
            assert_eq!(personal.service(Some(other)), None, "{other}");
        }
        let unknown_runtime = Surroundings { server: None, rex_runtime: None, runtime: None };
        assert_eq!(unknown_runtime.service(Some("/run/user/1000/rex/server.sock")), None);
    }

    #[test]
    fn a_shared_terminal_is_known_by_its_runtime_folder_too() {
        assert!(surroundings(None, Some("/run/rex")).shared());
        assert!(surroundings(Some("/run/rex/server.sock"), None).shared());
        // A shared server moved to a custom socket still runs its terminals as one account.
        assert!(surroundings(Some("unix:///run/rex/rex.sock"), Some("/run/rex")).shared());
        assert!(surroundings(Some("unix:///var/run/rex/rex.sock"), Some("/var/run/rex")).shared());
        assert!(!surroundings(Some("unix:///run/rex/accounts/alice/server.sock"), Some("/run/rex")).shared());
        assert!(!surroundings(Some("unix:///run/rex/login-server.sock"), Some("/run/rex")).shared());
        assert!(!surroundings(Some("unix:///run/rex/rex.sock"), None).shared());
        assert!(!surroundings(Some("unix:///run/rex/rex.sock"), Some("/run/rex/accounts/alice")).shared());
        assert!(!surroundings(None, None).shared());
        assert!(!surroundings(Some("/tmp/lab/rex.sock"), Some("/tmp/rex")).shared());
    }

    /// A stand-in for `systemctl` that notes how it was run and prints `states`.
    fn stand_in(fixture: &Fixture, states: &str, status: u8) -> std::path::PathBuf {
        let log = fixture.root.join("asked");
        let script = format!(
            "{{ echo \"$*\"; echo \"runtime=${{XDG_RUNTIME_DIR-}} pager=${{SYSTEMD_PAGER-}}\"; }} >> '{}'\n\
             printf '{states}'\nexit {status}",
            log.display()
        );
        // Waits until the new file can be run: `ask` reads a stand-in that cannot start as no answer.
        crate::format::tests::stand_in(&fixture.root, "systemctl", &script);
        fixture.root.join("systemctl")
    }

    #[test]
    fn systemd_is_asked_about_both_units_with_nothing_inherited() {
        let fixture = Fixture::folder();
        let runtime = fixture.root.join("runtime");
        let waiting = stand_in(&fixture, "active\\ninactive\\n", 0);
        assert!(ask(&waiting, Service::Personal, Some(&runtime)));
        assert!(ask(&waiting, Service::Shared, None));
        assert!(ask(&waiting, Service::Login, None));
        assert!(
            !ask(&waiting, Service::Personal, None),
            "the person's systemd cannot be found without a runtime folder"
        );
        let asked = fs::read_to_string(fixture.root.join("asked")).unwrap();
        assert_eq!(
            asked,
            format!(
                "--user is-active rex.socket rex.service\nruntime={} pager=\n\
                 is-active rex.socket rex.service\nruntime= pager=\nis-active rex-login-server.socket rex-login-server.service\nruntime= pager=\n",
                runtime.display()
            )
        );
        assert!(!ask(&stand_in(&fixture, "active\\nactive\\n", 0), Service::Personal, Some(&runtime)));
        // Neither unit active, as on a computer where Rex's units were never turned on.
        assert!(!ask(&stand_in(&fixture, "inactive\\ninactive\\n", 3), Service::Personal, Some(&runtime)));
        assert!(!ask(&fixture.root.join("missing"), Service::Personal, Some(&runtime)));
    }
}
