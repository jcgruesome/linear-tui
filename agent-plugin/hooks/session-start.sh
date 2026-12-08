#!/bin/sh
# SessionStart hook for Claude Code and Codex. What it prints becomes
# context for the session — no prompt is sent, no turn is taken.
#
# It prints only when lineup is installed and has something for this
# repository: a recorded view, or a worktree tied to an issue. Anywhere else
# the session gets nothing. `lineup context` exits non-zero when there is
# nothing to report (and older lineup has no `context`), which is what
# keeps this quiet.

command -v lineup >/dev/null 2>&1 || exit 0

# The session's directory, from the hook input; hooks also run in it.
cwd="$(sed -n 's/.*"cwd"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
[ -n "$cwd" ] && [ -d "$cwd" ] || cwd="$PWD"

context="$(lineup context --workspace "$cwd" 2>/dev/null)" || exit 0
issue="$(printf '%s\n' "$context" | sed -n 's/^This worktree is for \*\*\([^*]*\)\*\*.*/\1/p' | head -n 1)"

cat <<'TEXT'
lineup (a terminal UI for Linear) is used in this repository. When the user
points at what they are looking at in it — "this issue", "the one I have open",
"the top three", "that list" — run `lineup context` first: it prints the page
on their screen, the open issue, and the list with the row under their cursor.

Act on Linear through lineup's CLI, which uses the user's own credentials:
- `lineup issue show <ID>` — fields, description, sub-issues, comments
- `lineup issue comment <ID> <body>` — `-` as the body reads it from stdin;
  `--reply-to <comment-id>` replies in a thread; `issue comment edit|delete
  <ID> <comment-id>` fixes or removes your own comment
- `lineup issue status <ID> <state>` — a state name of the issue's team
- `lineup issue update <ID> [--title] [--description -] [--priority]
  [--assignee] [--estimate] [--label]... [--unlabel]... [--project] [--cycle]
  [--parent]` — `none` empties a field
- `lineup issue create --team <key> --title <text> [--description <text>]`
- `lineup issue list --team <key>|--mine|--view|--project` and `issue search`
- `lineup project …`, `milestone …`, `team show <key>`, `cycle list`,
  `view list`, `favorite list` — everything the TUI shows or changes
Add `--json` for JSON. Without an instruction to change an issue, only comment;
move or edit it (to Done, a new title, anything else) only when asked.

To show the user something, or check lineup by using it, work the running
TUI: `lineup tui screen` reads it, `tui press <keys>`, `tui run <command>`,
`tui type <text>`, and `tui open <ID>` act, each answering with the new screen.
TEXT
if [ -n "$issue" ]; then
  printf '\nThis worktree is for %s (from its branch name).\n' "$issue"
fi
