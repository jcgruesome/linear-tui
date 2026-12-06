# Working with coding agents

Linear issues are often read, filed, and fixed by coding agents. The human part
is to read what is on the board, point at it, and say what to do. linear-tui
supports that workflow without spelling out IDs: the agent can see what you are
looking at, act on Linear with your credentials, and use your notes as one
prompt.

This does not require a Linear MCP server or a second sign-in. It also works
without [herdr](herdr.md); herdr adds the parts that need a workspace manager.

<img src="https://raw.githubusercontent.com/k1-c/linear-tui/main/assets/agents.gif" alt="linear-tui on the left, an agent's shell on the right: notes copied with Ctrl+S, then linear-tui context and linear-tui issue show">

## 1. The agent sees your screen

```sh
linear-tui context
```

prints what linear-tui is showing in the current repository: the page, the
issue open in the detail view, and the list on screen, numbered, with the row
under your cursor marked:

```markdown
- Showing: Engineering › Issues › ENG-42
- Updated: 2 minutes ago (2026-09-25T06:01:02Z); linear-tui is open (pid 48213)

## The list it was opened from (2)

Preset: Active · Priority: High

1. ENG-40 Retry payment webhooks — In Progress · me · High
2. ENG-42 Checkout fails on empty cart — Todo · High  ← cursor
```

So "fix this one" and "look at the top three" resolve without IDs. Inside a
worktree whose branch names an issue (`me/eng-42-…`), that issue comes first.

## 2. The agent acts on Linear

```sh
linear-tui issue show ENG-42               # fields, description, sub-issues, comments
linear-tui issue comment ENG-42 -          # a comment read from stdin
linear-tui issue status ENG-42 "In Review" # a state of the issue's own team
linear-tui issue create --team ENG --title "Retry payment webhooks"
```

Every command takes `--json`, prints Markdown otherwise, and fails on stderr
with a non-zero exit. The contract is [cli.md](cli.md).

## 3. The agent works linear-tui itself

```sh
linear-tui tui screen                  # the screen, what is open, the keys and commands here
linear-tui tui press "j j <Enter>"     # keys, as you would press them
linear-tui tui run "Change status"     # a command palette entry, by title
linear-tui tui type "In Review"        # into the picker or field that has focus
linear-tui tui open ENG-42             # an issue, over whatever is on screen
```

