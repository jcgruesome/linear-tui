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
