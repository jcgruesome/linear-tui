# Agent Host and Commands Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `linear-tui agent start|list|stop` run, list, and stop a coding agent that lives in its own background host process and outlives linear-tui.

**Architecture:** One host process per issue owns a PTY and a libghostty-vt terminal, and serves a Unix socket under `<state>/agents/`. Clients ask for state, stop it, or attach (snapshot, then the output stream). The core gains three use cases and stays free of I/O; everything that hosts or attaches sits in `src/infra/agent_host/` behind the `agent-terminal` cargo feature.

**Tech Stack:** Rust (feature build: 1.96+), `ghostty-vt =0.9.0`, `portable-pty 0.9`, `rustix 1` (setsid, uid, signals), tokio (current-thread runtime in the host), `proptest` (dev).

**Spec:** `docs/superpowers/specs/2026-11-30-embedded-agent-terminal-design.md`. Read "Build", "The host", "The protocol", "State of an agent", "Use cases", "Commands", and "Testing" before any task.

**This is plan 1 of 4.** The spec is built as four pull requests, each with its own plan, issue, and lane:

1. **This plan:** the feature and its CI, the host, the protocol, the three commands, the recipe.
2. The pane: rows and the watcher, `g w`, layout, focus, keys, painting, cursor, latency, the control channel's refusals.
3. Scrollback, paste, the wheel, `Ctrl+S` into the pane.
4. Release binaries with the feature, and the user docs (README, `docs/agents.md`, troubleshooting).

Out of this plan, by that split: anything under `src/interface/tui/`, the `jump` and `notes::send` changes, `[agent] leave_key`, the release workflow.

## Global Constraints

- Feature name: `agent-terminal`, off by default. Gate: `#[cfg(all(unix, feature = "agent-terminal"))]`, written out in full each time.
- Dependencies under `[target.'cfg(unix)'.dependencies]`, all `optional = true`: `ghostty-vt = { version = "=0.9.0", default-features = false }`, `portable-pty = "0.9"`, `rustix = { version = "1", features = ["process"] }`.
- The default build keeps `rust-version = "1.88"` and must pass `cargo check --locked --all-targets` on 1.88. Code that needs newer Rust (`File::try_lock`) lives only behind the gate.
- Without the feature, every agent command fails with exactly: `this build has no embedded terminal (install a release binary, or build with `--features agent-terminal`)`.
- No `unsafe` of our own. No fallbacks: a failure is an error with its reason.
- `src/core/` names neither `ghostty_vt`, `portable_pty`, nor `rustix`.
- No em dashes in anything written: code comments, docs, commit messages.
- Every use case: its name in bold opening its doc comment, one test per rule, each test with a `///` sentence and a name that reads as the rule (`tests/usecase_spec.rs` checks this).
- Commit with the `conventional-commit` skill, never a hand-written `git commit`. Each commit message ends with the `Claude-Session:` line the session gives.
- After each task: `mise run verify` and `mise run verify:agent-terminal` (Task 1 adds it) both pass.
- Values fixed by the spec: PTY starts `100` by `30`; linger after exit `10 minutes`; kill `5 seconds` after hang-up; `Working` window `3 seconds`; resize quiet `1 second`; socket path limit `104` bytes on macOS including the terminator (`108` on Linux); directory mode `0700`, socket mode `0600`.
- Agent environment: the caller's, plus `TERM=xterm-256color`, `COLORTERM=truecolor`, `LINEAR_TUI_ISSUE=<identifier>`; minus `TMUX`, `TMUX_PANE`, `TERM_PROGRAM`, `TERM_PROGRAM_VERSION`.

## Review Focus

1. **The agent prints faster than a client reads.** The agent must never stall; the slow client is dropped. (Task 6, `a_client_that_stops_reading_is_dropped_and_the_agent_runs_on`.)
2. **A host is killed without cleaning up (`kill -9`, power loss).** Its socket and lock file remain; the next `agent list` must not show it and the next `agent start` must succeed. (Task 7, `a_dead_hosts_socket_is_cleared_and_a_new_start_succeeds`.)
3. **An issue identifier given in lower case or as a path (`eng-42`, `../x`).** It names a file, so anything that is not an identifier is refused before a path is built, and case is folded to upper. (Task 2, `an_identifier_is_folded_to_upper_case`; Task 4, `a_name_that_is_not_an_identifier_is_refused`.)
4. **A frame that lies about its length, or a peer that sends garbage.** The host drops that client and runs on; a client reports an error. Neither allocates what the length claims. (Task 3, `a_frame_longer_than_the_limit_is_refused_before_it_is_read`.)
5. **The agent's command exits at once (`false`, a typo that the shell runs).** The start succeeded, so `agent list` shows it as `done` for the linger, and a second start replaces it. (Task 7, `an_agent_that_exits_at_once_is_listed_as_done_and_replaced`.)

---

## File Structure

| File | Responsibility |
|---|---|
| `Cargo.toml`, `mise.toml`, `.github/workflows/ci.yml` | the feature, its dependencies, its verify task, its CI job |
| `tests/architecture.rs` | the core may not name the three new crates |
| `src/core/entity/agent.rs` | `AgentSource`, `Hosted`, `HostStart`; `AgentLink.source` |
| `src/core/entity/issue.rs` | `is_identifier` moves here from the CLI |
| `src/core/usecase/agent.rs` | `start`, `stop`, `list`; `agent_for` and `hand_off` change |
| `src/core/usecase/mod.rs`, `src/core/message.rs` | new refusals, messages, failure words |
| `src/infra/agent_host/mod.rs` | always compiled: `list`, `start`, `stop`, `serve_from_args`, and their no-feature answers |
| `src/infra/agent_host/protocol.rs` | frames: types, encode, decode |
| `src/infra/agent_host/files.rs` | the directory, socket and lock paths, the lock, stale sockets |
| `src/infra/agent_host/state.rs` | `StateTracker`: blocked, working, idle, done from events and time |
| `src/infra/agent_host/host.rs` | the host loop: PTY, emulator, clients, exit, stop |
| `src/infra/agent_host/client.rs` | `ask`, `stop`, `attach` |
| `src/infra/agent_host/spawn.rs` | starting a detached host and waiting until it is ready |
| `src/infra/dispatch.rs` | carries out `StartHost` and `StopHost` |
| `src/interface/cli/agent.rs` | `agent start`, `agent list`, `agent stop`, hidden `agent host` |
| `src/interface/cli/mod.rs`, `src/commands.rs` | routing, usage, `Host::hosted`, hosted agents among `Host::agents` |
| `tests/agent_host.rs` | the built binary end to end: start, list, stop, survive the starter |
| `tests/e2e/main.rs`, `docs/cli.md`, `AGENTS.md`, `docs/development.md` | exemptions and the contract |
| `examples/handoff/host.sh` | the recipe |

