# Issue Hand-off Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One action on an issue, `g h` in the TUI or `linear-tui issue handoff <ID>`, runs a user-configured command that starts a coding agent on it, then marks the issue picked up.

**Architecture:** Two use cases in `src/core/usecase/agent.rs` (`hand_off` asks for the launch, `handed_off` applies what follows a successful one). The launch is an `agent::Request::Launch` that `dispatch` carries out through a new `src/infra/handoff.rs`, which writes the prompt file and runs the command with `sh -c`. linear-tui knows nothing about terminals, worktrees, or Claude Code; an example script does that for cmux.

**Tech Stack:** Rust (edition and toolchain per `mise.toml`), tokio (`process`, `time`), ratatui, the existing `Store`/`Request`/`Message` flow, POSIX sh for the recipe.

**Spec:** `docs/superpowers/specs/2026-11-30-issue-handoff-design.md`. Read it first; this plan argues from it.

## Global Constraints

- Read `AGENTS.md` and `docs/development.md` ("The use case layer") before Task 1. `tests/usecase_spec.rs` and `tests/architecture.rs` must pass at the end of every task.
- A use case's doc comment is its specification: bold name first, rules in plain sentences, one test per rule with a `///` sentence above it and a sentence for a name.
- `src/core/` performs no I/O and reads no screen state.
- Issue data reaches the command only through environment variables, never spliced into the command text.
- No new dependency that pulls in `openssl-sys`. Prefer no new dependency at all.
- Nothing personal in the repository: no home paths, no profile names, no `new-lane.sh`.
- Gate for every task: `mise run verify` (fmt, clippy `-D warnings`, test, build). Commit with the repository's `conventional-commit` skill, never a hand-written `git commit`.
- Do this work in a lane `feat/issue-handoff` branched from `docs/issue-handoff-design` (`LANE_BASE=docs/issue-handoff-design ~/.claude-uprys/scripts/new-lane.sh new feat issue-handoff`), not in the primary checkout.
- Timeout for the command: 30 seconds. Prompt files older than 24 hours are deleted when a new one is written.

## Review Focus

1. An issue title containing quotes, `$(…)`, backticks, or a newline: the command text that runs is byte-for-byte the configured one, and `LINEAR_TUI_TITLE` holds the title unchanged. (Task 1, Step 8.)
2. A command that exits non-zero and prints nothing to stderr: the error still says what happened (`exited with status 3`), not an empty string. (Task 1, Step 8.)
3. An issue Linear gave no branch name or URL for: the variables are set and empty, the launch still happens. (Task 1, Step 8.)
4. A note written about the issue while the command is still running: it survives a successful hand-off, because only the notes that went into the prompt are cleared. (Task 1, Step 4.)
5. `g h` pressed a second time on the same issue before the first command has answered: refused with a message, no second launch. (Task 2, Step 1.)

---

### Task 1: Hand an issue off from the command line

The whole path without the TUI key: setting, use cases, launcher, dispatch, `issue handoff`, end-to-end scenarios. It lands as one commit because `tests/usecase_spec.rs` and clippy's dead-code lint reject any smaller slice.

**Files:**
- Modify: `src/config.rs` (`AgentConfig`, `WorkspaceConfig`, `KNOWN_KEYS`, `WORKSPACE_KEYS`, new `Config::handoff_command`)
- Modify: `src/core/entity/agent.rs` (new `Launch`), `src/core/entity/note.rs` (new `Notes::about`, `Notes::remove_first_about`)
- Modify: `src/core/usecase/agent.rs`, `src/core/usecase/mod.rs` (two `Refusal`s), `src/core/message.rs` (`Message::HandedOff`, failure wording)
- Create: `src/infra/handoff.rs`; Modify: `src/infra/mod.rs`, `src/infra/dispatch.rs`
- Modify: `src/interface/cli/mod.rs` (`Host`, `USAGE`), `src/interface/cli/issue.rs`, `src/commands.rs`
- Modify: `src/interface/tui/app/messages.rs` (the arm the new `Message` forces, and the failure wording)
- Modify: `tests/e2e/cli.rs`
- Possibly modify: `Cargo.toml` (tokio features)

