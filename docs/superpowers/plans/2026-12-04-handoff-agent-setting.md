# Hand-off Agent Setting Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A setting chooses which coding agent a hand-off starts, from nine built in or a custom command, with a profile folder per repository.

**Architecture:** One table of agents in `src/core`. The hand-off use case resolves the settings against it into what to start, and the infra layer hands that to the recipe scripts as environment variables. The recipes run the command they are given; the cmux row script looks for every agent's command.

**Tech Stack:** Rust (MSRV 1.88), POSIX `sh` recipes, `jq` and `git` in recipe tests.

**Spec:** `docs/superpowers/specs/2026-12-03-handoff-agent-setting-design.md`. Read it first. It is the authority; this plan argues from it.

## Global Constraints

- Settings: `[agent] harness`, `[agent] harness_command`, `[agent] harness_profile`, `[workspaces."<path>"] harness`, `[workspaces."<path>"] harness_profile`. No other new keys.
- `harness` values, in this order: `claude`, `codex`, `gemini`, `pi`, `opencode`, `copilot`, `goose`, `qwen`, `droid`, `custom`. **No default.**
- Unset `harness`: the hand-off's environment gains nothing. Today's behaviour, byte for byte.
- Variables: `LINEAR_TUI_AGENT`, `LINEAR_TUI_AGENT_COMMAND`, `LINEAR_TUI_AGENT_PROFILE_VAR` (hand-off); `LINEAR_TUI_AGENT_COMMANDS` (the `agents` command, always).
- A custom command is refused if it holds any of: `'` `"` `\` `;` `&` `|` `<` `>` `$` `` ` `` `(` `)` `*` `?` `[` `]` `{` `}` `~` `#` `!`, or any whitespace other than a space.
- **Never add a flag that skips an agent's trust or permission prompts.** The table's words are exactly the spec's.
- Layers (`tests/architecture.rs`): `src/core` does no I/O; `src/interface/tui` names neither `crate::infra` nor `tokio`; `src/infra` names neither `ratatui` nor `crossterm`.
- Use-case rules live in the use case's doc comment with one test per rule (`tests/usecase_spec.rs`, `docs/development.md` "The use case layer").
- Tests never read or write the real config or state directory. No test runs a real agent. Never run `cargo run` with no subcommand, nor `linear-tui config set/unset`, against the real config.
- `mise` may be absent: run the cargo commands of `mise.toml` directly. This is a binary crate: `cargo test <filter>`, never `--lib`.
- No em dashes in anything written. Commits by the `conventional-commit` skill; each message ends with the `Claude-Session:` line the controller supplies.
- Fail fast. No fallbacks beyond the ones the spec names (an absent variable means "as today").

**Note on PR #14 (the agent pane):** it also edits `DEFINITIONS`, `KNOWN_KEYS` and `Kind` (it adds `Kind::KeyPress`). If it merges to `main` while this plan runs, merge `main` into this branch before Task 2 or after the last task, and keep both sets of rows.

## Review Focus

1. **An exported `LINEAR_TUI_AGENT=pi` with `harness` unset** must still start pi. Test in Task 6.
2. **A prompt that names another agent** ("try codex") must not mark a row. Test in Task 7.
3. **A profile folder that does not exist** must stop the hand-off before the recipe runs, naming the path. Test in Task 4.
4. **A custom command with a quote or `$(...)`** must be refused at `config set` and at load, not at hand-off. Tests in Tasks 1 and 2.
5. **Flipping the setting while an agent runs** must keep that agent's mark. Test in Task 7 (two different agents at once).

---

### Task 1: The table of agents

**Files:**
- Create: `src/core/entity/harness.rs`
- Modify: `src/core/entity/mod.rs` (declare and re-export)

**Interfaces, produces:**