Each command answers with the screen it leads to, once Linear has answered,
so the agent reads, acts, and reads again, as you would. Use it to show you
something ("open ENG-42 for me"), to walk you through a change, or, while
developing linear-tui, to check a change by working the real program. With
no terminal to spare — in CI, or a sandbox — `linear-tui --headless` runs an
instance that only agents see. The contract is [cli.md](cli.md#linear-tui-tui-command---json---workspace-path).

What the agent cannot do this way is bring an agent's terminal forward:
`g` `w` (and its palette entry) through `linear-tui tui press` or `run` is
refused, whether it would open a pane inside linear-tui, have herdr focus an
agent's pane, dock a cmux agent beside linear-tui, or run your `show` command. Each of those could put an agent's
terminal where your next keys land, so only you do them, at the keyboard.
Nor can it hand your notes to an agent (section 5), or finish a `g` chord you
began: a `g` it presses is dropped when its command ends, and yours waits for
your next key.

## 4. The agent learns the commands

Install the agent plugin once:

```sh
# Claude Code
claude plugin marketplace add k1-c/linear-tui
claude plugin install linear-tui@linear-tui

# Codex
codex plugin marketplace add k1-c/linear-tui
codex plugin add linear-tui@linear-tui
```

Every new session in a repository where you use linear-tui then starts with a
few lines on the commands above, through a SessionStart hook. No prompt is sent,
no turn is spent, and repositories where you do not use linear-tui get nothing.
A `linear-tui` skill covers "this issue" and "the top three". See
[agent-plugin.md](agent-plugin.md).

For another agent, add a line like this to its instructions (`AGENTS.md`,
`CLAUDE.md`, …):

```markdown
The user browses Linear in linear-tui. `linear-tui context` shows what they
are looking at (open issue, list, cursor); `linear-tui issue show|comment|status|create`
act on Linear with their credentials. Only move an issue to Done when told to.
```

## 5. You send notes as you read

While reading in linear-tui, `n` notes the issue under the cursor and
`Shift+N` the whole view. `Ctrl+S` sends every note as one prompt, each naming
its issue:

```markdown
My notes on what I am looking at in linear-tui (Engineering › Issues):

- **ENG-42** Checkout fails on empty cart: reproduce with an expired coupon first
- **This view**: the top three are one bug — merge them

(`linear-tui context` shows this view with the row under my cursor; …)
```

Outside herdr the prompt is copied to the clipboard, to paste into whichever
agent you use. Inside herdr it goes to the agent in the same workspace.
Handing the notes to an agent is yours alone: through `linear-tui tui press`
or `run`, `Ctrl+S` is refused inside herdr and while an agent's pane is open,
and the notes are kept. An agent may still write notes on the board, and copy
them to the clipboard outside herdr.

## 6. You hand an issue to an agent

`g` `h` on an issue, in the list or the detail view, starts a coding agent on
it. From the command line it is `linear-tui issue handoff ENG-42 [--note
<text>]`.

By default linear-tui does it all in its own terminal: it picks the
repository for the issue's team, looks at it, makes a git worktree on the
issue's branch from the remote's default branch, runs your `setup` there, and
starts the agent in the worktree, in a pane beside the board. Name the agent
once; everything else has a default:

```toml
[agent]
harness = "claude"
setup = "pnpm install"                 # optional

[teams.ENG]
repositories = ["~/dev/acme-app", "~/dev/acme-infra"]   # optional; the first is the default
```

With no `harness`, `g` `h` says where to choose one (Agents in Settings, `g`
`s`). The repository is the one linear-tui runs in when the team lists it (or
has no list), else the team's first. Before anything changes, the hand-off is
refused when the repository is not git, the agent is not on `PATH`, the issue
already has a worktree or its branch exists, or the worktree cannot be made
from a known default branch; each refusal names what to change. The steps
after that (the worktree, `setup`, the agent) run in the pane, after the
issue was picked up: a failure shows there, the worktree it made is left in
place, and the issue's row and `linear-tui agent list` say the launch failed
and at which step, so it is seen with no pane open too. A step that waits for
input (an SSH passphrase on `git fetch`) waits in the pane; `g` `w` opens it. Every setting, refusal, and
what happens when a step fails are in
[configuration.md](configuration.md#the-built-in-hand-off). It needs a
linear-tui built with the embedded terminal; without one it says so.

The agent's first message, your notes included, is its last argument, so
for as long as the agent runs other users of the same machine can read it in
`ps`. Keep secrets out of notes you hand off on a shared machine.

A hand-off you ask for with a key opens the agent's pane, so its trust prompt,
if it asks one, is answered there. One an agent asks for through
`linear-tui tui press "g h"` starts the agent without opening a pane, and
`linear-tui issue handoff` opens none either: `g` `w` opens it, and
`linear-tui agent list` shows it.

**In cmux.** `terminal = "cmux"` is the third place an agent can start: the
same hand-off, run in a new cmux workspace named after the issue, docked
beside linear-tui at once when you press `g` `h` in a cmux terminal. The
cmux agents mark their rows and `g` `w` docks them, with no script and no
`jq`; set `agent.cmux` to cmux's full path when linear-tui starts outside a
shell. A failed step leaves your shell open in the workspace. The details are
in [configuration.md](configuration.md#in-cmux).

```toml
[agent]
harness = "claude"
terminal = "cmux"
```

**Your own command instead.** `terminal = "command"` (or a `handoff` command
set and `terminal` left unset) runs a command of yours that opens a terminal
pane and starts the agent there, in its own checkout, exactly as before the
built-in hand-off. It is the way to do what the settings cannot, in a
terminal linear-tui does not know; `examples/handoff/cmux.sh` is a worked
one for cmux:

```toml
[agent]
handoff = "path/to/cmux.sh"
```

The agent's first message names the issue and its URL, carries the notes you
wrote about that issue in the order you wrote them, and says how to read more
with `linear-tui`. Notes about other issues or about the whole view stay
behind. A command gets the issue's details in environment variables; the
variables, the 30 second limit, and what the command must do are in
[configuration.md](configuration.md#the-hand-off-command), and a worked
recipe for cmux is in [examples/handoff](../examples/handoff/README.md).

Once the agent's terminal has started (or the command has run), the issue is
picked up:

- An issue with no assignee is assigned to you; one assigned to someone else
  stays theirs.
- An issue in triage, the backlog, or not yet started moves to its team's first
  started state; any other keeps its state.
- The notes that went into the first message are cleared.

These rules are judged against the issue as linear-tui holds it when the
command has run; it is not read again from Linear first. If you moved to
another list meanwhile, so linear-tui no longer holds the issue, nothing
changes in Linear (the notes are still cleared, since the agent has them) and
the status reads "ENG-42 handed off, but it is no longer on screen, so it was
not assigned or started". Assign it and move it yourself if you want that.
When the issue's team's states have not arrived yet (in My Issues or a view
across teams, with a command that answers fast), the issue is assigned but
keeps its state, and the status says so: "ENG-42: handed off (assigned to me,
still Todo, as its team's states were not loaded yet); press s to set its
state".

If the hand-off is refused, the command fails or does not answer in time, or
the agent's terminal cannot start, nothing changes in Linear and your notes
stay. An issue an agent already works on (in herdr) is not handed
off a second time: `g` `w` goes to that agent. A second `g` `h` while one
hand-off is under way is refused ("A hand-off of ENG-42 is under way") until
the first has answered. Switching workspace while a hand-off is under way
does not stop an agent already starting, but linear-tui does not pick the
issue up or say how the hand-off went. A `linear-tui --headless` instance
holds the hand-off, either kind: it starts nothing and changes nothing.

While a hand-off is under way linear-tui tells the terminal so, and when it
ends it sends a desktop notification saying how it went, which terminals show
when linear-tui is not the pane in front. Ghostty (and so cmux) and WezTerm
show the progress in the tab or title bar; other terminals get only the
notification, and ignore it if they do not know it.

## 7. Agents beside linear-tui, outside herdr

With `terminal = "command"`, two more commands of your own let linear-tui see
and reach the agents your terminal runs, without knowing the terminal. With
`terminal = "cmux"` neither is needed: linear-tui lists and docks the cmux
agents itself ([section 6](#6-you-hand-an-issue-to-an-agent)).

```toml
[agent]
agents = "path/to/cmux-agents.sh"
show = "path/to/cmux-show.sh"
```

- `agents` lists the agents at work. Issue rows then mark the issues that
  have one, and an issue with an agent is not handed off a second time.
- `show` is what `g` `w` runs on such an issue. With the cmux recipe it moves
  the agent's terminal into a split beside linear-tui; `g` `w` again sends it
  back to a workspace of its own, and showing another agent sends the first
  back. The agent keeps running throughout, and outlives linear-tui.

Without `show`, `g` `w` says which setting to add. `g` `w` is yours alone:
sent through `linear-tui tui press` or `run` it is refused and the `show`
command is not run (so a `linear-tui --headless` instance moves nothing
either). The recipes are in
[examples/handoff](../examples/handoff/README.md); the settings are in
[configuration.md](configuration.md).

### Without a terminal multiplexer

The built-in hand-off ([section 6](#6-you-hand-an-issue-to-an-agent)) needs
neither cmux nor herdr: the agent runs in a background host process of
linear-tui's own, so it keeps running when linear-tui or the terminal closes,
and `g` `w` shows its terminal in a pane. `linear-tui agent list` shows that
it runs and its state, and `linear-tui agent stop ENG-42` ends it
([cli.md](cli.md#linear-tui-agent-start-issue---cwd-dir----command)).

`examples/handoff/host.sh` is the same as a hand-off command, for a
`terminal = "command"` setup that wants to change how the worktree is made.

## 8. In herdr

The [herdr plugin](herdr.md) puts linear-tui in a pane next to your agents, and
adds what only a workspace manager can:

- `Ctrl+S` delivers your notes to the agent beside linear-tui (when you press
  it: from `linear-tui tui press` or `run` it is refused);
- issue rows show the state of the agent working on them (`▲` waiting for you,
  `●` working), and `g w` jumps to that agent's pane (when you press it: from
  `linear-tui tui press` or `run` it is refused, and herdr is asked nothing);
- Ctrl+click on a Linear issue URL in any pane opens it in linear-tui;
- after herdr restarts, linear-tui comes back in its panes, on the page it was
  showing.

## Ground rules

These are the defaults the agent plugin and the notice teach, and the ones the
commands are designed around:

- The agent acts with **your** credentials; issues it files are yours.
- Without an instruction to change an issue, an agent only comments on it.
- It moves an issue to Done or anywhere else only when you ask.