**Interfaces:**
- Produces, for Task 2:
  - `Config::handoff_command(&self, workspace: &Path, cwd: &Path) -> Option<&str>`
  - `entity::Launch { command: String, issue_id: IssueId, identifier: String, title: String, url: String, branch: String, prompt: String, notes: usize }` (`Debug, Clone, PartialEq`)
  - `usecase::agent::Request::Launch(Launch)`
  - `usecase::agent::hand_off(store: &Store, agents: &[AgentLink], notes: &Notes, issue_id: &IssueId, command: Option<&str>) -> Result<Request, Refusal>`
  - `usecase::agent::handed_off(store: &mut Store, notes: &mut Notes, launch: &Launch) -> Vec<usecase::Request>`
  - `Message::HandedOff(Box<Launch>)`
  - `Refusal::NoHandoffCommand`, `Refusal::AgentAlreadyOn(String)`

- [ ] **Step 1: Write the failing configuration tests** in `src/config.rs`'s test module.

```rust
/// A `handoff` under `[agent]` is the command for every directory.
#[test]
fn the_agent_handoff_command_applies_everywhere() {
    let config = Config::parse("[agent]\nhandoff = \"run-agent\"\n").unwrap();
    assert_eq!(config.handoff_command(Path::new("/r"), Path::new("/r")), Some("run-agent"));
    assert!(config.warnings.is_empty());
}

/// A workspace's own `handoff` wins over the one under `[agent]`.
#[test]
fn a_workspaces_handoff_command_wins() {
    let config = Config::parse(
        "[agent]\nhandoff = \"a\"\n[workspaces.\"/r\"]\nhandoff = \"b\"\n",
    ).unwrap();
    assert_eq!(config.handoff_command(Path::new("/r"), Path::new("/r")), Some("b"));
    assert_eq!(config.handoff_command(Path::new("/x"), Path::new("/x")), Some("a"));
    assert!(config.warnings.is_empty());
}

/// With neither set there is no command, and an empty one counts as none.
#[test]
fn no_handoff_command_unless_one_is_set() {
    assert_eq!(Config::default().handoff_command(Path::new("/r"), Path::new("/r")), None);
    let blank = Config::parse("[agent]\nhandoff = \"  \"\n").unwrap();
    assert_eq!(blank.handoff_command(Path::new("/r"), Path::new("/r")), None);
}
```

- [ ] **Step 2: Run them.** `cargo test --bin linear-tui config::` Expected: FAIL to compile, `handoff_command` not found.

- [ ] **Step 3: Implement the setting.** Add `#[serde(default)] pub handoff: Option<String>` to `AgentConfig` and to `WorkspaceConfig`; add `"handoff"` to the `agent` row of `KNOWN_KEYS` and to `WORKSPACE_KEYS`; add `Config::handoff_command`, which reuses `Config::workspace` for the lookup and treats a blank string as unset. Run the tests again. Expected: PASS, and `known_keys_cover_every_field` still passes.

- [ ] **Step 4: Write the failing use case tests** in `src/core/usecase/agent.rs`. Add `Launch` to `src/core/entity/agent.rs` and re-export it first so the tests compile against real types. Build a helper `store_with_eng_42()` (doc comment: "ENG-42, unassigned and in Todo, in a team whose states are Triage, Todo, In Progress, In Review, and Done; the user is known") from JSON, as `issue.rs`'s tests do. One test per rule, these names and assertions:

| Test name | Asserts |
| --- | --- |
| `handing_off_asks_for_the_configured_command` | `hand_off(.., Some("run"))` is `Ok(Request::Launch(l))` with `l.command == "run"`, `l.identifier == "ENG-42"`, `l.title`, `l.url`, `l.branch` from the issue |
| `handing_off_without_a_command_says_which_setting_to_add` | `command: None` gives `Err(Refusal::NoHandoffCommand)` |
| `handing_off_an_issue_an_agent_works_on_points_to_that_agent` | with an `AgentLink` whose `issue` is `"eng-42"`, `Err(Refusal::AgentAlreadyOn("ENG-42".into()))` |
| `handing_off_waits_until_the_user_is_known` | `store.viewer_id = None` gives `Err(Refusal::ViewerNotLoaded)` |
| `the_prompt_names_the_issue_and_carries_its_notes` | `l.prompt` equals the exact text below; `l.notes == 1`; a note about ENG-7 and a view note are not in it |
| `the_prompt_of_an_issue_without_notes_has_no_notes_section` | exact text below without the notes block; `l.notes == 0` |
| `an_issue_without_a_branch_or_url_still_hands_off` | `branch_name: None`, `url: None` give `l.branch == ""`, `l.url == ""`, and the prompt has no URL line |
| `handing_off_changes_nothing_by_itself` | after `hand_off`, the issue in the store and the notes are unchanged |
| `a_handed_off_issue_is_assigned_to_me_and_started` | `handed_off` returns `SetAssignee { assignee_id: Some(me) }` then `SetStatus { state_id: <In Progress> }`; the store's issue shows both |
| `the_first_started_state_is_the_one_it_moves_to` | with In Review at a lower `position` than In Progress, it moves to In Review |
| `an_issue_assigned_to_someone_else_stays_theirs` | no `SetAssignee` in the result; assignee unchanged |
| `an_issue_already_under_way_keeps_its_state` | for state types Started, Completed, Cancelled: no `SetStatus` |
| `an_issue_whose_teams_states_are_unknown_keeps_its_state` | no `team_contexts` entry: no `SetStatus`, `SetAssignee` still sent |
| `only_the_notes_that_went_along_are_cleared` | notes `[ENG-42 a, ENG-7 b, view c, ENG-42 d]`, `launch.notes == 1`: afterwards `[ENG-7 b, view c, ENG-42 d]` |

Exact prompt, with notes (two notes shown; a multi-line note indents continuation lines by two spaces, as `notes::prompt` does):

```text
Work on ENG-42: Checkout fails on empty cart
https://linear.app/acme/issue/ENG-42

My notes:

- reproduce with an expired coupon first
- check the webhook too

(`linear-tui issue show ENG-42` has the description and the comments. `linear-tui context` shows this view with the row under my cursor; `linear-tui issue show|comment|status <ID>` and `linear-tui issue create --team <key> --title <text>` act on Linear.)
```

Without notes, the `My notes:` block and its blank lines are absent: line 1, the URL line, a blank line, then the parenthesis. The second sentence onward is `notes::HINT`; reuse the constant.

- [ ] **Step 5: Run them.** `cargo test --bin linear-tui usecase::agent` Expected: FAIL to compile.

- [ ] **Step 6: Implement the core.**
  - `Notes::about(&self, identifier: &str) -> impl Iterator<Item = &Note>` (identifier compared ignoring ASCII case) and `Notes::remove_first_about(&mut self, identifier: &str, count: usize)`.
  - `Refusal::NoHandoffCommand` with `#[error("No hand-off command is set: add `handoff` under `[agent]` in config.toml")]` and `Refusal::AgentAlreadyOn(String)` with `#[error("An agent is already working on {0}: `g w` goes to it")]`.
  - `agent::Request::Launch(Launch)`, `hand_off`, `handed_off` with the signatures in **Interfaces**. Order of refusals in `hand_off`: no command, viewer unknown, agent already on it. `handed_off` calls `issue::assign_to_me` and `issue::set_status` so the store is patched the usual way, and picks the team's `StateType::Started` state with the lowest `position`. The issue counts as not yet started when its state type is `Triage`, `Backlog`, or `Unstarted`.
  - Doc comments: `hand_off` opens `/// **Hand an issue off to a coding agent** (`g h`, or `linear-tui issue handoff`).` and `handed_off` opens `/// **A hand-off started.**`; each states its rules from the spec, including that the rules are judged against the issue as linear-tui holds it. Add both to the module's `//!` summary.
  - `Message::HandedOff(Box<Launch>)`; in `message::failure`, `agent::Request::Launch(_)` reads `"Failed to hand off"` (split the existing `Agent` arm). Add a test beside the existing herdr one.
  - In `src/interface/tui/app/messages.rs`: `Message::HandedOff(launch)` calls `usecase::agent::handed_off(&mut self.store, &mut self.notes, &launch)`, queues the requests it returns the way other use case requests are queued, and sets the status `format!("{} handed off", launch.identifier)`. In `request_failed`, a failed `Request::Agent(agent::Request::Launch(l))` sets the error `format!("Could not hand off {}: {error}\n\nLinear was not changed.", l.identifier)`; the herdr wording stays for `Focus`. One state test for each in `src/interface/tui/app/agents.rs`.

  Run Step 5's command. Expected: PASS.