```rust
/// One coding agent linear-tui knows how to start.
pub struct Harness {
    pub id: &'static str,            // "gemini"
    pub name: &'static str,          // "Gemini CLI"
    pub command: &'static str,       // "gemini"
    pub words: &'static [&'static str], // ["-i"], between the command and the prompt
    pub profile_var: Option<&'static str>, // "GEMINI_CLI_HOME"
}
pub const HARNESSES: &[Harness];           // the nine, in the spec's order
pub const CUSTOM: &str = "custom";
pub const HARNESS_CHOICES: &[&str];        // the nine ids, then "custom"
pub fn harness(id: &str) -> Option<&'static Harness>;
/// The words of a custom command, or the first character that is not allowed.
pub fn plain_words(text: &str) -> Result<Vec<&str>, char>;
```

- [ ] **Step 1: Write the failing tests** in `harness.rs`:
  - `the_choices_are_the_table_then_custom`: `HARNESS_CHOICES` equals the ids of `HARNESSES` in order, then `"custom"`.
  - `every_entry_is_plain_words`: for each entry, `plain_words` of `command` joined with `words` by spaces is `Ok` and gives them back.
  - `the_table_is_the_specs`: assert each row verbatim: `claude` (no words, `CLAUDE_CONFIG_DIR`), `codex` (none, `CODEX_HOME`), `gemini` (`-i`, `GEMINI_CLI_HOME`), `pi` (none, `PI_CODING_AGENT_DIR`), `opencode` (`--prompt`, `OPENCODE_CONFIG_DIR`), `copilot` (`-i`, `COPILOT_HOME`), `goose` (`run -s -t`, `GOOSE_PATH_ROOT`), `qwen` (`-i`, `QWEN_HOME`), `droid` (none, `None`).
  - `no_entry_skips_a_prompt`: no word of any entry contains `skip`, `yolo`, `dangerous`, `approve` or `allow`.
  - `plain_words_splits_on_spaces`: `"mytool  --chat"` gives `["mytool", "--chat"]`.
  - `plain_words_refuses_each_character`: one assertion per character in the Global Constraints list, plus a tab and a newline, each `Err(that char)`.
  - `an_empty_command_has_no_words`: `plain_words("  ")` is `Ok(vec![])`.
- [ ] **Step 2:** Run `cargo test harness::` and see them fail to compile.
- [ ] **Step 3:** Implement the module. Names as their makers write them: Claude Code, Codex, Gemini CLI, pi, OpenCode, GitHub Copilot CLI, Goose, Qwen Code, Droid.
- [ ] **Step 4:** Run `cargo test harness::`. Expected: pass. Run `cargo test --test architecture`. Expected: pass.
- [ ] **Step 5:** Commit: `feat(agent): a table of the coding agents a hand-off can start`.

### Task 2: The settings

**Files:**
- Modify: `src/core/entity/settings.rs` (`Kind`, `DEFINITIONS`)
- Modify: `src/core/usecase/settings.rs` (`parse_value`; the doc comment that says "that directory's four settings")
- Modify: `src/infra/settings.rs` (`from_toml`, the writer, `expected`)
- Modify: `src/config.rs` (`KNOWN_KEYS`, `WORKSPACE_KEYS`, `AgentConfig`, `WorkspaceConfig`, load-time checks, three accessors)
- Modify: any `match` on `Kind` the compiler names (settings screen, CLI `config`)
- Modify: `docs/configuration.md` only if a test reads it; the prose comes in Task 8

**Interfaces, consumes:** `HARNESS_CHOICES`, `plain_words`, `CUSTOM` (Task 1).

**Interfaces, produces:**

```rust
// settings.rs
pub enum Kind { Text, Number { .. }, Switch, Choice(..), Words } // Words: text that passes plain_words

// config.rs, on Config. A blank value counts as unset, as for handoff_command.
pub fn harness(&self, workspace: &Path, cwd: &Path) -> Option<&str>;      // the directory's, else [agent]'s
pub fn harness_command(&self) -> Option<&str>;                            // [agent] only
pub fn harness_profile(&self, workspace: &Path, cwd: &Path) -> Option<PathBuf>; // "~/" expanded as workspace_key does
```

New `DEFINITIONS` rows, all `Section::Agents` except the two directory rows (`Section::Directory`), all `default: None`:

| path | kind | label |
|---|---|---|
| `agent.harness` | `Choice(HARNESS_CHOICES)` | Coding agent |
| `agent.harness_command` | `Words` | Custom agent command |
| `agent.harness_profile` | `Text` | Profile folder |
| `workspaces.*.harness` | `Choice(HARNESS_CHOICES)` | Coding agent |
| `workspaces.*.harness_profile` | `Text` | Profile folder |

Help text must say, in the builder's words: for `harness`, that unset leaves the choice to the recipe (Claude Code unless changed) and that once set it wins over `LINEAR_TUI_AGENT`; for `harness_command`, that it is used only when the agent is `custom`, is words separated by spaces with no quoting, and that the prompt is added as its last argument; for `harness_profile`, that it is the folder the agent keeps its account in, and that it needs the agent to be set.

- [ ] **Step 1: Write the failing tests.**
  - `usecase/settings.rs`: `a_custom_command_with_a_quote_is_refused` (`config set agent.harness_command 'a "b"'` is refused and the message contains "wrapper script"); `a_custom_command_of_plain_words_is_kept`; `an_agent_off_the_list_is_refused` (`agent.harness = "aider"` names the ten choices). Add the rule to the use case's doc comment.
  - `config.rs`: `a_directorys_agent_wins` (`[agent] harness = "claude"`, `[workspaces."~/dev/app"] harness = "pi"`: `harness()` gives `pi` there and `claude` elsewhere); `a_directorys_profile_wins_and_its_home_is_expanded`; `a_blank_agent_counts_as_none`; `an_unknown_agent_fails_the_load` (the error names `agent.harness` and the value); `a_custom_command_that_is_not_plain_words_fails_the_load` (names `agent.harness_command`); `the_new_keys_are_known` (no "unknown key" warning for any of the five).
  - `infra/settings.rs`: a `Words` value round-trips as a TOML string.
  - Update the existing tests that count the directory's settings (`entry.len()` against `WORKSPACE_KEYS`, and `list`'s test) to the new count.
- [ ] **Step 2:** Run `cargo test settings config::` and see the new tests fail.
- [ ] **Step 3:** Implement. `harness` is stored as `Option<String>` in both config structs and checked in `Config::load` after parsing, so the error names the key. `parse_value` for `Kind::Words` returns `Err("may only hold plain words separated by spaces; put an argument with a space or a quote in a wrapper script")` on a refused character.
- [ ] **Step 4:** Run `cargo test`. Expected: all pass, including `--test usecase_spec` and `--test architecture`.
- [ ] **Step 5:** Commit: `feat(settings): settings for the hand-off's agent and its profile`.

### Task 3: The use case

**Files:**
- Modify: `src/core/entity/agent.rs` (`Launch`, new `AgentStart`)
- Modify: `src/core/usecase/agent.rs` (`hand_off`, its doc comment, tests)
- Modify: `src/core/usecase/mod.rs` (`Refusal`)
- Modify: `src/interface/tui/app/agents.rs:52`, `src/interface/cli/issue.rs:770` (pass `&Chosen::default()` for now; Task 5 wires the real value)

**Interfaces, produces:**

```rust
// entity/agent.rs
/// The agent a hand-off starts, when the settings choose one.
pub struct AgentStart {
    pub command: Vec<String>,                     // ["goose", "run", "-s", "-t"], never empty
    pub profile: Option<(&'static str, PathBuf)>, // (variable, folder)
}
pub struct Launch { /* as today */ pub agent: Option<AgentStart> }

// usecase/agent.rs
/// The settings that choose the agent, as the config gives them.
#[derive(Default)]
pub struct Chosen<'a> {
    pub harness: Option<&'a str>,
    pub command: Option<&'a str>,   // harness_command
    pub profile: Option<&'a Path>,  // harness_profile, home expanded
}
pub fn hand_off(store, agents, notes, issue_id, command: Option<&str>, chosen: &Chosen) -> Result<Request, Refusal>;

// usecase/mod.rs, new refusals and their words
NoHarnessCommand            // "The coding agent is set to custom: set agent.harness_command to the command that starts it"
ProfileNeedsHarness         // "A profile folder is set: set agent.harness to say which coding agent it is for"
NoProfileFor(String)        // "{name} has no profile folder that linear-tui knows of: unset harness_profile, or start it from a wrapper script"
```

