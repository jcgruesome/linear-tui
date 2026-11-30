#!/bin/sh
# Hand a Linear issue to a coding agent in a new cmux workspace.
#
# For the issue linear-tui passes in, this script
#   1. makes a git worktree on the issue's branch, beside the repository, at
#      <repo>-worktrees/<issue, lower case>, and refuses when it exists;
#   2. opens a cmux workspace named after the issue in that worktree;
#   3. starts the agent there with the prompt's text as its first message.
# It returns once the workspace is open; it does not wait for the agent.
#
# Reads (set by linear-tui):
#   LINEAR_TUI_ISSUE        issue identifier, e.g. ENG-42
#   LINEAR_TUI_BRANCH       branch to create (required)
#   LINEAR_TUI_PROMPT_FILE  the prompt; copied, as linear-tui deletes its own
#   LINEAR_TUI_WORKSPACE    the repository's path
# Reads (yours):
#   LINEAR_TUI_AGENT        agent command on PATH (default: claude)
#   CLAUDE_CONFIG_DIR       passed on to the agent when set
#
# Point `handoff` at it in linear-tui's config.toml:
#
#   [agent]
#   handoff = "/path/to/cmux.sh"
#
#   # a different Claude profile for one repository:
#   [workspaces."/path/to/repo"]
#   handoff = "CLAUDE_CONFIG_DIR=/path/to/profile /path/to/cmux.sh"
set -eu
# Byte-wise character ranges and sed, whatever the user's locale.
LC_ALL=C
export LC_ALL

fail() {
  echo "$*" >&2
  exit 1
}

# Single-quote a value so any shell reads it back as one literal word.
quote() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

agent="${LINEAR_TUI_AGENT:-claude}"
command -v cmux >/dev/null 2>&1 || fail "cmux is not on PATH"
command -v "$agent" >/dev/null 2>&1 || fail "$agent is not on PATH"
[ -n "${LINEAR_TUI_BRANCH:-}" ] || fail "LINEAR_TUI_BRANCH is empty"
case "${LINEAR_TUI_ISSUE:-}" in
'' | -* | *[!A-Za-z0-9-]*) fail "not an issue identifier: ${LINEAR_TUI_ISSUE:-}" ;;
esac

repo="$LINEAR_TUI_WORKSPACE"
slug="$(printf '%s' "$LINEAR_TUI_ISSUE" | tr '[:upper:]' '[:lower:]')"
path="$(dirname "$repo")/$(basename "$repo")-worktrees/$slug"
[ ! -e "$path" ] || fail "already handed off: $path (remove that worktree and its branch to hand it off again)"

git -C "$repo" rev-parse --verify -q "refs/heads/$LINEAR_TUI_BRANCH" >/dev/null &&
  fail "branch already exists: $LINEAR_TUI_BRANCH"

prompt=""
created=""

# Remove only what this run made.
undo() {
  [ -z "$prompt" ] || rm -f "$prompt"
  [ -n "$created" ] || return 0
  git -C "$repo" worktree remove --force "$path" >/dev/null 2>&1 || true
  git -C "$repo" branch -D "$LINEAR_TUI_BRANCH" >/dev/null 2>&1 || true
}

# Ctrl-C or an ordinary kill mid-run undoes the worktree. SIGKILL, which is
# how linear-tui ends a command at its time limit, cannot be caught.
trap 'undo; exit 1' INT TERM HUP
# Neither the path nor the branch exists yet, so from here on both are ours.
created=1
out="$(git -C "$repo" worktree add -q -b "$LINEAR_TUI_BRANCH" "$path" 2>&1)" || {
  undo
  fail "git could not make the worktree: $(printf '%s\n' "$out" | head -n 1)"
}

prompt="$(mktemp "${TMPDIR:-/tmp}/linear-tui-prompt.XXXXXX")" || {
  undo
  fail "could not create a temporary prompt file"
}
chmod 600 "$prompt"
cp "$LINEAR_TUI_PROMPT_FILE" "$prompt" || {
  undo
  fail "could not copy $LINEAR_TUI_PROMPT_FILE"
}

cmd=""
if [ -n "${CLAUDE_CONFIG_DIR:-}" ]; then
  cmd="CLAUDE_CONFIG_DIR=$(quote "$CLAUDE_CONFIG_DIR") "
fi
cmd="$cmd$(quote "$agent") \"\$(cat $(quote "$prompt"))\"; rm -f $(quote "$prompt")"

# cmux is the point of no return: once it has opened the workspace the agent
# is running, so a signal arriving during the call must never undo the
# worktree (a shell runs a trap only after the foreground command returns).
# Ignore signals here and decide from cmux's exit status alone.
trap '' INT TERM HUP
# CMUX_QUIET keeps cmux's deprecation notices out of the error shown to the
# user, which is the first line this script prints to stderr.
out="$(CMUX_QUIET=1 cmux new-workspace --name "$LINEAR_TUI_ISSUE" --cwd "$path" --command "$cmd" 2>&1)" || {
  undo
  trap - INT TERM HUP
  fail "cmux could not open a workspace: $out"
}
trap - INT TERM HUP
