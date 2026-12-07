# Lineup: built-in hand-off and a settings screen

Status: approved 2026-12-02; amended 2026-12-05 for the agent setting
that shipped since (see "Amended 2026-12-05" at the end), and again
for cmux (see "Amended 2026-12-05 (cmux)").
Issue: [UPR-169](https://linear.app/uprys/issue/UPR-169/lineup-built-in-hand-off-and-a-settings-screen).
Plan (a) is UPR-187: [the built-in hand-off](../plans/2026-12-05-builtin-handoff.md).
Plan (b) is UPR-188: [cmux as a built-in place for agents](../plans/2026-12-05-builtin-cmux.md).
Related: the embedded agent terminal ([UPR-168](https://linear.app/uprys/issue/UPR-168/linear-tui-embedded-agent-terminal-powered-by-libghostty-vt)).

Lines marked **(my call)** were decided by the author, not by the user. They
are listed again at the end.

## Intent

linear-tui is to be published as **Lineup** (command `lineup`, crate
`lineup-tui`), for any developer who uses Linear with coding agents.

Today, handing an issue to an agent (`g h`) only works after the user writes
shell scripts. The one working setup is a 223-line personal script plus two
helpers and a table of repositories. A stranger who installs the app gets
"add a `handoff` setting" and a README of recipes.

This work makes the hand-off part of the app. What the scripts decide becomes
settings, and a settings screen edits them. The scripts stay possible as an
escape hatch.

## Goals

- `g h` works on a fresh install with a coding agent on `PATH`, a git
  repository, and nothing else: no cmux, no herdr, no script.
- Everything the personal scripts decide can be set from a screen in the app,
  and from the command line.
- The user's current setup (cmux, their own lane script, a Claude profile per
  repository) can be expressed in settings, so their scripts can be deleted.
- Existing `handoff`, `agents`, and `show` commands keep working unchanged.

## Non-goals

- The rename to Lineup and the release pipeline. That is a separate issue,
  built after this one. This document uses today's names (`linear-tui`,
  `LINEAR_TUI_*`); the rename changes them in one pass.
- The embedded terminal's pane (plan 2 of UPR-168). This work only starts
  agents in it.
- Editing keybindings or sign-in from the settings screen.
- Windows. Hand-off already needs a Unix shell.

## Anti-goals

- A settings screen that edits command strings. If the user still has to
  write a script for the normal case, this failed.
- Guessing. A setting that is missing is asked for or refused with the name
  of the setting, never filled in from what happens to be installed.
- Rewriting the user's `config.toml` so that their comments or key order are
  lost.

## What the scripts decide today

| Decision | Today | Becomes |
|---|---|---|
| Which agent to run | `LINEAR_TUI_AGENT`, default `claude` | `agent.harness` (+ `harness_command`), shipped by UPR-178 |
| Extra environment for the agent (a Claude profile) | chosen by repository path inside the script | `harness_profile` on a repository, shipped by UPR-178 |
| Which repository a team's issues are worked in | `~/.config/linear-tui/repos` table | `[teams.<KEY>] repositories` |
| How the worktree is made | `new-lane.sh`, two calling forms | `agent.worktree`: git, a command, or none |
| Where the agent appears | cmux workspace, then docked beside linear-tui | `agent.terminal`: embedded, cmux, or command |
| One hand-off per issue | refuses when a worktree for the issue exists | a rule of the hand-off use case |
| A line telling the agent not to make a second worktree | appended to the prompt | appended when a worktree was made |

## Approaches

1. **Built-in hand-off (chosen by the user).** The app picks the repository,
   makes the worktree, and starts the agent. Settings hold the five
   decisions. Most work, and the only one that works on a stranger's machine.
2. **Bundled scripts with a form.** Ship today's scripts and let settings
   fill in their variables. Quick, but shell stays the engine and it breaks
   wherever cmux or the lane script is missing.
3. **A screen over today's config.** Only edits the three command strings.
   Cheapest, and users still write scripts.

## Design

### The settings

New keys in `config.toml`. Existing keys keep their meaning. (Amended
2026-12-05: the agent and its profile are the shipped `harness` settings,
not a new `command` and `env`.)

```toml
[agent]
harness = "claude"        # shipped (UPR-178): which agent; the harness table has its words
harness_command = ""      # shipped: the words of a `custom` agent, [agent] only
harness_profile = ""      # shipped: the folder the agent keeps its account in
terminal = "embedded"     # "embedded" | "command" (plan a); "cmux" arrives with plan b
worktree = "git"          # "git" | "command" | "none"
worktree_dir = "../{repo}-worktrees"   # for "git"; relative to the repository
worktree_command = ""     # for "command"
setup = ""                # run in the new worktree before the agent
# handoff / agents / show: as today, used when terminal = "command"

[teams.ENG]
repositories = ["~/dev/acme-app", "~/dev/acme-infra"]   # the first is the default

[workspaces."~/dev/acme-app"]         # the existing per-directory table
harness = "codex"                     # shipped: this repository's agent
harness_profile = "~/.codex-acme"     # shipped: this repository's account
setup = "pnpm install"                # any new [agent] key above may be set here
```

Rules:

- **The agent** is `harness`, shipped by UPR-178: one of nine known agents
  or `custom`, with the words between the program and the prompt taken from
  linear-tui's harness table, so nothing in it is shell text. It has no
  default. **(Amended, my call.)** The picker this design had for the first
  `g h` is dropped: with no `harness`, a built-in hand-off is refused, and
  the refusal names `agent.harness` and the Settings screen (`g s`), in the
  TUI and on the command line alike. See "Amended 2026-12-05", item 3.
- **`agent.terminal`**, when not set, is `command` if a `handoff` command is
  set and `embedded` otherwise **(my call)**. So a config written before
  this work behaves as it did, and `config list` shows which rule gave the
  value. On a build without the embedded terminal an `embedded` hand-off is
  refused with that build's existing message (`NO_TERMINAL`). It is not
  switched to something else.
- **`agent.cmux`** (plan b) is the `cmux` program, default `cmux` (found on
  `PATH`). A full path may be given, since an app started outside a shell
  often has no `cmux` on its `PATH`.
- **`agents` and `show` commands** are honoured whatever the terminal is, as
  today: agents from a command, from herdr, and from the embedded host are
  one list.
- **`agent.worktree`** defaults to `git`.
- **The profile** is `harness_profile`, shipped by UPR-178, in place of the
  `env` table this design had **(amended)**. linear-tui sets it in the
  chosen agent's own variable (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, ...) for
  the agent only, with the shipped rules: it needs `harness`, it must be a
  full path or start with `~/`, and it must exist.
- **Whose entry applies (my call).** `terminal`, `handoff`, `agents`, and
  `show` are read as today: from the entry for the directory linear-tui
  runs in, then `[agent]`. Every other key (`harness`, `harness_profile`,
  `worktree`, `worktree_dir`, `worktree_command`, `setup`) is read from the
  entry for the repository the hand-off chose, then `[agent]`.
  `harness_command` is read from `[agent]` only, as shipped. In `command`
  mode `[teams]` is not consulted: the command runs in the directory
  linear-tui runs in, with `LINEAR_TUI_WORKSPACE` and the agent variables
  as today.
- **Which repository.** The issue's team key is looked up in `[teams]`. If
  the directory linear-tui runs in is one of the team's repositories, that
  one is used; otherwise the first. A team with no entry uses the repository
  linear-tui runs in **(my call)**; when that is not a git repository the
  hand-off is refused, naming `[teams.<KEY>]`.

### What a hand-off does

The use case `agent::hand_off` keeps every rule it has. It gains these, each
with a test:

1. Before anything is changed, the hand-off is refused when: no agent
   (`harness`) is set; the repository is not a git repository; the agent's
   program (from the harness table, or the first word of
   `harness_command`) is not on `PATH`; a worktree for the issue already
   exists in that repository (a worktree path other than the repository's
   own matching `[-/]<identifier>(-|$)`, any case); or, for
   `worktree = "git"`, the issue's branch already exists. **(Amended, my
   calls.)** Also refused: for `git`, an issue Linear gave no branch name, a
   repository with no remote, one with several remotes none of which is
   `origin`, and a remote whose default branch is not known locally
   (`refs/remotes/<remote>/HEAD`); for `command`, no `worktree_command`; and
   a build without the embedded terminal (`NO_TERMINAL`). The checks that
   need the disk are made by a first round trip that looks at the
   repository; the use case judges what it found, so every refusal is still
   a rule of `agent::hand_off` with its own test.