Rules to add to `hand_off`'s doc comment, one test each:

- [ ] **Step 1: Write the failing tests.**
  - `with_no_agent_chosen_the_launch_names_none`: `Chosen::default()` gives `launch.agent == None`.
  - `a_chosen_agent_starts_with_its_words`: `harness = "goose"` gives `command == ["goose", "run", "-s", "-t"]`, `profile == None`.
  - `a_custom_agent_starts_with_its_command`: `custom` with `"mytool --chat"` gives `["mytool", "--chat"]`.
  - `a_custom_agent_without_a_command_is_refused`: `Refusal::NoHarnessCommand`. Also when the command is blank.
  - `a_custom_command_is_ignored_for_another_agent`: `harness = "pi"`, `command = "mytool"` gives `["pi"]`.
  - `a_profile_goes_in_the_agents_own_variable`: `claude` with `/p` gives `Some(("CLAUDE_CONFIG_DIR", "/p"))`; `codex` gives `CODEX_HOME`.
  - `a_profile_without_an_agent_is_refused`: `Refusal::ProfileNeedsHarness`.
  - `a_profile_for_an_agent_with_no_variable_is_refused`: `droid` gives `NoProfileFor("Droid")`; `custom` gives `NoProfileFor("A custom agent")`.
  - The existing refusals (no hand-off command, viewer, issue, agent already on) still come first, in today's order: assert `NoHandoffCommand` wins over `NoHarnessCommand`.
- [ ] **Step 2:** Run `cargo test usecase::agent` and see them fail.
- [ ] **Step 3:** Implement. An unknown `harness` id cannot reach here (Task 2 fails the load), so treat it as a bug: `unreachable!` with the id in the message is wrong for a use case; return `Refusal::NoHarnessCommand` is wrong too. Add no branch: look the id up with `harness(id).expect("the config holds only known agents")`, and say so in a comment.
- [ ] **Step 4:** Run `cargo test`. Expected: pass, with `usecase_spec`.
- [ ] **Step 5:** Commit: `feat(agent): a hand-off resolves the chosen agent and its profile`.

### Task 4: What the commands are given

**Files:**
- Modify: `src/infra/handoff.rs` (`launch_in`)
- Modify: `src/infra/agents.rs` (`CommandWatch::start`, `list`)
- Modify: `src/runtime.rs` (`command_watch`, and the restart at lines 226 to 228)

**Interfaces, consumes:** `Launch.agent`, `HARNESSES`, `plain_words`.

**Interfaces, produces:**

```rust
// infra/agents.rs
pub fn start(command: String, workspace: PathBuf, commands: String) -> Self; // commands: LINEAR_TUI_AGENT_COMMANDS
// core/entity/harness.rs (pure, so the TUI layer can call it)
/// Every built-in agent's command, then the first word of `custom` when it has one, by spaces.
pub fn commands(custom: Option<&str>) -> String;
```

