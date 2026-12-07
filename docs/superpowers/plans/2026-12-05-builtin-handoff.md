# Built-in Hand-off Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `g h` and `linear-tui issue handoff` start the chosen coding agent in linear-tui's own terminal, in a fresh worktree of the issue's team's repository, with no script, while `terminal = "command"` keeps today's hand-off exactly.

**Architecture:** New settings (`agent.terminal`, `worktree`, `worktree_dir`, `worktree_command`, `setup`, `[teams.<KEY>] repositories`) resolve in `src/config.rs` into a pure `HandoffSettings` the core can judge. `agent::hand_off` picks the repository, asks for it to be looked at (a round trip through `infra::launch::inspect`), and is called again with what was found; every refusal is one of its rules. An embedded launch writes a private launch file and starts a hosted agent running linear-tui's own hidden `agent launch`, which makes the worktree, runs `setup`, and replaces itself with the agent. The TUI then opens the agent's pane for a person.

**Tech Stack:** Rust (MSRV 1.88 for the default build; `agent-terminal` is Unix and Rust 1.96+), `toml` / `toml_edit`, `serde_json`, `git` run as a program, POSIX `sh` for `setup` and `worktree_command`.

**Spec:** `docs/superpowers/specs/2026-12-02-lineup-settings-design.md`, sections "The settings", "What a hand-off does", "The launcher", "Where the agent appears", "Use cases and the command line", and its "Amended 2026-12-05" section. Read it first; it is the authority. Also read `docs/superpowers/specs/2026-12-03-handoff-agent-setting-design.md` (the shipped `harness` settings this builds on). Out of scope: cmux as a terminal (plan b).

## Global Constraints

- **Safety, every task:**
  - Tests and agents never read or write the real config or state directory. Every test that runs the binary or reads config sets `HOME`, `XDG_CONFIG_HOME` and `LINEAR_TUI_STATE_DIR` to a scratch directory (as `tests/agent_host.rs` does); unit tests pass paths explicitly.
  - Never start the TUI (`cargo run` with no subcommand) and never run `linear-tui config`, `auth`, `agent`, `tui` or `issue handoff` against the real config or a running instance.
  - Never kill a process the test did not start.
  - No test runs a real coding agent: stubs in a scratch `bin/`, with `PATH` the scratch `bin/`, `/usr/bin`, `/bin` and git's directory only, asserted free of real agents, as `tests/recipes.rs` does (`safe_path`, `assert_stubs_win`).
  - Git tests use scratch repositories with local bare remotes (`git init --bare`, `git clone`), never the network and never this repository, with `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1` and the `GIT_AUTHOR_*` / `GIT_COMMITTER_*` variables of `tests/recipes.rs`.
  - The control channel must never send a byte to an agent or move the keys into a pane.
- **Build:** MSRV 1.88 for the default build (no std API newer than 1.88 there; check with `cargo +1.88 check --locked --all-targets` when that toolchain is installed). `agent-terminal` is Unix and Rust 1.96+. `mise` is not installed: run cargo directly. This is a binary crate: `cargo test <filter>`, never `--lib`. No new dependency.
- **No value is ever spliced into shell text.** The agent's words come from the harness table (`src/core/entity/harness.rs`) or the plain words of `harness_command`; the launcher runs the agent with `Command::new(..).args(..)`. Only the user's own `setup`, `worktree_command` and `handoff` are shell text, run with `sh -c`, with issue values in `LINEAR_TUI_*` variables.
- **linear-tui never adds a flag that skips an agent's trust or permission prompts.**
- **Layers** (`tests/architecture.rs`): `src/core` does no I/O; `src/interface/tui` names neither `crate::infra` nor `tokio`; `src/infra` names neither `ratatui` nor `crossterm`.
- **Use cases:** rules start in `src/core/usecase/<aggregate>.rs` doc comments, one test per rule, a `///` sentence above each test and a sentence for its name (`docs/development.md`, "The use case layer"). Every use case is reachable from the CLI (`Covers:` lines) or listed under "Not from the command line" in `src/interface/cli/mod.rs`. `tests/usecase_spec.rs` and `tests/architecture.rs` pass after every task. This plan adds no new `pub fn` use case: it changes `agent::hand_off`, `agent::handed_off` and `settings::list`.
- **Exact values from the spec:** `terminal` is `embedded` or `command`; unset, `command` when a `handoff` command is set for the directory, else `embedded`. `worktree` is `git` (default), `command` or `none`. `worktree_dir` defaults to `../{repo}-worktrees`, relative to the repository, `{repo}` the repository directory's name. The slug is the branch name after its last `/`, cut to 48 characters. When a worktree is made the prompt ends with a blank line and `This worktree is the checkout for this issue. Do not create another.` A worktree is the issue's when its path matches `[-/]<identifier>(-|$)`, any case. Without the embedded terminal (no feature, or not Unix) an embedded hand-off is refused with `Refusal::NoEmbeddedTerminal`, whose text is `NO_TERMINAL` in `src/infra/agent_host/mod.rs`; it is never switched to another terminal.
- **Fail fast, no fallbacks.** A missing or wrong setting is refused naming the setting. Nothing is guessed from what is installed.
- **Docs and tests use placeholder names only:** `~/dev/acme-app`, `~/dev/acme-infra`, `~/.claude-acme`, team key `ENG`.
- **Never an em dash (U+2014)** in anything written: code, comments, docs, messages, commits.
- **Commits:** one per task, conventional, through the `conventional-commit` skill, written by HEREDOC and ending with the trailer line:

  ```bash
  git commit -m "$(cat <<'EOF'
  <type>(<scope>): <description>

  Claude-Session: https://claude.ai/code/session_018VoNhbNsyTuGLxFqLxZ6Ds
  EOF
  )"
  ```
- **Every task ends with this gate, in order, all passing:**

  ```bash
  cargo fmt --all
  cargo clippy --all-targets -- -D warnings
  cargo test
  cargo build
  cargo clippy --all-targets --features agent-terminal -- -D warnings
  cargo test --features agent-terminal
  ```

## Review Focus

