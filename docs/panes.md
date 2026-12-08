# Using the panes

Use a UTF-8, xterm-compatible terminal that supports cursor positioning and an alternate screen, or Windows Terminal on native Windows. Both input and output must be terminals. Hardware VTs and the Linux text console are not supported; a non-`dumb` `TERM` alone does not establish compatibility. With redirected output, `TERM=dumb` or `TERM=linux`, use `milo doctor`, `milo COMMAND --help` or another text command instead. Standalone panes do not need Rex or a particular shell.

Outline and History start in the current directory unless you give them a path. Inside a Git repository they use its root, even when you start in a subfolder. In a plain folder, Outline shows just the files and History says it is not a Git project. To outline a directory named like a command, give its path explicitly: `milo ./history`.

If you initialize Git in that folder, open panes pick up the repository and its saved worktree choices without restarting. Switching branches does not erase remembered folder folds or mark the newly visible timeline as newly arrived.

In a managed Rex pane, Follow mode lets Outline and History use the adjacent shell's working directory, even with a coding agent in the foreground and no directory report from the prompt. If the directory is missing, the pane says **Waiting for shell**; if it cannot open the reported folder, it says **Shell folder unavailable**. It keeps showing the last project and names it when space permits. Neither message changes your project preference to Pin. A standalone pane stays in the project where you opened it.
If Git temporarily cannot identify the shell's project, the pane keeps the last project and retries without another `cd`.
If shell tracking itself stops, the notice changes to **Shell tracking unavailable**. Reopen the pane to reconnect.

## What fits in a pane

| Pane | Size | What you see |
| --- | --- | --- |
| Outline | 7 rows or fewer | A strip of changed files in a Git project, most recently written first, flowed across the width |
| Outline | 52 columns or more | In the tree, the type of change and how many lines each file gained and lost |
| Outline | 60 columns or fewer, 12 rows or more and focused | Above the key hint, the selected entry's full name, and its change when that fits beside it. The row stays blank while focus is elsewhere, so the tree does not move when a tap focuses the pane |
| Outline and history | 12 rows or more | A key hint |
| History | 3 rows or fewer | Recent commits without the heading, dots or divider |
| History | 52 columns and 8 rows or more | A row of dots when there is more than one commit |
| History | Narrow | A shorter summary, such as `↑2` for two commits to push or `no tracking` for a branch that does not track a remote branch |
| History | 60 columns or fewer and focused | The selected commit's subject wraps below the list when its row cuts it off, so you can read it without widening the pane |
| Usage | Narrow | The limiting window takes priority; if its status does not fit, the provider name stays visible |
| Reader | 2 rows | The filename and one line of content; `n` and `N` show the changed line itself |
| Reader | Narrow | The whole filename before the type of change and its line counts |

In narrow History, the wrapped subject uses only the room below a clicked row, so the row stays under the pointer. In a two-row pane, expanding a commit uses the second row for its first file or an empty-commit note. Collapse it to see the subject again.

The outline and history update on their own. While Git checks the project, the panes keep showing the last result and responding to keys. macOS uses file-change notifications. Where the pane needs to watch but notifications are missing, including on Linux and Windows, Milo checks about every two seconds. See [keys and marks](keys.md) for colours and symbols.

In a plain folder, Outline lists the top level and the folders you expand. A partial-listing warning means Milo reached the 50,000-entry limit or couldn't read every entry. In both plain folders and Git worktrees, Outline warns and omits names that aren't valid UTF-8 rather than showing a name that could open a different file.

If Git holds the index lock for more than a moment, Outline, History and the working-file Reader show `Waiting for Git` and pause automatic updates. They update when the lock clears; Milo never removes it.

Untracked files appear before Milo counts their lines. In a wide outline, `?` means the count is not ready, not zero. The outline counts the files in view in small batches as you scroll; a folder shows `?` while any of its new files are still uncounted.

If filtering or folding hides the selected file, Outline keeps the cursor on its nearest visible folder. Press `r` to refresh counts, including offscreen files.

Press `/` and type part of a filename or path to find it without opening each folder. If the tree is showing changed files only, search uses that same filter. Use the arrow keys to choose a result and `Enter` to read it. Press `Esc` to leave the search without losing your place in the tree. [See Outline path search.](img/pane-outline-comparison.webp)

## Comparing commits

History counts commits to push against the branch's tracked remote branch. `no branch tracked` means there is no tracked branch, not that all commits have been pushed. Milo can still use the remote's default branch to mark commits for comparison. `no remote` means the project has no remote configured.

Expand a commit to see its seven-character ID beside the file count. Narrow panes keep that space for the subject instead. Press `c` on a commit or one of its files to copy the full commit ID. If clipboard copying is unavailable, the panel shows the ID to select manually.

History lists the latest 300 commits. If there are older ones, `G` takes you to the oldest displayed commit, with `Older commits not shown.` underneath when there is room. A subject longer than 4,096 bytes is cut there and ends with `…`.

Expanding a commit that touched thousands of files shows `Reading files…` under it while Git lists and counts them. The pane keeps taking keys meanwhile, and the files appear under their commit when they are ready, wherever the cursor has gone.

<p align="center"><img src="img/history-reading-files.webp" width="543" alt="History with the newest commit open and Reading files… under it, while the cursor has already moved to the commit below"></p>

A shallow clone has only part of the project's history. If you expand a commit whose parent is beyond the shallow boundary, History says `Shallow history: parent unavailable.` It does not show every file as new. After fetching more history, press `r` to reload. A genuine first commit still shows its added files.

## Reviewing a branch

`milo compare BASE` reviews the checked-out tip against `BASE`: it shows the net change from their merge base to `HEAD`, without counting base-only changes since they diverged. Name a different tip after the base to review it without switching branches:

```sh
milo compare main topic
milo compare main topic --print
milo compare main topic --first src/lib.rs
```

Both endpoints are local names: a branch, a tag, a remote-tracking ref such as `origin/main`, or a commit ID. Milo does not fetch, switch branches or write to the checkout. Review marks are stored separately in Milo’s local state.

The names are resolved once, when the review opens, and the top of the pane names the three commits it is pinned to: the tip, the merge base and the base. Everything after that is read from those commits, so a branch that moves while you read changes nothing on screen. Press `r` to resolve the names again; the hint row says whether the base or the tip moved. If they can no longer be compared, the last comparison stays.

Uncommitted work is never part of the comparison. Staged, unstaged and untracked changes from the current checkout are listed apart, under **Not compared: uncommitted in this checkout**, even if you name another tip. A file you are still editing is read as the tip has it. The separate list does not count outgoing commits or diff against your upstream.

Milo refuses, and says why, rather than compare something you did not ask for:

- a name nothing in the repository has, such as a remote branch that was never fetched;
- a name that could be a tag and a branch, or two other references, that lead to different commits, also when a suffix such as `~1` walks on from it (name one in full, such as `refs/heads/main`);
- a range or an option where a name should be;
- two commits with no history in common, or none this shallow clone holds;
- criss-cross history, where the two have more than one merge base. The message lists them; name one as the base to compare from it.

A tip that is already part of the base says `Nothing to review`.

### Keep your place in a review

Use these keys in the **file list**. Reading a file does not mark it.