- [ ] **Step 1: Write the failing tests.**
  - `harness.rs`: `the_commands_are_every_agents_and_the_custom_one`: `commands(None)` is `"claude codex gemini pi opencode copilot goose qwen droid"`; `commands(Some("mytool --chat"))` appends ` mytool`; a custom first word already in the list is not repeated.
  - `handoff.rs` (alongside the existing `WRITE_ENV` tests, which write `env` to a scratch workspace):
    - `with_no_agent_the_command_gains_no_variable`: with `LINEAR_TUI_AGENT`, `LINEAR_TUI_AGENT_COMMAND` and `LINEAR_TUI_AGENT_PROFILE_VAR` removed from the test process's own environment for the child (use `env -u` inside the test command, not `std::env::remove_var`), none appears.
    - `a_chosen_agent_is_named_two_ways`: `["goose","run","-s","-t"]` gives `LINEAR_TUI_AGENT=goose` and `LINEAR_TUI_AGENT_COMMAND=goose run -s -t`.
    - `a_profile_is_given_by_name_and_by_value`: with an existing scratch folder, `CLAUDE_CONFIG_DIR=<folder>` and `LINEAR_TUI_AGENT_PROFILE_VAR=CLAUDE_CONFIG_DIR`.
    - `a_profile_folder_that_is_missing_stops_the_hand_off`: the error contains the path and "does not exist"; the command did not run (it would have written a marker file); no prompt file is left behind.
    - `a_profile_that_is_a_file_stops_the_hand_off`.
  - `agents.rs`: `the_command_is_told_every_agents_command`: `list` with a command that prints `$LINEAR_TUI_AGENT_COMMANDS` inside a JSON label shows the value passed.
- [ ] **Step 2:** Run `cargo test handoff:: agents:: harness::` and see them fail.
- [ ] **Step 3:** Implement. In `launch_in`, check the profile folder with `Path::is_dir` before the prompt file is written. `envs` becomes a `Vec`. `runtime.rs` passes `harness::commands(app.harness_command.as_deref())`; that field arrives in Task 5, so pass `harness::commands(None)` here and leave a `// Task 5` line that Task 5 removes.
- [ ] **Step 4:** Run `cargo test`. Expected: pass.
- [ ] **Step 5:** Commit: `feat(agent): tell the hand-off and agents commands which agent`.

### Task 5: Both ways in

**Files:**
- Modify: `src/interface/tui/app/mod.rs` (fields beside `handoff`, the directory tuple at line 277, the reload list at lines 401 to 409)
- Modify: `src/interface/tui/app/agents.rs` (`hand_off`)
- Modify: `src/interface/cli/mod.rs:98` (the host trait), its implementation, `src/interface/cli/issue.rs` (`handoff`), the test hosts in `src/interface/cli/config.rs` and `issue.rs`
- Modify: `src/runtime.rs` (the `// Task 5` line; restart the watch when the custom command changes, as it restarts when `agents_command` changes)
- Modify: `docs/cli.md` (`issue handoff`: one sentence on the agent settings)

**Interfaces, produces:** on `App`: `pub harness: Option<String>`, `pub harness_command: Option<String>`, `pub harness_profile: Option<PathBuf>`. On the CLI host trait: `fn chosen_agent(&self, cwd: &Path) -> (Option<String>, Option<String>, Option<PathBuf>)` (harness, command, profile), read as `handoff_command` is.

