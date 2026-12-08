//! Finds the `rex` program that every Rex call runs.
//!
//! A `rex` is looked for in four places, in this order: the folder Rex names in
//! `REX_BIN_DIR`, which holds the one that matches the server of this terminal; the folders
//! of `PATH`; the Rex server itself, when it started Milo with a search path that leaves
//! `rex` out; and on a Mac inside Rex for Mac, which ships its command in the app and puts
//! none on the login search path.
//!
//! A `rex` in the current directory, or anywhere in the Git project around it, is never run,
//! whichever place named it. One in a folder of `PATH` is otherwise the person's own choice,
//! as it is for their shell. One that only a variable or a fixed place names is held to what
//! `native::trusted` asks: the file and every folder on the way to it belong to root or this
//! user, and no one else can change them.

#![cfg_attr(windows, allow(dead_code))]

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::native::trusted;

/// Where Rex for Mac keeps its command, below the app.
const IN_APP: &str = "Contents/Helpers/Rex Server.rex/Contents/MacOS/rex";
/// Where earlier releases of Rex for Mac installed their server's command, below the home folder.
const IN_SUPPORT: &str =
    "Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex";

/// The place a `rex` was found in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The folder `REX_BIN_DIR` names.
    BinDir,
    /// A folder of `PATH`.
    Path,
    /// The Rex server that started Milo.
    Server,
    /// Rex for Mac.
    App,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub path: PathBuf,
    pub source: Source,
}

/// What a search came to, for Doctor.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Search {
    pub found: Option<Found>,
    /// The `rex` a shell would run from `PATH`, whether or not Milo runs it.
    pub shells: Option<PathBuf>,
}

impl Search {
    /// Whether the `rex` found is the file a shell would run.
    pub(crate) fn found_the_shells(&self) -> bool {
        let file = |path: &Path| path.canonicalize().ok();
        match (&self.found, &self.shells) {
            (Some(found), Some(shells)) => file(&found.path).is_some_and(|found| Some(found) == file(shells)),
            _ => false,
        }
    }
}

/// Everything a search looks at, so that a test can give it folders of its own.
struct Places<'a> {
    bin_dir: Option<&'a OsStr>,
    path: &'a OsStr,
    /// The program that started Milo.
    parent: Option<&'a Path>,
    /// Where Rex for Mac may have put its command, the current layout first.
    apps: &'a [PathBuf],
    /// The folder apps are installed in, which the system lets its administrators write to.
    applications: Option<&'a Path>,
    cwd: &'a Path,
}

/// The current directory and the project around it, by what they are and not by how they are spelled.
struct Off {
    cwd: Option<(u64, u64)>,
    project: Option<(u64, u64)>,
}