1. **`g h` sent through the control channel** (`linear-tui tui press "g h"`) with `terminal = "embedded"`: the agent starts, but no pane opens and the keys stay on the board. Test in Task 8.
2. **A prompt holding `'`, `"`, `` ` ``, `$HOME`, `*` and two lines** reaches the agent as one last argument, byte for byte, with no shell reading it. Test in Task 5.
3. **Linear branch names with a `/`, non-ASCII letters, or over 48 characters** give a slug cut on a character boundary, holding no `/`, never a panic. Test in Task 3.
4. **A repository path with a space in it, or reached through a symlink** (macOS `/tmp` is `/private/tmp`) is still recognised as the directory linear-tui runs in, and gets its worktree. Tests in Tasks 3 and 5.
5. **The settings change between the look at the repository and its answer** (another repository is now chosen): the hand-off asks to look again and never launches on stale facts. Test in Task 7.

---

### Task 1: A list setting, and each team's repositories

**Files:**
- Modify: `src/core/entity/settings.rs` (`Kind::Paths`, `Value::List`, `Section::Teams`, one `DEFINITIONS` row)
- Modify: `src/core/usecase/settings.rs` (`list`, `parse_value`, doc comments)
- Modify: `src/infra/settings.rs` (`from_toml`, `to_toml`, `expected`, round-trip test)
- Modify: `src/config.rs` (`KNOWN_KEYS`, `Config::teams`, `TeamConfig`, load checks, `unknown_keys`)
- Modify: `src/interface/cli/config.rs` (kind name, which teams `config list` shows)
- Modify: `src/interface/tui/app/settings.rs`, `src/interface/tui/ui/settings.rs` (the Repositories section)

**Interfaces, produces:**

```rust
// entity/settings.rs
pub enum Kind { /* as today */ Paths }          // a list of full paths, typed separated by commas
pub enum Value { /* as today */ List(Vec<String>) } // Display: joined by ", "
pub enum Section { General, Appearance, Agents, Directory, Teams }
// DEFINITIONS row: path ["teams", "*", "repositories"], Kind::Paths, default None,
// Section::Teams, label "Repositories", help: the first is used unless linear-tui
// runs in another of them; full paths or ~/, separated by commas.

// usecase/settings.rs
pub fn list(settings: &Settings, directory: Option<&str>, teams: &[&str]) -> Vec<Row>;

// config.rs
pub struct TeamConfig { pub repositories: Vec<String> }
pub struct Config { /* as today */ pub teams: BTreeMap<String, TeamConfig> }
```

Rules (add to `settings::change`'s and `settings::list`'s doc comments):
- A `Paths` value is split on `,`, each part trimmed. Refused: nothing left (`is empty: unset it instead`), an empty part, or a part that is neither absolute nor starting with `~/` (`each path must be a full path or start with ~/`). Kept as `Value::List` of the trimmed parts, in order.
- A team key (the `*` of `teams.*`) is upper-case ASCII letters and digits; any other is refused with `Refusal::BadValue` naming the key and saying `a team key is upper-case letters and digits, as in ENG`.
- `list` with `teams` adds each team's `repositories` row after the directory's rows, in the order given.
- `Config::parse` fails the load for an empty list, a relative path, or a bad team key, naming `teams.<KEY>.repositories`. An unknown key under a team warns as other unknown keys do.

- [ ] **Step 1: Write the failing tests.**
  - `usecase/settings.rs`: `repositories_are_kept_in_order_and_trimmed` (`" ~/dev/acme-app , /srv/acme-infra"` gives `List(["~/dev/acme-app", "/srv/acme-infra"])`); `a_relative_repository_is_refused`; `an_empty_repository_list_is_refused` (`" , "`); `a_team_key_in_lower_case_is_refused` (`teams.eng.repositories`); `each_teams_repositories_follow_when_teams_are_given` (`list(.., None, &["ENG", "WEB"])` ends with the two keys, in that order, origin `Default`, value `None`); `without_teams_no_team_row_is_listed`.
  - `infra/settings.rs`: `a_list_round_trips_as_a_toml_array` (file text holds `repositories = ["~/dev/acme-app", "/srv/x"]`); extend `every_definition_round_trips_through_write_and_read` with `Kind::Paths => Value::List(vec!["~/a".into(), "/b".into()])` and `*` filled by `ENG` for a team row; `a_string_where_a_list_belongs_is_an_error_naming_the_key`.
  - `config.rs`: `a_teams_repositories_are_read`; `an_empty_repository_list_fails_the_load`; `a_relative_repository_fails_the_load`; `a_lower_case_team_key_fails_the_load`; `an_unknown_key_under_a_team_warns`; `the_teams_table_is_known` (no warning for `[teams.ENG] repositories`).
  - `cli/config.rs`: `config_list_shows_each_team_the_file_has` (Markdown and `--json`; JSON value is an array).
  - `app/settings.rs` tests: `the_repositories_section_lists_the_teams_held_and_those_in_the_file` (store holds ENG, file holds WEB: rows ENG then WEB, deduplicated, sorted by key); `the_repositories_section_is_hidden_with_no_team`.
- [ ] **Step 2:** Run `cargo test settings` and `cargo test config` and see the new tests fail to compile.
- [ ] **Step 3: Implement.** `config list` passes the team keys found in `settings.values`; the screen passes the store's team keys merged with the file's. The screen's text field for a `Paths` row opens holding the value joined by `, `; a row of the Teams section shows its team key as its label.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(settings): each team's repositories, as a list setting`.

### Task 2: The hand-off settings: terminal, worktree, setup

**Files:**
- Create: `src/core/entity/launch.rs` (declared and re-exported in `src/core/entity/mod.rs`)
- Modify: `src/core/entity/settings.rs` (`DEFINITIONS`; the `harness` help text)
- Modify: `src/core/usecase/settings.rs` (`Row::because`, the rule for `agent.terminal`)
- Modify: `src/config.rs` (`AgentConfig`, `WorkspaceConfig`, `KNOWN_KEYS`, `WORKSPACE_KEYS`, load checks, `Config::terminal`)
- Modify: `src/interface/cli/config.rs`, `src/interface/tui/ui/settings.rs` (show `because`)

**Interfaces, produces:**

```rust
// entity/launch.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Terminal { Embedded, Command }
pub const TERMINALS: &[&str] = &["embedded", "command"];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeKind { Git, Command, None }
pub const WORKTREES: &[&str] = &["git", "command", "none"];
impl Terminal { pub fn from_id(id: &str) -> Option<Terminal>; }
impl WorktreeKind { pub fn from_id(id: &str) -> Option<WorktreeKind>; }

// usecase/settings.rs
pub struct Row { /* as today */ pub because: Option<&'static str> }

// config.rs
pub fn terminal(&self, workspace: &Path, cwd: &Path) -> Terminal; // the directory's, else [agent]'s, else the rule
```

New `DEFINITIONS` rows. `[agent]` rows are `Section::Agents`, after `harness_profile`; directory rows are `Section::Directory`, after `harness_profile`, all `default: None` there:

| path | kind | default | label |
|---|---|---|---|
| `agent.terminal` | `Choice(TERMINALS)` | `None` (the rule below) | Where agents start |
| `agent.worktree` | `Choice(WORKTREES)` | `Some("git")` | Worktree |
| `agent.worktree_dir` | `Text` | `Some("../{repo}-worktrees")` | Worktree folder |
| `agent.worktree_command` | `Text` | `None` | Worktree command |
| `agent.setup` | `Text` | `None` | Setup command |
| `workspaces.*.terminal`, `.worktree`, `.worktree_dir`, `.worktree_command`, `.setup` | as above | `None` | as above |