- [ ] **Step 1: Write the failing tests.**
  - `app/tests.rs`: beside the test at line 1802, `a_directorys_agent_and_profile_are_taken`; `changing_the_agent_in_settings_takes_effect_at_once` (a settings change of `agent.harness` to `pi`, then `hand_off`, gives a launch whose `agent.command == ["pi"]`); `a_custom_agent_without_a_command_says_which_setting` (the status line is `NoHarnessCommand`'s words).
  - `cli/issue.rs`: `handoff_starts_the_chosen_agent` (the launch the test host records has `agent.command == ["gemini", "-i"]`); `handoff_with_a_profile_and_no_agent_fails_and_sends_nothing`.
  - `runtime.rs`: extend the existing watch-restart test (near line 577) so a changed `harness_command` restarts the watch.
- [ ] **Step 2:** Run the three filters and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test`, then `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check`. Expected: clean.
- [ ] **Step 5:** Commit: `feat(agent): g h and issue handoff start the chosen agent`.

### Task 6: The two hand-off recipes

**Files:**
- Modify: `examples/handoff/cmux.sh`, `examples/handoff/host.sh` (code and header comments)
- Create: `tests/recipes.rs` (Unix only: `#![cfg(unix)]`)

**How the tests work.** Each test makes a scratch directory with: a git repository with one commit (the workspace); a `bin/` first on `PATH` holding stubs; a prompt file. It runs the recipe with `sh`, with every `LINEAR_TUI_*` variable set explicitly and `HOME` pointed at the scratch directory.
- Stub `cmux`: writes the value after `--command` to a file. The test then runs that value with `sh -c` and an **empty inherited environment plus `PATH`**, which is what a new terminal is.
- Stub `linear-tui`: writes each argument after `--` on its own line to a file.
- Stub agents (`claude`, `gemini`, `goose`, `pi`, `mytool`): each writes its name, each argument on its own line, and `env` to a file.

- [ ] **Step 1: Write the failing tests**, each for `cmux.sh` and for `host.sh` unless marked:
  - `with_nothing_set_claude_is_run_with_the_prompt`: arguments are exactly `[prompt]`.
  - `an_exported_agent_is_run_when_no_command_is_given`: `LINEAR_TUI_AGENT=pi`, no `LINEAR_TUI_AGENT_COMMAND`: `pi` ran with `[prompt]`.
  - `the_command_given_is_run_with_the_prompt_last`: `LINEAR_TUI_AGENT_COMMAND="goose run -s -t"`: arguments are `run`, `-s`, `-t`, prompt. The prompt holds two lines, a `'`, a `"`, a `$HOME` and a `*`, and arrives as one argument, byte for byte.
  - `the_command_wins_over_the_name`: `LINEAR_TUI_AGENT=pi` with `LINEAR_TUI_AGENT_COMMAND="gemini -i"`: `gemini` ran, `pi` did not.
  - `a_command_is_never_read_as_shell`: `LINEAR_TUI_AGENT_COMMAND="mytool * ;touch <scratch>/pwned"`: `mytool` gets the literal words `*` and `;touch` and the path; no `pwned` file. (linear-tui refuses such a value; the recipe must still not run it.)
  - `a_missing_agent_is_named`: `LINEAR_TUI_AGENT_COMMAND="nosuch -i"`: exit non-zero, stderr `nosuch is not on PATH`, no worktree left.
  - `cmux.sh` only, `the_named_profile_variable_reaches_the_new_terminal`: `LINEAR_TUI_AGENT_PROFILE_VAR=CODEX_HOME`, `CODEX_HOME=/x y`: the stub's `env` holds `CODEX_HOME=/x y`. And `claude_s_folder_still_crosses_with_no_name_given`: `CLAUDE_CONFIG_DIR=/p` alone still reaches the agent.
  - `cmux.sh` only, `a_profile_variable_with_a_bad_name_is_refused`: `LINEAR_TUI_AGENT_PROFILE_VAR='X;rm'` exits non-zero. (It is spliced into shell.)
- [ ] **Step 2:** Run `cargo test --test recipes`. The first two pass on today's scripts; the rest fail.
- [ ] **Step 3:** Change the recipes. In both: when `LINEAR_TUI_AGENT_COMMAND` is set and not empty, `set -f`, split it into the positional parameters, `set +f`; the first is the agent for the `PATH` check. Otherwise the one word `${LINEAR_TUI_AGENT:-claude}`. `host.sh` passes the words then the prompt after `--`. `cmux.sh` builds `cmd` from `quote` of each word. For the profile, `cmux.sh` accepts a name only if it matches `[A-Za-z_][A-Za-z0-9_]*`, and reads the value with `eval` of that checked name. Update each header's "Reads" list.
- [ ] **Step 4:** Run `cargo test --test recipes` and, if installed, `shellcheck examples/handoff/*.sh`. Expected: pass, no new warnings.
- [ ] **Step 5:** Commit: `feat(examples): the hand-off recipes run the agent they are given`.

### Task 7: The cmux row script

**Files:**
- Modify: `examples/handoff/cmux-agents.sh`
- Modify: `tests/recipes.rs`

**How the tests work.** Stubs on `PATH`: `cmux` prints a fixed `tree --all --json` with the terminals the test names; `ps` answers `-t <tty> -o pid=` and `-p <pid> -o args=` (and `-o comm=`) from a table file the test writes; `lsof` prints `n<dir>` for a pid from the same table. Each terminal's directory is a scratch git repository on a branch such as `feat/eng-42-x`. `jq` and `git` are the real ones.

- [ ] **Step 1: Write the failing tests** (each asserts the JSON's agents by `issue` and `agent`):
  - `a_native_agent_is_found`: args `claude Work on ENG-1` marks ENG-1 with agent `claude`.
  - `an_agent_run_by_node_is_found`: args `node /opt/lib/node_modules/x/bin/gemini -i Work on ENG-2` marks ENG-2 with agent `gemini`.
  - `a_prompt_that_names_an_agent_marks_nothing`: a terminal running `vim notes.md codex pi claude` marks nothing; and a `claude "try codex"` row is reported as `claude`, not `codex`.
  - `two_different_agents_are_both_found`: one terminal runs `claude`, another `pi`: both rows, each with its own agent.
  - `a_custom_agent_is_found`: `LINEAR_TUI_AGENT_COMMANDS` ending in `mytool`, args `mytool --chat x`.
  - `without_the_list_it_looks_for_one_agent_as_before`: variable unset, `LINEAR_TUI_AGENT=pi`: only the `pi` terminal.
  - `a_full_path_is_matched_by_its_base_name`: args `/usr/local/bin/codex x`.
- [ ] **Step 2:** Run `cargo test --test recipes agents` and see them fail.
- [ ] **Step 3:** Change the script. The names to look for are the words of `LINEAR_TUI_AGENT_COMMANDS`, else the one word `${LINEAR_TUI_AGENT:-claude}`. For each pid on the terminal, read `ps -p <pid> -o args=`, take the base name of the first word and of the second, and compare each **exactly** with each name; the first hit is that terminal's agent, reported in the JSON's `agent`. Say in the header that a path with a space in it is not matched, and that a wrapper such as `env claude` is not.
- [ ] **Step 4:** Run `cargo test --test recipes`. Expected: pass.
- [ ] **Step 5:** Commit: `fix(examples): mark rows for every agent, by its command alone`.

### Task 8: Docs

**Files:**
- Modify: `docs/configuration.md`, `examples/handoff/README.md`, `AGENTS.md` only where it lists settings or recipe variables

- [ ] **Step 1:** `docs/configuration.md`: the five keys in the settings tables; a section "Which coding agent a hand-off starts" with: the unset rule and the "once set, it wins" rule; a table of the nine agents (name, value, the command run with `"prompt"` shown, profile variable, whether it stops to ask for trust in a new directory, taken from the spec's research and marked "not checked by hand" for Codex, OpenCode and Qwen Code); the custom command and its plain-words rule with a three-line wrapper script example; the profile folder with a two-repository example using placeholder names (`~/.claude-acme`, `~/.claude-globex`); the agents that are not built in and why (Aider, Amp, Crush, Cursor CLI); the sentence that linear-tui never adds a flag that skips an agent's prompts.
- [ ] **Step 2:** `examples/handoff/README.md`: the four variables; "take the new recipes before choosing Gemini CLI, OpenCode, GitHub Copilot CLI, Goose, Qwen Code or a custom command", and that an older `cmux.sh` carries only Claude Code's profile; replace the advice to export `LINEAR_TUI_AGENT` with the setting, keeping the variable as what applies when the setting is unset.
- [ ] **Step 3:** Check: `grep -n "—" docs/configuration.md examples/handoff/README.md` prints nothing; every setting name in the docs exists in `DEFINITIONS`; `cargo test` still passes (some tests read the docs).
- [ ] **Step 4:** Commit: `docs(agent): choosing the hand-off's coding agent and its profile`.

---

## For the person, not for an implementing agent

No agent runs these. They need real accounts.

1. In a Claude Code repository with `harness = "claude"` and `harness_profile` set to a client folder: hand one issue off and confirm the agent is signed in to that client.
2. The same with `harness = "pi"`.
3. Before a release names them as checked: one hand-off each for Codex and OpenCode (does the prompt submit, does the profile variable take), then the other five.
