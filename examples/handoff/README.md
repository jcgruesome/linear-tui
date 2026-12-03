# Hand an issue to a coding agent

linear-tui can hand the issue you are looking at to a coding agent. It does not
start the agent itself: it runs a command you configure, and that command does
whatever fits your terminal. `cmux.sh` here is a worked example.

```toml
[agent]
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

For a cmux user: makes a git worktree on `LINEAR_TUI_BRANCH` at
`<repo>-worktrees/<issue>`, opens a cmux workspace named after the issue in it,
and starts the agent there with the prompt as its first message. It refuses
when that worktree exists, with `already handed off: <path> (remove that
worktree and its branch to hand it off again)`, and removes what it made when
git or cmux fails.

- `LINEAR_TUI_AGENT` names the agent command (default `claude`): a single command name, with no
  arguments.
- `CLAUDE_CONFIG_DIR`, when set, is passed to the agent. Choose a profile per
  repository in `config.toml`:

```toml
[workspaces."/path/to/repo"]
handoff = "CLAUDE_CONFIG_DIR=/path/to/profile /path/to/cmux.sh"
```

Check it with `shellcheck -x examples/handoff/cmux.sh`.

## Seeing and reaching the agents: `cmux-agents.sh`, `cmux-show.sh`

Once agents run in cmux, two more scripts let linear-tui mark the issues that
have one and bring an agent beside it:

```toml
[agent]
agents = "/path/to/cmux-agents.sh"
show = "/path/to/cmux-show.sh"
```

- `cmux-agents.sh` lists the cmux terminals that run the agent (`claude`, or
  `LINEAR_TUI_AGENT`) in a checkout whose branch names an issue. cmux does
  not say whether an agent is working or waiting, so each is listed with the
  status `unknown`.
- `cmux-show.sh` is run by `g` `w`. It moves the agent's terminal into a split
  to the right of linear-tui, or, when it is already there, back to a
  workspace named after the issue. Nothing is restarted. Set
  `LINEAR_TUI_DOCK_FOCUS=true` to move the keyboard to the agent as it docks.

Both need `jq`, and `cmux-show.sh` must be run from a terminal cmux owns,
which is the case when linear-tui runs in one. They use `cmux tree`,
`join-pane`, `split-off`, `break-pane`, and `rename-workspace`.

Check them with `shellcheck examples/handoff/cmux-agents.sh
examples/handoff/cmux-show.sh`.

## host.sh

For any terminal, with no terminal multiplexer: makes a git worktree on
`LINEAR_TUI_BRANCH` at `<repo>-worktrees/<issue>`, like `cmux.sh`, and runs
`linear-tui agent start` there, with the prompt as the agent's first message.
The agent runs in a host process of linear-tui's own, which outlives
linear-tui and the terminal. It refuses when that worktree or branch exists,
and removes what it made when git or the start fails. It needs a linear-tui
built with the embedded terminal (`--features agent-terminal`, or a release
binary that has it) on PATH.

- The agent cannot be seen yet: `linear-tui agent list` shows that it runs
  and its state, and `linear-tui agent stop <issue>` ends it. An agent that
  stops to ask (a trust or permission prompt) waits there unseen, with the
  issue already picked up, so configure the agent to run without prompts.
- `LINEAR_TUI_AGENT` names the agent command (default `claude`), and
  `CLAUDE_CONFIG_DIR`, when set, reaches the agent, as with `cmux.sh`.

Check it with `shellcheck examples/handoff/host.sh`.
