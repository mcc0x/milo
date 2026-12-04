use std::time::Instant;

use crate::native;
use crate::width::{CellWidth, cell_width};

use super::{Note, Outline};

impl Outline {
    pub(super) fn request_changed_paths(&mut self, now: Instant) {
        let text = if self.root_identity.is_some() && native::identity(&self.repo.root) == self.root_identity {
            self.repo.uncommitted_paths().and_then(changed_paths)
        } else {
            Err("The project folder changed")
        };
        let note = match text {
            Ok(text) => {
                self.copy_request = Some(text);
                "Copy requested; paste to check"
            }
            Err(why) => why,
        };
        self.note = Some((Note::Copy(note), now));
    }
}

fn changed_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Result<String, &'static str> {
    let mut paths: Vec<_> = paths.collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.is_empty() {
        return Err("No uncommitted paths");
    }
    let size = paths.iter().map(|path| path.len()).sum::<usize>() + paths.len() - 1;
    if size > 64 * 1024 {
        return Err("Too many path bytes to copy");
    }
    if paths.iter().any(|path| path.chars().any(|ch| matches!(cell_width(ch), CellWidth::Skip))) {
        return Err("Unsafe path characters; nothing copied");
    }
    Ok(paths.join("\n"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fixture::Fixture;
    use crate::git::Repo;
    use crate::keys::Key;
    use crate::pane::Pane;
    use crate::screen::Screen;

    #[test]
    fn copies_git_status_paths_not_the_tree_or_the_committed_diff() {
        let f = Fixture::new();
        for path in ["clean", "delete", "old name", "mixed", "recreated"] {
            f.write(path, path);
        }
        f.write(".gitignore", "*.ignored\n");
        f.commit("base");
        f.push();
        f.write("committed-only", "already committed");
        f.commit("not pushed");

        f.write("mixed", "staged");
        f.git(&["add", "mixed"]);
        f.write("mixed", "staged then edited again");
        f.git(&["mv", "old name", "new name"]);
        f.git(&["rm", "-q", "recreated"]);
        f.write("recreated", "untracked replacement");
        f.write("drafts/メモ.txt", "new");
        f.write("scratch.ignored", "not in status");
        fs::remove_file(f.root.join("delete")).unwrap();

        let mut repo = Repo::open(&f.root).unwrap();
        repo.read();
        let text = repo.uncommitted_paths().and_then(changed_paths).unwrap();
        assert_eq!(text, "delete\ndrafts/メモ.txt\nmixed\nnew name\nold name\nrecreated");
    }

    #[test]
    fn refuses_the_whole_list_when_a_path_would_be_ambiguous() {
        for path in ["line\nbreak", "line\rbreak", "tab\there", "escape\u{1b}here", "line\u{2028}break"] {
            assert_eq!(changed_paths(["valid", path].into_iter()), Err("Unsafe path characters; nothing copied"));
        }
        let oversized = "x".repeat(64 * 1024 + 1);
        assert_eq!(changed_paths([oversized.as_str()].into_iter()), Err("Too many path bytes to copy"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_unrepresentable_git_path_does_not_produce_a_partial_list() {
        use std::os::unix::ffi::OsStrExt;

        let f = Fixture::new();
        f.write("valid", "new");
        fs::write(f.root.join(std::ffi::OsStr::from_bytes(b"non-utf8-\xff")), "new").unwrap();
        let mut repo = Repo::open(&f.root).unwrap();
        repo.read();
        assert_eq!(repo.uncommitted_paths().and_then(changed_paths), Err("Non-UTF-8 path; nothing copied"));
    }

    #[test]
    fn the_copy_hint_is_clickable_even_without_a_tree_selection() {
        let f = Fixture::new();
        f.write("clean", "tracked");
        f.commit("base");
        let mut outline = Outline::new(Repo::open(&f.root).unwrap(), false);
        let mut screen = Screen::sized(112, 14);
        outline.key(Key::Char('c'));
        outline.draw(&mut screen);
        let text = screen.text();
        let hint = text[13].split_once("Y copy uncommitted paths").unwrap().0;
        outline.key(Key::Click(crate::width::str_width(hint), 13));
        outline.draw(&mut screen);
        assert!(screen.text()[13].contains("No uncommitted paths"));
        assert!(!screen.emitted().windows(5).any(|bytes| bytes == b"\x1b]52;"));
        outline.help().assert_rows_fit(26);
    }
}
