# Lineup: built-in hand-off and a settings screen

Status: approved 2026-12-02.
Issue: [UPR-169](https://linear.app/uprys/issue/UPR-169/lineup-built-in-hand-off-and-a-settings-screen).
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
| Which agent to run | `LINEAR_TUI_AGENT`, default `claude` | `agent.command` |
| Extra environment for the agent (a Claude profile) | chosen by repository path inside the script | `env` on a repository |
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

New keys in `config.toml`. Existing keys keep their meaning.

```toml
[agent]
command = "claude"        # what to run; the prompt is added as its last argument
terminal = "embedded"     # "embedded" | "cmux" | "command"
worktree = "git"          # "git" | "command" | "none"
worktree_dir = "../{repo}-worktrees"   # for "git"; relative to the repository
worktree_command = ""     # for "command"
setup = ""                # run in the new worktree before the agent
# handoff / agents / show: as today, used when terminal = "command"

[teams.ENG]
repositories = ["~/dev/app", "~/dev/app-infra"]   # the first is the default

[workspaces."~/dev/app"]              # the existing per-directory table
env = { CLAUDE_CONFIG_DIR = "~/.claude-work" }
command = "codex"                     # any [agent] key above may be set here
setup = "pnpm install"
```

Rules:

- **`agent.command`** has no default **(my call)**. The first `g h` without
  one opens a picker listing the known agents found on `PATH` (`claude`,
  `codex`, `gemini`, `opencode`) and "another command". The choice is saved.
  From the command line the hand-off is refused, naming the setting. The
  command is shell text; the prompt is added as one quoted last argument.
- **`agent.terminal`**, when not set, is `command` if a `handoff` command is
  set and `embedded` otherwise **(my call)**. So a config written before
  this work behaves as it did, and `config list` shows which rule gave the
  value. On a build without the embedded terminal an `embedded` hand-off is
  refused with that build's existing message (`NO_TERMINAL`). It is not
  switched to something else.
- **`agent.cmux`** is the `cmux` program, default `cmux` (found on `PATH`).
  A full path may be given, since an app started outside a shell often has
  no `cmux` on its `PATH`.
- **`agents` and `show` commands** are honoured whatever the terminal is, as
  today: agents from a command, from herdr, and from the embedded host are
  one list.
- **`agent.worktree`** defaults to `git`.
- **`env`** values may start with `~/`. They are set for the agent and for
  `setup` and `worktree_command`, on top of the inherited environment.
- **Whose entry applies (my call).** `terminal`, `handoff`, `agents`, and
  `show` are read as today: from the entry for the directory linear-tui
  runs in, then `[agent]`. Every other key (`command`, `env`, `worktree`,
  `worktree_dir`, `worktree_command`, `setup`) is read from the entry for
  the repository the hand-off chose, then `[agent]`. In `command` mode
  `[teams]` is not consulted: the command runs in the directory linear-tui
  runs in, with `LINEAR_TUI_WORKSPACE` as today.
- **Which repository.** The issue's team key is looked up in `[teams]`. If
  the directory linear-tui runs in is one of the team's repositories, that
  one is used; otherwise the first. A team with no entry uses the repository
  linear-tui runs in **(my call)**; when that is not a git repository the
  hand-off is refused, naming `[teams.<KEY>]`.

### What a hand-off does

The use case `agent::hand_off` keeps every rule it has. It gains these, each
with a test:

1. Before anything is changed, the hand-off is refused when: no agent command
   is set; the repository is not a git repository; the agent command's first
   word is not on `PATH`; a worktree for the issue already exists in that
   repository (a worktree path matching `[-/]<identifier>(-|$)`, any case);
   or, for `worktree = "git"`, the issue's branch already exists.
2. The terminal is opened in the repository, running the **launcher** (below).
   The hand-off has started once the terminal is open, as today: the issue is
   then assigned and moved by the existing `handed_off` rules.
3. `terminal = "command"` runs today's `handoff` command exactly as today.
   None of the new settings apply to it except that it is still handed the
   same `LINEAR_TUI_*` variables.

### The launcher

A hidden command, `linear-tui agent launch`, run inside the agent's terminal
so that everything slow or failing is visible there. It is handed the issue,
the repository, the prompt file, and the resolved settings in its
environment. In order:

1. **Make the worktree.**
   - `git`: `git fetch` the default remote, then
     `git worktree add <worktree_dir>/<slug> -b <branch> <remote default branch>`.
     `<branch>` is Linear's branch name for the issue. `<slug>` is the branch
     name after its last `/`, cut to 48 characters. `{repo}` in
     `worktree_dir` is the repository directory's name.
   - `command`: run `worktree_command` with `sh -c` in the repository, with
     `LINEAR_TUI_ISSUE`, `LINEAR_TUI_BRANCH`, `LINEAR_TUI_TITLE`, and
     `LINEAR_TUI_SLUG` set. The worktree is the one entry of
     `git worktree list` that was not there before. None or several is a
     failure.
   - `none`: the agent works in the repository itself.
2. **Run `setup`** in the worktree, when set.
3. **Start the agent** there, replacing the launcher, with the prompt as its
   last argument. When a worktree was made, the prompt ends with: "This
   worktree is the checkout for this issue. Do not create another."
4. The prompt file is deleted once read.

If a step fails, the launcher prints which step and why, starts nothing
after it, and exits with a failure. In cmux it then starts the user's shell
in place of exiting, so the message stays on screen **(my call)**; the
embedded host already keeps a finished agent's last screen. A worktree already made is left in
place and named in the message **(my call)**: it may hold a half-finished
install the user wants to look at.

### Where the agent appears

- **`embedded`**: the host from UPR-168 (`agent start <ISSUE> --cwd <repo>
  -- linear-tui agent launch`). Listing and stopping use that work's
  commands. The hand-off opens the agent's pane, so a launcher that fails is
  seen **(my call)**. This part is planned once the pane (plan 2 of UPR-168)
  has merged, against the pane as built. An agent started this way is named
  after the agent command, not after the launcher, in `agent list` and in
  the rows.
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
- **Repositories**: one row per team the app holds, showing its
  repositories; Enter on a team edits its list. Below, each repository with
  its own `env`, command, and setup.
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

1. Merge the agent host branch (UPR-168, plan 1).
2. The embedded pane (UPR-168, plan 2).
3. This design, in two plans: (a) settings, the launcher, and the embedded
   and command terminals; (b) cmux.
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

**Elevation**
- A first-run tour that opens Settings on the Agents section after sign-in.
- A "Test hand-off" row that runs the checks without starting an agent.
- Removing a worktree when its issue is completed.

## Calls the author made

1. The audience is any developer, so nothing personal is a default.
2. `agent.command` has no default; the first hand-off asks.
3. A team with no entry uses the repository linear-tui runs in.
4. The Claude profile becomes a general `env` table on a repository.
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