Help, in the builder's words: `terminal`: embedded is linear-tui's own terminal, command runs the hand-off command; unset, command when a hand-off command is set, else embedded. `worktree`: git makes a worktree and branch from the remote's default branch; command runs the worktree command; none works in the repository. `worktree_dir`: relative to the repository, `{repo}` its folder name, used for git. `worktree_command`: a shell command run in the repository, told the issue in `LINEAR_TUI_ISSUE`, `_BRANCH`, `_TITLE`, `_SLUG`; it must add exactly one worktree. `setup`: a shell command run in the new worktree before the agent. The `harness` help gains: in linear-tui's own terminal a hand-off needs it.

Rules (add to `settings::list`'s doc comment): when the file does not set `agent.terminal`, its row shows `command` with `because: Some("a hand-off command is set")` when `agent.handoff` (or, with a directory, that directory's `handoff`) is set, else `embedded` with `because: Some("no hand-off command is set")`; origin `Default` either way. Every other row has `because: None`.

- [ ] **Step 1: Write the failing tests.**
  - `entity/launch.rs`: `the_ids_read_back` (each of `TERMINALS` and `WORKTREES` through `from_id`, and `"cmux"` is `None`).
  - `usecase/settings.rs`: `an_unset_terminal_is_embedded_with_no_hand_off_command`; `an_unset_terminal_is_command_when_a_hand_off_command_is_set`; `a_directorys_hand_off_command_counts_for_the_terminal`; `a_terminal_the_file_sets_has_no_because`; `cmux_is_not_a_terminal_yet` (refused, naming `embedded, command`); update the two count tests (general 14 to 19, directory 6 to 11) and the directory key list.
  - `config.rs`: `the_terminal_follows_the_rule_when_unset` (with and without `[agent] handoff`, and with only a directory's `handoff`); `a_directorys_terminal_wins`; `an_unknown_terminal_fails_the_load` and `an_unknown_worktree_fails_the_load` (error names the key and value); `the_new_keys_are_known`; extend the `KNOWN_KEYS`-covers-every-field test with the new fields.
  - `cli/config.rs`: `config_list_says_why_the_terminal_is_what_it_is` (origin column reads `default (no hand-off command is set)`; JSON row gains `"because"`).
- [ ] **Step 2:** Run `cargo test settings` and `cargo test config` and see them fail.
- [ ] **Step 3: Implement.** Store `terminal` and `worktree` as `Option<String>` in both config structs and check them in `Config::parse` beside `check_harness`, so the error names the key, as `harness` is. The other three are `Option<String>`.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(settings): where a hand-off starts its agent, and how its worktree is made`.

### Task 3: The settings a hand-off judges

**Files:**
- Modify: `src/core/entity/launch.rs`
- Modify: `src/config.rs` (`Config::handoff_settings`)

**Interfaces, consumes:** `Terminal`, `WorktreeKind` (Task 2); `Config::terminal`, `handoff_command`, `harness`, `harness_command`, `harness_profile` (shipped).

**Interfaces, produces:**

```rust
// entity/launch.rs. Every path in here is canonical (see config below).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepoSettings {
    pub harness: Option<String>,
    pub harness_profile: Option<PathBuf>,   // home expanded
    pub worktree: Option<WorktreeKind>,
    pub worktree_dir: Option<PathBuf>,      // `~/` expanded; relative kept relative
    pub worktree_command: Option<String>,
    pub setup: Option<String>,
}
/// One repository's settings, each key from its own entry, else [agent], else the default.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub harness: Option<String>,
    pub harness_profile: Option<PathBuf>,
    pub worktree: WorktreeKind,             // default Git
    pub worktree_dir: PathBuf,              // default "../{repo}-worktrees"
    pub worktree_command: Option<String>,
    pub setup: Option<String>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct HandoffSettings {
    pub terminal: Terminal,                 // for the directory linear-tui runs in
    pub handoff: Option<String>,            // as Config::handoff_command
    pub here_harness: Option<String>,       // command mode: as Config::harness
    pub here_profile: Option<PathBuf>,      // command mode: as Config::harness_profile
    pub harness_command: Option<String>,    // [agent] only
    pub here: PathBuf,                      // the repository linear-tui runs in
    pub teams: BTreeMap<String, Vec<PathBuf>>,
    pub general: RepoSettings,              // [agent]
    pub repositories: Vec<(PathBuf, RepoSettings)>, // each [workspaces] entry
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoFrom { Team, Here }
impl HandoffSettings {
    /// The team's repository: `here` when it is one of the team's, else the first;
    /// `here` for a team with no entry.
    pub fn repository_for(&self, team_key: &str) -> (PathBuf, RepoFrom);
    pub fn resolve(&self, repository: &Path) -> Resolved;
}
/// Linear's branch name after its last `/`, cut to 48 characters.
pub fn slug(branch: &str) -> String;
/// `<worktree_dir with {repo} replaced>/<slug>`, a relative folder taken from `repository`.
pub fn worktree_path(repository: &Path, worktree_dir: &Path, slug: &str) -> PathBuf;
/// Whether `path` matches `[-/]<identifier>(-|$)`, any case.
pub fn is_issue_worktree(path: &Path, identifier: &str) -> bool;

// config.rs
pub fn handoff_settings(&self, workspace: &Path, cwd: &Path) -> HandoffSettings;
```

`handoff_settings` expands `~/` and canonicalizes `here` (= `workspace`), every team repository and every `[workspaces]` key the way `workspace_key` does (`fs::canonicalize`, the path as written when that fails, so a missing repository is later reported by its name). The team key of an issue is the part of its identifier before the last `-`.

- [ ] **Step 1: Write the failing tests.**
  - `entity/launch.rs`: `a_team_with_no_entry_uses_here`; `here_is_used_when_it_is_one_of_the_teams` (`[a, here]` gives `here`, `RepoFrom::Team`); `otherwise_the_teams_first_repository_is_used`; `a_repository_s_own_entry_wins_key_by_key` (entry sets `setup` only: `setup` from the entry, `worktree_dir` from `[agent]`, `worktree` the default `Git`); `with_nothing_set_the_defaults_resolve` (`Git`, `../{repo}-worktrees`); `a_slug_is_the_branch_after_its_last_slash` (`me/eng-42-fix` gives `eng-42-fix`); `a_slug_is_cut_on_a_character_boundary` (60 `é` give 48 `é`; a 48-byte ASCII name is kept whole; no `/` remains; empty gives empty); `the_worktree_folder_is_beside_the_repository_by_default` (`/r/acme-app` with `../{repo}-worktrees` gives `/r/acme-app/../acme-app-worktrees/eng-42-fix`); `an_absolute_worktree_folder_is_kept`; `a_worktree_is_the_issues_by_its_identifier` (true: `/w/eng-42`, `/w/x-ENG-42-fix`, `/w/eng-42/`; false: `/w/eng-420`, `/w/beng-42`, `/w/eng-4`).
  - `config.rs`: `handoff_settings_carry_the_teams_and_entries` (scratch directories under `std::env::temp_dir()`); `a_team_repository_through_a_symlink_is_still_here` (team lists a symlink to the scratch repository, `workspace` is the real path: `repository_for` gives `RepoFrom::Team` and the canonical path); `a_repository_with_a_space_in_its_path_is_here`; `the_command_mode_values_are_todays` (`here_harness`, `here_profile`, `handoff` equal the shipped accessors for the same directory).
- [ ] **Step 2:** Run `cargo test launch` and `cargo test handoff_settings` and see them fail.
- [ ] **Step 3: Implement.** `slug` counts `char`s (no `floor_char_boundary`: newer than 1.88). `is_issue_worktree` lower-cases both and scans for each occurrence, no regex.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): the settings a hand-off judges, resolved per repository`.

### Task 4: Looking at a repository

**Files:**
- Modify: `src/core/entity/launch.rs` (`Inspect`, `Checkout`, `Remote`)
- Create: `src/infra/launch/mod.rs`, `src/infra/launch/inspect.rs`; declare `pub mod launch;` in `src/infra/mod.rs`

**Interfaces, produces:**

```rust
// entity/launch.rs
/// What to look at before an embedded hand-off.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspect {
    pub issue_id: IssueId,
    pub repository: PathBuf,
    pub branch: String,     // may be empty: then no branch is looked up
    pub program: String,    // the agent's first word
}
/// What was found. `worktrees` leaves out the repository's own.
#[derive(Debug, Clone, PartialEq)]
pub struct Checkout {
    pub issue_id: IssueId,
    pub repository: PathBuf,
    pub is_git: bool,
    pub worktrees: Vec<PathBuf>,
    pub remotes: Vec<Remote>,
    pub branch_exists: bool,
    pub program_found: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Remote { pub name: String, pub head: Option<String> } // head: "main", from refs/remotes/<name>/HEAD

// infra/launch/inspect.rs
pub async fn inspect(inspect: &Inspect) -> anyhow::Result<Checkout>; // PATH from the environment
pub fn inspect_with(inspect: &Inspect, path: &std::ffi::OsStr) -> anyhow::Result<Checkout>;
/// Whether `program` is an executable file: as given when it holds a `/`, else in a `path` entry.
pub fn on_path(program: &str, path: &std::ffi::OsStr) -> bool;
```

`inspect` runs `inspect_with` in `tokio::task::spawn_blocking`. Git calls, each `git -C <repository>`: `rev-parse --show-toplevel` (failure means `is_git: false`, and nothing else is asked); `worktree list --porcelain` (the first entry is the repository's own); `remote`; per remote `symbolic-ref --short refs/remotes/<name>/HEAD` (failure means `head: None`); `show-ref --verify --quiet refs/heads/<branch>` when `branch` is not empty. `git` that cannot be run at all is an error, not `is_git: false`. No network: nothing fetches.

- [ ] **Step 1: Write the failing tests** in `inspect.rs` (`#[cfg(all(test, unix))]`), each in a scratch directory with the git environment of the Global Constraints, a bare remote and a clone:
  - `a_folder_that_is_not_git_says_so` (and a missing folder too).
  - `a_clone_has_its_remote_and_default_branch` (`[Remote { name: "origin", head: Some("main") }]`; create the bare repository with `git init --bare -b main`).
  - `a_remote_added_by_hand_has_no_default_branch` (`git remote add` then `git fetch` from the local bare remote: `head: None`).
  - `the_repositorys_own_worktree_is_left_out` (after `git worktree add ../w/eng-42-x`, `worktrees == [that path]`, canonicalized).
  - `an_existing_branch_is_found` and `an_empty_branch_is_not_looked_up`.
  - `a_program_is_found_on_the_path_given` (a stub in a scratch `bin/`; another name is not found; a non-executable file is not found; `/abs/path/stub` is found by itself).
- [ ] **Step 2:** Run `cargo test inspect` and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): look at a repository before a hand-off`.

### Task 5: The launcher, `linear-tui agent launch`

**Files:**
- Modify: `src/core/entity/launch.rs` (`Embedded`, `WorktreePlan`)
- Create: `src/infra/launch/file.rs` (the launch file), `src/infra/launch/launcher.rs`
- Modify: `src/main.rs` (route `agent launch` before the runtime, as `agent host` is)
- Create: `tests/launcher.rs` (`#![cfg(unix)]`, default build)

**Interfaces, produces:**

```rust
// entity/launch.rs
/// How an embedded hand-off starts, beside the agent (`Launch::agent`).
#[derive(Debug, Clone, PartialEq)]
pub struct Embedded {
    pub repository: PathBuf,
    pub worktree: WorktreePlan,
    pub setup: Option<String>,
    pub organization: Option<String>,   // the hosted agent's organisation id
}
#[derive(Debug, Clone, PartialEq)]
pub enum WorktreePlan {
    /// `git worktree add --no-track -b <branch> <path> <remote>/<head>`, after `git fetch <remote>`.
    Git { path: PathBuf, branch: String, remote: String, head: String },
    /// `sh -c <command>` in the repository; it must add exactly one worktree.
    Command(String),
    None,
}

// infra/launch/file.rs: JSON, owner-only, `version: 1`
#[derive(Serialize, Deserialize)]
pub struct LaunchFile {
    pub version: u32,
    pub identifier: String, pub title: String, pub branch: String,
    pub repository: PathBuf,
    pub worktree: WorktreePlanFile,           // {"kind":"git",path,branch,remote,head} | {"kind":"command",command} | {"kind":"none"}
    pub setup: Option<String>,
    pub profile: Option<(String, PathBuf)>,   // (variable, folder)
    pub prompt: String,
}
pub fn write(dir: &Path, file: &LaunchFile) -> anyhow::Result<PathBuf>; // <dir>/<ISSUE>-<millis>.json
pub fn take(path: &Path) -> anyhow::Result<LaunchFile>;                // reads, deletes, refuses another version

// infra/launch/launcher.rs
pub enum Step { Reading, Worktree, Setup, Agent }
pub struct Failure { pub step: Step, pub reason: String, pub left: Option<PathBuf> }
impl std::fmt::Display for Failure { /* below */ }
/// `agent launch <launch file> -- <agent words…>`. Returns only on failure:
/// on success the process has become the agent.
pub fn launch_from_args(args: &[String]) -> Failure;
```

`main` prints the `Failure` to stderr and exits with status 1. Its text: `linear-tui: <step> failed: <reason>`, steps worded `reading the launch file`, `making the worktree`, `running setup`, `starting the agent`; then, when `left` is set, a line `The worktree <path> was left in place.` Before each step the launcher prints one line to stdout saying what it does (`Making the worktree <path>`, `Running setup: <setup>`, `Starting <program>`), so the pane shows progress.

Order: take the file (deleted before anything else runs); the worktree (none: the repository); `setup` with `sh -c` in it, stdio inherited; then `Command::new(words[0]).args(&words[1..]).arg(prompt)`, `current_dir(worktree)`, the profile variable set when given, and `CommandExt::exec`. `worktree_command` and `setup` get `LINEAR_TUI_ISSUE`, `LINEAR_TUI_BRANCH`, `LINEAR_TUI_TITLE`, `LINEAR_TUI_SLUG` (`slug` of Task 3). For `Command`, the worktree is the one `git worktree list --porcelain` entry not there before; none or several is a failure naming how many. On a non-Unix build `launch_from_args` returns a `Failure` at `Step::Agent` saying the launcher needs a Unix system.

- [ ] **Step 1: Write the failing tests** in `tests/launcher.rs`. A `Lab` like `tests/recipes.rs`'s: scratch `bin/` stubs (`claude`, `mytool`) that write their pid (`$$`), their working directory, each argument NUL-separated, and `env`, to files in `out/`; `PATH` safe; `HOME`, `XDG_CONFIG_HOME`, `LINEAR_TUI_STATE_DIR` scratch; the git environment; a bare remote `remote.git` (`-b main`) with one commit and a clone `repo`. Each test writes the launch file as JSON by hand and runs `BIN agent launch <file> -- claude` (or other words) with `env_clear`.
  - `the_agent_starts_in_a_new_worktree_on_the_issues_branch` (the stub's working directory is `<plan path>`; `git -C repo branch --list me/eng-42-fix` shows it; it has no upstream: `git rev-parse --abbrev-ref me/eng-42-fix@{upstream}` fails).
  - `the_prompt_arrives_whole_as_the_last_argument` (words `claude --x`; prompt `first 'line'\nsecond "line" $HOME * \`x\``: arguments are `--x` then the prompt, byte for byte).
  - `the_agent_replaces_the_launcher` (the stub's `$$` equals the spawned child's `id()`).
  - `the_profile_reaches_the_agent` (`CLAUDE_CONFIG_DIR=<scratch>/p` in the stub's `env`).
  - `the_launch_file_is_deleted_once_read`, also after a failure at the worktree step.
  - `setup_runs_in_the_worktree_before_the_agent` (setup writes `pwd` and `$LINEAR_TUI_SLUG` to a file; the agent ran after).
  - `a_failed_setup_names_the_step_and_leaves_the_worktree` (setup `exit 3`: status 1, stderr `linear-tui: running setup failed:` and `The worktree <path> was left in place.`, the worktree still exists, the agent stub never ran).
  - `a_failed_fetch_names_the_worktree_step` (the bare remote moved away: status 1, `making the worktree failed`, no worktree, no `left` line).
  - `a_worktree_command_that_adds_one_worktree_is_used` (`git worktree add "../w/$LINEAR_TUI_SLUG" -b "$LINEAR_TUI_BRANCH"`); `a_worktree_command_that_adds_none_fails`; `a_worktree_command_that_adds_two_fails`.
  - `with_no_worktree_the_agent_works_in_the_repository`.
  - `a_repository_with_a_space_in_its_path_gets_its_worktree`.
  - `an_agent_that_is_not_there_fails_at_the_agent_step` (words `nosuch`).
  - `a_launch_file_of_another_version_is_refused` and `a_missing_launch_file_is_refused`.
  - `file.rs` unit tests: `a_launch_file_round_trips`; `a_launch_file_is_owner_only`.
- [ ] **Step 2:** Run `cargo test --test launcher` and `cargo test file::` and see them fail.
- [ ] **Step 3:** Implement. Reuse `crate::private_file::write` for the file.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): a launcher that makes the worktree, runs setup and becomes the agent`.

### Task 6: A launch in linear-tui's own terminal

**Files:**
- Modify: `src/core/entity/agent.rs` (`Launch::starter`, `Starter`; `Hosted::agent_words`, `Hosted::link`)
- Modify: `src/infra/launch/mod.rs` (`start`, `host_start`)
- Modify: `src/infra/handoff.rs` (`launch_in` reads `Starter::Command`; the profile check moves to a shared `check_profile`)
- Modify: `src/infra/dispatch.rs` (route `Launch` by its starter)
- Modify: `src/interface/cli/agent.rs` (`agent list` names the agent)
- Modify: every `Launch { command: .. }` the compiler names (tests in `usecase/agent.rs`, `app/agents.rs`, `runtime.rs`, `message.rs`, `cli/issue.rs`, `infra/handoff.rs`), and `runtime.rs` `external()` (`Starter::Command(c)` keeps today's text)
- Modify: `tests/agent_host.rs` (`--features agent-terminal`)

**Interfaces, consumes:** `Embedded`, `WorktreePlan` (Task 5), `LaunchFile`, `file::write` (Task 5), `agent_host::start`, `NO_TERMINAL`, `PANES`.

**Interfaces, produces:**

```rust
// entity/agent.rs
pub enum Starter { Command(String), Embedded(Embedded) }
pub struct Launch { /* `command: String` becomes */ pub starter: Starter, /* rest as today */ }
impl Hosted {
    /// The agent's own words: after `--` when the host runs `<program> agent launch <file> -- …`,
    /// else the whole command.
    pub fn agent_words(&self) -> &[String];
}
// `Hosted::link` names the agent by the base name of `agent_words()[0]`.

// infra/launch/mod.rs
/// Start an embedded launch: check the profile, write the launch file, start a host
/// running `<exe> agent launch <file> -- <agent words>` in the repository.
pub async fn start(launch: &Launch) -> anyhow::Result<()>;
pub fn host_start(launch: &Launch, exe: &Path, file: &Path) -> HostStart;

// infra/handoff.rs
pub(crate) fn check_profile(agent: &AgentStart) -> anyhow::Result<()>; // today's checks and words
```

`start` fails with `NO_TERMINAL` when `PANES` is false, before writing anything. It writes the file under `<state>/handoff/` (pruned with the prompt files, by today's `clear_old`), with `std::env::current_exe()` as the program. An `Embedded` launch always has `launch.agent`; `start` says so with `expect`. `dispatch`: `Starter::Command(_)` runs `handoff::launch` as today; `Starter::Embedded(_)` runs `launch::start`; both answer `Message::HandedOff`. `agent list`'s table shows `agent_words()` in its Command column; `--json` keeps `command` whole and adds `"agent": "<base name>"` to each entry.

- [ ] **Step 1: Write the failing tests.**
  - `entity/agent.rs`: `a_launchers_host_is_named_after_its_agent` (`[/x/linear-tui, agent, launch, /s/f.json, --, claude, --x]`: `agent_words() == [claude, --x]`, `link().agent == "claude"`); `any_other_host_is_named_by_its_program` (today's behaviour).
  - `infra/launch/mod.rs`: `the_host_runs_linear_tuis_own_launcher` (`host_start` gives `cwd` the repository, `command == [exe, "agent", "launch", file, "--", "goose", "run", "-s", "-t"]`, the organisation of the `Embedded`); `#[cfg(not(all(unix, feature = "agent-terminal")))] without_the_embedded_terminal_a_launch_says_no_terminal` (error text `NO_TERMINAL`, no file written in a scratch state dir; give `start` a `start_in(launch, state_dir)` twin for this, as `handoff::launch_in` is); `a_missing_profile_folder_stops_an_embedded_launch` (feature build only, nothing written).
  - `infra/handoff.rs`: the existing tests pass with `Starter::Command`, unchanged otherwise.
  - `cli/agent.rs`: `agent_list_names_a_launchers_agent` (table cell `claude --x`, JSON `"agent": "claude"` and `command` whole).
  - `tests/agent_host.rs`: `a_launched_agent_runs_in_its_worktree_and_is_listed_by_name`: a scratch repository with a bare remote; write a launch file (`none` worktree) by hand; `agent start ENG-1 --cwd <repo> -- <BIN> agent launch <file> -- <stub>` where the stub writes its working directory and then `cat`s; `agent list --json` shows `"agent"` the stub's name; the stub's directory is the repository; stop it (the `Lab` drop already stops what it started).
- [ ] **Step 2:** Run `cargo test launch`, `cargo test agent_words`, `cargo test --features agent-terminal --test agent_host launched` and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): start a hand-off's launcher in linear-tui's own terminal`.

### Task 7: The hand-off use case, and both ways in

**Files:**
- Modify: `src/core/usecase/agent.rs` (`hand_off`, `handed_off`, `PickedUp`, `Request::Inspect`; `Chosen` becomes private)
- Modify: `src/core/usecase/mod.rs` (`Refusal`)
- Modify: `src/core/message.rs` (`Message::Inspected`, the failure wording)
- Modify: `src/infra/dispatch.rs` (`Inspect` runs `launch::inspect`)
- Modify: `src/interface/tui/app/mod.rs` (`Applied` and `App` take `handoff_settings` in place of `handoff`, `harness`, `harness_command`, `harness_profile`), `app/agents.rs` (`hand_off`), `app/messages.rs` (`Inspected`)
- Modify: `src/interface/cli/mod.rs` (`Host`: `handoff_settings`, `panes`, in place of `handoff_command`, `chosen_agent`; drop `ChosenAgent`), `src/commands.rs` (the host), `src/interface/cli/issue.rs` (`handoff`), the test hosts

**Interfaces, consumes:** `HandoffSettings`, `RepoFrom`, `Resolved`, `slug`, `worktree_path`, `is_issue_worktree` (Task 3); `Inspect`, `Checkout` (Task 4); `Embedded`, `WorktreePlan` (Task 5); `Starter` (Task 6).

**Interfaces, produces:**

```rust
// usecase/agent.rs
pub enum Request { /* as today */ Inspect(Inspect) }
pub fn hand_off(
    store: &Store, agents: &[AgentLink], notes: &Notes, issue_id: &IssueId,
    settings: &HandoffSettings, panes: bool, looked: Option<&Checkout>,
) -> Result<Request, Refusal>;
pub struct PickedUp { /* as today */ pub pane: Option<String> } // the identifier, for an embedded launch

// message.rs
Message::Inspected(Box<Checkout>)   // failure wording: "Failed to look at the repository"

// usecase/mod.rs, new refusals and their words
NoHarness                                   // "No coding agent is set: choose one under Agents in Settings (g s), or `linear-tui config set agent.harness <agent>`"
NoBranchName(String)                        // "Linear gave no branch name for {0}, and a git worktree needs one: set agent.worktree to command or none"
NoWorktreeCommand                           // "agent.worktree is command, but agent.worktree_command is not set"
NotARepository { path: String, team: Option<String> } // "{path} is not a git repository" + with team: ": set the repositories for {team} with `linear-tui config set teams.{team}.repositories <path>`"
NotOnPath(String)                           // "{0} is not on PATH"
WorktreeExists { identifier: String, path: String } // "A worktree for {identifier} already exists: {path}"
BranchExists { branch: String, path: String }       // "The branch {branch} already exists in {path}"
NoRemote(String)                            // "{0} has no remote to make the worktree from"
WhichRemote(String)                         // "{0} has several remotes and none is origin: set agent.worktree to command"
NoDefaultBranch { remote: String, path: String }    // "The default branch of {remote} is not known in {path}: run `git remote set-head {remote} --auto` there"

// cli/mod.rs, on Host
fn handoff_settings(&self, cwd: &Path) -> Result<HandoffSettings>; // a config that cannot be read is an error
fn panes(&self) -> bool;                                            // agent_host::PANES
```

Rules for `hand_off`'s doc comment, one test each, judged in this order:
- **`command`**: today's rules and refusals, in today's order, with `settings.handoff`, `here_harness`, `here_profile` and `harness_command`; the launch's starter is `Starter::Command`. Nothing new applies.
- **`embedded`**: refused first without the embedded terminal (`panes` false: `NoEmbeddedTerminal`); then today's viewer, issue, and agent-already-on refusals; then the repository is `settings.repository_for(<team key>)` and its settings `settings.resolve(..)`; refused with no `harness` (`NoHarness`), then the shipped agent and profile refusals (`NoHarnessCommand`, `NoProfileFor`); for `git`, no branch name; for `command`, no `worktree_command`.
- With nothing looked at, or a `Checkout` of another issue or repository, the answer is `Request::Inspect` (repository, branch, the agent's first word). With the checkout: not git (naming the team when the repository came from `RepoFrom::Here`); the program not found; a worktree of the issue among `checkout.worktrees`; for `git`, the branch already there, then the remote: one remote is used, several use `origin`, none or several without `origin` are refused, and one with no `head` is refused.
- Then the launch: `Starter::Embedded` with the repository, the plan (`Git { path: worktree_path(repo, dir, &slug(branch)), branch, remote, head }`, `Command`, or `None`), `setup`, and the organisation on screen (`store.organization`); the agent from the harness table; the prompt as today, ending with the worktree line unless the plan is `None`.
- `handed_off` adds: an embedded launch's `PickedUp::pane` is its identifier; a command launch's is `None`.

- [ ] **Step 1: Write the failing use case tests** in `usecase/agent.rs`. A helper `settings(terminal, ..) -> HandoffSettings` and a helper `checkout(..) -> Checkout` (a git repository with `origin` at `main`, no worktrees, branch absent, program found), each with a doc comment.
  - Command mode: the existing hand-off tests pass with `Terminal::Command` settings; `handing_off_without_a_command_says_which_setting_to_add` now sets `Terminal::Command` explicitly.
  - `an_embedded_hand_off_without_the_embedded_terminal_is_refused` (`NoEmbeddedTerminal`, before `ViewerNotLoaded`).
  - `an_embedded_hand_off_first_asks_to_look_at_the_repository` (the `Inspect` names the team's first repository, the branch, `goose` for `harness = "goose"`).
  - `an_embedded_hand_off_without_an_agent_is_refused` (`NoHarness`); `a_custom_agent_without_a_command_is_refused_in_the_embedded_terminal_too`.
  - `a_git_worktree_needs_a_branch_name`; `a_worktree_command_must_be_set`.
  - `a_look_at_another_repository_asks_to_look_again` (Review Focus 5: a `Checkout` for `/old` while `/new` is chosen gives `Request::Inspect` for `/new`).
  - `a_folder_that_is_not_git_is_refused`; `a_team_with_no_entry_names_its_setting_when_here_is_not_git` (the words hold `teams.ENG.repositories`).
  - `an_agent_not_on_path_is_refused`.
  - `an_issue_with_a_worktree_is_refused` (`/w/eng-42-old` in `worktrees`); `the_repositorys_own_folder_does_not_count` (repository `/r/eng-42-app`, empty `worktrees`: launches).
  - `an_existing_branch_is_refused_for_a_git_worktree` and `an_existing_branch_is_left_to_a_worktree_command`.
  - `a_repository_with_no_remote_is_refused`; `of_several_remotes_origin_is_used`; `several_remotes_without_origin_are_refused`; `a_remote_with_no_default_branch_is_refused`.
  - `an_embedded_launch_names_its_worktree_and_setup` (plan `Git { path: "/r/acme-app/../acme-app-worktrees/eng-42-fix", branch: "me/eng-42-fix", remote: "origin", head: "main" }`, `setup`, organisation id).
  - `a_repositorys_own_agent_and_profile_are_used` (entry `harness = "codex"`, `harness_profile`: `agent.command == ["codex"]`, profile `("CODEX_HOME", ..)`).
  - `the_prompt_says_the_worktree_is_the_checkout` (ends with `"\n\nThis worktree is the checkout for this issue. Do not create another."`); `with_no_worktree_the_prompt_says_nothing_of_one`.
  - `an_embedded_hand_off_opens_the_agents_pane_once_started` (`handed_off` gives `pane == Some("ENG-42")`); `a_command_hand_off_opens_no_pane`.
- [ ] **Step 2: Write the failing way-in tests.**
  - `app/agents.rs`: `g_h_in_the_embedded_terminal_asks_to_look_first` (outbox holds `Inspect`, `handing_off` set, status `Looking at <repo>…`); `what_was_found_hands_the_issue_off` (`Message::Inspected` gives a `Launch` with `Starter::Embedded`, status `Handing ENG-42 off…`); `a_refusal_after_the_look_ends_the_hand_off` (status is the refusal's words, `handing_off` cleared); `an_answer_for_another_issue_is_ignored`; `changing_the_terminal_in_settings_takes_effect_at_once` (apply a config with `terminal = "command"` and `handoff`: `g h` gives a `Starter::Command` launch).
  - `cli/issue.rs`: `handoff_looks_then_starts_the_agent_in_linear_tuis_terminal` (the test `Linear` answers `Inspect` with a good `Checkout` and the launch with `HandedOff`; the recorded launch is `Starter::Embedded`; the output ends with the line `The agent runs in linear-tui's own terminal: linear-tui agent list shows it, and g w in linear-tui opens it.`); `handoff_refused_after_the_look_sends_nothing_to_linear`; `handoff_without_the_embedded_terminal_says_no_terminal` (`panes` false); the existing hand-off tests pass with `Terminal::Command` settings.
- [ ] **Step 3:** Run `cargo test usecase::agent`, `cargo test app::agents`, `cargo test cli::issue` and see them fail.
- [ ] **Step 4: Implement.** The CLI keeps its check before Linear for `Terminal::Command` with no `handoff` (`NoHandoffCommand`), sets `store.organization` from `host.acting_organization()`, and runs `hand_off` again with the `Checkout` the `Inspect` answers. `--json` gains `"terminal": "embedded" | "command"`. The TUI records the hand-off under way as today and answers `Inspected` only for that issue.
- [ ] **Step 5:** Run the task gate.
- [ ] **Step 6:** Commit: `feat(agent): g h and issue handoff start the agent in linear-tui's own terminal`.

### Task 8: After an embedded hand-off: the pane, the control channel, a headless instance

**Files:**
- Modify: `src/interface/tui/app/mod.rs` (`handing_off: Option<(IssueId, Hands)>`), `app/agents.rs`, `app/messages.rs` (`HandedOff`, `request_failed`)
- Modify: `src/runtime.rs` (`external()` for an embedded launch; tests)

**Interfaces, consumes:** `PickedUp::pane` (Task 7), `Hands`, `agent::Request::OpenPane`.

Rules (in the doc comment of `App::hand_off`; the use case rule is Task 7's): once an embedded hand-off has started, its pane opens when a person asked for it with a key; when the control channel asked, it does not, and the status line adds `; g w opens its terminal`. A failed look ends the hand-off with an error `Could not look at <repository>: <error>` and `Linear was not changed.`, as a failed launch does. A `--headless` instance holds an embedded launch, as it holds a command one.

- [ ] **Step 1: Write the failing tests.**
  - `app/agents.rs`: `an_embedded_hand_off_opens_the_pane_for_a_person` (after `HandedOff` with an embedded launch and `Hands::Keyboard` recorded: outbox holds `OpenPane { identifier: "ENG-42" }`); `a_hand_off_asked_through_the_control_channel_opens_no_pane` (Review Focus 1: `Hands::Control` recorded at `g h`; no `OpenPane`; `app.pane` stays `None`; status ends `; g w opens its terminal`); `a_command_hand_off_opens_no_pane`; `a_failed_look_ends_the_hand_off_and_says_linear_was_not_changed`.
  - `runtime.rs`: `a_headless_instance_holds_an_embedded_hand_off` (held text `would start the agent on ENG-42 in linear-tui's own terminal`, answer `Hand-off held: nobody is at the desktop`, `handing_off` cleared); with `--features agent-terminal`, `a_control_channel_g_h_never_moves_the_keys` (drive `g h` through the control path the existing control tests use, answer the look and the launch with stub messages, and assert no `OpenPane` reached `carry_out_pane` and `hands` and focus are unchanged).
- [ ] **Step 2:** Run `cargo test app::agents` and `cargo test runtime` and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `feat(agent): open an embedded hand-off's pane, for a person only`.

### Task 9: Docs

**Files:**
- Modify: `docs/configuration.md`, `docs/agents.md` (section 6), `docs/cli.md` (`issue handoff`, `config` keys, `agent list`), `examples/handoff/README.md`, `AGENTS.md` (project map: `src/infra/launch/`, `tests/launcher.rs`), `docs/development.md` (the Tests table: the launcher row)

- [ ] **Step 1:** `docs/configuration.md`: the sample file gains the new keys with placeholder names; a section "The built-in hand-off" before "The hand-off command": what `g h` does (repository, worktree, setup, agent, pane), `terminal` and its rule, `worktree` and its three values, `worktree_dir` with `{repo}`, `worktree_command` with its four variables and "exactly one worktree", `setup`, `[teams.ENG] repositories = ["~/dev/acme-app", "~/dev/acme-infra"]` and which is used, whose entry applies (the spec's "Whose entry applies"), every refusal in one table (setting to fix), what happens when a step fails (message in the pane, worktree left, issue already picked up), that it needs the embedded terminal (release binaries, or `--features agent-terminal`) and is refused with the `NO_TERMINAL` words otherwise and on Windows, and that linear-tui never adds a flag that skips an agent's prompts, so an agent that asks for trust asks in the pane. "The hand-off command" is then described as `terminal = "command"`, the way to do what the settings cannot.
- [ ] **Step 2:** `docs/agents.md` section 6 rewritten around the built-in hand-off; the recipes as the escape hatch. `docs/cli.md`: `issue handoff` with both terminals, its new output line and `--json` field; `agent list`'s `agent` field; the new keys in the `config list` example. `examples/handoff/README.md`: a recipe runs only with `terminal = "command"`, or with `handoff` set and `terminal` unset; say so at the top. `AGENTS.md`, `docs/development.md`: the new files.
- [ ] **Step 3:** Check: `grep -rn $'\xe2\x80\x94'` (U+2014) over the changed files finds nothing; every key named in the docs is in `DEFINITIONS`; no real name, path or team key appears; `cargo test` passes (some tests read the docs).
- [ ] **Step 4:** Run the task gate.
- [ ] **Step 5:** Commit: `docs(agent): the built-in hand-off`.

---

## For the person, not for an implementing agent

No implementing agent runs these. They need real agents, accounts, and a Linear workspace you can change.

1. A fresh install of a release binary, `[agent] harness = "claude"`, nothing else set, in a git clone: `g h` on a throwaway issue opens the pane, the worktree appears under `../<repo>-worktrees/<slug>` on Linear's branch, Claude Code starts with the prompt, and its trust prompt shows in the pane and can be answered.
2. The same with `setup = "pnpm install"` in a JavaScript repository: the install's output scrolls in the pane, then the agent starts.
3. `setup = "false"`: the pane shows `running setup failed`, names the worktree left in place, and the issue is already in a started state (the known risk).
4. Two client repositories with their own `harness_profile` (`~/.claude-acme` and another) under `[teams.ENG] repositories`: hand off from a third directory and confirm the agent is signed in to the right client.
5. `terminal = "command"` with your existing cmux recipe: the hand-off behaves exactly as before.
6. Quit linear-tui while `setup` runs: the agent still starts; `linear-tui agent list` shows it named `claude`; `g w` after relaunch opens it.
7. One hand-off each with Codex and OpenCode (the least certain rows of the harness table).
8. `cargo install` without the feature: `g h` with no `handoff` says the `NO_TERMINAL` words.

## Calls the author made

1. One plan, nine tasks, one PR: a split would merge settings that do nothing on their own.
2. The disk checks are a round trip (`Request::Inspect`, `Message::Inspected`) and `hand_off` is called twice, so the core stays free of I/O and every refusal stays a rule of `hand_off`, not of a second use case.
3. The launcher reads a private launch file and takes the agent's words after `--`, so nothing is spliced into shell, the host (whose hello cannot change shape) names the agent, and `agent list` shows `claude`, not the launcher.
4. `agent launch` is built on every Unix build, feature or not, so its tests run in the default `cargo test`; only starting it in a host needs the feature.
5. Refusals added beyond the spec: no branch name, no remote, several remotes without `origin`, remote default branch unknown, `worktree = "command"` without a command. The repository's own worktree never counts as the issue's.
6. `git worktree add --no-track`; the default branch is read from `refs/remotes/<remote>/HEAD`, never fetched or guessed.
7. The worktree line of the prompt is written by the use case, not the launcher.
8. The profile variable reaches the agent only, not `setup` or `worktree_command`.
9. `setup` and `worktree_command` get the same four `LINEAR_TUI_*` variables.
10. A team key is the identifier's prefix; team keys in the file are upper-case letters and digits; list values are typed separated by commas.
11. The pane opens only for a person; a control-channel hand-off starts the agent and says `g w` opens it. A headless instance holds every launch.
12. `--json` of `agent list` and `issue handoff` only gains fields (`agent`, `terminal`).
13. No picker for the first hand-off (see the spec's amendment 3).

## Risks, gaps, elevation

**Risks**
- The issue is picked up when the host has started, before the worktree exists: a failed fetch or setup leaves it started with no agent (the spec's accepted risk). The pane says what failed.
- `current_exe()` after the binary was replaced mid-session may run a newer launcher: the launch file's `version` refuses a mismatch, visibly, rather than misreading it.
- macOS paths through `/tmp` and symlinks: every path is canonicalized once in `handoff_settings`; a repository that does not exist keeps its written path, and the refusal names it.
- An agent that stops for trust waits in the pane: visible now, but a control-channel hand-off opens no pane, so it waits unseen until a person presses `g w`.
- `Launch` changes shape (`starter`): every construction site moves in Task 6; a missed `external()` text would hold a launch with the wrong words.

**Gaps**
- No cleanup of worktrees for finished issues; no per-repository environment beside the profile folder.
- The settings screen cannot hide rows that only matter for another choice (worktree folder when the worktree is a command); help text says when each applies.
- A repository's own rows show only for the directory linear-tui runs in; others are set with `config set`.
- Several remotes without `origin` are refused rather than chosen by a setting.

**Elevation**
- The `NoHarness` refusal opens Settings on "Coding agent"; a "Test hand-off" row that runs the look without starting anything.
- Show the launcher's steps as a checklist in the pane's title while it runs.
- Remove a worktree when its issue completes; offer to reuse an existing worktree of the issue instead of refusing.
