//! End-to-end counterpart to the deterministic stream fixtures. Never discover
//! a server: both Milo's `rex` and the test client are pinned to the lab socket.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use super::{DISCORD, ENABLED, Home, LINK, NTFY, NTFY_TOKEN, PAUSED, RECOVERED, TELEGRAM, TOKEN, settle, soon};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            // A process ID always fits; one that did not is left to the kill below.
            if let Ok(pid) = libc::pid_t::try_from(self.0.id()) {
                // SAFETY: This is our unreaped disposable server child, not a discovered PID.
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
            if !soon(|| self.0.try_wait().is_ok_and(|status| status.is_some())) {
                let _ = self.0.kill();
            }
        }
        let _ = self.0.wait();
    }
}

fn command(program: &Path, home: &Home) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear()
        .env("HOME", &home.root)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("XDG_CONFIG_HOME", home.root.join(".config"))
        .env("XDG_STATE_HOME", home.root.join(".local/state"))
        .env("XDG_RUNTIME_DIR", &home.root)
        .env("TMPDIR", &home.root)
        .env("ZDOTDIR", &home.root)
        .current_dir(&home.root)
        .stdin(Stdio::null());
    cmd
}

fn recover(origin: bool) {
    let home = Home::new_unbound().unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let rex = std::env::var_os("MILO_TEST_REX")
        .map(PathBuf::from)
        .or_else(|| std::env::split_paths(&path).map(|dir| dir.join("rex")).find(|path| path.is_file()))
        .expect("set MILO_TEST_REX to the rex executable")
        .canonicalize()
        .unwrap();
    let socket = home.rex_endpoint();
    let wrapper = home.root.join("bin/rex");
    assert!(!rex.to_string_lossy().contains('\'') && !socket.contains('\''));
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nrex='{}'\nendpoint='{socket}'\n{}",
            rex.display(),
            r#"selecting=no
for arg do
    if [ "$selecting" = yes ]; then
        [ "$arg" = "$endpoint" ] || exit 1
        selecting=no
        continue
    fi
    case "$arg" in
        -S|--server) selecting=yes ;;
        -S*|--server=*|--autostart) exit 1 ;;
        --autostart=*) [ "$arg" = --autostart=false ] || exit 1 ;;
        --) break ;;
    esac
