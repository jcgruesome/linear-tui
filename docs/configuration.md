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
# oauth_client_secret = "..."          # optional, PKCE does not require one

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
# harness = "claude"                    # the coding agent a hand-off starts
# harness_command = "mytool --chat"     # the command, when harness = "custom"
# harness_profile = "~/.claude-acme"    # the folder the agent keeps its account in

# Always open on a team in one directory, instead of where you left off there.
[workspaces."~/dev/storefront"]
team = "WEB"
# handoff = "path/to/cmux.sh"           # this directory's own hand-off command
# harness = "codex"                     # this directory's own coding agent
# harness_profile = "~/.codex-acme"     # this directory's own profile folder
```

## Settings screen

`g s` (or *Settings* in the `Ctrl+K` palette) opens linear-tui's settings in
four sections: General, Appearance, Agents, and This directory, the settings
for the directory linear-tui runs in. The file's path is top right, and the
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
changing `config.toml` at the same moment (`linear-tui config set`, a second
linear-tui) takes turns with the screen through `config.toml.lock` beside the
file; a change that cannot take its turn within two seconds is refused with
the reason, and nothing is written.
Credentials never appear here: `linear-tui auth` changes them. The screen
reads the file again each time it opens, so an edit made by hand or with
`linear-tui config set` shows.

A change rewrites only that setting's line, and no comment is lost. Unsetting
removes the line; a comment beside the value (`theme = "ocean"  # calm`) stays
where the line was, as a comment line of its own.

