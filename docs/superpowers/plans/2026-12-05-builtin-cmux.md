# cmux as a Built-in Place for Agents Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** With `agent.terminal = "cmux"`, `g h` opens a cmux workspace named after the issue running linear-tui's launcher (worktree, setup and agent all in that terminal) and docks it beside linear-tui at once for a person in a cmux terminal; the cmux agents mark their rows with no `jq`; `g w` docks an agent and sends back the one docked before.

**Architecture:** The pure parts live in the core: the rule that tells an agent's process (`entity::agent_named`, the rule `cmux-agents.sh` ships), the shape of `cmux tree --all --json` and the calls made from it (`entity/cmux.rs`), the quoting of the workspace's command, and the docking rules (`usecase::agent::dock`). `agent::hand_off` gains `Terminal::Cmux`, judged like `embedded` through the same look at the repository, which also looks for the cmux program. `src/infra/cmux/` runs cmux, `ps`, `lsof` and `git` as programs with argument vectors: it opens the workspace, lists the agents in a background watch, and carries out a dock. A dock after a hand-off is asked by the TUI for a person, as the embedded pane is opened.

**Tech Stack:** Rust (MSRV 1.88 for the default build; cmux support needs no feature), `serde_json`, cmux CLI 0.65.2, `ps`, `lsof`, `git` run as programs.

**Spec:** `docs/superpowers/specs/2026-12-02-lineup-settings-design.md`: "Where the agent appears" (the `cmux` bullet), the `agent.cmux` rule under "The settings", "The launcher" (the shell kept open in cmux), "Amended 2026-12-05" item 4, and "Amended 2026-12-05 (cmux)", which is the authority where they differ. Builds on `docs/superpowers/plans/2026-12-05-builtin-handoff.md`. Also read `docs/superpowers/specs/2026-11-30-agent-dock-design.md` (what `g w` docking means) and `examples/handoff/cmux.sh`, `cmux-agents.sh`, `cmux-show.sh`, which stay the reference for `terminal = "command"` and for every cmux call below.

## Global Constraints

