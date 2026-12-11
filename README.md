<div align="center">

<img src="https://raw.githubusercontent.com/jcgruesome/lineup/main/assets/icon.png" alt="" width="120" height="120">

# Lineup

**An unofficial terminal client for [Linear](https://linear.app), with Linear's shortcuts, and context for your coding agent.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![CI](https://github.com/jcgruesome/lineup/actions/workflows/ci.yml/badge.svg)](https://github.com/jcgruesome/lineup/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)

<img src="https://raw.githubusercontent.com/jcgruesome/lineup/main/assets/demo.gif" alt="Lineup browsing issues grouped by status, opening an issue with Markdown and comments, then a project, a cycle, and a saved view">

</div>

---

## Why use Lineup

- **It works like Linear.** The sidebar, Favorites, saved
  views, grouped and collapsible lists, the issue page with rendered Markdown
  and threaded comments, plus Linear's keys: `c` to create, `s` / `p` / `a` /
  `i` to update, `g` then a letter to go places.
- **Network work stays off the UI thread.** Requests run in the background, and
  changes appear as you make them, so moving around stays responsive on a slow
  connection.
- **It shares terminal context with your coding agent.** `lineup context`
  tells an agent which issue you have open and which row your cursor is on;
  notes you jot while reading go to it as one prompt.
- **It builds issues with coding agents.** `b` starts an agent on an issue
  in a git worktree of its own, rows show how each agent is doing, and `g` `w`
  shows its terminal in a pane beside the board. Each repository can have its
  own agent and its own account.
- **It is a single binary.** No application to register, no client secret, no
  OpenSSL: `lineup auth login` and you are in.

## Highlights

### Command palette

The command palette lists the available actions for where you are, with each
shortcut, and finds any issue, project, cycle, view, or team page by name or ID.

<img src="https://raw.githubusercontent.com/jcgruesome/lineup/main/assets/palette.gif" alt="The command palette listing commands with their shortcuts, finding an issue by a word of its title, changing status and grouping from it, and opening a favorite project by name">

### Reopens where you left off

Each repository, including each worktree of it, reopens on the page, list
settings, and issue you last had open there. Pages are remembered by Linear ID,
so a reordered sidebar does not reopen the wrong one.

<img src="https://raw.githubusercontent.com/jcgruesome/lineup/main/assets/resume.gif" alt="Opening an issue in a saved view grouped by priority, quitting, and launching Lineup again straight back on that issue, with Esc returning to the view">

### Agent context

<img src="https://raw.githubusercontent.com/jcgruesome/lineup/main/assets/agents.gif" alt="Lineup on the left, an agent's shell on the right: two notes jotted on an issue and the view are copied with Ctrl+S, then lineup context shows the open issue with the cursor, and lineup issue show prints it">

```sh
lineup context                       # the page, the open issue, the list with your cursor
lineup issue show ENG-42             # description, fields, and comments as Markdown
lineup issue comment ENG-42 -        # comment, body from stdin
lineup issue status ENG-42 "In Review"
lineup issue update ENG-42 --priority low --description -   # rewrite, body from stdin
lineup issue list --mine             # any list the TUI shows, headless
lineup project show "Forecast v2"    # projects and milestones, read and changed
```

Say "fix this one" or "look at the top three" and the agent knows which you
mean. With the [agent plugin](docs/agent-plugin.md), Claude Code and Codex learn
these commands on their own, without a prompt being sent. While you read, `n`
notes an issue and `Ctrl+S` sends your notes to the agent as one prompt.
[More on agents](docs/agents.md)

### Build with coding agents

```toml
# config.toml: `lineup paths` prints where it is
[agent]
harness = "claude"                      # or codex, gemini, pi, opencode, copilot, goose, qwen, droid, custom

[teams.ENG]
repositories = ["~/dev/acme-app"]       # where ENG issues are worked

[workspaces."~/dev/client-site"]        # this repository's own agent and account
harness = "custom"
harness_command = "/Users/you/bin/pi-client"   # a launcher that sets the client's profile
```

`b` on an issue opens the Build dialog, as in Linear: the agent, where it
starts, the repository, and the first message, with the settings chosen.
Then Lineup picks the team's repository, makes a git worktree on the
issue's branch, runs your `setup` command, and starts the agent there with the
issue and your notes as its first message. The issue is then picked up:
assigned to you if it has no assignee, and started if it was not. Where the
agent runs is `agent.terminal`:

- `embedded` (the default, unless a `build_command` is set): in
  Lineup's own terminal. The agent keeps
  running after Lineup quits; `g` `w` opens its terminal in a pane beside
  the board, with its scrollback, and `Ctrl+S` pastes your notes into it.
  This needs a build with the embedded terminal ([below](#install)).
- `cmux`: in a new cmux workspace per agent, docked beside Lineup
  when you press `b` in a cmux terminal.
- `command`: your own `build_command` script, for any other terminal.

Issue rows mark each agent: `▲` waiting for you, `●` working, `✓` done, `✗`
its launch failed. `lineup agent list` and `agent stop ENG-42` manage
them from a shell. [Working with coding agents](docs/agents.md) covers it end
to end.

### herdr integration

In [herdr](https://herdr.dev/), Lineup opens in a pane beside your agents:
notes go to the agent next to it, issue rows show which agent is working on
them, `g w` jumps to that agent, and Ctrl+clicking a Linear link opens it in
lineup. [The herdr plugin](docs/herdr.md)

### Additional features

Favorites and saved views as Linear evaluates them · sub-issues nested under
their parent · Active / Backlog / All presets · mouse support · CJK-aware layout
and Markdown line breaking · copy the ID, URL, or branch name over SSH · dark,
light, and ocean themes.

## Install

Lineup has no public release yet: it is not on crates.io, and its first
release, 0.14.0, is being tested. Testers install a release candidate from the
[Releases](https://github.com/jcgruesome/lineup/releases) page, as
[docs/testing-rc.md](docs/testing-rc.md) shows. Its binaries for Linux and
macOS (Intel and Apple Silicon) include the embedded terminal; the Windows one
does not.

From source, with Rust 1.88 or newer and nothing else:

```sh
cargo install --locked --git https://github.com/jcgruesome/lineup
```

**With the embedded terminal.** The pane that shows an agent's terminal, and
the host processes that keep agents running, are behind the `agent-terminal`
feature, which works on Linux and macOS only:

```sh
cargo install --locked --git https://github.com/jcgruesome/lineup --features agent-terminal
```

It needs Rust 1.96 or newer, and the network on the first build: while
compiling, a macOS build downloads a prebuilt copy of the terminal emulator
library it links (ghostty-vt), and a Linux build downloads that library's
source and builds it with [Zig](https://ziglang.org/) 0.17, which must be on
`PATH`. On Windows the feature has no effect. Without it, everything else
works, including builds to cmux or your own command; see
[agents.md](docs/agents.md#install-with-the-embedded-terminal).

Once 0.14.0 is out, `cargo install lineup-tui` installs the `lineup` command
from crates.io.

**Used linear-tui before?** `lineup migrate` copies its settings, sign-ins and
remembered views once; see [docs/upgrading.md](docs/upgrading.md).

## Get started

```sh
lineup
```

The first run asks how to connect: through the browser, or with a personal API
key, and opens your issues. [Signing in](docs/authentication.md) covers SSH,
admin-approved workspaces, and your own OAuth application.

A few keys to begin with:

| Key | |
| --- | --- |
| `j` / `k`, `Enter`, `Esc` | Move, open, go back |
| `Ctrl+K` | Other actions, with shortcuts |
| `c` · `s` · `p` · `a` · `m` | Create · status · priority · assignee · comment |
| `/` then `Ctrl+G` | Filter the list · search all of Linear |
| `g` `m` / `g` `p` / `g` `c` / `g` `v` | My Issues / Projects / Cycles / Views |
| `?` | Shortcut reference |

## Documentation

| | |
| --- | --- |
| [Keybindings](docs/keybindings.md) | Shortcuts, the palette, the mouse, differences from Linear |
| [Configuration](docs/configuration.md) | `config.toml`, per-directory settings, themes, files |
| [Working with coding agents](docs/agents.md) | `context`, notes, builds, the agent's pane, hosted agents, the agent plugin, herdr |
| [Headless commands](docs/cli.md) | The CLI contract for agents and scripts, `lineup tui …`, `--headless` |
| [Troubleshooting](docs/troubleshooting.md) | Sign-in, clipboard, shortcuts, restores, agents |
| [Upgrading from linear-tui](docs/upgrading.md) | `lineup migrate`, the renamed variables and plugins |
| [Development](docs/development.md) | Building, testing, recording the demos |

The full index is [docs/README.md](docs/README.md).

## Credits

Lineup began as a fork of [k1-c/linear-tui](https://github.com/k1-c/linear-tui)
by k1-c, under the MIT licence: the Linear-like TUI, the command palette,
reopening where you left off, the agent context commands, and the herdr
plugin all come from there. The upstream author is not responsible for
Lineup.

Since the fork, Lineup has added:

- **Builds with coding agents** (`b`): a git worktree on the issue's
  branch, in the team's repository, with your `setup` command, and the issue
  picked up in Linear.
- **A choice of agent**: Claude Code, Codex, Gemini CLI, pi, OpenCode, GitHub
  Copilot CLI, Goose, Qwen Code, Droid, or your own command, with its own
  agent, command, and profile folder per repository.
- **An embedded terminal** for agents (libghostty-vt): agents run in host
  processes that outlive Lineup, shown in a pane beside the board, with
  scrollback, the wheel, and notes pasted in.
- **cmux**: a cmux workspace per agent, listed on issues and docked beside
  Lineup.
- **Agents outside herdr**, on issue rows and one key away.
- **A settings screen** (`g` `s`) and `lineup config` commands.
- Sub-teams under their parent, clickable links in issues, and terminal
  notifications when a build starts and ends.
- The rename to Lineup, with `lineup migrate` for linear-tui's settings.

Lineup is an independent project. It is not affiliated with or endorsed by
Linear.

## License

[MIT](LICENSE)
