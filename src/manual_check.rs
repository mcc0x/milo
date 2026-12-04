mod store;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{self, BufRead, IsTerminal as _, Read as _, Write};
use std::path::Path;

use crate::git::manual_check::{Changes, Revision, Worktree};
use crate::width::{self, CellWidth};
use store::{Check, Definition, Observation, Store, stamp};

pub(crate) const HELP: &str = "\
Usage: milo manual-check [define | record | clear]

Show one manual behavior check saved on this computer for the current Git worktree.
Run it again after switching revisions to see earlier observations and whether
an observation was recorded at the current checkout revision.

define asks for steps and expected behavior. record asks what build and
environment you used and what you saw. Each answer is one line, up to 1,024 bytes.
Leave the build blank if unknown. Milo keeps up to 16 observations, including
contradictory results. clear asks before deleting the check and all observations.

Use a terminal to define, record or clear. Observations are stored in Milo's
local state, outside the worktree. Avoid pasting secrets. Milo reads Git only
for checkout context. It doesn't verify builds, run checks, capture the screen
or upload observations.
";

const TEXT_LIMIT: usize = 1024;
const OBSERVATION_LIMIT: usize = 16;
const NOT_DEFINED: &str = "No manual check saved in this worktree. Use milo manual-check define to start one.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Show,
    Define,
    Record,
    Clear,
}

impl Action {
    pub fn parse(arg: Option<&OsStr>) -> Result<Self, String> {
        match (arg, arg.and_then(OsStr::to_str)) {
            (None, _) => Ok(Self::Show),
            (_, Some("define")) => Ok(Self::Define),
            (_, Some("record")) => Ok(Self::Record),
            (_, Some("clear")) => Ok(Self::Clear),
            _ => Err("expected milo manual-check [define | record | clear]".into()),
        }
    }
}

pub(crate) fn run(action: Action) -> Result<(), String> {
    let dir = Path::new(".");
    let worktree = Worktree::find(dir)?;
    let state = crate::paths::state_dir().ok_or("Milo's state directory is unavailable")?;
    let store = Store::new(&state, &worktree)?;
    let saved = store.load()?;
    if action == Action::Show {
        return match saved {
            Some(saved) => crate::print_line(&fit(&report(&worktree.revision(), &saved))),
            None => crate::print_line(NOT_DEFINED),
        };
    }
    let input = io::stdin();
    let output = io::stdout();
    if !input.is_terminal() || !output.is_terminal() {
        return Err("use an interactive terminal to change a manual check".into());
    }
    let answer = change(action, dir, &worktree, &store, saved, &mut input.lock(), &mut output.lock())?;
    crate::print_line(answer)
}

fn change(
    action: Action,
    dir: &Path,
    worktree: &Worktree,
    store: &Store,
    saved: Option<Check>,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<&'static str, String> {
    match action {
        Action::Define => {
            if saved.is_some() {
                return Err("This worktree already has a manual check. Clear it first to define another.".into());
            }
            let steps = ask(input, output, "Steps: ", false)?;
            let expected = ask(input, output, "Expected behavior (Enter to save): ", false)?;
            confirm_worktree(dir, worktree)?;
            store.define(Definition { id: stamp()?, steps, expected })?;
            Ok("Manual check saved. After trying it yourself, use milo manual-check record.")
        }
        Action::Record => {
            let saved = saved.ok_or(NOT_DEFINED)?;
            let revision = worktree.revision();
            let oid = revision.oid.clone().ok_or("Cannot record an observation without a Git checkout revision.")?;
            let context = format!("{}\n\n{}", definition(&saved.definition), checkout(&revision));
            writeln!(output, "{}", fit(&context)).map_err(|e| e.to_string())?;
            below_limit(&saved)?;
            let build = ask(input, output, "Build used (leave blank if unknown): ", true)?;
            let environment = ask(input, output, "Environment used: ", false)?;
            let result = ask(input, output, "What you observed (Enter to save): ", false)?;
            confirm_worktree(dir, worktree)?;
            if worktree.revision() != revision {
                return Err("The checkout changed while you were recording. Nothing saved; try again.".into());
            }
            store.record(
                saved.definition.id,
                Observation { oid, changes: revision.changes, build, environment, result },
            )?;
            Ok("Observation saved. Use milo manual-check to see it again.")
        }
        Action::Clear => {
            let Some(saved) = saved else { return Ok(NOT_DEFINED) };
            writeln!(output, "{}", fit(&definition(&saved.definition))).map_err(|e| e.to_string())?;
            let confirm = ask(input, output, "Delete this check and all observations?\nType delete: ", true)?;
            if confirm != "delete" {
                return Ok("Canceled. Nothing deleted.");
            }
            confirm_worktree(dir, worktree)?;
            store.clear(&saved)?;
            Ok("Manual check and all its observations deleted.")
        }
        Action::Show => unreachable!(),
    }
}

