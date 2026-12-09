# Configuration

Lineup works without configuration. Settings live in
`~/.config/lineup/config.toml` (on macOS,
`~/Library/Application Support/lineup/config.toml`); `lineup paths`
prints where. A key the file does not understand, or a value out of range, is
reported in a popup when Lineup starts rather than silently ignored.

Most settings can be changed from inside Lineup (`g s` opens Settings) or
from the command line (`lineup config set ui.theme light`;
`lineup config list` shows them all, see [cli.md](cli.md)). Either way the
change goes into this file, and the file can still be edited by hand.

```toml
[auth]
# OAuth tokens are managed automatically via `lineup auth login`.
# api_key = "lin_api_xxxxx"            # a personal API key instead
# oauth_client_id = "..."              # your own Linear application
# oauth_client_secret = "..."          # optional, PKCE does not require one

[ui]
default_team = "Core"
items_per_page = 50
theme = "default"
sidebar = true
sidebar_width = 26
group_by = "status"

[agent]
control = true                          # let agents work a running lineup
# leave_key = "ctrl+\\"                  # moves the keys between an agent's pane and lineup
# harness = "claude"                    # the coding agent a hand-off starts
# harness_command = "mytool --chat"     # the command, when harness = "custom"
# harness_profile = "~/.claude-acme"    # the folder the agent keeps its account in
# terminal = "embedded"                 # where `g h` starts the agent: "embedded", "command" or "cmux"
# cmux = "cmux"                         # the cmux program, for terminal = "cmux"
# worktree = "git"                      # the agent's checkout: "git", "command" or "none"
# worktree_dir = "../{repo}-worktrees"  # where a git worktree is made
# worktree_command = "path/to/new-worktree.sh"  # makes the worktree, for worktree = "command"
# setup = "pnpm install"                # run in the new worktree before the agent
# handoff = "path/to/cmux.sh"           # the command `g h` runs, for terminal = "command"
# agents = "path/to/cmux-agents.sh"     # lists the agents at work, outside herdr
# show = "path/to/cmux-show.sh"         # the command `g w` runs, outside herdr

# The repositories a team's issues are worked in; the first is the default.
[teams.ENG]
repositories = ["~/dev/acme-app", "~/dev/acme-infra"]

# Always open on a team in one directory, instead of where you left off there.
[workspaces."~/dev/storefront"]
team = "WEB"
# harness = "codex"                     # this repository's own coding agent
# harness_profile = "~/.codex-acme"     # this repository's own profile folder
# harness_command = "/Users/you/bin/acme-agent"  # its own custom command
# setup = "pnpm install"                # this repository's own setup, and so on
# handoff = "path/to/cmux.sh"           # this directory's own hand-off command
```

## Settings screen

`g s` (or *Settings* in the `Ctrl+K` palette) opens Lineup's settings in
five sections: General, Appearance, Agents, This directory (the settings for
the directory Lineup runs in), and Repositories (each team's
repositories, typed as paths separated by commas; shown once a team is
known). The file's path is top right, and the
help of the setting under the cursor is below the rows. A value drawn dim with
"(default)" after it is the default, not set in the file; "(none)" means the
setting has no value. A value too long for its column ends in `…`, and shows
in full above the help while its row is under the cursor; while you type one,
the field scrolls to keep the cursor in view. A section taller than the
screen scrolls with the cursor.

| Key | Action |
| --- | --- |
| `↑` / `↓`, `j` / `k` | Move between settings |
| `Tab` / `Shift+Tab` | Next / previous section |
| `Enter`, `Space` | Change: flip a switch, pick from a list, or type a value (`Enter` saves, `Esc` gives up) |
| `x`, `Backspace` | Unset, back to the default |
| `Esc`, `q` | Back to where you were |
| `?`, `Ctrl+K` | The help, and the command palette with these actions in it |

A value that does not fit, such as a sidebar width out of range, is refused
with the reason in place of the help, and nothing is written. A saved setting
takes effect at once, except `agent.control`, which waits for the next start.
Changes made quickly one after another are written in turn, and switching
workspace or quitting waits until the last is written. Another program
changing `config.toml` at the same moment (`lineup config set`, a second
Lineup) takes turns with the screen through `config.toml.lock` beside the
file; a change that cannot take its turn within two seconds is refused with
the reason, and nothing is written.
Credentials never appear here: `lineup auth` changes them. The screen
reads the file again each time it opens, so an edit made by hand or with
`lineup config set` shows.

A change rewrites only that setting's line, and no comment is lost. Unsetting
removes the line; a comment beside the value (`theme = "ocean"  # calm`) stays
where the line was, as a comment line of its own.

