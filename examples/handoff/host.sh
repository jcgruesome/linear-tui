#!/bin/sh
# Hand a Linear issue to a coding agent that linear-tui hosts itself, in any
# terminal, with no terminal multiplexer.
#
# For the issue linear-tui passes in, this script
#   1. makes a git worktree on the issue's branch, beside the repository, at
#      <repo>-worktrees/<issue, lower case>, and refuses when it exists;
#   2. runs `linear-tui agent start` there, with the prompt's text as the
#      agent's first message.
# It returns once the agent has started; it does not wait for it. The agent
# then runs in the background, in a host process of linear-tui's own: it
# outlives linear-tui and the terminal. This needs a linear-tui built with
# the embedded terminal (`--features agent-terminal`, or a release binary
# that has it), and `linear-tui` on PATH.
#
# Differences from cmux.sh:
#   - No workspace opens, and the agent's terminal cannot be seen at all for
#     now: `linear-tui agent list` shows that it runs and its state, and
#     `linear-tui agent stop <issue>` ends it. Showing it inside linear-tui
#     comes in a later release. Until then you cannot reply to the agent: one
#     that stops to ask (a trust or permission prompt, as `claude` does by
#     default) waits there unseen, with the issue already picked up. Configure
#     the agent to run without prompts before you use this recipe.
#   - The prompt reaches the agent as its first argument, read from
#     LINEAR_TUI_PROMPT_FILE before this script returns, so the file is not
#     copied.
#   - CLAUDE_CONFIG_DIR needs no handling here: the host and the agent
#     inherit this script's environment, so it reaches the agent when set.
#
# Reads (set by linear-tui):
#   LINEAR_TUI_ISSUE        issue identifier, e.g. ENG-42
#   LINEAR_TUI_BRANCH       branch to create (required)
#   LINEAR_TUI_PROMPT_FILE  the prompt
#   LINEAR_TUI_WORKSPACE    the repository's path
# Reads (yours):
#   LINEAR_TUI_AGENT        agent command on PATH (default: claude)
#   CLAUDE_CONFIG_DIR       reaches the agent when set
#
# Point `handoff` at it in linear-tui's config.toml:
#
#   [agent]
#   handoff = "/path/to/host.sh"
#
#   # a different Claude profile for one repository:
#   [workspaces."/path/to/repo"]
#   handoff = "CLAUDE_CONFIG_DIR=/path/to/profile /path/to/host.sh"
set -eu
# Byte-wise character ranges, whatever the user's locale.
LC_ALL=C
export LC_ALL

fail() {
  echo "$*" >&2
  exit 1
}

agent="${LINEAR_TUI_AGENT:-claude}"
command -v linear-tui >/dev/null 2>&1 || fail "linear-tui is not on PATH"
command -v "$agent" >/dev/null 2>&1 || fail "$agent is not on PATH"
[ -n "${LINEAR_TUI_BRANCH:-}" ] || fail "LINEAR_TUI_BRANCH is empty"
case "${LINEAR_TUI_ISSUE:-}" in
'' | -* | *[!A-Za-z0-9-]*) fail "not an issue identifier: ${LINEAR_TUI_ISSUE:-}" ;;
esac
[ -r "${LINEAR_TUI_PROMPT_FILE:-}" ] || fail "cannot read LINEAR_TUI_PROMPT_FILE: ${LINEAR_TUI_PROMPT_FILE:-}"

repo="$LINEAR_TUI_WORKSPACE"
slug="$(printf '%s' "$LINEAR_TUI_ISSUE" | tr '[:upper:]' '[:lower:]')"
path="$(dirname "$repo")/$(basename "$repo")-worktrees/$slug"
[ ! -e "$path" ] || fail "already handed off: $path (remove that worktree and its branch to hand it off again)"

git -C "$repo" rev-parse --verify -q "refs/heads/$LINEAR_TUI_BRANCH" >/dev/null &&
  fail "branch already exists: $LINEAR_TUI_BRANCH"

created=""

# Remove only what this run made.
undo() {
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

prompt="$(cat "$LINEAR_TUI_PROMPT_FILE")" || {
  undo
  fail "could not read $LINEAR_TUI_PROMPT_FILE"
}

# `agent start` is the point of no return: once it has returned the agent is
# running, so a signal arriving during the call must never undo the worktree
# (a shell runs a trap only after the foreground command returns). Ignore
# signals here and decide from its exit status alone.
trap '' INT TERM HUP
out="$(linear-tui agent start "$LINEAR_TUI_ISSUE" --cwd "$path" -- "$agent" "$prompt" 2>&1)" || {
  undo
  trap - INT TERM HUP
  fail "linear-tui could not start the agent: $out"
}
trap - INT TERM HUP
