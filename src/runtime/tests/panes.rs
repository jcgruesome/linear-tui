use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;

use super::*;
use crate::core::entity::AgentStatus;
use crate::infra::agent_host::support::{
    PATIENCE, Running, ask_until, start, start_beside, stuck_in_a_long_sequence,
};
use crate::interface::tui::app::PanePhase;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A host on `sh -c script` for ENG-42, and a runtime watching it on
/// a 200 by 40 terminal drawn once, ENG-42 under the cursor.
async fn shown(name: &str, script: &str) -> (Running, Runtime, Terminal<TestBackend>) {
    on_screen(start(name, script)).await
}

/// A runtime watching `running`'s state directory on a 200 by 40
/// terminal drawn once, settled until the host is listed.
async fn on_screen(running: Running) -> (Running, Runtime, Terminal<TestBackend>) {
    let mut runtime = runtime_on(app_with_issues());
    runtime.watch_hosts(running.state_dir());
    let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
    runtime.draw(&mut terminal).unwrap();
    settle_until(&mut runtime, "the host being listed", |app| {
        app.hosted_on("ENG-42").is_some()
    })
    .await;
    runtime.draw(&mut terminal).unwrap();
    (running, runtime, terminal)
}

/// The terminal's last frame as text.
fn text(terminal: &Terminal<TestBackend>) -> String {
    text_of(terminal.backend().buffer(), None).join("\n")
}

/// Pass after pass (send, settle, draw), 5 ms apart, until `done`
/// holds of the runtime and the frame's text, or fail at the deadline.
async fn until(
    runtime: &mut Runtime,
    terminal: &mut Terminal<TestBackend>,
    what: &str,
    done: impl Fn(&Runtime, &str) -> bool,
) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        runtime.send_queued(Instant::now());
        runtime.settle(false, Instant::now());
        runtime.draw(terminal).unwrap();
        let shown = text(terminal);
        if done(runtime, &shown) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within {PATIENCE:?}; the status is {:?}, and the \
             screen:\n{shown}",
            runtime.app.view.status_message
        );
        tokio::time::sleep(ms(5)).await;
    }
}

fn phase(runtime: &Runtime) -> Option<PanePhase> {
    runtime.app.pane.as_ref().map(|pane| pane.phase.clone())
}

/// The leave key, as the terminal delivers it.
fn leave(runtime: &mut Runtime) {
    let key = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
    event::handle(&mut runtime.app, Event::Key(key));
    runtime.touch();
}

/// `g w`, then passes until the pane is open and shows `shows`.
async fn open(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>, shows: &str) {
    press(runtime, "gw");
    until(runtime, terminal, "the pane opening", |runtime, text| {
        phase(runtime) == Some(PanePhase::Open) && text.contains(shows)
    })
    .await;
}

/// The agent still runs: its host says it is not done.
async fn runs_on(running: &Running) {
    ask_until(&running.socket, "the agent running on", |hello| {
        hello.status != AgentStatus::Done
    })
    .await;
}

/// `g w` on a hosted agent's issue opens its terminal beside the
/// board, with the keys. The stub sets no title of its own, so the
/// pane's title is the issue alone once it is open.
#[tokio::test]
async fn g_w_opens_the_pane_and_draws_the_agents_screen() {
    let (_running, mut runtime, mut terminal) = shown("rt-open", "printf hello; cat").await;
    press(&mut runtime, "gw");
    until(
        &mut runtime,
        &mut terminal,
        "the agent's screen",
        |_, text| text.contains("hello") && text.contains("\u{250c}ENG-42\u{2500}"),
    )
    .await;
    assert!(runtime.app.pane_has_keys());
}

/// A key typed with the pane holding the keys reaches the agent, and
/// its echo comes back on screen.
#[tokio::test]
async fn a_key_typed_into_the_pane_comes_back_on_screen() {
    let (_running, mut runtime, mut terminal) = shown("rt-key", "printf hello; cat").await;
    open(&mut runtime, &mut terminal, "hello").await;
    press(&mut runtime, "x");
    until(&mut runtime, &mut terminal, "the echo", |_, text| {
        text.contains("hellox")
    })
    .await;
}