- [ ] **Step 7: Write the failing launcher tests** in a new `src/infra/handoff.rs` (`#[cfg(all(test, unix))]`, `#[tokio::test]`). Each uses a `tempfile`-style directory under `std::env::temp_dir()` as both state directory and workspace, as `editor.rs`'s tests do; a command that writes `env` to a file in it.

| Test name | Asserts |
| --- | --- |
| `the_command_gets_the_issue_in_its_environment` | the six `LINEAR_TUI_*` variables hold the `Launch`'s values and the workspace path; the prompt file exists, holds `launch.prompt`, and is mode `0600` |
| `a_title_never_reaches_the_command_line` | title `` a"; touch pwned; $(touch pwned2) `x` \n second line ``: no `pwned*` file appears, `LINEAR_TUI_TITLE` equals the title exactly |
| `a_failing_command_reports_its_first_line_of_stderr` | `echo "no pane" >&2; echo more >&2; exit 3` gives an error whose text is `no pane` |
| `a_silent_failure_reports_its_exit_status` | `exit 3` gives an error containing `exited with status 3` |
| `a_command_that_hangs_is_stopped` | `sleep 60` with a 200 ms limit returns within 2 s with an error containing `did not answer within` and `Linear was not changed` |
| `old_prompt_files_are_cleared_away` | a file in `handoff/` with an mtime 25 hours old is gone after a launch; one 1 hour old remains |

- [ ] **Step 8: Run, then implement.** `cargo test --bin linear-tui infra::handoff` fails to compile. Then implement:

```rust
/// How long the command gets to open its pane.
pub const LIMIT: Duration = Duration::from_secs(30);

/// Run the hand-off command for `launch`. Returns once it has exited.
pub async fn launch(launch: &Launch) -> Result<()>;

/// The same, with the directories and limit named, for tests.
async fn launch_in(launch: &Launch, state_dir: &Path, workspace: &Path, limit: Duration) -> Result<()>;
```

`launch` uses `snapshot::state_dir()` and `snapshot::workspace_of(&std::env::current_dir()?)`. Prompt file: `<state_dir>/handoff/<identifier>-<unix millis>.md`, written with `private_file::write`. Run `sh -c <command>` with `tokio::process::Command`, `current_dir(workspace)`, stdin null, stdout and stderr captured, `kill_on_drop(true)`, under `tokio::time::timeout`. On timeout the error reads `the command did not answer within 30 seconds; it was stopped, and Linear was not changed. Check for a pane before trying again.` Confirm `Cargo.toml` enables tokio's `process` and `time` features; add them if absent. On non-Unix targets `launch` is `bail!("hand-off needs a Unix shell")`. Add `pub mod handoff;` to `src/infra/mod.rs`, and in `dispatch.rs`:

```rust
Request::Agent(agent::Request::Launch(launch)) => {
    crate::infra::handoff::launch(launch).await?;
    Ok(Message::HandedOff(Box::new(launch.clone())))
}
```

Run the launcher tests. Expected: PASS.

- [ ] **Step 9: Write the failing command tests** in `src/interface/cli/issue.rs`'s test module, against `FakeLinear` (extend it to answer `agent::Request::Launch` with `Message::HandedOff`, or with `Failed` when a test sets a flag).

| Test name | Asserts |
| --- | --- |
| `handoff_launches_then_assigns_and_starts_the_issue` | requests sent, in order: `Launch` (command `"run"`), `SetAssignee`, `SetStatus`; output `WEB-7: handed off (assigned to me, Todo → In Progress)` |
| `handoff_carries_a_note_given_on_the_command_line` | with `--note "start with the coupon"`, the `Launch`'s prompt contains `- start with the coupon` |
| `handoff_without_a_command_fails_and_sends_nothing` | error text is `Refusal::NoHandoffCommand`'s; nothing sent |
| `handoff_that_fails_to_launch_changes_nothing` | the error names the failure; no `SetAssignee` or `SetStatus` sent |
| `handoff_refuses_an_issue_an_agent_works_on` | with an agent on `WEB-7`, `Refusal::AgentAlreadyOn`; nothing sent |