- **Safety, every task:**
  - Tests and agents never read or write the real config or state directory. A test that runs the binary or reads config sets `HOME`, `XDG_CONFIG_HOME` and `LINEAR_TUI_STATE_DIR` to a scratch directory; unit tests pass paths explicitly (`*_with` twins taking `path: &OsStr`, a state dir, an `exe`).
  - Never start the TUI (`cargo run` with no subcommand), and never run `linear-tui config`, `auth`, `agent`, `tui` or `issue handoff` against the real config or a running instance.
  - **Tests NEVER run the real cmux.** cmux is a stub in a scratch `bin/`; the program a test hands linear-tui is that stub's absolute path; the test `PATH` is the scratch `bin/`, `/usr/bin`, `/bin` and git's directory only, asserted to hold no `cmux`, no agent and no `linear-tui` outside the scratch `bin/` (as `tests/recipes.rs`'s `safe_path` and `assert_stubs_win` do), and never `/Applications/cmux.app/Contents/Resources/bin`. `ps` and `lsof` are stubs too wherever agents are listed or docked.
  - Never kill a process the test did not start. No test runs a real coding agent.
  - Guard against "Text file busy" on Linux as `tests/launcher.rs` does: a `RwLock` taken to write a stub and shared to start a process. Unit tests in `src/infra/cmux/` keep one such lock in their shared test support.
  - Tests wait on events (a file written, a process exited, a channel answered), never on sleeps standing in for events. Product code that waits for cmux takes its number of looks and the pause between them as parameters, so tests pass a pause of zero.
  - Git tests use scratch repositories with the git environment of `tests/recipes.rs` (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_AUTHOR_*`, `GIT_COMMITTER_*`), never the network, never this repository.
  - **The control channel never docks, focuses or sends keys to an agent's terminal.** Each task says whether the control channel may run what it adds.
- **Build:** MSRV 1.88 for the default build (no std API newer than 1.88; `cargo +1.88 check --locked --all-targets` when that toolchain is installed). cmux support builds and runs without the `agent-terminal` feature. On a system without Unix processes (Windows), the settings load and save, and a cmux hand-off, listing or dock is refused with `cmux needs a Unix system`. `mise` is not installed: run cargo directly. Binary crate: `cargo test <filter>`, never `--lib`. No new dependency (no `regex`).
- **No Linear value in shell text; cmux runs with an argument vector.** cmux is run with `Command::new(program).args(..)`, `CMUX_QUIET=1` in its environment (as the scripts set it), never through `sh`. The one argument cmux runs as shell text, `new-workspace --command`, is built by `entity::command_text` from linear-tui's own program path, `agent`, `launch`, `--keep-open`, the launch file's path, `--` and the agent's plain words; a word holding `'`, `\` or a control character is refused. How each Linear value reaches cmux: the identifier as the argument after `--name` and after `rename-workspace --`, only once `is_identifier` accepts it (else `Refusal::NotAnIdentifier`); title, branch and prompt only in the launch file (owner-only, deleted once read); never on cmux's command line. A surface is passed only when `is_surface` accepts it (`surface:` and digits).
- **linear-tui never adds a flag that skips an agent's trust or permission prompts.** A prompt shows in the cmux terminal.
- **Layers** (`tests/architecture.rs`): `src/core` does no I/O; `src/interface/tui` names neither `crate::infra` nor `tokio`; `src/infra` names neither `ratatui` nor `crossterm`. `src/infra/cmux/` may call `crate::core::usecase::agent::dock` (infra depends on core).
- **Use cases:** rules start in `src/core/usecase/<aggregate>.rs` doc comments, one test per rule, a `///` sentence above each test and a name that reads as the rule (`docs/development.md`, "The use case layer"). Every use case is reachable from the CLI (`Covers:` lines) or listed under "Not from the command line" in `src/interface/cli/mod.rs`, and run end to end or listed under "Not end to end" in `tests/e2e/main.rs`. `tests/usecase_spec.rs` and `tests/architecture.rs` pass after every task. This plan adds one use case, `agent::dock`, and changes `agent::hand_off`, `agent::handed_off`, `agent::jump`, `settings::change` and `settings::list`.
- **Exact values:** `TERMINALS` is `["embedded", "command", "cmux"]`; `terminal` is never `cmux` by default (unset stays `command` when a `handoff` command is set, else `embedded`). `agent.cmux` defaults to `cmux`, set in `[agent]` only. The workspace is named by the issue's identifier. Waiting for cmux to show a new workspace or a move: 20 looks, 100 ms apart (`cmux-show.sh`). Each cmux, `ps`, `lsof` or `git` run gets 5 seconds, then it is killed and counts as a failure; `new-workspace` gets 30 seconds (the hand-off command's limit). The watch runs every 10 seconds and 750 ms after being asked (as `CommandWatch`). A docked agent is split off to the `right`, `--focus false`.
- **Fail fast, no fallbacks.** A missing or wrong setting is refused naming it. One failure the scripts ignore stays ignored, and it is the only one: `close-workspace` of the workspace an agent left (cmux refuses while anything else runs there).
- **Code a later task first uses** carries `#[allow(dead_code, reason = "used by <what>, plan task N")]` (or the module-level `#![allow(..)]`), as plan (a) did, and that task removes it. None is left at the end.
- **Docs and tests use placeholder names only:** `~/dev/acme-app`, `~/.claude-acme`, team key `ENG`.
- **Never an em dash (U+2014)** in anything written: code, comments, docs, messages, commits.
- **Commits:** one per task, conventional, through the `conventional-commit` skill, written by HEREDOC ending with the trailer:

  ```bash
  git commit -m "$(cat <<'EOF'
  <type>(<scope>): <description>

  Claude-Session: https://claude.ai/code/session_018VoNhbNsyTuGLxFqLxZ6Ds
  EOF
  )"
  ```
- **Every task ends with this gate, in order, all passing** (and `shellcheck` on any script it changed; this plan changes none):

  ```bash
  cargo fmt --all
  cargo clippy --all-targets -- -D warnings
  cargo test
  cargo build
  cargo clippy --all-targets --features agent-terminal -- -D warnings
  cargo test --features agent-terminal
  ```

### Every cmux call, and where it comes from

No other cmux call may be added. Each is run as `<agent.cmux> <args…>` with `CMUX_QUIET=1`.

| Args | Used for | Source |
|---|---|---|
| `tree --all --json` | listing agents; finding linear-tui's pane and workspace; a new workspace; a move | `cmux-agents.sh`, `cmux-show.sh`; `cmux tree --help` (`--all`, `--json`) |
| `new-workspace --name <identifier> --cwd <repository> --command <text>` | the hand-off | `cmux.sh`; `cmux new-workspace --help` |
| `join-pane --target-pane <pane> --surface <surface> --workspace <its workspace> --no-focus` | dock | `cmux-show.sh`; `cmux join-pane --help` |
| `split-off --surface <surface> right --workspace <here> --focus false` | dock | `cmux-show.sh`; `cmux split-off --help` |
| `close-workspace --workspace <the agent's old workspace>` (failure ignored) | dock | `cmux-show.sh`; `cmux close-workspace --help` |
| `break-pane --surface <surface> --workspace <here> --no-focus` | send back | `cmux-show.sh`; `cmux break-pane --help` |
| `rename-workspace --workspace <new> -- <identifier>` | send back | `cmux-show.sh`; the `--` from `cmux rename-workspace --help` |

The JSON shape of `cmux tree --all --json` is taken from `cmux-agents.sh`, `cmux-show.sh` and the stub in `tests/recipes.rs`, not from cmux's documentation: `{"windows":[{"workspaces":[{"ref","title","panes":[{"ref"?,"surfaces":[{"ref","type","tty"?}]}]}]}]}`; a pane's `ref` is absent in the recipes' stub, a `tty` may be `null`, other fields are ignored. Whether `tty` reads `ttys003` or `/dev/ttys003` is not settled by the sources (`cmux-show.sh` compares it with `ps -o tty=`, the stub writes `/dev/…`), so ttys are compared by `same_tty`.

## Review Focus

1. **Hostile Linear values:** a title of `$(touch pwned)'; "x" \`y\`` with a newline, a branch of `feat/eng-42-$(id)`, an identifier that is not one (`ENG-42; x`): no shell ever reads them, nothing named `pwned` appears, cmux's arguments hold neither title nor branch, and the odd identifier is refused before anything changes. Tests in Tasks 4 and 1.
2. **`g w` and `g h` through the control channel** (`linear-tui tui press "g w"`, `"g h"`) with `terminal = "cmux"`: `g w` is refused with the keyboard-only words and nothing moves; `g h` opens the workspace and docks nothing, the status saying `g w` docks it. Tests in Tasks 6 and 7.
3. **linear-tui not in a cmux terminal** (run in another terminal with `terminal = "cmux"`): the hand-off opens the workspace with no error and no dock; `g w` says `linear-tui is not running in a cmux terminal` and moves nothing. Tests in Tasks 6 and 7.
4. **The tree as cmux may print it:** a `tty` with or without `/dev/`, `null`, a browser surface, a pane with no `ref`, unknown fields, an empty `windows`. Tests in Task 1.
5. **linear-tui's own program or state directory with a space or a quote** (macOS `~/Library/Application Support`, a home folder named `o'brien`): a space reaches the launcher whole; a quote is refused naming the path, before cmux runs and with no launch file left. Test in Task 4.

---

### Task 1: The core rules: which process is an agent, the tree, the calls

**Files:**
- Modify: `src/core/entity/agent.rs` (`agent_named`, `AgentSource::Cmux`)
- Create: `src/core/entity/cmux.rs` (declare and re-export in `src/core/entity/mod.rs`)

**Interfaces, produces:**

```rust
// entity/agent.rs
pub enum AgentSource { Herdr, Command, Host, /** A cmux terminal, listed by linear-tui. */ Cmux }
/// The agent a process is, from its arguments as `ps -o args=` prints them, or `None`.
pub fn agent_named(args: &str, names: &[String]) -> Option<String>;

// entity/cmux.rs
#[derive(Debug, Clone, PartialEq, Deserialize)] pub struct CmuxTree { pub windows: Vec<Window> }
#[derive(..)] pub struct Window { pub workspaces: Vec<Workspace> }
#[derive(..)] pub struct Workspace { #[serde(rename = "ref")] pub reference: String, #[serde(default)] pub title: String, pub panes: Vec<Pane> }
#[derive(..)] pub struct Pane { #[serde(rename = "ref", default)] pub reference: Option<String>, pub surfaces: Vec<Surface> }
#[derive(..)] pub struct Surface { #[serde(rename = "ref")] pub reference: String, #[serde(rename = "type")] pub kind: String, #[serde(default)] pub tty: Option<String> }
#[derive(Debug, Clone, PartialEq)] pub struct TreeTerminal { pub surface: String, pub tty: String, pub workspace: String, pub title: String }
impl CmuxTree {
    pub fn parse(json: &str) -> Result<CmuxTree, String>;
    /// Every surface of type "terminal" with a tty, in tree order.
    pub fn terminals(&self) -> Vec<TreeTerminal>;
    pub fn workspace_of(&self, surface: &str) -> Option<&str>;
    /// The pane (when it has a ref) and workspace of the terminal on `tty`.
    pub fn place_of_tty(&self, tty: &str) -> Option<(Option<&str>, &str)>;
    /// Workspaces in `self` that `before` does not have, in tree order.
    pub fn new_workspaces(&self, before: &CmuxTree) -> Vec<&str>;
}
/// Whether two ttys are one: equal once a leading `/dev/` is dropped from each.
pub fn same_tty(a: &str, b: &str) -> bool;
/// The issue a branch names: the first `[A-Za-z][A-Za-z0-9]*-[0-9]+`, upper case.
pub fn issue_in_branch(branch: &str) -> Option<String>;
/// `surface:` followed by one or more ASCII digits.
pub fn is_surface(text: &str) -> bool;
/// The text `new-workspace --command` runs: each word in single quotes, joined by spaces;
/// `Err(c)` for the first `'`, `\` or control character.
pub fn command_text(words: &[String]) -> Result<String, char>;
/// The cmux program, and the agent commands a process is looked for by (`commands()` split on spaces).
#[derive(Debug, Clone, PartialEq, Eq)] pub struct Cmux { pub program: String, pub names: Vec<String> }
/// One move of a dock or a send-back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmuxStep {
    BreakPane { surface: String, workspace: String },
    /// After `surface` shows outside `from` in a fresh tree, name its workspace `title`.
    RenameWhenMoved { surface: String, from: String, title: String },
    JoinPane { target_pane: String, surface: String, workspace: String },
    SplitOff { surface: String, workspace: String },
    /// Its failure is not an error: cmux refuses while anything else runs there.
    CloseWorkspace { workspace: String },
}
impl CmuxStep {
    /// cmux's arguments, as in the table of calls; for `RenameWhenMoved`, `moved_to` is the workspace found.
    pub fn args(&self, moved_to: Option<&str>) -> Vec<String>;
}
```

The rule of `agent_named`, copied from `cmux-agents.sh` (write it in its doc comment): the arguments are split on spaces, tabs and newlines; `first` is the first word (none: `None`); `target` is `first` after its last `/`, or, when that is `node`, `bun` or `deno`, the second word after its last `/` (empty when there is none). For each name in `names`, in order, taken after its last `/` and skipped when empty, the process is that agent when `first` after its last `/` equals it or `target` does; the first such name is returned. Nothing else in the arguments is looked at, since the prompt is there. Doc comment of `AgentSource::Cmux`'s listing in Task 5 refers here; there is no second variant of the rule anywhere.

- [ ] **Step 1: Write the failing tests.** In `entity/agent.rs`, one table per rule, each case the one `tests/recipes.rs::cmux_agents` runs against the script (`ALL` = `claude codex gemini pi opencode copilot goose qwen droid mytool`):
  - `a_native_agent_is_named`: `"claude Work on ENG-1"` gives `Some("claude")`; `"mytool --chat x"` gives `mytool`.
  - `an_agent_run_by_node_bun_or_deno_is_named_by_its_script`: `"node /opt/lib/node_modules/x/bin/gemini -i Work"` gives `gemini`; `"/usr/bin/bun /x/pi -p y"` gives `pi`; `"deno run x"` gives `None`.
  - `a_prompt_that_names_an_agent_names_nothing`: `"vim notes.md codex pi claude"` gives `None`; `"claude try codex"` gives `claude`.
  - `a_file_named_like_an_agent_or_a_wrapper_names_nothing`: each of `"vim pi"`, `"less claude"`, `"env claude x"`, `"env FOO=1 claude x"`, `"node FOO=1 claude x"`, `"python3 -m pi x"`, `"claudex x"` gives `None`.
  - `a_name_given_as_a_path_matches_by_its_base_name`: names `["claude", "/opt/bin/mytool"]`: `"/opt/bin/mytool --chat x"` and `"mytool x"` give `mytool`; names `ALL`: `"/usr/local/bin/codex x"` gives `codex`.
  - `odd_names_break_nothing`: names `["-x", "claude"]` with `"claude x"` gives `claude`; names `["*"]` with `"claude x"` gives `None`; names `ALL` with `"node *"` gives `None`; names `["", "pi"]` with `"pi x"` gives `pi`; `""` gives `None`.
  - In `entity/cmux.rs`: `the_tree_is_read_in_the_shape_the_recipes_use` (the recipes' stub JSON, no pane `ref`: one terminal `surface:0`, tty `/dev/ttys000`, `workspace:1`, title `w`); `unknown_fields_are_ignored` (extra `"id"`, `"selected"` keys); `terminals_skip_browsers_and_surfaces_without_a_tty` (`"type":"browser"`, `"tty":null`, no `tty`); `an_empty_tree_has_no_terminals` (`{"windows":[]}`); `a_tree_that_is_not_json_is_an_error`; `a_tty_matches_with_or_without_dev` (`ttys003` / `/dev/ttys003` true both ways; `ttys003` / `ttys004` false); `linear_tuis_place_is_found_by_its_tty` (pane `pane:2`, `workspace:1`; an unknown tty gives `None`); `a_new_workspace_is_one_the_old_tree_lacks`; `the_issue_is_the_first_identifier_in_the_branch` (`feat/eng-42-fix` gives `ENG-42`; `x/eng-42-eng-43` gives `ENG-42`; `1abc-2` gives `ABC-2`; `main`, `release-`, `-42` give `None`; non-ASCII `é-1` gives `None`, no panic); `a_surface_is_surface_and_digits` (`surface:12` yes; `surface:`, `surface:1a`, `workspace:1`, `-x`, ` surface:1` no); `each_word_is_quoted` (`["/Users/a b/linear-tui", "agent", "launch", "--keep-open", "/s/h/ENG-42-1.json", "--", "goose", "run", "-s", "-t"]` gives `'/Users/a b/linear-tui' 'agent' 'launch' '--keep-open' '/s/h/ENG-42-1.json' '--' 'goose' 'run' '-s' '-t'`); `a_quote_backslash_or_control_character_is_refused` (`'`, `\`, `\n`, `\t`, `\u{7}` each give `Err` of that character; `$`, `` ` ``, `*`, `;` and a space are kept, quoted); `each_step_has_cmux_show_shs_arguments` (every variant's `args`, exactly as the table of calls; `RenameWhenMoved` with `Some("workspace:9")` gives `["rename-workspace", "--workspace", "workspace:9", "--", "ENG-7"]`).