The gated files (`protocol`, `files`, `state`, `host`, `client`, `spawn`) are declared in `mod.rs` under the gate. Tests for gated code sit in each file's `#[cfg(test)] mod tests`.

---

### Task 1: The feature, its verify task, and its CI job

**Files:**
- Modify: `Cargo.toml`, `mise.toml`, `.github/workflows/ci.yml`, `tests/architecture.rs:32`, `AGENTS.md`
- Create: `src/infra/agent_host/mod.rs`
- Modify: `src/infra/mod.rs`

**Interfaces:**
- Produces: the feature `agent-terminal`; `crate::infra::agent_host::NO_TERMINAL: &str`; `crate::infra::agent_host::EMULATOR: &str = "0.9.0+ghostty-vt.1.0.1"` (gated); the mise task `verify:agent-terminal`.

- [ ] **Step 1: Write the failing tests**

In `tests/architecture.rs`, extend the checker's own test:

```rust
assert!(uses_crate("use ghostty_vt::Terminal;", "ghostty_vt"));
assert!(OUTER_CRATES.contains(&"ghostty_vt"));
assert!(OUTER_CRATES.contains(&"portable_pty"));
assert!(OUTER_CRATES.contains(&"rustix"));
```

In `src/infra/agent_host/mod.rs`:

```rust
/// A build without the feature says how to get one with it.
#[test]
fn a_build_without_the_feature_says_how_to_get_one() {
    assert_eq!(
        NO_TERMINAL,
        "this build has no embedded terminal (install a release binary, \
         or build with `--features agent-terminal`)"
    );
}

/// The emulator links, and its version is the one pinned.
#[cfg(all(unix, feature = "agent-terminal"))]
#[test]
fn the_pinned_emulator_links() {
    let term = ghostty_vt::Terminal::new(ghostty_vt::terminal::Options {
        cols: 100, rows: 30, max_scrollback: SCROLLBACK,
    }).unwrap();
    drop(term);
    assert_eq!(EMULATOR, "0.9.0+ghostty-vt.1.0.1");
}
```

- [ ] **Step 2: Run them, expect failure**

Run: `cargo test --test architecture` and `cargo test agent_host`
Expected: FAIL (`OUTER_CRATES` lacks the names; `agent_host` does not exist).

- [ ] **Step 3: Add the feature and the module**

`Cargo.toml`: `[features] agent-terminal = ["dep:ghostty-vt", "dep:portable-pty", "dep:rustix"]`, the three dependencies as in Global Constraints, each with a comment saying why it is optional (the default build needs only the toolchain), and `proptest = "1"` under `[dev-dependencies]`. `OUTER_CRATES` gains `"ghostty_vt"`, `"portable_pty"`, `"rustix"`. `mod.rs` declares `NO_TERMINAL`, gated `EMULATOR`, and gated `pub const SCROLLBACK: usize = 10_000_000` (bytes; `Options::max_scrollback` is a byte limit, see `terminal.rs:121` of the crate). `src/infra/mod.rs` gains `pub mod agent_host;` and a line in its list.

- [ ] **Step 4: Add the verify task and the CI job**

`mise.toml`: a task `verify:agent-terminal` that runs `cargo clippy --all-targets --features agent-terminal -- -D warnings`, `cargo test --features agent-terminal`, `cargo build --features agent-terminal`.

`ci.yml`: a job `agent-terminal` with `matrix.os: [ubuntu-latest, macos-latest]`, toolchain `stable` with `clippy`, the Linux leg installing Zig `0.17.1` (pin the action by commit, as every action here is), running `cargo clippy --locked --all-targets --features agent-terminal -- -D warnings` and `cargo test --locked --features agent-terminal`. Then a build per release target that carries the feature: on macOS `x86_64-apple-darwin` and `aarch64-apple-darwin`, on Linux `x86_64-unknown-linux-gnu` (`rustup target add`, `cargo build --locked --features agent-terminal --target <t>`). A comment says this job is the guard for the release, which publishes before it builds.

- [ ] **Step 5: Note the feature in AGENTS.md**

Beside "Nothing outside the toolchain is required": the default build still needs nothing else; `--features agent-terminal` needs Rust 1.96, and the network on the first build (macOS) or Zig 0.17 (Linux). Add `mise run verify:agent-terminal` to the commands.

- [ ] **Step 6: Run both verifies**

Run: `mise run verify && mise run verify:agent-terminal`
Expected: both pass. Then `cargo +1.88 check --locked --all-targets` passes (install the toolchain if absent).

- [ ] **Step 7: Commit** as `build(agent): add the agent-terminal feature and its CI job`.

---

### Task 2: Entities and use cases