done
[ "$selecting" = no ] && [ -S "${endpoint#unix://}" ] || exit 1
exec "$rex" --autostart=false -S "$endpoint" "$@"
"#,
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let config = home.root.join("init.lua");
    fs::write(&config, "").unwrap();
    let start = || {
        let child = command(&rex, &home)
            .args(["server", "run", "--restore=false", "--listen", &socket, "--state-dir"])
            .arg(home.root.join("rex-state"))
            .arg("--config")
            .arg(&config)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let server = Server(child);
        assert!(
            soon(|| command(&wrapper, &home)
                .args(["whoami", "--json"])
                .output()
                .is_ok_and(|out| { out.status.success() && String::from_utf8_lossy(&out.stdout).contains(&socket) })),
            "disposable Rex did not start"
        );
        server
    };
    let emit = |label, state| {
        // Rex does not replay events that predate the subscription. Repeat the
        // same OSC in the same terminal; repeats must not create extra alerts.
        let script = format!(
            "for i in 1 2 3 4 5 6 7 8; do \
             printf '\\033]7501;state={state}:app=synthetic:title=cHJpdmF0ZSBwcm9tcHQ=\\033\\\\'; sleep 1; done"
        );
        let result = command(&wrapper, &home)
            .args(["new", label, "--shell", "none", "--", "/bin/sh", "-c", &script])
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    };
    let server = start();
    home.save_telegram();
    home.save_discord();
    home.save_ntfy();
    if origin {
        home.run(&["alerts", "origin", "on"]);
    }
    let mut telegram = Vec::new();
    let mut discord = Vec::new();
    let mut ntfy = Vec::new();
    for provider in ["telegram", "discord", "ntfy"] {
        if origin {
            home.run(&["alerts", "notices", "on", provider]);
        }
        home.run(&["alerts", "on", provider]);
    }
    if origin {
        assert!(home.received(3), "{}", home.run(&["alerts"]));
        telegram.push(ENABLED);
        discord.push(ENABLED);
        ntfy.push(ENABLED);
    }
    home.wait_for_health("Listening");
    emit("project/before-restart · opencode", "blocked:kind=permission");
    telegram.push(if origin {
        "Rex: <code>synthetic</code> is waiting for permission · <code>before-restart</code>"
    } else {
        "Rex: <code>synthetic</code> is waiting for permission"
    });
    discord.push(if origin {
        "`synthetic` **is waiting for permission** · `before-restart`"
    } else {
        "`synthetic` **is waiting for permission**"
    });
    ntfy.push(if origin {
        "synthetic is waiting for permission · before-restart"
    } else {
        "synthetic is waiting for permission"
    });
    let all = |telegram: &[&str], discord: &[&str], ntfy: &[&str]| telegram.len() + discord.len() + ntfy.len();
    assert!(home.received(all(&telegram, &discord, &ntfy)), "{}", home.run(&["alerts"]));
    assert_eq!(home.destination.texts_at(TELEGRAM), telegram);
    assert_eq!(home.destination.texts_at(DISCORD), discord);
    assert_eq!(home.destination.ntfy_texts(), ntfy);
    let tg = home.destination.requests_at(TELEGRAM).pop().unwrap();
    assert_eq!(tg.path, format!("/bot{TOKEN}/sendMessage"));
    assert!(tg.body.contains("\"chat_id\":-1001234567890") && tg.body.contains("\"parse_mode\":\"HTML\""));
    assert!(tg.body.contains("\"link_preview_options\":{\"is_disabled\":true}"));
    let dc = home.destination.requests_at(DISCORD).pop().unwrap();
    assert_eq!(dc.path, format!("{DISCORD}{}", LINK.split_once("/webhooks/").unwrap().1));
    assert!(dc.body.contains("\"embeds\":[{\"author\":{\"name\":\"milo - Needs attention\""));
    assert!(dc.body.contains("\"allowed_mentions\":{\"parse\":[]}"));
    let nt = home.destination.requests().into_iter().rfind(|request| request.path == NTFY).unwrap();
    assert_eq!(nt.authorization, Some(format!("Bearer {NTFY_TOKEN}")));
    assert!(
        nt.body.contains("\"topic\":\"milo_SYNTHETIC-topic\"")
            && nt.body.contains("\"title\":\"milo - Needs attention\"")
    );
    for body in [tg.body, dc.body, nt.body] {
        assert!(!body.contains("private prompt") && !body.contains("project/") && !body.contains("opencode"));
    }

    drop(server);
    home.wait_for_health("Waiting for Rex");
    home.run(&["alerts", "off", "telegram"]);
    if origin {
        telegram.push(PAUSED);
        assert!(home.received(all(&telegram, &discord, &ntfy)));
    }
    let _restarted = start();
    home.wait_for_health("Listening");
    if origin {
        discord.push(RECOVERED);
        ntfy.push(RECOVERED);
        assert!(home.received(all(&telegram, &discord, &ntfy)));
    }
    emit("after-restart", "done");
    discord.push(if origin { "`synthetic` **finished** · `after-restart`" } else { "`synthetic` **finished**" });
    ntfy.push(if origin { "synthetic finished · after-restart" } else { "synthetic finished" });
    assert!(home.received(all(&telegram, &discord, &ntfy)), "{}", home.run(&["alerts"]));
    settle();
    assert_eq!(home.destination.texts_at(TELEGRAM), telegram);
    assert_eq!(home.destination.texts_at(DISCORD), discord);
    assert_eq!(home.destination.ntfy_texts(), ntfy);
}

#[test]
#[ignore = "requires installed Rex; runs a disposable server and loopback destinations"]
fn forwards_once_after_restarting_the_server_without_another_enable() {
    recover(false);
}

#[test]
#[ignore = "requires installed Rex; runs a disposable server and loopback destinations"]
fn refreshes_origin_after_restarting_the_server_without_leaking_it_into_notices() {
    recover(true);
}