#[cfg(unix)]
fn folder_id(folder: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;

    let metadata = folder.metadata().ok()?;
    metadata.is_dir().then_some((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn folder_id(_folder: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn runs(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    file.metadata().is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(windows)]
fn runs(_file: &Path) -> bool {
    false
}

impl Off {
    fn holds(&self, file: &Path) -> bool {
        let holder = file.parent().and_then(folder_id);
        (holder.is_some() && holder == self.cwd)
            || (self.project.is_some() && file.ancestors().skip(1).any(|folder| folder_id(folder) == self.project))
    }
}

/// The Git project a folder is in: the nearest folder at or above it that has a `.git`.
fn project(cwd: &Path) -> Option<PathBuf> {
    let cwd = cwd.canonicalize().ok()?;
    cwd.ancestors().find(|folder| folder.join(".git").symlink_metadata().is_ok()).map(Path::to_owned)
}

impl Places<'_> {
    fn search(&self) -> Search {
        let project = project(self.cwd);
        let off = Off { cwd: folder_id(self.cwd), project: project.as_deref().and_then(folder_id) };
        let found = self.find(project.as_deref(), &off);
        let shells = std::env::split_paths(self.path).map(|folder| folder.join("rex")).find(|file| runs(file));
        Search { found, shells }
    }

    fn find(&self, project: Option<&Path>, off: &Off) -> Option<Found> {
        let named = |file: &Path| trusted::file(file, project, self.cwd, self.applications);
        let found = |path, source| Some(Found { path, source });
        if let Some(folder) = self.bin_dir.filter(|folder| !folder.is_empty())
            && let Some(rex) = named(&Path::new(folder).join("rex"))
        {
            return found(rex, Source::BinDir);
        }
        if let Some(rex) = std::env::split_paths(self.path).find_map(|folder| on_path(folder.join("rex"), off)) {
            return found(rex, Source::Path);
        }
        // The system says which program started Milo, so a running Rex needs no further check.
        if let Some(server) = self.parent.filter(|parent| parent.file_name() == Some(OsStr::new("rex"))) {
            return found(server.to_owned(), Source::Server);
        }
        self.apps.iter().find_map(|rex| named(rex)).and_then(|rex| found(rex, Source::App))
    }
}

/// A `rex` in a folder that `PATH` names in full, unless it is, or links to, one in the
/// current directory or the project.
fn on_path(file: PathBuf, off: &Off) -> Option<PathBuf> {
    if !file.is_absolute() || !trusted::safe_path_text(&file) || !runs(&file) {
        return None;
    }
    let linked = file.canonicalize().ok()?;
    (!off.holds(&file) && !off.holds(&linked)).then_some(file)
}

/// The `rex` for a script run for one project's files, which asks more than `find` does: the
/// Rex that started Milo, else the one in `REX_BIN_DIR`, else one on `PATH`, each only if no
/// one else can change it and the way to it leads through neither the project nor the
/// current directory.
#[cfg(unix)]
pub(super) fn for_project(root: &Path) -> Option<PathBuf> {
    let cwd = Path::new(".");
    let from_parent = super::parent_program();
    let from_rex = std::env::var_os("REX_BIN_DIR").map(|dir| PathBuf::from(dir).join("rex"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    trusted::find("rex", Some(root), cwd, from_parent.as_deref(), OsStr::new(""))
        .or_else(|| trusted::find("rex", Some(root), cwd, from_rex.as_deref(), &path))
}

/// The `rex` that says whether a native action may run for a project. Prefer the executable
/// the kernel reports for a direct Rex parent. Otherwise use an absolute PATH entry, never a
/// launcher or executable in the project. Either may be Rex for Mac's own, in the folder of apps.
#[cfg(any(target_os = "macos", test))]
pub(super) fn native(root: &Path, cwd: &Path, parent: Option<&Path>, path: &OsStr) -> Option<PathBuf> {
    trusted::find("rex", Some(root), cwd, parent, path).or_else(|| {
        let applications = apps().1?;
        in_applications(root, cwd, parent, path, Some((&applications.join("Rex.app"), applications)))
    })
}

/// A `rex` that the direct Rex parent or a PATH entry names inside Rex for Mac, `app`, in the
/// folder of apps, `applications`; another app's `rex` is never taken. The
/// system lets its administrators write to that folder, so `trusted::find` refuses everything
/// in it, Rex for Mac included. Such a `rex` is held instead to what `trusted::file` asks of
/// Rex for Mac for every other Rex call: the folder of apps is root's and not everyone's to
/// write to, and everything below it is root's or this user's alone.
#[cfg(any(target_os = "macos", test))]
fn in_applications(
    root: &Path,
    cwd: &Path,
    parent: Option<&Path>,
    path: &OsStr,
    place: Option<(&Path, &Path)>,
) -> Option<PathBuf> {
    let (app, applications) = place?;
    let parent = parent.filter(|file| file.file_name() == Some(OsStr::new("rex"))).map(Path::to_owned);
    parent
        .into_iter()
        .chain(std::env::split_paths(path).map(|folder| folder.join("rex")))
        .filter(|file| file.is_absolute() && file.starts_with(app) && app.starts_with(applications))
        .find_map(|file| trusted::file(&file, Some(root), cwd, Some(applications)))
}

/// Where Rex for Mac may be, and the folder of apps when the app is the one installed there.
///
/// `MILO_REX_APP` names the app when it is somewhere else. It is held to the same rule as
/// `REX_BIN_DIR`, and `/Applications` is then not looked in. A test or a development build
/// looks only there, and nowhere when it is not set: on a Mac with Rex installed, a test
/// that gave Milo no `rex` would otherwise be handed the one its developer works in.
fn apps() -> (Vec<PathBuf>, Option<&'static Path>) {
    if !cfg!(target_os = "macos") {
        return (Vec::new(), None);
    }
    let named = std::env::var_os("MILO_REX_APP").map(PathBuf::from);
    let applications = (named.is_none() && !cfg!(any(test, debug_assertions))).then_some(Path::new("/Applications"));
    let app = named.or_else(|| Some(applications?.join("Rex.app")));
    let mut apps: Vec<PathBuf> = app.into_iter().map(|app| app.join(IN_APP)).collect();
    // A unit test has the home folder of whoever runs it, and must not find their Rex there.
    if !cfg!(test) {
        apps.extend(crate::paths::home().filter(|home| home.is_absolute()).map(|home| home.join(IN_SUPPORT)));
    }
    (apps, applications)
}

/// Looks for `rex` from this process: its environment, its folder and the program that started it.
pub(crate) fn search() -> Search {
    if !cfg!(unix) {
        return Search::default();
    }
    let bin_dir = std::env::var_os("REX_BIN_DIR");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let parent = super::parent_program();
    let (apps, applications) = apps();
    let places = Places {
        bin_dir: bin_dir.as_deref(),
        path: &path,
        parent: parent.as_deref(),
        apps: &apps,
        applications,
        cwd: Path::new("."),
    };
    places.search()
}

pub(crate) fn find() -> Option<Found> {
    search().found
}

/// A command that runs the `rex` found now. `NotFound` when there is none Milo would run.
pub(crate) fn command() -> io::Result<Command> {
    find().map(|found| Command::new(found.path)).ok_or_else(|| io::ErrorKind::NotFound.into())
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::{Path, PathBuf};

    use super::{Found, IN_APP, Places, Search, Source};
    use crate::fixture::Fixture;

    /// A folder outside any project with places a `rex` can be put in, and a project beside them.
    struct Lab {
        dir: Fixture,
        project: PathBuf,
    }

    impl Lab {
        fn new() -> Self {
            let dir = Fixture::folder();
            let project = dir.root.join("project");
            fs::create_dir_all(project.join(".git")).unwrap();
            fs::create_dir(project.join("src")).unwrap();
            Self { dir, project }
        }

        /// Puts a stand-in for `rex` at `place`, which only this user can change.
        fn rex(&self, place: &str) -> PathBuf {
            let file = self.dir.root.join(place);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            file.canonicalize().unwrap()
        }

        fn search(&self, bin_dir: Option<&Path>, path: &[&Path], parent: Option<&Path>, cwd: &Path) -> Search {
            let path = std::env::join_paths(path).unwrap();
            let apps = [self.dir.root.join("Applications/Rex.app").join(IN_APP)];
            let places = Places {
                bin_dir: bin_dir.map(Path::as_os_str),
                path: &path,
                parent,
                apps: &apps,
                applications: None,
                cwd,
            };
            places.search()
        }
    }

    fn found(path: &Path, source: Source) -> Option<Found> {
        Some(Found { path: path.to_owned(), source })
    }

    #[test]
    fn rex_is_taken_from_its_own_folder_then_the_search_path_then_its_server_then_the_app() {
        let lab = Lab::new();
        let home = lab.dir.root.join("home");
        fs::create_dir(&home).unwrap();
        let beside_server = lab.rex("home/.rex/bin/rex");
        let listed = lab.rex("home/bin/rex");
        let parent = lab.rex("running/rex");
        let app = lab.rex(&format!("Applications/Rex.app/{IN_APP}"));
        let (bin_dir, path) = (beside_server.parent().unwrap(), listed.parent().unwrap());

        // In a Rex terminal the folder Rex names wins over a different copy earlier on the search path.
        let all = lab.search(Some(bin_dir), &[path], Some(&parent), &home);
        assert_eq!(all.found, found(&beside_server, Source::BinDir));
        assert_eq!(all.shells.as_deref(), Some(&*listed), "Doctor can name the copy a shell would run");
        assert!(!all.found_the_shells());
        let matching = lab.search(Some(bin_dir), &[bin_dir, path], None, &home);
        assert_eq!(matching.found, found(&beside_server, Source::BinDir));
        assert!(matching.found_the_shells());

        // From the home folder, which is on the way to a person's own programs.
        let on_path = lab.search(None, &[Path::new("/nonexistent"), path], Some(&parent), &home);
        assert_eq!(on_path.found, found(&listed, Source::Path));
        assert!(on_path.found_the_shells());

        // Started by a Rex server whose search path leaves `rex` out.
        let by_server = lab.search(None, &[Path::new("/usr/bin")], Some(&parent), &home);
        assert_eq!(by_server.found, found(&parent, Source::Server));
        let by_shell = lab.search(None, &[], Some(Path::new("/bin/zsh")), &home);
        assert_eq!(by_shell.found, found(&app, Source::App), "a parent that is not rex is not run");

        // A login shell on a Mac: nothing set, nothing on the search path.
        let outside_rex = lab.search(None, &[Path::new("/usr/bin"), Path::new("/bin")], None, &home);
        assert_eq!((outside_rex.found, outside_rex.shells), (found(&app, Source::App), None));
        fs::remove_file(&app).unwrap();
        assert_eq!(lab.search(None, &[Path::new("/usr/bin")], None, &home), Search::default());
    }

    #[test]
    fn a_rex_in_the_project_or_the_current_directory_is_never_run() {
        let lab = Lab::new();
        let in_project = lab.rex("project/tools/rex");
        let tools = in_project.parent().unwrap();
        let (root, deeper) = (lab.project.as_path(), lab.project.join("src"));
        let link_out = lab.dir.root.join("links");
        fs::create_dir(&link_out).unwrap();
        symlink(&in_project, link_out.join("rex")).unwrap();
        let alias = lab.dir.root.join("alias");
        symlink(tools, &alias).unwrap();

        for cwd in [root, &deeper, tools] {
            for folder in [tools, &link_out, &alias, Path::new("."), Path::new("tools"), Path::new("")] {
                let by_path = lab.search(None, &[folder], None, cwd);
                assert_eq!(by_path.found, None, "PATH {folder:?} from {cwd:?}");
                let by_variable = lab.search(Some(folder), &[], None, cwd);
                assert_eq!(by_variable.found, None, "REX_BIN_DIR {folder:?} from {cwd:?}");
            }
        }
        // Doctor is told what a shell would have run there.
        assert_eq!(lab.search(None, &[tools], None, root).shells.as_deref(), Some(&*in_project));

        // The same file is fine once the person is somewhere else, and a later folder still counts.
        let elsewhere = lab.dir.root.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        assert_eq!(lab.search(None, &[tools], None, &elsewhere).found, found(&in_project, Source::Path));
        let installed = lab.rex("installed/rex");
        let later = lab.search(None, &[tools, installed.parent().unwrap()], None, root);
        assert_eq!(later.found, found(&installed, Source::Path));
        assert_eq!(later.shells.as_deref(), Some(&*in_project));
        assert!(!later.found_the_shells());

        // Outside a project, the folder Milo is run in is still not one to take `rex` from.
        let folder = installed.parent().unwrap();
        assert_eq!(lab.search(None, &[folder], None, folder).found, None);
        assert_eq!(lab.search(Some(folder), &[], None, folder).found, None);
    }

    #[test]
    fn a_rex_named_by_a_variable_or_a_fixed_place_must_be_safe_from_other_users() {
        let lab = Lab::new();
        let home = lab.dir.root.join("home");
        fs::create_dir(&home).unwrap();
        let open_to_group = lab.rex("shared/bin/rex");
        let shared = open_to_group.parent().unwrap();
        fs::set_permissions(shared, fs::Permissions::from_mode(0o775)).unwrap();
        let writable = lab.rex("writable/rex");
        fs::set_permissions(&writable, fs::Permissions::from_mode(0o777)).unwrap();
        let not_a_program = lab.rex("plain/rex");
        fs::set_permissions(&not_a_program, fs::Permissions::from_mode(0o644)).unwrap();
        let app = lab.dir.root.join("Applications/Rex.app").join(IN_APP);

        for refused in [shared, writable.parent().unwrap(), not_a_program.parent().unwrap(), Path::new("relative")] {
            assert_eq!(lab.search(Some(refused), &[], None, &home).found, None, "REX_BIN_DIR {refused:?}");
        }
        // A folder its group can write to is the person's own business on their search path.
        assert_eq!(lab.search(None, &[shared], None, &home).found, found(&open_to_group, Source::Path));
        assert_eq!(lab.search(Some(shared), &[shared], None, &home).found, found(&open_to_group, Source::Path));

        // The app's command is held to the same rule as the variable.
        fs::create_dir_all(app.parent().unwrap()).unwrap();
        symlink(&writable, &app).unwrap();
        assert_eq!(lab.search(None, &[], None, &home).found, None, "a link to a file others can change");
        fs::remove_file(&app).unwrap();
        fs::write(&app, "").unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
        let app = app.canonicalize().unwrap();
        assert_eq!(lab.search(None, &[], None, &home).found, found(&app, Source::App));
        let helpers = app.ancestors().nth(4).unwrap();
        fs::set_permissions(helpers, fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(lab.search(None, &[], None, &home).found, None, "a folder in the app that others can change");
        fs::set_permissions(helpers, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[test]
    fn native_opening_takes_a_rex_in_the_folder_of_apps_only_when_root_keeps_that_folder() {
        let lab = Lab::new();
        let home = lab.dir.root.join("home");
        fs::create_dir(&home).unwrap();
        let rex = lab.rex("Applications/Rex.app/Contents/MacOS/rex");
        let path = std::env::join_paths([rex.parent().unwrap()]).unwrap();
        let applications = lab.dir.root.join("Applications").canonicalize().unwrap();
        let app = applications.join("Rex.app");
        let in_applications = |parent, applications: Option<&Path>| {
            super::in_applications(
                &lab.project,
                &home,
                parent,
                &path,
                applications.map(|folder| (app.as_path(), folder)),
            )
        };
        assert_eq!(in_applications(Some(rex.as_path()), None), None, "a development build has no folder of apps");
        assert_eq!(in_applications(Some(rex.as_path()), Some(applications.as_path())), None, "not root's folder");
        // A Mac's temporary folders lie below root's own folders, as an app does below /Applications.
        if cfg!(target_os = "macos") {
            assert_eq!(in_applications(Some(rex.as_path()), Some(Path::new("/"))), Some(rex.clone()), "the parent");
            assert_eq!(in_applications(None, Some(Path::new("/"))), Some(rex.clone()), "a PATH entry");
            let other = lab.rex("Applications/Other.app/Contents/MacOS/rex");
            let other_path = std::env::join_paths([other.parent().unwrap()]).unwrap();
            let in_other = super::in_applications(
                &lab.project,
                &home,
                Some(other.as_path()),
                &other_path,
                Some((app.as_path(), Path::new("/"))),
            );
            assert_eq!(in_other, None, "another app's rex");
            assert_eq!(super::native(&lab.project, &home, Some(&rex), &path), Some(rex.clone()));
            let in_project = lab.rex("project/src/rex");
            assert_eq!(
                in_applications(Some(in_project.as_path()), Some(Path::new("/"))),
                Some(rex),
                "never the project's"
            );
        }
    }
}