- [ ] **Step 2:** Run `cargo test agent_named`, `cargo test entity::cmux` and see them fail to compile.
- [ ] **Step 3: Implement.** `issue_in_branch` scans for each ASCII letter, takes the run of ASCII letters and digits after it, and needs `-` then at least one ASCII digit (greedy); it works on bytes only where they are ASCII, so a multi-byte character ends a run.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): the rules for agents in cmux, in the core`.

### Task 2: A launcher that keeps its terminal open on failure

**Files:**
- Modify: `src/infra/launch/launcher.rs` (`--keep-open`, `Failure`, `keep_open`)
- Modify: `src/main.rs` (after printing a `Failure`)
- Test: `tests/launcher.rs`

**Interfaces, produces:**

```rust
// infra/launch/launcher.rs
pub struct Failure {
    pub step: Step, pub reason: String, pub left: Option<PathBuf>,
    /// `--keep-open` was given.
    pub keep_open: bool,
    /// Where a kept-open shell starts: the worktree left, else the repository, when the file was read.
    pub shell_in: Option<PathBuf>,
}
/// `agent launch [--keep-open] <launch file> -- <agent words…>`.
pub fn launch_from_args(args: &[String]) -> Failure;
/// After a failure with `keep_open`: replace this process with `$SHELL` in `shell_in`
/// (else the current directory); with no `$SHELL`, or one that cannot start, say so and
/// wait for a line on stdin. Returns the exit status for `main` only in that last case (1).
pub fn keep_open(failure: &Failure) -> i32;
```

`USAGE` becomes `usage: linear-tui agent launch [--keep-open] <launch file> -- <agent words>`. The flag is only ever first. With it, after the failure text, the launcher prints `Starting your shell in <dir>; exit it to close this terminal.`, or `$SHELL is not set: press Enter to close this terminal.` Windows: `keep_open` prints the failure's text only and returns 1. The embedded terminal never passes the flag, so `Hosted::agent_words` is unchanged. Control channel: not reachable (the launcher runs inside an agent's terminal).

- [ ] **Step 1: Write the failing tests** in `tests/launcher.rs`, with its `Lab` and `STUBS` lock, a `shell` stub that writes `pwd` to `out/shell-pwd` and exits 0:
  - `with_keep_open_a_failed_setup_starts_the_shell_in_the_worktree_left` (setup `exit 3`, `SHELL=<stub>`: stderr holds `running setup failed` and `was left in place`, `out/shell-pwd` is the worktree, status 0, the agent stub never ran).
  - `with_keep_open_a_failure_before_any_worktree_starts_the_shell_in_the_repository` (a `worktree_command` that adds none).
  - `with_keep_open_an_unreadable_launch_file_starts_the_shell_where_it_runs` (missing file; shell's `pwd` is the launcher's working directory).
  - `with_keep_open_and_no_shell_it_waits_for_enter` (`SHELL` unset, stdin piped with `"\n"` then closed: status 1, output holds `press Enter`).
  - `with_keep_open_a_good_launch_still_becomes_the_agent` (the stub agent's `$$` is the child's pid, as `the_agent_replaces_the_launcher`).
  - `keep_open_after_the_file_is_a_usage_error` (`<file> --keep-open -- claude`: status 1, `reading the launch file failed: usage:`, the file untouched).
  - Existing tests pass unchanged (no flag: a failure exits 1, no shell).
- [ ] **Step 2:** Run `cargo test --test launcher` and see the new ones fail.
- [ ] **Step 3: Implement.** `main` prints the failure to stderr, then exits with `keep_open(&failure)` when `failure.keep_open`, else 1.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): the launcher keeps its terminal open after a failure when asked`.

### Task 3: The `agent.cmux` setting

