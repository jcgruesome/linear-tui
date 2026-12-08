# shellcheck shell=bash disable=SC2034
# Shared by the lineup plugin's scripts. Sourced, never run.
#
# Every herdr call goes through "$H" (HERDR_BIN_PATH), which works whatever
# socket or session herdr is using. Failures are reported on stderr, which
# herdr keeps in the plugin log (`herdr plugin log list --plugin jcgruesome.lineup`).

# herdr runs plugin commands with a minimal PATH; add the usual install
# locations of lineup and jq.
PATH="${HOME}/.cargo/bin:${HOME}/.local/bin:${HOME}/.nix-profile/bin:/etc/profiles/per-user/${USER:-}/bin:/run/current-system/sw/bin:/opt/homebrew/bin:/usr/local/bin:${PATH:-/usr/bin:/bin}"
export PATH

H="${HERDR_BIN_PATH:-herdr}"
PLUGIN_ID="${HERDR_PLUGIN_ID:-jcgruesome.lineup}"

# User settings: $HERDR_PLUGIN_CONFIG_DIR/config.env, plain KEY=value lines.
# See docs/herdr.md for the keys.
PLACEMENT=overlay
DIRECTION=right
SIZE=
NOTIFY_AGENTS=0
LINEUP_BIN="${LINEUP_BIN:-}"
if [ -n "${HERDR_PLUGIN_CONFIG_DIR:-}" ] && [ -f "$HERDR_PLUGIN_CONFIG_DIR/config.env" ]; then
  # shellcheck disable=SC1091
  . "$HERDR_PLUGIN_CONFIG_DIR/config.env"
fi

fail() {
  printf 'lineup plugin: %s\n' "$*" >&2
  exit 1
}

command -v jq >/dev/null 2>&1 || fail "jq is required but not on PATH"

# config.env written for linear-tui names the binary LINEAR_TUI_BIN, which
# this plugin does not read: refuse rather than run some other lineup.
if [ -n "${LINEAR_TUI_BIN:-}" ] && [ -z "$LINEUP_BIN" ]; then
  fail "LINEAR_TUI_BIN is set, but the plugin reads LINEUP_BIN; rename it in config.env"
fi

# The lineup binary: LINEUP_BIN, else the first on PATH.
lineup_bin() {
  if [ -n "$LINEUP_BIN" ]; then
    printf '%s\n' "$LINEUP_BIN"
  else
    command -v lineup 2>/dev/null
  fi
}

# lineup's state directory, where it keeps view snapshots and the
# requests it leaves for this plugin.
lineup_state() {
  local bin
  bin="$(lineup_bin)" || return 1
  "$bin" paths --json | jq -r '.state'
}

# The directory the invocation is about: the focused pane's live directory,
# else the workspace's.
context_cwd() {
  context_json | jq -r '.focused_pane_cwd // .workspace_cwd // empty'
}

# The invocation context herdr passed, or `{}`.
context_json() {
  if [ -n "${HERDR_PLUGIN_CONTEXT_JSON:-}" ]; then
    printf '%s' "$HERDR_PLUGIN_CONTEXT_JSON"
  else
    printf '{}'
  fi
}

# Pane ids in workspace $1 whose foreground process is lineup.
lineup_panes() {
  "$H" pane list --workspace "$1" 2>/dev/null |
    jq -r '.result.panes[]?.pane_id' |
    while IFS= read -r pane; do
      [ -n "$pane" ] || continue
      if "$H" pane process-info --pane "$pane" 2>/dev/null |
        jq -e '[.result.process_info.foreground_processes[]?
                | ((.argv0 // (.argv // [])[0] // "") | split("/") | last)]
               | index("lineup") != null' >/dev/null; then
        printf '%s\n' "$pane"
      fi
    done
}

# Show a herdr notification; best effort.
notify() {
  "$H" notification show "$1" --body "${2:-}" >/dev/null 2>&1 || :
}