**Files:**
- Modify: `src/core/entity/agent.rs`, `src/core/entity/issue.rs`, `src/core/entity/mod.rs`, `src/interface/cli/issue.rs:854` (now calls the core's `is_identifier`), `src/core/usecase/agent.rs`, `src/core/usecase/mod.rs`, `src/core/message.rs`, `src/infra/agents.rs` and `src/infra/herdr.rs` (set `source` where links are built, if they build any by hand)

**Interfaces:**
- Produces, in `core::entity`:

```rust
pub fn is_identifier(text: &str) -> bool;   // moved, unchanged

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentSource { #[default] Herdr, Command, Host }

// AgentLink gains:  #[serde(default)] pub source: AgentSource

/// An agent in a host process of linear-tui's own.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hosted {
    pub identifier: String,            // ENG-42, upper case
    pub organization: Option<String>,  // the organisation's id
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub status: AgentStatus,
    pub title: String,
    /// Whether this linear-tui can show it: same protocol and emulator.
    pub showable: bool,
}
impl Hosted { pub fn link(&self) -> AgentLink; }  // pane = identifier, agent = file name of command[0], source = Host

#[derive(Debug, Clone, PartialEq)]
pub struct HostStart {
    pub identifier: String,
    pub cwd: PathBuf,
    pub command: Vec<String>,
    pub organization: Option<String>,
}
```

- Produces, in `core::usecase::agent`:

```rust
pub enum Request { /* existing */, StartHost(HostStart), StopHost { identifier: String } }

pub fn start(hosted: &[Hosted], identifier: &str, cwd: &Path, cwd_exists: bool,
             command: &[String], organization: Option<&str>) -> Result<Request, Refusal>;
pub fn stop(hosted: &[Hosted], identifier: &str) -> Result<Request, Refusal>;
pub fn list(hosted: &[Hosted]) -> Vec<&Hosted>;   // by identifier, ascending
```

- Produces: `Refusal::NotAnIdentifier(String)` "`{0}` is not an issue identifier (expected something like ENG-123)"; `Refusal::NoSuchDirectory(String)` "No such directory: {0}"; `Refusal::NoCommand` "An agent needs a command to run"; `Refusal::NoHostedAgentOn(String)` "No hosted agent is working on {0}". `AgentAlreadyOn` is reused for a running one. `Message::HostStarted(Box<HostStart>)`, `Message::HostStopped(String)`; failure words "Failed to start the agent", "Failed to stop the agent". `AgentStatus` gains `Serialize` (lower case, as it deserialises).

- [ ] **Step 1: Write the failing tests** in `usecase/agent.rs` (a helper `hosted(identifier, status) -> Hosted`):

```rust
/// A start is asked of the host with the identifier in upper case.
fn an_identifier_is_folded_to_upper_case()
    // start(&[], "eng-42", cwd, true, &cmd, Some("org")) ==
    // Ok(Request::StartHost(HostStart { identifier: "ENG-42".into(), .. }))
/// A name that does not read as an issue identifier is refused.
fn a_start_needs_an_issue_identifier()        // "../x" -> Err(NotAnIdentifier("../x"))
/// The directory the agent starts in must exist.
fn a_start_needs_a_directory_that_exists()    // cwd_exists false -> Err(NoSuchDirectory(..))
/// An agent needs a command.
fn a_start_needs_a_command()                  // &[] -> Err(NoCommand)
/// One agent per issue: a second start is refused and names `g w`.
fn a_second_agent_on_an_issue_is_refused()    // Working -> Err(AgentAlreadyOn("ENG-42"))
/// An agent that has exited is replaced by a new start.
fn an_exited_agent_is_replaced()              // Done -> Ok(StartHost)
/// Stopping asks the host of that issue, whatever case names it.
fn stopping_asks_that_issues_host()           // stop(&[h], "eng-42") == Ok(StopHost{ "ENG-42" })
/// With no hosted agent on the issue, the user is told so.
fn stopping_an_issue_nobody_hosts_says_so()   // Err(NoHostedAgentOn("ENG-7"))
/// Hosted agents list in order of their identifiers.
fn hosted_agents_list_by_identifier()
/// A running hosted agent is the one shown, before any other on the issue.
fn a_running_hosted_agent_shows_before_any_other()
    // herdr agent Blocked + hosted Working on ENG-42 -> agent_for(..).source == Host
/// A hosted agent that has exited does not stop a hand-off.
fn an_exited_hosted_agent_does_not_stop_a_hand_off()
```

Each is a full test with the assertion its comment line gives. Keep `the_agent_waiting_for_you_is_shown_before_the_one_at_work` passing.

- [ ] **Step 2: Run** `cargo test --lib usecase::agent` and expect the new tests to fail to compile.

- [ ] **Step 3: Implement** the entities, then the use cases with their doc comments. Each doc comment opens with its bold name (**Start a hosted agent.**, **Stop a hosted agent.**, **List hosted agents.**) and states every rule above in prose. `agent_for`'s comment gains the hosted rule; `hand_off`'s gains the exited rule (skip links with `source == Host && status == Done` when checking for an agent already on the issue). Update the module's `//!` summary to link the three, and the `agent` row of the table in `usecase/mod.rs`.

- [ ] **Step 4: Run** `cargo test` and expect `usecase_spec` to fail only on "no subcommand covers" and "no end to end scenario" for `agent::start`, `agent::stop`, `agent::list`. Task 8 closes those; until then add them to both exemption lists with the words "covered by `agent …` (next commit)" so each commit passes, and Task 8 removes the command-line one.

- [ ] **Step 5: Run** `mise run verify && mise run verify:agent-terminal`. Expected: pass.

- [ ] **Step 6: Commit** as `feat(agent): rules for starting, stopping and listing hosted agents`.

---

### Task 3: The protocol's frames

**Files:**
- Create: `src/infra/agent_host/protocol.rs` (gated)

**Interfaces:**
- Produces:

```rust
pub const PROTOCOL: u32 = 1;
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "purpose", rename_all = "snake_case")]
pub enum Purpose {
    Ask,
    Attach { cols: u16, rows: u16, fg: Option<Rgb>, bg: Option<Rgb> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientHello { pub protocol: u32, pub emulator: String, #[serde(flatten)] pub purpose: Purpose }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostHello {
    pub protocol: u32, pub emulator: String, pub organization: Option<String>,
    pub status: AgentStatus, pub title: String, pub command: Vec<String>,
    pub cwd: PathBuf, pub cols: u16, pub rows: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    // Frozen across versions (tags 1 to 4, JSON bodies, unknown fields ignored):
    ClientHello(ClientHello), HostHello(HostHello), Stop, State(AgentStatus),
    // Client to host:
    Input(Vec<u8>), Resize { cols: u16, rows: u16 },
    // Host to client:
    Snapshot(Vec<u8>), Output(Vec<u8>), Size { cols: u16, rows: u16 },
    Title(String), Exited, Refused(String),
}

impl Frame { pub fn encode(&self) -> Vec<u8>; }
/// One frame off the front of `buf`, and how many bytes it took; `None` when more bytes are needed.
pub fn decode(buf: &[u8]) -> Result<Option<(Frame, usize)>>;
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Frame>;
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, frame: &Frame) -> Result<()>;
```

Wire form: a 4-byte big-endian length (of tag plus body), a 1-byte tag, the body. Tags: `1` ClientHello, `2` HostHello, `3` Stop, `4` State, `16` Input, `17` Resize, `32` Snapshot, `33` Output, `34` Size, `35` Title, `36` Exited, `37` Refused. Bodies: JSON for 1, 2, 4, 17, 34; raw bytes for 16, 32, 33; UTF-8 for 35, 37; empty for 3, 36. A comment on the enum says tags 1 to 4 never change shape.

- [ ] **Step 1: Write the failing tests**

```rust
/// Every frame reads back as it was written.
fn every_frame_round_trips()          // each variant: decode(&f.encode()) == Some((f, len))
/// A frame that has not all arrived yet is waited for.
fn a_partial_frame_asks_for_more()    // every prefix of an encoding -> Ok(None)
/// A frame longer than the limit is refused before it is read.
fn a_frame_longer_than_the_limit_is_refused_before_it_is_read()
    // 4 bytes claiming MAX_FRAME + 1 and nothing else -> Err, not Ok(None)
/// An unknown tag is an error.
fn an_unknown_tag_is_refused()
/// A hello from a newer version, with fields this one does not know, still reads.
fn a_hello_with_unknown_fields_still_reads()
    // HostHello JSON plus `"later": 1` under tag 2 decodes
/// The frozen frames keep their tags.
fn the_frozen_frames_keep_their_tags()
    // encode()[4] == 1, 2, 3, 4 for ClientHello, HostHello, Stop, State
```

- [ ] **Step 2: Run** `cargo test --features agent-terminal protocol`; expect compile failure.
- [ ] **Step 3: Implement.** `read_frame` reads the length, refuses above `MAX_FRAME`, then reads exactly that many bytes.
- [ ] **Step 4: Run** the tests; expect PASS. Run both verifies.
- [ ] **Step 5: Commit** as `feat(agent): frames of the agent host protocol`.

---

### Task 4: Paths, the lock, and stale sockets

**Files:**
- Create: `src/infra/agent_host/files.rs` (gated)

**Interfaces:**
- Produces:

```rust
pub struct Agents { dir: PathBuf }           // <state>/agents
impl Agents {
    /// Creates the directory `0700` when absent.
    pub fn open(state_dir: &Path) -> Result<Self>;
    /// Refuses a name that is not an issue identifier, and a path over the socket limit.
    pub fn socket(&self, identifier: &str) -> Result<PathBuf>;   // <dir>/<ID>.sock
    pub fn lock(&self, identifier: &str) -> Result<PathBuf>;     // <dir>/<ID>.lock
    /// Take the issue's lock, or `None` when a host holds it.
    pub fn claim(&self, identifier: &str) -> Result<Option<Claim>>;
    /// The identifiers that have a socket file.
    pub fn sockets(&self) -> Result<Vec<String>>;
    /// Remove a socket and lock nobody holds. `false` when a host holds the lock.
    pub fn clear_if_dead(&self, identifier: &str) -> Result<bool>;
}
/// The held lock. Dropping it removes the socket and the lock file.
pub struct Claim { /* the locked File, both paths */ }
pub const SOCKET_PATH_MAX: usize;   // 104 on macOS, 108 on Linux, terminator included
```

`claim` uses `std::fs::File::try_lock` (an exclusive advisory lock, released when the file closes, so a killed host frees it).

- [ ] **Step 1: Write the failing tests** (a `scratch(name)` helper under `/tmp/lt-<pid>-<name>`, short so sockets fit):

```rust
/// The agents directory is private to the user.
fn the_agents_directory_is_private()              // mode & 0o777 == 0o700
/// A name that is not an identifier is refused.
fn a_name_that_is_not_an_identifier_is_refused()  // socket("../x") is Err; no file made
/// A path too long for a socket is refused, with words that say so.
fn a_path_too_long_for_a_socket_is_refused()
    // state dir of 100 chars -> Err containing "too long for a Unix socket"
/// One host per issue: the lock is held by one claim at a time.
fn a_second_claim_on_an_issue_is_refused()        // claim twice -> Some, then None
/// Dropping a claim frees the issue and removes its files.
fn dropping_a_claim_frees_the_issue()
/// A socket whose lock nobody holds is cleared.
fn a_socket_nobody_holds_is_cleared()             // touch ENG-1.sock -> clear_if_dead == true, file gone
/// A socket whose lock a host holds is never cleared.
fn a_socket_a_host_holds_is_never_cleared()       // while claimed -> false, file stays
```

- [ ] **Step 2: Run**; expect compile failure. **Step 3: Implement.** **Step 4: Run** tests and both verifies; expect PASS.
- [ ] **Step 5: Commit** as `feat(agent): one host per issue, by a lock`.

---

### Task 5: The state of an agent

**Files:**
- Create: `src/infra/agent_host/state.rs` (gated)

**Interfaces:**
- Produces:

```rust
pub struct StateTracker { /* instants */ }
impl StateTracker {
    pub fn new(now: Instant) -> Self;
    pub fn output(&mut self, now: Instant);        // the agent printed
    pub fn asked_for_user(&mut self);              // bell, OSC 9, OSC 777
    pub fn input(&mut self);                       // the user typed
    pub fn resized(&mut self, now: Instant);
    pub fn exited(&mut self);
    pub fn status(&self, now: Instant) -> AgentStatus;
    /// When `status` next changes by time alone, if it will.
    pub fn next_change(&self, now: Instant) -> Option<Instant>;
}
pub const WORKING_FOR: Duration = Duration::from_secs(3);
pub const QUIET_AFTER_RESIZE: Duration = Duration::from_secs(1);
```

- [ ] **Step 1: Write the failing tests**

```rust
/// An agent that printed in the last three seconds is working.
fn output_in_the_last_three_seconds_is_working()   // output at t; t+2.9s Working; t+3.1s Idle
/// An agent that rang the bell is waiting for you, whatever it prints.
fn a_bell_blocks_until_the_users_next_input()      // asked; output later -> still Blocked; input -> not Blocked
/// Output in the second after a resize is a repaint, not work.
fn output_right_after_a_resize_does_not_count()    // resized t; output t+0.5s -> Idle; output t+1.1s -> Working
/// An agent that exited is done, whatever came before.
fn an_exited_agent_is_done()                       // asked, exited -> Done
/// A quiet agent is idle.
fn a_quiet_agent_is_idle()
/// The tracker says when a working agent falls idle.
fn it_says_when_working_ends()                     // next_change == Some(t + 3s)
```

- [ ] **Step 2 to 4:** fail, implement, pass, both verifies.
- [ ] **Step 5: Commit** as `feat(agent): read an agent's state from its bells and quiet`.

---

### Task 6: The host loop and the client

**Files:**
- Create: `src/infra/agent_host/host.rs`, `src/infra/agent_host/client.rs` (gated)

**Interfaces:**
- Consumes: Tasks 3, 4, 5.
- Produces:

```rust
// host.rs
pub struct HostConfig {
    pub state_dir: PathBuf,
    pub start: HostStart,
    pub linger: Duration,        // 10 minutes
    pub kill_after: Duration,    // 5 seconds
    pub client_queue: usize,     // frames a client may fall behind: 1024
}
impl HostConfig { pub fn new(state_dir: PathBuf, start: HostStart) -> Self; }  // the spec's values

/// Claim the issue, start the command on a PTY, bind the socket, call
/// `ready(Ok(()))`, then serve until stopped or the linger ends. A claim
/// or a command that fails calls `ready(Err(reason))` and returns the error.
pub fn serve(config: HostConfig, ready: impl FnOnce(Result<(), String>)) -> Result<()>;

// client.rs
pub async fn ask(socket: &Path, limit: Duration) -> Result<HostHello>;
pub async fn stop(socket: &Path, limit: Duration) -> Result<()>;   // sends Stop, waits for the socket to close
pub struct Attached { pub hello: HostHello, pub snapshot: Vec<u8>, /* the stream */ }
impl Attached {
    pub async fn next(&mut self) -> Result<Frame>;         // Output, Size, State, Title, Exited
    pub async fn send(&mut self, frame: &Frame) -> Result<()>;  // Input, Resize, Stop
}
pub async fn attach(socket: &Path, cols: u16, rows: u16, fg: Option<Rgb>, bg: Option<Rgb>) -> Result<Attached>;
```

**How the host is built** (the terminal is `!Send`, so one thread owns it):

- `serve` builds a tokio current-thread runtime and runs one loop on it. A plain thread reads the PTY in 64 KiB chunks into a tokio channel; another waits for the child and sends its exit.
- Terminal: `Terminal::new(Options { cols: 100, rows: 30, max_scrollback: SCROLLBACK })`, then `set_continuation_max_bytes(64)`, `set_default_fg_color(Some(RgbColor { r: 220, g: 220, b: 220 }))`, `set_default_bg_color(Some(RgbColor { r: 16, g: 16, b: 20 }))`, and `resize(100, 30, 0, 0)` so size queries are answered from the start.
- The command starts through `portable_pty::native_pty_system().openpty(..)` and `CommandBuilder`, in `start.cwd`, with the environment of Global Constraints.
- On each PTY chunk: `vt_write` it, drain `events()` (`PtyWrite` bytes go back to the PTY; `Bell` and `DesktopNotification` call `asked_for_user`; `TitleChanged` sends `Title`), tell the tracker, then queue `Output(chunk)` to every attached client with `try_send`. A client whose queue is full is dropped: its socket is closed.
- The listener binds `<ID>.sock`, sets it `0600`, and for each connection checks `peer_cred()?.uid() == rustix::process::getuid().as_raw()`, dropping any other user's. It reads the `ClientHello` and answers `HostHello`. For `Ask` it closes after the hello (or after carrying out a `Stop` that follows). For `Attach` with another `protocol` or `emulator` it sends `Refused("ENG-42's agent runs on, but was started by another version of linear-tui: stop it and start it again to show it here")` and closes. Otherwise it resizes PTY and terminal to the attacher's size, tells the other clients `Size`, applies the colours when given, and queues `Snapshot(snapshot::encode(&term)?)` before any later `Output`: snapshot and registration happen in one turn of the loop, with no `await` between them, so no chunk falls in the gap.
- `Input` writes to the PTY and calls `tracker.input()`. `Resize` resizes and tells everyone `Size`.
- A status that changes (by event, or at `next_change`) is sent as `State` to attached clients.
- Exit of the child: tracker `exited`, `Exited` to clients, then the loop serves on for `linger` and returns.
- `Stop`: `rustix::process::kill_process_group(pid, Signal::HUP)` on the child's process id (portable-pty makes it a session leader, so the id names its group), wait up to `kill_after` for the exit, then `Signal::KILL`; then return. Returning drops the `Claim`, which removes socket and lock.

- [ ] **Step 1: Write the failing tests** in `host.rs`. A helper runs `serve` on a thread with a scratch state dir and a `sh -c` stub, waits for `ready`, and returns the socket path; `screen(term) -> String` reads the grid's text through `RenderState` (as the spike's `screen_text` did). Tests use `#[tokio::test(flavor = "current_thread")]` for the client side, and short `linger` and `kill_after`.

