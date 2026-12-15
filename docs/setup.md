# Set up milo

![Milo’s layout picker with the project sidebar selected beside its split preview](img/setup.png)

## Install

Use the [v0.2.2 release](https://github.com/mcc0x/milo/releases/tag/v0.2.2) for the files below. Download from that release and compare each downloaded file’s SHA-256 with its entry in [SHA256SUMS](https://github.com/mcc0x/milo/releases/download/v0.2.2/SHA256SUMS) before running the installer. These checks detect a mismatched download; they don’t replace getting the files from the official release.

### macOS

On Apple Silicon with macOS 13 or later, install from the Homebrew tap:

```sh
brew install mcc0x/milo/milo
```

Or download [install.sh](https://github.com/mcc0x/milo/releases/download/v0.2.2/install.sh), check its hash and run it:

```sh
shasum -a 256 install.sh
sh install.sh
```

The shell installer downloads and checks the binary before placing it in `~/.local/bin` by default. Upgrade with `brew upgrade mcc0x/milo/milo` or rerun the shell installer from the newer release. If you installed the Rex integration, run `milo setup --repair` after upgrading. If you installed the macOS menu app, run `milo menubar install` again.

#### When Homebrew and Milo disagree

```sh
command -v milo
milo --version
brew list --versions mcc0x/milo/milo
```

`brew update` refreshes Homebrew and its formulae; it does not install or upgrade Milo. If `brew list --versions` shows no installed version, use `brew install mcc0x/milo/milo` to switch to Homebrew. If it lists an older version, use `brew upgrade mcc0x/milo/milo`. If Brew asks you to trust the formula, review the tap and trust just that formula with `brew trust --formula mcc0x/milo/milo`, then retry.

If Brew lists the expected version but the shell still finds a script- or source-installed copy first (often in `~/.local/bin`), either keep updating that copy with its installer or switch to Homebrew. Before switching, back up the old executable and any installer receipt. Once the Homebrew copy works, move the old executable out of PATH or reorder your PATH. Open a new shell and repeat the three checks above; `brew update` never replaces an unmanaged binary.

### Linux

On x86-64 or ARM64 Linux, save [install-linux.sh](https://github.com/mcc0x/milo/releases/download/v0.2.2/install-linux.sh) and the executable for your machine in the same directory: [milo-x86_64-unknown-linux-musl](https://github.com/mcc0x/milo/releases/download/v0.2.2/milo-x86_64-unknown-linux-musl) for x86-64 or [milo-aarch64-unknown-linux-musl](https://github.com/mcc0x/milo/releases/download/v0.2.2/milo-aarch64-unknown-linux-musl) for ARM64. Check both hashes, then run the script there:

```sh
sha256sum install-linux.sh milo-$(uname -m)-unknown-linux-musl
sh install-linux.sh
```

The installer verifies the adjacent binary before placing it in `~/.local/bin` by default. To upgrade, repeat the steps with both files from the newer release. If `milo` isn’t on your PATH, run `~/.local/bin/milo`.

Both executables are static: they need no particular C library or version, so they run on older glibc distributions and on musl ones such as Alpine. `install-linux.sh` picks the one for your machine and upgrades an existing install in place, including one of the earlier glibc build. The release is qualified for standalone use on x86-64 and ARM64, not WSL. It does not qualify Linux-hosted Rex.

Milo also runs programs it doesn’t ship. History, change marks and branch review need Git 2.31 or later. OpenCode and OMP usage need SQLite 3.37 or later at `/usr/bin/sqlite3`. Alerts and account usage need `/usr/bin/curl`, and video in the Reader needs `ffprobe` and `ffmpeg` in `/usr/bin`. Ubuntu 22.04, Debian 12, Fedora, Arch, openSUSE Leap 15.6, Alpine 3.16 and their later releases package new enough versions. Ubuntu 20.04 and Debian 11 ship an older Git, and RHEL 8 and 9 and their rebuilds an older SQLite. NixOS keeps none of them at those paths. `milo doctor` names the Git, SQLite and curl it finds and says what a missing or older one turns off.

### Windows

On native Windows x64, save [install-windows.ps1](https://github.com/mcc0x/milo/releases/download/v0.2.2/install-windows.ps1) and [milo-x86_64-pc-windows-msvc.exe](https://github.com/mcc0x/milo/releases/download/v0.2.2/milo-x86_64-pc-windows-msvc.exe) in the same folder. In PowerShell, open that folder, check both hashes, then run the verified script:

```powershell
Get-FileHash -Algorithm SHA256 -Path .\install-windows.ps1, .\milo-x86_64-pc-windows-msvc.exe
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\install-windows.ps1
```

The policy option applies only to that PowerShell process. The executable is unsigned, so Windows may warn about an unknown publisher. The installer checks the adjacent executable, installs to `%LOCALAPPDATA%\Programs\Milo` by default and adds that directory to your user PATH. Open a new terminal and run `milo`. The Windows build runs standalone without Rex integration. Windows 11 with Windows Terminal was tested; WSL is not a native Windows install. To upgrade, close Milo and repeat the steps with both files from the newer release. To remove it, close Milo and run the installed `uninstall-milo.ps1` beside `milo.exe` the same way.

### Install paths and removal

The prebuilt installers don’t need Cargo, a compiler or administrator access. Set `MILO_BIN_DIR` before running an installer to choose a different directory (use a full path on Windows). For Homebrew use `brew uninstall mcc0x/milo/milo`. On macOS and Linux, run the shell installer with `--uninstall` and the same `MILO_BIN_DIR` if you set it. The scripts check their receipt before removing the binary and leave preferences in place. Older installs may not have a receipt; verify the binary before removing it manually.

### Build from source

Install Git and Rust 1.91 or later. On macOS and Linux, run:

```sh
git clone https://github.com/mcc0x/milo.git
cd milo
sh install.sh
```

On macOS and Linux, the source installer builds the checkout containing the script, even when launched from another directory. A standalone or piped copy clones Milo from GitHub into a private temporary directory instead. It honours `MILO_BIN_DIR` and defaults to `~/.local/bin`. On native Windows, use `cargo build --release --locked` in the checkout and run `target\release\milo.exe` instead of using the shell script.

## Without Rex

From the directory you want to browse, run `milo outline`, `milo history` or `milo usage`. Use `milo view FILE --edit` for a working text file. Or run `milo`, choose a pane with the arrow keys and `Enter`, and return to the picker with `q` after closing the reader. Standalone Home does not record a welcome choice or install anything.

Choose **Terminal settings** for local preferences; you do not need to arrange a layout to save them. To use the browser editor without launching anything externally, run `milo web --no-open` and open its private link yourself. Install Git if you want Git history and change marks; Outline can browse ordinary folders without it. See the [command and feature matrix](../README.md#what-works-in-each-terminal).

[Branch review and exact comparison](panes.md#reviewing-a-branch) also run without Rex.

## Anonymous usage counts

Counts are on by default in the v0.2.2 release binaries, including Homebrew. Ordinary source builds have no reporting endpoint. The first eligible interactive launch records only that Milo has opened on this installation and sends nothing. A later launch can report. To opt out before opening Milo, use `export MILO_TELEMETRY=0` in a macOS or Linux shell or `$env:MILO_TELEMETRY = '0'` in PowerShell before launching it from that shell. This overrides a saved On preference for that process. To save a choice for all your projects, run `milo web` and open **Integrations → Anonymous usage counts**. Neither a worktree preference nor a settings import can change this choice.

An active installation is a user-level Milo installation that opens an eligible interactive pane. Standalone pane launches count; in Rex only opening Home or terminal Settings counts, so automatically started sidebars don't. Milo can report once per UTC day; the report contains the date and two yes/no values: first reporting install, and first active day this calendar month. It contains no identifier, version, OS, repository, account, prompt or agent usage. CI, background helpers and noninteractive commands don't report. Leaving a pane open overnight doesn't count another day. The receiver keeps daily new and active totals and calendar-month active totals. Monthly active is **not** the sum of daily active.

Milo remembers the last day it attempted locally and marks it *before* sending. Offline launches, crashes and lost requests can undercount; Milo doesn't queue missed days or retry an uncertain delivery. If the clock goes back, or a launch had its clock set far into the future, counting waits for a day later than the saved day. Turning counts off stops new attempts without forgetting an earlier one; a request already started cannot be recalled. Replacing the binary does not start a new install if you keep your Milo state. Deleting that state can count the install again; copying it to another account can undercount. Cumulative new installs are not the number still installed.

The receiving application stores aggregate counters, not individual requests. Like other HTTPS connections, a report exposes network metadata to infrastructure along its route. Reports go to `counts.usemilo.net`. Cloudflare ends the HTTPS connection there and passes the request to a server at Hetzner in Germany. The proxy on that server keeps an access log with the source IP address as Cloudflare forwarded it, the host, path, status and user agent, but not the report itself. That log is rotated by size, not by age, so it has no fixed retention period, and a traffic summary made from it stores anonymized addresses only. None of this is used to calculate counts. Releases v0.1.9 to v0.2.0 were built to report to an earlier receiver on Railway, whose public edge logged source IP and request time. That receiver is retired: those releases still attempt their daily report to its old address, but no Milo service receives it and nothing is counted. See the [operator's pre-deployment privacy checks](../hosted/counts/README.md) for the distinction between application data and hosting logs.

## In Rex

In a Rex shell run `milo setup`. Pick **Just the tree**, **Project sidebar**, **Phone**, or start from the tab you already arranged. Adjust the individual panes and appearance if needed. Trying the layout does not change your saved default; undo the trial before saving if it isn't what you want.

**Phone** puts Outline alone below the shell, across the whole width, in 40% of the tab's height. A rail beside the shell suits a desktop window but leaves a phone's shell or Outline only a few columns. To build it yourself, set **Rail side** to **Below** in Setup's **Customize panes** or in Settings; the rail's size is then a share of the tab's height (Short 30%, Medium 40%, Tall 50%), and its panes stack top to bottom as they do beside the shell. Milo uses the layout only where you saved it, as a worktree override or the global default: it never switches layouts because of the device you are looking from, and a Mac and a phone looking at the same session see the same tab. An older Milo cannot read a saved layout below the shell and says so. It refuses each saved layout that holds one, the global default and every worktree override alike, so before going back to an older Milo, save a layout beside the shell in each of them, or remove the worktree overrides that use one.

In Home, the welcome guide and Settings, moving the pointer over a clickable control underlines it without changing your keyboard selection. **Click once** to open a menu, switch sections or change a value. Click **Save** and choose a scope to keep your changes. Terminals without mouse-motion reporting still support the arrow keys and Enter.

In narrow Settings panes, rows use shorter labels. When there's room, the full name and value of the selected setting appear below the list.

**Unsaved changes** stays visible while you edit. If you leave Settings from Home or `milo setup`, choose **Save**, **Discard**, or **Keep editing**. Save asks for a scope for each changed group: layout, then appearance and workflow together. Claude Code choices apply to the active profile and do not need a scope. Each confirmed save takes effect as you go, so going back does not undo changes you have already saved. Leaving also undoes any layout trial you haven't kept by saving it.

Save for **this worktree** to keep a project-specific setup, or save a **global default** for projects without an override. Worktrees of the same repository can have different choices. Preferences live on the machine running Milo, outside the repository. A project cannot install actions or supply a command for Milo to execute.

If the saved layout changes while Settings is open, Milo keeps the newer layout instead of overwriting it. Reopen Settings to edit that layout.

Saving appearance or workflow preferences changes only the settings you edited. A worktree still inherits global values for any settings it does not override, and saving global defaults does not copy worktree overrides.

If a worktree's preferences file is unreadable or invalid, panes keep using global preferences. If the global file is broken, panes use built-in defaults. Milo leaves the files alone and shows a notice; run `milo doctor` to find the file and the error, then correct it and reopen the panes.

Usage starts as a two-row strip in the shared sidebar. Drag a divider in an installed Milo sidebar and Milo remembers the proportions for that Git worktree automatically. To save a layout explicitly or make it the global default, use **Milo: Remember This Layout…**. Milo stores pane roles and proportions, not processes or live pane IDs. Mixed rails containing another app are left alone.

![A Rex tab with Outline, History and the compact Usage readout in one rail beside the shell](img/tab.png)

Turn on **Arrange new shell tabs** to apply the layout to new shell tabs, including the first tab of a new session. Save this switch globally; changing it alone does not replace either the global or worktree layout. If Usage is sized in rows, Milo waits for a Rex client to measure the tab, so a background tab may arrange when you first show it. Tabs opened to run a command and tabs with their own layout are left alone. Turn it off and save globally to stop arranging new tabs. The panes also work on their own outside Rex.

Use the appearance choices to preview icons, choose text change marks, turn animated activity marks off, and turn off [file names as links](panes.md#file-names-as-links-in-rex) in Rex. Usage shows Codex, Claude Code and OpenCode only while each has a figure to show; choose **Always show** or **Hide** for a tool to [decide that yourself](usage.md#which-tools-appear). Use the workflow choices to pin Outline and History to the starting project or follow the shell they were opened beside. Milo does not change Rex's font, theme, shortcuts or notification settings.

**After Rex restarts, a sidebar can come back as shells instead of Milo.** The dividers and pane labels survive, but without the resume rule below the running programs do not. That was so on Rex preview.23 (server API 19) and is still so on Rex 1.0.2-preview.1 (server API 37). To restore the sidebar, focus its tab’s working shell and run **Milo: Arrange This Tab** in the Rex app (searching the command palette for “sidebar”, “restore” or “rebuild” finds it). Milo checks what’s running before it offers to rebuild. New shell tabs are arranged as before.

**Optional: let Rex start Milo's panes again after a restart.** Each Outline, History and Usage pane in a sidebar tells Rex how to start it again, through Rex's [Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume.md). Rex keeps that report but acts on it only if your own [resume rule](https://www.superlogical.com/rex/docs/customize/resume-rules) trusts it. Milo never writes this rule and does not turn it on. To use it, add the rule below to your Rex `init.lua` ([file location](https://www.superlogical.com/rex/docs/customize/config#file-location)) and replace the path with the launcher you keep installed: `/opt/homebrew/opt/milo/bin/milo` for Homebrew on Apple Silicon (`$(brew --prefix)/opt/milo/bin/milo` elsewhere), or the full path of `~/.local/bin/milo` for the shell installer. Milo saves the same stable launcher in its own Rex files and starts the panes with it. Never use a versioned `Cellar` path: after an upgrade it no longer names the program that runs.

```lua
rex.set("resume.trust.milo", {
  command = { "/opt/homebrew/opt/milo/bin/milo", { "outline", "history", "usage" }, "--shell", rex.match.name },
})
```

Run `rex config reload`, then `milo doctor` in the sidebar's tab: **After a Rex restart** says whether Rex will start these panes again. The panes report when they start, so a sidebar opened before you updated Milo reports after its next rebuild. When the server restarts, the sidebar's panes run Milo again in their folders at the saved width. Doctor then reports the live sidebar, **Milo: Arrange This Tab** leaves it as it is, and a divider you drag is remembered for that worktree as usual. Rex starts the panes through the launcher path, so after you upgrade Milo, run `milo setup --repair` while Rex is running, and the next restart starts the new version. Until then, a restarted pane that still runs a replaced version is reported as not verified, and Milo closes nothing. To turn it off, delete the rule and restart the Rex server: the sidebar comes back as shells and Arrange works as described above. Rex drops a pane's report a few seconds after the pane quits, so a pane you closed is not started again.

This was checked with Rex Server 1.0.1 on Linux, in a disposable server; Rex for Mac runs the same server. Rex decides whether a program resumes, so a rule that doesn't match the launcher, an older server, or a missing launcher leaves shells, and Doctor names Rex's reason. The rule covers only Outline, History and Usage panes started beside a shell; the same command typed into a shell does not report. Homebrew's launcher is recognised on macOS 12.3 or later and on Linux with a standard `/usr/bin/readlink` and `/bin/test`; elsewhere Doctor cannot verify the panes. It restarts programs after the Rex server restarts; Rex describes restoring after a reboot too, which has not been checked with Milo. It does not bring back other programs or their state. An earlier version of this guide suggested a rule with `detect = true`, which also restarts one of these commands that you ran by hand; replace it with the rule above. [#162](https://github.com/mcc0x/milo/issues/162) and [#279](https://github.com/mcc0x/milo/issues/279) track this feature.

**Text zoom is separate from split size.** On Rex preview.21 (server API 18), Milo can read a terminal's cell dimensions, but creating or resizing a terminal does not set the font the Mac app renders. The app exposes relative font actions and an app-wide [starting font size](https://www.superlogical.com/rex/docs/reference/mac-settings.md#setting-typography-font-size), not an absolute per-pane zoom setting. Milo therefore remembers divider positions, not text zoom, for Outline, History and Usage.

Inside Rex, run `milo` for Home or `milo setup` to go directly to Settings. Both share the same first-run guide. To skip it in an install script, run `milo setup --skip-onboarding`; it records the skip and exits without requiring a terminal or installing integrations. `milo outline` and the other direct pane commands never show the guide. Terminal panes work without Rex; split geometry and shell-following require Rex.

### Rex shared and login servers on Linux

Run `milo setup` and `milo doctor` in the Rex terminal where you will use Milo. On a [shared server](https://www.superlogical.com/rex/docs/linux/shared-server.md), all those terminals run as the server’s `rex` account. Milo’s settings, saved layouts, Reader state and SSH connection state belong to that account. Anyone with access to the shared server can use or change them. Doctor warns when it recognizes the packaged shared socket. A server with a custom address can still share one account.

Use a [login server](https://www.superlogical.com/rex/docs/linux/login-server.md) when people need their own settings and files. Each session runs under the selected Unix account, and Milo uses that account’s configuration and state directories. The Unix defaults are `~/.config/milo` and `~/.local/state/milo`, with absolute `XDG_CONFIG_HOME` and `XDG_STATE_HOME` overrides.

| Check with Rex 1.0.1 (API 31) on Ubuntu 26.04 | Shared server | Login server |
| --- | --- | --- |
| `milo doctor` and `milo setup` | Two users saw the same server and global layout. Either user could replace that layout. The users’ own home directories were separate from the service account’s. | Each user saw their own server and saved a different global layout. Neither user’s save changed the other’s. |
| **Arrange This Tab** and the floating Reader | Both users arranged a sidebar and opened, edited and saved a file in a floating Reader. | Both users did the same in their own sessions. |
| `milo ssh` | Outline and History followed a disposable SSH account and returned on logout for both users. | Both users followed the same SSH fixture and returned to their own worktrees. |

The check used two Linux users per mode, direct service commands in disposable containers, Rex’s CLI, and a fixture client that measured the panes. The login test used the broker with PAM disabled and local peer IDs. Systemd-logind, network access to the broker, and desktop Rex clients were outside this check. See the [server-mode and FreeBSD test record](evidence/rex-server-modes.md).


## Tab titles and session names

Milo leaves tab and session names alone unless you ask. It builds a name from folder names and the name of an agent's process. It never reads what a terminal shows, a terminal's title or a program's status text, so nothing you type to an agent ends up in a name.

Turn on **Title Rex tabs** under **Workflow** in terminal Settings or **Integrations → Rex automation** in the browser to name tabs that nobody has named. A tab is titled after the Git project its shell is in: `project` in the repository's own folder and `project/worktree` in a linked worktree. While Claude Code, Codex or oh-my-pi runs in one of the tab's shells, the title ends with ` · claude`, ` · codex` or ` · omp`. A tab outside a Git project keeps the label Rex gave it. The setting is off by default. Save it globally, or for one worktree to title tabs only there or everywhere but there.

Milo titles a tab only while its label is Rex's own, such as `Window 89abcdef`, or the title Milo set last. Rename a tab yourself, in the app or with `rex window rename`, and Milo stops titling it. Clear the name to hand the tab back. Milo remembers the titles it set by Rex window ID in its state folder, so a name you chose is still respected after Rex or Milo's listener restarts.

New tabs use the current title setting. For an open tab with file-backed preferences, the listener picks up an edit on the next shell or tab-layout event, without polling. Otherwise the title is reconsidered when the directory or foreground agent changes. Turning titles off returns the tab to Rex's label. Agents are recognised by their program name: one started under another name, such as `node`, is not shown.

The listener starts Milo to ask about a directory once, and with titles on once more for each agent that runs there. After that it asks again when your global preferences or that worktree's own have changed, or when a folder outside any project has gained a repository. So with titles off, other tabs in a directory and later visits to it normally start no further process. Milo is asked every time about a directory it cannot vouch for: one outside a project with a folder above it that other users can write to, such as `/tmp`, one reached through a link, or one where Git could not run.

**Milo: Name Session from This Project** renames the session you run it in after the project of its shell: `project`, or `project/worktree` in a linked worktree, without the agent. It is the only way Milo names a session, and it happens only when you run the action: from the command palette, with a key you bound to it, or with `rex do milo_name_session`. It creates no session and switches to none. Outside a Git project it changes nothing and says so. Milo does not remember the name or keep it up to date, so rename the session again whenever you like. The action does not depend on **Title Rex tabs**.

Both need the installed Rex integration. After upgrading Milo, run `milo setup --repair` so Rex loads the current actions and listener.

## Start an agent task

`milo task new` starts a coding agent on a task from a shell in your project. It adds a Git worktree for the task, or uses one the project already has, and opens the agent in a new Rex session named after it, `project/worktree`. The session starts in the background: your pane keeps the focus, and no app is asked to show the new session. Visit it whenever you like. It shows the agent's own full screen, so you can read along, answer its questions and type a follow-up.

```sh
milo task new --branch perf/reader-scroll --base origin/main --agent claude --prompt "Speed up scrolling in large files"
milo task new --worktree ../milo-worktrees/perf-reader-scroll --agent codex
```

On success it prints two lines for a script to read, the worktree's folder and the session's ID:

```
worktree /Users/you/dev/milo-worktrees/perf-reader-scroll
session session:01a212ce-82f4-7ed0-bdb4-88aa2edd12fa
```

**Where the agent works.** Name one of two things, and Milo uses exactly that:

- `--branch NAME` adds a worktree on that branch. A new branch needs `--base REF`, the commit it starts from: a branch, a tag or a commit ID. Milo never picks one for you, and the new branch tracks no remote branch. A branch that already exists and is checked out nowhere gets a worktree as it is and takes no `--base`. The worktree goes in `--path DIR`, or else beside the project's main folder in `PROJECT-worktrees/NAME`, with each `/` of the name as a `-`. A branch that is already checked out is refused, with the folder to pass to `--worktree`.
- `--worktree DIR` uses a worktree the project already has, with whatever is in it. A folder that is not one of this project's worktrees is refused.

The checkout you run the command from is never switched or changed. `--project DIR` names the project when the current folder is not in it.

**Which agent.** `--agent` is `claude`, `codex`, `omp` or `opencode`. Milo starts each the way its own documentation starts an interactive session with a first message, never a print or one-shot mode:

| Agent | `--agent` | Started as | Checked with |
| --- | --- | --- | --- |
| Claude Code | `claude` | `claude -- PROMPT` | 2.1.311 |
| Codex | `codex` | `codex -- PROMPT` | 0.171.0 |
| oh-my-pi | `omp` | `omp launch -- PROMPT` | 19.1.1 |
| OpenCode | `opencode` | `opencode --prompt=PROMPT` | 1.19.6 and 2.4.1 |

The agent must be installed: its program is looked for by that name on your shell's search path. If it is not there, Milo says which agent is missing and stops before any worktree or session exists. It never starts a different agent in its place. Online usage accounts such as OpenRouter are not agents and cannot be started.

**The prompt.** `--prompt TEXT` is the agent's first message. It reaches the agent as one argument, exactly as written: no shell reads it, so quotes, `$(…)`, backticks and a leading dash are only text. The agent then reads it as it reads anything you type to it, so a slash command or an `@file` mention means what it means there. Without `--prompt` the agent opens idle. One limit: Claude Code runs a prompt that is a single bare word, such as `doctor`, as its own command of that name, so Milo refuses a one-word prompt for it and asks for a few words.

**What it does when something fails.** Everything that can be refused is checked first: the project, the agent, the branch, the base, the folder, and that a Rex server answers. Until then nothing has been created. If a later step fails, Milo reports what it can confirm, for example `Created worktree … on new branch …; it was not removed`. If Rex doesn't confirm the launch, check its sessions before trying again: Rex may have created the session even if the reply didn't arrive. Milo doesn't repeat the request. Milo never deletes a worktree, a branch or a session it made, and never pushes, opens a pull request, merges or cleans up. Remove a worktree you no longer want with `git worktree remove`. An agent may ask whether it should trust the new folder before it reads your prompt; that question is the agent's, and Milo does not answer it.

The agent runs with the environment of a new shell tab: your login shell's, with its interactive startup files read. An agent that starts and then exits within a moment is reported as a failure, and its session stays open so that you can read why.

**If you interrupt a launch.** Milo reports a worktree it already created without removing it. If interrupted while Git is still adding it, check `git worktree list`. If interrupted while waiting for Rex, check whether the session exists before retrying; Milo may not know whether Rex created it.

**From the command palette.** **Milo: New Agent Task…** asks the same questions in Rex's own prompts and then runs the same `milo task new`. It uses the project of the shell you run it from. It lists the agents installed on that host and skips the question when only one is; it offers the project's worktrees and **New worktree…**, which asks for a branch and where it starts; then it asks for the task. Closing any question ends the action with nothing created. From `rex do` or a key binding, pass any of `agent`, `worktree`, `branch`, `base` and `prompt` to skip that question: `rex do milo_new_agent_task agent=codex branch=fix/typo base=main prompt="Fix the typo in the README"`. The action answers with the worktree and the session ID. Rex starts actions with a short system search path, so here the agents are looked for on the path your login shell sets up, including what `~/.zshrc` or its like adds.

**On another Rex host.** `--host HOST` starts the task on another host: a label from `rex hosts` or a server address, as for `rex -S`. The project, its worktree and the agent are all on that host, so write `--project`, and `--worktree` or `--path` if you pass them, in full as they are there. The host runs its own `milo task new`, so it needs this version of milo on the search path of its login shell, and the agent installed there. The result adds a third line, `host HOST`. Milo first checks that the host's Rex server answers; until then nothing exists there. After that, if the host's answer is lost or its milo reports no result, check Rex sessions on that host before trying again, since the task may already be running. In a session on that host, **Milo: New Agent Task…** runs the host’s own `milo task new` in the same way; see [Milo’s actions in a session on another host](#milos-actions-in-a-session-on-another-host).

## Browser editor

Run `milo web` from the project you want to configure, or choose **Open browser settings** from Milo Home. Milo opens the editor through a short-lived private file so it doesn’t pass the session key to the launcher. On Linux, when Firefox Snap is the default browser, Milo uses `/run/user/UID/snap.firefox` for that file because the browser can’t read the ordinary `/tmp` file. When another Snap or Flatpak browser is the default, Milo writes no file. It says so in the terminal and opens a one-time link to the editor instead. That link holds a short-lived code, not the session key. Only your user account can use it, once, within two minutes; a request from another account on the computer is refused. If your browser can’t open the file or the link, open the private link printed in the terminal instead. `milo web --host` never sends a one-time link: with a Snap or Flatpak browser it doesn’t open one, and tells you to use the printed link. `milo web --no-open` prints that link without opening a browser. The link is printed at once; a page opened from it waits the moment Milo takes to read your settings. Keep the command running while you edit. The page is served by the Milo executable on this machine, not by usemilo.net. No account, network service, or separate frontend install is needed. Don’t share the link.

![The local editor’s Integrations page for an example worktree, with Rex automation, Discord presence and alert forwarding all off](img/web-settings.webp)

On macOS, the optional [Milo menu app](usage.md#macos-menu-bar) also opens this editor from **Browser settings…**. To configure a particular worktree, run `milo web` from that project.

The editor listens on `127.0.0.1:6110` by default. Use `milo web --port 7000` to choose another port, or `--port 0` for an available port when running a second editor.

Use **Layout** for pane order and sizes, **Panes** for Outline, History and shared appearance, and **Usage** for tools, accounts and display. In Rex, the layout actions menu lets you copy the current tab’s layout or try the draft in that tab. Undo a trial to restore the previous layout. Save explicitly for the current worktree or as the global default; Claude Code choices apply to the active profile. Outside Rex you can still edit and save settings.

**Integrations** groups Rex automation, Discord presence, alert forwarding and [anonymous usage counts](#anonymous-usage-counts). Rex automation uses drafts; presence and forwarding apply immediately. **Menu Bar** manages the optional macOS app. **Hosts** names the computer these settings belong to and can copy settings to or from [another Rex host](#several-rex-hosts) when Rex is available. **Health** checks for problems and shows the host and its Rex version if present.

After saving, the confirmation names the destination: global defaults, the current worktree, or the active Claude profile. If open panes still use the old preferences, the browser keeps **Reopen panes to apply** in the project bar after the confirmation fades. Editing again clears the reminder.

Terminal Settings and the browser editor check for intervening changes before saving preferences or removing a worktree override. If another editor saved first, review the current values rather than overwriting them. In the browser editor, discard the stale draft to reload the saved values; in terminal Settings, reopen Settings. In terminal Settings, save or discard layout and Claude drafts before repairing or removing integrations.

In **Health**, run a check of saved settings and the live layout. If the original Rex tab is no longer available, Health warns unless it finds a more serious issue. Saving settings or changing the live layout clears the old result; run the check again for an updated verdict.

While the page is open, it periodically keeps the local session alive only if it has unsaved changes, an active layout trial, or queued edits. This does not save your work, and the session can still time out if the browser suspends the page.

**Done** closes the editor only after undoing any active layout trial. If undo fails, the editor stays open so you can retry. Stopping Milo with `Ctrl-C` or letting it time out only attempts to undo the trial. Closing the browser tab alone leaves the private link usable until Milo stops or the session is idle for 15 minutes. When the session ends, unsaved drafts are discarded; saved settings stay as they are.

The dashboard ships inside `milo`: using it needs no Node runtime, account, or internet connection. For UI development, use Node 26 and Bun: `cd dashboard && bun install --frozen-lockfile && bun run dev`. Open the private URL printed in the terminal. Next.js Fast Refresh updates the interface against a real local Milo session. `MILO_BIN` selects the backend executable (default `milo` on PATH); `MILO_PROJECT` selects the project to edit; `PORT` selects the development port (default `6110`). Stop the development server with `Ctrl-C`.

## Several Rex hosts

Each Rex host has its own Milo: its own binary, settings, state and integrations. Nothing is shared or synchronised on its own. Three things make several hosts feel like one setup: Milo says which host you are looking at, you can open another host’s settings from the computer you are using, and you can copy the settings you choose from one host to another. With a single host nothing changes.

Several Rex apps attached to one server, such as a Mac and a phone, are one host: they share one Milo and one set of settings.

### Which host this is

`milo doctor`, **Health** and **Hosts** in the browser editor name the computer Milo runs on, the first part of Rex’s ID for that host, the version and API revision of its Rex server, and whether a Rex app is open on that computer:

```
Host: studio (Rex host d4744373)
Rex server: 1.0.2-preview.2, API 0–37; rex command: same reported version and API
Rex compatibility: checked with API 37. Milo’s checked revision is inside the reported API range.
Rex apps: open on this computer
```

Milo never starts a Rex server to answer these. On Linux, a Rex set up with `rex server install` or its `rex.socket` unit is started by systemd at the first connection, so while that server is not running Milo does not connect to it. Doctor then says so, and the browser editor shows no server answering:

```
Rex server: not running. systemd starts it at the first connection, so Milo did not ask it; any rex command starts it
```

The same holds for `milo task new`, which stops before creating anything, and for [alert mirroring](#mirror-rex-alerts), which waits. Run any `rex` command, or open a Rex app, to start the server. A server started some other way, and Rex on macOS, are asked as before.

Milo’s Rex files are checked against API revision 37 (Rex Server and CLI 1.0.2-preview.2 on Linux and 1.0.2-preview.1 on macOS). Doctor and Health report the server’s API range and the revision Milo was checked with. A server whose range ends at 31, as Rex 1.0.0 and 1.0.1 report, reads as checked with API 31. A range that ends between 31 and 37 and still covers 31 gets a note that it is newer than API 31, as does a newer range that still covers 37. A range entirely below 37 that misses 31, or a range that starts above 37, gets a warning. If a revision the server sent cannot be read, Milo can report the range as unknown. A server that leaves out its minimum is read as starting at 0, and one that leaves out both revisions as revision 0, as described in [Rex’s API reference](https://www.superlogical.com/rex/docs/reference/api.md). A version mismatch between the `rex` command and server is reported separately. Restart or update Rex before saving a layout in that case: Milo validates its Rex files with the command, but the server reads them. This is what happens after Rex for Mac updates itself and leaves the old server running. For your own server on this computer, Doctor says how to restart it: **Restart Server…** in Rex's command palette or **Settings > Server > Rex Server** on a Mac; on Linux `systemctl --user restart rex` when systemd runs it, otherwise `rex server stop`, then `rex server start`. A restart ends the programs running in Rex. A server on another host, or the shared or login server under `/run/rex`, gets no steps, because whoever runs it restarts it. Milo never restarts the server itself. Sidebar panes that Rex does not start again ([resume rule](#in-rex)) come back as shells after a restart, and **Arrange This Tab** rebuilds them.

To ask Rex anything, Milo runs the `rex` command. It looks first in the folder Rex names in `REX_BIN_DIR`, which Rex sets in every terminal and which holds the `rex` that matches that terminal’s server; then in the folders of `PATH`; and on a Mac inside Rex for Mac in `/Applications`, which keeps its command in the app and puts none on the login `PATH`. So in a shell that is not a Rex terminal, such as an SSH login, `milo doctor` still finds a running Rex for Mac. When the `rex` Milo ran is not the one your shell would run, Doctor names it:

```
Rex command used: /Applications/Rex.app/Contents/Helpers/Rex Server.rex/Contents/MacOS/rex (inside Rex for Mac; no rex is on PATH)
```

Milo never runs a `rex` from the folder you are in or from the Git project around it, and it skips a `PATH` entry that is not written in full. It uses the folder in `REX_BIN_DIR`, or the app, only when the file and every folder above it belong to you or to root and nobody else can change them; `/Applications` itself may be writable by administrators, as macOS sets it up. If Rex for Mac is installed somewhere else, set `MILO_REX_APP` to the app, such as `~/Applications/Rex.app` written in full. When a `rex` on `PATH` is passed over, Doctor says which.

Milo acts on the pane it was run in, never on whichever pane has focus. It knows that pane from `REX_BLOCK`, which Rex sets in every terminal, and lets Rex find the session that holds it. Rex before preview.23 also set `REX_SESSION`; where a terminal still has it, Milo uses that session as before.

The computer’s name stays on that computer and in the pages its editor serves. It is not sent to Telegram, Discord, ntfy or the relay.

<picture>
  <source media="(max-width: 600px)" srcset="img/web-hosts-mobile.webp">
  <img src="img/web-hosts.webp" width="760" alt="The Hosts page of the browser editor on an example computer named studio: its Rex version, API revision and host ID with a Checked mark, the command that opens another host's settings, and the start of Copy settings between hosts">
</picture>

### Milo’s actions in a session on another host

Rex for Mac and Rex for Windows run a command-palette action on your own computer, from your own computer’s Rex file, even when the session in front is on another host. Since Rex Server 1.0.2-preview.1, Rex can run a command on the session’s own host for such an action, and the **Milo:** actions use that to do their work with that host’s Milo: its saved layouts, its folders and its programs. Panes they open there start that host’s `milo`, **Milo: Open File from Terminal Output…** opens the file in that host’s reader, and **Milo: New Agent Task…** runs that host’s `milo task new`. Nothing of your own computer’s, no path and no setting, is sent to that host, and what it answers is read only as plain text.

Each action first asks that host’s Milo for its version. It must be the same version as on your computer, on the search path of that host’s login shell, as for [`milo task new --host`](#start-an-agent-task). Otherwise the action stops before it asks, opens or closes anything, and says one of:

```
This session is on another Rex host where Milo could not run milo 0.2.2, so Milo did nothing. Install milo 0.2.2 on that host, on the search path of its login shell.
This session is on another Rex host whose Milo is 0.2.1, so Milo did nothing. Install milo 0.2.2 there, the version this computer has.
```

If that host does not answer within a few seconds, the action stops the same way and says `This session is on another Rex host that did not answer in time, so Milo did nothing. Try again.` An answer that is not in Milo’s form, or longer than any of its answers, is not read at all: the action says `Milo on this session's host gave an answer Milo could not read, so Milo did nothing.`

Only the Rex on your own computer needs to be that new: the host’s server may be older. With an older Rex on your computer, such as Rex Server 1.0.1, every **Milo:** action in a session on another host stops the same way and says:

```
This session is on another Rex host, and this computer's Rex cannot run Milo there, so Milo did nothing. Update Rex on this computer to use Milo's actions in sessions on other hosts.
```

Each command runs in a terminal Rex opens in that session and closes again, which you don’t see. Every one adds a few round trips to that host, so an action there takes a little longer than at home. **Milo: Open File from Terminal Output…** gives that host’s Milo at most the last 96 KB of the pane’s output, rather than 256 KB, because Rex passes it as an environment variable.

### Open another host’s settings

On the computer you are using, run:

```sh
milo web --host studio                       # a label from `rex hosts`, or an address as for `rex -S`
milo web --host studio --project /home/you/src/app   # that worktree's settings; the path is on the host
```

Milo checks that the host answers, starts `milo web` there in a Rex session of its own named `milo-settings`, and carries it to your computer with `rex forward`. It then prints the private link and opens it. The page says `studio · forwarded` in its session bar, and **Hosts** and **Health** show that host, so you can tell which settings you are editing.

![Health in a forwarded editor: All good, and a card naming the example host buildbox, its Rex version and API, and that these settings were opened from another computer through a Rex forward. The session bar reads buildbox · forwarded](img/web-health-host.webp)

The protections are the same as for a local editor:

- The editor on the host listens only on the host’s `127.0.0.1`, and the forward listens only on your computer’s `127.0.0.1`. Nothing listens on a network address. Milo waits for Rex to confirm that its forward is listening before opening or printing the private link.
- The host’s editor is told the one address the page will have on your computer before it starts. It accepts that exact `Host` and `Origin` and no other, including its own port on the host.
- Every settings request still needs the session key in the link. Don’t share the link.

**Done** in the page, `Ctrl-C` in the terminal, or 15 minutes without use ends the editor on the host. Milo closes the forward and removes the `milo-settings` session. If the watcher fails or the tunnel closes before the editor confirms it ended, `milo web --host` reports an error and still cleans up locally. If the host cannot confirm remote cleanup, Milo names the session to look for.

The host needs the same version of `milo` on the search path of its login shell, and you need to be able to reach it with `rex -S`. If `milo web` runs on a host where every connected Rex app is on another device, it opens no browser there and prints this command instead.

### Copy settings to another host

Choose what travels. Nothing is exported unless you name it:

```sh
milo settings export appearance,layout --output milo-settings.txt   # or workflow, usage, all
milo settings export all --scope all --output milo-settings.txt     # global defaults and this worktree's own
```

Move the file however you like. On the other host:

```sh
milo settings import milo-settings.txt           # shows every change; saves nothing
milo settings import milo-settings.txt --apply   # makes those changes
milo settings undo                               # takes the last import back
```

The same steps are under **Hosts** in the browser editor: tick the groups, **Create bundle**, paste it into **Import** on the other host, **Preview**, then **Import**. With `milo web --host` you can do both ends from one computer.

![Import under Hosts, in the editor of an example host buildbox opened through a forward: a table of four settings with their values now and after import, a note that four settings already match, and an Import 4 settings button beside Preview](img/web-hosts-import.webp)

| Group | What it carries |
| --- | --- |
| `appearance` | Icons, Git text marks, static or animated activity marks, file links |
| `workflow` | Project following, changed files only, follow writes, follow new commits |
| `usage` | Whether Codex, Claude Code and OpenCode show, and large figures |
| `layout` | Panes, side, order and proportions of the saved rail |

**What never travels.** Tokens, webhook links, alert destinations, provider account keys and their on/off choices, Discord presence, the menu app, Claude Code status-line setup, **Title Rex tabs**, **Arrange new shell tabs**, the Rex integration files and everything in the state folder. A bundle that names any of these is imported without them, and the preview lists each line it left out. Set those up on each host.

**Projects at different paths.** A bundle holds no path from the host it came from. For a worktree it records the folder name, the folder below your home if it is there, and the ID of the commit the repository’s history starts from. An import applies a project’s settings to a worktree only when that worktree starts from the same commit: the one you run the command in, or the one at the same place below your home. A folder with the same name is never enough. To choose a worktree yourself, use `--map NAME=DIR`, or **Apply to** in the browser preview. A shallow clone has no starting commit to compare, so map it by hand.

**Conflicts.** The global defaults are replaced setting by setting; settings you did not export, comments and unknown lines in the file stay. A layout is replaced whole. An import is all or nothing: if a settings file changes between the preview and the import, nothing is written and you are asked to preview again.

**Undo.** `milo settings undo`, or **Undo import** under **Hosts**, restores exactly the files the last import replaced. If a setting it changed has been changed again since, nothing is undone and Milo says so. Only the last import is kept.

**Limits.** One worktree’s settings travel per export, the one you run it in. Importing a layout saves the layout; it does not install the Rex integration on a host that has none, so run `milo setup` there once, and it does not update an installed one. When it saves a layout below the shell on a host whose Rex actions are out of date, it says to run `milo setup --repair`, because an earlier Milo's actions cannot arrange that layout. Panes that are open read the new settings when you reopen them. A bundle written by a newer Milo is refused with a request to update.

### Follow a shell to another computer over SSH

In a Rex tab, `milo ssh HOST` logs in to HOST with your own `ssh` and lets the Outline and History beside that shell follow it there. As you change folders on HOST they show HOST’s files and commits, with HOST’s name at the foot of each pane. When you log out, or the connection drops, they come back to this computer’s worktree as you left them, with any unsaved reader draft still open. Other tabs are not affected.

```sh
milo ssh dev@build-box
milo ssh -F ~/.ssh/work-config build-box
```

- **What it needs on HOST.** Milo on HOST’s search path, in `~/.local/bin` or in `~/.cargo/bin`. Milo installs nothing there and changes no SSH or shell setting on either computer. Without Milo on HOST you are still logged in as plain `ssh` would log you in, and the panes say they can’t follow you.
- **Your keys stay here.** `milo ssh` uses your ssh configuration, keys and prompts, and keeps one connection for the tab: the panes reuse it instead of logging in again. Agent forwarding is off for it. `-F CONFIG` uses another configuration file, as `ssh -F` does.
- **Usage stays local until you choose.** Usage keeps showing this computer’s accounts and tools, and says so. Press Tab in it to see HOST’s usage, read by Milo on HOST from HOST’s own files; Tab again comes back. Nothing is copied between the computers.
- **Read only.** The reader in a pane that follows HOST shows HOST’s files but does not edit them.
- **Where the folder comes from.** HOST’s system reports the shell’s folder to Milo on HOST. Prompts, window titles and other terminal output are never read for it.

This first version follows one hop. A shell that goes on from HOST to another computer, a plain `ssh` you did not start with `milo ssh`, and tmux on HOST are not followed. Panes opened with a pinned project don’t follow at all.

## Rex actions

Saving installs these actions in the Rex command palette:

| Action | Name for a key binding |
| --- | --- |
| Milo: Arrange This Tab | `milo_layout` |
| Milo: Add the Outline | `milo_outline` |
| Milo: Add the History | `milo_history` |
| Milo: Add the Usage | `milo_usage` |
| Milo: Choose Panes… | `milo_choose_panes` |
| Milo: Close Panes in This Tab | `milo_close` |
| Milo: Peek Outline | `milo_peek_outline` |
| [Milo: Reopen Last Reader Tabs…](panes.md#reopening-tabs-and-named-sets) | `milo_reopen_tabs` |
| [Milo: Open a Reader Tab Set…](panes.md#reopening-tabs-and-named-sets) | `milo_tab_sets` |
| Milo: Dismiss Outline Peek | `milo_close_peek` |
| Milo: Remember This Layout… | `milo_remember_layout` |
| Milo: Reset Saved Layout… | `milo_reset_layout` |
| Milo: Name Session from This Project | `milo_name_session` |
| Milo: New Agent Task… | `milo_new_agent_task` |
| Milo: Open Worktree in New Tab… | `milo_open_worktree` |
| Milo: Open File from Terminal Output… | `milo_open_output` |

Milo does not install key bindings. For an optional shortcut, check Rex's shortcut settings and `rex keymap` first; the latter lists config bindings, not every Mac app shortcut. If the chord is free, put a binding such as `rex.bind("cmd+shift+m", "milo_peek_outline")` in your own Rex `init.lua`, or use the [key sequence](#a-key-sequence-for-milos-actions) below. Actions also work directly in the palette without any binding.

**Choose Panes…** asks once which of Outline, History and Usage the tab should show. The panes the tab shows are ticked, or, in a tab without a sidebar, those of its saved layout. Tick or untick a pane with <kbd>Return</kbd> and confirm with <kbd>Cmd</kbd>+<kbd>Return</kbd>: Milo closes the panes you left out and adds the ones you ticked, in the saved order. It closes nothing in a sidebar of restored shells or in one it cannot verify; run **Arrange This Tab** first. To choose without the question, pass `panes`: `rex do milo_choose_panes panes=outline,usage`, or from a key, `rex.bind("ctrl+cmd+m>2", "milo_choose_panes", { panes = "outline,usage" })`. The action changes the tab, not the saved layout; run **Remember This Layout…** afterwards to keep it.

Peek opens a floating outline and takes focus. Invoking it again raises the same peek. Dismiss it to return to the originating pane. Adding the docked Outline instead keeps the shell focused. Your existing custom actions remain yours.

**Close Panes in This Tab**, the panes you untick in **Choose Panes…** and the sidebar rebuild in **Arrange This Tab** close panes you asked to close. Run from the Rex app’s palette or a key, with Rex Server 1.0.2-preview.1 or newer, Rex keeps each closed pane running for a minute so that the app’s **Undo Close** (⇧⌘T in Rex for Mac) can bring it back, one pane per press. Milo uses a minute because Rex doesn’t tell it the app’s Undo Close setting. The same actions run with `rex do`, and older Rex servers, close at once. A dismissed peek or Reader, and anything else Milo opened only for a moment, always closes at once.

**Open Worktree in New Tab…** opens a normal shell in an existing worktree in the same Rex session, without creating a worktree or switching the original shell. Run it from a local shell prompt in that project and pick an offered branch or path. It needs a Rex version with the worktree picker and tab APIs and a connected app to show the picker.

Open File from Terminal Output reads the recent output of the pane you run it in, once, and opens a project file it names in the reader. [Opening a file from a terminal's output](panes.md#opening-a-file-from-a-terminals-output) says what it reads and what it refuses. An installation keeps the actions it was saved with, so after updating Milo, save the layout again to get an action added since; until then `milo doctor` reports `Server actions: not current`.

Setup adds two marked lines at the top of `~/.config/rex/init.lua` (after the interpreter line, if it has one) and asks Rex to reload. The actions live in `~/.config/milo/rex.lua`. `~/.config/milo/listener.lua` watches for divider changes even when arranging new shell tabs is off, and titles tabs when you have chosen that. If `$XDG_CONFIG_HOME` is an absolute path, both folders live there instead. `$REX_CONFIG` can point directly to a different settings file. Milo keeps its saved state in `~/.local/state/milo` or under an absolute `$XDG_STATE_HOME`.

Setup does not rewrite your actions or key bindings. It refuses to change read-only settings files or use a linked milo configuration folder. The settings file itself may be a symbolic link: setup edits the target and keeps the link.

### A key sequence for Milo's actions

Milo writes no keys, so its actions have none until you add them. To put them under one prefix, paste these lines into your own Rex `init.lua` ([file location](https://www.superlogical.com/rex/docs/customize/config#file-location)) and run `rex config reload`:

```lua
-- Milo: press Ctrl-Cmd-M, then a letter. Ctrl-Cmd-M then ? lists them.
rex.bind("ctrl+cmd+m>a", "milo_layout")
rex.bind("ctrl+cmd+m>c", "milo_choose_panes")
rex.bind("ctrl+cmd+m>o", "milo_outline")
rex.bind("ctrl+cmd+m>h", "milo_history")
rex.bind("ctrl+cmd+m>u", "milo_usage")
rex.bind("ctrl+cmd+m>p", "milo_peek_outline")
rex.bind("ctrl+cmd+m>shift+/", "client.key_hints.show")
```

Press <kbd>Ctrl</kbd>+<kbd>Cmd</kbd>+<kbd>M</kbd>, then <kbd>A</kbd> to arrange the tab, <kbd>C</kbd> to choose its panes, <kbd>O</kbd>, <kbd>H</kbd> or <kbd>U</kbd> to add a pane, or <kbd>P</kbd> to peek at the outline. <kbd>?</kbd> after the prefix (<kbd>Shift</kbd>+<kbd>/</kbd> on a US keyboard) opens Rex's key hints, which list every key that can follow it. With **Show key sequence hints** on, under Settings → Terminal → Keyboard in Rex for Mac, a small reminder appears as soon as you press the prefix. <kbd>Escape</kbd> cancels a sequence.

Once <kbd>Ctrl</kbd>+<kbd>Cmd</kbd>+<kbd>M</kbd> starts a sequence, it no longer reaches the terminal or runs anything else. If `rex keymap` or Rex's shortcut settings show it in use, replace `ctrl+cmd+m` in every line with a free key. A shortcut you set in the Rex app for the same key wins over the sequence. To remove the keys, delete the lines and reload. Milo's setup leaves them alone, as it does the rest of your `init.lua`.

## Claude Code limits

**Show Claude Code limits** adds milo to `~/.claude/settings.json` only if you do not already have a status line. Turning it off removes milo's entry, not one you added yourself. If the option is unavailable because you already have a status line, milo leaves it alone; [other sources](usage.md#where-the-figures-come-from) may already provide limits.

If you set `CLAUDE_CONFIG_DIR`, Milo uses that profile's `settings.json` instead and tracks its installation separately.

New setups use the full path to Milo, so Claude Code does not need `milo` on its `PATH`. If Doctor reports an old launcher, turn limits off, save, then turn them back on and save.

## Mirror Rex alerts

Milo can send the same Rex alert to Telegram, Discord, [ntfy](https://ntfy.sh), or any of them together. Forwarding is off until you enable it. Rex's own tab marks, sounds and notifications stay as they are: Milo listens to `rex events` and changes no Rex setting.

```sh
milo alerts telegram -1001234567890   # asks for the bot's token; or: milo alerts discord, milo alerts ntfy
milo alerts                           # what is saved, whether it is running, what would be sent
milo alerts test                      # one message written by Milo
milo alerts on                        # starts, and says again what is sent
milo alerts on discord                # enable just Discord, leaving Telegram as configured
milo alerts on telegram               # now send to both
milo alerts test telegram             # test only Telegram
milo alerts notices on discord        # let Milo announce forwarding changes in this channel
milo alerts notices off discord       # silence those notices, without pausing Rex alerts
milo alerts off                       # ends it at once
```

In `milo web`, open **Integrations → Alert forwarding** to manage destinations, forwarding switches and lifecycle notices. In `milo setup`, **Workflow → Mirror Rex alerts…** controls global mirroring, event kinds and content, and can test a saved destination. Both ask before turning on forwarding. The terminal setup panel never takes a secret: save one with `milo alerts` or the browser editor.

In the browser, choose **Set up destination** (or **Manage destinations**). For Telegram, enter the bot token and look for a chat in its recent updates. If your chat isn’t listed, message the bot there and try again, or enter the chat ID or public `@channel` yourself. Bots already using a webhook need manual entry; Milo doesn’t disconnect their webhook. Looking for chats doesn’t save a destination or turn on forwarding. For ntfy, enter the topic’s link and, for a topic that needs one, an access token.

Each saved destination has its own forwarding switch and test button. Turn on more than one switch to send each alert to each of those places, or test any destination without enabling forwarding. Forgetting one leaves the others connected.

**Lifecycle notices** are optional for each saved destination and off by default. Under **Manage destinations**, turn on **Lifecycle notices** for the chat, channel or topic where you want them. Milo can send a short message there when forwarding is enabled, explicitly paused, or recovers after an interruption. A notice contains only the forwarding state, not the Rex alert, program, host, chat name or reason for the interruption. Milo does not announce each retry. The final pause notice is best effort: turning forwarding off does not wait for the destination to answer. Forgetting or replacing the destination resets its notice choice.

Changing the recipient or replacing its credential turns off forwarding to that provider until you approve it again. Re-saving identical manual credentials leaves forwarding unchanged. If another editor changes what will be sent while confirmation is open, review the updated details. An old preview Telegram credential without a verifiable chat identity must be paired again; Milo will not guess which DM it belongs to.

Alerts use separate credentials for each config directory. The default config directory keeps its existing saved connections. A custom `XDG_CONFIG_HOME` or `HOME` that previously used a shared credential must reconnect the destination in that profile and turn forwarding back on. Milo cannot tell which old profile approved the shared credential, so it does not copy it into another profile.

If Milo cannot disconnect a saved Telegram credential using the current relay (for example, one from the old production preview), use its original relay if possible. Otherwise, choose **Forget on this host** (or **Forget on “HOST”** in forwarded settings) in Telegram’s destination settings, or run `milo alerts forget telegram --local-only` on the affected host before reconnecting. This stops Telegram forwarding and removes its credential on that host only; it does not revoke the old connection on the relay or change Discord. To revoke all Milo connections to that chat, send `/stop` to Milo’s bot in the original chat while the issuing relay is available.

See the [Telegram recovery screen on a forwarded host](img/telegram-recovery-host.webp) and the [local-only removal confirmation on mobile](img/telegram-recovery-host-mobile.webp).

**Connect with Milo (requires the hosted service).** The official endpoint is `https://connect.usemilo.net`; the settings dashboard still runs on your device. If the service is not available, use manual setup. For Telegram, confirm in a private DM with Milo’s bot. For Discord, authorize a webhook for your channel. Copy the finish code from the bot’s reply or the confirmation page, then paste it **only in the Milo dashboard where you started pairing**. Pasting or selecting browser autofill opens the destination review. If you type the code, choose **Check connection**. Never send the code to someone who shared a pairing link. The destination is saved only when you choose **Save**; forwarding is enabled separately.

Telegram alerts use the relay; Discord and ntfy alerts go directly from your device to your channel or ntfy server. ntfy has no **Connect with Milo**. Manual setup works without the hosted service. For local development or deployment requirements, see the [relay guide](../hosted/README.md).

<picture>
  <source media="(max-width: 600px)" srcset="img/web-alerts-mobile.webp">
  <img src="img/web-alerts.webp" width="760" alt="The Alerts page of the browser editor: mirroring is off, alerts would go to an example Telegram channel, and the page says that only the kind of alert and the program's short name are sent">
</picture>

![The setup screen's Mirror Rex alerts panel: mirroring off, Telegram as destination, the three status alerts on, notifications and bells off, and Kind only as what is sent](img/setup-alerts.webp)

**What counts as an alert.** A program that reports through Rex's [program status protocol](https://www.superlogical.com/rex/docs/build/program-status) that it is `blocked`, failed (`error`) or finished (`done`); a program that asks for a desktop notification (OSC 9 or OSC 777); and the terminal bell. The first three are mirrored unless you choose otherwise with `milo alerts events blocked,error,done,notification,bell`. Working and idle reports, progress, exits, titles and everything else in a session are never sent, and neither is anything Milo itself shows.

**What is sent.** By default only the kind of alert and the program's short name, such as `Rex: claude-code is waiting for permission`: no text from the program and no session, tab, folder or file name. `milo alerts content text` adds up to 300 characters of the line the program gave Rex, which can name files or quote a prompt. Both the name and that line come from the program, so they are sent marked as code, where neither Telegram nor Discord makes a link, a mention or formatting of them. The line is also cut to one line with every `@` broken, Discord is told to notify no user, role or `@everyone`, and link previews are turned off.

**Which run finished?** Turn on **Include Rex origin label** under **What gets sent**, or run `milo alerts origin on` on the host running Milo. Telegram might then show `Rex: amp finished · release-review` instead of `Rex: amp finished`; Discord adds the same label to its card. The label can reveal a project or task name. It is off on new and existing installations. `milo alerts origin off` removes it without changing program text or pausing forwarding.

Milo uses the full session and block IDs from the [Rex event](https://www.superlogical.com/rex/docs/reference/events) to check that the terminal still belongs to that session on the local host. It uses the session’s name **at lookup time**: a rename can change what you see, and a closed or missing block produces the ordinary unlabeled alert. Two tabs in one session, or sessions with identical names, can still look alike. Rex does not report the originating tab on these events, so Milo does not use tab names.

A label must fit in 64 ASCII characters, start and end with a letter or digit, and contain only letters, digits, spaces, `_` or `-`. From a session named like `project/worktree · codex`, Milo can take just `worktree`, not the path. It omits unsafe or overlong names rather than sending a misleading fragment. It never infers an origin from focus, terminal output, shell commands, prompt text, OSC terminal titles or another host. The existing `content text` choice alone controls whether the program’s own status title and message are sent.

The same label choice applies after a worker or Rex restart. It does not change which destinations are paused. Lifecycle notices are a separate choice per destination: an enabled, paused or recovered notice carries only Milo’s fixed forwarding-status text, never a session label or program text.

If Rex cannot confirm the local server’s identity when Milo subscribes, alerts on that subscription stay unlabeled. Milo tries to verify the host again on the next subscription; it never attaches labels retroactively.

Discord sends one Milo card per alert, with the Milo icon beside the status, inline code for program names and optional text, a localized send time, and a colored edge: amber for attention, red for errors, green for completion, and Milo blue for notifications, bells and connection tests. Telegram keeps its compact text format. ntfy gets plain text with a title such as `milo - Needs attention`, high priority for attention and errors, and a tag that picks the emoji ntfy shows; a dot or colon in a program's name or text is followed by an invisible space, so that no ntfy app makes a link of it.

**Destinations and secrets.** For Telegram, create a bot with BotFather, add it to the chat or channel, and give Milo the chat's number or a public channel's `@name`. For Discord, create a webhook in the channel's **Integrations** settings and give Milo its link; only `discord.com` webhook links are accepted. For ntfy, give Milo the topic's whole HTTPS link, such as `https://ntfy.sh/TOPIC` or a topic at the root of a server of your own (`https://ntfy.example.org/TOPIC`), and then an access token (`tk_…`) if the topic needs one. Milo sends the token only to the server in that link. Anyone who knows the name of an open topic on a public server can read it, so choose one that is hard to guess, or protect it with a token. The bot token, webhook link, topic link or access token is asked for without being shown, or read from standard input, never taken as an argument. On macOS it is kept in your Keychain; elsewhere in `alerts-secrets` in Milo's state folder, readable only by you. Settings pages show whether a secret is saved, never the secret. Saving a second destination while alerts are being mirrored does not move them: switch with `milo alerts use`. `milo alerts forget telegram`, `forget discord` or `forget ntfy` removes one, and `milo setup --remove` removes them all and ends mirroring.

**Once, not twice.** One background process mirrors, whatever number of tabs, panes and Rex apps are open. Rex repeats a status each time a program reports it; Milo sends it when a terminal enters a state or changes what it is waiting for. A terminal's bell is sent at most once in 30 seconds, and so is a notification that repeats that terminal's last one.

Deduplication lasts for one continuous Rex subscription. Changing the label or content setting opens a new subscription. If the program reports the same state again after that, Milo can send it again; it does not replay old events. Changing a disclosure does not reset a destination’s rate limit.

**When things go wrong.** Ordinary alerts are spaced about a second apart and limited to 20 a minute. Milo drops excess alerts and says how many were omitted in the next message. If a destination asks it to slow down, Milo waits and retries the alert if the requested wait is within a minute. A failing destination gets up to three attempts per alert. After a confirmed credential refusal, Milo stops automatic sends to that destination, including notices. Check the connection, then re-save it or turn that provider off and on to retry. A refusal by one destination does not pause the others. `milo alerts` reports the last outcome.

**When Rex goes away.** Milo keeps your forwarding choices. One worker listens for fresh events; if it exits unexpectedly, Milo retries it, and if Rex disconnects, Milo waits and reconnects. Repeated failures increase the wait up to 30 seconds. When Rex starts again and starts Milo’s [saved layout listener](#in-rex), a waiting worker reconnects within a few seconds instead of finishing that wait; without the layout integration it reconnects at its next retry. On Linux with Rex’s `rex.socket` unit, Milo asks systemd whether the server is running before each retry and connects only once it is, so mirroring left on does not start a Rex server or bring back one you stopped. Rex does not repeat an alert raised before Milo reconnects. `milo alerts` and Settings distinguish waiting for Rex or retrying the worker from a user pause. `milo alerts off` pauses every destination, even during a retry. Use `milo alerts off discord` (or `telegram`, or `ntfy`) to pause just one. Reconnecting Rex or starting the login listener does not undo a pause.

Use **Refresh status** in the browser or `r` in the setup panel to check again without changing forwarding. See [Waiting for Rex and per-destination lifecycle notices](img/alert-forwarding-after.webp) in desktop and mobile Settings.

**Limits.** Mirroring needs `/usr/bin/curl` and follows only the local Rex server. After a machine restart, Milo resumes enabled forwarding when Rex starts Milo’s [saved layout listener](#in-rex). If the layout integration is missing, disabled, or too old to start the listener, run `milo alerts on` yourself. Rex does not replay alerts raised during an interruption. Rex decides in each app whether to show its own notification (for example only in the background, or not for a muted tab) and does not report that decision, so Milo mirrors what programs reported, not what Rex showed. A terminal's notifications through OSC 99 do not appear in Rex's event stream and are not mirrored.

## Remove milo

On Windows, close Milo and use [the installed PowerShell uninstaller](#windows). The managed-integration removal commands below do not apply to Windows.

The menu app and CLI uninstall separately. If you want both gone, run `milo menubar uninstall` **before** removing the CLI. This stops the app and unregisters launch at login. Skip this step if you want to keep using the menu bar.

If [Discord presence](presence.md) is on, **Uninstall Milo** in Home turns it off and takes the activity down. Before removing the binary any other way, run `milo presence disable`.

From Home, choose **Uninstall Milo** to review and confirm removal of the CLI and its managed integrations. **Health → Remove integration** and `milo setup --remove` only disconnect the managed integrations; they do not remove the executable. For manual removal:

1. To diagnose a setup before changing it, run `milo doctor`. To fix the managed integration after an upgrade or executable move, run `milo setup --repair` with the binary you intend to keep.
2. Before deleting the binary, run `milo setup --remove` to disconnect the managed Rex and Claude Code integrations. It also ends [alert mirroring](#mirror-rex-alerts) and removes its saved destinations and secrets. Saved preferences and user-edited files are not an uninstall target. Close any live Milo panes separately.
3. Remove the binary using the [instructions for your install channel](#install-paths-and-removal). On Windows, use the [installed uninstaller](#windows). If you used the macOS or Linux source installer, run `sh install.sh --uninstall` from the checkout with the same `MILO_BIN_DIR` if you set one. Removing the binary does not change Rex or Claude Code settings or remove Milo’s saved state.

If Rex cannot reload during removal, Milo still removes the managed files and tells you to restart Rex. If Milo cannot safely remove its Claude Code status line, correct the reported settings problem and retry before deleting the executable.

If you set `XDG_STATE_HOME` when installing the integration, use the same value for repair and removal. Milo won’t guess which listener or Claude settings entry belongs to an installation it can’t verify.

`milo setup --remove` disconnects only the active Claude Code profile. Before removing the binary, repeat it for any alternate profiles where you enabled limits, using the same `CLAUDE_CONFIG_DIR` as when you enabled them.

## Troubleshooting

Choose **Doctor** in Home or **Read diagnostics** in Settings to check the installation. Press `Esc` to go back without waiting for the checks to finish. For a report to copy from the shell, run `milo doctor`.

**Linux installer receipt verification:** When replacing or uninstalling an existing installation, the Linux installer needs `cmp` (from `diffutils`) on `PATH` to check the receipt. If it is missing, install or restore it and retry the same installer with the same install directory. The installer distinguishes a missing `cmp` from a mismatched receipt. If `cmp` is available and the receipt still doesn’t match, leave the binary in place until you can verify its provenance. Don’t delete the receipt or bypass the check.

- **`milo` is not found:** for Homebrew, check that Homebrew is on `PATH`. The Mac and Linux scripts use `~/.local/bin` by default; add that directory to `PATH` or run Milo by its full path. On Windows, open a new terminal after installation to pick up the user PATH change. See [install locations](#install) if you set `MILO_BIN_DIR`.
- **Doctor reports a Rex loader conflict, or setup says Milo's Rex lines were moved, copied or changed:** Milo leaves your Rex settings and listener alone. In the Rex settings file named by Doctor, restore a single copy of Milo's original two lines at the top, just after any interpreter line. Then run Doctor again.
- **Doctor reports an unreadable saved layout profile:** restore a known-good copy of the named file, or back it up and move it aside. Then reopen Settings to use the fallback layout or save a new one. Integration repair does not replace layout profiles.
- **A save was interrupted or actions are missing:** run `milo doctor`. It checks the managed `rex.lua` and `listener.lua` on disk separately from the actions Rex has loaded. If it reports an out-of-date managed file, a stale launcher, a pending reload or missing managed actions, run `milo setup --repair` with the binary you intend Rex to use. If Doctor identifies a custom file, review it yourself. The **Health** section in setup offers the same diagnostics, repair and removal.
- **The sidebar opens at a different size:** run `milo doctor` from that Rex tab to compare the saved sidebar width and Usage height with what's live. If the sizes differ, check [Autobalance splits](https://www.superlogical.com/rex/docs/reference/mac-settings.md#setting-splits-focus-autobalance-splits) under **Settings → Interface → Splits & Focus**. It evens out a tab's panes as they open. When **Arrange new shell tabs** opens the sidebar, Milo puts the saved sizes back and does not save the even split as your layout. For that, Milo remembers no resize in the first two seconds after it adds the sidebar, so a divider dragged that early is not remembered. Panes you open later and **Milo: Arrange This Tab** are evened out as Rex shows them. To keep the saved sizes everywhere, turn Autobalance off, then close and re-add the Milo panes.
- **Another setup is saving:** only one setup can save at a time. Wait for it to finish before retrying.
- **New shell tabs are not arranged:** enable **Arrange new shell tabs** under **Customize panes**, then save globally. The listener is an account setting, not a per-project switch. `milo doctor` checks whether it is actually running.
- **After a Rex restart with a resume rule, Doctor says it cannot verify the sidebar:** the running panes are not started from the launcher in your rule, or are still an older version after an upgrade. Milo closes nothing. Check the panes, restart the Rex server so Rex starts them again, or close the panes you no longer need and run **Milo: Arrange This Tab**.
- **After Rex restarts, the sidebar shows shell prompts:** Doctor can identify when the sidebar contains restored shells. Finish any work in them and run **Milo: Arrange This Tab**. When Milo can verify the shells are idle, **Keep shells** leaves them untouched; confirming **Rebuild sidebar** closes them, discards their input and scrollback, and opens Milo’s panes with the worktree’s layout. If you ran Arrange from the Rex app’s command palette or a key, and Rex Server is 1.0.2-preview.1 or newer, **Undo Close** (⇧⌘T in Rex for Mac) brings back each shell, still running, for a minute; press it once per shell, then close the new Milo panes if you don’t want them. Milo won’t type into a shell or automatically rebuild on restart. If it can’t verify the panes or show a confirmation, inspect them yourself, close only shells you no longer need, and run Arrange again.
- **A tab is not titled:** `milo doctor` shows whether **Rex tab titles** is on for this worktree and whether the listener is running. The listener runs while the saved layout has at least one pane or arranges new tabs. A tab with a name of its own is left alone: clear the name in Rex to let Milo title it. For an already-open tab, change shell directories to trigger a fresh title check.
- **Icons appear as boxes:** choose plain symbols or no icons in setup, or override one launch with `MILO_ICONS=plain` or `MILO_ICONS=off`. Choose a Nerd Font in Rex only if you want one for all of your terminals.