| Key | Action |
| --- | --- |
| `m` | Mark the selected file reviewed. |
| `n` | Open the next unread or changed-again file, wrapping at the end. In the file reader, `n` instead moves between changed blocks. |
| `C` | Ask to clear this review’s marks. Press `y` to clear or `Esc` to keep them. |
| `s` | Save the displayed branch tip and notes as this comparison’s local checkpoint, replacing the previous round. |
| `v` | Switch between **Branch changes** and **Since saved review**. |
| `X` | Ask to clear the checkpoint and all notes. File marks stay. |

Milo saves marks per worktree and resolved base and tip identities, not per spelling. With `topic` checked out, `milo compare main` and `milo compare main topic` share marks. Switching to another branch gets a different queue even if both branches point to the same commit. A raw commit ID or detached `HEAD` identifies a commit rather than a branch.

Refresh with `r` or reopen the review after the branch moves. A mark remains **Reviewed** if the file’s change is identical (paths, blobs and modes). A previously marked file with a different change is **Changed again**; one with no mark is **Unread**. In a narrow list these appear as `*`, `!` and `.` respectively. Milo brings forward earlier marks stored under `HEAD` when it can identify the branch that owns them. If several branches could own them, it leaves them aside and says so rather than mixing them into your current queue.

### Give feedback on a pinned branch

