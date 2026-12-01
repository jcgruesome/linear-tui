# Hand an issue off to a coding agent

Status: draft, awaiting approval. Date: 2026-11-30.

## Intent

The user runs most Linear work through Claude Code: one issue, one lane (git
worktree), one branch, one PR. Today starting that work means leaving
linear-tui, typing "new lane, work on ENG-42" into a fresh Claude Code
session in the right profile, and updating the issue by hand. The goal is one
key on an issue in linear-tui that starts an agent on it in a new terminal
pane, so the board is where work begins and the Linear desktop app is not
needed for it.

linear-tui already lets an agent see the screen (`linear-tui context`), act on
Linear (`linear-tui issue …`), and receive notes (`Ctrl+S`), but notes only
reach an agent that already exists (in herdr) or the clipboard. Nothing starts
an agent.

## Goals

- From an issue row or an open issue, one action starts a coding agent on that
  issue in a new terminal pane, in its own checkout.
- The same action from the command line (`linear-tui issue handoff <ID>`), so
  an agent can hand an issue to another agent.
- The issue reflects that it was picked up: assigned to me, moved to a started
  state.
- Works for two Linear workspaces that use two Claude Code profiles
  (`CLAUDE_CONFIG_DIR`), chosen by the directory linear-tui runs in.
- A working recipe for cmux, the terminal the user works in.

## Non-goals (each is a follow-up of its own)

- Handing off a whole project (fan-out over its open issues).
- Showing agent state on issue rows outside herdr.
- Inbox, triage, initiatives, and other gaps against the Linear desktop app.
- Encoding the user's own issue rules (priority, due date) in `issue create`.
- A prompt template file. The command can reword the prompt itself.

## Anti-goals

- linear-tui must not learn about terminals, git worktrees, lanes, Claude
  Code, or profiles. Those stay in the command the user configures, as every
  herdr call stays in the herdr plugin today.
