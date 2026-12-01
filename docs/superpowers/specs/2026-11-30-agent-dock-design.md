# See and reach agents from linear-tui, outside herdr

Status: draft, awaiting approval. Date: 2026-11-30.

## Intent

After handing an issue off, the user wants the agent beside the board: see
which issues have an agent, and bring one agent's terminal next to linear-tui
on a key, without leaving it. Agents must keep running when linear-tui quits.

## What exists

linear-tui already shows agents on issue rows and jumps to one with `g w`,
but only inside herdr: it reads `<state>/herdr/agents.json`, which the herdr
plugin writes, and `g w` is refused elsewhere. A hand-off (`g h`) starts an
agent through the user's own command and works anywhere.

## Goals

- Outside herdr, issue rows mark issues that have a live agent.
- `g w` on such an issue brings its agent beside linear-tui; `g w` again
  sends it back. A second agent takes the first one's place.
- linear-tui learns nothing about cmux. A configured command does the work,
  as with `handoff`.
- A working cmux recipe.

## Non-goals

- A terminal drawn inside linear-tui's own frame (libghostty). Possible
  later, for terminals other than cmux.
- Agent state beyond what the recipe can tell (see "Left open").

## Anti-goals

- A dock or undock must never restart or kill the agent.
- herdr users must see no change.

## Approaches considered

- **A. tmux keeps the agents, linear-tui embeds a terminal with
  libghostty-vt.** Works in any terminal; a pseudo-terminal, key
  passthrough, a renderer, and a native dependency to build and maintain.
- **B, C. linear-tui's own agent host.** No outside dependency; amounts to
  writing a small tmux.
- **D. The terminal that already owns the agents moves them (chosen).** cmux
  can move a running terminal into a split beside another and back (checked
  by hand: `join-pane`, `split-off`, `break-pane`). The agent is drawn by a
  real terminal, survives linear-tui, and linear-tui gains two settings.

## Design

### Settings (under `[agent]`, overridable per workspace, like `handoff`)

- `agents`: a command that prints the live agents as JSON, in the shape of
  the herdr plugin's `agents.json`. Outside herdr, linear-tui runs it when it
  starts, after each hand-off and each `g w`, and every 10 seconds while it
  has focus. (My call: polling is simple and the command is cheap.) Output
  that does not parse shows one warning and counts as no agents.
- `show`: a command run for `g w`, with `LINEAR_TUI_ISSUE`, the agent's
  `LINEAR_TUI_PANE` (the `pane` from `agents`), and `LINEAR_TUI_WORKSPACE`.
  It toggles: it docks the agent, or sends a docked one back. Same rules as
  `handoff`: `sh -c`, 30 seconds, first line of stderr shown on failure.

### The use case

`agent::jump` changes: inside herdr it stays as it is. Outside herdr it is
refused when no `show` command is configured (the refusal names the
setting) or no agent works on the issue; otherwise it asks for the `show`
command to be run. The CLI gets `linear-tui issue agent <ID>`, which does
the same, so the rule is reachable headless.

### The cmux recipe (`examples/handoff/`)

- `cmux-agents.sh`: lists cmux terminals whose directory is a checkout on a
  branch naming an issue, and prints them as agents.
- `cmux-show.sh`: if the agent is not beside linear-tui, moves it into a
  split to the right of the terminal linear-tui runs in; otherwise sends it
  back to a workspace of its own, named after the issue. Before docking a
  second agent it sends the first back.

## Testing

- One test per rule of the changed use case; config tests for the two
  settings and their workspace overrides.
- TUI tests: rows mark agents from the command's output; `g w` runs `show`.
- By hand, in cmux, with a stub agent: hand off, see the marker, dock,
  undock, dock a second, quit linear-tui and confirm the agent lives.

## Risks

- **Only as good as the terminal.** Outside cmux and herdr nothing changes
  until someone writes a recipe for that terminal.
- **Polling cost.** A slow `agents` command would run every 10 seconds; it
  gets a 5 second limit and is skipped while one is still running.
- **cmux's CLI may change.** The recipe is an example, checked by
  shellcheck, not by CI against cmux.

## Left open

- **Agent status.** herdr reports working / waiting / idle. The cmux recipe
  can only say "an agent is here" unless cmux exposes more; rows would show
  one neutral marker. To confirm while building.
- The exact marker and the name of the CLI command.