/// A block pasted with the pane holding the keys reaches an agent
/// that asked for bracketed paste as one paste, between the markers.
#[tokio::test]
async fn a_pasted_block_comes_back_on_screen_as_one_paste() {
    let (_running, mut runtime, mut terminal) =
        shown("rt-paste", "printf '\\033[?2004hready'; cat -v").await;
    open(&mut runtime, &mut terminal, "ready").await;
    event::handle(&mut runtime.app, Event::Paste("a\nb".into()));
    runtime.touch();
    until(
        &mut runtime,
        &mut terminal,
        "the wrapped paste",
        |_, text| text.contains("^[[200~a") && text.contains("b^[[201~"),
    )
    .await;
}

/// The agent is attached at the size the pane is drawn at. The stub
/// reads its size once a key comes, which is after the attach.
#[tokio::test]
async fn the_agent_is_attached_at_the_panes_size() {
    let (_running, mut runtime, mut terminal) = shown("rt-size", "read x; stty size; cat").await;
    open(&mut runtime, &mut terminal, "ENG-42").await;
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    event::handle(&mut runtime.app, Event::Key(enter));
    runtime.touch();
    until(&mut runtime, &mut terminal, "the size", |_, text| {
        text.contains("38 86")
    })
    .await;
}

/// An agent that asks for the background colour hears the outer
/// terminal's, once linear-tui has learned it. The stub asks once a
/// key comes, which is after the attach, and `cat -v` shows the
/// answer the host wrote to it, whole once canonical mode is off.
#[tokio::test]
async fn an_agent_hears_the_outer_terminals_colours() {
    let (_running, mut runtime, mut terminal) = shown(
        "rt-colours",
        "read x; stty -echo -icanon; printf '\\033]11;?\\007'; cat -v",
    )
    .await;
    runtime.set_outer_colours(crate::infra::terminal::OuterColours {
        fg: Some((1, 2, 3)),
        bg: Some((0x10, 0x20, 0xff)),
    });
    open(&mut runtime, &mut terminal, "ENG-42").await;
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    event::handle(&mut runtime.app, Event::Key(enter));
    runtime.touch();
    until(&mut runtime, &mut terminal, "the answer", |_, text| {
        text.contains("]11;rgb:")
    })
    .await;
    let shown = text(&terminal);
    assert!(
        shown.contains("]11;rgb:1010/2020/ffff") || shown.contains("]11;rgb:10/20/ff"),
        "{shown}"
    );
}

/// A terminal resized resizes the agent to the pane's new inside.
#[tokio::test]
async fn a_resized_terminal_resizes_the_agent() {
    let (_running, mut runtime, mut terminal) = shown("rt-resize", "cat").await;
    open(&mut runtime, &mut terminal, "ENG-42").await;
    terminal.backend_mut().resize(160, 30);
    event::handle(&mut runtime.app, Event::Resize(160, 30));
    runtime.touch();
    // The content area is 134 wide: a pane of 67, less its border,
    // and 29 rows less the title.
    until(
        &mut runtime,
        &mut terminal,
        "the agent's new size",
        |runtime, _| {
            runtime
                .app
                .pane
                .as_ref()
                .is_some_and(|pane| (pane.screen.cols, pane.screen.rows) == (66, 28))
        },
    )
    .await;
}