- Nothing personal (paths, profile names, the user's worktree helper) lands in the
  repository. The fork should stay upstreamable to k1-c/linear-tui.
- A hand-off that failed to start must not leave the issue looking picked up.

## Approaches considered

**A. A command the user configures (chosen).** linear-tui writes the prompt to
a private file and runs one configured command with the issue's details in
environment variables. The command makes the checkout, opens the pane, and
starts the agent. Costs one script outside the binary; keeps linear-tui
ignorant of everything on the anti-goal list, and works with any terminal and
any agent.

**B. Built-in drivers.** linear-tui creates the worktree and opens panes in
tmux, Ghostty, and cmux itself. No configuration, but it bakes one person's
lane conventions and three terminals' quirks into Rust, duplicates the
user's own worktree helper, and is unlikely to be accepted upstream.

**C. Generalize the herdr outbox.** Hand-off writes a request file and a
per-terminal plugin delivers it. Most consistent with the existing herdr
design, but needs a watcher or plugin per terminal: too much machinery for the
need.

The user picked A, with cmux as the first recipe.

## Design

### The use case

A new use case in `src/core/usecase/agent.rs`, `hand_off`, named as the user
would say it: **Hand an issue off to a coding agent**. Its rules:

1. It is refused when no hand-off command is configured, and the refusal says
   which setting to add.
2. It is refused when an agent is already known to work on the issue (herdr's
   agent list), and the refusal points to `g w`. (My call: prevents a second
   lane for one issue. Outside herdr no agents are known, so the command
   itself must refuse duplicates; the cmux recipe does, because creating an
   existing worktree fails.) The rule holds on the command line too: the
   `Host` port gains a way to read herdr's agent list, read only when
   `HERDR_BIN_PATH` is set, as the TUI only watches it inside herdr, and
   empty otherwise. (My call.)
3. The prompt names the issue (identifier, title, URL), carries every unsent
   note written about that issue, and ends with the existing hint line on
   `linear-tui issue show` and `linear-tui context`. Notes about other issues
   or the view are left alone.
4. Only once the command has exited successfully:
   - the issue is assigned to me when it has no assignee; an issue assigned
     to someone else is left with them;
   - the issue moves to its team's first started state when it is in triage,
     backlog, or an unstarted state; an issue already started, completed, or
     cancelled keeps its state;
   - the notes that went into the prompt are cleared.
   In the TUI these are judged against the issue as linear-tui holds it when
   the command answers, as every other change on screen is; it is not read
   again from Linear first. The doc comment says so. (My call.)
5. When the command fails (non-zero exit, could not be run, or timed out),
   nothing in Linear changes, the notes stay, and the user sees the first
   line of what the command printed to stderr.

The use case returns a request for the outside world to run the command; a
second step (as `issue::created` follows `issue::create`) applies rule 4 when
the command's answer comes back. Naming and exact split are the builder's,
following `docs/development.md` ("The use case layer").

### How the command is run (my calls)

- Setting: `handoff` under `[agent]`, overridden by `handoff` under
  `[workspaces."<path>"]`. The first goes in `KNOWN_KEYS`, the second in
  `WORKSPACE_KEYS`.
- It is run with `sh -c`, working directory the repository linear-tui was
  started in, with the values passed as environment variables, never spliced
  into the command text (an issue title is untrusted input for a shell):

  | Variable | |
  | --- | --- |
  | `LINEAR_TUI_ISSUE` | `ENG-42` |
  | `LINEAR_TUI_TITLE` | The issue's title |
  | `LINEAR_TUI_URL` | Its linear.app URL |
  | `LINEAR_TUI_BRANCH` | The branch name Linear suggests |
  | `LINEAR_TUI_PROMPT_FILE` | Path of the prompt, a file only the user can read |
  | `LINEAR_TUI_WORKSPACE` | The repository's path |

  This differs from the `{{placeholder}}` sketch shown when approaches were
  discussed; environment variables are the safer form of the same idea.
- The prompt file lives under the state directory (`linear-tui paths`), in
  `handoff/`. linear-tui deletes prompt files older than a day whenever it
  writes a new one; the command may delete its own sooner.
- The command is expected to return as soon as the pane is open. It runs off
  the UI thread with its output captured, and is given 30 seconds; the status
  line shows that a hand-off is under way. At the limit linear-tui kills the
  `sh` process and reports that the outcome is unknown and Linear was not
  changed. Processes the command already started may survive; the message
  says to look for a pane before trying again.
- `tui run "Hand off to agent"` waits at most `SETTLE_TIMEOUT` (15 seconds)
  for the screen to settle, so it can answer before a slow command does. The
  screen it returns then shows the hand-off still under way.
- Windows: `sh -c` is Unix-only. The builder checks what the project supports
  today and either uses the platform shell or refuses with a clear message.

### In the TUI

- A row in `BINDINGS`, available on an issue row and in the issue detail,
  with a help-overlay row in the Agent section, a status-bar hint, and the
  palette entry "Hand off to agent".
- Key: proposed `g h`. The `g` chords in use are `a b e m v p c w`. The
  builder confirms against Linear's own shortcuts before settling, per
  AGENTS.md, and records it in the "Differences from Linear" table.
- Unlike `g w`, it is not herdr-only.
- On success the status line says where the issue went, and the row shows the
  new assignee and state at once.

### On the command line

`linear-tui issue handoff <ID> [--note <text> | -] [--json]`, with a
`Covers:` line naming the use case. `--note` (or stdin with `-`) stands in for
the notes a person would have written in the TUI. It uses the configuration
of the directory it is run in, prints the issue as it now stands, and fails on
stderr with a non-zero exit like every other command.

### The cmux recipe

A documented example script, in the repository next to the herdr plugin (the
builder picks the directory; `examples/handoff/cmux.sh` is my suggestion),
checked by `shellcheck`. It:

1. creates a git worktree on `$LINEAR_TUI_BRANCH` beside the repository, and
   fails if one exists;
2. opens a cmux workspace named after the issue in that worktree
   (`cmux new-workspace --name … --cwd … --command …`);
3. starts `claude` there with the prompt file's text as the first message.
   cmux starts the pane, not the script, so `CLAUDE_CONFIG_DIR` is passed on
   inside `--command`.

It reads `CLAUDE_CONFIG_DIR` from its environment, so a profile is chosen in
configuration, not in the script:

```toml
[agent]
handoff = "~/.config/linear-tui/handoff.sh"

[workspaces."~/dev/shop"]
handoff = "CLAUDE_CONFIG_DIR=path/to/agent-profile ~/.config/linear-tui/handoff.sh"
```

The user's own copy (outside the repository, set up when this ships) swaps
step 1 for the user's own worktree helper, with the issue identifier in the
branch name, so branches keep naming their issue and herdr-style
agent matching keeps working.

### Documentation

`docs/agents.md` (a new section, before the herdr one), `docs/cli.md`,
`docs/configuration.md`, `docs/keybindings.md`, and the agent plugin's skill
text so agents know `issue handoff` exists (bump the plugin version in both
`plugin.json` files).

## Testing

- One test per rule above in `agent.rs`, each refusal and each "left alone"
  included, in the form `tests/usecase_spec.rs` enforces.
- Configuration: the workspace setting wins over `[agent]`; unknown-key
  checks still pass.
- TUI state tests for the binding in both contexts and for the success and
  failure answers.
- End to end: a scenario whose configured command is a stub that records its
  environment and prompt file, then asserts the issue's assignee and state;
  and one whose stub fails, asserting nothing changed. The harness sets
  configuration through `XDG_CONFIG_HOME`, which only Linux honours, so
  these scenarios prove themselves in CI (the `e2e` label), not on macOS.
- `mise run verify`, then work the real binary through `linear-tui --headless`
  as `docs/development.md` describes, with a stub command. On macOS the
  config directory cannot be moved, so this check edits the real
  `config.toml` for its duration and acts on a real workspace: use one
  throwaway issue and restore the file. A config-directory override is not
  part of this change. (My call.)

## Risks

- **A hung command leaves doubt.** It is killed at 30 seconds, but a pane it
  already asked for may still appear, on an issue Linear shows as untouched
  and with the notes still queued. The message says so, so a retry is not
  made blind.
- **Assign and status are two changes.** If the second is refused by Linear,
  the existing `issue::change_refused` path takes it back on screen; the
  agent is already running, so the user is told which change did not land.
- **Shell configuration is a way to run arbitrary commands.** That is already
  true of `$EDITOR`; the config file is the user's own, and issue data never
  reaches the command line, only the environment.
- **Prompt files hold issue text and notes on disk.** They are owner-only and
  pruned after a day.

## Left to the builder

- The exact names of the request, the answer message, and the refusals.
- Where the command is executed (`src/infra/`, beside `herdr.rs` and
  `editor.rs`) and how its answer returns as a `Message`.
- The final key, after checking Linear's shortcuts.
- The recipe's directory and whether it also covers tmux.
- Whether to open one pull request or split the recipe and docs from the
  binary change.