This directory's settings are those of the entry that applies to the folder
linear-tui runs in ([below](#workspacespath)), filed under the path
`config.toml` already spells for it; with no entry that applies, a new one is
made for the repository's root, with your home directory written as `~`.
`linear-tui config` finds the entry the same way, from any subfolder.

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
| `leave_key` | `"ctrl+\\"` | The key that moves the keys between an agent's pane and linear-tui, and closes the pane when it covers the board ([keybindings.md](keybindings.md#in-an-agents-pane)). Spelled as any modifiers (`ctrl`, `alt`, `shift`) and then the key, joined by `+`: one character, or `esc`, `enter`, `tab`, `space`, `backspace`, `delete`, `insert`, `home`, `end`, `pageup`, `pagedown`, `up`, `down`, `left`, `right`, `f1` to `f12`. It needs Ctrl or Alt unless it is a function key, since any other key is typed into the agent, and `shift+pageup` and `shift+pagedown` are kept for scrolling. It cannot be `ctrl+c`, which quits linear-tui, nor `ctrl+h` (with any other modifier too), which many terminals send for Backspace, so it would take every Backspace meant for the agent, nor a key a terminal without the kitty keyboard protocol cannot send as itself, which could never leave the pane: `ctrl+m`, `ctrl+i`, `ctrl+[`, `ctrl+enter`, `ctrl+tab`, `ctrl+esc`, `ctrl+backspace`, `ctrl+2`, `ctrl+@`, `ctrl+3`, `ctrl+8`, `ctrl+?`, `ctrl+/`, `alt+esc` and `alt+[`. A value in the file that does not read as such a key stops linear-tui at launch with an error naming `agent.leave_key`; `linear-tui config set agent.leave_key f12` or `config unset agent.leave_key` repairs the file. A terminal without the kitty keyboard protocol sends `Ctrl+\` as `Ctrl+4`, so with this leave key linear-tui also reads `Ctrl+4` as it (and `Ctrl+5`, `Ctrl+6`, `Ctrl+7` for `ctrl+]`, `ctrl+^`, `ctrl+_`; not the other way round). Only a build with the embedded terminal shows a pane, but the value is checked in every build. |
| `handoff` | unset | The shell command that starts a coding agent on an issue: `g` `h`, or `linear-tui issue handoff` ([agents.md](agents.md)). Unset or blank, there is no hand-off. A non-blank `handoff` under `[workspaces."<path>"]` wins for that directory. |
| `agents` | unset | Outside herdr, the shell command that lists the agents at work, so issue rows can mark them. It prints JSON in the shape of the herdr plugin's `agents.json` (`{"version":1,"agents":[{"pane":…,"agent":…,"status":…,"issue":"ENG-42"}]}`). linear-tui runs it with `sh -c` in the repository when it starts, every 10 seconds, and after a hand-off or `g` `w`; a run gets 5 seconds. A failure, or output that does not parse, counts as no agents and is noted in the log. |
| `show` | unset | Outside herdr, the shell command `g` `w` runs to bring the agent on an issue beside linear-tui, or to send it back. It is run like `handoff`, with `LINEAR_TUI_ISSUE`, `LINEAR_TUI_PANE` (the agent's `pane` from `agents`), and `LINEAR_TUI_WORKSPACE`. Unset, `g` `w` is offered only inside herdr. |
| `harness` | unset | The coding agent a hand-off starts: `"claude"`, `"codex"`, `"gemini"`, `"pi"`, `"opencode"`, `"copilot"`, `"goose"`, `"qwen"`, `"droid"`, or `"custom"`. Shown as "Coding agent" in Settings. See [Which coding agent a hand-off starts](#which-coding-agent-a-hand-off-starts). |
| `harness_command` | unset | The command that starts the agent when `harness` is `"custom"`: words separated by spaces, with no quoting. Ignored for any other `harness`. Shown as "Custom agent command". |
| `harness_profile` | unset | The folder the agent keeps its account in. It must be a full path or start with `~/`, and it needs `harness` to be set. Shown as "Profile folder". |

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

### Which coding agent a hand-off starts

The `harness` setting names the agent. linear-tui knows how to start nine, and
a tenth value, `custom`, runs a command you give.

- **Unset** (the default), linear-tui passes the recipe nothing about the
  agent. The recipe decides: Claude Code, unless you export
  `LINEAR_TUI_AGENT`. Settings shows `(none)`, and the row's help line says the
  recipe decides, Claude Code unless you changed it.
- **Once set, it wins.** It beats an exported `LINEAR_TUI_AGENT`, and one
  written into the `handoff` line. To go back to the variable, unset the
  setting.
- `harness` under `[workspaces."<path>"]` wins for that directory.
- After a hand-off, the status line and `linear-tui issue handoff` name the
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
| OpenCode | `opencode` | `opencode --prompt "prompt"` | `OPENCODE_CONFIG_DIR` | No folder prompt found |
| GitHub Copilot CLI | `copilot` | `copilot -i "prompt"` | `COPILOT_HOME` | Yes, for the directory and below |
| Goose | `goose` | `goose run -s -t "prompt"` | `GOOSE_PATH_ROOT` | Not known |
| Qwen Code | `qwen` | `qwen -i "prompt"` | `QWEN_HOME` | Only when its folder trust is turned on, which it is not by default |
| Droid | `droid` | `droid "prompt"` | none known | Not known |

None of these agents was run by hand. The command forms and profile variables
come from each tool's documentation and source. For Codex, OpenCode and Qwen
Code the sources are thin. Codex's form is sure, but not that it submits the
prompt, and its `CODEX_HOME` is used in its docs but not defined there.
OpenCode's `OPENCODE_CONFIG_DIR` is in its older docs only, and so is its
`--prompt` form (its newer docs omit it). Qwen Code's `QWEN_HOME` is in its
source only. Test one hand-off before you rely on any of them, above all a
profile folder, since a wrong variable starts the agent under your default
account.

linear-tui never adds a flag that skips an agent's trust or permission prompts.
Each agent runs with its own defaults. An agent that stops to ask (a trust or
permission prompt) waits for you, so a hand-off to a hosted agent (`host.sh`)
that has no pane open can wait unseen. Settle those prompts before a hand-off:
open the agent once in the repository to trust it, or set the agent's own
option in its own configuration.

**An agent that is not built in.** Set `harness` to `custom` and
`harness_command` to the command that starts it. linear-tui adds the prompt as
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
names the setting. With another `harness`, `harness_command` is ignored. There
is one custom command, for all directories. A profile folder is refused for
`custom`, because linear-tui does not know the variable: the wrapper script
sets it itself.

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

When `harness` is set, the hand-off command gains these. When it is unset, it
gains none of them.

| Variable | |
| --- | --- |
| `LINEAR_TUI_AGENT_COMMAND` | The command and the words before the prompt, such as `goose run -s -t`; for `custom`, the `harness_command`. A recipe runs it with the prompt as one more argument. |
| `LINEAR_TUI_AGENT` | The first word of that, such as `goose`. |
| `LINEAR_TUI_AGENT_PROFILE_VAR` | With a profile folder: the name of the agent's own variable, such as `CLAUDE_CONFIG_DIR`. The variable itself is set too, to the folder's full path. |

The command that lists agents at work (`agents`) is always given
`LINEAR_TUI_AGENT_COMMANDS`: the command of every built-in agent, and the
first word of `harness_command` when one is set, separated by spaces.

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
line, and `linear-tui issue handoff`, name the agent and the folder once it
has started (`ENG-42: handed off to Claude Code under ~/.claude-acme`), so a
hand-off under the wrong account shows at once.

- It needs `harness` to be set. Unset, linear-tui cannot know which variable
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
  empty profile, signed in to nothing. linear-tui does not create the folder or
  sign in to it.
- Droid and `custom` have no variable linear-tui knows. A hand-off is refused
  with "<agent> has no profile folder that linear-tui knows of: unset
  harness_profile, or start it from a wrapper script".
- Once set, it wins over the same variable exported in your shell. Unset, an
  exported variable reaches the agent as before.
- What the agent puts in the folder is its own business. Gemini CLI, for one,
  makes a `.gemini` folder inside it.
- The variable reaches the agent through the recipe. `cmux.sh` and `host.sh`
  here carry it. An older copy of `cmux.sh` carries only `CLAUDE_CONFIG_DIR`,
  so a profile for another agent is dropped without a message in a cmux
  terminal. Take the current recipe.

## `[auth]`

Written by the `linear-tui auth` commands; see
[authentication.md](authentication.md). You rarely edit it by hand.

## `[workspaces."<path>"]`

Settings for one directory. The path may start with `~/`. The entry that
applies to the folder linear-tui is started in is the folder's own; else that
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
| `harness`, `harness_profile` | This directory's own coding agent and profile folder, in place of `[agent]`'s ([below](#which-coding-agent-a-hand-off-starts)). There is no `harness_command` here: the custom command is one for all directories. |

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
| `~/.config/linear-tui/config.toml.lock` | Held while `config.toml` is being changed, so two programs take turns; empty |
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