**Files:**
- Modify: `src/core/entity/settings.rs` (`Kind::Program`, one `DEFINITIONS` row, `is_program`)
- Modify: `src/core/usecase/settings.rs` (the rule in `change`'s doc comment)
- Modify: `src/core/entity/launch.rs` (`HandoffSettings::cmux`)
- Modify: `src/config.rs` (`AgentConfig::cmux`, `KNOWN_KEYS`, load check, `Config::cmux_program`, `handoff_settings`)
- Modify: `src/infra/settings.rs` (round trip), `src/interface/cli/config.rs` (kind name), every `HandoffSettings { .. }` the compiler names in tests

**Interfaces, produces:**

```rust
// entity/settings.rs
pub enum Kind { /* as today */ Program }
/// Why `text` is not a program setting: a name with no `/` (one plain word, not starting
/// with `-`), or a full path (`/…` or `~/…`) with no control character.
pub fn is_program(text: &str) -> Result<(), &'static str>;
// DEFINITIONS, Section::Agents, right after agent.terminal:
// path ["agent", "cmux"], Kind::Program, default Some("cmux"), label "cmux program",
// help "The cmux program, for terminal = cmux: a name found on PATH, or a full path,
// such as /Applications/cmux.app/Contents/Resources/bin/cmux, for an app started
// outside a shell."

// entity/launch.rs
pub struct HandoffSettings { /* as today */ pub cmux: String } // `~/` expanded; "cmux" unless set

// config.rs
pub fn cmux_program(&self) -> String;
```

Rules (add to `settings::change`'s doc comment): a `Program` value is refused when empty (`is empty: unset it instead`), when it has no `/` and is not one plain word or starts with `-` (`a program is a name found on PATH, or a full path`), when it holds a `/` but is neither absolute nor `~/` (`a path must be a full path or start with ~/`), or holds a control character. `agent.cmux` exists only under `[agent]`: `workspaces.*.cmux` is not a setting (my call), so the load warns of it as of any unknown key.

- [ ] **Step 1: Write the failing tests.**
  - `usecase/settings.rs`: `a_cmux_program_by_name_or_full_path_is_kept` (`cmux`, `/Applications/cmux.app/Contents/Resources/bin/cmux`, `~/bin/cmux`, `/opt/my apps/cmux`); `a_relative_or_odd_cmux_program_is_refused` (`bin/cmux`, `""`, `-x`, `cmux --x`, `a\nb`, `cm'ux`); `the_cmux_program_shows_its_default` (row value `cmux`, origin `Default`); update the general row count by one.
  - `infra/settings.rs`: `every_definition_round_trips_through_write_and_read` covers `Kind::Program` with `~/bin/cmux`.
  - `config.rs`: `the_cmux_program_defaults_to_cmux`; `a_full_cmux_path_has_its_home_expanded` (`~/bin/cmux` under a scratch `HOME` passed explicitly as the other home tests do); `a_relative_cmux_program_fails_the_load` (error names `agent.cmux`); `a_directorys_cmux_is_an_unknown_key`; `handoff_settings_carry_the_cmux_program`.
  - `cli/config.rs`: `config_list_shows_the_cmux_program` (Markdown and `--json`).
- [ ] **Step 2:** Run `cargo test settings` and `cargo test config` and see them fail.
- [ ] **Step 3:** Implement. The screen's text field serves `Program` as it serves `Text`.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(settings): agent.cmux, the cmux program`.

### Task 4: `terminal = "cmux"`: a hand-off that opens a cmux workspace

**Files:**
- Modify: `src/core/entity/launch.rs` (`Terminal::Cmux`, `TERMINALS`, `Inspect::cmux`, `Checkout::cmux`, `Checkout::cmux_found`), `src/core/entity/cmux.rs` (`CmuxLaunch`), `src/core/entity/agent.rs` (`Starter::Cmux`), `src/core/entity/settings.rs` (the `terminal` help)
- Modify: `src/core/usecase/agent.rs` (`hand_off`), `src/core/usecase/mod.rs` (`Refusal::CmuxNotFound`), `src/core/usecase/settings.rs` (tests)
- Modify: `src/config.rs` (the load accepts `cmux`)
- Modify: `src/infra/launch/inspect.rs` (looks for the cmux program), `src/infra/launch/mod.rs` (`write_file`, shared)
- Create: `src/infra/cmux/mod.rs` (`run` with a limit, `start`, `start_with`, test support); declare `pub mod cmux;` in `src/infra/mod.rs`
- Modify: `src/infra/dispatch.rs`, `src/runtime.rs` (`external()`), `src/interface/cli/issue.rs` (output line, `--json`), and every `Inspect { .. }`, `Checkout { .. }` and `match` on `Starter` or `Terminal` the compiler names

**Interfaces, consumes:** `command_text`, `Cmux` (Task 1); `--keep-open` (Task 2); `HandoffSettings::cmux` (Task 3); `file::write`, `handoff::check_profile`, `clear_old` (shipped).

**Interfaces, produces:**

```rust
// entity/launch.rs
pub enum Terminal { Embedded, Command, /** A cmux workspace per agent. */ Cmux }
pub const TERMINALS: &[&str] = &["embedded", "command", "cmux"];
pub struct Inspect { /* as today */ pub cmux: Option<String> }   // the cmux program to look for
pub struct Checkout { /* as today */ pub cmux: Option<String>, pub cmux_found: bool } // false when none was asked

// entity/cmux.rs
/// How a cmux hand-off starts: the checkout to make, as an embedded one (its
/// `organization` is `None`), in a workspace of the cmux program.
#[derive(Debug, Clone, PartialEq)]
pub struct CmuxLaunch { pub cmux: Cmux, pub checkout: Embedded }

// entity/agent.rs
pub enum Starter { Command(String), Embedded(Box<Embedded>), Cmux(Box<CmuxLaunch>) }

// usecase/mod.rs
CmuxNotFound(String)  // no `/`: "{0} is not on PATH: set agent.cmux to its full path, such as
                      //   /Applications/cmux.app/Contents/Resources/bin/cmux"
                      // a path: "{0} is not a program linear-tui can run: check agent.cmux"

// infra/launch/mod.rs
/// Check the profile and write the launch file for `launch`'s checkout under `<state>/handoff/`.
pub(crate) fn write_file(launch: &Launch, checkout: &Embedded, state_dir: &Path) -> anyhow::Result<PathBuf>;

// infra/cmux/mod.rs
pub async fn start(launch: &Launch) -> anyhow::Result<()>;
pub fn start_with(launch: &Launch, state_dir: &Path, exe: &Path, path: &OsStr) -> anyhow::Result<()>;
/// Run `program args…` with `CMUX_QUIET=1` and `PATH` = `path`, within `limit`: its stdout,
/// or an error holding the first line it wrote.
pub(crate) fn run(program: &str, args: &[String], path: &OsStr, limit: Duration) -> anyhow::Result<String>;
```

Rules for `hand_off`'s doc comment (one test each). `cmux` follows the `embedded` rules, sharing their code (refactor `embedded(..)` to take where the agent appears), with these differences: no embedded terminal is needed (`panes` is not looked at); the identifier must read as one (`is_identifier`), since it names the workspace, else `NotAnIdentifier`, judged after the agent-already-on refusal; the look asks for `settings.cmux` too, and a look that asked for another cmux program is asked again; with what was found, after the agent's program, cmux not found is refused (`CmuxNotFound(settings.cmux)`); the launch is `Starter::Cmux` with `Cmux { program: settings.cmux, names: commands(settings.harness_command) split on spaces }` and the checkout's `organization` `None`. `handed_off`: a cmux launch has no pane. Control channel: may run it (it opens a workspace, it docks nothing; Task 7 adds the dock for a person only).

`start_with`, in order: refuse without Unix (`cmux needs a Unix system`); `write_file`; the words `[exe, "agent", "launch", "--keep-open", file, "--", agent words…]` through `command_text`, a refused character failing with `<the word> cannot be given to cmux: it holds <char:?>`; then `new-workspace --name <identifier> --cwd <repository> --command <text>`, 30 s; its failure (or a timeout) fails with `cmux could not open a workspace: <first line it wrote>`. Every failure removes the launch file. `run` reads stdout and stderr on threads so a full pipe cannot stall, and kills the child at its limit. `dispatch`: `Starter::Cmux(_)` runs `cmux::start` and answers `Message::HandedOff`. `external()`: `would open a cmux workspace for <identifier>`, with the hand-off's held words. CLI: the line after the summary is `The agent runs in the cmux workspace <identifier>.`; `--json` `"terminal": "cmux"`.

- [ ] **Step 1: Write the failing core tests.**
  - `entity/launch.rs`: `the_ids_read_back` now has `"cmux"` give `Some(Terminal::Cmux)` and `"tmux"` give `None`.
  - `usecase/settings.rs`: `cmux_is_not_a_terminal_yet` becomes `cmux_is_a_terminal` (kept as `Text("cmux")`); `an_unknown_terminal_is_refused_naming_the_three` (`tmux`; words hold `embedded, command, cmux`).
  - `config.rs`: the test that refused `terminal = "cmux"` becomes `cmux_is_a_terminal_the_file_may_set`.
  - `usecase/agent.rs` (helpers `settings(Terminal::Cmux, ..)`, `checkout(..)` gain the cmux fields): `a_cmux_hand_off_first_asks_to_look_for_cmux_too` (`Inspect { cmux: Some("cmux"), program: "claude", .. }`); `a_cmux_hand_off_needs_no_embedded_terminal` (`panes` false still asks to look); `an_embedded_hand_off_looks_for_no_cmux` (`Inspect::cmux` `None`); `a_look_for_another_cmux_program_asks_again`; `cmux_not_found_is_refused_naming_its_setting` (words hold `agent.cmux`, for `cmux` and for `/opt/cmux`); `an_identifier_that_cannot_name_a_workspace_is_refused` (issue identifier `ENG-42; x`: `NotAnIdentifier`, before any look); `a_folder_that_is_not_git_is_refused_in_cmux_too`; `a_cmux_launch_names_its_checkout_and_agent` (`Starter::Cmux` with `Embedded { repository, worktree: Git { .. }, setup, organization: None }`, `cmux.program == "cmux"`, `cmux.names` holds `claude` and `goose`, prompt ends with `WORKTREE_LINE`); `a_cmux_hand_off_has_no_pane_once_started`.
- [ ] **Step 2: Write the failing infra and way-in tests.**
  - `infra/launch/inspect.rs`: `the_cmux_program_is_looked_for_when_asked` (stub `cmux` in the scratch `bin/`: found; another name: not found; `None` asked: `cmux_found` false).
  - `infra/cmux/mod.rs` (`#[cfg(all(test, unix))]`; test support: a `Lab` with scratch `bin/`, `out/`, safe `PATH` asserted as in the Global Constraints, the `STUBS` lock, and a `cmux` stub that appends each call's words NUL-separated with a newline after to `out/calls` and answers `tree` from `tree.json`; a `linear-tui` stub at `exe` that writes its arguments NUL-separated to `out/launcher-args`):
    - `a_hand_off_opens_a_workspace_named_after_the_issue` (calls `== [["new-workspace", "--name", "ENG-42", "--cwd", <repo>, "--command", <text>]]`; the stub saw `CMUX_QUIET=1`).
    - `the_workspaces_command_runs_the_launcher_with_its_launch_file` (run `<text>` with `sh -c`, `env_clear`, the safe `PATH`: `out/launcher-args == ["agent", "launch", "--keep-open", <file>, "--", "goose", "run", "-s", "-t"]`; `<file>` is under `<state>/handoff/`, owner-only, version 1, holds the prompt); the same text through `/bin/bash -c` and `/bin/zsh -c` when they exist.
    - `hostile_linear_values_never_reach_cmux_or_a_shell` (Review Focus 1: title `$(touch pwned)'; "x" \`y\`` plus a newline, branch `feat/eng-42-$(id)`: no call argument holds either, running `<text>` creates no `pwned` in the scratch directory, the launch file holds both byte for byte).
    - `an_exe_path_with_a_space_reaches_the_launcher_whole` and `an_exe_or_state_path_with_a_quote_is_refused_before_cmux_runs` (Review Focus 5: error names the path and `'`; `out/calls` absent; `<state>/handoff/` empty).
    - `cmux_failing_says_so_and_leaves_no_launch_file` (stub prints `boom` to stderr and exits 1: error `cmux could not open a workspace: boom`).
    - `a_missing_profile_folder_stops_a_cmux_launch_before_cmux_runs`.
    - `#[cfg(not(unix))] without_unix_a_cmux_launch_is_refused`.
  - `runtime.rs`: `a_headless_instance_holds_a_cmux_hand_off` (held text `would open a cmux workspace for ENG-42`, answer `Hand-off held: nobody is at the desktop`).
  - `app/agents.rs`: `g_h_in_cmux_looks_then_hands_off` (`Message::Inspected` gives a `Launch` with `Starter::Cmux`).
  - `cli/issue.rs`: `handoff_in_cmux_says_where_the_agent_runs` (last line `The agent runs in the cmux workspace ENG-42.`; `--json` `"terminal": "cmux"`); `handoff_in_cmux_refused_after_the_look_sends_nothing_to_linear` (`cmux_found` false).
- [ ] **Step 3:** Run `cargo test usecase::agent`, `cargo test infra::cmux`, `cargo test inspect`, `cargo test cli::issue` and see them fail.
- [ ] **Step 4: Implement.** `start` runs `start_with` in `spawn_blocking` with the real state dir, `current_exe()` and the process's `PATH`.
- [ ] **Step 5:** Run the task gate.
- [ ] **Step 6:** Commit: `feat(agent): terminal = cmux opens a cmux workspace that runs the launcher`.

### Task 5: The agents in cmux, listed with no `jq`

**Files:**
- Create: `src/infra/cmux/agents.rs` (`agent_on`, `list_with`, `CmuxWatch`)
- Modify: `src/infra/cmux/mod.rs` (`tree_with`)
- Modify: `src/interface/tui/app/agents.rs` (`set_cmux_agents`, `compose_agents`, `cmux_place`), `src/interface/tui/app/mod.rs` (fields)
- Modify: `src/runtime.rs` (the watch beside `listed`)

**Interfaces, consumes:** `agent_named`, `CmuxTree`, `issue_in_branch`, `Cmux`, `AgentSource::Cmux` (Task 1); `run` (Task 4).

**Interfaces, produces:**

```rust
// infra/cmux/mod.rs
/// `tree --all --json`, read; 5 s.
pub(crate) fn tree_with(program: &str, path: &OsStr) -> anyhow::Result<CmuxTree>;
// infra/cmux/agents.rs
/// The agent on one terminal, on the issue its checkout's branch names, or `None`.
pub(crate) fn agent_on(terminal: &TreeTerminal, names: &[String], path: &OsStr) -> Option<AgentLink>;
/// The agents in cmux terminals now: `agent_on` for each terminal of the tree.
pub fn list_with(cmux: &Cmux, path: &OsStr) -> anyhow::Result<Vec<AgentLink>>;
pub struct CmuxWatch { /* as CommandWatch */ }
impl CmuxWatch {
    pub fn start(cmux: Cmux) -> Self;                 // every 10 s, 750 ms after `ask`
    pub fn poll(&mut self) -> Option<Vec<AgentLink>>; // when the answer changed
    pub fn ask(&self);
}

// app
impl App {
    pub fn set_cmux_agents(&mut self, agents: Vec<AgentLink>);
    /// `Some` while the terminal of the directory linear-tui runs in is cmux.
    pub fn cmux_place(&self) -> Option<Cmux>;
}
```

`list_with`, per terminal of the tree in order (the calls of `cmux-agents.sh`, each as a program): `ps -t <tty> -o pid=`; per pid in order `ps -p <pid> -o args=` (a failure skips that pid: it ended) and `agent_named(args, &cmux.names)`; for the first match, `lsof -a -d cwd -p <pid> -Fn` (the line after `n`; none skips the terminal), `git -C <cwd> branch --show-current` (failure skips), `issue_in_branch` (none skips). The link: `pane` the surface, `workspace` and `workspace_label` the workspace's ref and title, `agent` the matched name, `status` `Unknown`, `cwd`, `issue`, `source` `Cmux`. The tree failing is an error; the watch logs it with a warning and counts no agents, as `CommandWatch` does. `compose_agents` puts the cmux links after the hosted ones and before herdr's or the command's, so `agent_for` prefers a cmux agent over a command's on a tie (amendment item 6). `cmux_place` is built from `handoff_settings` (`terminal == Cmux`). The runtime starts the watch when `cmux_place()` is `Some`, replaces it when that changes (in `new`, `restart`, `apply_read_config`), polls it where `listed` is polled, and asks it when `outbox.agents_changed` asks `listed`. Control channel: nothing to run.

- [ ] **Step 1: Write the failing tests.**
  - `infra/cmux/agents.rs` (test support of Task 4, plus `ps` and `lsof` stubs answering from tables as `tests/recipes.rs` does, and scratch git checkouts): `an_agent_in_an_issue_checkout_is_listed` (every field above); `a_terminal_with_no_agent_or_no_issue_branch_is_not_listed` (`vim x`; `claude` on `main`); `an_agent_behind_a_login_shell_is_found` (`-zsh` then `claude x`); `a_process_that_ended_between_two_looks_is_skipped` (`ps -p` fails for the first pid, the second is `pi`); `a_process_with_no_working_directory_is_skipped`; `browsers_and_terminals_without_a_tty_are_skipped`; `cmux_failing_is_an_error_naming_it`; `the_tree_is_asked_with_cmux_quiet`; `the_watch_hands_over_an_answer_once` (waits on `poll` with a deadline, as `the_watch_reports_an_answer_once`).
  - `app/agents.rs`: `cmux_agents_mark_their_issue_rows`; `the_other_sources_answering_keeps_the_cmux_agents` and the reverse; `a_cmux_agent_comes_before_a_commands_agent_on_the_same_issue`; `cmux_place_is_set_only_for_terminal_cmux` (names from `commands(Some("mytool --chat"))` end with `mytool`).
- [ ] **Step 2:** Run `cargo test infra::cmux` and `cargo test app::agents` and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): list the agents in cmux without jq`.

### Task 6: `g w` docks a cmux agent beside linear-tui

**Files:**
- Modify: `src/core/entity/cmux.rs` (`Dock`), `src/core/usecase/agent.rs` (`dock`, `jump`, `Request::Dock`, the `//!` summary), `src/core/usecase/mod.rs` (refusals; `NoShowCommand` words)
- Create: `src/infra/cmux/dock.rs` (`dock`, `dock_with`)
- Modify: `src/infra/cmux/mod.rs` (`own_tty_with`)
- Modify: `src/infra/dispatch.rs`, `src/runtime.rs` (`external()`), `src/interface/tui/app/agents.rs` (`jump_to_agent`, `reaches_agents`)
- Modify: `src/interface/cli/mod.rs` ("Not from the command line"), `tests/e2e/main.rs` ("Not end to end")

**Interfaces, consumes:** Task 1's tree and steps; `run` (Task 4); `tree_with`, `agent_on` (Task 5), the latter for the terminals of linear-tui's workspace only; `App::cmux_place` (Task 5), which `jump_to_agent` passes to `jump`.

**Interfaces, produces:**

```rust
// entity/cmux.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dock { pub cmux: Cmux, pub identifier: String, pub surface: String }

// usecase/agent.rs
pub enum Request { /* as today */ Dock(Dock) }
/// **Dock an agent beside linear-tui in cmux** (`g w`, and a person's hand-off).
pub fn dock(tree: &CmuxTree, tty: &str, surface: &str, identifier: &str,
            docked: &[(String, String)]) -> Result<Vec<CmuxStep>, Refusal>;
pub fn jump(agents: &[AgentLink], hosted: &[Hosted], shown: Option<&str>, panes: bool,
            identifier: &str, herdr: bool, show: Option<&str>, cmux: Option<&Cmux>)
            -> Result<Request, Refusal>;

// usecase/mod.rs
NotInCmux             // "linear-tui is not running in a cmux terminal"   (cmux-show.sh)
AgentGone(String)     // "The agent's terminal is gone: {0}"              (cmux-show.sh)
NotASurface(String)   // "`{0}` is not a cmux surface"
NoShowCommand         // words gain: ", or terminal = \"cmux\""

// infra/cmux/mod.rs
/// linear-tui's own tty: `ps -o tty= -p <pid>`, trimmed; 5 s.
pub(crate) fn own_tty_with(pid: u32, path: &OsStr) -> anyhow::Result<String>;
// infra/cmux/dock.rs
pub async fn dock(dock: &Dock) -> anyhow::Result<()>;
pub fn dock_with(dock: &Dock, path: &OsStr, pid: u32, looks: u32, every: Duration) -> anyhow::Result<()>;
```

Rules for `dock`'s doc comment, one test each: `surface` must be a surface (`NotASurface`) and `identifier` an identifier (`NotAnIdentifier`); linear-tui's place is the terminal on `tty` (`NotInCmux` when none, or when its pane has no ref); the agent's workspace is the one its surface is in now (`AgentGone` when none). When that is linear-tui's own workspace, the agent goes back: `BreakPane`, then `RenameWhenMoved` to its identifier. Otherwise each agent of `docked` (surface, issue) still in linear-tui's workspace, other than this one, goes back first, renamed to its issue; then `JoinPane` into linear-tui's pane, `SplitOff` to the right of it, and `CloseWorkspace` of the workspace the agent left. Add to the module's "Not from the command line" list in `cli/mod.rs`: `agent::dock`, moves terminals on the person's desktop beside a running TUI; and to `tests/e2e/main.rs`'s "Not end to end": `agent::dock`, needs cmux on a desktop.

Rules added to `jump`'s doc comment: with no pane to close and no hosted agent on the issue, a TUI with none of herdr, a `show` command or `terminal = "cmux"` is told every way to reach an agent; the issue's agent is `agent_for`'s; a cmux agent, with `terminal = "cmux"`, is docked (`Request::Dock`); otherwise herdr focuses it, else the `show` command shows it, else the user is told every way. `App::jump_to_agent` refuses a `Dock` from the control channel (`refuse_control`), as it refuses `OpenPane`; `reaches_agents` adds `cmux_place().is_some()`. `dispatch`: `Dock` runs `cmux::dock` and answers `Message::AgentShown`. `external()`: `would dock the agent on <identifier> beside linear-tui`, `Agent not moved: nobody is at the desktop`.

`dock_with`, in order: refuse without Unix; read the tree; linear-tui's tty from `ps -o tty= -p <pid>` (`cmux-show.sh`; trimmed); for the terminals of linear-tui's workspace, the agents found as in Task 5, as (surface, issue); `usecase::agent::dock`, a refusal failing with its words; then each step's `args` in order. `RenameWhenMoved` reads the tree up to `looks` times, `every` apart, until the surface shows in a workspace other than `from`, then renames that one; never moving fails with `cmux did not show the agent moved back`. A failing step fails with `cmux could not move the agent back: <line>` (break-pane, rename), `cmux could not bring the agent here: <line>` (join-pane) or `cmux could not split the agent off: <line>` (split-off), as `cmux-show.sh` words them; `CloseWorkspace` failing is not an error. `dock` passes `std::process::id()`, 20 looks and 100 ms.

- [ ] **Step 1: Write the failing use case tests.** A tree helper: linear-tui on `ttys001` in `pane:1` of `workspace:1`; agents `surface:7` alone in `workspace:3`, `surface:5` in `workspace:1`.
  - `docking_moves_the_agent_beside_linear_tui` (`[JoinPane { "pane:1", "surface:7", "workspace:3" }, SplitOff { "surface:7", "workspace:1" }, CloseWorkspace { "workspace:3" }]`, with no `docked`).
  - `the_agent_docked_before_is_sent_back_first` (`docked = [("surface:5", "ENG-5")]`: `BreakPane { "surface:5", "workspace:1" }`, `RenameWhenMoved { "surface:5", "workspace:1", "ENG-5" }`, then the three).
  - `an_agent_listed_as_docked_but_now_elsewhere_is_left_alone` (`("surface:7", ..)` among `docked` while docking `surface:7`; and one in `workspace:3`).
  - `an_agent_already_beside_linear_tui_is_sent_back` (dock `surface:5` for `ENG-5`: `BreakPane`, `RenameWhenMoved` only).
  - `outside_a_cmux_terminal_nothing_docks` (`tty` `ttys009`: `NotInCmux`); `a_pane_with_no_ref_cannot_be_docked_into` (`NotInCmux`).
  - `an_agent_whose_terminal_is_gone_is_refused` (`surface:99`: `AgentGone`).
  - `a_pane_that_is_not_a_surface_is_refused`; `an_identifier_that_is_not_one_is_refused`.
  - `jump`: `g_w_on_a_cmux_agent_docks_it` (`Request::Dock(Dock { cmux, "ENG-7", "surface:7" })`); `with_terminal_cmux_a_commands_agent_still_goes_to_the_show_command`; `with_terminal_cmux_and_no_show_command_a_commands_agent_is_refused`; `a_hosted_agent_still_opens_its_pane_with_terminal_cmux`; `without_herdr_show_or_cmux_every_way_is_named` (words end `, or terminal = "cmux"`); the existing `jump` tests pass `None` for `cmux`.
- [ ] **Step 2: Write the failing infra and way-in tests.**
  - `infra/cmux/dock.rs` (test support of Tasks 4 and 5; the `cmux` stub also swaps `tree.json` for `tree-after-<n>.json` when its n-th call is a `break-pane`, so the move shows at once; `ps` answers `-o tty= -p <pid>` with `ttys001`; `every` is zero): `docking_makes_cmux_show_shs_calls_in_order` (calls after `tree`: the join, split and close argument lists of the table); `sending_back_names_the_new_workspace_after_the_issue` (`break-pane --surface surface:5 --workspace workspace:1 --no-focus`, `tree`, `rename-workspace --workspace workspace:9 -- ENG-5`); `the_agent_docked_before_goes_back_first`; `a_workspace_cmux_will_not_close_is_no_failure`; `a_failed_join_says_what_cmux_said`; `outside_a_cmux_terminal_nothing_is_moved` (Review Focus 3: only `tree` was called; error `linear-tui is not running in a cmux terminal`); `a_move_cmux_never_shows_fails_after_its_looks` (no swap, `looks` 3: three more `tree` calls, then the error, no rename).
  - `app/agents.rs`: `g_w_on_a_cmux_agent_asks_to_dock_it` (outbox holds `Dock`); `g_w_through_the_control_channel_never_docks` (Review Focus 2: `Hands::Control`, status `KEYBOARD_ONLY`, no `Dock` queued); `g_w_reaches_agents_with_terminal_cmux`.
  - `runtime.rs` (control tests): `g_w_on_a_cmux_agent_from_the_control_channel_is_refused` (reply error `KEYBOARD_ONLY`, nothing held or sent).
- [ ] **Step 3:** Run `cargo test usecase::agent`, `cargo test infra::cmux`, `cargo test app::agents`, `cargo test runtime`, `cargo test --test usecase_spec` and see them fail.
- [ ] **Step 4:** Implement.
- [ ] **Step 5:** Run the task gate.
- [ ] **Step 6:** Commit: `feat(agent): g w docks a cmux agent beside linear-tui and sends back the one before`.

### Task 7: Dock a person's hand-off at once

**Files:**
- Modify: `src/core/entity/cmux.rs` (`CmuxLaunch::opened`), `src/core/usecase/agent.rs` (`handed_off`, `PickedUp::dock`)
- Modify: `src/infra/cmux/mod.rs` (`start_with` returns the opened surface), `src/infra/dispatch.rs`
- Modify: `src/interface/tui/app/messages.rs` (`HandedOff`), `src/interface/tui/app/agents.rs` (`App::hand_off` doc comment)

**Interfaces, consumes:** `Dock`, `Request::Dock`, `own_tty_with` (Task 6); `tree_with` (Task 5); `start_with` (Task 4).

**Interfaces, produces:**

```rust
// entity/cmux.rs
pub struct CmuxLaunch { pub cmux: Cmux, pub checkout: Embedded,
    /// The new workspace's terminal, filled in once opened, when linear-tui runs in cmux.
    pub opened: Option<String> }
// usecase/agent.rs
pub struct PickedUp { /* as today */ pub dock: Option<Dock> }
// infra/cmux/mod.rs
pub async fn start(launch: &Launch) -> anyhow::Result<Option<String>>;
pub fn start_with(launch: &Launch, state_dir: &Path, exe: &Path, path: &OsStr, pid: u32,
                  looks: u32, every: Duration) -> anyhow::Result<Option<String>>;
```

`start_with` now reads the tree and linear-tui's tty (`ps -o tty= -p <pid>`) before `new-workspace`; the tree failing fails the hand-off before anything opens (`cmux did not answer: <line>`). After `new-workspace` succeeded the hand-off has started and nothing after it fails it: when linear-tui's terminal is in the first tree, it reads the tree up to `looks` times, `every` apart, until one new workspace shows, and returns its one terminal surface; otherwise (not in cmux, nothing new shown, not exactly one terminal) it returns `None` and logs why. `dispatch` writes that into its copy of the launch (`opened`) before answering `HandedOff`. Rules added to `handed_off`'s doc comment: a cmux launch whose terminal was found has a `dock` (the launch's `cmux`, its identifier, that surface); any other has none. Rules added to `App::hand_off`'s doc comment: once a cmux hand-off has started, its workspace is docked when a person asked for the hand-off with a key; when the control channel asked, or the terminal was not found, nothing is docked, and the status line adds `; g w docks it`. The command line never docks (`issue handoff` ignores `dock`). A dock that then fails says so as any failed request does; the hand-off stands.

- [ ] **Step 1: Write the failing tests.**
  - `infra/cmux/mod.rs`: `a_new_workspace_is_found_to_dock_when_linear_tui_runs_in_cmux` (stub swaps in a tree with `workspace:9` holding `surface:9` on `new-workspace`: `Ok(Some("surface:9"))`); `outside_cmux_nothing_is_looked_for` (calls `tree`, `new-workspace` only; `Ok(None)`); `a_workspace_that_never_shows_leaves_nothing_to_dock` (`looks` 2, no swap: `Ok(None)`, the launch file not removed); `cmux_not_answering_before_the_workspace_fails_the_hand_off` (`tree` exits 1: error, no `new-workspace` call, no launch file).
  - `usecase/agent.rs`: `a_cmux_hand_off_whose_terminal_was_found_can_be_docked` (`dock == Some(Dock { cmux, "ENG-42", "surface:9" })`); `one_whose_terminal_was_not_found_has_nothing_to_dock`; `an_embedded_or_command_hand_off_has_nothing_to_dock`.
  - `app/agents.rs`: `a_persons_cmux_hand_off_docks_at_once` (`Hands::Keyboard`: outbox holds `Dock` after `HandedOff`); `a_control_channel_cmux_hand_off_docks_nothing` (Review Focus 2: `Hands::Control`: no `Dock`; status ends `; g w docks it`); `a_cmux_hand_off_with_nothing_to_dock_says_g_w_docks_it` (Review Focus 3).
  - `cli/issue.rs`: `handoff_in_cmux_never_docks` (the test `Linear` answers with `opened: Some(..)`: no `Dock` request reaches it).
- [ ] **Step 2:** Run `cargo test infra::cmux`, `cargo test usecase::agent`, `cargo test app::agents`, `cargo test cli::issue` and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): dock a person's cmux hand-off beside linear-tui at once`.

