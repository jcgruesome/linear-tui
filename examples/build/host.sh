#!/bin/sh
# Hand a Linear issue to a coding agent that lineup hosts itself, in any
# terminal, with no terminal multiplexer.
#
# For the issue lineup passes in, this script
#   1. makes a git worktree on the issue's branch, beside the repository, at
#      <repo>-worktrees/<issue, lower case>, and refuses when it exists;
#   2. runs `lineup agent start` there, with the prompt's text as the
#      agent's first message.
# It returns once the agent has started; it does not wait for it. The agent
# then runs in the background, in a host process of lineup's own: it
# outlives lineup and the terminal. This needs a lineup built with
# the embedded terminal (`--features agent-terminal`), and `lineup` on
# PATH.
#
# Differences from cmux.sh:
#   - No workspace opens: `g w` in lineup shows the agent's terminal in a
#     pane, `lineup agent list` shows that it runs and its state, and
#     `lineup agent stop <issue>` ends it. No pane opens by itself, so an
#     agent that stops to ask (a trust or permission prompt, as `claude` does
#     by default) waits unseen until you open it, with the issue already
#     picked up.
#     lineup adds no flag to skip those prompts, so settle them before a
#     build: open the agent once in the repository to trust it, or set the
#     agent's own option in its own configuration.
#   - The prompt reaches the agent as its first argument, read from
#     LINEUP_PROMPT_FILE before this script returns, so the file is not
#     copied.
#   - A profile folder variable (CLAUDE_CONFIG_DIR or the one named by
#     LINEUP_AGENT_PROFILE_VAR) needs no handling here: the host and the
#     agent inherit this script's environment, so it reaches the agent.
#
# Reads (set by lineup):
#   LINEUP_ISSUE        issue identifier, e.g. ENG-42
#   LINEUP_BRANCH       branch to create (required)
#   LINEUP_PROMPT_FILE  the prompt
#   LINEUP_WORKSPACE    the repository's path
#   LINEUP_AGENT_COMMAND  the agent's command and the words before the
#                           prompt, e.g. `goose run -s -t`; set when the
#                           `harness` setting is; the prompt is added last
#   LINEUP_AGENT        the first word of that, e.g. goose
# Reads (yours):
#   LINEUP_AGENT        agent on PATH, when the command is not given
#                           (default: claude)
#   CLAUDE_CONFIG_DIR       reaches the agent when set; so does the folder
#                           of a `harness_profile`, whose variable the host
#                           and the agent inherit
#
# Point `build_command` at it in lineup's config.toml:
#
#   [agent]
#   build_command = "/path/to/host.sh"
#
#   # a different agent and profile for one repository:
#   [workspaces."/path/to/repo"]
#   harness = "codex"
#   harness_profile = "~/.codex-acme"
#
# A variable written into the build line wins over `harness_profile`, so
# remove it when you set the setting.
set -eu
# Byte-wise character ranges, whatever the user's locale.
LC_ALL=C
export LC_ALL

fail() {
  echo "$*" >&2
  exit 1
}

# The agent is the words of LINEUP_AGENT_COMMAND when lineup gives it
# (split on blanks, never read as shell), else the one word LINEUP_AGENT.
if [ -n "${LINEUP_AGENT_COMMAND:-}" ]; then
  set -f
  # shellcheck disable=SC2086 # splitting on blanks is the point
  set -- $LINEUP_AGENT_COMMAND
  set +f
  [ $# -gt 0 ] || fail "LINEUP_AGENT_COMMAND has no words"
else
  set -- "${LINEUP_AGENT:-claude}"
fi
agent="$1"
# A word that starts with a dash would be read as an option by `command -v`.
case "$agent" in
-*) fail "not an agent: $agent" ;;
esac
command -v lineup >/dev/null 2>&1 || fail "lineup is not on PATH"
command -v "$agent" >/dev/null 2>&1 || fail "$agent is not on PATH"
[ -n "${LINEUP_BRANCH:-}" ] || fail "LINEUP_BRANCH is empty"
case "${LINEUP_ISSUE:-}" in
'' | -* | *[!A-Za-z0-9-]*) fail "not an issue identifier: ${LINEUP_ISSUE:-}" ;;
esac
[ -r "${LINEUP_PROMPT_FILE:-}" ] || fail "cannot read LINEUP_PROMPT_FILE: ${LINEUP_PROMPT_FILE:-}"

repo="$LINEUP_WORKSPACE"
slug="$(printf '%s' "$LINEUP_ISSUE" | tr '[:upper:]' '[:lower:]')"
path="$(dirname "$repo")/$(basename "$repo")-worktrees/$slug"
[ ! -e "$path" ] || fail "already building: $path (remove that worktree and its branch to build it again)"

git -C "$repo" rev-parse --verify -q "refs/heads/$LINEUP_BRANCH" >/dev/null &&
  fail "branch already exists: $LINEUP_BRANCH"

created=""

# Remove only what this run made.
undo() {
  [ -n "$created" ] || return 0
  git -C "$repo" worktree remove --force "$path" >/dev/null 2>&1 || true
  git -C "$repo" branch -D "$LINEUP_BRANCH" >/dev/null 2>&1 || true
}

# Ctrl-C or an ordinary kill mid-run undoes the worktree. SIGKILL, which is
# how lineup ends a command at its time limit, cannot be caught.
trap 'undo; exit 1' INT TERM HUP
# Neither the path nor the branch exists yet, so from here on both are ours.
created=1
out="$(git -C "$repo" worktree add -q -b "$LINEUP_BRANCH" "$path" 2>&1)" || {
  undo
  fail "git could not make the worktree: $(printf '%s\n' "$out" | head -n 1)"
}

prompt="$(cat "$LINEUP_PROMPT_FILE")" || {
  undo
  fail "could not read $LINEUP_PROMPT_FILE"
}

# `agent start` is the point of no return: once it has returned the agent is
# running, so a signal arriving during the call must never undo the worktree
# (a shell runs a trap only after the foreground command returns). Ignore
# signals here and decide from its exit status alone.
trap '' INT TERM HUP
out="$(lineup agent start "$LINEUP_ISSUE" --cwd "$path" -- "$@" "$prompt" 2>&1)" || {
  undo
  trap - INT TERM HUP
  fail "lineup could not start the agent: $out"
}
trap - INT TERM HUP