/// An attach the host holds back for its full wait shows the pane as
/// opening at once, and every pass of the loop goes on meanwhile.
#[tokio::test]
async fn an_attach_that_takes_the_hosts_full_wait_does_not_stall_the_loop() {
    let stuck = stuck_in_a_long_sequence("rt-stall").await;
    let (running, mut runtime, mut terminal) = on_screen(stuck).await;
    press(&mut runtime, "gw");
    let sent = Instant::now();
    runtime.send_queued(Instant::now());
    assert!(sent.elapsed() < ms(500), "{:?}", sent.elapsed());
    assert_eq!(phase(&runtime), Some(PanePhase::Opening));
    runtime.draw(&mut terminal).unwrap();
    assert!(text(&terminal).contains("ENG-42 \u{b7} opening"));

    let before = (runtime.app.nav.dest, runtime.app.nav.screen);
    // 1.2 s from `g w`, which leaves about 0.8 s before the host's
    // 2 s wait would end in a refusal.
    let window = sent + ms(1200);
    let mut pressed = false;
    while Instant::now() < window {
        let pass = Instant::now();
        runtime.send_queued(Instant::now());
        runtime.settle(false, Instant::now());
        runtime.draw(&mut terminal).unwrap();
        assert!(pass.elapsed() < ms(500), "a pass took {:?}", pass.elapsed());
        if !pressed {
            press(&mut runtime, "x");
            pressed = true;
            assert!(runtime.app.outbox.pane.is_empty());
            assert!(runtime.app.outbox.requests.is_empty());
            assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), before);
            assert!(!runtime.app.should_quit);
        }
        tokio::time::sleep(ms(5)).await;
    }
    assert_eq!(phase(&runtime), Some(PanePhase::Opening));
    running.release();
    until(
        &mut runtime,
        &mut terminal,
        "the attach",
        |runtime, text| phase(runtime) == Some(PanePhase::Open) && text.contains("ended"),
    )
    .await;
}

/// An attach the host refuses closes the pane, says why in the
/// host's words, and leaves the agent running.
#[tokio::test]
async fn a_refused_attach_closes_the_pane_and_says_why() {
    let stuck = stuck_in_a_long_sequence("rt-refuse").await;
    let (running, mut runtime, mut terminal) = on_screen(stuck).await;
    press(&mut runtime, "gw");
    until(&mut runtime, &mut terminal, "the refusal", |runtime, _| {
        runtime.app.pane.is_none()
    })
    .await;
    let status = runtime.app.view.status_message.clone().unwrap_or_default();
    assert!(
        status.starts_with("ENG-42 could not be shown: ")
            && status.contains("inside one escape sequence"),
        "{status}"
    );
    assert!(runtime.pane.is_none());
    runs_on(&running).await;
}

/// `g w` on the issue the pane shows closes the pane; the agent runs
/// on.
#[tokio::test]
async fn g_w_again_closes_the_pane_and_the_agent_runs_on() {
    let (running, mut runtime, mut terminal) = shown("rt-close", "printf hello; cat").await;
    open(&mut runtime, &mut terminal, "hello").await;
    leave(&mut runtime);
    press(&mut runtime, "gw");
    runtime.send_queued(Instant::now());
    assert!(runtime.app.pane.is_none());
    assert!(runtime.pane.is_none());
    runs_on(&running).await;
}

/// `g w` on another hosted issue shows its agent in place of the
/// one shown.
#[tokio::test]
async fn g_w_on_another_issue_swaps_the_pane() {
    let (running, mut runtime, mut terminal) = shown("rt-swap", "printf hello; cat").await;
    let _other = start_beside(&running, "ENG-51", "printf other; cat");
    runtime.app.outbox.agents_changed = true;
    settle_until(&mut runtime, "ENG-51 being listed", |app| {
        app.hosted_on("ENG-51").is_some()
    })
    .await;
    open(&mut runtime, &mut terminal, "hello").await;
    leave(&mut runtime);
    press(&mut runtime, "jgw");
    until(
        &mut runtime,
        &mut terminal,
        "ENG-51's screen",
        |runtime, text| {
            runtime
                .app
                .pane
                .as_ref()
                .is_some_and(|pane| pane.identifier == "ENG-51" && pane.phase == PanePhase::Open)
                && text.contains("other")
                && !text.contains("hello")
        },
    )
    .await;
    assert!(runtime.pane.is_some());
}

