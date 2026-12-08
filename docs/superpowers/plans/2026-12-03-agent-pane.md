# Agent Pane Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Issue rows mark hosted agents in any terminal, and `g w` on such an issue opens the agent's terminal in a pane beside the board, where a person types to the agent; `g w` again closes it and the agent runs on.

**Architecture:** The screen of an agent crosses the layers as plain data. The core gains `PaneScreen`, `PaneKey`, `PaneCommand` and `PaneEvent`, and `jump` gains the pane's rules. In `src/infra/agent_host/` one thread per open pane attaches to the host, mirrors its terminal with libghostty-vt, and publishes screens through a latest-only slot. `src/interface/tui/` keeps the pane's state, paints a `PaneScreen` and turns key presses into `PaneKey`s. `src/runtime.rs`, which sees both sides, owns the engine handle and moves commands and events between them.

**Tech Stack:** Rust (feature build: 1.96+), `ghostty-vt =0.9.0` (`render`, `key`, `snapshot`), tokio (a current-thread runtime on the engine's thread), ratatui 0.30, crossterm 0.29.

**Spec:** `docs/superpowers/specs/2026-11-30-embedded-agent-terminal-design.md`. Read "State of an agent", "Use cases" ("See which agent", "Jump to the agent"), "The pane" (all but Paste and Wheel), "The control channel", "Rows", "Testing" and "Left to the builder" before any task.

**This is plan 2 of 4.** The spec is built as four pull requests, each with its own plan, issue, and lane:

1. The feature and its CI, the host, the protocol, the three commands, the recipe (merged, `docs/superpowers/plans/2026-12-01-agent-host.md`).
2. **This plan (UPR-173):** rows and the watcher, `g w`, layout, focus, keys, painting, cursor, latency, the control channel's refusals.
3. Scrollback, the wheel, `Ctrl+S` into the pane.
4. Release binaries with the feature, and the user docs (README, `docs/agents.md`, troubleshooting).

Out of this plan, by that split: scrollback, the wheel, `notes::send` into the pane, release CI, README and `docs/agents.md`. Until plan 3: `Shift+PageUp` and `Shift+PageDown` are kept by linear-tui while the pane has the keys and do nothing; the wheel over the pane does nothing; `Ctrl+S` with the board focused sends the notes where it sends them today.

Paste is in this plan (Task 10), moved from plan 3 after review (my call; the spec leaves the split to the builder). Without it a paste reaches the agent as key presses, so every line of a pasted block is submitted on its own. Pasting is the first thing a person does in an agent's terminal, and main must be safe to use between the two plans.

## Global Constraints

- Gate: `#[cfg(all(unix, feature = "agent-terminal"))]`, written out in full each time, on every new infra item. The core types and everything under `src/interface/` compile in both builds.
- Layers (`tests/architecture.rs`): `src/interface/tui` names neither `crate::infra` nor `tokio`; `src/infra` uses neither `ratatui` nor `crossterm`; `src/core` does no I/O and names none of `ghostty_vt`, `portable_pty`, `rustix`, `tokio`, `ratatui`, `crossterm`. Only `src/main.rs`, `src/runtime.rs` and `src/commands.rs` see both sides.
- Every ghostty-vt handle is `!Send`: a terminal, its render state and its key encoder live and die on the engine's thread. Only plain data crosses a thread.
- The default build keeps `rust-version = "1.88"` and must pass `cargo +1.88 check --locked --all-targets`.
- No `unsafe` of our own. Fail fast, no fallbacks: a failure is an error with its reason, shown to the user.
- No em dashes in anything written: code comments, docs, commit messages.
- Every new or changed use case: its name in bold opening its doc comment, its rules in prose, one test per rule, each test with a `///` sentence and a name that reads as the rule (`tests/usecase_spec.rs` checks this).
- The crate is a binary: tests run as `cargo test <filter>`, never `--lib`.
- Tests never read or write the real config directory or the real state directory, and never start the real TUI. Tests that need a host use the scratch helper and a `sh -c` stub on a real PTY.
- After each task: `mise run verify` and `mise run verify:agent-terminal` both pass, then `/verify`.
- Commit with the `conventional-commit` skill, the message given by HEREDOC, ending with the `Claude-Session:` line the session gives. Never a hand-written `git commit`.
- Read the binding's source before calling it (`~/.cargo/registry/src/*/ghostty-vt-0.9.0+ghostty-vt.1.0.1/src/{render,screen,style,key,terminal,snapshot}.rs`). Do not guess a signature. If the binding lacks something this plan names, stop and report.
- Values fixed by the spec: the pane covers the board under `120` columns of content area; a held frame is shown after `150 ms`; the loop polls every `5 ms` while a pane is open (`50 ms` otherwise); the watcher asks every `10 seconds`; the leave key is `Ctrl+\`, also read as `Ctrl+4`.
- Words fixed by this plan (use them exactly):
  - status bar, pane has the keys beside the board: `agent has the keys · Ctrl+\ back to linear-tui` (with the configured key's label)
  - control channel refusal: `A person does this at the keyboard: the control channel does not reach an agent's terminal`
  - `tui screen`, in the pane's place: `ENG-42: an agent's terminal, shown only to the person at the keyboard` (with the issue shown)
  - another version: `ENG-42's agent runs on, but was started by another version of linear-tui: stop it and start it again to show it here` (the host's own words, `src/infra/agent_host/host.rs:568`)

## Review Focus

1. **The host goes away while the pane is open** (`agent stop` from a shell, `kill -9`). The pane keeps its last screen, says why, the keys go back to the board, nothing panics, `g w` closes it. (Task 4, `a_host_that_goes_away_is_reported_lost_with_the_reason`; Task 7, `a_lost_pane_keeps_its_screen_and_gives_the_keys_back`.)
2. **The agent prints faster than the UI draws.** Screens never queue: one waits, the newest. The host never drops this client for it, and a control channel reply is not held up. (Task 4, `a_fast_agent_leaves_one_screen_waiting_not_a_queue`; Task 8, `a_busy_pane_does_not_hold_up_a_control_reply`.)
3. **The terminal shrinks under 120 columns, or too small to draw, while a pane is open.** The pane covers the board and the leave key then closes it; a frame too small to draw sends no resize. (Task 5, `under_120_columns_the_pane_takes_all_of_it`; Task 7, `shrinking_under_120_columns_covers_the_board_and_the_leave_key_then_closes`, `a_frame_too_small_to_draw_sends_no_resize`.)
4. **`g w` on a host started by another version.** Refused before anything attaches, with the design's words; the agent runs on. (Task 1, `a_hosted_agent_of_another_version_is_refused_and_runs_on`.)
5. **A key pressed in the instant the agent exits.** The keys go back to the board on exit, so what the person was typing to the agent would run as bindings. Key presses are swallowed for 750 ms after the exit. (Task 7, `keys_typed_right_after_the_exit_are_swallowed_not_run_as_bindings`; Task 4, `a_key_after_the_exit_is_dropped_and_the_pane_stays`.)

Also pinned, outside the five: a workspace switch with a pane open (Task 8), a wide character at the pane's right edge (Task 5).

## Decisions made here

Each is marked "(my call)" where it is used. In one place:

- The "content area" is what is right of the sidebar, from the breadcrumb row down to the row above the status bar, so the pane's title sits level with the breadcrumb as in the spec's picture.
- The pane has a top border (its title) and, beside the board, a left border. No right or bottom border: those cells go to the agent.
- An overlay (error, help, a picker, a text field) opened over the pane takes the keys until it closes.
- No automatic reattach after a lost connection. The engine reads on its own thread, so it does not fall behind while `$EDITOR` runs; a lost connection means the host went away.
- A failed swap leaves no pane: the old one is closed before the new attach is tried.
- The outer terminal's colours are not sent (`None`): linear-tui does not query them yet, so the host keeps its dark default for colour queries.
- The leave key has no row in `BINDINGS` (it is configurable, a row is static): the status bar names it whenever a pane is open, and `docs/keybindings.md` documents it.
- `[agent] leave_key` is spelled `ctrl+\`: `ctrl`, `alt`, `shift` joined by `+`, then one character or a named key. It must carry Ctrl or Alt, or be a function key.
- A screen larger than the pane's area shows its bottom rows and its left columns. The spec says "the part of the grid around the cursor, bottom left first"; this does not follow the cursor sideways (see Task 5 for when it can happen at all).
- `PaneEvent::Opened` carries the size the mirror was attached at, not the first screen: the screen comes through the latest-only slot like every other, and the title and state follow as their own events.
- A pane that fails to open says `ENG-42 could not be shown: {reason}` in the status line.
- While the pane covers the board, the board never has the keys: no binding runs on rows nobody can see (Task 7). The spec says this of the leave key and `g w` only.
- The 150 ms of a held frame run from the first batch held back, and a hold that begins again does not push them back (Task 4).
- The engine publishes a screen at most every 4 ms (Task 4).
- The 750 ms key guard is for the keyboard only: a key from the control channel is never swallowed (Task 7).
- `tui screen` hides the pane but not an overlay drawn over it (Task 9).
- Through the control channel `g w` on a hosted agent is refused, in a `--headless` instance too: the refusal comes before the hold. The hold stays as a second guard (Tasks 8 and 9).
- Steps marked "for the person" are never run by an implementing agent: they start the real TUI with the real config and state directory.
- A hosted list that cannot be read is told once in the status line and the rows are kept.

---

## File Structure

| File | Responsibility |
|---|---|
| `src/core/entity/pane.rs` (new) | `PaneScreen`, `PaneCell`, `PaneColor`, `PaneWide`, `PaneKey`, `PaneKeyCode`, `PaneCommand`, `PaneEvent` |
| `src/core/usecase/agent.rs` | `hosted_rows`; `jump` gains the pane's rules; `Request::OpenPane`, `ClosePane` |
| `src/core/usecase/mod.rs`, `src/core/message.rs` | refusals and failure words |
| `src/core/entity/settings.rs`, `src/core/usecase/settings.rs`, `src/config.rs`, `src/infra/settings.rs` | `Kind::KeyPress`, `agent.leave_key` |
| `src/infra/agent_host/support.rs` (new, tests only) | the stub-agent helpers, out of `host::tests` |
| `src/infra/agent_host/watch.rs` (new, gated) | `HostWatch` |
| `src/infra/agent_host/keys.rs` (new, gated) | `KeyEncoder`: a `PaneKey` to bytes |
| `src/infra/agent_host/pane.rs` (new, gated) | `Pane` (the engine and its handle), `Reader`, `Hold` |
| `src/interface/tui/pane_key.rs` (new) | a crossterm `KeyEvent` to a `PaneKey` |
| `src/interface/tui/app/pane.rs` (new) | `PaneView`, `PanePhase`, `Side`, `Hands`, and what the app does with a pane |
| `src/interface/tui/ui/layout.rs`, `ui/pane.rs` (new) | the split; painting a `PaneScreen` |
| `src/interface/tui/app/{mod,agents,frame,mouse,notes,outbox,messages}.rs`, `keys.rs`, `event.rs`, `ui/mod.rs` | wiring inside the interface |
| `src/runtime.rs`, `src/main.rs`, `src/commands.rs` | the engine handle, the watcher, the control channel |
| `src/interface/control/screen.rs` | `pane`, `agent_pane` in the report |
| `docs/keybindings.md`, `docs/configuration.md`, `docs/cli.md`, `docs/development.md`, `AGENTS.md` | what changed |

---

### Task 1: Pane entities, the hosted-rows rule, and `jump`

**Files:**
- Create: `src/core/entity/pane.rs`
- Modify: `src/core/entity/mod.rs:28`, `src/core/usecase/agent.rs`, `src/core/usecase/mod.rs:207-235`, `src/core/message.rs:172-176`, `src/infra/dispatch.rs:89-113`, `src/commands.rs:156-177`, `src/interface/tui/app/agents.rs:27-34`, `src/interface/cli/mod.rs:23-44`, `tests/e2e/main.rs:21-34`

**Interfaces:**
- Consumes: `Hosted`, `AgentLink`, `AgentSource`, `AgentStatus` (`src/core/entity/agent.rs:13-94`); `agent_for` (`src/core/usecase/agent.rs:47`); `jump(agents: &[AgentLink], identifier: &str, herdr: bool, show: Option<&str>) -> Result<Request, Refusal>` (`:65`, sole caller `src/interface/tui/app/agents.rs:32`); `running_links` (`src/commands.rs:171`).
- Produces, in `core::entity` (re-exported through `pub use pane::*;`):

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaneColor { #[default] Default, Indexed(u8), Rgb(u8, u8, u8) }

/// `Wide` holds the text and fills this column and the next. `Spacer` is the
/// column a wide cell fills to its left: it has no text and is never painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaneWide { #[default] Narrow, Wide, Spacer }

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneCell {
    pub text: String,               // empty for a blank cell
    pub fg: PaneColor, pub bg: PaneColor, pub wide: PaneWide,
    pub bold: bool, pub italic: bool, pub faint: bool,
    pub underline: bool, pub strikethrough: bool, pub inverse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneScreen {
    pub cols: u16, pub rows: u16,
    pub cells: Vec<PaneCell>,          // row-major, always cols * rows
    pub cursor: Option<(u16, u16)>,    // (x, y); None when hidden or out of the viewport
}
impl PaneScreen { pub fn cell(&self, x: u16, y: u16) -> Option<&PaneCell>; }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneKeyCode {
    Char(char),   // the character as the outer terminal reported it
    Enter, Tab, Backspace, Escape, Delete, Insert, Home, End, PageUp, PageDown,
    Up, Down, Left, Right, F(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneKey {
    pub code: PaneKeyCode,
    pub ctrl: bool, pub alt: bool, pub shift: bool,
    pub text: Option<String>,   // what the key typed, before Ctrl or Alt; None for a named key
}
pub const DEFAULT_LEAVE_KEY: &str = "ctrl+\\";
impl PaneKey {
    /// Read a leave key as config.toml spells it, or say why it is not one.
    pub fn leave_key(text: &str) -> Result<PaneKey, String>;
    pub fn spelling(&self) -> String;   // "ctrl+\", as config.toml holds it
    pub fn label(&self) -> String;      // "Ctrl+\", as the status bar shows it
    /// Whether `pressed` is this leave key.
    pub fn is_pressed_as(&self, pressed: &PaneKey) -> bool;
    /// `Shift+PageUp` or `Shift+PageDown`: kept by linear-tui for scrollback.
    pub fn scrolls(&self) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneCommand { Key(PaneKey), Resize { cols: u16, rows: u16 }, Close }

#[derive(Debug, Clone, PartialEq)]
pub enum PaneEvent {
    Opened { cols: u16, rows: u16 },   // the attach succeeded, at this size
    Screen(PaneScreen), Title(String), Status(AgentStatus), Exited,
    Lost(String),                      // an attach refused or failed, or a connection dropped: the reason
}
```