```rust
/// A start is ready once the command runs, and says what it runs.
fn a_host_says_what_it_runs()
    // stub `cat`; ask() -> hello.command == ["sh","-c","cat"], cols 100, rows 30, status != Done
/// A command that cannot start fails the start, with the reason.
fn a_command_that_cannot_start_fails_the_start()
    // command ["/no/such/agent"] -> ready(Err(reason)) and serve returns Err; no socket left
/// A second host on the same issue is refused.
fn a_second_host_on_an_issue_is_refused()
/// An attacher gets what the agent already printed.
fn an_attacher_sees_what_was_printed_before_it_came()
    // stub `printf 'hello\n'; cat`; attach; decode snapshot; screen contains "hello"
/// Input reaches the agent, and its answer reaches the attacher.
fn input_reaches_the_agent()
    // stub `cat`; send Input(b"ping\n"); feed Outputs to the decoded terminal until screen contains "ping" twice
/// The agent sees the attacher's size.
fn the_agent_takes_the_attachers_size()
    // stub `sleep 0.3; stty size; cat`; attach 80x24 -> screen contains "24 80"
/// A second attacher sees the same output, and the first is told the new size.
fn a_second_attacher_sees_the_same_output()
/// The agent's environment names the issue and hides the outer terminal.
fn the_agent_is_told_its_issue_and_not_the_outer_terminal()
    // TMUX set in the test; stub `echo "$LINEAR_TUI_ISSUE|$TERM|$COLORTERM|${TMUX:-none}"; cat`
    // -> "ENG-42|xterm-256color|truecolor|none"
/// A client that stops reading is dropped, and the agent runs on.
fn a_client_that_stops_reading_is_dropped_and_the_agent_runs_on()
    // client_queue 4; stub `yes`; attach and never read; a later ask() answers within 2 s,
    // and the first client's stream ends
/// Asking never resizes the agent.
fn asking_does_not_resize()
/// Another version can ask and stop, but not attach.
fn another_version_can_ask_and_stop_but_not_attach()
    // hand-written ClientHello with protocol 999: Ask -> HostHello; Attach -> Refused(..);
    // then Stop -> socket closes
/// Stopping ends the agent's children too.
fn stopping_ends_the_agents_children_too()
    // stub `sleep 300 & echo $! > pidfile; wait`; stop(); the pid in pidfile is gone within 2 s
/// An agent that ignores the hang-up is killed.
fn an_agent_that_ignores_the_hang_up_is_killed()
    // stub `trap '' HUP; sleep 300`; kill_after 200 ms; stop() returns within 2 s
/// After the agent exits, its last screen is kept for the linger, then the host goes.
fn the_last_screen_is_kept_for_the_linger()
    // stub `printf bye`; linger 500 ms; ask() -> status Done; attach -> screen contains "bye";
    // after 1 s the socket file is gone and serve has returned Ok
/// An agent that rings the bell is waiting for you.
fn a_bell_makes_the_agent_wait_for_you()
    // stub `printf '\a'; cat`; ask() -> status Blocked
/// A client that sends garbage is dropped, and the host runs on.
fn a_client_that_sends_garbage_is_dropped()
    // write b"\xff\xff\xff\xff" raw; then ask() still answers
```