While reading a file, press `i`, choose a line or press `v` to select a range, then press `Enter` to write. Press `p` from the reader or list to preview and copy notes; the [patch note controls](#notes-on-the-patchs-lines) also apply here. Notes stay in the pane unless you save a checkpoint with `s` in the branch file list. Saving does not copy or send feedback.

After another commit or a rewrite, reopen the same comparison. **Branch changes** still starts at the merge base. **Since saved review** compares the saved tip’s tree directly to the current pinned tip, so it includes dropped edits and can include upstream changes from a rebase. It does not say who made a change or whether a note was resolved. Press `p` in either view to see the notes, including **Earlier notes** from other revisions. Nothing advances the checkpoint until you press `s` again. Milo writes no Git ref to keep the commit alive: if Git prunes it, the delta is unavailable, but the saved quotes remain readable.

A branch note quotes the original lines and includes the full IDs of the pinned tip, merge base and base. New-side lines name the path and line at the tip; removed lines name the old path and line at the merge base, including the old path of a renamed file. After `r` changes the pinned comparison, the note stays copyable with its original locations and stops marking the new lines. A surviving review mark does not re-anchor a note. Unlike a [patch note’s historical location](#notes-on-the-patchs-lines), a branch note points to committed snapshots, not to a formerly matching line in the working file.

In the notes list, select a single note and press `o` to read its original file at the first noted line. For notes covering both sides, Milo starts on the old side; press `Tab` to switch sides. `Esc` returns to the same note. The view is read-only. If Git no longer has the original source, Milo explains why and shows the saved quote instead, without opening today’s file.

### Reading from the first change

Enter opens the selected file’s comparison and starts at its first changed block. The bar under it says where that change is and in which revision:

- `first change line 42 at the tip` when that block adds or replaces lines;
- `first change removed at line 17 of the merge base` when that block only removes lines, which exist only in the older revision;
- why there is no line, for a file that moved without a changed line, changed only its mode, is not text or is a submodule.

`[` and `]` move to the previous and next file, each from its first change; `q` goes back to the list. Add `--open FILE` to either comparison form to start at one file.

### Without a pane

`milo compare BASE [TIP] --print` prints the three commits in full, each changed file with its line counts, and the uncommitted files apart. `milo compare BASE [TIP] --first FILE` prints where one file's first change is, for an editor or a script:

```text
file    src/lib.rs
side    tip
commit  9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0c
line    42
at      src/lib.rs:42
```

`side` is `merge base` when the first changed block only removes lines, and `commit` names that revision. A file with no such line prints `none` and the reason. Never look the line up in the checkout: its line 42 may be different text.

In branch review, Git 2.40 and later reads tree attributes such as `-diff` from the tip. Older Git reads them from the checkout, so an uncommitted `.gitattributes` can still affect whether a file counts as text.

## Comparing two exact snapshots

Use `--between` after a rebase or force-push to see what changed between the old and new tips, not what either branch changed since a common ancestor. For example, keep a local name for the old tip and compare it to the updated branch:

```sh
milo compare --between before-rewrite topic
milo compare --between before-rewrite topic --print
milo compare --between before-rewrite topic --first src/lib.rs
milo compare --between before-rewrite topic --open src/lib.rs
```

Supply both names in old-to-new order. They must resolve locally and unambiguously, but the commits need not share history. Milo compares the two trees directly, ignoring Git replacement refs. The two commits stay pinned until you press `r` in the list; uncommitted files are listed apart as in branch review. Identical trees produce no changed files even if the commit IDs differ.

The file list and first-change navigation work as in branch review. `--print` shows the full old and new commit IDs instead of three branch-review IDs. For `--first`, read the line from the reported commit and path: `side new` names the new endpoint and `side old` a removed line in the old endpoint. **Exact comparison has no review queue or line notes**: it neither loads nor changes branch marks, and `i` and `p` do not open notes.

## Reading files

Open a file from the outline or history with `Enter` or a double-click. Inside Rex it opens in a floating reader, and the next file you open from that pane becomes a [tab](#tabs-in-the-floating-reader) of the same reader. Any shell you split beside the reader stays open. Outside Rex the reader takes over the pane; `q` brings you back.
History catches up with repository changes when you return from a file, keeping that file selected if it is still in the timeline.

### Find text or go to a source line

- Press `/`, type literal, case-sensitive text and press `Enter`. While Find is open, `n` and `N` move between matches and wrap at the end. Press `Enter` again to keep the match in view, `/` to change the query, or `Esc` to cancel. Once Find closes, `n` and `N` go back to navigating changes.
- Press `:`, type a source line number (starting at 1) and press `Enter`. The Reader moves within the current tab; `Esc` cancels the prompt. A number past the end goes to the last line and reports **Past the end**. From the shell, use `milo view FILE --line LINE`, optionally with `--commit ID` for a committed version.

Both commands use the working file or displayed snapshot’s source lines, not removed diff lines. They aren’t available in a patch handed to `milo review`, in the compact diff (`c` to return to full source), or in the editor or a media preview. Switch rendered Markdown to source with `m` first. In source, a `›` at the right edge means the line continues past the visible columns. Pan right with the arrow key or `l`; the cue disappears when the end fits.

### When Reader cannot show text

If a file cannot be shown as source, Reader reports the reason it can establish. A leading UTF-16 or UTF-32 byte-order mark is identified by byte order; NUL bytes and invalid UTF-8 have separate messages. For an unsupported encoding, open the file in a tool that can read it, or convert a copy to UTF-8. A binary diff may instead report **No text diff available**. Reader does not transcode the file or fall back to the working copy when you asked for a committed version. [Supported working-file media](#reading-pictures-video-and-markdown) have their own preview and diagnostics.

### File actions

Press **a** in the Outline tree or while reading a working file. In Find, press **Ctrl-T** instead: letters still go into the query. **Ctrl-A** and clicking **Actions** work in all three views. The menu names its target. Choose a row with the arrows and `Enter`, click the choice, or press `Esc` to go back. `Enter` in the tree and Find still opens Milo's Reader. Open and Reveal keep their [Mac shortcuts](#opening-a-file-outside-milo-on-a-mac).

**Preview with tkmp** is an explicit alternative for a working Markdown file. In Rex, it opens a split beside the shell; preview another file in the same tab to replace Milo's preview, not your shell or Reader. Milo does not send a commit, a diff or an editor draft to tkmp. Outside Rex, keep reading in Milo. `milo doctor` reports whether it can find the optional executable without running it. Nothing to enable, install or configure in Milo.

**Copy Relative Path** copies a working file’s path within the project, not its contents. The panel shows the path for manual selection if the terminal does not support clipboard copying.

In Peek Outline, the preview goes beside the shell even when another pane opened Peek. Dismissing Peek still returns focus to the pane that opened it. If an older saved Rex layout does not identify the shell, save the layout again in Milo setup before previewing from Peek.

Milo looks for `tkmp` in absolute `PATH` directories outside the checkout and current directory. Use a personal directory such as `~/.local/bin` on `PATH` if your shared tool directory is writable by other users. The selected `.md` or `.markdown` file must be regular UTF-8 text, at most 512 KiB when launched, without terminal controls. Links and paths through linked directories are refused.

Use tkmp only with a previewer, document and project you trust. Milo checks the working file before passing its absolute path as one argument. [tkmp](https://github.com/tfcace/tkmp) runs as your user: it watches and reopens the path on save, emits terminal output and renders diagrams through its embedded JavaScript engine. Those later reads and renders are not sandboxed or bounded by Milo. Milo does not load tkmp's Rex plugin or read the clipboard.

#### Using the full pane width with tkmp

Milo passes only the filename, so a tkmp build without width support needs no special arguments. If **your build's `tkmp --help` lists `--max-width`**, you can opt into full width yourself. Put an executable named `tkmp` in a directory you own, such as `$HOME/.local/bin`, outside the project and before the real tkmp on Milo's `PATH`. Use this as its contents, replacing the quoted executable path with the absolute path to your trusted width-capable binary:

```sh
#!/bin/sh
exec "/absolute/path/to/real/tkmp" --max-width 0 "$@"
```

Make the wrapper executable (`chmod 700 "$HOME/.local/bin/tkmp"`). The absolute path avoids calling the wrapper again; `"$@"` forwards Milo's filename as one literal argument, including spaces and shell punctuation. `milo doctor` should report the wrapper's path. No Milo extra-arguments setting is needed. Built-in fit-to-pane support is tracked in [#94](https://github.com/mcc0x/milo/issues/94), pending a released version with [the upstream width option](https://github.com/tfcace/tkmp/pull/1).

### Opening a file outside Milo on a Mac

In the Outline tree, highlight a file with the keyboard or a click. In Find, type a query and choose a result with the arrows. Press **Ctrl-O** to open that file in its default app, or **Ctrl-R** to select it in Finder. The same keys act on the **shown working-file tab** in Reader. `Enter` and double-click still read in Milo. The short strip has no cursor: use `/` to choose a file.

These actions use the file on disk, not the text on screen. They do not export a commit, patch or draft. Finish editing before using them. Use Reveal for folders, executable files, scripts, Finder aliases or files with a custom app binding. A missing file, a symlink, or a path through a linked project folder is refused; Milo never substitutes another file or its parent.

Outside Rex, use a direct Terminal.app or Ghostty session in its standard location. A direct iTerm2 session can also qualify, but a separate session server, an unrecognized shell or wrapper, or a multiplexer prevents Milo from confirming the viewer. Inside Rex, exactly one app must be attached to this session over a local connection as the same user. SSH, remote or mixed viewers, and an uncertain result leave the file unopened. Milo checks when you ask for actions and again when opening or revealing; it never copies the file to a client.

### File names as links in Rex

In a Rex pane on a Mac, the files Milo names can be links: the files of an expanded commit in History, the files in Outline's tree and its changed-files strip, and the Reader's heading for a working file. In Rex for Mac, ⌘-click one to open the file in its default app, or point at it and press ⌘Y to preview it in Quick Look.

A file is a link only where **Ctrl-O** would open it: the same checks decide, and the same viewer must be confirmed. So a symlink, a path through a linked folder, an executable file, a script or another launchable type, a Finder alias and a file with a custom app binding are never links; neither is a missing file, a folder, a committed version in the Reader or a [handed-over patch](#reviewing-an-agents-edits). A file from a past commit in History is a link only if it is in the worktree now and passes those checks; the link opens it as it is now. Milo checks a file when it first draws its name and again each time the pane looks for changes.

Links appear only once Milo has confirmed, as for **Ctrl-O**, that exactly one Rex app on this Mac, as the same user, shows the session, and Milo checks that again every 10 seconds. A pane on another computer, one shown by a remote or second app, or one Milo cannot confirm has no links, and Milo never copies a file to a client. A link names this Mac by its host name; Milo writes none when that name is a loopback name such as `localhost`. A plain click, a double-click and every key still do what they did in Milo; the links take no room and change nothing that is drawn. Outside Rex, Milo writes no links.

To turn them off, set **File links in Rex** to off in the appearance settings, for every project or just this one. In a preferences file, the line is `file_links = false`.

### Tabs in the floating reader

A reader with one file looks as it always has. With a second file, a row of names appears above it: the shown tab is bold and has a `×`, and a yellow `*` before a name marks unsaved edits. Opening a file that already has a tab shows that tab; the file as of a commit is a tab of its own, named with the commit. Two files of the same name are shown with their folders.

<p align="center"><img src="img/reader-tabs.webp" width="887" alt="A reader with three tabs, table.rs shown with its close mark, and main.rs and notes.md each marked with an asterisk for unsaved edits"></p>

| Key | Action |
| --- | --- |
| `Ctrl-N` / `Ctrl-P` | Next or previous tab |
| `Ctrl-W` | Close this tab. While editing with unsaved changes, asks first |
| `q` or `Esc`, while reading | Close this tab |
| Click a name | Show that tab |
| Click `×` | Close the shown tab |

Where every tab is shown and room is left, the right end of the strip names those keys: `^N ^P tabs · ^W close`, or `^N ^P tabs` alone. `?` lists them first.

Each tab keeps its own place in the file, and while it is being edited its cursor, draft and undo history, however long another tab is shown. A tab that was only being read shows the file as it is now when you come back to it. Closing the last tab closes the reader.

In a narrow pane the strip keeps the shown tab and as many neighbours as fit whole. `‹` and `›` at its edges stand for the tabs beyond, with a `*` when one of those has unsaved edits; click an edge to move that way. A pane under four rows tall shows the file without the strip; the keys still work. [See the strip at 34 columns.](img/reader-tabs-narrow.webp)

Tabs belong to one reader, which belongs to the pane that opened it and to that pane's project. Another Rex session, another project's outline and History beside Outline each have a reader of their own. A reader started with `milo view` in a shell is sent no files by another pane; it gets more tabs only when you [reopen a list](#reopening-tabs-and-named-sets) in it. The reader's Rex label is the file it was last asked to show; it does not follow `Ctrl-N` and `Ctrl-P`.

### Reopening tabs and named sets

Milo remembers which files a reader had open, for each worktree, so that you can pause and come back to the same files and revisions. Nothing reopens on its own: opening one file opens that file.

- **Last tabs** are the tabs of the reader last used in a worktree. Closing one tab takes it off the list. Closing the whole reader, with `Ctrl-C`, by closing its last tab or from outside, keeps the tabs it still had.
- **A named set** is a list you saved, such as “Rex compatibility”. It changes only when you replace, rename or delete it. Opening, scrolling, closing and reopening tabs never touch it.

Press `Ctrl-T` in a reader, while reading or editing, for the lists of its worktree. Where no reader is open, run `milo tabs`, or `milo tabs --last` to start at the last tabs. In Rex, **Milo: Reopen Last Reader Tabs…** and **Milo: Open a Reader Tab Set…** open the same screen in a floating pane for the project of the tab's shell.

| Key | Action |
| --- | --- |
| `Enter` | Preview the selected list, or name a new set on **Save these tabs as a named set…** |
| `s` | Save the reader's tabs as a new named set |
| `o` | Replace the selected set with the reader's tabs, after `y` |
| `r` | Rename the selected set |
| `d` | Delete the selected set, after `y` |
| `Esc` or `q` | Back to the reader |

Saving under a name that already has a set asks `Replace “NAME” with the N open tabs?` and keeps the set unless you answer `y`. A rename onto another set's name is refused. Deleting removes that saved list only: files, drafts and open tabs stay as they are. `s` and `o` need a reader, so `milo tabs` and the Rex actions show neither.

A list is always previewed before anything opens. Each row is one tab: `working file` for the file as it is on disk now, or `commit` and the start of the commit ID for a file as of that commit. The line under the rows gives the ID in full. `shown` marks the tab that was in front, and `open` a file the reader already has.

| Key | Action |
| --- | --- |
| `Space` or a click | Select or deselect the tab |
| `a` | Select every tab that can be reopened, or none |
| `Enter` | Reopen the selected tabs |
| `Esc` | Back to the lists |

A working file that is no longer in the worktree is marked `missing file`, and a file at a commit the repository no longer has is marked `unavailable`. Neither can be selected, and the working file is never shown in place of a file at a commit.

<p align="center"><img src="img/reader-tab-sets-preview.webp" width="822" alt="Preview of the set Rex compatibility: c.txt at a commit marked unavailable, b.txt at a commit selected, a.txt marked missing file, 1 of 3 selected, and the full ID of the missing commit under the rows"></p>

Where no reader is open, the selected tabs open in their saved order with the same tab in front. In a reader that has tabs, those stay as they are, with their drafts, cursors and places; a file that already has a tab is not opened twice, and the others are added after the open tabs in their saved order. The working file and the same path at a commit are two tabs.

A working file is read from disk as it is now and shown from the line it was last read to, or as near as a changed file allows. A draft is never reopened by a list: press `e` on the file and Milo offers a [kept draft](#editing-files) as it always does. Reopening tabs starts no command, agent or shell and restores no Rex session.

Lists are kept in the `tabs` folder of Milo's state folder, in a folder named after the worktree's path, readable only by you. Outside Git, the folder a file is in counts as its worktree. A list holds paths, full commit IDs, the line each tab was read to and which tab was shown. It never holds a file's text or a draft, and nothing is written into the project. A worktree that is moved or renamed starts with no lists. A second reader in the same worktree replaces the last tabs with its own once its tabs change or it closes; `Ctrl-T` in that reader still offers the list from before. [See the lists over a reader.](img/reader-tab-sets-lists.webp)

On iPhone, choose the **Phone** layout in `milo setup`, which puts Outline below the shell instead of beside it; see [setup](setup.md#in-rex). Enable [Rex → Settings → Keyboard → Open Keyboard Manually](https://www.superlogical.com/rex/docs/reference/ios-settings#setting-keyboard-open-keyboard-manually) to browse without raising the keyboard. Tap a folder to expand it, tap a file to select it, and double-tap to open it. This setting affects **all** terminal panes on that iPhone, not just Outline. Tap the keyboard button to type in a shell. If the keyboard reopens when you return to a terminal, turn off **Keep Keyboard Open** in the same settings.

For a quick look at the tree, use **Milo: Peek Outline** in Rex. It reuses one floating outline per tab. Close the peek with `Esc` or `q` rather than removing a permanent pane.

`milo view FILE` reads a working file. `milo view FILE --line LINE` or `--line LINE:COLUMN` opens it with that line in view and its number marked; `e` then starts editing there. `milo view FILE --commit ID` reads the version from a commit. Give the file's path as it was in that commit, relative to your current directory or as an absolute path. For example, from `src`, use `milo view main.rs --commit ID`. Milo ignores `.` components and repeated slashes, but rejects `..`. Use a full or abbreviated hexadecimal commit ID, not a branch name or `HEAD`.

Use `milo view FILE --commit ID --line LINE` to mark a one-based source line in the read-only snapshot, regardless of which lines were deleted in its diff or what is in the working file now. `LINE:COLUMN` also works; the column appears in the location notice but does not start editing. If the line is past the end, the reader shows the last source line without marking a line that doesn't exist.

Committed-file lookup requires a UTF-8 path. A working file with a non-UTF-8 name can still be read directly, without a Git diff.

The reader shows the whole file with changed lines marked, and colours the languages below. Working files and files at a commit are recognised the same way, by file name, in any letter case. It uses a small scanner, not a full parser. Other files show as plain text, as does a script whose `#!` line names a different language from its extension. The working-file reader will not open a file outside the project through a linked folder.

### Opening a file from a terminal's output

A compiler prints `src/reader/disk.rs:184:17`, or an agent says it changed `docs/migration.md`. Focus that Rex pane and run **Milo: Open File from Terminal Output…** from the command palette. A single file opens at once in a floating reader, at the line printed with it. Several open a list in the palette, the most recent first, each with the diagnostic or sentence it came from; type to filter by path or message. If the output names no file of the project, Milo says so and opens nothing.

- **What is read.** Only the pane the action was run in, only when you run it, and only the end of its output: the last 256 KiB Rex holds for the pane, of which Milo looks at the last 2,000 lines. Moving the focus while the list is open does not change which pane was read. Nothing is captured in the background, indexed or saved.
- **What counts as a file.** A path that leads to a file in the pane's worktree: the Git worktree holding the folder the pane's program works in, or that folder itself outside Git. Relative paths start from that folder. Milo reads `FILE:LINE`, `FILE:LINE:COLUMN`, `FILE(LINE,COLUMN)`, `FILE#LLINE` and Python's `File "FILE", line LINE`. The same place mentioned again is listed once; other lines of the same file are listed separately.
- **What is refused.** A path that leads outside the worktree, directly or through a link, into another worktree or submodule inside it, or under `.git`. A web address, `~` and a path that does not exist are passed over. Milo opens nothing from a pane running `ssh`, `mosh`, `telnet` or `et`, from a pane of another Rex host, or when it cannot read the folder of the pane's program, as under `sudo` or once the program has exited: the same path could name another file there.
- **Where it opens.** As a tab of a reader already floating over that tab for the same worktree, or else in a new floating reader. A file that already has a tab is shown in that tab with its draft; only the draft's cursor moves to the line. The action closes no reader, types nothing into the terminal, runs nothing the output names and opens no links.

The line's number stays marked while you read, and the hint row says `Line 184:17` for a few seconds. A column is counted in characters. A line past the end of the file shows its end. To choose without the palette, as from a script, pass the entry as it would be listed: `rex do milo_open_output choice=src/reader/disk.rs:184:17`.

### Languages

| Language | Files | Coloured across lines |
| --- | --- | --- |
| Rust | `.rs` | Nested block comments, strings, raw strings |
| Python | `.py`, `.pyi` | Triple-quoted strings |
| JavaScript, TypeScript | `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.mts`, `.cts`, `.tsx` | Block comments, template strings |
| Go | `.go` | Block comments, raw strings |
| Java | `.java` | Block comments, text blocks |
| Kotlin | `.kt`, `.kts` | Nested block comments, raw strings |
| Scala | `.scala`, `.sc`, `.sbt` | Nested block comments, raw strings |
| Dart | `.dart` | Nested block comments, triple-quoted strings |
| C, C++ | `.c`, `.h`, `.cc`, `.cpp`, `.cxx`, `.hpp`, `.hh` | Block comments, C++ raw strings |
| C# | `.cs` | Block comments, verbatim and raw strings |
| Swift | `.swift` | Nested block comments, multiline and raw strings |
| PHP | `.php` | Block comments, strings, heredocs |
| Ruby | `.rb`, `.rake`, `.gemspec`, `.ru`, `Gemfile`, `Rakefile` | `=begin` comments, heredocs |
| Elixir | `.ex`, `.exs` | Triple-quoted strings |
| Lua | `.lua` | Long comments and long strings |
| Shell | `.sh`, `.bash`, `.zsh` | Quoted strings |
| SQL | `.sql` | Block comments |
| HTML, SVG, Vue, Svelte | `.html`, `.htm`, `.xhtml`, `.svg`, `.vue`, `.svelte` | Comments, tags, attribute values, and the JavaScript and CSS inside `script` and `style` |
| XML | `.xml` | Comments, tags, attribute values |
| CSS, SCSS, Less | `.css`, `.scss`, `.less` | Block comments |
| Markdown | `.md`, `.markdown`, `.mdx` | Fenced code blocks, comments |
| JSON | `.json`, `.jsonc` | Block comments |
| YAML | `.yaml`, `.yml` | Quoted strings |
| TOML | `.toml` | Multiline strings |
| Terraform, HCL | `.tf`, `.tfvars`, `.hcl` | Block comments, heredocs |
| Dockerfile | `Dockerfile`, `.dockerfile` | |
| Makefile | `Makefile`, `GNUmakefile`, `.mk` | |

Every language has its comments, strings, numbers and reserved words coloured. Markup has tag names, attributes and entities coloured instead, and text between tags is left plain. Markdown has headings, list marks, links, inline code, code blocks and quotes coloured; emphasis and tables stay plain, and a code block is one colour whatever language it holds. Ruby and Elixir strings in quotes are coloured one line at a time. Colour never changes the text shown, and the marks for added, removed and changed words are drawn over it.

When a removed line and the added line that replaces it look alike, the reader highlights the words that changed. A word is a run of letters, digits and underscores in any script; text written without spaces, such as Chinese or Japanese, is compared one character at a time. Highlighting only adds emphasis: the text shown is the same with or without it. Lines that share too little, lines with many separate changes and lines whose edits span more than about a hundred words keep only their red or green background, as do the remaining lines of an unusually large diff.

The reader also labels hidden differences next to the text: `[tab]` versus `[4 spaces]`, `[LF]` versus `[CRLF]`, or a mark such as `[zero-width space U+200B]`. It highlights the character affected by a changed mark, including a combining accent. Ordinary edits do not label unchanged whitespace or marks. Use the horizontal scroll keys to reach labels on long lines.

Press `n` or `N` to jump to the next or previous change. The Reader briefly shows your position (for example, `Change 2 of 5`) or `No changes` if there is nothing to jump to. Navigation wraps in both directions.

Press `c` to fold long unchanged stretches, leaving a little context around each change. Click a folded row to read just that stretch, or use `Tab` and `Enter`. Press `c` again to see the full file. [See the same diff in both views.](img/pane-reader-comparison.webp)

## Reviewing another worktree’s changes

From anywhere inside a checkout, run `milo worktrees`. Pick a branch and path with the arrow keys and press Enter. Only that checkout’s changes are loaded. Press Enter on a file to read it; Esc goes back to the changes, then back to the worktrees. Press `r` to refresh either list or `?` for keys. No Rex session is needed.

Staged rows compare the index with HEAD; unstaged rows compare the files with the index. A file can appear twice. Untracked text is shown as added, deleted text as removed, and moves as a deletion and an addition. The Reader is a read-only snapshot. A clean checkout says so; Milo does not descend into submodules to review their working files. Locked, missing and detached checkouts cannot be opened. If the checkout moves or its branch changes, refresh the picker and choose again.

## Reviewing an agent's edits

`milo review PATCH` shows what a coding agent says it changed, and nothing else. `PATCH` is a unified diff made from a record of the agent’s own edits, not a diff of the whole worktree. The agent *hands it over*; Milo does not work it out.

Each file the patch names is shown as it is now, whole, with only the patch's lines marked as added or removed. Your own uncommitted work in the same file, another agent's edits, and anything staged or not yet known to Git read as plain unchanged lines. A file the patch does not name is never shown. Nothing is compared with a commit, so the review does not depend on what Git calls changed.

```sh
milo review /tmp/edits.patch --from "Claude Code"           # in your terminal
milo review /tmp/edits.patch --from "Claude Code" --float   # from an agent's shell inside Rex
```

`--from NAME` is shown in the heading as `patch from NAME`, with the file's place among the patch's files. `--float` is for a program with no terminal of its own: it opens the review in a floating pane over the Rex tab the program runs in, prints how many files are shown and a `Not shown:` line with the reason for each that is not, and exits. Without `--float` the review opens in the terminal you run it in.

| Key | Action |
| --- | --- |
| `]` / `[` | Next or previous file of the patch |
| `r` | Read the files again |
| `n` / `N`, `c`, scrolling | As in the reader |
| `i` | Write a note on a line or a range of lines |
| `p` | List the notes, to copy, edit or remove them |
| `q` or `Esc` | Close; asks first while a note was never copied |

With more than one file, the last row begins with `[ ] files`. In a pane too narrow for the place in the heading, that hint carries it instead, as `[ ] file 2 of 3` or `[ ] 2/3`, and gives up the other keys first.

The review is read-only: `e` says so, and no file is written, in the project or outside it. The patch is read once when the review opens and is not copied or kept. Milo starts no program for it and asks Git nothing but where the project's top folder is, which the patch's paths are relative to.

### Notes on the patch's lines

Press `i` to say something about what you are reading without leaving it. A cursor (`›`) appears on the change in view. Move it with the arrow keys or `n` / `N`, press `v` to hold a range from there, and `Enter` to write. `c` already folds unchanged lines in every reader, so the note key is `i`.

![A note being written under a patch: the cursor is on added line 13, and the panel below is headed Note on src/billing.rs, line 13](evidence/review-notes/write.png)

The note is written in a panel under the lines, which stay on screen. Its heading says which lines it is about. A line the patch added or left alone is named by its number in the file now. A line the patch removed has no number now, so it is named by its number before the patch and marked: `removed line 17 (old numbering)`. A range over both says both.

| Key, while writing | Action |
| --- | --- |
| `Enter` | Keep the note for review |
| `Ctrl-Y` | Copy this one note now, and keep it in the list as copied |
| `Ctrl-N` | New line |
| `Esc` | Cancel; asks first if there is text to lose |

Either way the file is shown again from where you were reading it. A line with a note has a `•` beside it.

Once there is a note, the last row counts those not copied yet, as `p 2 notes`. `p` opens the list: every note with its place and whether it has been copied, and under it the exact text that would be copied for the entry chosen. The first entry is all the waiting notes as one message.

| Key, in the list | Action |
| --- | --- |
| `y` | Copy the chosen entry: one note, or all waiting notes as one message |
| `e` or `Enter` | Edit the chosen note. A note changed after it was copied waits again. |
| `d` | Remove the chosen note, after a yes |
| `Esc` | Back to the patch |

![The list of notes: one entry for both waiting notes as one message, four notes marked copied or to copy, and the text that will be copied](evidence/review-notes/list.png)

Copying one note with `Ctrl-Y` or `y` never copies or marks any other note, so an urgent remark can go ahead of the batch. A copied note stays in the list until you remove it, and can be copied again.

```text
Review notes (2)

1. src/billing.rs, removed lines 9-13 (old numbering):
>  9 -     let mut total = 0;
> 10 -     for line in lines {
> 11 -         total += line.cents * line.quantity as u64;
> 12 -     }
> 13 -     total
Keep the overflow behaviour the loop had.

2. README.md, line 4:
> 4 + Tax is rounded to the nearest cent.
Say which rounding: half-up.
```

A note quotes its lines as the review showed them when you wrote it, at most the first twelve. If you press `r` and the excerpt no longer matches at its original location, the note loses its `•`, the list labels it **Historical**, and the preview and copied text say `Historical location: no match on the last read.` It keeps its quoted text and line numbers rather than moving to a new location. If a later read restores the match there, the historical label clears.

**Notes are copied, never sent.** A copy asks your terminal to put the text on your clipboard (the OSC 52 sequence), which travels through the terminal and so is meant to reach your own machine when Milo runs on another host. You paste it to the agent yourself. Milo does not type into a pane, press Return for you, or deliver to an agent: `--from`, the focused pane and a session's name do not prove who should receive a note, and typing into a terminal would join whatever is already written at its prompt. [What was checked for each harness](evidence/review-notes/README.md) says why none of them is sent to directly.

- A terminal that does not act on that sequence copies nothing and says nothing, and Milo cannot tell. Try one copy in yours before relying on it: the check made was that a Rex server receives the text, not what each terminal app then does with it. The list shows the text for you to select by hand, and nothing is lost, because a copy never removes a note.
- Notes live in the review and nowhere else. They are not written to the project, to Milo's state folder or to GitHub, and closing the review discards them. `q` asks first while one was never copied. A pane closed from outside cannot ask.
- A note holds up to 4,000 characters and a review up to 99 notes. A batch over 64 KiB is refused whole; copy its notes one by one.

### What Milo checks, and what it cannot

A patch is a claim. Milo cannot check who wrote a line, and `--from` is a label, not proof. What it does check is that the claim still fits the file: every hunk's lines, as the patch says it left them, must be in the file now, either where the patch says or in exactly one other place. A patch made one edit at a time can name a file several times; those edits are undone last to first, so a line the agent wrote and later rewrote shows once, from its first state to its last.

When a file does not fit, Milo shows the reason in place of the file and no diff at all. It never falls back to the project's uncommitted changes.

| Shown in place of the file | When |
| --- | --- |
| This file no longer holds the lines the patch left… | Someone changed or removed the patch's lines since, or the patch was not made from this file. |
| The patch's lines are in this file more than once… | The lines around an edit changed, and what is left of it matches several places. |
| The patch edits this file, but it is gone. / The patch removes this file, but it is here. | The file's existence contradicts the patch. |
| The patch names a path that is not a file inside the project. | An absolute path, one with `..`, one inside `.git`, or a name Git quoted. |
| This file is reached through a link… / This is a link… | Milo does not follow a link to show a patch. |
| The patch says this file is not text. / This file is not text. | A binary file, or one that is not UTF-8. |
| The patch for this file cannot be read. | A hunk is cut short or is not a unified diff. |
| Too large to show. / Placing this patch in the file would take too long. | A file over 2 MB, or a patch that matches almost everywhere. |

An empty patch, or text that names no file, opens nothing and says why. That is the right outcome when an agent has no record of its edits.

Where the lines next to an edit have changed since, Milo gives up the unchanged lines at the ends of a hunk one at a time and looks for the rest. At least one unchanged line must stay with the edit, and what is left must then be in the file exactly once. An added line whose neighbours have all changed is not looked for on its own: the same text somewhere else in the file would not be the patch's.

### Limits

- The review shows the files as they were when it opened or when you last pressed `r`. It does not follow later edits.
- A patch is at most 2 MB of text and names at most 200 files; a larger one is refused whole. Renames are shown under the new name, without the old one. A hunk with more lines than its header counts makes its file unreadable, which a hand-written patch can run into.
- An agent can hand over a patch that leaves out some of its edits, or includes someone else's. Milo shows what it was given.
- Edits an agent makes through a shell command, a formatter or a code generator are in the patch only if the agent or its harness recorded them.

### Where the patch comes from

Nothing is installed or configured for this, and no agent settings are changed. The [agent skill](../skills/milo/SKILL.md#show-the-user-your-own-edits) tells an agent how to produce the patch and when to say it cannot. These were checked on 22 November 2026 in throwaway repositories with uncommitted work by a person in the same file:

| Harness | Source of the patch | What it covers |
| --- | --- | --- |
| OMP 19.0.1 | The harness's own record of which lines each agent wrote: `commit.draft("self")`, then `diff()`. Nothing is committed. | Edits made with its edit and write tools, per agent and subagent. A person's lines and another agent's lines in the same file were left out. Files written by a shell command are listed for review and are not in the patch. |
| Claude Code 2.1.311 | The agent follows the skill: it copies a file aside before each edit and appends `diff -u` after it. | Edits the agent recorded. It depends on the agent following the instructions from its first edit. |
| Codex CLI 0.171.0 | The same instructions. | The same. In its default sandbox Codex cannot reach Rex, so `--float` fails with `Rex did not open the review.` and the agent gives you the command to run. |

Claude Code and Codex can also run a program after each edit, which could record edits without relying on the agent. Milo does not install or ship such a program: it would change your agent's configuration, and what those programs receive for an edit differs by harness and version.

## Editing files

The reader only reads until you ask it to edit. Press `e`, or open the file with `milo view FILE --edit`, and the file's text becomes a draft with a cursor. It works the same in the reader Outline opens in its own pane, in the floating reader in Rex and in `milo view`. The last row lists the main keys, `Ctrl-G` opens help, and [keys and marks](keys.md#editing-in-the-reader) has the whole list.

The draft is yours alone until you save: the file on disk is not touched by typing, pasting, undoing or formatting. While you edit, the reader shows the draft with its code colours and no change marks. When you stop, it shows the file again at the same lines, with a fresh diff, and Outline still has the file selected.

If another program edits the file before you save, choose `c` at **Changed on disk** to compare the disk version (`−`) with your unsaved draft (`+`). Comparing does not write or merge anything. Press `Esc` to return to the choice, then `Esc` again to continue editing. [See the save conflict and comparison.](img/pane-compare-comparison.webp)

The editor is for small changes. It has one cursor and no selection or search, and it edits a file that exists: it does not make a new one. The cursor moves one character at a time, so an accent written as a separate mark takes a key press of its own.

### What can be edited

A working file can be edited when it is a regular file, is reached without passing through a link, holds UTF-8 text with no NUL bytes, is no larger than 2 MiB and can be written by you. A byte-order mark is allowed. Anything else stays read-only. The last row then never has `e edit`, and `e` or help says why. A narrow pane can also lack room for `e edit` on a file that can be edited; `e` works all the same.

| It says | Because |
| --- | --- |
| `this is a commit` | The reader shows the file as of a commit, from History or `--commit` |
| `this is a link` | The file is a link; the reader shows where it points |
| `reached through a link` | A folder on the way to the file is a link |
| `the project moved` | The project's folder was renamed or replaced after the reader opened |
| `outside the project` | The path leads out of the project |
| `the file is gone` | The file was removed; the reader may still show its removed lines |
| `not a regular file` | It is a folder, a device or a pipe |
| `not text` | It holds NUL bytes or is not UTF-8, which a save could not keep, or Git treats it as binary |
| `shown as a picture` | The reader is showing it as a picture |
| `it cannot be shown` | The reader shows a note in its place, such as `Too large to show.` |
| `too large` | It is larger than 2 MiB, though the reader can show its changes |
| `no write permission` | You may read it but not write it |
| `it cannot be read` | The file or a folder on the way could not be opened |

A draft cannot grow past 2 MiB either: a key or paste that would take it there is refused.

### Saving

`Ctrl-S` writes the draft into the file that was read. Milo does not put a new file in its place, so the file keeps its permissions, owner, other names and attributes. The bytes you did not edit stay the same: a byte-order mark is kept, every line keeps its own ending when a file mixes `LF` and `CRLF`, and a file with no final line break is not given one. A new line takes the ending most of the file uses.

Before it writes, milo opens the file again and reads it. Nothing is overwritten unexpectedly:

- If the file no longer holds what your edit started from, or another file has been put in its place, nothing is written. **Changed on disk** lets you compare, explicitly overwrite, or return to editing. If the file changes again before you confirm, Milo asks again.
- If the file is gone, it is not made again.
- If the file has become a link, or a folder on the way has become a link or moved, the save is refused. Milo never writes through a link.
- If you no longer have permission to write, the save is refused.

In each case the draft stays open, and the last row says what happened. If the write itself fails part of the way, milo puts the old contents back where it can and says whether it could.

A save writes in place, not through a temporary file; that is what keeps the file's links and attributes. A crash or power loss in the middle of a save can therefore leave a partly written file.

### Leaving unsaved changes

`Esc`, `Ctrl-Q` and `Ctrl-C` stop editing. With unsaved changes they ask `Unsaved edits: s save · d discard · Esc back` first. `q` is a letter while you edit. If the terminal has stopped taking output, `Ctrl-C` ends the reader at once, as it always has; the draft is then kept as described next.

Closing a [tab](#tabs-in-the-floating-reader) that is being edited asks the same question, and the tab closes once you save or discard. `Ctrl-C` in a tab that is only being read would end the whole reader, so while another tab has unsaved changes it shows that tab and asks there instead. [See the question on closing a tab.](img/reader-tabs-close.webp)

A reader can also be ended from outside: its terminal is closed, the process is asked to stop, or Rex closes its pane. If it has unsaved changes, milo writes the draft to the `drafts` folder of its state folder (`~/.local/state/milo`, or `milo` under an absolute `$XDG_STATE_HOME`), readable only by you, and prints one line about it once the terminal is yours again: one draft and one line for each tab that had unsaved changes. The project is not written to. If milo has no state folder, because neither that variable nor `HOME` names one, the line says the edits were lost.

The next time you edit that file, the pane asks `Kept draft found: r restore · d delete · Esc later`. Restoring puts the kept text in place of the file's as one change, so `Ctrl-Z` shows the file as it is now. The kept copy is removed when you delete it or save the restored text, not before. If you defer or undo the restore and then the reader is closed from outside with new edits, both drafts are kept. After saving or deleting the offered draft, stop and start editing to see the next one. A process that is killed outright, or a machine that loses power, keeps nothing.

A kept draft remembers which text of the file it was written over. If the file holds something else by the time you restore it, because you, an agent or Git changed it meanwhile, the pane says `Draft restored over a changed file`, and the first `Ctrl-S` asks **Changed on disk** instead of writing, so you can compare the draft with what the file holds now before choosing. A draft kept by an earlier release of milo does not say what it was written over, so its first save asks too. [See the notice and the question, beside the save an earlier release made.](img/reader-draft-comparison.webp)

In Rex, a file from another project is never a tab: when the pane has followed the shell to another project, or its reader is gone, the next file opens a new floating reader in place of the old one. While the old one has unsaved changes in any tab, the pane says `The open reader has unsaved edits.` and leaves it alone.

## Formatting

While editing, `Ctrl-F` gives the draft to a formatter and puts its answer in place of the draft as one change. The file is not touched: look the result over, press `Ctrl-Z` to take it back, or discard it with the draft. Only `Ctrl-S` writes it. Keys pressed after `Ctrl-F` wait for the formatter and act on what it answered. If the formatter fails, the draft is left exactly as it was and the last row shows the first line of what the formatter said.

Milo runs a formatter you have installed. It does not install one, download one or run one through a package runner. For each kind of file, the first of these found is used:

| Files | Formatter | Run as |
| --- | --- | --- |
| `.rs` | rustfmt | `rustfmt --edition E --emit stdout` |
| `.go` | gofmt | `gofmt` |
| `.py`, `.pyi` | ruff, then black | `ruff format --no-cache --stdin-filename ./NAME -`<br>`black --quiet --stdin-filename ./NAME -` |
| `.js`, `.mjs`, `.cjs`, `.jsx`, `.ts`, `.mts`, `.cts`, `.tsx`, `.json`, `.jsonc`, `.css` | prettier, then biome, then deno | `prettier --stdin-filepath ./NAME`<br>`biome format --stdin-file-path ./NAME`<br>`deno fmt --ext EXT -` |
| `.scss`, `.less`, `.html`, `.md`, `.yaml`, `.yml` | prettier, then deno | As above |
| `.vue` | prettier | As above |
| `.toml` | taplo | `taplo format --stdin-filepath ./NAME -` |
| `.c`, `.h`, `.cc`, `.cpp`, `.cxx`, `.hpp`, `.hh` | clang-format | `clang-format --assume-filename=NAME` |
| `.sh`, `.bash` | shfmt | `shfmt --filename ./NAME` |
| `.lua` | stylua | `stylua --stdin-filepath ./NAME -` |
| `.swift` | swift-format | `swift-format format --assume-filename ./NAME` |
| `.tf`, `.tfvars` | terraform | `terraform fmt -no-color -` |

`NAME` is the file's name and `EXT` its extension. For Rust, `E` is the edition in the nearest `Cargo.toml` at or above the file within the project, or 2021; the option is left out when a `rustfmt.toml` there sets an edition. Other kinds of file, including some the reader colours such as Kotlin, Ruby, Java, C#, PHP and SQL, have no formatter: `Ctrl-F` says `No formatter for this kind of file.` and the last row does not offer it.

How a formatter is run:

- **Only when you press `Ctrl-F`.** Opening, reading and editing a file never start one. Help looks for the program so that it can name it, and does not run it.
- **By name, from where you installed it.** The program is looked for in the folders of `PATH` that are written in full. A folder written relative to where milo runs, such as `.` or `node_modules/.bin`, is skipped, so a project cannot supply the program. The formatter's own `PATH` has those folders taken out too, so a launcher that starts `node` cannot find one in the project. If none is installed, the last row says which to install, for example `Not installed: ruff or black.`
- **On the draft, not the file.** The draft goes in on standard input and the formatted text comes back on standard output. The formatter is not asked to write anything.
- **In the file's folder, with the file's name.** That is how a formatter finds the project's settings, such as `rustfmt.toml`, `pyproject.toml` or `.prettierrc`. Those settings belong to the project, and some formatters load code named in them: Prettier loads plugins and JavaScript settings files. Format files only in a project you trust, as you would in an editor.
- **For at most ten seconds.** After that the formatter and the programs it started are stopped. A formatter that leaves a helper running with its output still open is waited for just as long, and its answer is not used. An answer that is empty, is not UTF-8 text or is larger than 2 MiB is refused.
- **Without downloads.** Milo installs nothing. A `rustfmt` installed by rustup is told not to fetch the toolchain a project's `rust-toolchain.toml` names: if that toolchain is missing, the last row says so.
- **Keeping the file's line endings.** If the file uses `CRLF` and the formatter answers with `LF`, the draft gets `CRLF` back. A byte-order mark is not given to the formatter and is kept.

The pane shows `Formatting with NAME…` and does not redraw until the formatter is done.

## Reading pictures, video and Markdown

Open a working file from Outline with `Enter` or a double-click. The preview is the file's Reader tab, not a browser, dev server or external player. `milo view FILE` uses the same path. History, `--commit` and handed-over patches still show the source/diff or a binary-file note; they never substitute today's file for the requested revision.

| Working file | macOS | Linux | Native Windows |
| --- | --- | --- | --- |
| PNG | Kitty bitmap where available; terminal cells otherwise | Kitty bitmap only; PNG must fit the 1,600-pixel side limit without resizing | Kitty bitmap for PNGs within the size limit; terminal cells otherwise |
| JPEG | Same as PNG, using the system image decoder | No conversion | Terminal cells using Windows Imaging Component |
| Static WebP | Same as PNG | No conversion | Not supported |
| MP4 | FFmpeg and FFprobe 8.0+ with `fd:` and `scale=…:reset_sar=1`, installed together in `/opt/homebrew/bin` or `/usr/local/bin` | Same tool capabilities, installed together in `/usr/bin` | No playback |
| `.md`, `.markdown` | Rendered terminal text; `m` for source or diff, `e` to edit | Same | Same; no external Rex Markdown preview |

Milo asks recognized graphics terminals whether they support Kitty images. It sends a bitmap only after a positive reply. For an unrecognized terminal that supports the protocol, try `MILO_GRAPHICS=kitty milo view FILE`; `MILO_GRAPHICS=off` disables the query. Neither setting enables passthrough in a detected tmux or screen session. With a decoded image but fewer than 256 colours, Milo uses monochrome cells instead. A shell name or a `TERM` value alone is not proof that an emulator displayed an image.

**Pictures.** The image keeps its proportions and fits between the filename and the key hints. Input is limited to 64 MiB. The macOS decoder checks the format and dimensions, caps source images at 40 million pixels and 16,384 pixels per side, and has a five-second deadline. The Kitty bitmap is at most 1,600 pixels per side and 16 MiB; the cell raster is at most 512 pixels per side. Text named like a picture can still be read as text. Active documents such as SVG and PDF aren't rasterized.

Single-image GIF, BMP without linked profiles, and single-page TIFF without nested image directories are also recognized on macOS and Windows. Windows displays these as terminal cells. Animated GIF/WebP, multi-page TIFF, HEIC/HEIF, PSD, ICO/ICNS, SVG and PDF aren't passed to a general-purpose converter.

**Video.** Opens paused. `Space` plays or pauses; `←` / `→` seek five seconds in either direction. Leaving the tab or opening help pauses playback. The Reader never opens an audio device. It streams scaled frames (up to 320 × 240 at 12 fps) as colored terminal cells. Only standalone MP4 with a local H.264, HEVC or MPEG-4 Part 2 video track is accepted, up to 128 MiB and one hour. The track header must fit 8,192 pixels per side; decoding is limited to 9.5 million pixels per frame. External tracks aren't followed. Milo looks for an already-installed decoder, never installs one, and gives a reason when it can't play a file.

Leaving an image or movie tab releases its prepared pixels and private movie snapshot. Returning loads the selected working file again. An unchanged movie remembers its paused position; a replaced movie starts from the beginning.

Media file reads run in the background. A canceled read still waiting on the filesystem keeps one of two slots until it returns; the Reader can still switch tabs or close. On macOS, a cloud placeholder must already be downloaded to open as media. Closing the Reader doesn't wait for cloud storage or start a download.

Limits on bytes, pixels and output apply before or during decoding. The macOS helper watchdog also stops a decoder observed above 384 MiB resident memory; this is sampled, not a hard ceiling on instantaneous process memory.

**Markdown.** Headings, paragraphs, lists, quotes, emphasis and code render in the pane's own text styles. Links show text; embedded images show their labels, not fetched pixels. No HTML, scripts, URLs or file references are executed or loaded. `m` switches back and forth without losing the source diff. `e` opens the ordinary source editor; only an explicit save writes. Large previews stop at a labeled limit (512 KiB of text, 20,000 source lines or 32,000 wrapped rows); the source Reader keeps its own limits.

When another program saves or replaces the working file, the preview refreshes in place. An exclamation mark (`!`) identifies new or edited blocks for three seconds. These marks compare the last two previews, not the file against Git. If text moves above you, Milo keeps the passage you're reading in view when it can. Press `G` to follow the end instead. Scrolling (including the wheel), switching to source, or entering the editor stops following. `End` jumps to the bottom without following. A save on disk never replaces an open draft.

Press `s` in rendered Markdown to open **Jump to section**. Choose a heading with the arrows and press `Enter` to jump there and stop following the end. Press `Esc` to close the list without jumping.

### Representative open times

Median of five release-build starts on an Apple M5 Pro, macOS 27.2.1, FFmpeg 9.0.2. Measured from spawning Milo to the first complete content frame on a 160 × 50 cell terminal. RSS is Milo's resident memory at that frame, not peak memory or the decoder's RSS. Release builds, terminal sizes and decoder builds affect these numbers.

| Fixture | Input bytes | First frame (ms) | Milo RSS (KiB) |
| --- | ---: | ---: | ---: |
| 1920 × 1080 PNG | 215,387 | 142.0 | 9,056 |
| 1920 × 1080 JPEG | 75,347 | 143.7 | 9,056 |
| 1920 × 1080 WebP | 46,604 | 140.3 | 8,992 |
| 1920 × 1080 H.264 MP4, 8 seconds | 5,557,338 | 141.2 | 7,920 |
| Markdown, 2,048 list items | 114,703 | 24.1 | 8,976 |

Reproduce with `python3 tests/rich_reader_bench.py target/release/milo`. Fixture generation uses local `ffmpeg` and `cwebp`; the reader doesn't need `cwebp`.
