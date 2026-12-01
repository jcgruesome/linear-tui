#!/bin/sh
# List the coding agents running in cmux, for linear-tui's `agents` setting.
#
# An agent is a cmux terminal running the agent command in a git checkout
# whose branch names an issue (feat/eng-42-fix-login is ENG-42). Prints JSON
# in the shape linear-tui reads: {"version":1,"agents":[...]}, each agent's
# "pane" the cmux surface that `cmux-show.sh` moves.
#
# cmux does not say whether an agent is working or waiting, so every agent
# is reported with the status "unknown".
#
# Reads (yours):
#   LINEAR_TUI_AGENT   the agent's command name (default: claude)
#
#   [agent]
#   agents = "/path/to/cmux-agents.sh"
set -eu
LC_ALL=C
export LC_ALL

agent="${LINEAR_TUI_AGENT:-claude}"
command -v cmux >/dev/null 2>&1 || { echo "cmux is not on PATH" >&2; exit 1; }
command -v jq >/dev/null 2>&1 || { echo "jq is not on PATH" >&2; exit 1; }

# The directory of the agent running on a terminal, or nothing.
agent_dir() {
  for pid in $(ps -t "$1" -o pid= 2>/dev/null); do
    name="$(ps -p "$pid" -o comm= 2>/dev/null)" || continue
    [ "${name##*/}" = "$agent" ] || continue
    lsof -a -d cwd -p "$pid" -Fn 2>/dev/null | sed -n 's/^n//p'
    return 0
  done
}

CMUX_QUIET=1 cmux tree --all --json |
  jq -r '.windows[].workspaces[] | .ref as $ws | .title as $title
         | .panes[].surfaces[] | select(.type == "terminal" and .tty != null)
         | [.ref, .tty, $ws, $title] | @tsv' |
  while IFS="$(printf '\t')" read -r surface tty workspace title; do
    dir="$(agent_dir "$tty")"
    [ -n "$dir" ] || continue
    branch="$(git -C "$dir" branch --show-current 2>/dev/null)" || continue
    issue="$(printf '%s' "$branch" | grep -oE '[A-Za-z][A-Za-z0-9]*-[0-9]+' | head -n 1 | tr '[:lower:]' '[:upper:]')"
    [ -n "$issue" ] || continue
    jq -cn --arg pane "$surface" --arg workspace "$workspace" --arg label "$title" \
      --arg agent "$agent" --arg cwd "$dir" --arg issue "$issue" \
      '{pane: $pane, workspace: $workspace, workspace_label: $label, agent: $agent,
        status: "unknown", cwd: $cwd, issue: $issue}'
  done | jq -cs '{version: 1, agents: .}'
