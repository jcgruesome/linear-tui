#!/bin/sh
# List the coding agents running in cmux, for linear-tui's `agents` setting.
#
# An agent is a cmux terminal running one of the agent commands in a git
# checkout whose branch names an issue (feat/eng-42-fix-login is ENG-42).
# Prints JSON in the shape linear-tui reads: {"version":1,"agents":[...]},
# each agent's "pane" the cmux surface that `cmux-show.sh` moves and "agent"
# the command that matched.
#
# A process is matched by its command alone, compared exactly with each
# command: the base name of the first word of its arguments, or, when that is
# `node`, `bun` or `deno`, the base name of the second (a script run by one of
# them). The rest of the arguments are never searched, because the prompt is
# there. Words are split on spaces, so a program path with a space in it is not
# matched. A wrapper such as `env claude` is not matched either, and neither is
# a file that merely shares an agent's name, as in `vim pi`.
#
# Another program with an agent's name, such as the `goose` database migration
# tool, is marked while it runs in an issue's checkout. Its arguments do not
# tell it apart from the agent (both can run with none), and narrowing the
# match by them would miss real agents started another way.
#
# Reads (yours):
#   LINEAR_TUI_AGENT_COMMANDS   the agent commands to look for, separated by
#                               spaces (linear-tui sets it; empty is unset)
#   LINEAR_TUI_AGENT            one more command to look for, beside the list
#                               (an agent outside the built-in ones); alone,
#                               when there is no list (default: claude)
#
#   [agent]
#   agents = "/path/to/cmux-agents.sh"
set -eu
set -f
LC_ALL=C
export LC_ALL

if [ -n "${LINEAR_TUI_AGENT_COMMANDS:-}" ]; then
  # linear-tui always sets the list; an agent exported by hand is not in it.
  names="$LINEAR_TUI_AGENT_COMMANDS ${LINEAR_TUI_AGENT:-}"
else
  names="${LINEAR_TUI_AGENT:-claude}"
fi
command -v cmux >/dev/null 2>&1 || { echo "cmux is not on PATH" >&2; exit 1; }
command -v jq >/dev/null 2>&1 || { echo "jq is not on PATH" >&2; exit 1; }

# Sets `agent` and `dir` to the agent on a terminal and its directory, or
# leaves `agent` empty. Word splitting is on, globbing is off (set -f).
find_agent() {
  agent=""
  dir=""
  for pid in $(ps -t "$1" -o pid= 2>/dev/null); do
    args="$(ps -p "$pid" -o args= 2>/dev/null)" || continue
    # shellcheck disable=SC2086
    set -- $args
    first="${1-}"
    second="${2-}"
    target="${first##*/}"
    case "$target" in
      node | bun | deno) target="${second##*/}" ;;
    esac
    for name in $names; do
      # A command given as a path is matched, and reported, by its base name.
      name="${name##*/}"
      [ -n "$name" ] || continue
      if [ "${first##*/}" = "$name" ] || [ "$target" = "$name" ]; then
        agent="$name"
        dir="$(lsof -a -d cwd -p "$pid" -Fn 2>/dev/null | sed -n 's/^n//p')"
        return 0
      fi
    done
  done
}

CMUX_QUIET=1 cmux tree --all --json |
  jq -r '.windows[].workspaces[] | .ref as $ws | .title as $title
         | .panes[].surfaces[] | select(.type == "terminal" and .tty != null)
         | [.ref, .tty, $ws, $title] | @tsv' |
  while IFS="$(printf '\t')" read -r surface tty workspace title; do
    find_agent "$tty"
    [ -n "$agent" ] && [ -n "$dir" ] || continue
    branch="$(git -C "$dir" branch --show-current 2>/dev/null)" || continue
    issue="$(printf '%s' "$branch" | grep -oE '[A-Za-z][A-Za-z0-9]*-[0-9]+' | head -n 1 | tr '[:lower:]' '[:upper:]')"
    [ -n "$issue" ] || continue
    jq -cn --arg pane "$surface" --arg workspace "$workspace" --arg label "$title" \
      --arg agent "$agent" --arg cwd "$dir" --arg issue "$issue" \
      '{pane: $pane, workspace: $workspace, workspace_label: $label, agent: $agent,
        status: "unknown", cwd: $cwd, issue: $issue}'
  done | jq -cs '{version: 1, agents: .}'