/// A host that is stopped leaves its last screen in the pane, which
/// says how it ended, and `g w` closes it. The stop ends the agent,
/// so the pane ends as exited or, when the host closes the connection
/// before it tells the exit, as gone: which comes first differs by
/// platform, and both are right.
#[tokio::test]
async fn a_host_that_is_stopped_leaves_the_last_screen_and_says_how() {
    let (running, mut runtime, mut terminal) = shown("rt-gone", "printf hello; cat").await;
    open(&mut runtime, &mut terminal, "hello").await;
    drop(running);
    until(&mut runtime, &mut terminal, "the end", |runtime, _| {
        matches!(phase(runtime), Some(PanePhase::Exited | PanePhase::Lost(_)))
    })
    .await;
    runtime.draw(&mut terminal).unwrap();
    let shown = text(&terminal);
    assert!(shown.contains("hello"), "{shown}");
    assert!(!runtime.app.pane_has_keys());
    match phase(&runtime) {
        Some(PanePhase::Lost(reason)) => {
            assert!(shown.contains("\u{b7} gone"), "{shown}");
            assert!(!reason.is_empty());
            assert!(
                runtime
                    .app
                    .view
                    .status_message
                    .as_deref()
                    .is_some_and(|status| status
                        .strip_prefix("ENG-42: ")
                        .is_some_and(|rest| !rest.is_empty())),
                "{:?}",
                runtime.app.view.status_message
            );
            assert!(runtime.pane.is_none());
        }
        Some(PanePhase::Exited) => {
            assert!(shown.contains("\u{b7} exited"), "{shown}");
        }
        other => panic!("the pane ended as {other:?}"),
    }
    // The keys that ended the pane were guarded; past the guard, `g w` closes it.
    runtime.app.pane_guard = None;
    press(&mut runtime, "gw");
    runtime.send_queued(Instant::now());
    assert!(runtime.app.pane.is_none());
    assert!(runtime.pane.is_none());
}

/// A workspace switch closes the pane, as the new session has none;
/// the agent runs on.
#[tokio::test]
async fn a_workspace_switch_closes_the_pane_and_the_agent_runs_on() {
    let (running, mut runtime, mut terminal) = shown("rt-switch", "printf hello; cat").await;
    open(&mut runtime, &mut terminal, "hello").await;
    runtime.restart(
        app_with_issues(),
        LinearClient::with_header("unused".into()),
    );
    assert!(runtime.pane.is_none());
    assert!(runtime.app.pane.is_none());
    runs_on(&running).await;
}

/// An agent that never stops printing does not hold up the answer
/// to a command on the control channel.
#[tokio::test]
async fn a_busy_pane_does_not_hold_up_a_control_reply() {
    let (_running, mut runtime, mut terminal) = shown("rt-busy", "yes").await;
    open(&mut runtime, &mut terminal, "ENG-42").await;
    // A screen from `yes` waits to be drawn, and yet the runtime is
    // settled: only `dirty` counts toward a control reply.
    runtime.draw(&mut terminal).unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        runtime.settle(false, Instant::now());
        if runtime.will_draw() {
            break;
        }
        assert!(Instant::now() < deadline, "no screen came from `yes`");
        tokio::time::sleep(ms(5)).await;
    }
    assert!(runtime.will_draw() && runtime.settled());
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    let (answer, mut answered) = oneshot::channel();
    tx.send((Command::Screen, answer)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        runtime.send_queued(Instant::now());
        runtime.draw(&mut terminal).unwrap();
        runtime.answer_waiting(Instant::now());
        if let Ok(reply) = answered.try_recv() {
            assert!(reply.screen.is_some(), "{reply:?}");
            return;
        }
        assert!(Instant::now() < deadline, "no reply within a second");
        let moved = runtime.receive() | runtime.serve_control();
        runtime.settle(moved, Instant::now());
        tokio::time::sleep(ms(5)).await;
    }
}