- Produces, in `core::usecase::agent`:

```rust
pub enum Request { /* existing */, OpenPane { identifier: String }, ClosePane }

/// The hosted agents of one organisation, as the rule splits them.
#[derive(Debug, Clone, PartialEq)]
pub struct HostedRows {
    pub links: Vec<AgentLink>,   // still running: they mark rows and count as working
    pub hosted: Vec<Hosted>,     // every one of the organisation, exited too: `g w` reaches them
}
pub fn hosted_rows(hosted: &[Hosted], organization: Option<&str>) -> HostedRows;

pub fn jump(agents: &[AgentLink], hosted: &[Hosted], shown: Option<&str>, panes: bool,
            identifier: &str, herdr: bool, show: Option<&str>) -> Result<Request, Refusal>;
```

- Produces: `Refusal::NotShowable(String)` with the "another version" words of Global Constraints; `Refusal::NoEmbeddedTerminal` "this build has no embedded terminal (install a release binary, or build with `--features agent-terminal`)"; `Refusal::NoShowCommand` now reads "Reaching an agent needs one started with `linear-tui agent start`, herdr, or `show` under `[agent]` in config.toml" (my call: the spec says only that it names both ways). Failure words: "Failed to open the agent's pane", "Failed to close the agent's pane".

**The rules of `jump`, in order** (they go into its doc comment as prose):

1. The pane already shows this issue (`shown`, any case): `ClosePane`, whether or not its host still answers.
2. A hosted agent of `hosted` is on the issue, running or exited (an exited host lingers in the list with status `Done`):
   - `panes` is false: `Err(NoEmbeddedTerminal)`.
   - it is not `showable`: `Err(NotShowable(identifier))`.
   - otherwise `OpenPane { identifier }` with the host's upper-case identifier. When the pane shows another issue this is the swap.
3. Otherwise as before: without herdr and without `show`, `Err(NoShowCommand)`; no agent, `Err(NoAgentOn)`; `Show` outside herdr; `Focus` inside.

**The rules of `PaneKey::leave_key`:** case is folded; parts are joined by `+`; modifiers are `ctrl`, `alt`, `shift`; the key is one character or one of `esc enter tab space backspace delete insert home end pageup pagedown up down left right f1..f12`. Refused: no key; an unknown name; a key with neither Ctrl nor Alt that is not a function key ("must carry Ctrl or Alt, or be a function key, such as ctrl+\\ or f12"); `shift+pageup` and `shift+pagedown` ("is kept for scrolling"). **`is_pressed_as`:** same code (characters compared without case), same Ctrl and Alt; Shift is compared only for a named key. A leave key of `Ctrl+\` is also pressed as `Ctrl+4`, `Ctrl+]` as `Ctrl+5`, `Ctrl+^` as `Ctrl+6`, `Ctrl+_` as `Ctrl+7`: a terminal without the Kitty keyboard protocol reports them so. (My call for the last three: the same byte for the same reason as the spec's `Ctrl+4`.)

- [ ] **Step 1: Write the failing tests for the entities** in `pane.rs`:

```rust
#[test] fn the_default_leave_key_reads() {
    let key = PaneKey::leave_key(DEFAULT_LEAVE_KEY).unwrap();
    assert_eq!((key.code, key.ctrl, key.alt, key.shift), (PaneKeyCode::Char('\\'), true, false, false));
    assert_eq!(key.spelling(), "ctrl+\\");
    assert_eq!(key.label(), "Ctrl+\\");
}
#[test] fn ctrl_4_is_read_as_ctrl_backslash()   // leave.is_pressed_as(&ctrl('4')) and &ctrl('\\'); not &ctrl('5')
#[test] fn a_plain_letter_is_no_leave_key()     // leave_key("x") is Err containing "Ctrl or Alt"
#[test] fn a_function_key_needs_no_modifier()   // leave_key("F12") == code F(12); label "F12"
#[test] fn the_scroll_keys_cannot_leave()       // leave_key("shift+pageup") is Err containing "scrolling"
#[test] fn an_unknown_name_is_refused()         // leave_key("ctrl+banana"), leave_key(""), leave_key("ctrl+")
#[test] fn a_spelling_reads_back()              // for "alt+x", "ctrl+shift+up", "f5": leave_key(k.spelling()) == k
#[test] fn a_screen_finds_a_cell_by_column_and_row()   // cell(1, 1) of a 2 by 2 is cells[3]; cell(2, 0) is None
```

- [ ] **Step 2: Write the failing tests for the use cases** in `usecase/agent.rs`, with the existing `hosted(identifier, status) -> Hosted` helper (showable, organisation `acme`). Existing `jump` tests move to the new signature with `&[]`, `None`, `true`.

```rust
/// Rows show only the hosted agents of the organisation on screen.
fn rows_show_only_hosts_of_the_organisation_on_screen()
    // one of "acme", one of "other": hosted_rows(.., Some("acme")) has one link and one hosted
/// A hosted agent that has exited marks no row, and is kept for `g w`.
fn an_exited_hosted_agent_marks_no_row_and_is_kept_for_g_w()
    // Done: links is empty, hosted has it
/// A running hosted agent marks its row as any agent does.
fn a_running_hosted_agent_marks_its_row()         // links[0].source == Host, issue == Some("ENG-42")
/// `g w` on an issue a hosted agent runs on opens its pane.
fn g_w_on_a_running_hosted_agent_opens_its_pane()
    // jump(&[], &[h], None, true, "eng-42", false, None) == Ok(Request::OpenPane { identifier: "ENG-42".into() })
/// An agent that has exited is still shown while its last screen is kept.
fn g_w_on_an_exited_hosted_agent_still_opens_its_pane()
/// `g w` on the issue the pane shows closes the pane.
fn g_w_on_the_issue_the_pane_shows_closes_it()    // shown Some("ENG-42") -> Ok(ClosePane)
/// The pane closes even when its host has gone.
fn g_w_closes_a_pane_whose_host_has_gone()        // hosted &[], shown Some("ENG-42") -> Ok(ClosePane)
/// `g w` on another hosted agent swaps the pane to it.
fn g_w_on_another_hosted_agent_swaps_the_pane()   // shown Some("ENG-51") -> Ok(OpenPane { "ENG-42" })
/// An agent started by another version is not shown: it runs on, and the user is told to restart it.
fn a_hosted_agent_of_another_version_is_refused_and_runs_on()
    // showable false -> Err(NotShowable("ENG-42")); to_string() == the words of Global Constraints
/// A build without the embedded terminal says how to get one with it.
fn a_build_without_the_embedded_terminal_says_so()   // panes false -> Err(NoEmbeddedTerminal)
/// A hosted agent is reached through its pane inside herdr too.
fn a_hosted_agent_is_reached_through_its_pane_inside_herdr_too()
    // herdr true, a herdr link on ENG-42 as well -> Ok(OpenPane)
/// With no hosted agent on the issue, `g w` goes where it went before.
fn with_no_hosted_agent_g_w_goes_where_it_went()  // Focus inside herdr; Show with a show command
/// Without herdr, a show command or a hosted agent, the user is told every way to reach one.
fn the_refusal_names_both_ways_to_reach_an_agent()
    // Err(NoShowCommand); its text contains "linear-tui agent start" and "`show`"
```

- [ ] **Step 3: Run** `cargo test usecase::agent` and `cargo test entity::pane`; expect compile failure.
- [ ] **Step 4: Implement.** The entities; `hosted_rows` (**See which hosted agents mark rows.**) and `jump` with the rules above in their doc comments; the module's `//!` summary links `hosted_rows`. `dispatch.rs` answers both new requests with `bail!("the pane is the runtime's to open and close")`. `message.rs` gains the two failure words. `commands.rs` drops `running_links` and calls `usecase::agent::hosted_rows(&hosted, organization.as_deref()).links`; `running_hosted` gains the line `/// Covers: agent::hosted_rows` (it serves `issue handoff`). `app/agents.rs` calls the new `jump` with `&[]`, `None`, `false` until Task 2. In `src/interface/cli/mod.rs` the `agent::jump` line becomes "agents in terminals on the person's desktop, or in a pane of the TUI". In `tests/e2e/main.rs`, `agent::hosted_rows` joins the `agent::start` line (no Linear involved).
- [ ] **Step 5: Run** `mise run verify && mise run verify:agent-terminal`; expect PASS, `usecase_spec` included.
- [ ] **Step 6: Commit** as `feat(agent): rules for hosted rows and for opening an agent's pane`.

---

### Task 2: The host watcher, and hosted rows in the TUI

**Files:**
- Create: `src/infra/agent_host/support.rs`, `src/infra/agent_host/watch.rs`
- Modify: `src/infra/agent_host/mod.rs`, `src/infra/agent_host/spawn.rs:50` (`list_in` becomes `pub(super)`), `src/infra/agent_host/host/tests.rs`, `src/runtime.rs`, `src/main.rs:163,265-290`, `src/interface/tui/app/mod.rs:200-219`, `src/interface/tui/app/agents.rs`, `src/interface/tui/app/messages.rs:50`, `src/interface/tui/ui/render_tests.rs`

**Interfaces:**
- Consumes: `async fn list_in(state_dir: &Path, limit: Duration) -> Result<Vec<Hosted>>` (`spawn.rs:50`), `ASK_LIMIT` (`spawn.rs:22`); `CommandWatch` as the shape to follow (`src/infra/agents.rs:30-68`); `state_dir() -> Result<PathBuf>` (`src/infra/disk/snapshot/files.rs:39`); `Runtime::settle` (`src/runtime.rs:328-363`), `Runtime::restart` (`:110`); `App::set_agents`, `reaches_agents`, `jump_to_agent` (`app/agents.rs:9-34`); the test helpers of `host/tests.rs:26-176`.
- Produces:

```rust
// infra/agent_host/mod.rs, always compiled
pub const PANES: bool = cfg!(all(unix, feature = "agent-terminal"));

// infra/agent_host/support.rs: #[cfg(all(test, unix, feature = "agent-terminal"))] pub(crate) mod support;
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);
pub(crate) fn screen(term: &Terminal) -> String;
pub(crate) fn feed(term: &mut Terminal, bytes: &[u8]);
pub(crate) struct Running { pub(crate) socket: PathBuf, /* thread, scratch */ }
impl Running {
    pub(crate) fn state_dir(&self) -> PathBuf;
    pub(crate) fn finish(&mut self) -> Result<()>;
    /// Let a host started by `stuck_in_a_long_sequence` end its sequence (it then prints `ended`).
    pub(crate) fn release(&self);
}
pub(crate) fn start(name: &str, script: &str) -> Running;                  // ENG-42, organisation "acme"
pub(crate) fn start_with(name: &str, script: &str, tweak: impl FnOnce(&mut HostConfig)) -> Running;
/// A second host, on `identifier`, in the state directory of `first`.
pub(crate) fn start_beside(first: &Running, identifier: &str, script: &str) -> Running;
pub(crate) async fn ask_until(socket: &Path, what: &str, done: impl Fn(&HostHello) -> bool) -> HostHello;
/// A host whose agent is inside an escape sequence too long to copy, so an attach waits (the
/// script and `LONG` of `host/tests.rs:932-945`; returns once a client has seen all of it).
pub(crate) async fn stuck_in_a_long_sequence(name: &str) -> Running;
pub(crate) use super::scratch::{Scratch, scratch};

// infra/agent_host/watch.rs (gated)
pub const EVERY: Duration = Duration::from_secs(10);
pub struct HostWatch { /* latest: Arc<Mutex<Option<Result<Vec<Hosted>, String>>>>, ask: std::sync::mpsc::Sender<()> */ }
impl HostWatch {
    /// List the hosts under `state_dir` now, every `EVERY`, and when asked. Stops when dropped.
    pub fn start(state_dir: PathBuf) -> Self;
    /// The answer, when it changed since the last look.
    pub fn poll(&mut self) -> Option<Result<Vec<Hosted>, String>>;
    pub fn ask(&self);
}

// runtime.rs (gated)
pub fn watch_hosts(&mut self, state_dir: PathBuf);

// interface/tui/app
pub panes: bool,                    // App field: whether this build can show a pane; main sets it
pub fn set_hosted(&mut self, hosted: Vec<Hosted>);
pub fn hosted_on(&self, identifier: &str) -> Option<&Hosted>;   // among those of the organisation on screen
```