- [ ] **Step 10: Run, then implement.** Failing first, then:
  - `Host` gains `fn handoff_command(&self, cwd: &Path) -> Option<String>` and `fn agents(&self) -> Vec<AgentLink>`. In `src/commands.rs`, `Infra` answers the first from `Config::handoff_command` with `workspace_of(cwd)`, and the second by reading `herdr::agents_file()` through `herdr::parse_agents` only when `herdr::available()`, empty otherwise (a missing or unreadable file is an empty list).
  - `async fn handoff(linear: &impl Linear, args: &[String], command: Option<String>, agents: Vec<AgentLink>) -> Result<String>`, routed from `"handoff"` in `issue::run`, usage string `linear-tui issue handoff <ID> [--note <text>]`. A `--note` of `-` reads stdin, as `issue comment` does. It fetches the issue, the viewer (`viewer`), and the team context, builds a `Store` holding them, calls `hand_off`, runs the request, and on `Message::HandedOff` runs each request `handed_off` returns. JSON output: `{ "issue", "assigned": bool, "from", "to" }`, `to` equal to `from` when the state was kept.
  - Doc comment ends `/// Covers: agent::hand_off, agent::handed_off`. Add the `issue handoff` line to `USAGE` and to the usage string in `issue::run`.

  Run `cargo test --bin linear-tui cli::issue`. Expected: PASS.

- [ ] **Step 11: Add the end-to-end scenarios** to `tests/e2e/cli.rs`, `#[ignore]`d like their neighbours, each with a `/// Covers: agent::hand_off, agent::handed_off` line. Pick an unassigned, unstarted issue from `tests/e2e/linear.rs`'s seed (add one to the seed if none is free of other scenarios).
  - `handing_an_issue_off_runs_the_command_and_picks_it_up`: `Session::start` with `[agent]\nhandoff = 'env | grep ^LINEAR_TUI_ > <dir>/env; cat "$LINEAR_TUI_PROMPT_FILE" > <dir>/prompt'`; `cli(&["issue", "handoff", id])` succeeds; `<dir>/env` names the issue; `<dir>/prompt` starts `Work on <id>: `; Linear shows the issue assigned to the account's user in a started state.
  - `a_hand_off_that_fails_leaves_the_issue_alone`: `handoff = 'echo "no pane" >&2; exit 3'`; the command fails with `no pane`; Linear shows the issue unassigned in its original state.

  These prove themselves only on Linux, where the harness's `XDG_CONFIG_HOME` is honoured. Locally, check they compile: `cargo test --test e2e --no-run`.

- [ ] **Step 12: Gate.** `mise run verify`. Expected: all four steps pass, `usecase_spec` and `architecture` included.

- [ ] **Step 13: Commit** with the `conventional-commit` skill: `feat(agent): hand an issue off from the command line`.

---

### Task 2: The key in the TUI

**Files:**
- Modify: `src/interface/tui/app/mod.rs` (`App::handoff`, `App::handing_off`), `src/interface/tui/app/agents.rs` (`App::hand_off` and tests), `src/interface/tui/app/messages.rs` (clear the pending mark)
- Modify: `src/interface/tui/keys.rs`, `src/main.rs`, `src/runtime.rs`

**Interfaces:**
- Consumes: everything in Task 1's **Produces**.
- Produces: `App::handoff: Option<String>` (the command for this workspace), `App::handing_off: Option<IssueId>`, `App::hand_off(&mut self)`.

- [ ] **Step 1: Write the failing state tests** in `src/interface/tui/app/agents.rs`, using its `app()` helper with `app.handoff = Some("run".into())` and a known viewer.

| Test name | Asserts |
| --- | --- |
| `g_h_hands_the_focused_issue_off` | pressing `g` `h` queues one `Request::Agent(agent::Request::Launch(_))` for ENG-42 and sets the status `Handing ENG-42 off…` |
| `g_h_works_in_the_issue_detail_too` | the same with ENG-42 open |
| `g_h_without_a_command_says_how_to_set_one` | `app.handoff = None`: nothing queued; the status shows `Refusal::NoHandoffCommand`'s text |
| `a_second_g_h_waits_for_the_first` | pressing it twice queues one launch; the status reads `A hand-off of ENG-42 is under way` |
| `a_finished_hand_off_can_be_followed_by_another` | after `Message::HandedOff` (and, separately, after a failed launch) `handing_off` is `None` |
| `hand_off_is_offered_outside_herdr` | with `app.herdr = false` the binding answers and the palette lists `Hand off to agent` |

