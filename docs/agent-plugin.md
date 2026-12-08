# Agent plugin

`agent-plugin/` is a plugin for Claude Code and Codex. It tells a coding agent
that you use Lineup, so "fix this issue" or "comment on the top three" can
work without spelling out IDs: the agent runs `lineup context` to see what
is on your screen, `lineup issue …` to act, and `lineup tui …` to work
the running TUI itself (see [cli.md](cli.md)).

It needs Lineup 0.7.0 or newer on the agent's `PATH`, and works with or
without herdr. `lineup tui …` came after 0.9.0; with an older Lineup
the agent still has `context` and `issue`.

## Install

```sh
# Claude Code (or /plugin in a session)
claude plugin marketplace add jcgruesome/lineup
claude plugin install lineup@lineup

# Codex
codex plugin marketplace add jcgruesome/lineup
codex plugin add lineup@lineup
```

Codex asks you to review and trust the plugin's hook before it runs.

The plugin was called `linear-tui` before 0.14.0. Install this one and
uninstall the old one; once `linear-tui` itself is gone, the old plugin's hook
falls silent on its own ([upgrading.md](upgrading.md)).

## What it adds

**A SessionStart hook** (`hooks/session-start.sh`). When a session starts,
resumes, or is cleared or compacted, it prints about a dozen lines that the
agent receives as context: when to run `lineup context`, the `issue`
commands — reading, commenting and replying, editing and deleting its own
comments, changing state, updating fields, filing — the rule that an issue is
only moved or edited when you ask, and that it can
work the running TUI — `lineup tui screen` to read it, `tui press`,
`tui run`, `tui type`, and `tui open` to act, each answering with the new
screen — to show you something or to check Lineup by using it. Inside a
worktree whose branch names an issue it adds `This worktree is for ENG-42`.

It prints only when Lineup is installed and `lineup context` has
something for the repository: a recorded view (you have opened Lineup there)
or a worktree issue. In other repositories the plugin does not add extra
context.

No prompt is sent. This differs from the herdr plugin's `NOTIFY_AGENTS` notice
([herdr.md](herdr.md)): a prompt spends the agent's first turn, renames a Claude
Code session, can collide with what you are typing, and reads as something you
said. Context from a hook does none of that.

**A `lineup` skill** (`skills/lineup/SKILL.md`), which the agent loads
when you refer to something on your screen without naming it, or ask it to
comment on, move, or file an issue. It explains how to read `lineup context`
(numbered rows, `← cursor`, stale views), the `issue` commands — `issue list`,
`issue update`, and comment ids included — the `project`, `milestone`, `team`,
`cycle`, `view`, and `favorite` commands, so an agent can do whatever the TUI
does without reaching for Linear's API, and working the
TUI: reading the screen, pressing keys, running palette commands, typing, and
`lineup --headless` when no Lineup is open.

## Layout

```text
.claude-plugin/marketplace.json     the Claude Code marketplace (repository root)
.agents/plugins/marketplace.json    the Codex marketplace
agent-plugin/
  .claude-plugin/plugin.json        Claude Code manifest
  .codex-plugin/plugin.json         Codex manifest
  hooks/hooks.json                  read by both
  hooks/session-start.sh
  skills/lineup/SKILL.md
```

Both agents pass `CLAUDE_PLUGIN_ROOT` to plugin hooks and run them in the
session's directory. Bump `version` in both `plugin.json` files when the plugin
changes; release-plz only versions the crate.

## Checked

- Claude Code 2.1 with `--plugin-dir agent-plugin`: in a worktree on
  `me/eng-42-checkout`, a new session named `lineup context` and ENG-42
  without running anything; in an unrelated directory it knew neither.
- Codex 0.139: the hook format, `CLAUDE_PLUGIN_ROOT`, and plain-text output as
  context follow Codex's hook documentation, but a live session has not been
  checked yet.