**How it is built.** `HostWatch` runs one `std::thread` with a current-thread tokio runtime, as `CommandWatch` runs its loop: `list_in(&state_dir, ASK_LIMIT)`, publish when the answer differs from the last, then `recv_timeout(EVERY)` on the ask channel. An ask lists again at once: a host answers for itself as soon as it serves, so there is nothing to wait out. `Runtime::new` does not start it (tests must not read the real state directory): `main.rs` calls `runtime.watch_hosts(state_dir()?)` after `Runtime::new`, for the terminal and for `--headless`, inside herdr and out. The runtime keeps the last list (`hosted: Vec<Hosted>`) and gives it to the new app in `restart`, since the watcher only speaks when its answer changes.

The app keeps three things apart: `watched: Vec<AgentLink>` (what herdr or the `agents` command last said; `set_agents` now writes here), `hosted: Vec<Hosted>` (the watcher's whole answer), and `agents`, composed from both by `hosted_rows(&self.hosted, organization).links` followed by `watched`. The organisation is `self.store.organization` (`src/core/store/mod.rs:242`), by its id. It is recomposed in `set_agents`, in `set_hosted`, and when `Message::Viewer` lands. `reaches_agents()` becomes: herdr, or a `show` command, or a hosted agent on the focused issue, or a pane showing the focused issue. So `g w`, its hint, its help row and its palette entry appear exactly where they answer, and a user with no hosted agent sees no change. `jump_to_agent` passes `hosted` of the organisation, `self.panes`, and `None` for `shown` (Task 7 passes the pane), and sets `outbox.agents_changed`. In `settle`, `agents_changed` is taken once, before the watchers, and asks both.

Until Task 8 carries `OpenPane` out, `g w` on a hosted agent ends in the failure `dispatch` gives. The pull request is squash-merged, so no release sees that.

- [ ] **Step 1: Move the helpers.** Create `support.rs` with the items above, moved from `host/tests.rs` unchanged apart from visibility, plus `start_beside`, `stuck_in_a_long_sequence` and `release` (the host half of `inside_a_long_sequence`, which stays in `host/tests.rs` and now calls it). `host/tests.rs` imports them. Run `cargo test --features agent-terminal agent_host::host`; expect PASS with no test changed.

  Reason this is here and not in the engine's task: the watcher's tests are the first to need a stub host.

- [ ] **Step 2: Write the failing tests.** In `watch.rs` (a private `start_every(state_dir, every)` lets a test turn the clock off):

```rust
/// The watcher lists the hosts when it starts.
fn the_watcher_lists_hosts_at_start()
    // start("watch-a", "cat"); HostWatch::start(running.state_dir()); poll within PATIENCE ->
    // Some(Ok(list)) with list[0].identifier == "ENG-42" and status != Done
/// Asking lists again without waiting for the ten seconds.
fn asking_lists_again_at_once()
    // every = 1 hour; first answer; start_beside(.., "ENG-51", "cat"); ask(); an answer with two hosts arrives
/// An answer that has not changed is told once.
fn an_unchanged_answer_is_told_once()             // after the first Some, ask(), wait 300 ms: poll() is None
/// A state directory that cannot be read is told, with the reason.
fn a_state_directory_that_cannot_be_read_is_told_with_the_reason()
    // state_dir is a plain file -> Some(Err(reason)), reason not empty
```

In `app/agents.rs` (the local `app()` and `press` helpers; a helper `hosted(identifier, status, organization)`):

```rust
fn a_hosted_agent_marks_its_issue_row()           // set_hosted -> agent_for("ENG-1").unwrap().source == Host
fn the_other_watchers_answer_does_not_drop_hosted_rows()   // set_hosted, then set_agents(vec![]): still marked
fn hosted_rows_do_not_drop_the_other_watchers_agents()     // set_agents(one herdr link), set_hosted(vec![]): still there
fn a_host_of_another_organisation_marks_no_row()
fn rows_follow_the_organisation_once_it_is_known()
    // hosted of "acme" before any viewer: no row; handle_message(Message::Viewer { organization: acme }): the row
fn g_w_answers_for_a_hosted_agent_with_no_herdr_and_no_show_command()
    // panes true; press "gw" -> outbox.requests == [Request::Agent(agent::Request::OpenPane { identifier: "ENG-1".into() })]
fn g_w_stays_silent_without_herdr_a_show_command_or_a_hosted_agent()
    // press "gw" -> no request, no status message
fn g_w_asks_the_hosts_again()                     // outbox.agents_changed
```

In `render_tests.rs`: `an_issue_a_hosted_agent_works_on_carries_its_state` (the row's `●` for `Working`). In `runtime.rs`, gated:

```rust
/// The runtime feeds the watcher's hosts to the app.
async fn hosted_agents_reach_the_rows()
    // start("rows", "cat"); runtime.watch_hosts(running.state_dir()); settle until
    // runtime.app.hosted_on("ENG-42").is_some(), within PATIENCE
/// A workspace switch keeps the hosted agents.
async fn a_workspace_switch_keeps_the_hosted_agents()   // after restart(new_app, client): hosted_on still answers
```

- [ ] **Step 3: Run** them; expect compile failure.
- [ ] **Step 4: Implement** as described. `new_app` in `main.rs` sets `app.panes = infra::agent_host::PANES`. A listing that fails sets the status `Hosted agents could not be read: {reason}` once per change and keeps the rows (my call).
- [ ] **Step 5: Run** both verifies; expect PASS. Run `cargo test --features agent-terminal watch` 5 times in a row; every run passes.
- [ ] **Step 6: Commit** as `feat(agent): mark issue rows with the agents linear-tui hosts`.

---

### Task 3: Keys

This comes before the engine (the brief had it after): the engine's `Key` command needs the encoder, the encoder needs no engine, and this order needs no stub.

**Files:**
- Create: `src/interface/tui/pane_key.rs`, `src/infra/agent_host/keys.rs` (gated)
- Modify: `src/interface/tui/mod.rs`, `src/infra/agent_host/mod.rs`

**Interfaces:**
- Consumes: `PaneKey`, `PaneKeyCode` (Task 1); `key::Encoder::{new, encode_to_vec, set_options_from_terminal, set_macos_option_as_alt}` (crate `src/key.rs:33,56,122,185`); `key::Event::{new, set_action, set_key, set_mods, set_consumed_mods, set_composing, set_utf8, set_unshifted_codepoint}` (`:222-342`); `key::Key` (`:370`), `key::Mods` (`:591`), `key::Action::Press`, `key::OptionAsAlt::True`.
- Produces:

```rust
// interface/tui/pane_key.rs
/// The key a press stands for, or `None` for a press no terminal sends bytes for.
pub fn pane_key(key: &crossterm::event::KeyEvent) -> Option<PaneKey>;

// infra/agent_host/keys.rs
pub struct KeyEncoder { /* key::Encoder, key::Event */ }
impl KeyEncoder {
    pub fn new() -> anyhow::Result<Self>;
    /// The bytes `key` sends to a program in `term`'s modes. Empty when it sends none.
    pub fn encode(&mut self, term: &Terminal, key: &PaneKey) -> anyhow::Result<Vec<u8>>;
}
```

**From crossterm to `PaneKey`.** `KeyCode::Char(c)` is `Char(c)` with `text: Some(c)`, or `None` when `c` is a control character. `Enter`, `Tab`, `Backspace`, `Esc`, `Delete`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`, the arrows, and `F(1..=25)` map by name. `BackTab` is `Tab` with `shift`. Every other code (`Null`, `CapsLock`, `Media`, `Modifier`, and the like) is `None`. `ctrl`, `alt`, `shift` come from the modifiers; Super, Hyper and Meta are not carried (my call: outer terminals keep them).

**From `PaneKey` to a ghostty `key::Event`.** `key::Key` is a physical key with no conversion from a `char` (the crate has none), so the rule is a US layout table, written once as `fn physical(code: PaneKeyCode) -> (key::Key, Option<char>)`, the key and its unshifted character:

| `PaneKeyCode` | `key::Key` | unshifted |
|---|---|---|
| `Char` `a..z`, `A..Z` | `A..Z` | the lower-case letter |
| `Char` `0..9` | `Digit0..Digit9` | the digit |
| `Char` `!@#$%^&*()` | `Digit1..Digit9`, `Digit0` | that key's digit |
| `` ` ~ ``, `- _`, `= +`, `[ {`, `] }`, `\ \|`, `; :`, `' "`, `, <`, `. >`, `/ ?` | `Backquote`, `Minus`, `Equal`, `BracketLeft`, `BracketRight`, `Backslash`, `Semicolon`, `Quote`, `Comma`, `Period`, `Slash` | the first of each pair |
| `Char(' ')` | `Space` | `' '` |
| any other `Char` | `Unidentified` | none |
| `Enter`, `Tab`, `Backspace`, `Escape`, `Delete`, `Insert`, `Home`, `End`, `PageUp`, `PageDown` | the same names | none |
| `Up`, `Down`, `Left`, `Right` | `ArrowUp`, `ArrowDown`, `ArrowLeft`, `ArrowRight` | none |
| `F(n)` | `F1..F25` | none |

Each `encode` call, in this order: `encoder.set_options_from_terminal(term)`; `encoder.set_macos_option_as_alt(OptionAsAlt::True)` (the call above resets it, and an Alt that reached crossterm is a real Alt); then on the event `set_action(Press)`, `set_key`, `set_mods` (`CTRL`, `ALT`, and `SHIFT` when `shift` is set or the character is the shifted one of its key), `set_consumed_mods` (`SHIFT` when Shift produced the text, that is the text differs from the unshifted character; otherwise empty), `set_composing(false)`, `set_utf8(key.text.clone())`, `set_unshifted_codepoint` when there is one; then `encode_to_vec` into a fresh `Vec`.

- [ ] **Step 1: Settle what the reports left open.** The research marks as inferred that a character with no physical key encodes through `Key::Unidentified` with its text. Write this test first, alone, and run it:

```rust
#[test] fn a_character_with_no_key_of_its_own_is_sent_as_its_text() {
    let term = terminal();   // Terminal::new(Options { cols: 80, rows: 24, max_scrollback: SCROLLBACK })
    let mut keys = KeyEncoder::new().unwrap();
    assert_eq!(keys.encode(&term, &typed('é')).unwrap(), "é".as_bytes());
    assert_eq!(keys.encode(&term, &typed('中')).unwrap(), "中".as_bytes());
}
```

  If it passes with the table as written: go on. If the encoder gives nothing for `Unidentified`: `encode` returns the text's UTF-8 bytes itself for a `Char` outside the table with neither Ctrl nor Alt (with Alt, `ESC` then those bytes), without calling the encoder, and a comment says the binding has no key for it. Any third outcome: stop and report the bytes.

- [ ] **Step 2: Write the remaining failing tests.** In `keys.rs`, with helpers `typed(c)`, `named(code)`, `with(key, ctrl, alt, shift)`, and `fed(bytes) -> Terminal` (a terminal that has read `bytes`):

```rust
// A fresh terminal: the legacy forms.
typed('a') -> b"a"            typed('A') with shift -> b"A"      typed('?') -> b"?"
Enter -> b"\r"                Tab -> b"\t"                       Tab with shift -> b"\x1b[Z"
Backspace -> b"\x7f"          Escape -> b"\x1b"                  Delete -> b"\x1b[3~"
Up -> b"\x1b[A"               Home -> b"\x1b[H"                  PageUp -> b"\x1b[5~"
F(1) -> b"\x1bOP"             F(5) -> b"\x1b[15~"
ctrl 'c' -> b"\x03"           ctrl '\\' -> b"\x1c"               alt 'b' -> b"\x1bb"
// After the program asks for application cursor keys (fed(b"\x1b[?1h")):
Up -> b"\x1bOA"
// After the program turns the Kitty keyboard protocol on (fed(b"\x1b[>1u")):
Escape -> b"\x1b[27u"         ctrl 'c' -> b"\x1b[99;5u"          Enter with shift -> b"\x1b[13;2u"
typed('a') -> b"a"
```

  One test per group, named `a_plain_terminal_gets_the_legacy_bytes`, `application_cursor_keys_change_the_arrows`, `the_kitty_protocol_is_used_once_the_program_asks_for_it`, `the_modes_are_read_again_for_every_key` (one `KeyEncoder`, `Up` before and after feeding `\x1b[?1h` to the same terminal). These are the bytes xterm and the Kitty keyboard protocol document. If the encoder gives other bytes for one, stop and report what it gave: do not change the expectation and do not special-case the key.

  In `pane_key.rs`:

```rust
fn a_letter_carries_its_text()                 // Char('a') -> code Char('a'), text Some("a"), no modifier
fn ctrl_c_is_a_key_like_any_other()            // Char('c') + CONTROL -> ctrl, text Some("c")
fn shift_tab_is_tab_with_shift()               // BackTab -> code Tab, shift
fn ctrl_backslash_reported_as_ctrl_4_is_kept_as_reported()   // Char('4') + CONTROL -> Char('4'), ctrl
fn a_press_that_sends_no_bytes_is_no_key()     // CapsLock, Media(..), Modifier(..) -> None
```

- [ ] **Step 3: Implement** both files. Declare `keys` in `agent_host/mod.rs` under the gate with `#[cfg_attr(not(test), expect(dead_code, reason = "the pane engine encodes keys, from the next commit"))]`.
- [ ] **Step 4: Run** both verifies; expect PASS. If clippy says the expectation on `keys` is unfulfilled, remove the attribute; Task 4 removes it otherwise.
- [ ] **Step 5: Commit** as `feat(agent): encode a key press for an agent's terminal`.

---

### Task 4: The pane engine

**Files:**
- Create: `src/infra/agent_host/pane.rs` (gated)
- Modify: `src/infra/agent_host/mod.rs:18-45` (declare `pane`; the two `expect(dead_code)` on `protocol` and `client` come off, and the one on `keys`)

**Interfaces:**
- Consumes: `client::attach(socket, limit, cols, rows, fg, bg) -> Result<Attached>` (`client.rs:89`; pass a limit over the host's 2 seconds), `Attached::next` (cancel safe, `:61`), `Attached::send` (`:74`), `Attached::{hello, snapshot}`; `Frame`, `Rgb` (`protocol.rs:35,77`); `Agents::open(state_dir)?.socket(identifier)` (`files.rs:37,50`); `MAX_COLS`, `MAX_ROWS` (`host.rs:78-79`; make them `pub(super)`); `snapshot::Decoder::from_slice(..).decode()`; `RenderState`, `RowIterator`, `CellIterator`, `CellIteration::{raw_cell, style, graphemes_utf8}`, `Snapshot::cursor()` (crate `src/render.rs`); `screen::Cell::{wide, content_tag, bg_color_palette, bg_color_rgb}`, `CellWide`, `CellContentTag` (`src/screen.rs:333-440`); `Style`, `StyleColor`, `PaletteIndex(pub u8)`, `Underline` (`src/style.rs`); `Terminal::{vt_write, resize, events, mode}`, `terminal::Event`, `Mode::SYNC_OUTPUT`; `KeyEncoder` (Task 3); the support module (Task 2).
- Produces:

```rust
pub const ATTACH_LIMIT: Duration = Duration::from_secs(3);   // given to `client::attach`: over the host's 2 seconds
pub const HOLD_LIMIT: Duration = Duration::from_millis(150);

/// Reads a terminal's viewport as plain data.
pub struct Reader { /* RenderState, RowIterator, CellIterator */ }
impl Reader {
    pub fn new() -> anyhow::Result<Self>;
    pub fn read(&mut self, term: &Terminal) -> anyhow::Result<PaneScreen>;
}

/// The open pane's engine, from the outside. `Send`. Dropping it sends `Close`:
/// the connection closes, the thread ends, the agent runs on.
pub struct Pane { /* tokio UnboundedSender<PaneCommand>, std Receiver<PaneEvent>, Arc<Mutex<Option<PaneScreen>>> */ }
impl Pane {
    /// Start attaching to the host of `identifier` at `cols` by `rows`, and return
    /// at once. The outcome is an event: `Opened`, or `Lost` with the reason.
    pub fn open(state_dir: &Path, identifier: &str, cols: u16, rows: u16,
                fg: Option<Rgb>, bg: Option<Rgb>) -> Pane;
    pub fn send(&self, command: PaneCommand);
    /// What happened since the last call, in order, then the newest screen if there is one. Never waits.
    pub fn poll(&mut self) -> Vec<PaneEvent>;
}
```

`open` takes the state directory, which the brief's signature did not have: tests attach to hosts under a scratch directory, and `state_dir()` reads the real one.

`open` never waits: the UI thread never waits on a host. An attach answers in milliseconds, but a host inside a long escape sequence holds its screen back for up to 2 seconds (`ATTACH_WAIT`, `host.rs:58`) and then refuses, so the attach runs on the engine's thread and its outcome is an event.

**How the engine is built.**

- `open` clamps the size to `1..=MAX_COLS` by `1..=MAX_ROWS`, spawns one `std::thread` and returns the handle. The thread builds a current-thread tokio runtime (as `host::serve` does), finds the socket, attaches with `ATTACH_LIMIT`, decodes the snapshot into the mirror `Terminal`, and creates the `Reader` and the `KeyEncoder` there. `Attached` never crosses a thread, so nothing depends on it being `Send` (the report only inferred that).
- **The attach.** It is awaited in a `select!` with `commands.recv()`: a `Close`, or the handle dropped, ends the thread and with it the attach; any other command that comes before the attach is dropped (the app sends none then). Success: `PaneEvent::Opened { cols, rows }` with the mirror's own `cols()` and `rows()` after the decode (the host's hello may predate its resize), then `Title(hello.title)` and `Status(hello.status)`, then the first screen through the slot. Anything that fails before that (no socket, no host, the host's `Refused`, the limit, a snapshot that does not decode) is `PaneEvent::Lost(reason)` with the error's words, which for a refusal are the host's own, and the thread returns.
- The loop is one `tokio::select!` over three arms: `attached.next()`, `commands.recv()`, and a sleep until the hold's deadline (only while one is set).
- **A batch.** After `next()` gives a frame, take the frames already readable, up to 64, without waiting (`select! { biased; frame = attached.next() => .., () = std::future::ready(()) => break }`). Apply each: `Output` to `vt_write`; `Size { cols, rows }` to `resize(cols, rows, 0, 0)`; `Title` and `State` become `PaneEvent::Title` and `Status`; `Exited` becomes `PaneEvent::Exited` and sets `exited`. Then drain `term.events()` and drop them all: `PtyWrite`, since only the host answers the agent, and `ClipboardWrite`, `Bell` and `DesktopNotification`, which the spec does not pass to the outer terminal in the first version. Then decide through `Hold` whether to publish.
- **Publishing.** `reader.read(&term)` into the slot, replacing any screen not yet taken. Events other than screens go through the channel.
- **Pace** (`PUBLISH_EVERY: Duration = 4 ms`). A read copies every cell, and a screen the UI never takes is work thrown away. When the last publish was under `PUBLISH_EVERY` ago, the batch only marks the screen stale, and the sleep arm wakes at `last + PUBLISH_EVERY` to publish it. A lone key's echo is never delayed: nothing was published just before it. The sleep arm therefore wakes at the earlier of this and the hold's deadline.
- **A thread that dies.** `Pane::poll` reads a disconnected event channel as `PaneEvent::Lost("the pane's engine stopped")`, once, unless `Exited` or `Lost` was already told. A panic on the engine's thread must not leave a pane that looks alive and takes keys.
- **Synchronized output.** The terminal never ends a hold itself and has no clock, so the engine keeps the limit, without touching the mirror's modes (it stays the host's twin):

```rust
struct Hold { since: Option<Instant> }
impl Hold {
    /// After a batch, or when the deadline comes: `held` says the terminal is held now
    /// (`term.mode(Mode::SYNC_OUTPUT)`). Whether to publish now.
    fn after_batch(&mut self, held: bool, now: Instant) -> bool {
        if !held { self.since = None; return true; }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) < HOLD_LIMIT { return false; }
        self.since = Some(now);   // shown anyway: the next forced picture is 150 ms away
        true
    }
    /// When a frame held back must be shown anyway.
    fn deadline(&self) -> Option<Instant> { self.since.map(|since| since + HOLD_LIMIT) }
}
```

  The clock starts at the first batch held back and nothing pushes it back. An agent that ends one hold and begins the next inside one batch (the host joins up to 64 frames) is held at the end of every batch; were the clock started again each time, the pane would show nothing for as long as the agent kept printing. When a batch is not published, the sleep arm wakes at `deadline()` and calls `after_batch(true, now)`, which publishes whatever the terminal has. While the agent stays held, a picture is forced every 150 ms, not on every batch. The mode is read after the snapshot is decoded too, so an attach in the middle of a hold starts the clock then.
- **Commands.** `Key`: dropped once `exited`; otherwise `keys.encode(&term, &key)` and, when it gave bytes, `attached.send(&Frame::Input(bytes))`. `Resize`: clamped as in `open`, sent as `Frame::Resize`; the mirror is resized when the host's `Size` comes back, never before. `Close`, or the handle dropped: return.
- **Ends.** An error from `next()` or `send()` before the exit is `PaneEvent::Lost(reason)` with the error's words, and the thread returns. After `Exited` a closed connection is the end of the host's linger: the thread returns quietly. A ghostty call that fails is `Lost("the agent's screen could not be read: {error}")`.
- **`Reader::read`.** `cols` and `rows` from the render snapshot; one `PaneCell` per column of every row. Text through `graphemes_utf8`. `raw_cell()?.wide()`: `Wide` is `PaneWide::Wide`, `SpacerTail` is `PaneWide::Spacer` with no text, `Narrow` and `SpacerHead` are `Narrow`. Colours from `style()?.fg_color` and `.bg_color`: `StyleColor::None` is `Default`, `Palette(PaletteIndex(n))` is `Indexed(n)`, `Rgb(c)` is `Rgb(c.r, c.g, c.b)`. A cell whose `content_tag()` is `BgColorPalette` or `BgColorRgb` takes its background from `bg_color_palette()` or `bg_color_rgb()`. Never `CellIteration::fg_color()` or `bg_color()`: they flatten the palette to RGB. `underline` is any `Underline` but `None`. The cursor is `Some((x, y))` when `cursor().visible` and `cursor().viewport` is `Some`. `snapshot.clean()` after the read.

- [ ] **Step 1: Settle what the reports left open.** `Terminal::mode` and `Event::RenderHold` are unused in this repository so far. Write this test first and run it:

```rust
#[test] fn a_hold_reads_as_mode_2026_and_is_told_as_an_event() {
    let mut term = terminal();
    term.vt_write(b"\x1b[?2026h");
    assert!(term.mode(Mode::SYNC_OUTPUT).unwrap());
    assert!(term.events().any(|event| event == TermEvent::RenderHold(true)));
    let twin = snapshot::Decoder::from_slice(&snapshot::encode(&term).unwrap()).decode().unwrap();
    assert!(twin.mode(Mode::SYNC_OUTPUT).unwrap());   // an attach inside a hold sees it
    term.vt_write(b"\x1b[?2026l");
    assert!(!term.mode(Mode::SYNC_OUTPUT).unwrap());
}
```

  All four hold: go on as written. The decoded twin does not report the mode: an attach inside a hold publishes at once, which is right, since the snapshot is then a whole screen; delete that assertion and say so in `Hold`'s comment. `mode` does not follow the hold at all: track `held` from the `RenderHold` events alone (the last one in each batch), and set it to false after a `resize`, which ends a hold without an event. No `RenderHold` event: stop and report.

- [ ] **Step 2: Write the failing tests.** `Hold` and `Reader`, with no host:

```rust
fn a_held_frame_is_kept_back()                    // after_batch(true, t) == false; deadline() == Some(t + 150 ms)
fn a_frame_held_150_ms_is_shown()                 // then after_batch(true, t + 150 ms) == true
fn ending_the_hold_shows_the_frame_at_once()      // after_batch(false, t + 10 ms) == true; deadline() == None
fn a_hold_that_goes_on_does_not_push_the_limit_back()
    // held at t, t + 50 ms, t + 100 ms: false each time, deadline() still Some(t + 150 ms)
fn a_picture_forced_at_the_limit_starts_the_next_150_ms()
    // after_batch(true, t + 150 ms) == true; then after_batch(true, t + 160 ms) == false; deadline() == Some(t + 300 ms)
fn a_new_hold_after_a_shown_frame_starts_its_own_clock()
    // after_batch(false, t) then after_batch(true, t + 200 ms) == false; deadline() == Some(t + 350 ms)

fn palette_default_and_rgb_colours_are_kept_apart()
    // fed "\x1b[31mA\x1b[38;5;200mB\x1b[38;2;1;2;3mC\x1b[0mD": fg Indexed(1), Indexed(200), Rgb(1, 2, 3), Default
    // fed "\x1b[41mA\x1b[48;5;200mB\x1b[48;2;1;2;3mC": bg likewise
fn a_cell_with_only_a_background_keeps_it()
    // fed "\x1b[44m\x1b[K": cell(5, 0) has no text and bg Indexed(4); "\x1b[48;2;9;8;7m\x1b[K": bg Rgb(9, 8, 7)
fn attributes_are_read()                          // "\x1b[1;2;3;4;7;9mX": bold, faint, italic, underline, inverse, strikethrough
fn a_wide_character_is_a_cell_and_a_spacer()      // "中a": Wide "中", Spacer "", Narrow "a"
fn a_wide_character_that_does_not_fit_the_row_wraps()
    // 4 columns, "abc中": cell(3, 0) is Narrow with no text; cell(0, 1) is Wide
fn every_row_has_every_column()                   // 7 by 3: cells.len() == 21
fn the_cursor_is_where_the_program_left_it()      // "ab" -> Some((2, 0)); then "\x1b[?25l" -> None
```

  The engine, against stub agents (`#[tokio::test(flavor = "current_thread")]`, as the host's tests are; a helper `until(pane, what, done: impl Fn(&[PaneEvent], &str) -> bool)` polls every 5 ms up to `PATIENCE`, collecting events and the text of the newest screen, and `opened(state, cols, rows) -> Pane` opens `ENG-42` and waits for `Opened`):

```rust
fn opening_shows_what_the_agent_already_printed()
    // `printf 'hello\n'; cat` at 80 by 24: Opened { cols: 80, rows: 24 } comes before any Screen;
    // then a screen with "hello", cols 80, rows 24
fn open_returns_at_once_and_the_attach_is_told_later()
    // stuck_in_a_long_sequence; Pane::open returns in under 100 ms and poll() is empty;
    // 300 ms later still no event; release(); then Opened and a screen with "ended"
fn an_attach_the_host_refuses_is_told_as_lost_in_the_hosts_words()
    // stuck, never released: Lost(reason) with "inside one escape sequence", not before 1.9 s, and no Opened;
    // client::ask shows the agent still runs
fn closing_while_the_attach_waits_leaves_the_host_as_it_was()
    // stuck; open; drop the pane at once; release(); a new open is Opened and shows "ended"
fn the_agent_takes_the_panes_size()                   // `sleep 0.3; stty size; cat`: "24 80"
fn a_key_reaches_the_agent()                          // `cat`: keys p, i, n, g, Enter -> "ping" twice on screen
fn a_keys_echo_is_published_without_a_wait()          // `cat`: from send(Key x) to a screen with "x": under 100 ms
fn a_resize_reaches_the_agent_and_the_screen()        // Resize 60 by 20 -> a screen of 60 by 20
fn a_resize_beyond_the_hosts_limits_is_clamped()      // Resize 5000 by 5000 -> 1000 by 500, and no Lost
fn a_title_and_a_state_are_told()                     // `printf '\033]0;hi\007\a'; cat` -> Title("hi"), Status(Blocked)
fn a_held_frame_is_not_shown_until_it_ends()
    // `sleep 0.3; printf '\033[?2026hfirst'; sleep 0.05; printf 'second\033[?2026l'; cat`:
    // no screen ever has "first" without "second"
fn a_frame_held_too_long_is_shown()                   // `sleep 0.3; printf '\033[?2026hstuck'; cat` -> a screen with "stuck"
fn an_agent_that_exits_is_told_and_its_last_screen_kept()   // `printf bye` -> Exited, a screen with "bye", no Lost
fn opening_an_exited_agent_shows_its_last_screen()    // ask_until Done; open -> Opened, Status(Done), "bye", Exited
fn a_key_after_the_exit_is_dropped_and_the_pane_stays()     // after Exited: Key x; 200 ms later no Lost
fn a_host_that_goes_away_is_reported_lost_with_the_reason() // drop the Running -> Lost(reason), reason not empty
fn opening_an_issue_nobody_hosts_is_told_as_lost_with_the_reason()   // open(state, "ENG-7", ..) -> Lost(reason), not empty
fn a_fast_agent_leaves_one_screen_waiting_not_a_queue()
    // `yes`; open; 1 s without polling; poll() has exactly one Screen and no Lost;
    // client::ask still answers within 2 s
fn dropping_the_pane_leaves_the_agent_running()       // drop; ask_until status != Done; open again shows the same text
fn an_agent_that_holds_every_batch_is_still_shown()
    // `while :; do printf '\033[?2026lx\033[?2026h'; done`: a screen with "x" arrives within 1 s, and another after it
fn screens_are_published_no_faster_than_every_4_ms()
    // `yes`; poll every 1 ms for 200 ms: at most 60 Screen events
fn an_engine_that_stops_is_told_as_lost()
    // a Pane built over a closed event channel (a test constructor): poll() == [Lost("the pane's engine stopped")], then []
```

  **Time limits in these tests.** Every "under 100 ms" here and in Task 8 is written as under 500 ms: each one tells "did not wait" from the host's 2 seconds, and a loaded CI runner must not fail it.

- [ ] **Step 3: Run** `cargo test --features agent-terminal agent_host::pane`; expect compile failure.
- [ ] **Step 4: Implement.** Declare `pub mod pane;` under the gate with `#[cfg_attr(not(test), expect(dead_code, reason = "the runtime opens a pane, from a later commit of this plan"))]`, and remove the attributes on `protocol`, `client` and `keys`. Run `cargo clippy --all-targets --features agent-terminal -- -D warnings`. It passes: go on. It says the expectation on `pane` is unfulfilled: remove that attribute. It still warns of dead code in `protocol`, `client` or `keys`: put their attributes back with the reason "used by the pane engine, which the runtime opens from a later commit", and remove all of them in Task 8.
- [ ] **Step 5: Run** the engine tests 5 times in a row (`for i in 1 2 3 4 5; do cargo test --features agent-terminal agent_host::pane || break; done`); every run passes. A test that fails once in five is a bug: fix it, never retry it. Run both verifies. No stub is left behind: `pgrep -fl "$TMPDIR"` names no process under a scratch directory of these tests (a bare `sh -c` pattern would match the machine's own processes).
- [ ] **Step 6: Commit** as `feat(agent): mirror a hosted agent's terminal for a pane`.

---

### Task 5: Layout and painting

**Files:**
- Create: `src/interface/tui/ui/layout.rs`, `src/interface/tui/ui/pane.rs`, `src/interface/tui/app/pane.rs`
- Modify: `src/interface/tui/ui/mod.rs:154-216,476-482`, `src/interface/tui/app/frame.rs:12-42`, `src/interface/tui/app/mod.rs`, `src/interface/tui/ui/render_tests.rs:231-284,425`

**Interfaces:**
- Consumes: `ui::draw` and its local `Rect`s (`ui/mod.rs:154-216`), `draw_too_small` (`:476`), `FrameState` (`app/frame.rs:12`), `Theme::{accent, border}` (`src/config.rs:214`), `render(app, width, height) -> Vec<String>` (`render_tests.rs:41`).
- Produces:

```rust
// app/pane.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Side { Board, Pane }
/// Where a pane is in its life. `Opening`: the attach has not answered yet.
#[derive(Debug, Clone, PartialEq)] pub enum PanePhase { Opening, Open, Exited, Lost(String) }
/// The pane as the app holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneView {
    pub identifier: String, pub title: String, pub status: AgentStatus,
    pub screen: PaneScreen,           // the last one; empty while opening, kept after the agent ends
    pub phase: PanePhase,
    pub keys: Side,                   // who has the keys
    pub size: (u16, u16),             // the size last asked of the host
}
impl PaneView {
    pub fn has_ended(&self) -> bool;  // Exited or Lost
}
// App gains:  pub pane: Option<PaneView>

// app/frame.rs: FrameState gains
pub content_area: Rect,   // right of the sidebar, above the status bar
pub pane_area: Rect,      // the pane with its borders; ZERO when none is drawn
pub pane_inner: Rect,     // where the agent's cells go

// ui/layout.rs
pub const PANE_COVERS_UNDER: u16 = 120;
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct Split { pub board: Rect, pub pane: Rect }
/// The board's and the pane's share of the content area.
pub fn split(content: Rect, pane_open: bool) -> Split;
/// Where the agent's cells go in a pane drawn at `pane`.
pub fn inner(pane: Rect, beside_board: bool) -> Rect;

// ui/pane.rs
pub fn draw(f: &mut Frame, app: &mut App, area: Rect, beside_board: bool);
pub fn paint(screen: &PaneScreen, area: Rect, buf: &mut Buffer);
pub fn title(pane: &PaneView) -> String;
pub fn cursor_at(pane: &PaneView, inner: Rect) -> Option<Position>;
```

**The rules.**

- `split`: with no pane, `board` is `content` and `pane` is `Rect::ZERO`. With one and `content.width >= 120`, the pane is the right `content.width / 2` columns and the board the rest (an odd column goes to the board). Under 120 the pane is all of `content` and `board` has width 0.
- `inner`: `pane` less its top row, and less its left column when `beside_board`.
- `ui::draw` splits the content column into `[Min(0), Length(1)]` first (main, status bar), records `frame.content_area = main`, then `split(main, app.pane.is_some())`. Breadcrumb, rule and screen are drawn in `split.board` as today, and skipped when its width is 0. The status bar keeps the column's full width. `draw_too_small` zeroes the three new areas.
- `ui::pane::draw`: a `Block` with `Borders::TOP` (and `LEFT` when beside the board) titled `title(pane)`, in `theme.accent` when the pane has the keys and `theme.border` otherwise; records `pane_area` and `pane_inner`; `paint`; then `f.set_cursor_position(..)` when `cursor_at` gives one. The rule under the breadcrumb is drawn in `theme.accent` when a pane is beside the board and the board has the keys, so the focused side's border says so on either side (my call for the board side: it has no border of its own).
- `title`: while opening `ENG-42 · opening`; then `ENG-42 · ✳ Claude Code`; after the exit `ENG-42 · ✳ Claude Code · exited`; after a lost connection `ENG-42 · ✳ Claude Code · gone`. With no agent title, the identifier and what follows. While opening nothing is painted under the title: there is no screen yet.
- `paint`: `PaneColor::Default` is `Color::Reset`, `Indexed(n)` is `Color::Indexed(n)`, `Rgb(r, g, b)` is `Color::Rgb(r, g, b)`. `bold`, `italic`, `faint`, `underline`, `strikethrough`, `inverse` are `Modifier::BOLD`, `ITALIC`, `DIM`, `UNDERLINED`, `CROSSED_OUT`, `REVERSED`. A cell with no text is a space with its style. A `Wide` cell sets its symbol in its column and leaves the next buffer cell reset; a `Spacer` is skipped. A `Wide` cell in the area's last column is painted as a blank: its second half has nowhere to go.
- **A screen and an area that differ in size.** Columns are taken from the left; when the screen is taller than the area its bottom rows are shown; when it is shorter it starts at the top. (My call: agents keep their input at the bottom left, and a fixed corner does not jump as the cursor moves. It departs from the spec's "the part of the grid around the cursor, bottom left first": a cursor far to the right of a wider screen is cut off, not followed.) The host takes the attacher's size, so the two differ only between a resize of the pane and the host's `Size` coming back, which is a frame or two, or while a second attacher (another linear-tui on the same agent) holds another size.
- `cursor_at` applies the same offset and gives `None` for a cursor outside the area, for a pane that does not have the keys, and for any phase but `Open`.

- [ ] **Step 1: Write the failing tests.** In `layout.rs`:

```rust
fn the_pane_takes_the_right_half_of_the_content_area()
    // split(Rect::new(26, 0, 160, 39), true) == Split { board: Rect::new(26, 0, 80, 39), pane: Rect::new(106, 0, 80, 39) }
fn an_odd_column_goes_to_the_board()              // width 121: board 61 wide, pane 60 wide
fn at_120_columns_the_board_still_shows()         // width 120: 60 and 60
fn under_120_columns_the_pane_takes_all_of_it()   // width 119: pane == content, board.width == 0
fn with_no_pane_the_board_keeps_the_content_area()
fn the_agent_gets_all_but_the_title_row_and_the_border()
    // inner(Rect::new(106, 0, 80, 39), true) == Rect::new(107, 1, 79, 38)
    // covering: inner(Rect::new(26, 0, 119, 39), false) == Rect::new(26, 1, 119, 38)
```

  In `ui/pane.rs`, on a `Buffer`:

```rust
fn indexed_default_and_rgb_colours_go_out_as_such()
    // fg Indexed(1) -> Color::Indexed(1); Default -> Color::Reset; Rgb(1, 2, 3) -> Color::Rgb(1, 2, 3); bg likewise
fn attributes_go_out_as_modifiers()               // all six set: BOLD | ITALIC | DIM | UNDERLINED | CROSSED_OUT | REVERSED
fn an_empty_cell_is_a_space_with_its_background()
fn a_wide_cell_takes_two_columns_and_its_spacer_is_skipped()
    // "中", Spacer, "a": buf[(0, 0)].symbol() == "中", buf[(2, 0)].symbol() == "a"
fn a_wide_cell_cut_by_the_right_edge_is_painted_blank()   // area 1 column wide over a Wide cell: " "
fn a_screen_taller_than_the_pane_shows_its_bottom_rows()  // 3 rows "a", "b", "c" into 2: "b", "c"
fn a_screen_wider_than_the_pane_shows_its_left_columns()
fn the_cursor_shows_only_while_the_pane_has_the_keys()
    // cursor Some((2, 1)), inner at (107, 1): Some(Position::new(109, 2)) with keys Pane; None with keys Board
fn a_cursor_the_agent_hides_is_not_shown()        // screen.cursor None -> None
fn a_cursor_outside_the_pane_is_not_shown()       // a taller screen whose cursor row is cut off -> None
fn after_the_exit_the_title_says_so()             // title == "ENG-42 · ✳ Claude Code · exited"
fn while_opening_the_title_says_so()              // phase Opening: title == "ENG-42 · opening"; cursor_at is None
```

  In `render_tests.rs`, with a helper `with_pane(app, text)` that sets `app.pane` to a view of `ENG-42` in phase `Open`, titled `✳ Claude Code`, whose screen holds `text`:

```rust
fn an_open_pane_is_drawn_beside_the_board_with_its_title()
    // 200 by 40: the text has "ENG-42 · ✳ Claude Code", the agent's "hello", and a board row's title;
    // app.frame.pane_inner is 86 wide and 38 high (content 174: pane 87, less the border; 39 rows less the title)
fn under_120_columns_the_pane_covers_the_board()
    // 100 by 30: no board row's title; app.frame.pane_area == app.frame.content_area; pane_inner is 74 by 28
fn a_frame_too_small_records_no_pane()            // 19 by 30: app.frame.pane_area == Rect::ZERO
fn a_pane_still_opening_shows_its_title_and_no_screen()
    // 200 by 40, phase Opening: the text has "ENG-42 · opening"; every cell of app.frame.pane_inner is blank
```

  `every_screen_renders_at_every_size` gains a setup with a pane (the array becomes `[fn(&mut App); 17]`). The ignored `timings` test gains a row, `frame with a pane, 100 by 50 agent screen`.

- [ ] **Step 2: Run** `cargo test ui::`; expect compile failure.
- [ ] **Step 3: Implement.** `app/pane.rs` holds only the types in this task; what the app does with them is Task 7.
- [ ] **Step 4: Run** both verifies; expect PASS. Run `cargo test --release timings -- --ignored --nocapture`: the new row is under 5 ms. More than that: stop and report the figure, since Task 8's latency budget is built on it.
- [ ] **Step 5: Commit** as `feat(tui): lay out and paint an agent's terminal beside the board`.

---

### Task 6: The `[agent] leave_key` setting

Its own task (the brief had it inside the next): a setting is one logical change, with its own tests.

**Files:**
- Modify: `src/core/entity/settings.rs:72,120-233,306`, `src/core/usecase/settings.rs:99-159`, `src/config.rs:28-46,72-103,353`, `src/infra/settings.rs:92-114,353`, `src/interface/cli/config.rs:158`, `src/interface/tui/app/settings.rs:104-120`, `src/interface/tui/app/mod.rs:260-299,372-410`

**Interfaces:**
- Consumes: `Kind`, `Definition`, `DEFINITIONS` (`entity/settings.rs:72-233`); `parse_value(kind, text) -> Result<Value, String>` (`usecase/settings.rs:140`); `Refusal::BadValue { key, reason }`; `AgentConfig` (`config.rs:72-103`), `KNOWN_KEYS` (`:28`), `Config::validate` (`:353`); `Applied` and `apply_config` (`app/mod.rs:260-410`); `PaneKey::leave_key`, `DEFAULT_LEAVE_KEY` (Task 1).
- Produces: `Kind::KeyPress`; `AgentConfig::leave_key: String` (`#[serde(default = ..)]`, `"ctrl+\\"`); the definition below; `App::leave_key: PaneKey`.

```rust
Definition {
    path: &["agent", "leave_key"],
    kind: Kind::KeyPress,
    default: Some(DEFAULT_LEAVE_KEY),
    section: Section::Agents,
    label: "Key that leaves the agent's terminal",
    help: "The key that moves the keys between an agent's terminal and linear-tui, such as ctrl+\\ or f12. Every other key goes to the agent while its terminal has the keys.",
},
```

- [ ] **Step 1: Write the failing tests.** In `usecase/settings.rs`, each with its `///` rule:

```rust
/// A key setting takes a key with Ctrl or Alt, or a function key, and keeps it in one spelling.
fn a_key_setting_is_kept_in_one_spelling()
    // change(&settings, "agent.leave_key", Some("Ctrl+]")).unwrap().value == Some(Value::Text("ctrl+]".into()))
/// A value that does not read as a key is refused as typed, and says what a key looks like.
fn a_value_that_is_not_a_key_is_refused()
    // Some("banana") -> Err(Refusal::BadValue { key: "agent.leave_key".into(), reason }) with reason containing "Ctrl or Alt"
```

  The doc comment of `change` gains the sentence for the new kind. In `config.rs`: `known_keys_cover_every_field` (`:1011`) sets the new field; `a_leave_key_that_is_not_a_key_fails_the_load_naming_it` (`Config::parse("[agent]\nleave_key = \"x\"\n")` is `Err`, and its text contains `agent.leave_key`, `"x"` and `Ctrl or Alt`), and `a_leave_key_of_the_wrong_type_fails_the_load` (`leave_key = 4` is `Err`, as any value of the wrong type already is). In `app/tests.rs`: `the_leave_key_follows_the_config` (`apply_config` with `leave_key = "alt+x"`: `app.leave_key.label() == "Alt+x"`).

- [ ] **Step 2: Run** `cargo test settings`; expect failure (the compiler lists every `match` on `Kind`).
- [ ] **Step 3: Implement.** `parse_value`: `Kind::KeyPress => PaneKey::leave_key(text).map(|key| Value::Text(key.spelling()))`. `infra/settings.rs` reads and writes `KeyPress` as a string, and its round-trip test (`:353`) gives it `Value::Text("ctrl+]".into())`. `cli/config.rs` names the kind `key`. The Settings screen edits it as text (`app/settings.rs:120`). `every_default_satisfies_its_own_kind` (`entity/settings.rs:306`) checks the default with `PaneKey::leave_key`. `Config::parse` (`src/config.rs:342`) checks the value before `validate` and fails the load when it does not read: `agent.leave_key = "x" must carry Ctrl or Alt, or be a function key, such as ctrl+\ or f12` (the key, the value as written, then the reason `PaneKey::leave_key` gave). No default stands in for it and no warning is raised: fail fast. `Applied` gains `leave_key: PaneKey`, read with `PaneKey::leave_key(..).expect("checked when config.toml was read")`, and `apply_config` copies it like every other field.
- [ ] **Step 4: Run** both verifies; expect PASS, the three round-trip tests of the research report's section 8 included.
- [ ] **Step 5: Commit** as `feat(settings): a key that leaves the agent's terminal`.

---

### Task 7: The pane in the app

**Files:**
- Modify: `src/interface/tui/app/pane.rs`, `src/interface/tui/app/outbox.rs:8-20`, `src/interface/tui/app/agents.rs`, `src/interface/tui/app/mouse.rs:22,142`, `src/interface/tui/keys.rs:1105-1165`, `src/interface/tui/ui/mod.rs:410-473`

**Interfaces:**
- Consumes: `handle_key` (`keys.rs:1105`; `Ctrl+C` quits at `:1108` before anything else); `App::click`, `App::wheel` (`app/mouse.rs:22,142`); `draw_status_bar`, `hint` (`ui/mod.rs:395,410`); `App::run`, `App::request`, `App::set_status` (`app/mod.rs:413-424`); `pane_key` (Task 3); `split`, `inner` (Task 5); `PaneView`, `Side` (Task 5); `App::leave_key` (Task 6).
- Produces:

```rust
// app/outbox.rs
pub pane: Vec<PaneCommand>,          // for the engine; the runtime drains it

// app/pane.rs
pub const EXIT_GUARD: Duration = Duration::from_millis(750);
// App gains:  pub pane_guard: Option<Instant>   // key presses are swallowed until then
impl App {
    /// The runtime began an attach at `size`: show the pane at once, in phase
    /// `Opening`, and give it the keys.
    pub fn pane_opening(&mut self, identifier: String, size: (u16, u16));
    pub fn pane_closed(&mut self);
    /// No attach was tried: no pane, and the reason in the status line.
    pub fn pane_refused(&mut self, reason: String);
    pub fn pane_event(&mut self, event: PaneEvent, now: Instant);
    /// Whether key presses go to the agent.
    pub fn pane_has_keys(&self) -> bool;
    pub fn key_to_pane(&mut self, key: KeyEvent);
    /// The leave key, pressed with the board holding the keys.
    pub fn leave_key_pressed(&mut self);
    /// Ask for a resize when the pane's inner size is not the size last asked for.
    pub fn fit_pane(&mut self);
    /// The size to attach at, from the last frame's content area; `None` when nothing was drawn.
    pub fn pane_attach_size(&self) -> Option<(u16, u16)>;
    pub fn pane_covers_board(&self) -> bool;   // frame.pane_area == frame.content_area, and not ZERO
}
```

**The rules.**

- **Who has the keys.** `pane_has_keys()`: there is a pane, its phase is `Opening` or `Open`, `keys == Side::Pane`, and no overlay is open (no error popup, no help, no popup, `InputMode::Normal`). An overlay over the pane takes the keys until it closes (my call).
- **The board is never driven blind.** While the pane covers the board (`pane_covers_board()`), the board does not have the keys. A live pane has them: a frame that comes to cover the board while the board had the keys gives them to the pane (in `fit_pane`, which runs after every frame). An ended pane that covers the board has nobody to give them to: the leave key closes it and every other press is swallowed, with the status `ENG-42's agent has exited: Ctrl+\ closes its pane`. (My call: the spec says "`g w` would act on a row the user cannot see", and every other binding would too.)
- **Events with no pane.** `pane_event` with `app.pane` empty does nothing: the rest of a batch can follow the `Lost` that closed an opening pane.
- **`handle_key`, in this order:** (1) before `pane_guard`, with `hands == Hands::Keyboard`: the press is swallowed. A key from the control channel is never swallowed: its command would report a key that did nothing. (Until Task 9 adds `Hands`, every press counts as the keyboard's.) (2) `pane_has_keys()`: `key_to_pane(key)` and return. This is before the `Ctrl+C` check, so `Ctrl+C` reaches the agent. (3) Everything as today down to the popups. (4) A pane is open, the mode is `Normal`, and the press is the leave key: `leave_key_pressed()` and return. (5) The binding table.
- **`key_to_pane`:** the leave key closes the pane when it covers the board (`request(agent::Request::ClosePane)`), and otherwise gives the keys to the board. `Shift+PageUp` and `Shift+PageDown` (`PaneKey::scrolls`) do nothing. Any other press that `pane_key` reads is pushed as `PaneCommand::Key` in phase `Open`, and dropped in phase `Opening`: a key pressed before the attach answers is neither sent nor run as a binding. Nothing else answers.
- **`leave_key_pressed`:** the pane covers the board: `ClosePane`. The pane has ended (`has_ended()`): nothing, and the status `ENG-42's agent has exited: g w closes its pane`. Otherwise the pane gets the keys.
- **Click.** After the overlay checks of `App::click` and before anything else: with a pane open, a left click inside `frame.pane_area` gives the pane the keys (unless it has ended) and does nothing more; a click anywhere else gives them to the board and then acts as it does today. The wheel over `frame.pane_area` does nothing in this plan.
- **Events.** `Opened { cols, rows }`: the phase becomes `Open` and `size` becomes that size, so the next frame's `fit_pane` asks for a resize only if the pane's inner size changed while the attach ran. `Screen` replaces the screen. `Title` and `Status` replace theirs. `Exited`: the phase becomes `Exited`, the keys go to the board, and when the pane had them `pane_guard = now + EXIT_GUARD` (my call, see Review Focus 5). `Lost(reason)` in phase `Open`: the phase becomes `Lost(reason)`, the keys go to the board with the same guard, the status line says `ENG-42: {reason}`, and `outbox.agents_changed` is set so the row follows; the screen stays until the pane is closed. `Lost(reason)` in phase `Opening` (the attach was refused or failed): the pane closes, the status line says `ENG-42 could not be shown: {reason}`, the same guard is set when the pane had the keys, and `agents_changed` is set.
- **`g w`.** `jump_to_agent` passes `self.pane.as_ref().map(|pane| pane.identifier.as_str())` as `shown`.
- **Size.** `pane_attach_size`: `inner(split(frame.content_area, true).pane, beside)` where `beside` is whether that split leaves a board; `None` when the content area is empty. `fit_pane`: in phase `Open`, when `frame.pane_inner` is not empty and its size is not `pane.size`, push `Resize` and remember the size. While opening it asks nothing. A frame too small to draw has an empty `pane_inner` and asks nothing: the agent keeps its size.
- **Status bar.** With the pane holding the keys and no status message: `agent has the keys · Ctrl+\ back to linear-tui`, or `agent has the keys · Ctrl+\ closes the pane` when it covers the board. With the board holding the keys and a live pane beside it, the board's hints as today, followed by the hint `Ctrl+\` `agent`. While opening: `opening the agent's terminal · Ctrl+\ back to linear-tui`. With an ended pane covering the board: `agent has exited · Ctrl+\ closes the pane`. The key shown is `app.leave_key.label()`.

- [ ] **Step 1: Write the failing tests** in `app/pane.rs`. Helpers: `app()` (issues `ENG-42` and `ENG-51`, both hosted, `panes` true, the frame's areas as a 200 by 40 draw leaves them), `opening(app)` (`pane_opening("ENG-42", (86, 38))`), `opened(app)` (that, then the events `Opened { cols: 86, rows: 38 }`, `Title("✳ Claude Code")`, `Status(Working)`), `press(app, KeyEvent)` through `keys::handle_key`, `sent(app) -> Vec<PaneCommand>`.

```rust
fn a_pane_shows_at_once_as_opening_and_has_the_keys()   // opening(): phase Opening, keys Pane, an empty screen
fn keys_pressed_while_opening_are_not_sent_and_run_no_binding()
    // opening(); press q, then g, then m: should_quit is false, the screen is unchanged, sent() is empty
fn the_leave_key_works_while_opening()             // opening(); Ctrl+\: the keys are the board's
fn once_opened_the_pane_is_open_at_the_hosts_size()     // Opened { cols: 80, rows: 24 }: phase Open, size (80, 24)
fn an_attach_that_fails_closes_the_pane_and_says_why()
    // opening(); pane_event(Lost("no host"), now): app.pane is None; the status is "ENG-42 could not be shown: no host";
    // agents_changed; a q pressed at once does not quit (the guard)
fn nothing_is_asked_of_the_host_while_opening()    // opening(); frame.pane_inner 80 by 30; fit_pane: sent() is empty
fn a_key_goes_to_the_agent_and_to_no_binding()
    // q, then g, then m: should_quit is false, the screen is unchanged, sent() is the three keys
fn ctrl_c_goes_to_the_agent_and_does_not_quit()
fn the_leave_key_moves_the_keys_to_the_board_and_back()   // Ctrl+\ twice: Board, then Pane; sent() is empty
fn ctrl_4_is_read_as_the_leave_key()
fn a_configured_leave_key_replaces_the_default()   // leave_key alt+x: Alt+x leaves; Ctrl+\ goes to the agent
fn the_leave_key_closes_a_pane_that_covers_the_board()
    // frame.pane_area = frame.content_area: outbox.requests == [Request::Agent(agent::Request::ClosePane)]
fn shift_page_up_and_down_stay_with_linear_tui_and_do_nothing()
fn a_press_no_terminal_sends_is_not_sent()          // CapsLock: sent() is empty
fn a_click_gives_the_keys_to_the_side_it_lands_on()
fn a_click_on_the_board_still_selects_the_row()
fn the_wheel_over_the_pane_does_not_scroll_the_board()
fn g_w_on_the_shown_issue_asks_to_close()          // board has the keys, cursor on ENG-42: [ClosePane]
fn g_w_on_another_hosted_issue_asks_to_swap()      // cursor on ENG-51: [OpenPane { "ENG-51" }]
fn a_newer_screen_replaces_the_one_shown()
fn a_title_and_a_state_change_are_shown()
fn when_the_agent_exits_the_keys_go_back_and_the_screen_stays()
fn keys_typed_right_after_the_exit_are_swallowed_not_run_as_bindings()
    // pane_event(Exited, now); press q: should_quit is false. With pane_guard in the past: q quits
fn an_exit_while_the_board_has_the_keys_sets_no_guard()
fn a_lost_pane_keeps_its_screen_and_gives_the_keys_back()
    // Lost("the host closed the connection"): phase Lost, keys Board, status "ENG-42: the host closed the connection",
    // agents_changed, the screen unchanged
fn an_ended_pane_cannot_take_the_keys()            // the leave key and a click leave them with the board
fn an_overlay_over_the_pane_takes_the_next_key()   // an error popup: any key dismisses it, sent() is empty
fn a_changed_pane_size_asks_for_a_resize_once()
    // frame.pane_inner 86 by 38: fit_pane twice -> sent() == [Resize { cols: 86, rows: 38 }]
fn a_frame_too_small_to_draw_sends_no_resize()     // frame.pane_inner == Rect::ZERO: nothing
fn the_pane_is_sized_from_the_last_frame()
    // content Rect::new(26, 0, 174, 39) -> Some((86, 38)); Rect::new(0, 0, 100, 29) -> Some((100, 28)); ZERO -> None
fn a_pane_that_was_not_tried_says_why()            // pane_refused(words): no pane, the status is the words
fn a_pane_that_comes_to_cover_the_board_takes_the_keys()
    // board has the keys; frame.pane_area = frame.content_area; fit_pane: keys Pane; j is sent to the agent
fn an_ended_pane_that_covers_the_board_answers_only_the_leave_key()
    // Exited, covering, guard in the past: j moves no cursor and q does not quit; the leave key asks ClosePane
fn an_event_with_no_pane_does_nothing()            // pane_event(Screen(..), now) with app.pane None: no panic, no pane
```

  `shrinking_under_120_columns_covers_the_board_and_the_leave_key_then_closes` below also asserts that the pane has the keys after the second render.

  In `render_tests.rs`:

```rust
fn the_status_bar_says_the_agent_has_the_keys()
    // the last line contains "agent has the keys · Ctrl+\ back to linear-tui"; with leave_key alt+x, "Alt+x"
fn with_the_board_focused_the_status_bar_names_the_key_to_the_agent()
fn shrinking_under_120_columns_covers_the_board_and_the_leave_key_then_closes()
    // board has the keys; render at 200 then at 100; the status bar says "closes the pane"; the leave key asks ClosePane
```

- [ ] **Step 2: Run** `cargo test app::pane`; expect compile failure.
- [ ] **Step 3: Implement** the rules above.
- [ ] **Step 4: Run** both verifies; expect PASS, `no_two_bindings_claim_a_key_in_the_same_context` and the help overlay test untouched (the leave key is not a row of `BINDINGS`).
- [ ] **Step 5: Commit** as `feat(tui): give an agent's pane the keys, and take them back`.

---

### Task 8: Runtime wiring

**Files:**
- Modify: `src/runtime.rs`, `src/interface/tui/event.rs:14-33`, `src/main.rs` (only if a signature it calls changed), `src/infra/agent_host/mod.rs` (any `expect(dead_code)` left from Tasks 3 and 4 comes off)

**Interfaces:**
- Consumes: `Runtime::{send_queued, draw, will_draw, settled, settle, restart}` (`src/runtime.rs:139,174,169,291,328,110`), `external` (`:391`), `TICK` (`:34`); `POLL_INTERVAL` and `poll_and_handle` (`event.rs:14,18`); `Pane`, `Reader` (Task 4); the app's pane methods (Task 7); `HostWatch::ask` (Task 2).
- Produces: `Runtime` fields `pane: Option<Pane>` and `state_dir: Option<PathBuf>` (gated; `watch_hosts` sets the directory), `pane_dirty: bool` (both builds); `event::PANE_POLL_INTERVAL: Duration = 5 ms` and `fn poll_interval(app: &App) -> Duration`.

**How it is wired.**

- **Requests.** In `send_queued`, a held request is handled first, as today, and `external()` gains `OpenPane { identifier }`: `would open the agent on ENG-42 in a pane`, ending with the status `Pane not opened: nobody is at the desktop`. A `--headless` instance therefore never has a pane. Then, before `inflight` is touched, `OpenPane` and `ClosePane` are carried out by the runtime and never dispatched: no `Message` answers them, and `receive` counts one message per request in flight.
- **Opening.** `pane_attach_size()` is `None`: `app.pane_refused("The terminal is too small to show an agent")`. Otherwise drop the pane that is open, if any, with `app.pane_closed()`, then `Pane::open(&state_dir, &identifier, cols, rows, None, None)` (no outer colours, my call), which returns at once: keep the handle and `app.pane_opening(identifier, (cols, rows))`. Ask the watcher and set `pane_dirty`. Whether the attach succeeded arrives later as `Opened` or `Lost`, like every other event, so `send_queued` never waits on a host.
- **Closing.** Drop the handle, `app.pane_closed()`, set `dirty`.
- **Each pass, in `settle`:** drain `app.outbox.pane` into `pane.send(..)`; then `pane.poll()`, feeding every event to `app.pane_event(event, now)` and setting `pane_dirty` when there was one. A `Lost` among them drops the handle; the app keeps the view until `g w` closes it, or closes it itself when the pane was still opening. With no handle, commands left in the outbox are discarded.
- **Drawing.** `draw` runs when `dirty || pane_dirty`, calls `app.fit_pane()` after the frame, and clears both. `will_draw` is either. **`settled()` is unchanged:** it counts `dirty` only, so an agent that never stops printing does not hold up a control channel reply.
- **Workspace switch.** `restart` drops the handle: the new app has no pane. The agent runs on.
- **Latency.** `poll_and_handle` waits `poll_interval(app)`: `PANE_POLL_INTERVAL` (5 ms) while `app.pane` is `Some`, `POLL_INTERVAL` (50 ms, unchanged) otherwise. Its call site in `main.rs:541` does not change. `TICK` (80 ms) does not change either: it only paces the spinner, and nothing waits on it. The shorter poll and Task 5's draw timing are parts of the budget, not proof of it. Measure from the host broadcasting the echo through the completed write to the outer terminal; [the design records that measurement and the separate visible-pixel result](../specs/2026-11-30-embedded-agent-terminal-design.md#pane-latency-measurements). `HEADLESS_IDLE` is untouched: a headless instance has no pane. With no pane open nothing changes.
- **Without the feature.** No `pane` and no `state_dir` field. The arm that opens is `unreachable!("`jump` refuses a pane in a build without the embedded terminal")`: `App::panes` is false there, so `jump` answers `NoEmbeddedTerminal` before any `OpenPane` exists, and with no watcher there is no hosted agent to ask for. `ClosePane` cannot come either, for the same reason, and shares the arm.

- [ ] **Step 1: Write the failing tests.** In `event.rs`:

```rust
fn the_loop_polls_every_5_ms_while_a_pane_is_open()
    // poll_interval(&app) == Duration::from_millis(50); with app.pane set: Duration::from_millis(5)
```

  In `runtime.rs`, both builds:

```rust
async fn a_headless_instance_holds_the_pane()
    // hold_external; set_hosted(ENG-42); panes true; press g w; send_queued:
    // held has "would open the agent on ENG-42 in a pane"; after receive the status is
    // "Pane not opened: nobody is at the desktop"; app.pane is None
fn the_refusal_is_worded_as_the_host_commands_word_it()
    // Refusal::NoEmbeddedTerminal.to_string() == infra::agent_host::NO_TERMINAL
```

  Gated, against stub agents, with a helper `shown(name, script) -> (Running, Runtime, Terminal<TestBackend>)` (a 200 by 40 terminal drawn once, `watch_hosts` on the scratch state, an issue `ENG-42` under the cursor, settled until the host is listed) and `until(runtime, terminal, what, done)` (send_queued, settle, draw, 5 ms apart, up to `PATIENCE`):

```rust
async fn g_w_opens_the_pane_and_draws_the_agents_screen()
    // `printf hello; cat`; press g w; until the buffer's text has "hello" and "ENG-42 ·"; app.pane_has_keys()
async fn a_key_typed_into_the_pane_comes_back_on_screen()     // press x; until the buffer has "x"
async fn the_agent_is_attached_at_the_panes_size()            // `sleep 0.3; stty size; cat`: until "38 86"
async fn a_resized_terminal_resizes_the_agent()
    // terminal.backend_mut().resize(160, 30); until app.pane's screen is 66 by 28 (content 134: pane 67, less the border; 29 rows less the title)
async fn an_attach_that_takes_the_hosts_full_wait_does_not_stall_the_loop()
    // stuck_in_a_long_sequence; press g w; send_queued returns in under 100 ms; the pane is in phase Opening
    // and a draw shows "ENG-42 · opening"; for the next 1.5 s every pass (send_queued, settle, draw)
    // takes under 100 ms; an x pressed meanwhile leaves outbox.pane empty and runs no binding;
    // release(); until the phase is Open and the buffer has "ended"
async fn a_refused_attach_closes_the_pane_and_says_why()
    // stuck, never released; press g w; until app.pane is None (about 2 s): the status is
    // "ENG-42 could not be shown: " followed by the host's words, which contain "inside one escape sequence";
    // the runtime holds no handle; ask_until shows the agent still runs
async fn g_w_again_closes_the_pane_and_the_agent_runs_on()
    // the leave key, then g w; app.pane is None; ask_until status != Done
async fn g_w_on_another_issue_swaps_the_pane()                // start_beside(.., "ENG-51", "printf other; cat")
async fn a_host_that_goes_away_leaves_the_last_screen_and_says_so()
    // drop the Running; until app.pane's phase is Lost; a draw still shows "hello" and "· gone"
async fn a_workspace_switch_closes_the_pane_and_the_agent_runs_on()
async fn a_busy_pane_does_not_hold_up_a_control_reply()
    // `yes`; pane open; Command::Screen is answered within 1 s of passes
fn a_terminal_fed_known_bytes_is_painted_with_its_colours()
    // Terminal fed "\x1b[31mA\x1b[38;2;1;2;3mB\x1b[0mC" -> Reader::read -> ui::pane::paint into a Buffer:
    // fg Color::Indexed(1), Color::Rgb(1, 2, 3), Color::Reset. The spec's render test, across both layers.
```

- [ ] **Step 2: Run** `cargo test --features agent-terminal runtime`; expect compile failure.
- [ ] **Step 3: Implement.** Keep the gated code in one block of `runtime.rs`, each method with its counterpart for the other build, so neither build has an unused item.
- [ ] **Step 4: Run** both verifies and `cargo +1.88 check --locked --all-targets`; expect PASS. Run the gated runtime tests 5 times in a row; every run passes.
- [ ] **Step 4b: Measure the idle cost of the 5 ms poll.** In a gated, ignored test beside `timings`: a pane on `cat`, 2,000 passes of the loop's body (send_queued, settle, `will_draw`) with nothing arriving; print the mean. Run it with `--release -- --ignored --nocapture`. Under 50 microseconds a pass (1% of one core at 200 passes a second): go on. More: stop and report the figure.
- [ ] **Step 5: For the person, not for an implementing agent** (it starts the real TUI with the real config). In a build with the feature: `linear-tui agent start <ISSUE> --cwd . -- sh -c 'cat'` on an issue of yours, open linear-tui, `g w`, type, `Ctrl+\`, `g w`. Typing feels immediate; `Ctrl+C` in the pane reaches `cat`: the pane's title says `exited`, the row's mark goes, and linear-tui stays.
- [ ] **Step 6: Commit** as `feat(tui): open an agent's terminal in a pane with g w`.

---

### Task 9: The control channel

**Files:**
- Modify: `src/runtime.rs:234-288,429-443`, `src/interface/tui/app/pane.rs`, `src/interface/tui/app/agents.rs`, `src/interface/tui/app/notes.rs:51`, `src/interface/tui/app/mod.rs`, `src/interface/control/screen.rs:16-125`

**Interfaces:**
- Consumes: `Runtime::carry_out` (`src/runtime.rs:258`, the only place that knows a key came from the control channel), `text_of(buffer: &Buffer) -> Vec<String>` (`:429`), `Reply::error` (`src/interface/control/mod.rs:61-80`), `screen::report`, `ScreenReport`, `focus` (`control/screen.rs:16-125`), `palette::run_command` (`src/interface/tui/palette.rs:26`).
- Produces:

```rust
// app/pane.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)] pub enum Hands { #[default] Keyboard, Control }
pub const KEYBOARD_ONLY: &str =
    "A person does this at the keyboard: the control channel does not reach an agent's terminal";
// App gains:  pub hands: Hands,  pub control_refused: bool
impl App {
    /// Whether the control channel is acting; if so, note that it was refused.
    fn refuse_control(&mut self) -> bool;
    /// The line `tui screen` shows where the pane is drawn, and where.
    pub fn pane_redaction(&self) -> Option<Redaction>;   // Redaction { area: Rect, line: String, shown: Vec<Rect> }
}
// control/screen.rs: ScreenReport gains  pub pane: Option<String>  (the issue the pane shows)
```

**The rule, and where it is enforced.** `carry_out` sets `app.hands = Hands::Control` for the length of the call and puts `Hands::Keyboard` back on every way out. After each key of `press`, each character of `type`, and after `run`, it takes `app.control_refused`: when set it stops there, leaving the rest of the batch unpressed, and returns `Err(Reply::error(KEYBOARD_ONLY))`, so the command line exits non-zero. The app refuses where the action is taken, each with `if self.refuse_control() { return; }`:

1. `jump_to_agent`, when `jump` answered `OpenPane` or `ClosePane` (`Focus` and `Show` stay as they are).
2. `key_to_pane`, first thing: any key or text while the pane has the keys, opening or open, the leave key and the two scroll keys included.
3. `leave_key_pressed`, first thing: focusing the pane, or closing one that covers the board.
4. The one function that changes `PaneView::keys`, so a click is covered should the control channel ever gain one.
5. `send_notes`, when a pane is open: it would paste into the agent once plan 3 lands.

`run` with a title that reaches none of these still runs: it acts on the board, not on the agent's terminal.

**The screen.** `text_of` takes the redaction: `fn text_of(buffer: &Buffer, hidden: Option<&Redaction>) -> Vec<String>`. Every cell of the `Rect` (the pane with its title) reads as a blank, and its first row carries the line, cut to the pane's width: `ENG-42: an agent's terminal, shown only to the person at the keyboard`. Cells an overlay drew over the pane are left as drawn: an error, the help or a picker is linear-tui's own text, and an agent driving the board must be able to read all of it. `FrameState` gains `overlay_areas: Vec<Rect>`, cleared at the start of `ui::draw` and pushed to by every overlay that draws (error popup, help, palette, pickers, text fields); `pane_redaction()` returns the pane's `Rect` with those to leave out. `Runtime::draw` passes `app.pane_redaction()`, so the reply to every command is redacted, not only `tui screen`. The report gains `pane` (the issue), `focus` is `agent_pane` while the pane has the keys, and `keys` is empty then.

- [ ] **Step 1: Write the failing tests** in `runtime.rs` (both builds: the app's pane is set through `pane_opening` and the `Opened` event, no host is needed). Helpers `controlled() -> (Runtime, UnboundedSender<Asked>, Terminal<TestBackend>)` and `asked(runtime, tx, command) -> Reply`.

```rust
async fn the_control_channel_cannot_open_a_pane()
    // hosted ENG-42 under the cursor; Press "gw": reply.error == Some(KEYBOARD_ONLY.into()); no request queued
async fn the_control_channel_cannot_close_a_pane()       // pane open, board has the keys; Press "gw": error; the pane stays
async fn the_control_channel_cannot_focus_the_pane()     // Press "<C-\\>": error; the keys stay with the board
async fn a_key_from_the_control_channel_never_reaches_the_agent()
    // pane has the keys; Press "x": error; outbox.pane is empty. The same for "<C-c>", "<S-PageUp>" and "<C-\\>",
    // and the same while the pane is still opening
async fn text_from_the_control_channel_never_reaches_the_agent()   // Type "rm -rf": error; outbox.pane is empty
async fn a_batch_stops_at_the_first_refused_key()
    // board has the keys; Press "j <C-\\> j": error; the cursor moved one row, not two
async fn run_cannot_open_or_close_a_pane()               // Run "Go to the agent working on this issue": error
async fn the_control_channel_cannot_send_the_notes_while_a_pane_is_open()
    // one note; Press "<C-s>": error and the note is kept; Run "Send notes to your agent": the same
async fn with_no_pane_the_control_channel_sends_the_notes()
async fn the_hands_are_the_keyboards_again_after_a_command()
    // after a refused command and after an accepted one: app.hands == Hands::Keyboard, control_refused is false
async fn the_screen_names_the_issue_and_hides_the_pane()
    // the pane's screen holds "secret", its title "✳ Claude Code"; Command::Screen:
    // no line has "secret" or "Claude Code"; one line has
    // "ENG-42: an agent's terminal, shown only to the person at the keyboard";
    // screen["pane"] == "ENG-42"; the board's rows are still there
async fn the_report_says_the_pane_has_the_keys()         // screen["focus"] == "agent_pane"; screen["keys"] is empty
async fn an_overlay_over_the_pane_is_read_whole()
    // pane open with "secret"; the help overlay open over it; Command::Screen: every line of the help is whole,
    // no line has "secret"
async fn a_key_from_the_control_channel_is_not_swallowed_after_an_exit()
    // pane had the keys; Exited just now (the guard is set); Press "j": the cursor moved one row
async fn a_headless_instance_refuses_g_w_on_a_hosted_agent()
    // hold_external; Press "gw": error KEYBOARD_ONLY, nothing held
```

- [ ] **Step 2: Run** `cargo test runtime`; expect failure.
- [ ] **Step 3: Implement.** `ScreenReport::markdown` gains `- Pane: ENG-42` after `- Issue:`.
- [ ] **Step 4: Run** both verifies; expect PASS.
- [ ] **Step 5: Commit** as `feat(control): keep an agent's terminal to the person at the keyboard`.

---

### Task 10: Paste

Moved here from plan 3 (see the head of this plan).

**Files:**
- Modify: `src/main.rs:395-440` (`TerminalGuard`), `src/interface/tui/event.rs:36-70`, `src/core/entity/pane.rs`, `src/infra/agent_host/pane.rs`, `src/interface/tui/app/pane.rs`

**Interfaces:**
- Consumes: `ghostty_vt::paste::encode(data: &mut [u8], bracketed: bool, buf: &mut [u8]) -> Result<usize>` (crate `src/paste.rs:71`; it has no `encode_to_vec`, and answers `Error::OutOfSpace { required }` when `buf` is too small), `Mode::BRACKETED_PASTE`; crossterm `EnableBracketedPaste`, `DisableBracketedPaste`, `Event::Paste(String)`; the largest `Frame::Input` the protocol takes (read `protocol.rs`).
- Produces: `PaneCommand::Paste(String)`; `App::paste(&mut self, text: String)`.

**The rules** (the spec's "Paste"):

- `TerminalGuard` turns bracketed paste on in `enter` and `resume`, and off in `suspend` and when it is dropped, beside the mouse.
- `event::handle` gives `Event::Paste(text)` to `app.paste(text)`. The control channel has no paste, so `Hands` is not asked.
- The pane has the keys, phase `Open`: `PaneCommand::Paste(text)`. Phase `Opening`, or before `pane_guard`: dropped.
- The board has the keys and a text field is in front (`InputMode` is not `Normal`): the text is typed into it, each character as the key press it is today, a line break as `Enter`. No text field: nothing happens. (Today a paste on the board runs its letters as bindings; the spec ends that.)
- The engine, on `Paste`: dropped once `exited`. Otherwise `paste::encode` with `term.mode(Mode::BRACKETED_PASTE)?`, into a buffer grown to `required` when the first try is too small, sent as `Frame::Input`, in pieces no larger than the protocol's limit. An agent that does not take bracketed paste gets the lines as typed, as in any terminal.

- [ ] **Step 1: Write the failing tests.** Engine (`agent_host::pane`):

```rust
fn a_paste_is_wrapped_for_an_agent_that_takes_bracketed_paste()
    // `printf '\033[?2004h'; cat -v`: Paste("a\nb") -> the screen has "^[[200~a" and "b^[[201~"
fn a_paste_is_typed_for_an_agent_that_does_not()      // `cat -v`: Paste("a\nb") -> "a" and "b" on two lines, no "200~"
fn a_paste_larger_than_one_frame_arrives_whole()      // 200,000 characters into `wc -c` ended by Ctrl+D: the count
fn a_paste_after_the_exit_is_dropped()
```

  App (`app::pane`) and `event.rs`:

```rust
fn a_paste_goes_to_the_agent_when_the_pane_has_the_keys()   // sent() == [Paste("a\nb")]
fn a_paste_while_opening_is_dropped()
fn a_paste_on_the_board_runs_no_binding()                   // Paste("q"): should_quit is false
fn a_paste_into_a_text_field_is_typed_into_it()             // the title field of a new issue holds the text
```

  Runtime, gated: `a_pasted_block_comes_back_on_screen_as_one_paste` (`printf '\033[?2004h'; cat -v`).

- [ ] **Step 2: Run** them; expect compile failure.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** both verifies and the engine tests 5 times in a row; expect PASS.
- [ ] **Step 5: Commit** as `feat(tui): paste into an agent's terminal as one paste`.

---

### Task 11: Docs

**Files:**
- Modify: `docs/keybindings.md:102-116`, `docs/configuration.md:91-98`, `docs/cli.md:39-80` (and its `config` section), `docs/development.md` (the layers and the tests table near `:150`), `AGENTS.md:45-170` (Project Structure)

- [ ] **Step 1: `docs/keybindings.md`.** The `g` `w` row says first: on an issue with an agent linear-tui hosts, its terminal opens in a pane beside the board, `g` `w` again closes it, and the agent keeps running. A new table, "In an agent's pane": `Ctrl+\` moves the keys between the pane and linear-tui (`leave_key` under `[agent]` changes it; it closes the pane when the pane covers the board, under 120 columns); every other key goes to the agent, `Ctrl+C` included; `Shift+PageUp` and `Shift+PageDown` are kept for scrolling; a click gives the keys to the side it lands on. The line about rows says hosted agents mark rows in any terminal. The `Ctrl+c` row says "except in an agent's pane".
- [ ] **Step 2: `docs/configuration.md`.** A `leave_key` row under `[agent]`: default `ctrl+\`, how it is spelled, that it needs Ctrl or Alt or a function key, that a value in the file that does not read as such a key stops linear-tui at launch with an error naming `agent.leave_key`, that `Ctrl+\` is also read as `Ctrl+4` in terminals without the Kitty keyboard protocol, and that it needs a build with the feature to matter.
- [ ] **Step 3: `docs/cli.md`.** Under `tui`: the `- Pane:` line and `pane` in the JSON; `agent_pane` among the values of `- Focus:`; that the pane's area is one line naming the issue; the refusal, word for word, with the list of what is refused (opening, closing, focusing, any key or text while the pane has the keys, sending the notes while a pane is open) and that the command exits non-zero. Under `--headless`: `g w` on a hosted agent is refused like any other key that would open a pane. Under `config`: the `key` kind. In `docs/keybindings.md`, the pane's table also says a paste goes to the agent as one paste, and that a paste on the board goes to the text field in front or nowhere.
- [ ] **Step 4: `docs/development.md` and `AGENTS.md`.** One paragraph on how the pane crosses the layers (plain data in `core/entity/pane.rs`, the engine in `infra/agent_host/pane.rs`, painting in `interface/tui/ui/pane.rs`, `runtime.rs` joins them), and that no ghostty-vt handle leaves the engine's thread. The tests table gains the pane's rows. AGENTS.md's Project Structure names the new files. This is the project's own map, not the user docs of plan 4.
- [ ] **Step 5: Check.** `git diff -U0 -- docs AGENTS.md | grep '^+' | grep -c "$(printf '\342\200\224')"` prints 0: no line added carries the dash this project does not write. `mise run verify` passes.
- [ ] **Step 6: Commit** as `docs(agent): the agent pane, its keys and its setting`.

---

## After the last task

- Both verifies pass; `cargo +1.88 check --locked --all-targets` passes; `pgrep -fl "$TMPDIR"` names no host under a scratch directory (a bare `agent host` pattern would also match the person's own agents, which must be left alone).
- For the person, not for an implementing agent. By hand, from the spec's Testing section, in a build with the feature: paste a block of several lines into Claude Code and see one paste. Claude Code in Apple Terminal, in Ghostty, and inside tmux. Open with `g w`, type, leave with `Ctrl+\` (Apple Terminal reports it as `Ctrl+4`), resize the window through 120 columns both ways, close, quit linear-tui, confirm with `linear-tui agent list` that the agent lives, launch again and `g w`. In a second shell, `linear-tui tui screen` shows the one line and not the agent's text, and `linear-tui tui press gw` fails with the refusal.
- Self-review for Risks, Gaps, Elevation. Known gaps to state in the pull request: the outer terminal's colours are not sent, so an agent that asks for them hears the host's dark default; an exited agent marks no row, so nothing on the board says `g w` can still show it.
- Open the pull request (`Part of UPR-168`, `Closes UPR-173`), with plan 3 filed as its own issue.
