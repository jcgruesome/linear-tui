# Hand an issue to a coding agent

**A recipe here runs only with `terminal = "command"`, or with `handoff` set
and `terminal` left unset.** Otherwise `g` `h` uses linear-tui's built-in
hand-off, which makes the worktree, runs `setup`, and starts the agent in
linear-tui's own terminal with no script
([configuration.md](../../docs/configuration.md#the-built-in-hand-off)), or,
with `terminal = "cmux"`, in a cmux workspace per agent
([In cmux](../../docs/configuration.md#in-cmux)). A recipe is the way to do
what those settings cannot.

With a recipe, linear-tui does not start the agent itself: it runs the command
you configure, and that command does whatever fits your terminal. `cmux.sh`
here is a worked example.

```toml
[agent]
terminal = "command"                    # optional while handoff is set
handoff = "/path/to/cmux.sh"
```

## What the command receives

linear-tui runs it with `sh -c`, in the repository's directory, with these
environment variables.

| Variable | Example |
| --- | --- |
| `LINEAR_TUI_ISSUE` | `ENG-42` |
| `LINEAR_TUI_TITLE` | The issue's title |
| `LINEAR_TUI_URL` | Its linear.app URL |
| `LINEAR_TUI_BRANCH` | The branch name Linear suggests |
| `LINEAR_TUI_PROMPT_FILE` | Path of the prompt, a file only the user can read |
| `LINEAR_TUI_WORKSPACE` | The repository's path |

When the `harness` setting is set, linear-tui adds these.

| Variable | Example |
| --- | --- |
| `LINEAR_TUI_AGENT_COMMAND` | `goose run -s -t`: the agent's command and the words before the prompt. A recipe runs it with the prompt as one more argument. |
| `LINEAR_TUI_AGENT` | `goose`: the first word of that |
| `LINEAR_TUI_AGENT_PROFILE_VAR` | `CLAUDE_CONFIG_DIR`: set with a `harness_profile`; the name of the agent's own profile variable, which holds the folder's path |

Which agent, and which profile folder, are settings: see
[Which coding agent a hand-off starts](../../docs/configuration.md#which-coding-agent-a-hand-off-starts).
A recipe uses `LINEAR_TUI_AGENT_COMMAND` when it is there and ignores
`LINEAR_TUI_AGENT` then.

Treat all of them as untrusted text: a title can contain quotes, `$(...)`, or
newlines. linear-tui deletes the prompt file after a day, so copy it if the
agent needs it later.

## What the command must do

- Return once the agent is started (the pane is open), not when it finishes.
  linear-tui waits 30 seconds at most.
- Exit 0 only when an agent was started. Exit non-zero when nothing was; the
  first line written to stderr is shown to the user, and nothing changes in
  Linear. A command killed at the 30 second limit gets no chance to clean up
  after itself.
- Refuse an issue it already started, so one issue never gets two agents.

## cmux.sh

`terminal = "cmux"` does what `cmux.sh`, `cmux-agents.sh` and `cmux-show.sh`
do, with no script and no `jq`
([configuration.md](../../docs/configuration.md#in-cmux)). These scripts stay
the reference for every cmux call linear-tui makes, and the way to use cmux
with `terminal = "command"`.

For a cmux user: makes a git worktree on `LINEAR_TUI_BRANCH` at
`<repo>-worktrees/<issue>`, opens a cmux workspace named after the issue in it,
and starts the agent there with the prompt as its first message. It refuses
when that worktree exists, with `already handed off: <path> (remove that
worktree and its branch to hand it off again)`, and removes what it made when
git or cmux fails.

- The `harness` setting chooses the agent; the script runs
  `LINEAR_TUI_AGENT_COMMAND` with the prompt as its last argument. When the
  setting is unset, `LINEAR_TUI_AGENT` names the agent command (default
  `claude`): a single command name, with no arguments. Once the setting is
  set, it wins over `LINEAR_TUI_AGENT`.
- A `harness_profile` reaches the agent in the variable named by
  `LINEAR_TUI_AGENT_PROFILE_VAR`, which the script carries into the new cmux
  terminal. Without that name, `CLAUDE_CONFIG_DIR`, when set, is passed to the
  agent as before. Choose a profile per repository in `config.toml`:

```toml
[agent]
harness = "claude"

[workspaces."~/dev/acme-app"]
harness_profile = "~/.claude-acme"
```

Take the new recipes before choosing Gemini CLI, OpenCode, GitHub Copilot CLI,
Goose, Qwen Code or a custom command. An older copy of a recipe reads only
`LINEAR_TUI_AGENT` and passes the prompt bare, which is right for Claude Code,
Codex, pi and Droid and starts the others the wrong way, and linear-tui cannot
tell. An older `cmux.sh` carries only Claude Code's profile, so a profile for
any other agent is dropped without a message.

Check it with `shellcheck -x examples/handoff/cmux.sh`.

## Seeing and reaching the agents: `cmux-agents.sh`, `cmux-show.sh`

With `terminal = "cmux"` neither script is needed: linear-tui lists and docks
the cmux agents itself. They are for `terminal = "command"`.

Once agents run in cmux, two more scripts let linear-tui mark the issues that
have one and bring an agent beside it:

```toml
[agent]
agents = "/path/to/cmux-agents.sh"
show = "/path/to/cmux-show.sh"
```

- `cmux-agents.sh` lists the cmux terminals that run any built-in agent (or
  the first word of the custom command) in a checkout whose branch names an
  issue. linear-tui gives it their commands in `LINEAR_TUI_AGENT_COMMANDS`.
  An exported `LINEAR_TUI_AGENT` is looked for as well, so an agent that is
  not built in can be marked. Without the list, it looks for
  `LINEAR_TUI_AGENT`, or `claude`.
  - A terminal matches when its program's name is an agent's command, or when
    the program is `node`, `bun` or `deno` and the script's name is. A command
    given by its path is matched by its base name. A program path with a space
    in it is not matched. A wrapper such as `env claude` is not matched. The
    prompt in the arguments is never searched.
  - Another program with an agent's name, such as the `goose` database
    migration tool, is marked while it runs in an issue's checkout. Its
    arguments do not tell it apart from the agent, and a narrower match would
    miss agents started another way, so the recipe does not try.
  - cmux does not say whether an agent is working or waiting, so each is
    listed with the status `unknown`.
- `cmux-show.sh` is run by `g` `w`. It moves the agent's terminal into a split
  to the right of linear-tui, or, when it is already there, back to a
  workspace named after the issue. Nothing is restarted. Set
  `LINEAR_TUI_DOCK_FOCUS=true` to move the keyboard to the agent as it docks.

Both need `jq`, and `cmux-show.sh` must be run from a terminal cmux owns,
which is the case when linear-tui runs in one. They use `cmux tree`,
`move-surface`, `split-off`, `break-pane`, and `rename-workspace`.

Check them with `shellcheck examples/handoff/cmux-agents.sh
examples/handoff/cmux-show.sh`.

## host.sh

For any terminal, with no terminal multiplexer: makes a git worktree on
`LINEAR_TUI_BRANCH` at `<repo>-worktrees/<issue>`, like `cmux.sh`, and runs
`linear-tui agent start` there, with the prompt as the agent's first message.
The agent runs in a host process of linear-tui's own, which outlives
linear-tui and the terminal. It refuses when that worktree or branch exists,
and removes what it made when git or the start fails. It needs a linear-tui
built with the embedded terminal (`--features agent-terminal`, see
[agents.md](../../docs/agents.md#install-with-the-embedded-terminal)) on PATH.

- `g` `w` in linear-tui shows the agent's terminal in a pane,
  `linear-tui agent list` shows that it runs and its state, and
  `linear-tui agent stop <issue>` ends it. No pane opens by itself, so an
  agent that stops to ask (a trust or permission prompt) waits unseen until
  you open it, with the issue already picked up. linear-tui adds no flag to skip those prompts, so
  settle them before a hand-off: open the agent once in the repository to
  trust it, or set the agent's own option in its own configuration.
- The agent is chosen as with `cmux.sh`: `LINEAR_TUI_AGENT_COMMAND` when the
  `harness` setting is set, else `LINEAR_TUI_AGENT` (default `claude`). A
  profile folder, or `CLAUDE_CONFIG_DIR` when set, reaches the agent, because
  the host and the agent inherit the script's environment.

Check it with `shellcheck examples/handoff/host.sh`.