/// A swap refused because the terminal is too small tried nothing:
/// the pane open stays as it was, view and engine both, and only the
/// status says why.
#[tokio::test]
async fn a_swap_refused_for_size_leaves_the_open_pane_as_it_was() {
    let (running, mut runtime, mut terminal) = shown("rt-small-swap", "printf hello; cat").await;
    let _other = start_beside(&running, "ENG-51", "printf other; cat");
    runtime.app.outbox.agents_changed = true;
    settle_until(&mut runtime, "ENG-51 being listed", |app| {
        app.hosted_on("ENG-51").is_some()
    })
    .await;
    open(&mut runtime, &mut terminal, "hello").await;
    leave(&mut runtime);
    terminal.backend_mut().resize(10, 4);
    event::handle(&mut runtime.app, Event::Resize(10, 4));
    runtime.touch();
    runtime.draw(&mut terminal).unwrap();
    press(&mut runtime, "jgw");
    assert_eq!(
        runtime.app.outbox.requests,
        [Request::Agent(agent::Request::OpenPane {
            identifier: "ENG-51".into()
        })]
    );
    runtime.send_queued(Instant::now());
    assert_eq!(
        runtime.app.view.status_message.as_deref(),
        Some("The terminal is too small to show an agent")
    );
    assert!(
        runtime
            .app
            .pane
            .as_ref()
            .is_some_and(|pane| { pane.identifier == "ENG-42" && pane.phase == PanePhase::Open })
    );
    assert!(runtime.pane.is_some());

    terminal.backend_mut().resize(200, 40);
    event::handle(&mut runtime.app, Event::Resize(200, 40));
    runtime.touch();
    runtime.draw(&mut terminal).unwrap();
    leave(&mut runtime);
    press(&mut runtime, "x");
    until(&mut runtime, &mut terminal, "the echo", |_, text| {
        text.contains("hellox")
    })
    .await;
}

/// With no pane open, an open refused because the terminal is too
/// small opens nothing.
#[tokio::test]
async fn an_open_refused_for_size_opens_nothing() {
    let (_running, mut runtime, mut terminal) = shown("rt-small-open", "cat").await;
    terminal.backend_mut().resize(10, 4);
    event::handle(&mut runtime.app, Event::Resize(10, 4));
    runtime.touch();
    runtime.draw(&mut terminal).unwrap();
    press(&mut runtime, "gw");
    runtime.send_queued(Instant::now());
    assert_eq!(
        runtime.app.view.status_message.as_deref(),
        Some("The terminal is too small to show an agent")
    );
    assert!(runtime.app.pane.is_none());
    assert!(runtime.pane.is_none());
}

/// Known bytes fed to a terminal come out painted with their colours:
/// through the reader (infra) and the painter (interface) both.
#[test]
fn a_terminal_fed_known_bytes_is_painted_with_its_colours() {
    let mut term = ghostty_vt::Terminal::new(ghostty_vt::terminal::Options {
        cols: 10,
        rows: 2,
        max_scrollback: crate::infra::agent_host::SCROLLBACK,
    })
    .unwrap();
    term.vt_write(b"\x1b[31mA\x1b[38;2;1;2;3mB\x1b[0mC");
    let screen = crate::infra::agent_host::pane::Reader::new()
        .unwrap()
        .read(&term)
        .unwrap();
    let area = Rect::new(0, 0, 10, 2);
    let mut buf = Buffer::empty(area);
    ui::pane::paint(&screen, area, &mut buf);
    let painted: Vec<(&str, Color)> = (0..3)
        .map(|x| (buf[(x, 0)].symbol(), buf[(x, 0)].fg))
        .collect();
    assert_eq!(
        painted,
        [
            ("A", Color::Indexed(1)),
            ("B", Color::Rgb(1, 2, 3)),
            ("C", Color::Reset)
        ]
    );
}