### Task 8: Docs

**Files:**
- Modify: `docs/configuration.md`, `docs/agents.md` (sections 6 and 7), `docs/cli.md` (`issue handoff`, `config` keys), `examples/handoff/README.md`, `AGENTS.md` (project map: `src/infra/cmux/`, `entity/cmux.rs`), `docs/development.md` (the Tests table, if it lists unit test homes)

- [ ] **Step 1:** `docs/configuration.md`: the sample file's `terminal` line lists `"cmux"`, and gains `# cmux = "cmux"   # the cmux program, for terminal = "cmux"`. A section "In cmux" under "The built-in hand-off": what `g h` does (a workspace named after the issue running the launcher, docked beside linear-tui at once when you press it in a cmux terminal; through the control channel or from the command line it is not docked), `agent.cmux` (a name on `PATH` or a full path, `[agent]` only, why a full path for an app started outside a shell), the refusal when cmux is not found, a failed step leaving a shell open in the workspace with the worktree in place, which agents are listed (the rule in plain words, the branch naming the issue, status always `unknown`), `g w` docking and sending back, that `jq` is not needed, that it needs macOS (cmux) and is refused on Windows, and that linear-tui adds no flag that skips an agent's prompts. Add `CmuxNotFound`, `NotInCmux`, `AgentGone` to the refusals table.
- [ ] **Step 2:** `docs/agents.md`: section 6 names cmux as the third place; section 7 says the scripts are for `terminal = "command"`, and that with `terminal = "cmux"` the `agents` and `show` scripts are not needed. `docs/cli.md`: `issue handoff` in cmux (its output line, `--json` `terminal`), `agent.cmux` among the keys. `examples/handoff/README.md`: at the top of the cmux sections, `terminal = "cmux"` does what `cmux.sh`, `cmux-agents.sh` and `cmux-show.sh` do with no script; the scripts stay the reference and the way for `terminal = "command"`.
- [ ] **Step 3:** Check: `grep -rn $'\xe2\x80\x94'` over the changed files finds nothing; every key named is in `DEFINITIONS`; no real name, path or team key appears; `cargo test` passes.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `docs(agent): cmux as a built-in place for agents`.