2. The terminal is opened in the repository, running the **launcher** (below).
   The hand-off has started once the terminal is open, as today: the issue is
   then assigned and moved by the existing `handed_off` rules.
3. `terminal = "command"` runs today's `handoff` command exactly as today.
   None of the new settings apply to it except that it is still handed the
   same `LINEAR_TUI_*` variables.

### The launcher

A hidden command, `linear-tui agent launch`, run inside the agent's terminal
so that everything slow or failing is visible there. **(Amended, my call.)**
It is run as `linear-tui agent launch <launch file> -- <agent words>`: the
issue, the repository, the prompt, and the resolved settings are in a
private launch file under the state directory, which it deletes once read;
the agent's words come from the harness table and sit after `--` on its
command line, so the host names the agent by them. In order:

1. **Make the worktree.**
   - `git`: `git fetch` the remote, then
     `git worktree add --no-track -b <branch> <worktree_dir>/<slug> <remote>/<default branch>`
     **(amended: `--no-track`, my call, so the new branch does not track
     the default branch and a bare `git push` cannot land on it)**. The
     default branch is `refs/remotes/<remote>/HEAD`, read when the
     repository was looked at; it is never guessed.
     `<branch>` is Linear's branch name for the issue. `<slug>` is the branch
     name after its last `/`, cut to 48 characters. `{repo}` in
     `worktree_dir` is the repository directory's name.
   - `command`: run `worktree_command` with `sh -c` in the repository, with
     `LINEAR_TUI_ISSUE`, `LINEAR_TUI_BRANCH`, `LINEAR_TUI_TITLE`, and
     `LINEAR_TUI_SLUG` set. The worktree is the one entry of
     `git worktree list` that was not there before. None or several is a
     failure.
   - `none`: the agent works in the repository itself.