// Reading back, the wheel and the notes, end to end.

/// The pane's last screen, as text, one line per row.
fn pane_text(runtime: &Runtime) -> String {
    let Some(pane) = runtime.app.pane.as_ref() else {
        return String::new();
    };
    let screen = &pane.screen;
    (0..screen.rows)
        .map(|y| {
            let line: String = (0..screen.cols)
                .filter_map(|x| screen.cell(x, y))
                .map(|cell| match cell.text.as_str() {
                    "" => " ",
                    text => text,
                })
                .collect();
            line.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// How far back the pane's view is.
fn back(runtime: &Runtime) -> usize {
    runtime
        .app
        .pane
        .as_ref()
        .map_or(0, |pane| pane.screen.scrolled_back)
}

/// The frame's first row, where the pane's title is.
fn title_row(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

/// `Shift+PageUp` or `Shift+PageDown`, as the terminal delivers it.
fn page(runtime: &mut Runtime, up: bool) {
    let code = if up {
        KeyCode::PageUp
    } else {
        KeyCode::PageDown
    };
    event::handle(
        &mut runtime.app,
        Event::Key(KeyEvent::new(code, KeyModifiers::SHIFT)),
    );
    runtime.touch();
}

/// A turn of the wheel up over the middle of the pane, as the
/// terminal delivers it.
fn wheel_up_over_the_pane(runtime: &mut Runtime) {
    let inner = runtime.app.frame.pane_inner;
    let mouse = crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::ScrollUp,
        column: inner.x + inner.width / 2,
        row: inner.y + inner.height / 2,
        modifiers: KeyModifiers::NONE,
    };
    event::handle(&mut runtime.app, Event::Mouse(mouse));
    runtime.touch();
}

/// A note on the view, `look`, written by the person at the keyboard.
fn noted(runtime: &mut Runtime) {
    runtime.app.start_note_on_view();
    for c in "look".chars() {
        runtime.app.view.note.insert(c);
    }
    runtime.app.submit_note();
    assert_eq!(runtime.app.notes.len(), 1);
}

/// `Ctrl+S`, as the terminal delivers it.
fn ctrl_s(runtime: &mut Runtime) {
    let key = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    event::handle(&mut runtime.app, Event::Key(key));
    runtime.touch();
}

/// Shift+PageUp reads back what the agent printed, and the title
/// says the view is back from the bottom. The pane is 38 rows high,
/// so a page up from the bottom (`200`) shows `126` to `163`.
#[tokio::test]
async fn shift_page_up_reads_back_what_the_agent_printed() {
    let (_running, mut runtime, mut terminal) = shown("rt-sb-a", "seq 1 200; cat").await;
    open(&mut runtime, &mut terminal, "200").await;
    page(&mut runtime, true);
    until(
        &mut runtime,
        &mut terminal,
        "a page back",
        |runtime, text| {
            let shown = pane_text(runtime);
            shown.lines().any(|line| line == "150")
                && !shown.lines().any(|line| line == "200")
                && title_row(text).contains("lines back")
        },
    )
    .await;
}

/// While the person reads back, the agent's output does not move the
/// view: it stays where it was put, and the count in the title grows.
/// The stub prints one line for each step file the test makes, so
/// every line is waited for, not timed.
#[tokio::test]
async fn reading_back_stays_put_while_the_agent_prints() {
    let (running, mut runtime, mut terminal) = shown(
        "rt-sb-b",
        "seq 1 200; n=0; while :; do if [ -e step$n ]; then echo tick$n; \
         n=$((n+1)); else sleep 0.01; fi; done",
    )
    .await;
    open(&mut runtime, &mut terminal, "200").await;
    page(&mut runtime, true);
    until(&mut runtime, &mut terminal, "a page back", |runtime, _| {
        back(runtime) > 0
    })
    .await;
    let read = pane_text(&runtime);
    let first = back(&runtime);
    for step in 0..5 {
        std::fs::write(running.scratch.join(format!("step{step}")), b"").unwrap();
        let lines = first + step + 1;
        until(
            &mut runtime,
            &mut terminal,
            "the next line",
            |runtime, text| {
                assert_eq!(pane_text(runtime), read, "the view moved");
                back(runtime) == lines && title_row(text).contains(&format!("{lines} lines back"))
            },
        )
        .await;
    }
}

/// A key typed after reading back shows the bottom again.
#[tokio::test]
async fn a_key_after_reading_back_shows_the_bottom() {
    let (_running, mut runtime, mut terminal) = shown("rt-sb-c", "seq 1 200; cat").await;
    open(&mut runtime, &mut terminal, "200").await;
    page(&mut runtime, true);
    until(&mut runtime, &mut terminal, "a page back", |_, text| {
        title_row(text).contains("lines back")
    })
    .await;
    press(&mut runtime, "x");
    until(
        &mut runtime,
        &mut terminal,
        "x at the bottom",
        |runtime, text| {
            back(runtime) == 0
                && pane_text(runtime).lines().any(|line| line == "x")
                && !title_row(text).contains("lines back")
        },
    )
    .await;
}

/// The wheel over the pane reads back, and the board's cursor stays.
#[tokio::test]
async fn the_wheel_over_the_pane_reads_back() {
    let (_running, mut runtime, mut terminal) = shown("rt-sb-d", "seq 1 200; cat").await;
    open(&mut runtime, &mut terminal, "200").await;
    leave(&mut runtime);
    let selected = runtime.app.selected_index();
    wheel_up_over_the_pane(&mut runtime);
    until(&mut runtime, &mut terminal, "three rows back", |_, text| {
        title_row(text).contains("3 lines back")
    })
    .await;
    assert_eq!(runtime.app.selected_index(), selected);
}

/// The wheel reaches an agent that tracks the mouse.
#[tokio::test]
async fn the_wheel_reaches_an_agent_that_tracks_the_mouse() {
    let (_running, mut runtime, mut terminal) =
        shown("rt-sb-e", "printf '\\033[?1000h\\033[?1006hready'; cat -v").await;
    open(&mut runtime, &mut terminal, "ready").await;
    wheel_up_over_the_pane(&mut runtime);
    until(&mut runtime, &mut terminal, "the wheel", |runtime, _| {
        pane_text(runtime).contains("^[[<64;")
    })
    .await;
}

/// Ctrl+S with the board focused pastes the notes into the agent,
/// between the markers, and submits nothing.
#[tokio::test]
async fn ctrl_s_pastes_the_notes_into_the_pane_unsubmitted() {
    let (_running, mut runtime, mut terminal) =
        shown("rt-sb-f", "printf '\\033[?2004hready'; cat -v").await;
    open(&mut runtime, &mut terminal, "ready").await;
    leave(&mut runtime);
    noted(&mut runtime);
    ctrl_s(&mut runtime);
    until(
        &mut runtime,
        &mut terminal,
        "the pasted notes",
        |runtime, _| {
            let shown = pane_text(runtime);
            shown.contains("^[[200~") && shown.contains("look") && shown.contains("^[[201~")
        },
    )
    .await;
    assert!(runtime.app.notes.is_empty());
    assert!(runtime.app.pane_has_keys());
}

/// Ctrl+S to an agent that does not take a paste whole sends it
/// nothing, says why, and keeps the note. A key typed after it puts
/// the two in order at the host.
#[tokio::test]
async fn ctrl_s_to_an_agent_that_does_not_take_a_paste_whole_sends_nothing() {
    let (running, mut runtime, mut terminal) = shown("rt-sb-g", "printf 'ready'; cat -v").await;
    open(&mut runtime, &mut terminal, "ready").await;
    leave(&mut runtime);
    noted(&mut runtime);
    let inputs = running.inputs();
    ctrl_s(&mut runtime);
    assert_eq!(
        runtime.app.view.status_message.as_deref(),
        Some(
            "ENG-42's agent does not take a paste whole, so the notes were not sent: \
             their lines would be submitted one by one"
        )
    );
    assert_eq!(runtime.app.notes.len(), 1);
    leave(&mut runtime);
    press(&mut runtime, "x");
    until(&mut runtime, &mut terminal, "x", |runtime, _| {
        pane_text(runtime).contains("readyx")
    })
    .await;
    assert_eq!(running.inputs(), inputs + 1);
}

/// Ctrl+S then `g w` before the next pass: the notes are pasted and
/// said so, or they come back and are on the clipboard. Never lost.
#[tokio::test]
async fn ctrl_s_then_closing_at_once_loses_no_notes() {
    let (_running, mut runtime, mut terminal) =
        shown("rt-sb-i", "printf '\\033[?2004hready'; cat -v").await;
    open(&mut runtime, &mut terminal, "ready").await;
    leave(&mut runtime);
    noted(&mut runtime);
    ctrl_s(&mut runtime);
    leave(&mut runtime);
    press(&mut runtime, "gw");
    until(
        &mut runtime,
        &mut terminal,
        "the notes answered",
        |runtime, _| runtime.app.notes_pasting.is_none(),
    )
    .await;
    assert!(runtime.pane.is_none());
    let status = runtime.app.view.status_message.clone().unwrap_or_default();
    if status.starts_with("Notes pasted") {
        assert!(runtime.app.notes.is_empty());
    } else {
        assert!(status.contains("on the clipboard"), "{status}");
        assert_eq!(runtime.app.notes.len(), 1);
        assert!(runtime.app.outbox.clipboard.is_some());
    }
}

/// The row beside the pane turns `Blocked` as soon as the agent in
/// the pane rings, from the pane, not the watcher: the watcher is
/// stopped before the bell.
#[tokio::test]
async fn the_row_beside_the_pane_turns_blocked_when_the_agent_rings() {
    let (_running, mut runtime, mut terminal) =
        shown("rt-sb-h", "printf ready; read x; printf '\\a'; cat").await;
    open(&mut runtime, &mut terminal, "ready").await;
    runtime.hosts = None;
    assert_ne!(
        runtime.app.agent_for("ENG-42").map(|a| a.status),
        Some(AgentStatus::Blocked)
    );
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    event::handle(&mut runtime.app, Event::Key(enter));
    runtime.touch();
    until(
        &mut runtime,
        &mut terminal,
        "the row blocked",
        |runtime, _| {
            runtime.app.agent_for("ENG-42").map(|a| a.status) == Some(AgentStatus::Blocked)
        },
    )
    .await;
}

/// The cost of one idle pass of the loop with a pane open on `cat`,
/// which runs every 5 ms. Ignored by default, since a debug build's
/// timings mean nothing. Run with `cargo test --release --features
/// agent-terminal idle_pass -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "timing run: cargo test --release --features agent-terminal idle_pass -- --ignored --nocapture"]
async fn idle_pass_timings() {
    let (_running, mut runtime, mut terminal) = shown("rt-idle", "cat").await;
    open(&mut runtime, &mut terminal, "ENG-42").await;
    // Let the first screens land, so nothing arrives while timed.
    for _ in 0..20 {
        runtime.send_queued(Instant::now());
        runtime.settle(false, Instant::now());
        runtime.draw(&mut terminal).unwrap();
        tokio::time::sleep(ms(5)).await;
    }
    const PASSES: u32 = 2_000;
    let start = Instant::now();
    for _ in 0..PASSES {
        runtime.send_queued(Instant::now());
        runtime.settle(false, Instant::now());
        std::hint::black_box(runtime.will_draw());
    }
    let each = start.elapsed() / PASSES;
    println!("idle pass with a pane open on cat: {each:.1?}");
}