And the invariant, with proptest, needing no PTY or socket:

```rust
/// Whatever the agent prints and wherever an attacher joins, even inside an
/// escape sequence or a character, the attacher's screen equals the host's.
proptest! {
    fn an_attacher_ends_with_the_hosts_screen(
        pieces in vec(piece(), 1..200),   // text, CJK and emoji, SGR, cursor moves, erase,
                                          // alt screen on and off, scroll regions, mode 2026, OSC title
        cuts in vec(1usize..64, 1..50),   // chunk sizes, cycled
        join in any::<prop::sample::Index>(),   // a byte offset into the whole stream
    ) {
        // host: Terminal with continuation tracking on. Feed bytes[..join], take
        // snapshot::encode, decode into a client, then feed both bytes[join..] in
        // the same chunks. Assert screen text, cursor position, and alt-screen
        // mode are equal.
    }
}
```

Keep the feeding and comparing in a helper `mirror(bytes, join, cuts) -> (host, client)` so plan 2 can reuse it.

- [ ] **Step 2: Run** `cargo test --features agent-terminal agent_host::host`; expect compile failure.
- [ ] **Step 3: Implement `client.rs`**, then `host.rs` as described. Read the binding's source for exact signatures before calling it (`~/.cargo/registry/src/*/ghostty-vt-0.9.0+ghostty-vt.1.0.1/src/{terminal,snapshot,render}.rs`); do not guess one.
- [ ] **Step 4: Run** the tests 5 times in a row (`for i in 1 2 3 4 5; do cargo test --features agent-terminal agent_host || break; done`); expect every run to PASS. A test that fails once in five is a bug in the host or the test: fix it, never retry it. Run both verifies.
- [ ] **Step 5: Commit** as `feat(agent): a host process that runs an agent on a terminal of its own`.

