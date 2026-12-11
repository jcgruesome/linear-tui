# Build: aligning Lineup's hand-off with Linear's

Status: approved by James, 2026-12-11. Built in #49 (rename) and the Build dialog PR.

## Why

Linear now has **Build**: on an issue, "select Build or delegate it to Linear"
(docs: Linear cloud coding agent), opening a coding chat in **Workbench**
(`linear.app/build`). It does what Lineup's hand-off does: start a coding
agent on an issue, in the cloud or locally on an existing subscription, with
the issue as context. Lineup's keys and words follow Linear's, so the hand-off
becomes Build.

## What Linear does (checked against its docs and the desktop app)

- `B` on an issue opens the **Build prompt**: pick the environment, model and
  project from drop-downs, and describe the work in a message box. In
  Workbench, `B` starts a new chat. (App, observed by James; docs: Workbench.)
- The issue's **Build button** starts building straight away. The pencil icon
  beside it opens the same prompt as `B`. Linear binds no key to the button.
- The Code composer has an **environment** picker (repository and set-up) and
  a **model** picker ("Default", or a chosen model).
- Sessions are reopened with `O` then `B`, a picker searching chats by title.
- Copy git branch name stays `Ctrl+Shift+.`.

## Decisions

1. **The name stays Lineup.** `linear-tui-build` was proposed and dropped:
   Linear's guidelines forbid "Linear" in a third-party name, and next to
   Linear's own Build product it reads as an official client.
2. **"Hand-off" is gone, everywhere.** No alias, no old spelling read.
3. **`b` opens the Build dialog** on an issue (list row or issue page): Agent,
   Environment, Repository, and a description box prefilled with the issue
   and the notes. `Enter` builds; `Esc` cancels.
4. **Building straight away** is a palette entry, **Build now**, with no key:
   Linear has none for its button.
5. **No model picker yet.** Each agent passes a model differently; added per
   agent later.
6. `g` `h` goes. `g` `w` (go to the issue's agent) stays: it collides with
   nothing in Linear, and an `O` `B` picker would collide with Lineup's `o`.
7. The plain-key `b` alias for copying the branch name goes: `b` is Build.
   Copying stays on `Ctrl+Shift+.` (kitty keyboard protocol) and the palette.

## The rename (first pull request)

| Was | Becomes |
|---|---|
| hand-off, hand off, handed off | build, build, building with / started |
| `lineup issue handoff` | `lineup issue build` |
| `agent.handoff` (the command `terminal = "command"` runs), and its directory key | `agent.build_command`, `workspaces."<path>".build_command` |
| `<state>/handoff/` | `<state>/build/` |
| `examples/handoff/` | `examples/build/` |
| `agent::hand_off`, `handed_off`, `HandoffSettings`, … | `agent::build`, `build_started`, `BuildSettings`, … |
| "this build has no embedded terminal" (a compiled binary) | "this copy of Lineup has no embedded terminal" |

The keys: `g` `h` becomes `b` (as Build now does today, until the dialog
lands), and copying the branch name loses its `b` alias. An old
`agent.handoff` in config.toml is reported as an unknown key, as any other is.

## The Build dialog (second pull request)

A popup over the board, like the issue-creation form:

- **Agent**: the built-in agents and `custom`, preselected from the chosen
  repository's settings.
- **Environment**: Lineup's own terminal, cmux, or your command
  (`agent.terminal`), preselected the same way.
- **Repository**: the team's repositories (or the one Lineup runs in).
- **Description**: the first message, prefilled with the issue and the notes,
  editable.

`Enter` on the form builds with those choices; the issue is picked up as now.
Nothing is saved back to config.toml. The command line keeps building with
the settings (`lineup issue build`), with options for the agent, environment
and repository.
