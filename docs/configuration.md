# Configuration

linear-tui works without configuration. Settings live in
`~/.config/linear-tui/config.toml` (on macOS,
`~/Library/Application Support/linear-tui/config.toml`); `linear-tui paths`
prints where. A key the file does not understand, or a value out of range, is
reported in a popup when linear-tui starts rather than silently ignored.

Most settings can be changed from inside linear-tui (`g s` opens Settings) or
from the command line (`linear-tui config set ui.theme light`;
`linear-tui config list` shows them all, see [cli.md](cli.md)). Either way the
change goes into this file, and the file can still be edited by hand.

```toml
[auth]
# OAuth tokens are managed automatically via `linear-tui auth login`.
# api_key = "lin_api_xxxxx"            # a personal API key instead
# oauth_client_id = "..."              # your own Linear application
# oauth_client_secret = "..."          # optional — PKCE does not require one

[ui]
default_team = "Core"
items_per_page = 50
theme = "default"
sidebar = true
sidebar_width = 26
group_by = "status"

[agent]
control = true                          # let agents work a running linear-tui
# leave_key = "ctrl+\\"                  # moves the keys between an agent's pane and linear-tui
# handoff = "path/to/cmux.sh"           # the command `g h` runs to start an agent
# agents = "path/to/cmux-agents.sh"     # lists the agents at work, outside herdr
# show = "path/to/cmux-show.sh"         # the command `g w` runs, outside herdr

# Always open on a team in one directory, instead of where you left off there.
[workspaces."~/dev/storefront"]
team = "WEB"
# handoff = "path/to/cmux.sh"           # this directory's own hand-off command
```

## Settings screen

`g s` (or *Settings* in the `Ctrl+K` palette) opens linear-tui's settings in
four sections: General, Appearance, Agents, and This directory, the settings
for the directory linear-tui runs in. The file's path is top right, and the
help of the setting under the cursor is below the rows. A value drawn dim with
"(default)" after it is the default, not set in the file; "(none)" means the
setting has no value.

| Key | Action |
| --- | --- |
| `↑` / `↓`, `j` / `k` | Move between settings |
| `Tab` / `Shift+Tab` | Next / previous section |
| `Enter`, `Space` | Change: flip a switch, pick from a list, or type a value (`Enter` saves, `Esc` gives up) |
| `x`, `Backspace` | Unset, back to the default |
| `Esc`, `q` | Back to where you were |

A value that does not fit, such as a sidebar width out of range, is refused
with the reason in place of the help, and nothing is written. A saved setting
takes effect at once, except `agent.control`, which waits for the next start.
Credentials never appear here: `linear-tui auth` changes them. The screen
reads the file again each time it opens, so an edit made by hand or with
`linear-tui config set` shows.