2. **Run `setup`** in the worktree, when set, with `sh -c` and the same four
   `LINEAR_TUI_*` variables as `worktree_command`.
3. **Start the agent** there, replacing the launcher, with the prompt as its
   last argument and `harness_profile` in the agent's own variable. When a
   worktree is made, the prompt ends with: "This worktree is the checkout
   for this issue. Do not create another." (Amended: the use case writes
   that line, since it knows the worktree setting.)
4. The launch file, which holds the prompt, is deleted once read.

If a step fails, the launcher prints which step and why, starts nothing
after it, and exits with a failure. In cmux it then starts the user's shell
in place of exiting, so the message stays on screen **(my call)**; the
embedded host already keeps a finished agent's last screen. A worktree already made is left in
place and named in the message **(my call)**: it may hold a half-finished
install the user wants to look at.

### Where the agent appears

- **`embedded`**: the host from UPR-168. Listing and stopping use that
  work's commands. The hand-off opens the agent's pane, so a launcher that
  fails is seen **(my call)**. An agent started this way is named after the
  agent command, not after the launcher, in `agent list` and in the rows.
  **(Amended against the pane as built, PR #14, my calls.)** The hand-off
  starts the host itself, as `agent start` does, running linear-tui's own
  program (`agent launch <launch file> -- <agent words>`) in the
  repository; it does not run `linear-tui` from `PATH`. The pane opens only
  when a person asked for the hand-off: one asked through the control
  channel starts the agent and leaves the keys where they are, since the
  control channel never moves the keys into a pane. A hand-off from the
  command line starts the host and opens nothing. A `--headless` instance
  holds the hand-off, as it holds today's. On a terminal under 120 columns
  the pane covers the board, as built. When the launcher fails, the pane's
  title says the agent exited, the keys go back to the board, and the host
  keeps the last screen for 10 minutes, as built.
- **`cmux`**: what the three example scripts do today, done by the app:
  open a workspace named after the issue running the launcher, then dock
  it beside linear-tui at once when linear-tui runs in a cmux terminal (as
  the user's own script does); list agents from `cmux tree --all --json`;
  `g w` docks an agent and sends back the one docked before. The scripts in `examples/handoff/` are
  the reference for the exact `cmux` calls. `jq` is no longer needed. When
  `cmux` is not on `PATH` the hand-off is refused, saying so.
- **`command`**: today's three command strings.

herdr is not a choice here: it lists and focuses agents through its plugin
today, and has no hand-off of its own. Inside herdr the user picks one of
the three.

### The settings screen

A new screen, opened with `g s` (Linear's own key for settings) and from the
command palette as "Settings".

```
 Settings                                              ~/…/linear-tui/config.toml
┌ General ─────┐  Agent to run          claude
│ Appearance   │  Where agents appear   Embedded terminal
│▸Agents       │  Worktree              git worktree
│ Repositories │  Worktree folder       ../{repo}-worktrees
│              │  Setup command         (none)
│              │  Let agents control    on
│              │
│              │  Each new issue gets its own worktree and branch, made
│              │  from the repository's default branch.
└──────────────┘
 ↑↓ move   enter change   tab section   esc back
```

- **General**: default team, issues per page, grouping.
- **Appearance**: theme, sidebar, sidebar width.
- **Agents**: the `[agent]` keys above, and `control`.
- **Repositories**: one row per team the app holds (and per team the file
  has an entry for), showing its repositories; Enter on a team edits its
  list, typed as paths separated by commas. **(Amended, my call.)** A
  repository's own agent, profile, worktree, and setup are rows of the
  existing "This directory" section for the directory linear-tui runs in,
  and `linear-tui config set workspaces."<path>".<key>` for any other; a
  list of every repository's rows is left for later.
- A row with a few choices opens a picker. A row of text opens a one-line
  field. On/off rows flip with Enter or Space.
- A change is checked, applied to the running app, and written to the file
  at once. There is no Save step. A value that fails its check is refused in
  the field with the reason, and nothing is written.
- The line under the rows explains the row under the cursor.
- Rows that only matter for another choice are hidden (no "Worktree folder"
  when the worktree is a command).
- Sign-in is not shown. The file's path is, top right.

### Writing the file

Only the key that changed is rewritten, with `toml_edit`, so comments, order,
and unknown keys survive. The file stays owner-only. The two existing callers
of `Config::save` (sign-in setup) move to the same writer. If the file
changed on disk since it was read, the change is refused and the user is
told to reopen the screen **(my call)**.

### Use cases and the command line

A new aggregate, `src/core/usecase/settings.rs`:

- `settings::change`: one setting, one value, checked against that setting's
  rule. Covers every row of the screen.
- `settings::list`: every setting, its value, and where the value comes from
  (the file, a repository entry, or the default).

Command line, as the project requires for every use case:

- `linear-tui config list [--json]`
- `linear-tui config get <key>`
- `linear-tui config set <key> <value>` and `config unset <key>`

Keys are the file's dotted paths (`agent.terminal`, `teams.ENG.repositories`).
`auth.*` is not listed, read, or written by these commands or the screen
**(my call)**: an agent that runs `config list` must not be handed the API
key.

### Documentation

`docs/configuration.md` and `docs/agents.md` are rewritten around the
built-in hand-off. The recipes in `examples/handoff/` stay, described as the
way to do something the settings cannot.

## Order of work

1. Merge the agent host branch (UPR-168, plan 1). Done.
2. The embedded pane (UPR-168, plan 2). Done (PR #14).
3. This design, in two plans: (a) settings, the launcher, and the embedded
   and command terminals (UPR-187); (b) cmux. The settings screen shipped
   first (UPR-169, plan 1) and the agent setting after it (UPR-178).
4. Rename to Lineup and releases (separate issue).

## Left to the builder

- The layout of the settings rows in code, and how the screen reuses the
  existing popup and input widgets.
- How resolved settings reach the launcher (environment or a file), as long
  as no value is spliced into shell text.
- The exact `git` calls for finding the default remote and its default
  branch, as long as a repository with no remote is refused with a clear
  reason.
- How the known agents are probed on `PATH`.

## Risks, gaps, elevation

**Risks**
- An agent that does not take its prompt as a last argument cannot be used
  without `terminal = "command"`. The four known agents all accept one.
- `toml_edit` writes and the serde reader must agree on every key; a test
  must round-trip each setting through both.
- The issue is assigned and moved once the terminal opens, before the
  worktree exists. A failed worktree leaves the issue "In Progress" with no
  agent. This matches today's slow path, and the terminal says what failed.

**Gaps**
- No cleanup of worktrees for finished issues.
- A team whose issues belong in different repositories by label or project
  is not covered; the first repository is used.
- cmux reports no working or waiting state, as today.
- (Amended.) No per-repository environment besides the agent's profile
  folder: another tool's variable needs a wrapper script (a `custom`
  agent) or the repository's own environment tool.

**Elevation**
- A first-run tour that opens Settings on the Agents section after sign-in.
- (Amended.) The "no coding agent is set" refusal opens Settings on the
  "Coding agent" row in the TUI.
- A "Test hand-off" row that runs the checks without starting an agent.
- Removing a worktree when its issue is completed.

## Calls the author made

1. The audience is any developer, so nothing personal is a default.
2. `agent.command` has no default; the first hand-off asks. (Amended
   2026-12-05: the agent is the shipped `harness`, still with no default;
   the first hand-off is refused, naming it, instead of asking.)
3. A team with no entry uses the repository linear-tui runs in.
4. The Claude profile becomes a general `env` table on a repository.
   (Amended 2026-12-05: it is the shipped `harness_profile`; no `env`.)
5. The worktree, setup, and agent all run inside the agent's terminal.
6. A failed step leaves a made worktree in place.
7. herdr is not a place agents appear.
8. Changes save at once; a file changed on disk refuses the write.
9. Sign-in and keybindings are not in the screen.
10. The rename and release pipeline are a separate issue.
11. With no `terminal` set, an existing `handoff` command keeps being used.
12. In `command` mode nothing new applies: no `[teams]`, same directory.
13. cmux is found through a setting (`agent.cmux`), not by looking in known
    install folders.
14. A failed launcher in cmux leaves a shell open; the embedded hand-off
    opens the pane.
15. `auth.*` is out of reach of `config` commands and the screen.

## Amended 2026-12-05

Written before UPR-178 shipped `[agent] harness`, `harness_command` and
`harness_profile` (each but `harness_command` settable per repository), and
before the agent's pane (PR #14) merged. One rule governs the changes: build
on the shipped settings, never add a second way to say the same thing. Each
change, and why:

1. **`agent.command` is `harness` (+ `harness_command`).** The shipped
   setting already names the agent, per repository, and its table holds the
   words before the prompt. A second free-text command would be a second
   way to say it, and shell text where the table has none.
2. **The `env` table is dropped for `harness_profile`.** The one need the
   design gave for `env` was a Claude profile per repository, which
   `harness_profile` meets for every agent with a profile variable. No other
   need was found in the personal scripts. What it does not meet (a
   variable for another tool, such as a per-client `GH_CONFIG_DIR`) is left
   to a wrapper script as a `custom` agent, or to the repository's own
   environment tool, and is listed under Gaps. (My call.)
3. **No picker on the first `g h` (my call).** `harness` deliberately has no
   default (a default would override an exported `LINEAR_TUI_AGENT` in
   command mode). A picker would be a second way to set it, and would have
   to probe `PATH` and write the file from a popup the screen already has.
   With no `harness`, a built-in hand-off is refused naming
   `agent.harness` and the Settings screen. Opening Settings on that row
   from the refusal is listed under Elevation.
4. **`terminal` is `embedded` or `command` in plan (a).** `cmux`, and
   `agent.cmux`, arrive with plan (b); until then a `cmux` value fails the
   load like any value off a choice's list.
5. **Whose entry applies** lists the shipped keys: `harness` and
   `harness_profile` follow the chosen repository; `harness_command` stays
   in `[agent]` only, as shipped.
6. **More refusals before anything changes (my calls):** an issue with no
   branch name, a repository with no remote, several remotes and none
   `origin`, a remote whose default branch is not known locally,
   `worktree = "command"` with no `worktree_command`, and a build without
   the embedded terminal. Each would otherwise move the issue to a started
   state and then fail in the terminal. The repository's own worktree never
   counts as the issue's.
7. **Looking at the repository is a round trip (my call).** The core does
   no I/O, so `agent::hand_off` first asks for the repository to be looked
   at (is it git, its worktrees, remotes, the branch, the program on
   `PATH`), and is called again with what was found. Every refusal stays a
   rule of `hand_off`, tested one by one.
8. **The launcher takes a launch file and the agent's words (my call).**
   Resolved settings and the prompt go in a private file the launcher
   deletes once read (no value is spliced into shell text); the agent's
   words follow `--` on its command line, so the host, whose hello cannot
   change shape, names the agent by them. `git worktree add` gets
   `--no-track`; the default branch is read, never guessed; the prompt's
   last line is written by the use case.
9. **The embedded terminal, checked against the pane as built.** The
   hand-off starts the host directly with linear-tui's own program; the pane
   opens only for a person (never through the control channel), not from
   the command line, and not in a headless instance, which holds the
   hand-off. A failed launcher shows in the pane as an exited agent whose
   last screen the host keeps for 10 minutes.
10. **`[teams.<KEY>] repositories` is a list setting (my call).** Typed as
    paths separated by commas in the screen and in `config set`; each path
    full or from `~/`; keys upper-case letters and digits, as Linear's are.
11. **Unset `terminal` on a build without the embedded terminal** (and on
    Windows) now refuses with `NO_TERMINAL` where it said "No hand-off
    command is set" before. This is the design's own rule (never switched
    silently); stated here because it changes what a `cargo install` user
    sees first. `config list` shows which rule gave `terminal` its value.
12. **The Repositories section** edits each team's list; a repository's own
    rows stay in "This directory" and `config set` (my call).

## Amended 2026-12-05 (cmux)

Written for plan (b), UPR-188: [cmux as a built-in place for
agents](../plans/2026-12-05-builtin-cmux.md), against the code as built by
plan (a) and the cmux CLI 0.65.2 (`cmux --help` and each subcommand's
`--help`). The rule of the first amendment holds: build on what shipped,
never a second way to say the same thing. Each change, and why:

1. **The workspace's command is shell text, kept free of any Linear value
   (my call).** `cmux new-workspace` takes the new terminal's command only
   as text (`--command <text>`, "Run this as the new terminal's initial
   command"; `cmux.sh` hands it quoted shell text). No flag takes an
   argument vector, so "no value is spliced into shell text" cannot hold
   for that one argument. What it holds is fixed: linear-tui's own program,
   `agent launch --keep-open`, the launch file's path, `--`, and the
   agent's words (from the harness table, or the plain words of
   `harness_command`). Each is single-quoted by one pure function of the
   core, which refuses a word holding `'`, `\` or a control character, so
   the text reads back as the same words in `sh`, `bash`, `zsh` and `fish`.
   The issue's title, branch and prompt travel in the launch file only. The
   identifier reaches cmux as the argument of `--name`, and only once it
   reads as an identifier (`ENG-42`). cmux itself is always run with an
   argument vector, never through a shell.
2. **A failed launcher in cmux keeps its terminal open (my call on how).**
   The launcher takes `--keep-open` (`agent launch --keep-open <file> --
   <agent words>`). On a failure it prints the step and the reason as
   before, then replaces itself with the user's `$SHELL` in the worktree
   it left (else the repository), so the message stays on screen and the
   worktree can be looked at. With no `$SHELL` it says so and waits for
   Enter. The embedded terminal never passes the flag: its host keeps the
   last screen already.
3. **"cmux is not on PATH" becomes "`agent.cmux` names no program linear-tui
   can run" (amended).** `agent.cmux` is either a name found on linear-tui's
   own `PATH` or a full path (`/` or `~/`). It is looked for in the same
   round trip that looks for the agent's program, before anything changes,
   and the refusal names `agent.cmux`. `agent.cmux` is set in `[agent]`
   only **(my call)**: the cmux program belongs to the machine, not to a
   repository.
4. **Docking at once is for a person, and only in cmux (my call).** The new
   workspace is docked beside linear-tui when a person pressed `g h` in the
   TUI and linear-tui runs in a cmux terminal (its terminal is found in
   `cmux tree` by its tty, as `cmux-show.sh` finds it). A hand-off asked
   through the control channel, or from the command line, opens the
   workspace and docks nothing: the control channel never docks, focuses,
   or sends keys to an agent's terminal. Once `new-workspace` has
   succeeded the hand-off has started; a dock that then cannot be done does
   not fail it, and the status line says why the workspace stayed where it
   opened.
5. **`g w` docks through the same rules as the hand-off.** It docks the
   issue's cmux agent beside linear-tui and sends back the one docked
   before; on an agent already beside linear-tui it sends it back to a
   workspace named after its issue. The calls are `cmux-show.sh`'s
   (`join-pane`, `split-off`, `break-pane`, `rename-workspace`,
   `close-workspace`). The agent docked before is the cmux agent found in
   linear-tui's own workspace, read from the tree at that moment, not a
   state file as `cmux-show.sh` keeps **(my call)**. `g w` asked through
   the control channel is refused, as it is for the embedded pane.
   **(Amended 2026-12-06, after review.)** Reading "the agent docked
   before" from the tree moved terminals linear-tui never docked: a split
   the user placed beside linear-tui by hand, and linear-tui's own surface
   when an agent shared its tty. linear-tui now sends back only what it
   docked itself in this run, kept in the app's state as plain data (no
   file), and only while a fresh tree still shows it in linear-tui's
   workspace; after a restart nothing is sent back until linear-tui docks
   something. The terminal on linear-tui's own tty is never listed and a
   dock of it is refused. The workspace an agent left is closed only when a
   fresh tree shows it empty, never on an assumption of what cmux refuses.
6. **Which agents are listed (my call).** The cmux agents are listed while
   the `terminal` of the directory linear-tui runs in is `cmux`, every 10
   seconds and after a hand-off or a `g w`, as an `agents` command is. They
   join the hosted, herdr and command agents in one list, before the
   command's, so an `agents` recipe left set beside `terminal = "cmux"`
   does not take `g w` from the built-in dock. A process is an agent by
   the rule `cmux-agents.sh` ships, written once in the core; an agent is
   on the issue its checkout's branch names, as there.
7. **Windows.** The settings load and save everywhere; a cmux hand-off,
   listing, or dock on a system without Unix processes is refused, saying
   so. cmux support needs neither the embedded terminal nor its feature.

Calls added to the list above: 16. The workspace's command text holds only
linear-tui's own words. 17. `agent launch --keep-open`. 18. `agent.cmux`
in `[agent]` only. 19. Docking at once only for a person in a cmux
terminal; a failed dock never fails the hand-off. 20. The agent docked
before is read from the tree, not a state file. 21. The built-in cmux
agents come before a command's in the list.
