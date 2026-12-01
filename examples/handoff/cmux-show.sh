#!/bin/sh
# Bring an agent's terminal beside linear-tui in cmux, or send it back, for
# linear-tui's `show` setting (`g w`).
#
# The agent keeps running throughout: cmux moves its terminal, nothing is
# restarted. Run from the terminal linear-tui is in, this script
#   - docks: moves the agent's terminal into a split to the right of
#     linear-tui, sending back any agent docked there before;
#   - undocks: when the agent is already beside linear-tui, moves it to a
#     workspace of its own, named after the issue.
#
# Reads (set by linear-tui):
#   LINEAR_TUI_ISSUE   issue identifier, e.g. ENG-42
#   LINEAR_TUI_PANE    the agent's cmux surface, from cmux-agents.sh
# linear-tui's own terminal is found by its tty, so this must be run from
# a terminal cmux owns.
# Reads (yours):
#   LINEAR_TUI_DOCK_FOCUS   "true" to move the keyboard to the agent when it
#                           docks (default: false, it stays on linear-tui)
#
#   [agent]
#   show = "/path/to/cmux-show.sh"
set -eu
LC_ALL=C
export LC_ALL
CMUX_QUIET=1
export CMUX_QUIET

fail() {
  echo "$*" >&2
  exit 1
}

command -v cmux >/dev/null 2>&1 || fail "cmux is not on PATH"
command -v jq >/dev/null 2>&1 || fail "jq is not on PATH"
case "${LINEAR_TUI_ISSUE:-}" in
'' | -* | *[!A-Za-z0-9-]*) fail "not an issue identifier: ${LINEAR_TUI_ISSUE:-}" ;;
esac
case "${LINEAR_TUI_PANE:-}" in
surface:*[!0-9]* | '') fail "not a cmux surface: ${LINEAR_TUI_PANE:-}" ;;
surface:*) ;;
*) fail "not a cmux surface: ${LINEAR_TUI_PANE:-}" ;;
esac
agent="$LINEAR_TUI_PANE"

tree="$(cmux tree --all --json)" || fail "cmux did not answer"
# The workspace ref a surface is in.
workspace_of() {
  printf '%s' "$tree" | jq -r --arg s "$1" \
    '.windows[].workspaces[] | select(any(.panes[].surfaces[]; .ref == $s)) | .ref' |
    head -n 1
}
# linear-tui's own pane and workspace, by the terminal this runs on.
tty="$(ps -o tty= -p $$ | tr -d ' ')"
me="$(printf '%s' "$tree" | jq -r --arg tty "$tty" \
  '.windows[].workspaces[].panes[] | select(any(.surfaces[]; .tty == $tty)) | .ref' | head -n 1)"
here="$(printf '%s' "$tree" | jq -r --arg tty "$tty" \
  '.windows[].workspaces[] | select(any(.panes[].surfaces[]; .tty == $tty)) | .ref' | head -n 1)"
[ -n "$me" ] && [ -n "$here" ] || fail "linear-tui is not running in a cmux terminal"
agent_ws="$(workspace_of "$agent")"
[ -n "$agent_ws" ] || fail "the agent's terminal is gone: $agent"

# Move a docked surface to a workspace of its own, named after its issue.
undock() {
  out="$(cmux break-pane --surface "$1" --workspace "$here" --no-focus 2>&1)" ||
    fail "cmux could not move the agent back: $out"
  # cmux answers before the move shows in its tree: look until it has.
  moved="$here"
  tries=0
  while [ "$moved" = "$here" ] && [ "$tries" -lt 20 ]; do
    tries=$((tries + 1))
    sleep 0.1
    tree="$(cmux tree --all --json)"
    moved="$(workspace_of "$1")"
  done
  # Only ever name the agent's new workspace, never linear-tui's own.
  if [ -n "$moved" ] && [ "$moved" != "$here" ]; then
    cmux rename-workspace --workspace "$moved" "$2" >/dev/null 2>&1 || true
  fi
}

# Which agent this workspace has docked, if any: "<surface> <issue>".
state="${TMPDIR:-/tmp}/linear-tui-dock-$(printf '%s' "$here" | tr -c 'A-Za-z0-9' '-')"

if [ "$agent_ws" = "$here" ]; then
  undock "$agent" "$LINEAR_TUI_ISSUE"
  rm -f "$state"
  exit 0
fi

# Another agent may be docked here: send it back first.
if [ -r "$state" ]; then
  read -r docked docked_issue <"$state" || true
  if [ -n "${docked:-}" ] && [ "$(workspace_of "$docked")" = "$here" ]; then
    undock "$docked" "${docked_issue:-agent}"
  fi
  rm -f "$state"
fi

out="$(cmux join-pane --target-pane "$me" --surface "$agent" --workspace "$agent_ws" --no-focus 2>&1)" ||
  fail "cmux could not bring the agent here: $out"
out="$(cmux split-off --surface "$agent" right --workspace "$here" \
  --focus "${LINEAR_TUI_DOCK_FOCUS:-false}" 2>&1)" ||
  fail "cmux could not split the agent off: $out"
printf '%s %s\n' "$agent" "$LINEAR_TUI_ISSUE" >"$state"
# The workspace the agent left holds nothing of ours now; cmux refuses to
# close it if anything else still runs there.
cmux close-workspace --workspace "$agent_ws" >/dev/null 2>&1 || true