- [ ] **Step 2: Run them.** `cargo test --bin linear-tui app::agents` Expected: FAIL to compile.

- [ ] **Step 3: Implement.**
  - `App::hand_off`: the focused issue, as `jump_to_agent` finds it; refuse while `handing_off` is set; if the issue's team context is not loaded, queue its load the way `open_status_change` does so the states are there when the command answers; call `usecase::agent::hand_off`; on `Ok` set `handing_off` and the status, on `Err` show the refusal as other actions do.
  - Clear `handing_off` on `Message::HandedOff` and on a failed `Launch`.
  - `keys.rs`, beside `g w`:

    ```rust
    bind(&[plain('h')], &[GoTo], App::hand_off)
        .help(Section::Agent, "g h", "Hand the issue off to a coding agent")
        .hint(0, "h", "hand off")
        .command("Hand off to agent", &["claude", "delegate", "start", "work"])
        .on(ISSUE_SCREENS),
    ```

    Before settling on `g h`, check Linear's shortcut list for `G then H`. If Linear binds it, pick the nearest free `g` chord (in use: `a b e m v p c w`) and use it everywhere this plan says `g h`.
  - `src/main.rs`: next to `app.herdr = …`, set `app.handoff` from `config.handoff_command(&workspace, &cwd)`.
  - `src/runtime.rs`, `external()`: `Request::Agent(agent::Request::Launch(l))` gives `(format!("would hand {} off with `{}`", l.identifier, l.command), "Hand-off held: nobody is at the desktop")`. A headless instance therefore runs nothing and changes nothing in Linear. Extend `a_browser_or_herdr_hand_off_is_external` or add a test beside it. If a held request leaves `handing_off` set, clear it where the held status is applied, and test that.

  Run Step 2's command. Expected: PASS.

- [ ] **Step 4: Add an end-to-end scenario** to `tests/e2e/agents.rs`: `g_h_in_a_headless_instance_is_held`, with a `handoff` command configured: `press("g h")` on a seeded issue shows the held status, `held()` contains `would hand <id> off`, and Linear shows the issue unchanged. `/// Covers: agent::hand_off`. Check it compiles: `cargo test --test e2e --no-run`.

- [ ] **Step 5: Gate and commit.** `mise run verify`, then the `conventional-commit` skill: `feat(tui): hand the focused issue off with g h`.

---

### Task 3: The cmux recipe

**Files:**
- Create: `examples/handoff/cmux.sh` (executable), `examples/handoff/README.md`
- Modify: `docs/development.md` (the `shellcheck` line), and the CI workflow that runs `shellcheck`, if one does (grep `.github/workflows/` for `shellcheck`)

**Interfaces:**
- Consumes: the six `LINEAR_TUI_*` variables; `CLAUDE_CONFIG_DIR` and `LINEAR_TUI_AGENT` (default `claude`) from the environment.

- [ ] **Step 1: Write `examples/handoff/cmux.sh`.** `#!/bin/sh`, `set -eu`. Behaviour, in order:
  1. Fail with a one-line stderr message when `cmux` or the agent command is not on `PATH`, or when `LINEAR_TUI_BRANCH` is empty.
  2. Worktree path: `$(dirname "$LINEAR_TUI_WORKSPACE")/$(basename "$LINEAR_TUI_WORKSPACE")-worktrees/<issue, lower case>`. Fail with `already handed off: <path>` when it exists.
  3. `git -C "$LINEAR_TUI_WORKSPACE" worktree add -b "$LINEAR_TUI_BRANCH" "$path"`.
  4. Copy the prompt file to `${TMPDIR:-/tmp}` with `mktemp`, mode 600, so it outlives linear-tui's own cleanup. Do not put it in the worktree, which must stay clean.
  5. `cmux new-workspace --name "$LINEAR_TUI_ISSUE" --cwd "$path" --command "<cmd>"`, where `<cmd>` sets `CLAUDE_CONFIG_DIR` when it was set for the script, runs the agent with the prompt file's text as its first argument, and removes the copy afterwards. Every interpolated value is single-quote escaped for the inner shell; write a small `quote()` function for it and use it for all of them.

  The header comment states what it does, the variables it reads, and how to point `handoff` at it, including the per-workspace `CLAUDE_CONFIG_DIR=… path/to/cmux.sh` form.

