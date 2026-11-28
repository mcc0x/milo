//! Runs `milo settings` in a home of its own: an export that refuses a worktree
//! layer the panes ignore, and an import or undo that a stopped Milo left part
//! way, which a fresh `milo settings undo` takes back.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT: AtomicU32 = AtomicU32::new(0);
const RAIL: &str = "v1 r 0.30 0.70 2 ohu 110";

struct Home {
    root: PathBuf,
}

impl Home {
    fn new() -> Self {
        let name = format!("milo-settings-cli-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let home = Self { root: std::env::temp_dir().join(name) };
        let _ = fs::remove_dir_all(&home.root);
        fs::create_dir_all(home.root.join("work")).unwrap();
        fs::create_dir_all(home.config("worktrees")).unwrap();
        fs::write(home.root.join("gitconfig"), "").unwrap();
        home
    }

    fn config(&self, file: &str) -> PathBuf {
        self.root.join("config").join("milo").join(file)
    }

    fn journal(&self) -> PathBuf {
        self.root.join("state").join("milo").join("settings-import-undo")
    }

    fn command(&self, program: &str, args: &[&str]) -> Output {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(self.root.join("work"))
            .stdin(Stdio::null())
            .env("HOME", &self.root)
            .env("USERPROFILE", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("APPDATA", self.root.join("config"))
            .env("LOCALAPPDATA", self.root.join("state"))
            .env("GIT_CONFIG_GLOBAL", self.root.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("MILO_TELEMETRY", "0");
        for name in ["REX_SESSION", "REX_BLOCK", "REX_CONFIG", "CLAUDE_CONFIG_DIR"] {
            command.env_remove(name);
        }
        command.output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.command(env!("CARGO_BIN_EXE_milo"), args);
        assert!(out.status.success(), "milo {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn refused(&self, args: &[&str]) -> String {
        let out = self.command(env!("CARGO_BIN_EXE_milo"), args);
        assert!(!out.status.success(), "milo {args:?} succeeded: {}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8(out.stderr).unwrap()
    }

    fn git(&self, args: &[&str]) {
        let out = self.command("git", args);
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// Every settings and state file with its bytes, but not the lock that stays in place.
    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let Ok(entries) = fs::read_dir(dir) else { return };
            for entry in entries.map(Result::unwrap) {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.file_name().is_some_and(|name| name != "setup.lock") {
                    out.push((path.clone(), fs::read(&path).unwrap()));
                }
            }
        }
        let mut files = Vec::new();
        walk(&self.root.join("config"), &mut files);
        walk(&self.root.join("state"), &mut files);
        files.sort();
        files
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn a_fresh_undo_takes_back_an_import_or_an_undo_that_a_stopped_milo_left_part_way() {
    let home = Home::new();
    let (prefs, layout, unrelated) =
        (home.config("preferences.conf"), home.config("layouts/global"), home.config("worktrees/unrelated.conf"));
    let mine = "# mine\nicons = off\n";
    fs::write(&prefs, mine).unwrap();
    fs::write(&unrelated, "static_marks = true\n").unwrap();
    let bundle = home.root.join("bundle.txt");
    fs::write(&bundle, format!("milo-settings 1\n[global]\nicons = plain\nlayout = {RAIL}\n")).unwrap();
    let bundle = bundle.to_str().unwrap();
    let import = ["settings", "import", bundle, "--apply"];
    let before = home.files();

    home.ok(&import);
    let imported = home.files();
    let record = fs::read(home.journal()).unwrap();
    let saved = fs::read(&prefs).unwrap();
    assert!(layout.is_file() && saved.ends_with(b"icons = plain\n"));
    let importing = format!("milo-settings-importing 1\n-\n{}\nend\n", hex(&record));

    // Stopped after saving the preferences and before the layout, from the files this run wrote.
    fs::remove_file(&layout).unwrap();
    fs::write(home.journal(), &importing).unwrap();
    let stopped = home.files();
    let refused = home.refused(&import);
    assert!(refused.contains("stopped during the last import"), "{refused}");
    assert_eq!(home.files(), stopped, "a refused import changes nothing");
    fs::write(&unrelated, "static_marks = false\n").unwrap();
    assert!(home.ok(&["settings", "undo"]).contains("2 files restored"));
    assert_eq!(fs::read_to_string(&prefs).unwrap(), mine);
    assert!(!layout.exists() && !home.journal().exists());
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "static_marks = false\n", "a file the import never had");
    fs::write(&unrelated, "static_marks = true\n").unwrap();
    assert_eq!(home.files(), before);

    // Stopped the same way, and the saved preferences were changed afterwards.
    home.ok(&import);
    assert_eq!(home.files(), imported);
    fs::remove_file(&layout).unwrap();
    fs::write(home.journal(), &importing).unwrap();
    fs::write(&prefs, [&saved[..], b"follow_activity = false\n"].concat()).unwrap();
    let edited = home.files();
    let refused = home.refused(&["settings", "undo"]);
    assert!(refused.contains("preferences.conf") && refused.contains("Nothing was changed"), "{refused}");
    assert_eq!(home.files(), edited, "the later edit and the record are kept");
    fs::write(&prefs, &saved).unwrap();
    home.ok(&["settings", "undo"]);
    assert_eq!(home.files(), before);

    // Stopped during an undo, after the preferences were put back and before the layout was removed.
    home.ok(&import);
    fs::write(&prefs, mine).unwrap();
    fs::write(home.journal(), format!("milo-settings-undoing 1\n{}\nend\n", hex(&record))).unwrap();
    assert!(home.refused(&import).contains("stopped during the last import"));
    assert!(home.ok(&["settings", "undo"]).contains("2 files restored"));
    assert_eq!(home.files(), before);
    assert!(home.refused(&["settings", "undo"]).contains("no import to take back"));
}

#[test]
fn an_export_refuses_a_worktree_layer_the_panes_ignore_and_writes_no_bundle() {
    let home = Home::new();
    home.git(&["init", "-q"]);
    home.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "start",
    ]);
    let bundle = home.root.join("bundle.txt");
    fs::write(&bundle, "milo-settings 1\n[project]\nname = work\nicons = off\nstatic_marks = true\n").unwrap();
    home.ok(&["settings", "import", bundle.to_str().unwrap(), "--map", "work=.", "--apply"]);
    let export = |scope| ["settings", "export", "appearance", "--scope", scope];
    let both = home.ok(&export("worktree"));
    assert!(both.contains("icons = off") && both.contains("static_marks = true"), "{both}");

    let layers: Vec<PathBuf> =
        fs::read_dir(home.config("worktrees")).unwrap().map(|entry| entry.unwrap().path()).collect();
    let [layer] = layers.as_slice() else { panic!("one worktree layer: {layers:?}") };
    let name = layer.file_name().unwrap().to_str().unwrap();
    fs::write(layer, "icons = off\nstatic_marks = tr\n").unwrap();
    let files = home.files();
    for scope in ["worktree", "all"] {
        let output = home.root.join(format!("{scope}.txt"));
        let refused = home.refused(&[&export(scope)[..], &["--output", output.to_str().unwrap()]].concat());
        assert!(refused.contains(name) && refused.contains("static_marks"), "{scope}: {refused}");
        assert!(!output.exists(), "{scope}: no partial bundle");
    }
    assert_eq!(home.files(), files, "the source was only read");

    // Repaired, only the worktree's own choice travels, not what it inherits.
    fs::write(layer, "icons = off\n").unwrap();
    fs::write(home.config("preferences.conf"), "static_marks = true\n").unwrap();
    let own = home.ok(&export("worktree"));
    assert!(own.contains("icons = off") && !own.contains("static_marks"), "{own}");
    let all = home.ok(&export("all"));
    let (global, project) = all.split_once("[project]").unwrap();
    assert!(global.contains("static_marks = true") && project.contains("icons = off"), "{all}");
    assert!(!project.contains("static_marks"), "{all}");
}