---

## For the person, not for an implementing agent

No implementing agent runs these: they need the real cmux, real agents, and a Linear workspace you can change.

1. Confirm the tree's shape on your cmux: `cmux tree --all --json` shows `ref` on panes, and whether `tty` reads `ttys003` or `/dev/ttys003` (either works; the code compares both).
2. linear-tui in a cmux terminal, `terminal = "cmux"`, `harness = "claude"`: `g h` on a throwaway issue opens a workspace named `ENG-…`, docks it to the right of linear-tui with the keys left on linear-tui, the worktree appears, Claude Code starts with the prompt, and its trust prompt shows there.
3. The same through `linear-tui tui press "g h"` from an agent: the workspace opens, nothing docks, the status says `g w` docks it. Then `tui press "g w"`: refused.
4. `g w` on that issue sends the agent back to a workspace named after it; `g w` again docks it. Hand off a second issue: the first agent goes back as the second docks.
5. `setup = "false"`: the workspace shows `running setup failed`, names the worktree left, and leaves your shell open there.
6. linear-tui started from Finder or a launcher with no cmux on `PATH`: the hand-off is refused naming `agent.cmux`; set it to `/Applications/cmux.app/Contents/Resources/bin/cmux` and it works.
7. Your login shell is fish (if it is): the workspace's command still starts the launcher.
8. Quit linear-tui while an agent works in cmux: relaunch, the row is marked, `g w` docks it.
9. linear-tui in another terminal with `terminal = "cmux"`: `g h` opens the workspace without docking; `g w` says linear-tui is not running in a cmux terminal.
10. With your `agents = cmux-agents.sh` still set beside `terminal = "cmux"`: rows are marked once, and `g w` docks through the built-in path.
11. (Added 2026-12-06, review I4.) Two cmux windows: confirm `cmux tree --all --json` gives each window a `ref` (`window:1`); without one linear-tui refuses every dock ("cmux did not say which window linear-tui is in"). With an agent in a second window, `g w` is refused as in another window; with linear-tui and an agent in one window while a workspace of the same ref number exists in the other window, docking and sending back move and close only workspaces of linear-tui's window. The risk this checks: cmux's help gives `--window` as the "Window context for workspace/pane/surface refs and indexes", so refs may be per window.
12. (Added 2026-12-06, review I1.) Run linear-tui with `LINEAR_TUI_STATE_DIR` set to a scratch folder: a cmux hand-off's launcher finds its launch file there (cmux's `--env` reached the workspace's command).