- [ ] **Step 2: Lint it.** `shellcheck -x examples/handoff/cmux.sh` Expected: no output. Add `examples/handoff/*.sh` to the `shellcheck` command in `docs/development.md` and in CI if CI runs one.

- [ ] **Step 3: Try it for real, without Linear.** In a scratch git repository with one commit:

```sh
printf 'say hello and stop' > /tmp/p.md
LINEAR_TUI_ISSUE=ENG-1 LINEAR_TUI_TITLE="a \"quoted\" title" LINEAR_TUI_URL= \
LINEAR_TUI_BRANCH=me/eng-1-try LINEAR_TUI_PROMPT_FILE=/tmp/p.md \
LINEAR_TUI_WORKSPACE="$PWD" LINEAR_TUI_AGENT=cat examples/handoff/cmux.sh
```

Expected: exit 0, a cmux workspace named `ENG-1` in the new worktree. Run it again. Expected: exit non-zero, stderr `already handed off: …`. Remove the worktree and branch afterwards.

- [ ] **Step 4: Write `examples/handoff/README.md`:** what a hand-off command receives (the variable table from the spec), what it must do (return once the pane is open, exit non-zero when nothing was started, refuse an issue it already started), and the cmux script as the worked example.

- [ ] **Step 5: Gate and commit.** `mise run verify`, then `feat(examples): add a cmux hand-off recipe`.

---

### Task 4: Documentation, the agent plugin, and the live check

**Files:**
- Modify: `docs/agents.md`, `docs/cli.md`, `docs/configuration.md`, `docs/keybindings.md`, `AGENTS.md` (project structure: `infra/handoff.rs`, `examples/`)
- Modify: `agent-plugin/skills/linear-tui/SKILL.md`, `agent-plugin/hooks/session-start.sh` if it lists commands, and `version` in both `plugin.json` files

- [ ] **Step 1: Write the docs.**
  - `docs/agents.md`: a new section before "In herdr", titled "You hand an issue to an agent": the key, what happens to the issue, the setting, a pointer to `examples/handoff/`. Renumber the sections after it.
  - `docs/cli.md`: `## linear-tui issue handoff <ID> [--note <text>] [--json]` after `issue status`, with the output line and JSON shape from Task 1 Step 10, and the failure behaviour.
  - `docs/configuration.md`: the `handoff` row under `[agent]` and under `[workspaces."<path>"]`, the variable table, the 30 second limit, and where prompt files live.
  - `docs/keybindings.md`: the row in "Notes for your agent", and `g` `h` added to the "Differences from Linear" row for agent keys.
  - The skill text: one line, `linear-tui issue handoff <ID>` starts another agent on an issue; only do it when asked.
- [ ] **Step 2: Validate the plugin.** `claude plugin validate . && claude plugin validate agent-plugin` Expected: both valid. `shellcheck -x -P SCRIPTDIR agent-plugin/hooks/*.sh` if a hook changed.
- [ ] **Step 3: Work the real binary,** as `docs/development.md` ("Checking a change by using it") describes. The config directory cannot be moved on macOS, so: back up the real `config.toml`, add `handoff = 'env | grep ^LINEAR_TUI_ > /tmp/handoff-env'` under `[agent]`, and use one throwaway issue you create for this. Run `./target/debug/linear-tui issue handoff <ID> --note "check"` and confirm the output line, `/tmp/handoff-env`, and the issue's assignee and state with `issue show`. Then start `--headless` with a scratch `LINEAR_TUI_STATE_DIR`, `tui open <ID>`, `tui press "g h"`, and confirm the held status. Restore `config.toml` and cancel the throwaway issue. Record what you ran and saw in the pull request body.
- [ ] **Step 4: Gate and commit.** `mise run verify`, then `docs: document handing an issue off to an agent`.
- [ ] **Step 5: Open the pull request** from `feat/issue-handoff`, body covering what it adds, the live check from Step 3, and that the end-to-end scenarios need the `e2e` label to run in CI. Add that label.
