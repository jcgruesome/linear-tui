# Pane Scrollback, Wheel and Notes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In an agent's pane a person reads back what the agent printed (`Shift+PageUp`, `Shift+PageDown`, the wheel), the wheel reaches an agent that tracks the mouse, `Ctrl+S` on the board pastes the notes into the agent unsubmitted, and the row of the issue in the pane follows the agent's state as the pane hears it.

**Architecture:** Scrolling is local to the pane's mirror: the engine moves its own terminal's viewport (`Terminal::scroll_viewport`) and the host, the agent and any other attacher are untouched. Which way a scroll goes (the scrollback, the agent, nowhere) is a rule in the core (`usecase::agent::scroll`), applied by the engine with the terminal's live modes. The modes the app needs (bracketed paste) travel inside `PaneScreen`, and `notes::send` decides from them; the engine checks bracketed paste again at the moment of pasting, and hands the prompt back when it can no longer paste it whole.

**Tech Stack:** Rust (default build MSRV 1.88; feature build 1.96+), `ghostty-vt =0.9.0` (`Terminal::scroll_viewport`, `mouse`, `paste`), ratatui 0.30, crossterm 0.29, tokio (only on the engine's thread).

**Spec:** `docs/superpowers/specs/2026-11-30-embedded-agent-terminal-design.md`. Read "Goals", "State of an agent", "Use cases" ("Send the notes"), "The pane" ("Keys", "Wheel", "Paste"), "The control channel", "Rows" and "Testing" before any task. The two plans before this one, for what exists: `docs/superpowers/plans/2026-12-01-agent-host.md`, `docs/superpowers/plans/2026-12-03-agent-pane.md`.

**This is plan 3 of 4 (UPR-185, part of UPR-168).** Plan 2 left: `Shift+PageUp` and `Shift+PageDown` kept by linear-tui and doing nothing (`src/interface/tui/app/pane.rs:358`); the wheel over the pane doing nothing (`src/interface/tui/app/mouse.rs:167`); `Ctrl+S` sending the notes where it sent them before panes (`src/interface/tui/app/notes.rs:52`). Plan 4 is release binaries and the user docs (README, `docs/agents.md`, troubleshooting).

**What "the agent's state on the rows" leaves to this plan.** The host already reports `Blocked`, `Working`, `Idle` and `Done` by the spec's rules (`src/infra/agent_host/state.rs`, fed in `host.rs:488,529,553,777,922`), the watcher asks every 10 seconds and after `g w` (`watch.rs`, `runtime.rs:468-498`), and rows paint the state (`ui/widgets.rs:20-24`, `render_tests.rs:730`). What is missing: while a pane is open the engine hears every state change at once (`PaneEvent::Status`), but only the pane's own `PaneView::status` takes it, so the row waits up to 10 seconds and can disagree with the pane beside it. Task 6 closes that. (My call: the spec's state rules are built; this is the one place where the row and the pane can say two things.)

## Global Constraints

- **Safety.** Tests and agents never read or write the real config directory or the real state directory: hosts in tests live under the scratch helper (`src/infra/agent_host/scratch.rs`, `support.rs`). Never start the TUI (`cargo run` with no subcommand), and never run `linear-tui config …`, `linear-tui auth …`, `linear-tui agent …` or `linear-tui tui …` against the real config or a running instance. Never kill a process the test did not start: find stubs by the scratch directory (`pgrep -fl "$TMPDIR"`), never by a pattern such as `agent host` or `sh -c`. No test runs a real coding agent: every agent is a `sh -c` stub on a real PTY. Steps marked "for the person" are never run by an implementing agent.
- **The control channel never sends a byte to an agent and never moves the keys into a pane.** The existing boundary tests (`src/runtime.rs`, the `the_control_channel_*`, `a_key_from_the_control_channel_*`, `text_from_the_control_channel_*` and `a_batch_stops_at_the_first_refused_key` tests) keep passing unchanged. For each new action this plan says whether the control channel may run it: scrolling with `Shift+PageUp`/`Shift+PageDown` is refused (it is a key while the pane has the keys, refused by `key_to_pane`); the wheel is not reachable (the control channel has no mouse) and is guarded anyway; pasting the notes into a pane is refused (`send_notes` already refuses with a pane open); the rows following the pane's state is not an action and needs no rule. `Runtime::guarded` undoes anything an action pushes to `outbox.pane`, which stays the second line.
- **Layers** (`tests/architecture.rs`): `src/core` does no I/O and names none of `ghostty_vt`, `portable_pty`, `rustix`, `tokio`, `ratatui`, `crossterm`; `src/interface/tui` names neither `crate::infra` nor `tokio`; `src/infra` names neither `ratatui` nor `crossterm`. `src/infra` may call `crate::core::usecase` (it already does, `dispatch.rs`). `app` does not import `ui`: what both need goes in `src/interface/tui/layout.rs`.
- **No ghostty-vt handle leaves the engine's thread.** The terminal, the render state, the key encoder and the new mouse encoder are made and dropped on it. Only `PaneCommand`, `PaneEvent` and `PaneScreen` cross.
- **Use cases.** A rule about what a user or an agent can do starts in `src/core/usecase/<aggregate>.rs`: the use case's name in bold opening its doc comment, its rules in prose, one test per rule, each test with a `///` sentence and a name that reads as the rule. Every use case is covered by a `linear-tui …` command's `Covers:` line or listed with its reason under "Not from the command line" in `src/interface/cli/mod.rs`, and under "Not end to end" in `tests/e2e/main.rs` when no scenario runs it. `tests/usecase_spec.rs` and `tests/architecture.rs` pass in both builds.
- **Builds.** The default build keeps `rust-version = "1.88"`. The feature `agent-terminal` is Unix only and needs Rust 1.96+. Every new infra item carries `#[cfg(all(unix, feature = "agent-terminal"))]`, written out in full. Core types and everything under `src/interface/` compile in both builds; use the existing `cfg_attr(..., expect/allow(dead_code, reason = ...))` pattern of `src/core/entity/pane.rs` and `src/interface/tui/app/pane.rs` for items only the feature build uses.
- `mise` is not installed: use cargo directly. The crate is a binary: tests run as `cargo test <filter>`, never `--lib`.
- **Fail fast, no fallbacks.** A ghostty call that fails is an error with its reason (`unreadable(..)` in the engine). No retry, no default standing in for a failed read. If the binding lacks something this plan names, stop and report; do not work around it.
- **Never an em dash** in anything written: code, comments, docs, commit messages. Existing em dashes in code you touch stay as they are; add none.
- **Never invent an API.** Every ghostty-vt call below is quoted from `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/ghostty-vt-0.9.0+ghostty-vt.1.0.1/src/`. Read the file before calling it.
- **Commits.** Conventional commits through the `conventional-commit` skill, the message given by HEREDOC (`git commit -m "$(cat <<'EOF' ... EOF)"`), ending with the line `Claude-Session: https://claude.ai/code/session_018VoNhbNsyTuGLxFqLxZ6Ds`. No `Co-Authored-By`.
- **Every task ends with**, in order, all passing:

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
cargo clippy --all-targets --features agent-terminal -- -D warnings
cargo test --features agent-terminal
```

- **Values fixed here** (use them exactly):
  - a turn of the wheel scrolls `3` rows (`WHEEL_ROWS`) (my call: xterm's and Ghostty's default);
  - a page is the pane's rows, as the mirror has them (my call: the spec says "a page"; no overlap row, since the title says how far back the view is);
  - for the mouse encoder a cell is `10` by `20` pixels and a wheel event is placed at its centre (my call: any non-zero size works; whole cells make the position exact);
  - the pane's title while scrolled back ends `· 120 lines back` (`· 1 line back` for one) (my call: the spec is silent, and a person who scrolled must see that the view is not live);
  - refusal, no bracketed paste: `ENG-42's agent does not take a paste whole, so the notes were not sent: their lines would be submitted one by one`;
  - refusal, pane still opening: `ENG-42's terminal is still opening: send the notes once it shows`;
  - status after pasting: `Notes pasted into ENG-42's agent, not submitted: read them, then Enter`;
  - status when the engine could not paste: `ENG-42's agent could not take the notes whole, so they are on the clipboard instead`.

## Review Focus

1. **The agent prints while the person reads back.** The view stays where the person put it; it does not jump to the bottom on every line, and the title's count grows. (Task 2, `the_viewport_stays_put_while_the_agent_prints`; Task 7, `reading_back_stays_put_while_the_agent_prints`.)
2. **The wheel over an agent on its alternate screen** (a full-screen program, Claude Code's own UI included) that does not track the mouse. Nothing happens: no scroll of a screen that has no scrollback, no arrow keys sent. (Task 1, `the_wheel_does_nothing_on_the_alternate_screen_of_an_agent_that_does_not_track_the_mouse`; Task 3, `a_wheel_on_the_alternate_screen_sends_nothing`.)
3. **The agent turns bracketed paste off between the last screen and `Ctrl+S`.** The notes are not typed line by line into it: the engine hands them back and they go to the clipboard, with the status saying so. (Task 5, `a_prompt_for_an_agent_that_stopped_taking_a_paste_whole_comes_back`, `notes_the_engine_hands_back_go_to_the_clipboard`.)
4. **Scrolled back, then the pane is resized or the agent exits.** No panic, no stale count in the title, and a key afterwards returns to the bottom; after the exit the wheel still reads back while the host lingers. (Task 2, `a_resize_while_scrolled_back_keeps_the_pane_readable`; Task 3, `after_the_exit_the_wheel_still_reads_back`.)
5. **Scrolling past either end.** Many `Shift+PageUp` presses stop at the top of the scrollback, with the count equal to the scrollback's rows; `Shift+PageDown` at the bottom does nothing and sends nothing. (Task 2, `scrolling_stops_at_the_top_and_the_bottom`.)

Also pinned: the wheel over the pane's title row (Task 4, `the_wheel_over_the_title_row_is_placed_on_the_top_row`); the wheel while the pane is opening or lost (Task 4).

---

## File Structure

| File | Responsibility |
|---|---|
| `src/core/entity/pane.rs` | `PaneModes`; `PaneScreen::{modes, scrolled_back}`; `PaneCommand::{Page, Wheel, Prompt}`; `PaneEvent::PromptNotPasted` |
| `src/core/usecase/agent.rs` | `scroll` (**Read back what an agent printed**), `Scrolling`, `Scrolled`, `WHEEL_ROWS` |
| `src/core/usecase/notes.rs`, `src/core/usecase/mod.rs` | `send` gains the pane; `PaneTarget`, `PaneState`, `Delivery::Pane`; two refusals |
| `src/infra/agent_host/mouse.rs` (new, gated) | `WheelEncoder`: a wheel turn to bytes for an agent that tracks the mouse |
| `src/infra/agent_host/pane.rs` | the reader fills modes and how far back; the engine scrolls, returns to the bottom, encodes the wheel, pastes a prompt |
| `src/interface/tui/layout.rs` | `first_row`, moved from `ui/pane.rs` so `app` and `ui` place rows alike |
| `src/interface/tui/app/{pane,mouse,notes,agents}.rs` | the keys and the wheel to the engine; notes into the pane; the row follows the pane's state |
| `src/interface/tui/ui/pane.rs` | the title says how far back |
| `src/runtime.rs` | end-to-end tests only (the wiring carries the new commands as it is) |
| `src/interface/cli/mod.rs`, `tests/e2e/main.rs` | `agent::scroll` listed with its reason |
| `docs/keybindings.md`, `docs/cli.md`, `docs/development.md`, `AGENTS.md` | what changed |

---

### Task 1: The scroll rule and the values it needs

**Files:**
- Modify: `src/core/entity/pane.rs:57-77,335-373`, `src/core/usecase/agent.rs` (module summary at `:1-8`, new items after `jump`), `src/interface/cli/mod.rs:42`, `tests/e2e/main.rs:22-23`
- Modify (exhaustive matches the new variants break): `src/infra/agent_host/pane.rs:386-393` (`closed` drops them like the others), `src/infra/agent_host/pane.rs:458` (the engine's `match`: `Page`, `Wheel`, `Prompt` arms that do nothing yet, each with a comment naming the task that fills it)

**Interfaces:**
- Consumes: `PaneScreen`, `PaneCommand`, `PaneEvent` (`src/core/entity/pane.rs`).
- Produces, in `core::entity`:

```rust
/// The terminal modes of an agent that decide where a paste or the wheel goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaneModes {
    pub bracketed_paste: bool,   // mode 2004
    pub mouse_tracking: bool,    // any of modes 9, 1000, 1002, 1003
    pub alternate_screen: bool,  // the alternate screen is the active one
}

// PaneScreen gains (Default keeps both zero):
pub modes: PaneModes,
/// How many rows the view is above the bottom of the scrollback; 0 when live.
pub scrolled_back: usize,

// PaneCommand gains:
/// `Shift+PageUp` (`up`) or `Shift+PageDown`.
Page { up: bool },
/// A turn of the wheel over the agent's cell at `col`, `row` (of the screen, not the frame).
Wheel { up: bool, col: u16, row: u16 },
/// The notes' prompt, pasted only as one bracketed paste.
Prompt(String),

// PaneEvent gains:
/// The engine could not paste a `Prompt` whole: its text, given back.
PromptNotPasted(String),
```

- Produces, in `core::usecase::agent`:

```rust
pub const WHEEL_ROWS: isize = 3;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scrolling { Wheel { up: bool }, Page { up: bool } }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scrolled {
    /// Encode it for the agent, which tracks the mouse.
    ToAgent,
    /// Move the pane's view by this many rows; up is negative.
    Scrollback(isize),
    Nothing,
}
pub fn scroll(how: Scrolling, modes: PaneModes, exited: bool, page: u16) -> Scrolled;
```

**The rules of `scroll`** (its doc comment, opened by `/// **Read back what an agent printed** (`Shift+PageUp`, `Shift+PageDown`, the wheel over its pane).`):

1. The wheel goes to an agent that tracks the mouse, on either screen: `ToAgent`.
2. Otherwise the wheel scrolls the pane's scrollback by `WHEEL_ROWS`: `Scrollback(-3)` up, `Scrollback(3)` down.
3. The alternate screen has no scrollback: the wheel there does nothing unless the agent tracks the mouse, and a page key does nothing.
4. A page key scrolls by a page, whatever the agent tracks: the keys are linear-tui's (`Scrollback(-(page as isize))` up).
5. An agent that has exited takes nothing: the wheel scrolls its scrollback, or does nothing on the alternate screen. (My call: reading an exited agent's last words is the point of keeping its screen.)
6. Anything sent to the agent (a key, a paste, the wheel) returns the view to the bottom. This rule is the engine's to carry out; the doc comment names its test, `a_key_returns_the_view_to_the_bottom` (Task 2).

Not a pane rule of the spec but recorded in the doc comment: the spec's "any key returns to the bottom" is taken as "anything sent to the agent", since a paste or a wheel turn sent while scrolled back would otherwise land unseen (my call).

- [ ] **Step 1: Write the failing tests** in `usecase/agent.rs`, with a helper `modes(mouse: bool, alternate: bool) -> PaneModes`:

```rust
/// The wheel goes to an agent that tracks the mouse.
fn the_wheel_goes_to_an_agent_that_tracks_the_mouse()
    // scroll(Wheel { up: true }, modes(true, false), false, 30) == ToAgent; modes(true, true) too
/// Otherwise the wheel scrolls the pane's scrollback by three rows.
fn otherwise_the_wheel_scrolls_the_scrollback_three_rows()
    // up: Scrollback(-3); down: Scrollback(3)
/// The wheel does nothing on the alternate screen of an agent that does not track the mouse.
fn the_wheel_does_nothing_on_the_alternate_screen_of_an_agent_that_does_not_track_the_mouse()
/// A page key scrolls by a page, even when the agent tracks the mouse.
fn a_page_key_scrolls_by_a_page_whatever_the_agent_tracks()
    // Page { up: true }, page 28: Scrollback(-28) with modes(false, false) and modes(true, false); down: Scrollback(28)
/// A page key does nothing on the alternate screen.
fn a_page_key_does_nothing_on_the_alternate_screen()
/// An agent that has exited takes no wheel: its scrollback scrolls instead.
fn an_exited_agent_takes_no_wheel_and_its_scrollback_scrolls()
    // exited true, modes(true, false): Scrollback(-3); modes(true, true): Nothing
```

  In `entity/pane.rs`: `a_screen_is_live_by_default` (`PaneScreen::default().scrolled_back == 0` and `modes == PaneModes::default()`).

- [ ] **Step 2: Run** `cargo test usecase::agent` and `cargo test entity::pane`; expect compile failure.
- [ ] **Step 3: Implement.** The entities; `scroll` with the rules above in prose; the module's `//!` summary links `[`scroll`]`. Every place that builds a `PaneScreen` by struct literal (find them with `grep -rn "PaneScreen {" src`) gains `..PaneScreen::default()` or the two fields. In `src/interface/cli/mod.rs` add the line `` - `agent::scroll`: reading back an agent's terminal in a pane of the TUI; the command line has no pane `` under "Not from the command line". In `tests/e2e/main.rs` add `agent::scroll` to the `agent::start …` line of "Not end to end".
- [ ] **Step 4: Run** the six verification commands; expect PASS, `usecase_spec` and `architecture` included.
- [ ] **Step 5: Commit** as `feat(agent): the rule for reading back an agent's terminal`.

---

### Task 2: The engine scrolls its mirror

**Files:**
- Modify: `src/infra/agent_host/pane.rs` (`Reader::read_viewport` `:68-104`, `Mirror::new` `:420-447`, `Mirror::serve` `:449-504`)

**Interfaces:**
- Consumes: `scroll`, `Scrolling`, `Scrolled`, `PaneModes`, `PaneCommand::Page` (Task 1); `SCROLLBACK` (`src/infra/agent_host/mod.rs:91`). From ghostty-vt, quoted:
  - `pub fn scroll_viewport(&mut self, scroll: ScrollViewport)` (`terminal.rs:330`), with `pub enum ScrollViewport { Top, Bottom, Delta(isize), Row(usize) }` (`terminal.rs:1414`, "up is negative");
  - `pub fn is_viewport_active(&self) -> Result<bool>` (`:590`);
  - `pub fn scrollbar(&self) -> Result<Scrollbar>` (`:585`), `Scrollbar` being `TerminalScrollbar { total: u64, offset: u64, len: u64 }` (sys `bindings.rs:2590`); "may be expensive", so call it only when `is_viewport_active()` is false;
  - `pub fn scrollback_rows(&self) -> Result<usize>` (`:645`), `pub fn rows(&self) -> Result<u16>` (`:534`);
  - `pub fn active_screen(&self) -> Result<Screen>` (`:594`), `screen::Screen::{Primary, Alternate}` (`screen.rs:22`);
  - `pub fn is_mouse_tracking(&self) -> Result<bool>` (`:602`); `mode(Mode::BRACKETED_PASTE)` (`:411`, `:1521`);
  - `pub fn set_scrollback_max_bytes(&mut self, max: Option<usize>) -> Result<&mut Self>` (`:755`), `scrollback_max_bytes(&self) -> Result<Option<usize>>` (`:763`).
- Produces: `fn modes(term: &Terminal) -> Result<PaneModes>` and `fn scrolled_back(term: &Terminal) -> Result<usize>` (private, in `pane.rs`); `Reader::read` fills both fields.

**How it is built.**

- `Reader::read_viewport` sets `modes` and `scrolled_back` (`0` when `is_viewport_active()`, else `total - offset - len` of `scrollbar()`, saturating).
- `Mirror::new`, right after the decode: `term.set_scrollback_max_bytes(Some(SCROLLBACK))`, so the mirror keeps what the host keeps whatever the snapshot carried (my call: explicit over whatever the decoder defaults to).
- `PaneCommand::Page { up }`: `scroll(Scrolling::Page { up }, modes(&term)?, self.exited, term.rows()?)`; `Scrollback(rows)` is `scroll_viewport(ScrollViewport::Delta(rows))` then `show(now)`; `Nothing` does nothing. Accepted after the exit (the mirror lingers with the host).
- **Back to the bottom.** Before a `Key` or `Paste` is encoded and sent, when `!is_viewport_active()`: `scroll_viewport(ScrollViewport::Bottom)` and `show(now)`. A key dropped because the agent has exited does not move the view.
- Every ghostty error here goes through `unreadable`, and ends the pane as any other unreadable screen does.

- [ ] **Step 1: Settle what the source leaves open.** Two behaviours are not stated in the binding. Write these tests first, alone, in `pane.rs`'s tests, and run them:

```rust
#[test] fn a_decoded_mirror_has_the_hosts_scrollback() {
    let mut host = sized(20, 5);
    for n in 0..50 { host.vt_write(format!("line {n}\r\n").as_bytes()); }
    let mirror = snapshot::Decoder::from_slice(&snapshot::encode(&host).unwrap()).decode().unwrap();
    assert_eq!(mirror.scrollback_rows().unwrap(), host.scrollback_rows().unwrap());
    assert!(mirror.scrollback_rows().unwrap() > 0);
}
#[test] fn the_viewport_stays_put_while_the_agent_prints() {
    let mut term = sized(20, 5);
    for n in 0..50 { term.vt_write(format!("line {n}\r\n").as_bytes()); }
    term.scroll_viewport(ScrollViewport::Delta(-10));
    let before = read_screen(&mut term);   // a Reader over `term`
    term.vt_write(b"more\r\nmore\r\n");
    let after = read_screen(&mut term);
    assert_eq!(text(&before), text(&after));
    assert_eq!(after.scrolled_back, before.scrolled_back + 2);
}
```

  Both pass: go on. The first fails: stop and report (reading back an agent opened after it printed would be impossible). The second fails because the view follows the output: stop and report, with the two screens; do not pin the view by hand.

- [ ] **Step 2: Write the remaining failing tests.** Without a host:

```rust
fn a_screen_says_how_far_back_it_is()
    // 50 lines into 20 by 5; Delta(-10): read().scrolled_back == 10; Bottom: 0
fn a_screen_carries_the_modes_that_route_a_paste_and_the_wheel()
    // fed "\x1b[?2004h\x1b[?1000h\x1b[?1049h": modes == PaneModes { bracketed_paste: true, mouse_tracking: true, alternate_screen: true }
    // then "\x1b[?2004l\x1b[?1000l\x1b[?1049l": PaneModes::default()
fn a_mirror_keeps_as_much_scrollback_as_the_host()
    // after Mirror::new's setting: scrollback_max_bytes() == Some(SCROLLBACK)  (test the helper that applies it)
```

  The engine, against stub agents (the helpers `opened`, `until`, `typed` of the existing tests; a script `seq 1 200; cat` at 80 by 24):

```rust
fn shift_page_up_shows_what_scrolled_off()
    // Page { up: true }: a screen whose text has "170" and not "200", and scrolled_back == 24 (one page of the 24 rows)
fn scrolling_stops_at_the_top_and_the_bottom()
    // 20 x Page { up: true }: scrolled_back == the scrollback's rows (no error, no Lost), text has "1"; 20 x Page { up: false }: 0;
    // one more Page { up: false }: no Lost, still 0
fn a_key_returns_the_view_to_the_bottom()
    // Page { up: true }; then key 'x': a screen with scrolled_back == 0 and "x" on it
fn a_paste_returns_the_view_to_the_bottom()
fn reading_back_works_on_an_agent_opened_after_it_printed()
    // the stub prints 200 lines before the open; Page { up: true } after Opened shows "170"
fn a_page_on_the_alternate_screen_does_nothing()
    // `printf '\033[?1049h'; seq 1 200; cat`: Page { up: true }: every screen after has scrolled_back == 0
fn a_resize_while_scrolled_back_keeps_the_pane_readable()
    // Page { up: true }; Resize 60 by 20: a screen of 60 by 20 arrives, no Lost; key 'x' then gives scrolled_back == 0
fn after_the_exit_a_page_key_still_reads_back()
    // `seq 1 200` (exits): after Exited, Page { up: true }: a screen with scrolled_back > 0, no Lost
```

  Where a test reads a count that depends on how ghostty counts a trailing cursor row, assert the relation (`> 0`, equal to `scrollback_rows` read through a second `Page` beyond the top), not a guessed figure; the figures above are the expected ones, and a different one is reported, not patched over.

- [ ] **Step 3: Run** `cargo test --features agent-terminal agent_host::pane`; expect failure.
- [ ] **Step 4: Implement** as described.
- [ ] **Step 5: Run** the six verification commands, then the engine tests 5 times in a row (`for i in 1 2 3 4 5; do cargo test --features agent-terminal agent_host::pane || break; done`); every run passes. `pgrep -fl "$TMPDIR"` names no stub left behind.
- [ ] **Step 6: Commit** as `feat(agent): read back an agent's terminal in its pane's engine`.

---

### Task 3: The wheel, to the scrollback or to the agent

**Files:**
- Create: `src/infra/agent_host/mouse.rs` (gated)
- Modify: `src/infra/agent_host/mod.rs:34` (declare `mod mouse;` under the gate), `src/infra/agent_host/pane.rs` (`Mirror` gains the encoder; the `Wheel` arm)

**Interfaces:**
- Consumes: `scroll`, `Scrolled::ToAgent`, `PaneCommand::Wheel` (Task 1); the bottom rule and `modes` (Task 2). From ghostty-vt, quoted (`mouse.rs`):
  - `Encoder::new() -> Result<Self>` (`:38`), `encode_to_vec(&mut self, event: &Event, vec: &mut Vec<u8>) -> Result<()>` (`:61`), `set_options_from_terminal(&mut self, terminal: &Terminal) -> &mut Self` (`:113`, "sets tracking mode and output format ... It does not modify size"), `set_size(&mut self, value: EncoderSize) -> &mut Self` (`:136`);
  - `Event::new() -> Result<Self>` (`:179`), `set_action(&mut self, action: Action)` (`:187`), `set_button(&mut self, button: Option<Button>)` (`:203`), `set_position(&mut self, pos: Position)` (`:243`, "surface-space pixels"), with `Position` = `MousePosition { x: f32, y: f32 }`;
  - `EncoderSize { screen_width, screen_height, cell_width, cell_height, padding_top, padding_bottom, padding_right, padding_left }` (all `u32`, `:296`); `Action::Press` (`:335`); `Button::Four`, `Button::Five` (`:349`).
- Produces:

```rust
// infra/agent_host/mouse.rs
pub struct WheelEncoder { /* mouse::Encoder, mouse::Event */ }
impl WheelEncoder {
    pub fn new() -> anyhow::Result<Self>;
    /// The bytes a wheel turn at the cell `col`, `row` sends to a program in
    /// `term`'s mouse modes. Empty when the program tracks no mouse.
    pub fn encode(&mut self, term: &Terminal, up: bool, col: u16, row: u16) -> anyhow::Result<Vec<u8>>;
}
```

**How it is built.** Each `encode`: `set_options_from_terminal(term)`; `set_size` with `cell_width: 10, cell_height: 20`, `screen_width: cols * 10`, `screen_height: rows * 20` (from `term.cols()`, `term.rows()`), padding 0; the event `set_action(Action::Press)`, `set_button(Some(Button::Four))` up or `Five` down, `set_position(Position { x: col * 10 + 5, y: row * 20 + 10 })` (as `f32`); `encode_to_vec` into a fresh `Vec`. No modifiers are set (my call: crossterm reports them, but no agent the spec names reads a modified wheel, and `App::wheel` does not carry them).

In the engine, `PaneCommand::Wheel { up, col, row }`: `scroll(Scrolling::Wheel { up }, modes(&term)?, self.exited, term.rows()?)`. `ToAgent`: back to the bottom as for a key, then `encode`, then `Frame::Input` when not empty. `Scrollback(rows)`: as for a page. `Nothing`: nothing.

- [ ] **Step 1: Settle the bytes.** The encoder's output for a wheel is not documented in the binding. Write and run first:

```rust
#[test] fn a_wheel_turn_is_encoded_as_buttons_4_and_5() {
    let mut wheel = WheelEncoder::new().unwrap();
    let sgr = fed(b"\x1b[?1000h\x1b[?1006h");             // a terminal that has read these bytes
    assert_eq!(wheel.encode(&sgr, true, 0, 0).unwrap(), b"\x1b[<64;1;1M");
    assert_eq!(wheel.encode(&sgr, false, 4, 2).unwrap(), b"\x1b[<65;5;3M");
    let x10 = fed(b"\x1b[?1000h");
    assert_eq!(wheel.encode(&x10, true, 0, 0).unwrap(), b"\x1b[M`!!");
    assert!(wheel.encode(&fed(b""), true, 0, 0).unwrap().is_empty());
}
```

  These are xterm's documented bytes (button 4 is 64, button 5 is 65; X10 adds 32 to each value). Another output: stop and report the bytes; do not change the expectation.

- [ ] **Step 2: Write the failing engine tests:**

```rust
fn a_wheel_reaches_an_agent_that_tracks_the_mouse()
    // `printf '\033[?1000h\033[?1006h'; cat -v`: Wheel { up: true, col: 0, row: 0 } -> a screen with "^[[<64;1;1M"
fn a_wheel_scrolls_the_scrollback_of_an_agent_that_does_not()
    // `seq 1 200; cat`: Wheel { up: true, .. } -> scrolled_back == 3, nothing typed to `cat` (no "^[" on screen)
fn a_wheel_on_the_alternate_screen_sends_nothing()
    // `printf '\033[?1049h'; cat -v`: Wheel up; then key 'x': the screen has "x" and no "^["
fn after_the_exit_the_wheel_still_reads_back()
    // `printf '\033[?1000h'; seq 1 200` (exits): after Exited, Wheel up -> scrolled_back == 3, no Lost
fn a_wheel_sent_to_the_agent_returns_the_view_to_the_bottom()
    // `seq 1 200; printf '\033[?1000h'; cat -v`: Page up (scrolled_back > 0), then Wheel down -> scrolled_back == 0
```

- [ ] **Step 3: Run** `cargo test --features agent-terminal agent_host`; expect failure.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** the six verification commands and the engine tests 5 times in a row; every run passes.
- [ ] **Step 6: Commit** as `feat(agent): the wheel over an agent's pane`.

---

### Task 4: The keys and the wheel in the app, and the title

**Files:**
- Modify: `src/interface/tui/layout.rs` (gains `first_row`), `src/interface/tui/ui/pane.rs:81-83,119-132` (uses `layout::first_row`; the title), `src/interface/tui/app/pane.rs:338-368` (`key_to_pane`) and its tests `:815-826,862-871`, `src/interface/tui/app/mouse.rs:142-176` (`wheel`), `docs/keybindings.md:119-170`

**Interfaces:**
- Consumes: `PaneCommand::{Page, Wheel}`, `PaneScreen::scrolled_back` (Task 1); `PaneView`, `PanePhase`, `refuse_control`, `pane_has_keys` (`app/pane.rs`); `frame.pane_area`, `frame.pane_inner`.
- Produces:

```rust
// interface/tui/layout.rs (moved from ui/pane.rs, same body)
/// The first row of a screen of `screen_rows` shown in `area_rows`: its bottom rows when taller.
pub fn first_row(screen_rows: u16, area_rows: u16) -> u16;

// interface/tui/app/pane.rs
impl App {
    /// The wheel over the pane, at frame cell `x`, `y`.
    pub(super) fn wheel_over_pane(&mut self, x: u16, y: u16, up: bool);
}
```

**The rules.**

- `key_to_pane`: `Shift+PageUp` and `Shift+PageDown` (`PaneKey::scrolls`) push `PaneCommand::Page { up }` in phase `Open`, and are dropped while opening. The control channel is refused first, as for every key (unchanged line `:344`).
- `App::wheel`: the branch that did nothing for the pane (`mouse.rs:167`) becomes: over `frame.pane_area`, `wheel_over_pane(x, y, delta < 0)`; anywhere else while the pane covers the board, nothing (unchanged). The overlay branches above it stay first, so a popup or the help still takes the wheel.
- `wheel_over_pane`: refused for the control channel (`refuse_control`), though it has no mouse today (my call, as for a click: the guard is where the action is taken). In phase `Open` or `Exited`, push `PaneCommand::Wheel { up, col, row }` with `col = x - pane_inner.x` and `row = y - pane_inner.y + first_row(screen.rows, pane_inner.height)`, each clamped into the screen (`col < screen.cols`, `row < screen.rows`); a pointer on the title row or the left border is clamped onto the nearest cell (my call: the whole pane scrolls, not only its cells). In `Opening` and `Lost`, nothing: no mirror to scroll. The wheel never moves the keys (my call: the spec gives focus to a click, not to the wheel).
- `ui::pane::title`: phase `Open` or `Exited` with `screen.scrolled_back > 0` appends `120 lines back` (or `1 line back`) as the last part, after `exited` when both.

- [ ] **Step 1: Write the failing tests.** Replace `shift_page_up_and_down_stay_with_linear_tui_and_do_nothing` and `the_wheel_over_the_pane_does_not_scroll_the_board` (their rules change). In `app/pane.rs`, with the existing helpers (`app`, `opened`, `press`, `sent`, `leave`, `keys`) and a helper `screen_of(rows: u16)` giving the pane a screen of 86 by `rows`:

```rust
/// Shift+PageUp and Shift+PageDown scroll the pane, and run no binding.
fn shift_page_up_and_down_scroll_the_pane()
    // sent() == [Page { up: true }, Page { up: false }]; keys Pane; selected_index unchanged
/// While the pane opens, the scroll keys are dropped.
fn the_scroll_keys_are_dropped_while_opening()
/// The wheel over the pane scrolls it, and the board stays where it was.
fn the_wheel_over_the_pane_scrolls_it_not_the_board()
    // board has the keys; screen_of(38); wheel(150, 20, -1): sent() == [Wheel { up: true, col: 150 - pane_inner.x, row: 20 - pane_inner.y }] (the frame's `pane_inner`);
    // selected_index unchanged; keys still Board; wheel(30, 4, 1) still moves the board's cursor
/// A screen taller than the pane is placed as it is painted, by its bottom rows.
fn the_wheel_is_placed_on_the_screen_as_it_is_painted()
    // screen_of(48) in a 38-row inner: wheel at inner row 0 sends row 10
/// The wheel over the title row is placed on the top row.
fn the_wheel_over_the_title_row_is_placed_on_the_top_row()   // y == pane_area.y: row == first_row
/// The wheel over a pane that is opening, or whose connection is gone, does nothing.
fn the_wheel_over_an_opening_or_lost_pane_does_nothing()
/// The wheel over an exited pane still reads back.
fn the_wheel_over_an_exited_pane_still_reads_back()            // after Exited: sent() has one Wheel
/// The wheel does not give the pane the keys.
fn the_wheel_does_not_move_the_keys()
/// An overlay over the pane takes the wheel.
fn an_overlay_over_the_pane_takes_the_wheel()                  // help open: wheel over the pane scrolls the help, sent() empty
```

  In `runtime.rs`, both builds, beside the control channel tests: `the_control_channel_cannot_scroll_a_pane` (pane has the keys; `Press "<S-PageUp>"`: error `KEYBOARD_ONLY`, `outbox.pane` empty). In `ui/pane.rs`:

```rust
fn a_pane_scrolled_back_says_how_far()         // scrolled_back 120: title ends "· 120 lines back"; 1: "· 1 line back"
fn a_live_pane_says_nothing_of_scrolling()     // scrolled_back 0: title as before
fn an_exited_pane_scrolled_back_says_both()    // "ENG-42 · ✳ Claude Code · exited · 3 lines back"
```

  In `layout.rs`: `the_first_row_shows_the_bottom_of_a_taller_screen` (`first_row(48, 38) == 10`, `first_row(20, 38) == 0`).

- [ ] **Step 2: Run** `cargo test app::pane`, `cargo test ui::pane`, `cargo test layout`; expect failure.
- [ ] **Step 3: Implement.** Then `docs/keybindings.md`, "In an agent's pane": the `Shift+PageUp`, `Shift+PageDown` row says they scroll the pane's scrollback by a page, and a row for the wheel: over the pane it scrolls the scrollback by 3 rows, or goes to the agent when the agent tracks the mouse; on an agent's full-screen (alternate) screen it does nothing unless the agent tracks the mouse; it works over an exited pane while its last screen is kept; it never moves the keys; the title says how many lines back the view is, and anything typed or pasted to the agent returns to the bottom. Remove "which is not built yet".
- [ ] **Step 4: Run** the six verification commands.
- [ ] **Step 5: Commit** as `feat(tui): scroll an agent's pane with Shift+PageUp, Shift+PageDown and the wheel`.

---

### Task 5: The notes into the pane

**Files:**
- Modify: `src/core/usecase/notes.rs:1-96` and its tests, `src/core/usecase/mod.rs:262-265` (two refusals), `src/infra/agent_host/pane.rs` (the `Prompt` arm), `src/interface/tui/app/notes.rs:50-68` and its tests, `src/interface/tui/app/pane.rs:177-215` (`pane_event`), `docs/keybindings.md:111`

**Interfaces:**
- Consumes: `PaneScreen::modes`, `PaneCommand::Prompt`, `PaneEvent::PromptNotPasted` (Task 1); `encode_paste(text, true)`, `input_frames`, `INPUT_MAX` (`pane.rs:159-194`); back to the bottom (Task 2); `PaneView`, `PanePhase`, `give_pane_the_keys` (`app/pane.rs:500`); `Handoff::Prompt`, `salvage` (`notes.rs:108`).
- Produces, in `core::usecase::notes`:

```rust
/// The agent's pane that is open, as the notes see it.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneTarget { pub identifier: String, pub state: PaneState }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneState { Opening, Open { bracketed_paste: bool }, Ended }

pub enum Delivery { Herdr(Request), Clipboard(String), /** Paste into the agent's pane, unsubmitted. */ Pane(String) }

pub fn send(notes: &mut Notes, view: String, herdr: bool, pane: Option<&PaneTarget>) -> Result<Delivery, Refusal>;
```

- Produces, in `Refusal`: `NoBracketedPaste(String)` and `PaneOpening(String)`, with the words of Global Constraints.

**The rules of `send`, in order** (its doc comment):

1. No notes: `Err(NoNotes)`, as today.
2. A pane opening: `Err(PaneOpening(identifier))`; the notes are kept. (My call: the agent's modes are not known yet.)
3. A pane open on an agent that takes bracketed paste: `Delivery::Pane(prompt text)`; the notes are gone. The prompt is pasted, not submitted.
4. A pane open on an agent that does not: `Err(NoBracketedPaste(identifier))`; the notes are kept, since its lines would be submitted one by one.
5. A pane whose agent has exited or whose connection is gone, or no pane: as today (herdr inside herdr, the clipboard elsewhere). (My call: an ended agent takes nothing, and the clipboard keeps the notes.)

**The app.** `send_notes` keeps its control channel refusal first (unchanged: with a pane open, the control channel is refused). It builds the `PaneTarget` from `self.pane` (`Opening` from `PanePhase::Opening`; `Open { bracketed_paste: screen.modes.bracketed_paste }` from `Open`; `Ended` otherwise). `Delivery::Pane(text)`: push `PaneCommand::Prompt(text)`, give the pane the keys (my call: the next thing the person does is read and press Enter, which must reach the agent), and the status `Notes pasted into ENG-42's agent, not submitted: read them, then Enter`. The two new refusals go to the status line as their words alone; only `NoNotes` keeps its existing suffix about `n` and `N`.

**The engine and the event.** `PaneCommand::Prompt(text)`: when the agent has exited, or `term.mode(Mode::BRACKETED_PASTE)` is false now, `tell(PaneEvent::PromptNotPasted(text))` and send nothing. Otherwise back to the bottom, `encode_paste(text, true)`, and the frames as for a paste. `pane_event(PromptNotPasted(text))`: `outbox.clipboard = Some(text)` and the status `ENG-42's agent could not take the notes whole, so they are on the clipboard instead`, in any phase, with or without a pane (the text must not be lost: with no pane, the identifier is left out of the words: `The agent could not take the notes whole, so they are on the clipboard instead`).

- [ ] **Step 1: Write the failing tests.** In `usecase/notes.rs` (existing tests move to `send(.., None)`), with a helper `pane(state) -> PaneTarget` on `ENG-42`:

```rust
/// With a pane open on an agent that takes a paste whole, the notes are pasted into it, and are gone.
fn with_a_pane_open_the_notes_are_pasted_into_its_agent()
    // send(&mut two_notes, "Views", false, Some(&pane(Open { bracketed_paste: true }))) is Ok(Pane(text)), text has "**ENG-42**"; notes empty
/// The pane comes before herdr: inside herdr too, the agent in the pane gets the notes.
fn the_pane_comes_before_herdr()                               // herdr true -> Ok(Pane(_))
/// An agent that does not take a paste whole is not sent the notes, and they are kept.
fn an_agent_that_does_not_take_a_paste_whole_is_not_sent_the_notes()
    // Err(NoBracketedPaste("ENG-42")); its text == the words of Global Constraints; notes.len() == 2
/// While the pane opens, the notes wait.
fn while_the_pane_opens_the_notes_wait()                      // Err(PaneOpening("ENG-42")); notes kept
/// A pane whose agent has ended does not take the notes: they go where they go with no pane.
fn a_pane_whose_agent_has_ended_does_not_take_the_notes()     // Ended, herdr false -> Ok(Clipboard(_))
/// With no notes, a pane changes nothing.
fn with_no_notes_a_pane_changes_nothing()                     // empty notes, Open -> Err(NoNotes)
```

  The engine (`agent_host::pane`):

```rust
fn a_prompt_is_pasted_whole_and_not_submitted()
    // `printf '\033[?2004h'; cat -v`: Prompt("a\nb") -> "^[[200~a" and "b^[[201~" on screen
fn a_prompt_for_an_agent_that_stopped_taking_a_paste_whole_comes_back()
    // `cat -v` (no 2004): Prompt("a\nb") -> PromptNotPasted("a\nb"); nothing typed to `cat`
fn a_prompt_after_the_exit_comes_back()
fn a_prompt_returns_the_view_to_the_bottom()
```

  The app (`app/notes.rs` and `app/pane.rs`), with the `app()` of `app/pane.rs` and a note written:

```rust
fn ctrl_s_with_the_board_focused_pastes_the_notes_into_the_pane()
    // opened, bracketed screen, board has the keys; Ctrl+S: sent() == [Prompt(text)], text has the note;
    // the status is the words of Global Constraints; keys Pane; notes empty; clipboard None
fn ctrl_s_tells_why_an_agent_that_does_not_take_a_paste_whole_gets_no_notes()
    // screen.modes.bracketed_paste false: sent() empty, the note kept, status the refusal's words
fn ctrl_s_while_the_pane_opens_keeps_the_notes()
fn ctrl_s_with_an_exited_pane_copies_the_notes()                 // Exited: clipboard Some, sent() empty
fn notes_the_engine_hands_back_go_to_the_clipboard()
    // pane_event(PromptNotPasted("x"), now): clipboard Some("x"), status the words; with app.pane None too
fn ctrl_s_with_the_pane_focused_goes_to_the_agent()              // the pane has the keys: sent() == [Key(Ctrl+s)], notes kept
```

  `the_control_channel_cannot_send_the_notes_while_a_pane_is_open` (`runtime.rs`) passes unchanged.

- [ ] **Step 2: Run** `cargo test notes`, `cargo test app::pane`, `cargo test --features agent-terminal agent_host::pane`; expect failure.
- [ ] **Step 3: Implement.** `docs/keybindings.md`: the `Ctrl+S` row says that with an agent's pane open and the board focused the notes are pasted into the agent, not submitted, and the pane takes the keys; that an agent which does not take a paste whole is not sent them, and why; and that with the pane focused `Ctrl+S` is the agent's. `docs/cli.md` needs no change: the refusal it lists already covers `Ctrl+S` with a pane open.
- [ ] **Step 4: Run** the six verification commands, and the engine tests 5 times in a row.
- [ ] **Step 5: Commit** as `feat(agent): send the notes into an agent's pane`.

---

### Task 6: The row follows the pane's state

**Files:**
- Modify: `src/interface/tui/app/pane.rs:186-193` (`pane_event`), `src/interface/tui/app/agents.rs:14-30`, `src/interface/tui/ui/render_tests.rs` (near `:730`)

**Interfaces:**
- Consumes: `App::{hosted, set_hosted, compose_agents, agent_for, hosted_on}` (`app/agents.rs:9-39`); `PaneEvent::{Status, Exited}`.
- Produces: `fn follow_pane_status(&mut self, identifier: &str, status: AgentStatus)` (private, `app/agents.rs`).

**The rule.** When the pane hears `Status(status)`, and when it hears `Exited` (as `Done`), the entry of `self.hosted` whose identifier is the pane's (any case) takes that status and the rows are composed again, so the row and the pane say the same thing at once. The watcher's next answer replaces the whole list as today: it is the newer word on every other host, and on this one it says what the host said. An entry not in the list is not added (my call: the watcher alone says which hosts exist, and their organisation). Not a use case: it changes no rule of `hosted_rows`, only how soon its input is current.

- [ ] **Step 1: Write the failing tests** in `app/pane.rs`:

```rust
/// The row of the issue in the pane takes the agent's state as soon as the pane hears it.
fn the_row_takes_the_panes_state_at_once()
    // set_hosted(ENG-42 Working); opened; pane_event(Status(Blocked)): agent_for("ENG-42").status == Blocked
/// When the agent in the pane exits, its row is cleared at once.
fn when_the_agent_in_the_pane_exits_its_row_clears()             // Exited: agent_for("ENG-42") is None; hosted_on still Some
/// The watcher's next answer is still the word on the row.
fn the_watchers_next_answer_replaces_the_panes_word()            // after Blocked, set_hosted(ENG-42 Idle): Idle
/// The pane's state does not touch another issue's row.
fn the_panes_state_leaves_other_rows_alone()                     // ENG-51 stays Working
```

  In `render_tests.rs`: `the_row_beside_a_pane_shows_the_state_the_pane_heard` (a pane on ENG-42, `Status(Blocked)`: the row's mark is the `Blocked` glyph `▲`).

- [ ] **Step 2: Run** `cargo test app::pane` and `cargo test render`; expect failure.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the six verification commands.
- [ ] **Step 5: Commit** as `feat(tui): an issue's row follows the state its agent's pane hears`.

---

### Task 7: End to end, and the project's map

**Files:**
- Modify: `src/runtime.rs` (gated tests beside `g_w_opens_the_pane_and_draws_the_agents_screen`), `docs/development.md:140-169`, `AGENTS.md:165-178`

**Interfaces:**
- Consumes: the runtime test helpers `shown(name, script)` and `until(runtime, terminal, what, done)` of plan 2's Task 8; everything above.

- [ ] **Step 1: Write the failing tests** (gated, against stub agents, through `keys::handle_key` and `App::wheel` as the terminal would deliver them):

```rust
async fn shift_page_up_reads_back_what_the_agent_printed()
    // `seq 1 200; cat`; g w; Shift+PageUp: until the buffer has "170", not "200", and "lines back" in the title row
async fn reading_back_stays_put_while_the_agent_prints()
    // `seq 1 200; while :; do echo tick; sleep 0.1; done`; Shift+PageUp; for 1 s of passes the row showing "170" stays where it was
async fn a_key_after_reading_back_shows_the_bottom()            // then x: until "x" is on screen and no "lines back"
async fn the_wheel_over_the_pane_reads_back()                   // board has the keys; wheel up over pane_area: until "lines back"; the board's cursor unmoved
async fn the_wheel_reaches_an_agent_that_tracks_the_mouse()     // `printf '\033[?1000h\033[?1006h'; cat -v`: until "^[[<64;" on screen
async fn ctrl_s_pastes_the_notes_into_the_pane_unsubmitted()
    // `printf '\033[?2004h'; cat -v`; a note "look"; leave key; Ctrl+S: until "^[[200~" and "look" and "^[[201~" on screen; app.notes empty
async fn ctrl_s_to_an_agent_that_does_not_take_a_paste_whole_sends_nothing()
    // `cat -v`: the status is the refusal; after 300 ms nothing new on screen; the note kept
async fn the_row_beside_the_pane_turns_blocked_when_the_agent_rings()
    // `sleep 0.5; printf '\a'; cat`: until agent_for("ENG-42").status == Blocked, well before the watcher's 10 s
```

- [ ] **Step 2: Run** `cargo test --features agent-terminal runtime`; expect the new tests to fail only if a task above is incomplete. One that fails points at the task that owns the behaviour: fix it there, in its own commit.
- [ ] **Step 3: Docs.** `docs/development.md`: the paragraph on how the pane crosses the layers gains that scrolling is the mirror's own (`scroll_viewport`, never the host's), that `usecase::agent::scroll` decides where a scroll goes and the engine applies it with the live modes, that `PaneScreen` carries the modes the app needs, and that `notes::send` decides from them while the engine checks bracketed paste again when it pastes. The tests table's two pane rows name scrolling, the wheel and the notes. `AGENTS.md` Project Structure: `mouse.rs` beside `keys.rs` in `agent_host/`, and `app/pane.rs` "paste, scrolling, the wheel". Then `git diff -U0 -- docs AGENTS.md src | grep '^+' | grep -c "$(printf '\342\200\224')"` prints 0.
- [ ] **Step 4: Run** the six verification commands; the gated runtime tests 5 times in a row; `cargo +1.88 check --locked --all-targets` if that toolchain is installed (say so in the report if it is not). `pgrep -fl "$TMPDIR"` names no stub.
- [ ] **Step 5: Commit** as `test(agent): read back, the wheel and the notes, end to end`.
- [ ] **Step 6: For the person, not for an implementing agent** (it starts the real TUI against the real config and state). In a build with the feature: `linear-tui agent start <ISSUE> --cwd . -- claude` on an issue of yours; `g w`; let it print; `Shift+PageUp`, `Shift+PageDown`, the wheel; type a key and see the bottom; write a note, `Ctrl+\`, `Ctrl+S`, and see the prompt in Claude Code's input, unsubmitted; Enter. Then the wheel in an agent that tracks the mouse (`vim` with `:set mouse=a`, or `htop`) and over a full-screen program that does not (`less` on a long file): nothing. In Apple Terminal, Ghostty and tmux.

---

## Calls the author made

Each is marked "(my call)" where it is used.

- The spec's state rules are built (host, watcher, rows); this plan adds only the row following the state the open pane hears (head of this plan, Task 6).
- A turn of the wheel scrolls 3 rows; a page is the pane's rows; a wheel event uses cells of 10 by 20 pixels (Global Constraints).
- "Any key returns to the bottom" is taken as anything sent to the agent: a key, a paste, the notes, a wheel turn sent to it (Task 1).
- An exited agent's scrollback can still be read with the wheel while the host keeps its last screen; a wheel never reaches an exited agent (Task 1, Task 3).
- The pane's title says how many lines back the view is (Global Constraints, Task 4).
- The mirror's scrollback limit is set to the host's after the decode, rather than whatever the snapshot carried (Task 2).
- The wheel carries no modifiers to the agent (Task 3).
- The wheel over the title row or the left border scrolls too, placed on the nearest cell; the wheel never moves the keys (Task 4).
- The wheel is guarded against the control channel, which has no mouse today (Task 4).
- The rule for where a scroll goes lives in the core (`usecase::agent::scroll`) and the engine, in infra, calls it with the live modes; it is listed under "Not from the command line" since the command line has no pane (Task 1).
- The modes the app needs travel in `PaneScreen` rather than as their own event (Task 1).
- The engine checks bracketed paste again when it pastes the notes and hands them back if it cannot paste them whole; they then go to the clipboard (Task 5).
- With a pane still opening, `Ctrl+S` refuses and keeps the notes; with a pane whose agent has ended, the notes go where they go with no pane (Task 5).
- The pane in front comes before herdr: inside herdr, the agent in the pane gets the notes (Task 5).
- After pasting the notes, the pane takes the keys (Task 5).
- A row's state from the pane never adds a host the watcher has not listed (Task 6).

## Risks, gaps, elevation

- **Risks.** The two behaviours the binding does not state (a decoded mirror keeps the host's scrollback; the viewport stays put while output arrives) are settled by Task 2's first step, and the plan stops if either fails: nothing else here works without them. `scrollbar()` is documented as possibly expensive; it is read only while scrolled back, once per published screen (at most every 4 ms), and Task 7's busy-agent test is where a cost would show. The mouse encoder's bytes are settled first in Task 3 for the same reason. A `PaneScreen` grows by two small fields: no measurable cost on the 4 ms publish path.
- **Gaps.** The wheel ignores `ALT_SCROLL` (mode 1007), with which xterm and Ghostty turn the wheel into arrow keys on the alternate screen; the spec says the wheel does nothing there, and this plan follows the spec, so `less` and `man` in the pane do not scroll with the wheel. Selecting and copying from the scrollback is a spec non-goal. There is no key to jump to the top or bottom of the scrollback (`Shift+Home`, `Shift+End`). A second attacher scrolls its own mirror only, which is right but untested beyond Task 2's one-mirror tests. The race between the last screen and `Ctrl+S` is closed by the engine's check, not prevented: the person sees the clipboard message instead of a paste.
- **Elevation.** Ghostty and WezTerm show a scrollbar while the view is not live; a one-column indicator at the pane's right edge, from the same `scrollbar()` reading, would beat a count in the title. `Shift+Home`/`Shift+End` and honouring mode 1007 would match what users of those terminals expect. Notifying the person when a pane's agent turns `Blocked` while the board has the keys (a bell, or the status line) is the spec's "Later" item and the natural next step after Task 6.