## Calls the author made

1. The workspace's `--command` text is the one shell text cmux needs; it holds only linear-tui's own program, fixed words, the launch file's path and the agent's plain words, each single-quoted, refusing `'`, `\` and control characters (amendment item 1). Shell-agnostic quoting rather than POSIX `'\''`, so fish reads it the same.
2. `agent launch --keep-open` keeps a failed launcher's terminal open by starting `$SHELL`; with no `$SHELL`, it waits for Enter (amendment item 2).
3. `agent.cmux` is `[agent]` only, and a bare name is one plain word (amendment item 3).
4. The cmux program is looked for in the same round trip as the agent's program, so its refusal is a rule of `hand_off`.
5. A cmux hand-off needs the identifier to read as one, since it names the workspace.
6. A dock after a hand-off is a second request the TUI asks for a person, as the embedded pane is opened: `start` fills `CmuxLaunch::opened`, `handed_off` turns it into `PickedUp::dock`. The control channel and the command line never dock. A failed dock never fails the hand-off.
7. The new workspace is found by comparing the tree before and after `new-workspace` (its printed output is not documented), and only looked for when linear-tui is in cmux.
8. The agent docked before is found in linear-tui's workspace from a fresh tree and a fresh look at its processes, not from a state file.
9. `agent::dock` is a pure use case that `src/infra/cmux/` calls with what it just read, so the look and the moves follow each other with no round trip through the TUI; it is listed under "Not from the command line".
10. ttys are compared with any `/dev/` dropped, since the sources disagree.
11. cmux agents are listed only while the terminal is `cmux`, and come before a command's in the list.
12. The two script behaviours kept: `close-workspace` failing is ignored, and a move is waited for up to 20 looks, 100 ms apart.
13. No setting for `LINEAR_TUI_DOCK_FOCUS`: docking leaves the keys on linear-tui.
14. Eight tasks in one PR; the order puts the launcher flag and the setting first so the hand-off task has no placeholder.

## Risks, gaps, elevation

**Risks**
- The workspace's command runs in a shell cmux chooses; the quoting is safe in `sh`, `bash`, `zsh` and `fish`, but a shell with other quoting rules would misread it. The person's check 7 covers fish.
- The agent's program is looked for on linear-tui's `PATH`, but runs on the cmux terminal's. An app started outside a shell may refuse an agent the terminal has, or pass one it lacks; the terminal then says so and stays open.
- Listing runs `ps` and `lsof` for every cmux terminal every 10 seconds, like the script; many terminals cost more.
- The tree's shape is taken from scripts, not from cmux's documentation; a cmux update that renames a field empties the list and refuses docks, visibly (`NotInCmux`, an error in the log).
- A failed dock after a hand-off replaces the hand-off's summary in the status line with the error; the row still shows the issue picked up.
- **Found while planning:** the shipped `g w` through the control channel is refused only for the embedded pane. A `Focus` (herdr) or a `show` command asked through the control channel still runs today, which moves an agent's terminal. This plan refuses the new `Dock`; the older two are left as they are (changing them changes shipped herdr behaviour) and should be a follow-up.

**Gaps**
- An agent working with `worktree = "none"` in a repository whose branch names no issue is not listed, as with `cmux-agents.sh`.
- `issue handoff` from the command line does not see cmux agents (its agent list is herdr's and the hosted ones); a second hand-off is still refused by the issue's worktree, except with `worktree = "none"`.
- An agent docked before that has since exited (only its shell remains) is not sent back: it is no longer an agent.
- cmux reports no working or waiting state; every cmux agent is `unknown`.

**Elevation**
- Read the agent's state from cmux's own agent hooks (`cmux hooks`, `cmux agent inbox` in its help) to show working or waiting, as the embedded host does.
- Name the workspace `ENG-42 · <short title>` once a title can be passed safely as an argument.
- A "Test hand-off" row that runs the look, including the cmux program, without opening anything.