This directory's settings are filed under the path `config.toml` already
spells for it, when it has an entry, and otherwise under the repository's path
with your home directory written as `~`.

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
| `control` | `true` | Whether a running linear-tui takes commands from agents (`linear-tui tui …`, see [cli.md](cli.md)). It listens on a loopback port only, and a command must carry the token in a file only you can read. `linear-tui --headless` needs it on. |
| `leave_key` | `"ctrl+\\"` | The key that moves the keys between an agent's pane and linear-tui, and closes the pane when it covers the board ([keybindings.md](keybindings.md#in-an-agents-pane)). Spelled as any modifiers (`ctrl`, `alt`, `shift`) and then the key, joined by `+`: one character, or `esc`, `enter`, `tab`, `space`, `backspace`, `delete`, `insert`, `home`, `end`, `pageup`, `pagedown`, `up`, `down`, `left`, `right`, `f1` to `f12`. It needs Ctrl or Alt unless it is a function key, since any other key is typed into the agent, and `shift+pageup` and `shift+pagedown` are kept for scrolling. It cannot be `ctrl+c`, which quits linear-tui, nor a key a terminal without the kitty keyboard protocol cannot send as itself, which could never leave the pane: `ctrl+m`, `ctrl+i`, `ctrl+[`, `ctrl+enter`, `ctrl+tab`, `ctrl+esc`, `ctrl+backspace`, `ctrl+2`, `ctrl+@`, `ctrl+3`, `ctrl+8`, `ctrl+?`, `ctrl+/`, `alt+esc` and `alt+[`. A value in the file that does not read as such a key stops linear-tui at launch with an error naming `agent.leave_key`; `linear-tui config set agent.leave_key f12` or `config unset agent.leave_key` repairs the file. A terminal without the kitty keyboard protocol sends `Ctrl+\` as `Ctrl+4`, so with this leave key linear-tui also reads `Ctrl+4` as it (and `Ctrl+5`, `Ctrl+6`, `Ctrl+7` for `ctrl+]`, `ctrl+^`, `ctrl+_`; not the other way round). Only a build with the embedded terminal shows a pane, but the value is checked in every build. |
| `handoff` | unset | The shell command that starts a coding agent on an issue: `g` `h`, or `linear-tui issue handoff` ([agents.md](agents.md)). Unset or blank, there is no hand-off. A non-blank `handoff` under `[workspaces."<path>"]` wins for that directory. |
| `agents` | unset | Outside herdr, the shell command that lists the agents at work, so issue rows can mark them. It prints JSON in the shape of the herdr plugin's `agents.json` (`{"version":1,"agents":[{"pane":…,"agent":…,"status":…,"issue":"ENG-42"}]}`). linear-tui runs it with `sh -c` in the repository when it starts, every 10 seconds, and after a hand-off or `g` `w`; a run gets 5 seconds. A failure, or output that does not parse, counts as no agents and is noted in the log. |
| `show` | unset | Outside herdr, the shell command `g` `w` runs to bring the agent on an issue beside linear-tui, or to send it back. It is run like `handoff`, with `LINEAR_TUI_ISSUE`, `LINEAR_TUI_PANE` (the agent's `pane` from `agents`), and `LINEAR_TUI_WORKSPACE`. Unset, `g` `w` is offered only inside herdr. |

### The hand-off command

linear-tui runs the command with `sh -c` in the repository's directory, and
gives it the issue in these environment variables. Treat all of them as
untrusted text: a title can contain quotes, `$(...)`, or newlines.

| Variable | |
| --- | --- |
| `LINEAR_TUI_ISSUE` | The identifier, such as `ENG-42` |
| `LINEAR_TUI_TITLE` | The title |
| `LINEAR_TUI_URL` | The issue's linear.app URL |
| `LINEAR_TUI_BRANCH` | The branch name Linear suggests |
| `LINEAR_TUI_PROMPT_FILE` | Path of the agent's first message, a file only you can read |
| `LINEAR_TUI_WORKSPACE` | The repository's path |

The command should return once the agent is started, not when it finishes:
linear-tui waits 30 seconds, then stops it and reports that whether a pane
opened is unknown. Exit 0 only when an agent was started. On a non-zero exit
the first line written to stderr is shown and nothing changes in Linear. Its
stdout and stdin are discarded.

Prompt files are written to `handoff/` in the state directory, named after the
issue and the time. linear-tui deletes those older than a day each time it
starts a hand-off; the command may delete its own sooner. A recipe for cmux is
in [examples/handoff](../examples/handoff/README.md).

## `[auth]`

Written by the `linear-tui auth` commands; see
[authentication.md](authentication.md). You rarely edit it by hand.

## `[workspaces."<path>"]`

Settings for one directory. The path may start with `~/`; it matches the
directory linear-tui is started in, or the repository that directory belongs
to, so one entry covers each worktree.

| Key | |
| --- | --- |
| `team` | Always open on this team, by name or key. |
| `agents`, `show` | This directory's own commands, in place of `[agent]`'s. A blank value is ignored. |
| `handoff` | The hand-off command for this directory, in place of `[agent]`'s ([above](#the-hand-off-command)). A blank value here is ignored, so `[agent]`'s applies. |

An entry here wins over the view remembered for that repository.

## Remembered view

linear-tui remembers what it is showing: the page, the list's preset, filters
and grouping, and the issue under the cursor, separately for each repository,
and reopens it on the next launch there. Worktrees of one repository share it;
outside git, the directory itself is the key.

Pages are remembered by their Linear ID, so reordering teams or views does not
reopen the wrong one, and a page that has since been deleted opens its parent
instead. Pressing a key before the page is back cancels the rest of the
restore. `linear-tui open <ID>` opens an issue instead of the remembered view.

The record is a small JSON file per running instance under
`~/.local/state/linear-tui/workspaces/`. It is also what
`linear-tui context` shows your coding agent; its format is in
[view-snapshot.md](view-snapshot.md).

## Files and environment

| Path | |
| --- | --- |
| `~/.config/linear-tui/config.toml` | Settings, and an API key if you use one |
| `~/.config/linear-tui/tokens.json` | The OAuth token |
| `~/.config/linear-tui/debug.log` | The log |
| `~/.local/state/linear-tui/workspaces/` | Remembered views ([view-snapshot.md](view-snapshot.md)) |
| `~/.local/state/linear-tui/herdr/` | Hand-off files for the herdr plugin ([herdr.md](herdr.md)) |
| `~/.local/state/linear-tui/handoff/` | The first messages of agents you handed an issue to, kept a day |

On macOS the config directory is `~/Library/Application Support/linear-tui`
and the state directory is the same one.

| Variable | |
| --- | --- |
| `LINEAR_TUI_STATE_DIR` | Use this directory instead of the state directory. |
| `LINEAR_CLIENT_ID`, `LINEAR_CLIENT_SECRET` | Authorize against this Linear application, over `config.toml`. |
| `RUST_LOG` | Log level for `debug.log`: `info` by default; `debug` or `linear_tui=trace` to investigate. |
| `XDG_CONFIG_HOME`, `XDG_STATE_HOME` | Move the config and state directories (Linux). |