fn confirm_worktree(dir: &Path, worktree: &Worktree) -> Result<(), String> {
    if Worktree::find(dir).as_ref() == Ok(worktree) {
        Ok(())
    } else {
        Err("The Git worktree changed. Nothing saved or deleted.".into())
    }
}

fn ask(input: &mut impl BufRead, output: &mut impl Write, prompt: &str, optional: bool) -> Result<String, String> {
    write!(output, "{prompt}").and_then(|()| output.flush()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    input.take((TEXT_LIMIT + 3) as u64).read_line(&mut line).map_err(|e| format!("Could not read an answer: {e}"))?;
    if !line.ends_with('\n') {
        if line.len() > TEXT_LIMIT {
            return Err("An answer is too long; use at most 1,024 bytes. Nothing saved.".into());
        }
        return Err("Input ended. Nothing saved or deleted.".into());
    }
    let line = line.strip_suffix('\n').unwrap_or(&line);
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.len() > TEXT_LIMIT {
        return Err("An answer is too long; use at most 1,024 bytes. Nothing saved.".into());
    }
    let clean = clean_text(line);
    if clean.is_empty() && !optional {
        return Err("An answer is required. Nothing saved.".into());
    }
    Ok(clean)
}

fn clean_text(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            c if matches!(width::cell_width(c), CellWidth::Skip) => None,
            c => Some(c),
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn below_limit(check: &Check) -> Result<(), &'static str> {
    if check.observations.len() < OBSERVATION_LIMIT {
        Ok(())
    } else {
        Err("This check already has 16 observations. Clear the check to start over.")
    }
}

fn checkout(revision: &Revision) -> String {
    let oid = revision.oid.as_deref().unwrap_or("Unknown (no readable HEAD commit)");
    format!(
        "Git checkout revision:\n  {oid}\nCheckout status: {}\nThe checkout is not proof of the running build.",
        changes_label(revision.changes),
    )
}

fn changes_label(changes: Changes) -> &'static str {
    match changes {
        Changes::NoneReported => "No changes reported (excluding ignored files and edits inside submodules)",
        Changes::Dirty => "Dirty (uncommitted changes; HEAD does not describe them)",
        Changes::Unknown => "Unknown (Git status could not be read)",
    }
}

fn fit(text: &str) -> Cow<'_, str> {
    match crate::term::output_columns() {
        Some(columns) => Cow::Owned(crate::wrapped(text, columns)),
        None => Cow::Borrowed(text),
    }
}

fn definition(defined: &Definition) -> String {
    format!("Manual behavior check\nSteps: {}\nExpected: {}", defined.steps, defined.expected)
}

fn report(revision: &Revision, saved: &Check) -> String {
    let mut text = format!("{}\n\n{}\n", definition(&saved.definition), checkout(revision));
    let (here, earlier): (Vec<_>, Vec<_>) =
        saved.observations.iter().rev().partition(|observation| revision.oid.as_ref() == Some(&observation.oid));
    if here.is_empty() {
        text.push_str("\nNot checked on this revision.\n");
    } else {
        text.push_str("\nObservations recorded at this checkout revision (newest first)\n");
        for observation in here {
            show_observation(&mut text, observation);
        }
    }
    if !earlier.is_empty() {
        text.push_str("\nEarlier observations at other checkout revisions (newest first)\n");
        for observation in earlier {
            show_observation(&mut text, observation);
        }
    }
    text.trim_end().to_owned()
}

fn show_observation(text: &mut String, observation: &Observation) {
    let build = if observation.build.is_empty() { "Unknown (not stated)" } else { &observation.build };
    let _ = writeln!(
        text,
        "\nRecorded at checkout revision:\n  {}\nCheckout then: {}\nBuild you stated (not verified): {}\nEnvironment you stated: {}\nObserved by you: {}",
        observation.oid,
        changes_label(observation.changes),
        build,
        observation.environment,
        observation.result,
    );
}
