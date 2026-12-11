# Working with coding agents

Linear issues are often read, filed, and fixed by coding agents. The human part
is to read what is on the board, point at it, and say what to do. Lineup
supports that in two ways:

- **Agents use Lineup** (sections 1 to 5). An agent sees what you are
  looking at, acts on Linear with your credentials, works the running
  Lineup, and gets your notes as one prompt.
- **Lineup starts and shows agents** (sections 6 to 12). `b` builds an
  issue to a coding agent in a worktree of its own, issue rows show how each
  agent is doing, and `g` `w` brings an agent's terminal beside the board.

None of this needs a Linear MCP server or a second sign-in, and none of it
needs [herdr](herdr.md); herdr adds the parts that need a workspace manager
(section 13).

This page ties the parts together and links to the reference for each:
every setting is in [configuration.md](configuration.md#agent), every key in
[keybindings.md](keybindings.md), and every command in [cli.md](cli.md).

<img src="https://raw.githubusercontent.com/jcgruesome/lineup/main/assets/agents.gif" alt="Lineup on the left, an agent's shell on the right: notes copied with Ctrl+S, then lineup context and lineup issue show">

## Install with the embedded terminal

Lineup shows an agent's terminal in a pane of its own, and keeps agents
running in host processes of its own, only when it is built with the
`agent-terminal` feature. It is off by default, so a plain install has no
embedded terminal:

```sh
cargo install lineup-tui                            # no embedded terminal
cargo install lineup-tui --features agent-terminal  # with the embedded terminal
# until 0.14.0 is on crates.io: --locked --git https://github.com/jcgruesome/lineup in place of lineup-tui
```

From a checkout, `cargo install --path . --features agent-terminal` does the
same. The build with the feature needs more than the default one:

- **Rust 1.96 or newer.** The default build needs Rust 1.88 (`rust-version`
  in `Cargo.toml`); the terminal emulator the feature links (`ghostty-vt`)
  needs 1.96.
- **A Unix system**: Linux or macOS. The feature's dependencies are declared
  for Unix only, and on Windows the flag has no effect: there is no embedded
  terminal there.
- **The network on the first build.** While compiling, a macOS build
  downloads a prebuilt copy of the emulator library. A Linux build downloads
  the emulator's source and builds it with [Zig](https://ziglang.org/) 0.17,
  which must be on `PATH`.

**Release binaries.** A release attaches one archive per target to its
GitHub release: `lineup-<target>.tar.gz` for
`x86_64-unknown-linux-gnu`, `x86_64-apple-darwin` and `aarch64-apple-darwin`,
and `lineup-x86_64-pc-windows-msvc.zip`, each with a `.sha256` file.
The three Linux and macOS archives are built with the feature and have the
embedded terminal. The Windows archive never has it. (Releases of linear-tui,
0.13.1 and earlier, did not have it either.) What a copy
without it can and cannot do is in
[A copy of Lineup without the embedded terminal](#a-copy-of-lineup-without-the-embedded-terminal).

## 1. The agent sees your screen

```sh
lineup context
```

prints what Lineup is showing in the current repository: the page, the
issue open in the detail view, and the list on screen, numbered, with the row
under your cursor marked:

```markdown
- Showing: Engineering › Issues › ENG-42
- Updated: 2 minutes ago (2026-09-25T06:01:02Z); lineup is open (pid 48213)

## The list it was opened from (2)

Preset: Active · Priority: High

1. ENG-40 Retry payment webhooks — In Progress · me · High
2. ENG-42 Checkout fails on empty cart — Todo · High  ← cursor
```

So "fix this one" and "look at the top three" resolve without IDs. Inside a
worktree whose branch names an issue (`me/eng-42-…`), that issue comes first.

## 2. The agent acts on Linear

```sh
lineup issue show ENG-42               # fields, description, sub-issues, comments
lineup issue comment ENG-42 -          # a comment read from stdin
lineup issue status ENG-42 "In Review" # a state of the issue's own team
lineup issue create --team ENG --title "Retry payment webhooks"
```

Every command takes `--json`, prints Markdown otherwise, and fails on stderr
with a non-zero exit. The contract is [cli.md](cli.md).

## 3. The agent works Lineup itself

```sh
lineup tui screen                  # the screen, what is open, the keys and commands here
lineup tui press "j j <Enter>"     # keys, as you would press them
lineup tui run "Change status"     # a command palette entry, by title
lineup tui type "In Review"        # into the picker or field that has focus
lineup tui open ENG-42             # an issue, over whatever is on screen
```

Each command answers with the screen it leads to, once Linear has answered,
so the agent reads, acts, and reads again, as you would. Use it to show you
something ("open ENG-42 for me"), to walk you through a change, or, while
developing Lineup, to check a change by working the real program. With
no terminal to spare (in CI, or a sandbox), `lineup --headless` runs an
instance that only agents see. The contract is
[cli.md](cli.md#lineup-tui-command---json---workspace-path).

This is the control channel, and it never reaches an agent's terminal: what
it may and may not do is in
[What the control channel may and may not do](#what-the-control-channel-may-and-may-not-do).

## 4. The agent learns the commands

Install the agent plugin once:

```sh
# Claude Code
claude plugin marketplace add jcgruesome/lineup
claude plugin install lineup@lineup

# Codex
codex plugin marketplace add jcgruesome/lineup
codex plugin add lineup@lineup
```

Every new session in a repository where you use Lineup then starts with a
few lines on the commands above, through a SessionStart hook. No prompt is sent,
no turn is spent, and repositories where you do not use Lineup get nothing.
A `lineup` skill covers "this issue" and "the top three". See
[agent-plugin.md](agent-plugin.md).

For another agent, add a line like this to its instructions (`AGENTS.md`,
`CLAUDE.md`, …):

```markdown
The user browses Linear in lineup. `lineup context` shows what they
are looking at (open issue, list, cursor); `lineup issue show|comment|status|create`
act on Linear with their credentials. Only move an issue to Done when told to.
```

## 5. You send notes as you read

While reading in Lineup, `n` notes the issue under the cursor and
`Shift+N` the whole view. `Ctrl+S` sends every note as one prompt, each naming
its issue:

```markdown
My notes on what I am looking at in lineup (Engineering › Issues):

- **ENG-42** Checkout fails on empty cart: reproduce with an expired coupon first
- **This view**: the top three are one bug, merge them

(`lineup context` shows this view with the row under my cursor; …)
```

Where the prompt goes:

- **An agent's pane is open** (section 9), and the board has the keys: the
  prompt is pasted into that agent, not submitted, and the pane takes the
  keys, so you read it and press Enter. This holds inside herdr too.
- **Inside herdr**, with no pane open: it goes to the agent in the same
  workspace ([herdr.md](herdr.md#notes-for-the-agent)).
- **Anywhere else**: it is copied to the clipboard, to paste into whichever
  agent you use.

Into a pane, the notes are gone once the agent has taken the paste whole. An
agent that does not take a paste whole (bracketed paste) is not sent them,
since each line would be submitted on its own; while the pane is still
opening they wait; and if the paste does not land (the connection went, or the
pane closed first), the prompt is put on the clipboard and the notes are kept.
The details are in [keybindings.md](keybindings.md#notes-for-your-agent).

## 6. Choosing an agent

A build starts the coding agent named by `agent.harness`: `claude`,
`codex`, `gemini`, `pi`, `opencode`, `copilot`, `goose`, `qwen`, `droid`, or
`custom` with the command in `agent.harness_command`. Set it in Settings
(`g` `s`, the Agents section, "Coding agent"), with
`lineup config set agent.harness claude`, or in `config.toml`:

```toml
[agent]
harness = "claude"
```

With no `harness`, a build in Lineup's own terminal or in cmux is
refused, naming `agent.harness`. The command each agent is started with, and
which ones ask to trust a new folder, are in
[configuration.md](configuration.md#which-coding-agent-a-build-starts).

**A profile folder** keeps one agent account per client. `harness_profile`
names the folder the agent keeps its account in, and a repository's own entry
wins there:

```toml
[workspaces."~/dev/acme-app"]
harness_profile = "~/.claude-acme"
```

A build in `~/dev/acme-app` then starts Claude Code with
`CLAUDE_CONFIG_DIR` set to the full path of `~/.claude-acme`, and the status
line names the folder (`ENG-42: building with Claude Code under
~/.claude-acme`). The folder must exist and be a full path or start with `~/`;
the rules are in [configuration.md](configuration.md#the-profile-folder).

Lineup never adds a flag that skips an agent's trust or permission
prompts: an agent that asks waits for you where it runs.

## 7. Where an agent runs

`agent.terminal` says where `b` and `lineup issue build` start the
agent. There are three places:

| `terminal` | The agent runs | Needs |
| --- | --- | --- |
| `embedded` | in a host process of Lineup's own, shown in a pane beside the board | a build with the embedded terminal |
| `cmux` | in a new cmux workspace named after the issue, docked beside Lineup | cmux, on a Unix system |
| `command` | wherever your own `build_command` starts it | your command |

**The default.** Unset, `terminal` is `command` when a `build_command` is
set for the directory Lineup runs in, and `embedded` otherwise. It is
never `cmux` unless you set it. A `[workspaces."<path>"]` entry's own
`terminal` wins for that directory. `lineup config list` says which rule
gave the value (`default (no build command is set)`), and Settings shows
it as "Where agents start".

```toml
[agent]
harness = "claude"
terminal = "cmux"                       # or "embedded", or "command"
```

- **`embedded`** is the Lineup's own build (section 8) in Lineup's own
  terminal. The agent keeps running when Lineup quits or its terminal
  closes, and `g` `w` shows its terminal in a pane (section 9).
- **`cmux`** is the same Lineup's own build, but the launcher runs in a new
  cmux workspace. It needs no embedded terminal, so a build without the
  feature builds in cmux too. When you press `b` in Lineup running
  in a cmux terminal, the new workspace is docked to the right of Lineup
  at once; when it cannot be (cmux did not show the new workspace, say), the
  status line says why. `g` `w` docks a cmux agent from Lineup's own cmux
  window and sends back the one this Lineup docked last, never anything
  you placed beside it yourself; on an agent already beside Lineup, it
  sends it back. Lineup lists the agents in cmux itself, with no script
  and no `jq`. Set `agent.cmux` to cmux's full path when Lineup starts outside a
  shell. The details are in [configuration.md](configuration.md#in-cmux).
- **`command`** runs your own `build_command`, which opens a terminal and
  starts the agent there. None of the Lineup's own build's settings apply to
  it, and `[teams]` is not consulted. It is the way to do what the settings
  cannot. The variables it gets, and its 30 second limit, are in
  [configuration.md](configuration.md#the-build-command); worked recipes,
  for cmux and for a hosted agent, are in
  [examples/build](../examples/build/README.md).

## 8. Building an issue

`b` on an issue, in the list or the detail view, opens the **Build dialog**,
as Linear's `B` opens its Build prompt. It offers:

- **Agent**: every agent Lineup knows, the repository's own chosen. Another
  agent starts without the repository's profile folder, which belongs to
  its own agent; choosing the repository's agent keeps it.
- **Environment**: Lineup's own terminal (in a copy of Lineup that has
  it), your build command, or a cmux workspace; `agent.terminal` chosen.
- **Repository**: the team's repositories, or the one Lineup runs in.
- **What to build**: the agent's first message, the issue and your notes
  about it, to change as you like.

`Enter` builds with those; nothing is saved to `config.toml`. *Build now* in
the palette (`Ctrl+K`) builds straight away with the settings, as Linear's
Build button does. From the command line it is `lineup issue build ENG-42
[--note <text>] [--agent <agent>] [--environment <where>] [--repository
<path>]` ([cli.md](cli.md#lineup-issue-build-id---note-text---json)).
With `terminal` set to `embedded` or `cmux`, Lineup does it all itself:

1. **The repository.** The team is the part of the identifier before the last
   `-` (`ENG` for `ENG-42`). When `[teams.ENG] repositories` lists the
   repository Lineup runs in, that one is used; otherwise the first in
   the list. A team with no list works in the repository Lineup runs in.

   ```toml
   [teams.ENG]
   repositories = ["~/dev/acme-app", "~/dev/acme-infra"]   # the first is the default
   ```

2. **A look first.** Before anything changes, Lineup looks at the
   repository (whether it is git, its worktrees, remotes and branches) and
   whether the agent's program is on `PATH`. Nothing is fetched.
3. **The refusals.** What the look finds can refuse the build, and then
   nothing changes in Linear and your notes stay. Among others: no agent is
   set, the repository is not git, the agent is not on `PATH`, the issue
   already has a worktree or its branch exists, the remote's default branch
   is not known, or an agent already works on the issue (then `g` `w` goes
   to it). Each refusal names what to change; the whole table is in
   [configuration.md](configuration.md#building-in-lineups-own-terminal).
4. **The launcher.** Lineup starts its own launcher (the hidden
   `lineup agent launch`), in a hosted agent or in the cmux workspace,
   and the issue is picked up (below).
5. **The worktree.** The launcher makes the agent's checkout as
   `agent.worktree` says. By default (`git`) it fetches the remote and adds a
   git worktree on the issue's branch from the remote's default branch, at
   `../{repo}-worktrees/<slug>`: for `me/eng-42-checkout-fails` in
   `~/dev/acme-app`, that is `~/dev/acme-app-worktrees/eng-42-checkout-fails`.
   `command` runs your `worktree_command`, and `none` works in the repository
   itself.
6. **Setup.** `agent.setup`, when set (`pnpm install`, say), runs in the new
   worktree, its output where the agent runs.
7. **The agent** replaces the launcher in the worktree, with its first
   message as its last argument: the issue and its URL, the notes you wrote
   about that issue, and how to read more with `lineup`. Notes about other
   issues or the whole view stay behind.

The agent's first message is an argument, so for as long as the agent runs
other users of the same machine can read it in `ps`. Keep secrets out of
notes you build on a shared machine.

**Picked up.** Once the agent's terminal has started (or your command has
run), the issue is picked up:

- An issue with no assignee is assigned to you; one assigned to someone else
  stays theirs.
- An issue in triage, the backlog, or not yet started moves to its team's first
  started state; any other keeps its state.
- The notes that went into the first message are cleared.

These rules are judged against the issue as Lineup holds it when the
agent has started; it is not read again from Linear first. If you moved to
another list meanwhile, so Lineup no longer holds the issue, nothing
changes in Linear (the notes are still cleared, since the agent has them) and
the status reads "ENG-42 is building, but it is no longer on screen, so it was
not assigned or started". When the issue's team's states have not arrived
yet (in My Issues or a view across teams), the issue is assigned but keeps
its state, and the status says so and adds "press s to set its state". If
the build is refused, or your command fails or does not answer in time,
nothing changes in Linear and your notes stay.

**A step that fails.** The worktree, `setup` and the agent run after the
issue was picked up, so a failure there shows where the agent runs: the
launcher names the step and the reason, and a worktree it made is left in
place. In Lineup's own terminal the issue's row is marked `✗` and
`lineup agent list` reads `launch failed (running setup)`, so it shows
with no pane open. In cmux the workspace stays open with your shell in it. A
step that waits for input (an SSH passphrase on `git fetch`) waits there: `g`
`w` opens its pane, or docks its cmux workspace. Build the issue again once the cause is fixed.

**Who sees it start.** A build you ask for with a key opens the agent's
pane (or, with Lineup in a cmux terminal, docks the new cmux workspace),
so a trust prompt is answered there. One
asked through the control channel (`lineup tui press "b"`) or from the
command line (`lineup issue build`) opens no pane and docks nothing:
the status line adds `g w opens its terminal` (or `g w docks it`). A second
`b` while one build is under way is refused until the first has
answered. Switching workspace while a build is under way does not stop an
agent already starting, but Lineup does not pick the issue up or say how
the build went. A `lineup --headless` instance holds a build of any
kind: it starts nothing and changes nothing.

While a build is under way Lineup tells the terminal so, and when it
ends it sends a desktop notification saying how it went. Ghostty (and so
cmux) and WezTerm show the progress in the tab or title bar; other terminals
get only the notification, and ignore it if they do not know it.

## 9. The agent's pane

In a build with the embedded terminal, `g` `w` on an issue whose agent
Lineup hosts opens that agent's terminal in a pane on the right half of
the content area. `g` `w` on the same issue closes the pane, and on another
hosted agent's issue swaps the pane to it; the agent keeps running either
way. An agent that has exited still opens, showing its last screen for as
long as its host keeps it (10 minutes).

**Who has the keys.** The pane has the keys as it opens. While it has them,
none of Lineup's bindings run: every key goes to the agent, `Ctrl+C`
included, and so does a paste. The leave key, `Ctrl+\` unless
`agent.leave_key` says otherwise, moves the keys between the pane and the
board. A click in the pane gives it the keys while its agent runs, and a
click elsewhere gives them to the board. The status bar says who has them
(`agent has the keys · Ctrl+\ back to Lineup`).

**On a narrow screen.** Under 120 columns of content area the pane covers the
board, and the leave key closes it instead.

**Reading back.** `Shift+PageUp` and `Shift+PageDown` scroll the pane's
scrollback by a page, and the wheel over the pane by 3 rows; Lineup keeps
these keys, so they never reach the agent. The wheel goes to the agent
instead when the agent tracks the mouse in a mode that reports the wheel. On
an agent's full-screen (alternate) screen, which has no scrollback, the page
keys do nothing. The scrolling is the pane's own: the pane's title says how
far back it is, and anything typed or pasted to the agent returns it to the
bottom.

**Sending notes.** With the board focused beside an open pane, `Ctrl+S`
pastes your notes into the agent (section 5). With the pane focused,
`Ctrl+S` is the agent's.

**When the agent exits**, or the connection to it is lost, the board gets the
keys back and the pane keeps the last screen, its title saying `exited` (or
`gone`, when only the connection went).

Every key and edge case (keys pressed while the pane opens, a second
Lineup showing the same agent, the colours an agent asks for) is in
[keybindings.md](keybindings.md#in-an-agents-pane), and the leave key's
spellings are in [configuration.md](configuration.md#agent).

## 10. Rows and their marks

An issue with an agent on it carries a mark at the right of its row, and the
issue page names the agent:

| Mark | State |
| --- | --- |
| `▲` | waiting for you |
| `●` | working |
| `○` | idle |
| `✓` | done: a hosted agent that has exited, while its host keeps its last screen |
| `✗` | its launch failed before the agent started (Lineup's own terminal) |
| `·` | state not known: cmux reports none, so every cmux agent reads so |

The marks come from Lineup's hosted agents (read every 10 seconds, and
straight from an open pane, so the row and the pane agree), from cmux with
`terminal = "cmux"`, from herdr's plugin inside herdr, or from your `agents`
command (section 12). An agent ties to the issue its checkout's branch
names. With several agents on one issue, a hosted agent still running comes
first, then the one waiting for you, then the one at work. An agent that has
exited or failed does not count as working on the issue, so the issue can be
built again.

## 11. Hosted agents from the command line

The agents Lineup hosts run in host processes of its own: they keep
running after Lineup quits and after the terminal closes. Three commands
work with them, in a build with the embedded terminal:

```sh
lineup agent list                     # every hosted agent, running or exited, and its state
lineup agent stop ENG-42              # ends the agent and everything it started
lineup agent start ENG-42 --cwd ~/dev/acme-app -- claude   # runs a command as the agent on ENG-42
```

`agent list` prints a table of issue, state (`working`, `waiting for you`,
`idle`, `done`, `launch failed (<step>)`, or `unknown`), command and
directory. `agent start` is what a build command uses to host its agent
(`examples/build/host.sh` is a worked one): its agent is marked on its
issue's row in the workspace you are signed in to, and `g` `w` shows it in a
pane, like any other. None of the three asks Linear anything. The contract is
in [cli.md](cli.md#lineup-agent-start-issue---cwd-dir----command).

## 12. Agents beside Lineup, outside herdr

With `terminal = "command"`, two more commands of your own let Lineup see
and reach the agents your terminal runs, without knowing the terminal. With
`terminal = "cmux"` neither is needed: Lineup lists and docks the cmux
agents itself (section 7).

```toml
[agent]
agents = "path/to/cmux-agents.sh"
show = "path/to/cmux-show.sh"
```

- `agents` lists the agents at work. Issue rows then mark the issues that
  have one, and an issue with an agent is not built a second time.
- `show` is what `g` `w` runs on such an issue. With the cmux recipe it moves
  the agent's terminal into a split beside Lineup; `g` `w` again sends it
  back to a workspace of its own, and showing another agent sends the first
  back. The agent keeps running throughout.

Without `show`, `g` `w` says which setting to add. The recipes are in
[examples/build](../examples/build/README.md); the settings are in
[configuration.md](configuration.md#agent).

## 13. In herdr

The [herdr plugin](herdr.md) puts Lineup in a pane next to your agents, and
adds what only a workspace manager can:

- `Ctrl+S` delivers your notes to the agent beside Lineup;
- issue rows show the state of the agent working on them, and `g w` brings
  that agent's pane to the front;
- Ctrl+click on a Linear issue URL in any pane opens it in Lineup;
- after herdr restarts, Lineup comes back in its panes, on the page it was
  showing.

An agent Lineup hosts still opens in Lineup's own pane inside herdr,
and comes first on its issue.

## A copy of Lineup without the embedded terminal

A copy of Lineup without the feature (a plain `cargo install`, the Windows release
binary, linear-tui's release binaries, and any copy built for Windows)
has no pane and no hosted agents. In it:

- a build with `terminal = "embedded"`, which is the default when no
  `build_command` is set, is refused with "this copy of Lineup has no
  embedded terminal, which needs Linux or macOS: install a Lineup release
  binary for Linux or macOS, or build with `--features agent-terminal`", and
  is never switched to another terminal;
- `lineup agent list`, `start` and `stop` fail with the same message, and
  agents hosted by a copy of Lineup that has the feature are neither listed, marked on
  rows, nor shown;
- `terminal = "cmux"` (on a Unix system) and `terminal = "command"` work as
  in any copy of Lineup, and so do sections 1 to 5, 12 and 13.

To get the embedded terminal, see
[Install with the embedded terminal](#install-with-the-embedded-terminal).

## What the control channel may and may not do

The control channel is `lineup tui …` (section 3), and a
`lineup --headless` instance is worked only through it. Only a person at
the keyboard shows or reaches an agent's terminal, so:

**It may**

- read the screen (`tui screen`), always, a pane open or not;
- while the board has the keys, press keys and run commands on the board, as
  a person's key would;
- build an issue (`b`): the agent starts, but no pane opens and
  nothing is docked;
- write and discard notes, and copy them to the clipboard outside herdr with
  no pane open.

**It may not**

- open, close or swap an agent's pane, give it the keys, or type or paste
  into it;
- go to an agent at all: `g` `w` and its palette entry are refused on every
  route (a pane, herdr's focus, a cmux dock, the `show` command), even where
  they would only have said why they could not;
- hand the notes to an agent: `Ctrl+S` is refused inside herdr and while an
  agent's pane is open, and the notes are kept;
- do anything while a pane has the keys: `tui press`, `type`, `run`, `open`
  and `quit` are all refused, since a person is using the agent's terminal;
- move the keys into a pane: when a command makes the pane cover the board,
  the board keeps the keys until the person's own next key;
- finish a `g` chord you began, or leave one for your next key: a `g` it
  presses is dropped when its command ends.

A refused command fails with a message saying a person does this at the
keyboard, exits non-zero, and changes nothing. The exact words, and what
changed for scripts that used `g` `w` or `Ctrl+S` before, are in
[cli.md](cli.md#lineup-tui-command---json---workspace-path).

## Ground rules

These are the defaults the agent plugin and the notice teach, and the ones the
commands are designed around:

- The agent acts with **your** credentials; issues it files are yours.
- Without an instruction to change an issue, an agent only comments on it.
- It moves an issue to Done or anywhere else only when you ask.