This directory's settings are those of the entry that applies to the folder
Lineup runs in ([below](#workspacespath)), filed under the path
`config.toml` already spells for it; with no entry that applies, a new one is
made for the repository's root, with your home directory written as `~`.
`lineup config` finds the entry the same way, from any subfolder.

## `[ui]`

| Key | Default | |
| --- | --- | --- |
| `default_team` | the first team | Team to open on, by name or key. |
| `items_per_page` | `50` | Issues fetched per page, `1`–`250` (Linear's maximum). |
| `theme` | `"default"` | `"default"`, `"light"`, or `"ocean"`. |
| `sidebar` | `true` | Show the sidebar. It hides itself on terminals narrower than 100 columns regardless. |
| `sidebar_width` | `26` | Sidebar width in columns, `18`–`48`. |
| `group_by` | `"status"` | How issue lists are grouped at first: `"status"`, `"assignee"`, `"priority"`, `"project"`, or `"none"`. `D` changes it while running. |

### Themes

| Theme | |
| --- | --- |
| `default` | Dark, with cyan accents |
| `light` | Light background, with blue accents |
| `ocean` | Dark blue, with soft colours |

Workflow states, labels, and projects keep the colours your workspace gave them
for each theme.

## `[agent]`

| Key | Default | |
| --- | --- | --- |
| `control` | `true` | Whether a running Lineup takes commands from agents (`lineup tui …`, see [cli.md](cli.md)). It listens on a loopback port only, and a command must carry the token in a file only you can read. `lineup --headless` needs it on. |
| `leave_key` | `"ctrl+\\"` | The key that moves the keys between an agent's pane and Lineup, and closes the pane when it covers the board ([keybindings.md](keybindings.md#in-an-agents-pane)). Spelled as any modifiers (`ctrl`, `alt`, `shift`) and then the key, joined by `+`: one character, or `esc`, `enter`, `tab`, `space`, `backspace`, `delete`, `insert`, `home`, `end`, `pageup`, `pagedown`, `up`, `down`, `left`, `right`, `f1` to `f12`. It needs Ctrl or Alt unless it is a function key, since any other key is typed into the agent, and `shift+pageup` and `shift+pagedown` are kept for scrolling. It cannot be `ctrl+c`, which quits Lineup, nor `ctrl+h` (with any other modifier too), which many terminals send for Backspace, so it would take every Backspace meant for the agent, nor a key a terminal without the kitty keyboard protocol cannot send as itself, which could never leave the pane: `ctrl+m`, `ctrl+i`, `ctrl+[`, `ctrl+enter`, `ctrl+tab`, `ctrl+esc`, `ctrl+backspace`, `ctrl+2`, `ctrl+@`, `ctrl+3`, `ctrl+8`, `ctrl+?`, `ctrl+/`, `alt+esc` and `alt+[`. A value in the file that does not read as such a key stops Lineup at launch with an error naming `agent.leave_key`; `lineup config set agent.leave_key f12` or `config unset agent.leave_key` repairs the file. A terminal without the kitty keyboard protocol sends `Ctrl+\` as `Ctrl+4`, so with this leave key Lineup also reads `Ctrl+4` as it (and `Ctrl+5`, `Ctrl+6`, `Ctrl+7` for `ctrl+]`, `ctrl+^`, `ctrl+_`; not the other way round). Only a build with the embedded terminal shows a pane, but the value is checked in every build. |
| `terminal` | the rule | Where `g` `h` and `lineup issue handoff` start the agent: `"embedded"`, Lineup's own terminal ([The built-in hand-off](#the-built-in-hand-off)), `"command"`, the `handoff` command ([below](#the-hand-off-command)), or `"cmux"`, a cmux workspace per agent ([In cmux](#in-cmux)). Unset, it is `"command"` when a `handoff` command is set for the directory, else `"embedded"`, never `"cmux"`; `lineup config list` says which rule gave it. Shown as "Where agents start". |
| `cmux` | `"cmux"` | The cmux program, for `terminal = "cmux"`: a name found on the `PATH` Lineup was started with, or a full path (from `/` or `~/`), such as `/Applications/cmux.app/Contents/Resources/bin/cmux`. Set it to the full path when Lineup is started outside a shell (from a launcher or the Dock), which often leaves cmux off its `PATH`. Under `[agent]` only: the cmux program belongs to the machine, not to a repository, so `cmux` in a `[workspaces."<path>"]` entry is warned of as an unknown key. A relative path, several words, or a word starting with `-` is refused. Shown as "cmux program". |
| `worktree` | `"git"` | The checkout a built-in hand-off makes for the agent: `"git"`, a git worktree and branch from the remote's default branch; `"command"`, the one `worktree_command` makes; `"none"`, the repository itself. Shown as "Worktree". |
| `worktree_dir` | `"../{repo}-worktrees"` | Where a git worktree is made, relative to the repository unless a full path or from `~/`; `{repo}` is the repository's folder name. Shown as "Worktree folder". |
| `worktree_command` | unset | For `worktree = "command"`: a shell command run in the repository that adds exactly one worktree. Shown as "Worktree command". |
| `setup` | unset | A shell command run in the new worktree before the agent starts, such as `pnpm install`. Shown as "Setup command". |
| `handoff` | unset | The shell command that starts a coding agent on an issue when `terminal` is `"command"` ([agents.md](agents.md)). A non-blank `handoff` under `[workspaces."<path>"]` wins for that directory. Setting it, with `terminal` unset, keeps today's hand-off. |
| `agents` | unset | Outside herdr, the shell command that lists the agents at work, so issue rows can mark them. It prints JSON in the shape of the herdr plugin's `agents.json` (`{"version":1,"agents":[{"pane":…,"agent":…,"status":…,"issue":"ENG-42"}]}`). Lineup runs it with `sh -c` in the repository when it starts, every 10 seconds, and after a hand-off or `g` `w`; a run gets 5 seconds. A failure, or output that does not parse, counts as no agents and is noted in the log. |
| `show` | unset | Outside herdr, the shell command `g` `w` runs to bring the agent on an issue beside Lineup, or to send it back. It is run like `handoff`, with `LINEUP_ISSUE`, `LINEUP_PANE` (the agent's `pane` from `agents`), and `LINEUP_WORKSPACE`. Unset, `g` `w` is offered only inside herdr. |
| `harness` | unset | The coding agent a hand-off starts: `"claude"`, `"codex"`, `"gemini"`, `"pi"`, `"opencode"`, `"copilot"`, `"goose"`, `"qwen"`, `"droid"`, or `"custom"`. Shown as "Coding agent" in Settings. A built-in hand-off needs it. See [Which coding agent a hand-off starts](#which-coding-agent-a-hand-off-starts). |
| `harness_command` | unset | The command that starts the agent when `harness` is `"custom"`: words separated by spaces, with no quoting. Ignored for any other `harness`. A directory's entry can set its own. Shown as "Custom agent command". |
| `harness_profile` | unset | The folder the agent keeps its account in. It must be a full path or start with `~/`, and it needs `harness` to be set. Shown as "Profile folder". |

### The built-in hand-off

With `terminal = "embedded"` (the default when no `handoff` command is set),
`g` `h` on an issue starts its coding agent in Lineup's own terminal, with
no script of yours:

1. **The repository.** The issue's team is the part of its identifier before
   the last `-` (`ENG` for `ENG-42`). When `[teams.ENG] repositories` lists
   the repository Lineup runs in, that one is used; otherwise the first
   in the list. A team with no list works in the repository Lineup runs
   in.
2. **A look first.** Before anything changes, Lineup looks at the
   repository: whether it is git, its worktrees and remotes, whether the
   issue's branch is there, and whether the agent's program is on `PATH`.
   Nothing is fetched. What it finds can refuse the hand-off (the table
   below), and then Linear is not changed.
3. **The agent's terminal.** Lineup starts a hosted agent, as
   `lineup agent start` does, running its own launcher in the repository.
   The issue is then picked up (assigned to you, moved to a started state),
   and the agent's pane opens.
4. **The worktree.** The launcher makes the agent's checkout, as `worktree`
   says: `git` fetches the remote, then runs
   `git worktree add --no-track -b <branch> <worktree_dir>/<slug> <remote>/<default branch>`.
   `<branch>` is Linear's branch name for the issue; `<slug>` is that name
   after its last `/`, cut to 48 characters. The remote is the only one, or
   `origin` among several, and its default branch is
   `refs/remotes/<remote>/HEAD` as the repository already knows it.
   `--no-track` keeps a bare `git push` from landing on the default branch.
   `command` runs `worktree_command` with `sh -c` in the repository; the
   worktree is the one entry of `git worktree list` that was not there
   before, and none or several is a failure. `none` works in the repository
   itself.
5. **Setup.** `setup`, when set, runs with `sh -c` in the worktree, its
   output in the pane.
6. **The agent** replaces the launcher in the worktree, with the first message
   as its last argument and the profile folder in its own variable. When a
   worktree was made, the message ends: "This worktree is the checkout for
   this issue. Do not create another."

`worktree_command` and `setup` are your own shell text. They are told the issue
in `LINEUP_ISSUE`, `LINEUP_BRANCH`, `LINEUP_TITLE` and
`LINEUP_SLUG`; no value is ever spliced into their text. The agent itself
is never run through a shell: its words come from the table
[below](#which-coding-agent-a-hand-off-starts), or the plain words of
`harness_command`. The profile variable reaches the agent only, not `setup`
or `worktree_command`. A worktree command must add exactly one worktree, for
example:

```sh
git worktree add "../acme-app-worktrees/$LINEUP_SLUG" -b "$LINEUP_BRANCH"
```

**Whose entry applies.** `terminal`, `handoff`, `agents` and `show` are read
for the directory Lineup runs in: its `[workspaces."<path>"]` entry, then
`[agent]`. `harness`, `harness_command`, `harness_profile`, `worktree`,
`worktree_dir`, `worktree_command` and `setup` are read for the repository the
hand-off chose:
that repository's own entry, then `[agent]`, key by key. When it chose the
repository Lineup runs in, that entry is the one that applies to the
folder Lineup runs in, as "This directory" in Settings shows it (a
subfolder's own entry wins over the root's); for any other repository, it is
the entry of that repository's root. So, run from anywhere, a hand-off of an `ENG` issue
to `~/dev/acme-app` takes `[workspaces."~/dev/acme-app"] harness_profile =
"~/.claude-acme"`.

**Refused before anything changes.** Each refusal names what to fix:

| Refused when | What to change |
| --- | --- |
| The build has no embedded terminal | On Linux or macOS, install a release binary newer than 0.13.1 or build with `--features agent-terminal` ([agents.md](agents.md#install-with-the-embedded-terminal)); or set `terminal = "cmux"`, or `terminal = "command"` with a `handoff` command |
| No coding agent is set | `agent.harness` (Agents in Settings) |
| `harness = "custom"` with no `harness_command` | `agent.harness_command`, or the repository's own `harness_command` |
| A profile folder for an agent with no profile variable | Unset `harness_profile` |
| `worktree = "git"` and Linear gave the issue no branch name | `agent.worktree` to `command` or `none` |
| `worktree = "git"` and Linear's branch name is not one git can make (by `git check-ref-format --branch`) | `agent.worktree` to `command` or `none` |
| `worktree = "command"` and no `worktree_command` | `agent.worktree_command` |
| The repository is not a git repository | `teams.<KEY>.repositories` (named when the team has no list) |
| The folder is inside another git repository, not one of its own (the refusal names that repository) | `teams.<KEY>.repositories`, to the repository's top folder |
| The repository is bare | `teams.<KEY>.repositories`, to a clone or one of its worktrees |
| git will not work in the repository, as someone else owns it ("dubious ownership") | git's `safe.directory`, or the folder's owner |
| The agent's program is a relative path (`./bin/agent`), which would run from the worktree | `harness_command` with a full path, or a name on `PATH` |
| The agent's program is not on `PATH` | Install it, or put its folder on the `PATH` Lineup was started with |
| `terminal = "cmux"` and the cmux program is not found (on `PATH`, or at the path given) | `agent.cmux`, to cmux's full path |
| `terminal = "cmux"` and the issue's identifier does not read as one (it names the workspace) | Nothing to set: hand it off with another terminal |
| A worktree of the issue exists (a path holding `-eng-42-`, `/eng-42` and the like, any case; never the repository's own folder) | Remove it, or work in it |
| `worktree = "git"` and the issue's branch exists | Delete or rename the branch |
| `worktree = "git"` and the repository has no remote, or several and none is `origin` | Add a remote, or `agent.worktree` to `command` |
| The remote's default branch is not known locally | Run `git remote set-head <remote> --auto` in the repository |
| The agent's first message would pass 96 KiB (long notes), too long to pass as its argument | Shorten the notes, or `terminal = "command"` |
| An agent already works on the issue | `g` `w` goes to it |

A profile folder that does not exist, is not a folder, or is not a full path
is refused as it is for the hand-off command ([below](#the-profile-folder)),
before the launch file is written.

**When a step fails.** The launcher prints each step as it starts it
(`Making the worktree …`, `Running setup: …`, `Starting claude`), and a step
that fails stops the launch: the pane shows
`lineup: running setup failed: setup ended with exit status 1`, and a
worktree already made is left in place and named (`The worktree … was left
in place.`), since it may hold a half-finished install worth a look. The issue
was already picked up when the agent's terminal started, so it stays assigned
and started; hand it off again once the cause is fixed (remove the worktree
and, for a git worktree, its branch first). The pane says the agent exited,
and its host keeps the last screen for 10 minutes. With no pane open (a
hand-off from the command line or the control channel, or a pane you
closed), the failure still shows: the issue's row is marked `✗` for a failed
launch, not `✓` for an agent that finished, and `lineup agent list`
reads `launch failed (running setup)`, with the reason in `--json`. A step
waiting for input, such as an SSH passphrase on `git fetch` or a prompt of
`setup`, waits in the pane: open it with `g` `w` to answer.

**Where the agent is.** A hand-off from the keyboard opens the agent's pane.
One asked through the control channel (`lineup tui press "g h"`) starts
the agent and opens nothing, as the control channel never moves the keys into
a pane: the status line adds `g w opens its terminal`. `lineup issue
handoff` starts it and opens nothing; `lineup agent list` shows it, named
after the agent (`claude`), not the launcher. A `--headless` instance holds
the hand-off, as it holds the command's.

**It needs the embedded terminal**, which `cargo install` gives with
`--features agent-terminal` on Linux and macOS, and which the Linux and macOS
release binaries of releases after 0.13.1 have
([agents.md](agents.md#install-with-the-embedded-terminal)). A plain `cargo
install`, the Windows release binary, and the release binaries of 0.13.1 and
earlier do not. Without it, and on Windows, a built-in hand-off is refused
with "this build has no embedded terminal, which needs Linux or macOS: install a
Linux or macOS release binary newer than 0.13.1, or build with `--features
agent-terminal`". It is never switched to another terminal. So a config with
no `handoff` and no `terminal`, which handed off nothing before, now says
that in such a build.

Lineup never adds a flag that skips an agent's trust or permission
prompts. An agent that asks to trust a new worktree asks in its pane, where
you answer it; one started through the control channel waits there unseen
until you press `g` `w`.

The launcher's private file (the issue, the resolved settings, and the first
message) is written to `handoff/` in the state directory, readable by you
alone, and the launcher deletes it as soon as it has read it. One left by a
launcher that never ran is deleted with the old prompt files, after a day.
The launcher is `lineup agent launch`, a hidden command for Lineup's
own use.

### In cmux

With `terminal = "cmux"`, `g` `h` does what the cmux recipes in
[examples/handoff](../examples/handoff/README.md) do, with no script and no
`jq`:

- **The hand-off** is the built-in one above, step for step (the look first,
  the same refusals, the launcher making the worktree and running `setup`),
  except where the agent runs: a new cmux workspace named after the issue
  (`ENG-42`), opened in the repository, runs the launcher; the workspace is
  told Lineup's state directory (`LINEUP_STATE_DIR`, as cmux's
  `--env`), so the launcher finds its file whatever set it. No embedded
  terminal is needed, so a `cargo install` build without
  `--features agent-terminal` hands off in cmux too. The cmux program
  (`agent.cmux`) is looked for in the same look as the agent's program, and
  a hand-off is refused, naming `agent.cmux`, when it is not found.
- **Docked at once, for a person.** When you press `g` `h` in Lineup
  running in a cmux terminal, the new workspace is docked to the right of
  Lineup, with the keys left on lineup. Through the control channel
  (`lineup tui press "g h"`) or from the command line
  (`lineup issue handoff`, which prints `The agent runs in the cmux
  workspace ENG-42.`), the workspace opens and nothing is docked: the status
  line adds `g w docks it`. Lineup run in another terminal opens the
  workspace without docking it. A hand-off you pressed that is not docked
  says why (`not docked: Lineup is not running in a cmux terminal`, `not
  docked: cmux did not show the new workspace`, and so on). Only a new
  workspace named after the issue, with one terminal, is docked: one you
  open meanwhile never is. When `new-workspace` does not answer in time,
  Lineup reads the tree again: if the workspace opened, the hand-off
  stands, undocked; if not, it fails; if the tree cannot be read either,
  it fails and says to check cmux before handing off again, and the
  launcher's file is kept (cleared after a day) in case the workspace still
  opens. A dock that fails says so; the hand-off
  stands.
- **A failed step** leaves the workspace open: the launcher prints the step
  and the reason, names a worktree it left in place, then starts your
  `$SHELL` there (in the worktree left, else the repository), so you can look
  at it. With no `$SHELL` it says so and waits for Enter. The issue's row is
  not marked `✗`: the failure shows in the workspace.
- **Which agents are listed.** While the terminal is `cmux`, Lineup reads
  `cmux tree --all --json` every 10 seconds and after a hand-off or `g` `w`,
  and marks an issue's row for each cmux terminal running an agent in a
  checkout whose branch names the issue (`feat/eng-42-fix` is `ENG-42`). A
  process is an agent when its program, or the script `node`, `bun` or
  `deno` runs, is one of the known agents' commands (or a custom agent's
  first word); the rest of its arguments, where the prompt is, are never
  read, so `vim pi` or `env claude` is not an agent. cmux reports no state,
  so every cmux agent reads `unknown`. An `agents` command left set beside
  `terminal = "cmux"` is still run, but a cmux agent comes first on its
  issue. When the listing fails (cmux not answering, a tree Lineup
  cannot read), no cmux agent is marked; the status bar says so once, and
  once more when the listing works again.
- **`g` `w`** on an issue with a cmux agent docks it beside lineup. The
  agent this Lineup docked last goes back first, to a workspace named
  after its issue, but only when cmux's tree still shows it beside
  Lineup: nothing else beside Lineup is ever moved (a split you
  placed there yourself stays), and after Lineup restarts nothing is
  sent back until it has docked something. On an agent already beside
  Lineup, `g` `w` sends it back. Lineup's own terminal is never
  listed or docked, even when an agent shares it (one suspended in the
  shell Lineup runs in). A dock is made within Lineup's own cmux
  window, every move naming it (`--window`): an agent in another window is
  refused, and so is any dock when cmux's tree does not name Lineup's
  window. The agent
  keeps running throughout. The workspace the agent left is closed only when
  cmux's tree, read again after the move, shows it empty; one that still
  holds anything (your editor, another agent, a browser) is left alone. Through the control channel it is refused, as
  for the embedded pane.

`g` `w` in cmux is refused, saying so, when:

| Refused when | What to change |
| --- | --- |
| Lineup is not running in a cmux terminal | Run Lineup in a cmux terminal |
| The agent's terminal is gone | Nothing: the agent's terminal was closed |
| The agent is in another cmux window | Move it to Lineup's window |
| cmux did not say which window Lineup is in | Nothing Lineup can set: report it with your cmux version |
| The terminal is Lineup's own | Nothing: an agent sharing Lineup's terminal is not docked |

cmux is run as a program with its arguments, never through a shell. The one
thing cmux runs as shell text, the workspace's command, holds only
Lineup's own program, fixed words, the launcher's file and the agent's
words, each in single quotes; a path holding a `'`, `\` or a control
character (a home folder named `o'brien`) is refused before cmux runs. The
issue's title, branch and first message travel in the launcher's private
file only. As in Lineup's own terminal, no flag that skips an agent's
trust or permission prompts is ever added: a prompt shows in the workspace.

cmux runs on macOS. On Windows the settings load and save, a cmux hand-off
or dock is refused with "cmux needs a Unix system", and the listing finds no
agents: the status bar says once that "The agents in cmux could not be
listed: cmux needs a Unix system", and the log notes each try.

### The hand-off command

With `terminal = "command"`, or with `handoff` set and `terminal` unset, `g`
`h` runs your own `handoff` command, exactly as before this setting existed.
None of the built-in hand-off's settings apply to it, and `[teams]` is not
consulted: it runs in the directory Lineup runs in. It is the way to do
what the settings cannot, such as opening the agent in a terminal Lineup
does not know.

Lineup runs the command with `sh -c` in the repository's directory, and
gives it the issue in these environment variables. Treat all of them as
untrusted text: a title can contain quotes, `$(...)`, or newlines.

| Variable | |
| --- | --- |
| `LINEUP_ISSUE` | The identifier, such as `ENG-42` |
| `LINEUP_TITLE` | The title |
| `LINEUP_URL` | The issue's linear.app URL |
| `LINEUP_BRANCH` | The branch name Linear suggests |
| `LINEUP_PROMPT_FILE` | Path of the agent's first message, a file only you can read |
| `LINEUP_WORKSPACE` | The repository's path |

The command should return once the agent is started, not when it finishes:
Lineup waits 30 seconds, then stops it and reports that whether a pane
opened is unknown. Exit 0 only when an agent was started. On a non-zero exit
the first line written to stderr is shown and nothing changes in Linear. Its
stdout and stdin are discarded.

Prompt files are written to `handoff/` in the state directory, named after the
issue and the time. Lineup deletes those (and launch files no launcher
took) older than a day each time it starts a hand-off; the command may delete
its own sooner. A recipe for cmux is
in [examples/handoff](../examples/handoff/README.md).

### Which coding agent a hand-off starts

The `harness` setting names the agent. Lineup knows how to start nine, and
a tenth value, `custom`, runs a command you give.

- **Unset** (the default), a built-in hand-off is refused, naming
  `agent.harness`; with the hand-off command, Lineup passes the recipe
  nothing about the agent. The recipe decides: Claude Code, unless you export
  `LINEUP_AGENT`. Settings shows `(none)`, and the row's help line says the
  recipe decides, Claude Code unless you changed it.
- **Once set, it wins.** It beats an exported `LINEUP_AGENT`, and one
  written into the `handoff` line. To go back to the variable, unset the
  setting.
- `harness` under `[workspaces."<path>"]` wins for that directory.
- After a hand-off, the status line and `lineup issue handoff` name the
  agent set here (`ENG-42: handed off to Claude Code`). Unset, they name none,
  since the recipe chose it.

The recipes in [examples/handoff](../examples/handoff/README.md) follow the
setting with no edit. Hand-off command lines you wrote yourself do not: they
need the variables [below](#the-agent-variables).

| Agent | `harness` | Command run, with the prompt | Profile variable | Asks to trust a new directory |
| --- | --- | --- | --- | --- |
| Claude Code | `claude` | `claude "prompt"` | `CLAUDE_CONFIG_DIR` | Yes, in an interactive session |
| Codex | `codex` | `codex "prompt"` | `CODEX_HOME` | Yes, a trust screen, from its source |
| Gemini CLI | `gemini` | `gemini -i "prompt"` | `GEMINI_CLI_HOME` | Yes, a dialog |
| pi | `pi` | `pi "prompt"` | `PI_CODING_AGENT_DIR` | Asks before it trusts a folder's own configuration and extensions (the prompt's wording is not known) |
| OpenCode | `opencode` | `opencode --prompt "prompt"` | none (see below) | No folder prompt found |
| GitHub Copilot CLI | `copilot` | `copilot -i "prompt"` | `COPILOT_HOME` | Yes, for the directory and below |
| Goose | `goose` | `goose run -s -t "prompt"` | `GOOSE_PATH_ROOT` | Not known |
| Qwen Code | `qwen` | `qwen -i "prompt"` | `QWEN_HOME` | Only when its folder trust is turned on, which it is not by default |
| Droid | `droid` | `droid "prompt"` | none known | Not known |

Run by hand: Claude Code with a profile folder; pi through a launcher as
`custom` (see "pi through `claude-bridge`" below); OpenCode, whose `--prompt`
form submits the first message (OpenCode 2.4); and Codex's `CODEX_HOME`,
which it reads (Codex 0.174), though not yet a Codex prompt. The others were
not; their command forms and profile variables come from each tool's
documentation and source. OpenCode has no profile variable here:
`OPENCODE_CONFIG_DIR` moves its configuration, not its sign-ins, so a
profile folder would start it under your default account; for an account per
repository, use a launcher as `custom`. Qwen Code's `QWEN_HOME` is in its
source only. Test one hand-off before you rely on any of them, above all a
profile folder, since a wrong variable starts the agent under your default
account.

Lineup never adds a flag that skips an agent's trust or permission prompts.
Each agent runs with its own defaults. An agent that stops to ask (a trust or
permission prompt) waits for you, so a hand-off to a hosted agent (`host.sh`)
that has no pane open can wait unseen. Settle those prompts before a hand-off:
open the agent once in the repository to trust it, or set the agent's own
option in its own configuration.

**An agent that is not built in.** Set `harness` to `custom` and
`harness_command` to the command that starts it. Lineup adds the prompt as
the last argument. The command is words separated by spaces, with no quoting.
These are refused, when you set it and when `config.toml` is read: a quote of
either kind, a backslash, any whitespace but a space (a tab or a newline, for
one), and any of `` ; & | < > $ ` ( ) * ? [ ] { } ~ # ! ``. The command may
not start with `-` either (`mytool --chat` is fine). An argument with a space
in it needs a wrapper script. Then `harness_command` is its path, and the
script does the rest:

```sh
#!/bin/sh
# ~/bin/mytool-chat
exec mytool --chat --title "Hand-off" "$@"
```

```toml
[agent]
harness = "custom"
harness_command = "/Users/you/bin/mytool-chat"
```

With `harness = "custom"` and no `harness_command`, a hand-off is refused and
names the setting. With another `harness`, `harness_command` is ignored. A
repository's own `[workspaces."<path>"]` entry can set its own
`harness_command`, read like `harness`: a launcher per client, say. A profile
folder is refused for `custom`, because Lineup does not know the variable:
the wrapper script sets it itself.

**pi through `claude-bridge`.** pi with the
[pi-claude-bridge](https://www.npmjs.com/package/pi-claude-bridge) extension
reaches Claude through Claude Code, which takes its account from
`CLAUDE_CONFIG_DIR` (else `~/.claude`). `harness = "pi"` sets only pi's own
`PI_CODING_AGENT_DIR`, so the bridge would use your default Claude account.
Use a launcher that sets both, as `custom`:

```sh
#!/bin/sh
# ~/.local/bin/pi-acme
export PI_CODING_AGENT_DIR="$HOME/.pi-acme/agent"
export CLAUDE_CONFIG_DIR="$HOME/.claude-acme"
exec pi "$@"
```

```toml
[workspaces."~/dev/acme-app"]
harness = "custom"
harness_command = "/Users/you/.local/bin/pi-acme"
```

This was run by hand: a hand-off through such a launcher answered through the
bridge, and Claude Code filed its session under the launcher's
`CLAUDE_CONFIG_DIR`.

Not built in, because their documentation shows no way to open an interactive
session with a first message:

- **Aider**: `--message` answers and exits.
- **Amp**: only by piping the prompt in, and what the keyboard does after a pipe
  is not documented.
- **Crush**: `crush run` answers and exits.
- **Cursor CLI**: its official documentation could not be read, so no form was
  confirmed.

Use `custom` with a wrapper script for any of these.

### The agent variables

Every variable Lineup sets for a command or an agent, these and the issue's
(`LINEUP_ISSUE` and the rest), is set under linear-tui's name too
(`LINEAR_TUI_ISSUE`), to the same value, for the 0.14 releases, so recipes
written for linear-tui keep working. The next minor release stops
([upgrading.md](upgrading.md)).

When `harness` is set, the hand-off command gains these. When it is unset, it
gains none of them.

| Variable | |
| --- | --- |
| `LINEUP_AGENT_COMMAND` | The command and the words before the prompt, such as `goose run -s -t`; for `custom`, the `harness_command`. A recipe runs it with the prompt as one more argument. |
| `LINEUP_AGENT` | The first word of that, such as `goose`. |
| `LINEUP_AGENT_PROFILE_VAR` | With a profile folder: the name of the agent's own variable, such as `CLAUDE_CONFIG_DIR`. The variable itself is set too, to the folder's full path. |

The command that lists agents at work (`agents`) is always given
`LINEUP_AGENT_COMMANDS`: the command of every built-in agent, and the
first word of each `harness_command` set (under `[agent]` and for each
directory), separated by spaces.

### The profile folder

Some people keep one agent account per client, each in its own folder.
`harness_profile` names that folder, and a directory's own value wins there:

```toml
[agent]
harness = "claude"

[workspaces."~/dev/acme-app"]
harness_profile = "~/.claude-acme"

[workspaces."~/dev/globex-app"]
harness_profile = "~/.claude-globex"
```

A hand-off in `~/dev/acme-app` starts Claude Code with `CLAUDE_CONFIG_DIR` set
to the full path of `~/.claude-acme`; one in `~/dev/globex-app` uses
`~/.claude-globex`. Each agent's variable is in the table above. The status
line, and `lineup issue handoff`, name the agent and the folder once it
has started (`ENG-42: handed off to Claude Code under ~/.claude-acme`), so a
hand-off under the wrong account shows at once.

- It needs `harness` to be set. Unset, Lineup cannot know which variable
  to use, and a hand-off is refused: "A profile folder is set: set
  agent.harness to say which coding agent it is for".
- The folder must be a full path or start with `~/`. A relative path, or a
  bare `~`, is refused with "the profile folder <path> must be a full path or
  start with ~/", because the recipe runs in the repository's checkout, where
  a relative path could name another folder. A folder written from `~/` when
  no home directory can be found is refused with "the profile folder <path>
  starts with ~/, but no home directory was found to expand it".
- The folder must exist, and be a folder. A hand-off for a folder that is
  missing is refused with "the profile folder <path> does not exist" (or "is
  not a folder"). A misspelt path would otherwise start the agent in a new,
  empty profile, signed in to nothing. Lineup does not create the folder or
  sign in to it.
- OpenCode, Droid and `custom` have no variable Lineup knows. A hand-off is refused
  with "<agent> has no profile folder that Lineup knows of: unset
  harness_profile, or start it from a wrapper script".
- Once set, it wins over the same variable exported in your shell. Unset, an
  exported variable reaches the agent as before.
- What the agent puts in the folder is its own business. Gemini CLI, for one,
  makes a `.gemini` folder inside it.
- The variable reaches the agent through the recipe. `cmux.sh` and `host.sh`
  here carry it. An older copy of `cmux.sh` carries only `CLAUDE_CONFIG_DIR`,
  so a profile for another agent is dropped without a message in a cmux
  terminal. Take the current recipe.

## `[teams.<KEY>]`

| Key | |
| --- | --- |
| `repositories` | The repositories the team's issues are worked in, for a built-in hand-off: full paths or from `~/`, in a list (`repositories = ["~/dev/acme-app", "~/dev/acme-infra"]`). The one Lineup runs in is used when it is in the list, else the first. In Settings (Repositories) and `lineup config set teams.ENG.repositories "~/dev/acme-app, ~/dev/acme-infra"` they are typed separated by commas. |

`<KEY>` is the team's key as Linear shows it, upper-case letters and digits
(`ENG`). An empty list, a relative path, or a key in lower case stops
Lineup at launch with an error naming `teams.<KEY>.repositories`. A team
with no entry works in the repository Lineup runs in.

## `[auth]`

Written by the `lineup auth` commands; see
[authentication.md](authentication.md). You rarely edit it by hand.

## `[workspaces."<path>"]`

Settings for one directory. The path may start with `~/`. The entry that
applies to the folder Lineup is started in is the folder's own; else that
of the nearest folder above it, up to the root of the repository it belongs
to, so an entry for the repository covers every subfolder and worktree. A
folder above the repository's root, such as `~/dev`, never applies inside it.
From `~/dev/app/web/src`, an entry for `~/dev/app/web` wins over one for
`~/dev/app`.

The entry that applies applies whole and alone: nothing is inherited from an
entry further up. A key it leaves out comes from `[agent]` or the default, as
for a folder with no entry. So from `~/dev/app/docs/x`, with entries for
`~/dev/app` (a team) and `~/dev/app/docs` (no team), `~/dev/app/docs` applies
and there is no team; give `~/dev/app/docs` its own `team` to keep one.

A git worktree kept outside the main checkout (`~/dev/app-feature`, made with
`git worktree add ../app-feature`) belongs to the main checkout's repository,
so its folders are not inside that repository's root. There, only two entries
are looked at: the folder's own, then the main checkout's (`~/dev/app`). An
entry for the worktree's top folder does not apply in its subfolders.

| Key | |
| --- | --- |
| `team` | Always open on this team, by name or key. |
| `agents`, `show` | This directory's own commands, in place of `[agent]`'s. A blank value is ignored. |
| `handoff` | The hand-off command for this directory, in place of `[agent]`'s ([above](#the-hand-off-command)). A blank value here is ignored, so `[agent]`'s applies. |
| `harness`, `harness_command`, `harness_profile` | This directory's own coding agent, custom command and profile folder, in place of `[agent]`'s ([above](#which-coding-agent-a-hand-off-starts)). For a built-in hand-off they are read for the repository it chose, wherever Lineup runs. |
| `terminal` | Where a hand-off from this directory starts its agent, in place of `[agent]`'s. |
| `worktree`, `worktree_dir`, `worktree_command`, `setup` | This repository's own, in place of `[agent]`'s, for a built-in hand-off that chose it ([above](#the-built-in-hand-off)). |

An entry here wins over the view remembered for that repository.

## Remembered view

Lineup remembers what it is showing: the page, the list's preset, filters
and grouping, and the issue under the cursor, separately for each repository,
and reopens it on the next launch there. Worktrees of one repository share it;
outside git, the directory itself is the key.

Pages are remembered by their Linear ID, so reordering teams or views does not
reopen the wrong one, and a page that has since been deleted opens its parent
instead. Pressing a key before the page is back cancels the rest of the
restore. `lineup open <ID>` opens an issue instead of the remembered view.

The record is a small JSON file per running instance under
`~/.local/state/lineup/workspaces/`. It is also what
`lineup context` shows your coding agent; its format is in
[view-snapshot.md](view-snapshot.md).

## Files and environment

| Path | |
| --- | --- |
| `~/.config/lineup/config.toml` | Settings, and an API key if you use one |
| `~/.config/lineup/config.toml.lock` | Held while `config.toml` is being changed, so two programs take turns; empty |
| `~/.config/lineup/tokens.json` | The OAuth token |
| `~/.config/lineup/debug.log` | The log |
| `~/.config/lineup/migrated-from` | Where `lineup migrate` copied the settings from, and when ([upgrading.md](upgrading.md)) |
| `~/.local/state/lineup/workspaces/` | Remembered views ([view-snapshot.md](view-snapshot.md)) |
| `~/.local/state/lineup/herdr/` | Hand-off files for the herdr plugin ([herdr.md](herdr.md)) |
| `~/.local/state/lineup/handoff/` | The first messages of agents you handed an issue to, kept a day, and the launch files of built-in hand-offs, deleted once read |

On macOS the config directory is `~/Library/Application Support/lineup`
and the state directory is the same one.

| Variable | |
| --- | --- |
| `LINEUP_STATE_DIR` | Use this directory instead of the state directory. linear-tui's `LINEAR_TUI_STATE_DIR` is not read: set alone, or to another directory, Lineup refuses to start. |
| `LINEAR_CLIENT_ID`, `LINEAR_CLIENT_SECRET` | Authorize against this Linear application, over `config.toml`. |
| `RUST_LOG` | Log level for `debug.log`: `info` by default; `debug` or `lineup=trace` to investigate. |
| `XDG_CONFIG_HOME`, `XDG_STATE_HOME` | Move the config and state directories (Linux). |