---

### Task 7: Starting a detached host, listing, stopping

**Files:**
- Create: `src/infra/agent_host/spawn.rs` (gated)
- Modify: `src/infra/agent_host/mod.rs`, `src/infra/dispatch.rs:77-90`
- Create: `tests/agent_host.rs`

**Interfaces:**
- Consumes: Tasks 4, 6.
- Produces, in `infra::agent_host` (always compiled; without the feature each returns `Err(anyhow!(NO_TERMINAL))`):

```rust
pub async fn list() -> Result<Vec<Hosted>>;
pub async fn start(start: &HostStart) -> Result<()>;
pub async fn stop(identifier: &str) -> Result<()>;
/// `linear-tui agent host …`: become the host. Never returns while it serves.
pub fn serve_from_args(args: &[String]) -> Result<()>;
```

- `start`: if a host already answers for the issue with status `Done`, stop it first and wait for its lock to free (5 s limit). Then run `std::env::current_exe()` with `agent host <ID> --cwd <dir> [--organization <id>] -- <command…>`, stdin and stderr null, stdout a pipe. Read one line from the pipe: `ready` means done; `error: <reason>` or a closed pipe is the failure, reported with the reason. The starter does not wait for the child after that.
- `serve_from_args`: parse, call `rustix::process::setsid()` (the host is not a group leader, so this succeeds and detaches it from the terminal), then `host::serve(HostConfig::new(state_dir()?, start), ready)`, where `ready` prints `ready` or `error: <reason>` to stdout once and nothing is printed after. (My call: stdout stays a closed pipe after the starter leaves; the host never writes to it again. The spec's "null stdio" holds for stdin and stderr.)
- `list`: for each of `Agents::sockets()`, `client::ask` with a 2 second limit. A socket that refuses the connection is `clear_if_dead`; when that returns `false` (a host is starting) it is skipped. A host that connects but does not answer in time is listed with `AgentStatus::Unknown`, never cleared. `showable` is `hello.protocol == PROTOCOL && hello.emulator == EMULATOR`.
- `stop`: `client::stop` with a limit of `kill_after` plus 5 seconds.
- `dispatch.rs`: `Request::Agent(agent::Request::StartHost(start))` calls `agent_host::start` and answers `Message::HostStarted`; `StopHost` answers `Message::HostStopped`.

- [ ] **Step 1: Write the failing tests** in `tests/agent_host.rs`, the whole file under `#![cfg(all(unix, feature = "agent-terminal"))]`. Each test runs `env!("CARGO_BIN_EXE_linear-tui")` with `LINEAR_TUI_STATE_DIR` (the name is `STATE_DIR_ENV` in `src/infra/disk/snapshot/files.rs`) pointing at a short scratch directory, and stops what it started on the way out, pass or fail (a guard that runs `agent stop` on drop).

```rust
/// A started agent outlives the command that started it.
fn a_started_agent_outlives_its_starter()
    // `agent start ENG-1 --cwd . -- sh -c 'cat'` exits 0; `agent list --json` then names ENG-1, not done
/// Starting twice on one issue is refused, and names `g w`.
fn starting_twice_on_one_issue_is_refused()   // exit != 0, stderr contains "already working on ENG-1"
/// Two starts at once: one wins.
fn of_two_starts_at_once_one_wins()           // spawn both, wait both: exactly one exit 0; list has one ENG-1
/// A command that cannot start fails the start and leaves nothing behind.
fn a_command_that_cannot_start_leaves_nothing_behind()
    // `-- /no/such/agent`: exit != 0, stderr has the reason, list is empty, no .sock or .lock
/// Stopping ends the agent and frees the issue.
fn stopping_frees_the_issue()                 // stop exit 0; list empty; a new start succeeds
/// A dead host's socket is cleared, and a new start succeeds.
fn a_dead_hosts_socket_is_cleared_and_a_new_start_succeeds()
    // start; find the host by `pgrep -f 'agent host ENG-1'`; kill -9 it; list is empty and the
    // socket file is gone; start succeeds. (Kill the orphaned stub too.)
/// An agent that exits at once is listed as done, and replaced by a new start.
fn an_agent_that_exits_at_once_is_listed_as_done_and_replaced()
    // `-- true`; list shows ENG-1 done; start again with `sh -c cat` succeeds; list shows it not done
/// The host is in a session of its own.
fn the_host_is_in_a_session_of_its_own()
    // `ps -o sid= -p <host pid>` equals the host's pid, and differs from this test's session
```

The commands they run arrive in Task 8; write them now, mark the file's tests `#[ignore = "needs the agent commands"]`, and Task 8 removes the marks. In `mod.rs`, a test that runs in the default build:

```rust
/// Without the feature, starting says how to get a build that has it.
#[cfg(not(all(unix, feature = "agent-terminal")))]
#[tokio::test]
async fn without_the_feature_a_start_says_so()   // start(..).unwrap_err().to_string() == NO_TERMINAL
```

- [ ] **Step 2: Run**, expect failure. **Step 3: Implement.** **Step 4: Run** both verifies; expect PASS.
- [ ] **Step 5: Commit** as `feat(agent): start a host detached, list hosts, stop one`.

---

### Task 8: The commands

**Files:**
- Create: `src/interface/cli/agent.rs`
- Modify: `src/interface/cli/mod.rs` (routing, `USAGE`, `Host`, the exemption list), `src/commands.rs`, `src/main.rs:66-77`, `tests/e2e/main.rs:21-31`, `tests/agent_host.rs` (remove the ignores), `docs/cli.md`, `docs/development.md` (if it lists the commands or layers; add `agent_host`), `AGENTS.md` (project structure: `infra/agent_host/`, `cli/agent.rs`)

**Interfaces:**
- Consumes: Task 2's use cases, Task 7's `infra::agent_host`.
- Produces, on `cli::Host`:

```rust
/// The agents in host processes of linear-tui's own.
async fn hosted(&self) -> Result<Vec<Hosted>>;
/// Whether `dir` is a directory.
fn is_dir(&self, dir: &Path) -> bool;
/// Carry out `StartHost` or `StopHost`.
async fn agent(&self, request: usecase::agent::Request) -> Result<Message>;
```

The agent commands must work signed out and offline, so they never call `host.linear()`: `Infra::agent` passes the request to `agent_host::start` or `stop`. (`dispatch.rs` carries the same two requests for the TUI, from Task 7.) `Infra::agents()` appends `hosted().map(Hosted::link)` for hosts of the acting organisation that are not `Done`, so `issue handoff` refuses a second agent on an issue. `agents` becomes `async` for that, and its one caller awaits it. A hosted list that cannot be read fails `issue handoff` with the reason (no fallback), except in a build without the feature, where there are none.

`main.rs`: the host builds its own runtime, so it must not start inside `main`'s. `main` becomes a plain `fn main() -> Result<()>` that, when the arguments begin `agent host`, calls `infra::agent_host::serve_from_args(&args[3..])` and returns; otherwise it builds the multi-thread runtime `#[tokio::main]` built and blocks on the present body, moved to `async fn run() -> Result<()>`. `cli/agent.rs` therefore has no `host` subcommand, and `agent host` typed by a person in a build without the feature fails with `NO_TERMINAL`.

- [ ] **Step 1: Write the failing tests** in `cli/agent.rs`, against a fake `Host` like the one `cli/issue.rs` tests use:

```rust
/// `agent start` asks for a host with the command after `--`.
fn start_asks_for_a_host_with_the_command_after_the_dashes()
    // ["start","eng-42","--cwd","/w","--","claude","--verbose"] ->
    // the fake saw StartHost { identifier: "ENG-42", cwd: "/w", command: ["claude","--verbose"], .. }
    // and the output is "ENG-42: agent started (claude --verbose)"
/// `agent start` without `--cwd` starts in the current directory.
fn start_defaults_to_the_current_directory()
/// `agent start` with no command says how it is used.
fn start_without_a_command_says_how_it_is_used()
    // Err == "Usage: linear-tui agent start <ISSUE> [--cwd <dir>] -- <command…>"
/// `agent list` is a table of issue, state, command, and directory.
fn list_is_a_table()
    // "| Issue | State | Command | Directory |" header, one row per agent, by identifier;
    // an agent this build cannot show has " (started by another version: stop and start it to show it)" after its state
/// `agent list` with nothing hosted says so.
fn list_with_nothing_says_so()                 // "No hosted agents."
/// `agent list --json` is an array of what a host says.
fn list_json_is_an_array()
    // [{"identifier","organization","command","cwd","status","title","showable"}]
/// `agent stop` says which agent it stopped.
fn stop_says_what_it_stopped()                 // "ENG-42: agent stopped"
/// `agent stop` on an issue nobody hosts fails and asks nothing.
fn stop_on_an_issue_nobody_hosts_fails()       // Err == "No hosted agent is working on ENG-7"
```

- [ ] **Step 2: Run** `cargo test --lib cli::agent`; expect compile failure.

- [ ] **Step 3: Implement** `run(args, host)` with `start`, `list`, and `stop`, and the `main.rs` change above (`agent host` is not in `USAGE`). Doc comments carry `/// Covers: agent::start`, `/// Covers: agent::list`, `/// Covers: agent::stop`. `--cwd` is made absolute against the current directory before the use case sees it. Add to `USAGE`, after `issue handoff`:

```
  linear-tui agent start <ISSUE> [--cwd <dir>] -- <command…>
                                 Run a coding agent that outlives linear-tui
  linear-tui agent list [--json] The agents running that way
  linear-tui agent stop <ISSUE>  Stop one
```

Remove the three temporary lines from "Not from the command line". In `tests/e2e/main.rs` replace the temporary line with: `` - `agent::start`, `agent::stop`, `agent::list`: no Linear involved; `tests/agent_host.rs` runs them ``. (The list's other lines use a dash; a colon reads the same to the checker.)

- [ ] **Step 4: Remove the ignores** in `tests/agent_host.rs`.

- [ ] **Step 5: Write `docs/cli.md`**: a section per command after `issue handoff`, in the file's style: what it does, its output (Markdown and `--json`), when it fails, and one line saying it needs a build with the feature, with the exact refusal. State that the agent keeps running after linear-tui and the terminal close, and that `agent stop` ends it and its children.

- [ ] **Step 6: Run** `mise run verify && mise run verify:agent-terminal`; expect PASS, with `usecase_spec` and `architecture` passing in both. Run `cargo test --features agent-terminal --test agent_host` 5 times in a row; expect every run to PASS and `pgrep -f 'agent host'` to print nothing afterwards.

- [ ] **Step 7: Commit** as `feat(agent): agent start, list and stop from the command line`.

---

### Task 9: The recipe

**Files:**
- Create: `examples/handoff/host.sh`
- Modify: `docs/agents.md` (one short section pointing at the recipe; the full docs are plan 4)

**Interfaces:**
- Consumes: `linear-tui agent start` (Task 8); the environment `examples/handoff/cmux.sh` documents (`LINEAR_TUI_ISSUE`, `LINEAR_TUI_BRANCH`, `LINEAR_TUI_PROMPT_FILE`, `LINEAR_TUI_WORKSPACE`, `LINEAR_TUI_AGENT`).

- [ ] **Step 1: Write the script** as `cmux.sh` is written (same header layout, `set -eu`, `LC_ALL=C`, the same worktree step and refusal), with its step 2 and 3 replaced by one: `linear-tui agent start "$LINEAR_TUI_ISSUE" --cwd "$path" -- "$agent" "$(cat "$prompt")"`. The header says the agent then runs in the background, that `linear-tui agent list` shows it and `linear-tui agent stop` ends it, and that it needs a linear-tui built with the feature.

- [ ] **Step 2: Check it**

Run: `sh -n examples/handoff/host.sh` and `shellcheck examples/handoff/host.sh` (if installed)
Expected: no output.

Then by hand, in a scratch git repository, with `LINEAR_TUI_AGENT=cat` and the four variables set: the script exits 0, the worktree exists, `linear-tui agent list` shows the issue. Stop it. Run it again: it refuses because the worktree exists, and starts nothing.

- [ ] **Step 3: Commit** as `docs(agent): a hand-off recipe that needs no terminal multiplexer`.

---

## After the last task

- Both verifies pass; `cargo +1.88 check --locked --all-targets` passes.
- `pgrep -f 'agent host'` prints nothing.
- Self-review for Risks, Gaps, Elevation, then open the pull request (`Part of UPR-168`), with the plan-2 work filed as its own issue.
