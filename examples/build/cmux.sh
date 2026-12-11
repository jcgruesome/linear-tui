#!/bin/sh
# Hand a Linear issue to a coding agent in a new cmux workspace.
#
# For the issue lineup passes in, this script
#   1. makes a git worktree on the issue's branch, beside the repository, at
#      <repo>-worktrees/<issue, lower case>, and refuses when it exists;
#   2. opens a cmux workspace named after the issue in that worktree;
#   3. starts the agent there with the prompt's text as its first message.
# It returns once the workspace is open; it does not wait for the agent.
#
# Reads (set by lineup):
#   LINEUP_ISSUE        issue identifier, e.g. ENG-42
#   LINEUP_BRANCH       branch to create (required)
#   LINEUP_PROMPT_FILE  the prompt; copied, as lineup deletes its own
#   LINEUP_WORKSPACE    the repository's path
#   LINEUP_AGENT_COMMAND  the agent's command and the words before the
#                           prompt, e.g. `goose run -s -t`; set when the
#                           `harness` setting is; the prompt is added last
#   LINEUP_AGENT        the first word of that, e.g. goose
#   LINEUP_AGENT_PROFILE_VAR  name of the agent's own profile variable,
#                           e.g. CLAUDE_CONFIG_DIR, set with a profile folder;
#                           that variable is passed on to the agent
# Reads (yours):
#   LINEUP_AGENT        agent on PATH, when the command is not given
#                           (default: claude)
#   CLAUDE_CONFIG_DIR       passed on to the agent when set, and no profile
#                           variable is named
#
# Point `build_command` at it in lineup's config.toml:
#
#   [agent]
#   build_command = "/path/to/cmux.sh"
#
#   # a different agent and profile for one repository:
#   [workspaces."/path/to/repo"]
#   harness = "codex"
#   harness_profile = "~/.codex-acme"
#
# A variable written into the build line wins over `harness_profile`, so
# remove it when you set the setting.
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
command -v cmux >/dev/null 2>&1 || fail "cmux is not on PATH"
command -v "$agent" >/dev/null 2>&1 || fail "$agent is not on PATH"
[ -n "${LINEUP_BRANCH:-}" ] || fail "LINEUP_BRANCH is empty"
# The name of the variable to carry into the new terminal is spliced into
# shell below, so it must be a plain name.
profile_var="${LINEUP_AGENT_PROFILE_VAR:-CLAUDE_CONFIG_DIR}"
case "$profile_var" in
[0-9]* | *[!A-Za-z0-9_]*) fail "not a variable name: LINEUP_AGENT_PROFILE_VAR=$profile_var" ;;
esac
case "${LINEUP_ISSUE:-}" in
'' | -* | *[!A-Za-z0-9-]*) fail "not an issue identifier: ${LINEUP_ISSUE:-}" ;;
esac

repo="$LINEUP_WORKSPACE"
slug="$(printf '%s' "$LINEUP_ISSUE" | tr '[:upper:]' '[:lower:]')"
path="$(dirname "$repo")/$(basename "$repo")-worktrees/$slug"
[ ! -e "$path" ] || fail "already building: $path (remove that worktree and its branch to build it again)"

git -C "$repo" rev-parse --verify -q "refs/heads/$LINEUP_BRANCH" >/dev/null &&
  fail "branch already exists: $LINEUP_BRANCH"

prompt=""
created=""

# Remove only what this run made.
undo() {
  [ -z "$prompt" ] || rm -f "$prompt"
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

prompt="$(mktemp "${TMPDIR:-/tmp}/lineup-prompt.XXXXXX")" || {
  undo
  fail "could not create a temporary prompt file"
}
chmod 600 "$prompt"
cp "$LINEUP_PROMPT_FILE" "$prompt" || {
  undo
  fail "could not copy $LINEUP_PROMPT_FILE"
}

cmd=""
# The new terminal does not inherit this environment, so carry the profile
# variable across. The name was checked above.
eval "profile_value=\"\${$profile_var:-}\""
if [ -n "$profile_value" ]; then
  cmd="$profile_var=$(quote "$profile_value") "
fi
for word in "$@"; do
  cmd="$cmd$(quote "$word") "
done
cmd="$cmd\"\$(cat $(quote "$prompt"))\"; rm -f $(quote "$prompt")"

# cmux is the point of no return: once it has opened the workspace the agent
# is running, so a signal arriving during the call must never undo the
# worktree (a shell runs a trap only after the foreground command returns).
# Ignore signals here and decide from cmux's exit status alone.
trap '' INT TERM HUP
# CMUX_QUIET keeps cmux's deprecation notices out of the error shown to the
# user, which is the first line this script prints to stderr.
out="$(CMUX_QUIET=1 cmux new-workspace --name "$LINEUP_ISSUE" --cwd "$path" --command "$cmd" 2>&1)" || {
  undo
  trap - INT TERM HUP
  fail "cmux could not open a workspace: $out"
}
trap - INT TERM HUP
