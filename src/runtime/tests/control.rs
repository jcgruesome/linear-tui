use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::core::entity::{AgentStatus, PaneCell, PaneEvent, PaneScreen};
use crate::interface::tui::app::{Hands, Side};

/// The refusal of what only a person at the keyboard does.
fn keyboard_only() -> String {
    Refusal::KeyboardOnly.to_string()
}

/// ENG-42 hosted, under the cursor, in a runtime taking commands on a
/// 200 by 40 terminal drawn once. No pane is open.
fn controlled() -> (Runtime, mpsc::UnboundedSender<Asked>, Terminal<TestBackend>) {
    let mut runtime = runtime_on(app_with_issues());
    runtime.app.set_hosted(vec![Hosted {
        identifier: "ENG-42".into(),
        organization: Some("acme".into()),
        command: vec!["claude".into()],
        cwd: "/work".into(),
        status: AgentStatus::Working,
        title: String::new(),
        showable: true,
        launch_failed: None,
    }]);
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
    runtime.draw(&mut terminal).unwrap();
    (runtime, tx, terminal)
}

/// Ask `command` on the control channel and take the reply: at once
/// for a refusal, else with the screen after a frame, as the wait for
/// Linear runs out.
fn asked(
    runtime: &mut Runtime,
    tx: &mpsc::UnboundedSender<Asked>,
    terminal: &mut Terminal<TestBackend>,
    command: Command,
) -> Reply {
    let (answer, mut answered) = oneshot::channel();
    tx.send((command, answer)).unwrap();
    assert!(runtime.serve_control());
    runtime.draw(terminal).unwrap();
    runtime.answer_waiting(Instant::now() + SETTLE_TIMEOUT);
    answered.try_recv().expect("an answer")
}

fn press(keys: &str) -> Command {
    Command::Press { keys: keys.into() }
}

/// Refused as reaching an agent's terminal, or as acting while a
/// person uses one.
fn refused(reply: &Reply) -> bool {
    reply.error == Some(keyboard_only()) || at_the_pane(reply)
}

/// Refused because a person is using an agent's terminal.
fn at_the_pane(reply: &Reply) -> bool {
    reply.error == Some(crate::core::usecase::Refusal::PersonAtThePane.to_string())
}

/// A screen of one row that reads `text`.
fn screen_of(text: &str) -> PaneScreen {
    PaneScreen {
        cols: text.chars().count() as u16,
        rows: 1,
        cells: text
            .chars()
            .map(|c| PaneCell {
                text: c.to_string(),
                ..PaneCell::default()
            })
            .collect(),
        cursor: None,
        ..PaneScreen::default()
    }
}

/// ENG-42's pane, opening and with the keys, drawn.
fn opening(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>) {
    runtime.app.pane_opening("ENG-42".into(), (86, 38));
    runtime.touch();
    runtime.draw(terminal).unwrap();
}

/// ENG-42's pane, open, showing `secret` under the title `✳ Claude
/// Code`, with the keys, drawn.
fn opened(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>) {
    opening(runtime, terminal);
    let now = Instant::now();
    runtime
        .app
        .pane_event(PaneEvent::Opened { cols: 86, rows: 38 }, now);
    runtime
        .app
        .pane_event(PaneEvent::Title("\u{2733} Claude Code".into()), now);
    runtime
        .app
        .pane_event(PaneEvent::Screen(screen_of("secret")), now);
    runtime.touch();
    runtime.draw(terminal).unwrap();
}

/// The person at the keyboard gives the board the keys.
fn board_takes_the_keys(runtime: &mut Runtime) {
    let leave = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
    event::handle(&mut runtime.app, Event::Key(leave));
    runtime.touch();
    assert_eq!(keys(runtime), Side::Board);
}

fn keys(runtime: &Runtime) -> Side {
    runtime.app.pane.as_ref().expect("a pane").keys
}

fn lines(reply: &Reply) -> Vec<String> {
    reply.screen.as_ref().expect("a screen")["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap().to_string())
        .collect()
}

/// `g w` from the control channel opens no pane.
#[tokio::test]
async fn the_control_channel_cannot_open_a_pane() {
    let (mut runtime, tx, mut terminal) = controlled();
    let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
    assert_eq!(reply.error, Some(keyboard_only()));
    assert!(runtime.app.outbox.requests.is_empty());
    assert!(runtime.app.pane.is_none());
}

/// `g w` from the control channel closes no pane.
#[tokio::test]
async fn the_control_channel_cannot_close_a_pane() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
    assert!(refused(&reply), "{reply:?}");
    assert!(runtime.app.outbox.requests.is_empty());
    assert!(runtime.app.pane.is_some());
}

/// The leave key from the control channel gives the pane no keys.
#[tokio::test]
async fn the_control_channel_cannot_focus_the_pane() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-\\>"));
    assert!(refused(&reply), "{reply:?}");
    assert_eq!(keys(&runtime), Side::Board);
}

/// No key from the control channel reaches the agent, whatever the
/// key, open or opening, the leave key and the scroll keys included.
#[tokio::test]
async fn a_key_from_the_control_channel_never_reaches_the_agent() {
    for key in ["x", "<C-c>", "<S-PageUp>", "<C-\\>"] {
        let (mut runtime, tx, mut terminal) = controlled();
        opened(&mut runtime, &mut terminal);
        let reply = asked(&mut runtime, &tx, &mut terminal, press(key));
        assert!(refused(&reply), "{key}: {reply:?}");
        assert!(runtime.app.outbox.pane.is_empty(), "{key}");
        assert_eq!(keys(&runtime), Side::Pane, "{key}");
        assert!(!runtime.app.should_quit, "{key}");

        let (mut runtime, tx, mut terminal) = controlled();
        opening(&mut runtime, &mut terminal);
        let reply = asked(&mut runtime, &tx, &mut terminal, press(key));
        assert!(refused(&reply), "{key} while opening: {reply:?}");
        assert!(runtime.app.outbox.pane.is_empty(), "{key} while opening");
        assert_eq!(keys(&runtime), Side::Pane, "{key} while opening");
    }
}

/// The control channel cannot scroll a pane: the scroll keys are keys
/// the pane holds, and the pane is the person's. While the pane has
/// the keys, the control channel changes nothing on screen
/// (`agent::drive`), so the scroll is refused as every acting command
/// is.
#[tokio::test]
async fn the_control_channel_cannot_scroll_a_pane() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    for key in ["<S-PageUp>", "<S-PageDown>"] {
        let reply = asked(&mut runtime, &tx, &mut terminal, press(key));
        assert_eq!(
            reply.error,
            Some(Refusal::PersonAtThePane.to_string()),
            "{key}"
        );
        assert!(runtime.app.outbox.pane.is_empty(), "{key}");
    }
}

/// A refused key from the control channel leaves the status line the
/// person was reading as it was.
#[tokio::test]
async fn a_refused_control_key_leaves_the_status_line_as_it_was() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    runtime.app.set_status("Saved");
    let reply = asked(&mut runtime, &tx, &mut terminal, press("x"));
    assert!(refused(&reply), "{reply:?}");
    assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
}

/// No text from the control channel reaches the agent.
#[tokio::test]
async fn text_from_the_control_channel_never_reaches_the_agent() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    let reply = asked(
        &mut runtime,
        &tx,
        &mut terminal,
        Command::Type {
            text: "rm -rf".into(),
        },
    );
    assert!(refused(&reply), "{reply:?}");
    assert!(runtime.app.outbox.pane.is_empty());
}

/// A batch stops at its first refused key: the keys after it are not
/// pressed.
#[tokio::test]
async fn a_batch_stops_at_the_first_refused_key() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    assert_eq!(runtime.app.selected_index(), 0);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("j <C-\\> j"));
    assert!(refused(&reply), "{reply:?}");
    assert_eq!(runtime.app.selected_index(), 1);
    assert_eq!(keys(&runtime), Side::Board);
}

/// A palette command run from the control channel opens and closes
/// no pane.
#[tokio::test]
async fn run_cannot_open_or_close_a_pane() {
    let go = || Command::Run {
        title: "Go to the agent working on this issue".into(),
    };
    let (mut runtime, tx, mut terminal) = controlled();
    let reply = asked(&mut runtime, &tx, &mut terminal, go());
    assert!(refused(&reply), "{reply:?}");
    assert!(runtime.app.outbox.requests.is_empty());

    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    let reply = asked(&mut runtime, &tx, &mut terminal, go());
    assert!(refused(&reply), "{reply:?}");
    assert!(runtime.app.outbox.requests.is_empty());
    assert!(runtime.app.pane.is_some());
}

/// One note, written by the person at the keyboard.
fn noted(runtime: &mut Runtime) {
    runtime.app.start_note_on_view();
    runtime.app.view.note.insert('x');
    runtime.app.submit_note();
    assert_eq!(runtime.app.notes.len(), 1);
}

/// While a pane is open the control channel cannot send the notes,
/// by their key or by the palette: they are kept.
#[tokio::test]
async fn the_control_channel_cannot_send_the_notes_while_a_pane_is_open() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    noted(&mut runtime);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-s>"));
    assert!(refused(&reply), "{reply:?}");
    assert_eq!(runtime.app.notes.len(), 1);
    let reply = asked(
        &mut runtime,
        &tx,
        &mut terminal,
        Command::Run {
            title: "Send notes to your agent".into(),
        },
    );
    assert!(refused(&reply), "{reply:?}");
    assert_eq!(runtime.app.notes.len(), 1);
    assert!(runtime.app.outbox.clipboard.is_none());
}

/// With no pane open, the control channel sends the notes.
#[tokio::test]
async fn with_no_pane_the_control_channel_sends_the_notes() {
    let (mut runtime, tx, mut terminal) = controlled();
    noted(&mut runtime);
    let reply = asked(
        &mut runtime,
        &tx,
        &mut terminal,
        Command::Run {
            title: "Send notes to your agent".into(),
        },
    );
    assert_eq!(reply.error, None);
    assert!(runtime.app.notes.is_empty());
    assert!(runtime.app.outbox.clipboard.is_some());
}

/// After a command, refused or carried out, the keyboard has the
/// hands again and no refusal is left over.
#[tokio::test]
async fn the_hands_are_the_keyboards_again_after_a_command() {
    let (mut runtime, tx, mut terminal) = controlled();
    let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
    assert!(refused(&reply), "{reply:?}");
    assert_eq!(runtime.app.hands, Hands::Keyboard);
    assert!(!runtime.app.control_refused);

    let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
    assert_eq!(reply.error, None);
    assert_eq!(runtime.app.hands, Hands::Keyboard);
    assert!(!runtime.app.control_refused);

    let reply = asked(&mut runtime, &tx, &mut terminal, press("<Nope>"));
    assert!(reply.error.is_some());
    assert_eq!(runtime.app.hands, Hands::Keyboard);
    assert!(!runtime.app.control_refused);
}

/// With a pane open, a command the runtime turns down before it acts
/// (a palette title that is not there, an issue key that is not one)
/// and a quit each leave the keyboard with the hands, no refusal over,
/// and the pane as it was.
#[tokio::test]
async fn the_hands_are_the_keyboards_again_after_quit_and_turned_down_commands() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    let unknown = Command::Run {
        title: "No such command".into(),
    };
    let bad = Command::Open {
        issue: "not a key".into(),
    };
    for command in [unknown, bad] {
        let reply = asked(&mut runtime, &tx, &mut terminal, command.clone());
        assert!(reply.error.is_some(), "{command:?}: {reply:?}");
        assert!(!refused(&reply), "{command:?}: {reply:?}");
        assert_eq!(runtime.app.hands, Hands::Keyboard, "{command:?}");
        assert!(!runtime.app.control_refused, "{command:?}");
        assert_eq!(keys(&runtime), Side::Board, "{command:?}");
        assert!(runtime.app.outbox.pane.is_empty(), "{command:?}");
        assert!(runtime.app.outbox.requests.is_empty(), "{command:?}");
    }
    let reply = asked(&mut runtime, &tx, &mut terminal, Command::Quit);
    assert_eq!(reply.error, None, "{reply:?}");
    assert!(runtime.app.should_quit);
    assert_eq!(runtime.app.hands, Hands::Keyboard);
    assert!(!runtime.app.control_refused);
    assert_eq!(keys(&runtime), Side::Board);
    assert!(runtime.app.outbox.pane.is_empty());
}

/// While the pane covers the board, as on a terminal under 120
/// columns, the screen an agent reads is the one line in the pane's
/// place, and nothing the agent drew.
#[tokio::test]
async fn a_pane_that_covers_the_board_is_hidden_from_the_screen() {
    let (mut runtime, tx, _) = controlled();
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    runtime.draw(&mut terminal).unwrap();
    opened(&mut runtime, &mut terminal);
    assert!(runtime.app.pane_covers_board());
    assert!(
        text_of(terminal.backend().buffer(), None)
            .join("\n")
            .contains("secret")
    );
    let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
    let lines = lines(&reply);
    assert!(
        lines
            .iter()
            .all(|l| !l.contains("secret") && !l.contains("Claude Code")),
        "{lines:#?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.contains("ENG-42: an agent's terminal"))
            .count(),
        1,
        "{lines:#?}"
    );
    assert_eq!(reply.screen.as_ref().unwrap()["pane"], "ENG-42");
}

/// The screen an agent reads names the issue in the pane's place and
/// shows nothing the agent drew, not even its title; the board is
/// read as ever.
#[tokio::test]
async fn the_screen_names_the_issue_and_hides_the_pane() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    assert!(
        text_of(terminal.backend().buffer(), None)
            .join("\n")
            .contains("secret")
    );
    let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
    let lines = lines(&reply);
    assert!(
        lines
            .iter()
            .all(|l| !l.contains("secret") && !l.contains("Claude Code")),
        "{lines:#?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|l| l
                .contains("ENG-42: an agent's terminal, shown only to the person at the keyboard"))
            .count(),
        1,
        "{lines:#?}"
    );
    assert_eq!(reply.screen.as_ref().unwrap()["pane"], "ENG-42");
    assert!(lines.iter().any(|l| l.contains("ENG-51")), "{lines:#?}");
}

/// While the pane has the keys, the report says so and offers no key.
#[tokio::test]
async fn the_report_says_the_pane_has_the_keys() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
    let screen = reply.screen.unwrap();
    assert_eq!(screen["focus"], "agent_pane");
    assert!(screen["keys"].as_array().unwrap().is_empty());
}

/// An overlay over the pane is linear-tui's own, and is read whole;
/// the pane around it is not.
#[tokio::test]
async fn an_overlay_over_the_pane_is_read_whole() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    runtime.app.open_help();
    runtime.touch();
    runtime.draw(&mut terminal).unwrap();
    let help = runtime.app.frame.overlay_areas.clone();
    assert_eq!(help.len(), 1);
    let help = help[0];
    assert!(help.intersects(runtime.app.frame.pane_area));
    let drawn = terminal.backend().buffer().clone();
    let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
    let lines = lines(&reply);
    for y in help.y..help.y + help.height {
        let row: String = (help.x..help.x + help.width)
            .map(|x| drawn[(x, y)].symbol().to_string())
            .collect();
        assert!(
            lines[y as usize].contains(row.trim_end()),
            "row {y}: {row:?} is not whole in {:?}",
            lines[y as usize]
        );
    }
    assert!(lines.iter().all(|l| !l.contains("secret")), "{lines:#?}");
}

/// The guard after an exit swallows the person's keys, never the
/// control channel's.
#[tokio::test]
async fn a_key_from_the_control_channel_is_not_swallowed_after_an_exit() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    runtime.app.pane_event(PaneEvent::Exited, Instant::now());
    assert!(runtime.app.pane_guard.is_some());
    let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
    assert_eq!(reply.error, None);
    assert_eq!(runtime.app.selected_index(), 1);
}

/// `g w` on a cmux agent from the control channel is refused: nothing
/// is held, and no dock is sent.
#[tokio::test]
async fn g_w_on_a_cmux_agent_from_the_control_channel_is_refused() {
    let (mut runtime, tx, mut terminal) = controlled();
    runtime.hold_external();
    runtime.app.set_hosted(Vec::new());
    runtime.app.handoff_settings = Some(crate::core::entity::HandoffSettings {
        terminal: crate::core::entity::Terminal::Cmux,
        handoff: None,
        here_harness: None,
        here_profile: None,
        harness_command: None,
        cmux: "cmux".into(),
        here: "/r/here".into(),
        teams: Default::default(),
        general: Default::default(),
        here_entry: Default::default(),
        repositories: Vec::new(),
    });
    runtime
        .app
        .set_cmux_agents(vec![crate::core::entity::AgentLink {
            pane: "surface:7".into(),
            workspace: None,
            workspace_label: None,
            agent: "claude".into(),
            status: AgentStatus::Unknown,
            cwd: None,
            issue: Some("ENG-42".into()),
            source: crate::core::entity::AgentSource::Cmux,
            window: Some("window:1".into()),
        }]);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
    assert_eq!(reply.error, Some(keyboard_only()));
    runtime.send_queued(Instant::now());
    assert!(runtime.held.is_empty(), "{:?}", runtime.held);
    assert!(
        !runtime
            .app
            .outbox
            .requests
            .iter()
            .any(|r| matches!(r, Request::Agent(agent::Request::Dock(_))))
    );
}

/// A headless instance refuses `g w` from the control channel before
/// anything is held.
#[tokio::test]
async fn a_headless_instance_refuses_g_w_on_a_hosted_agent() {
    let (mut runtime, tx, mut terminal) = controlled();
    runtime.hold_external();
    let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
    assert_eq!(reply.error, Some(keyboard_only()));
    runtime.send_queued(Instant::now());
    assert!(runtime.held.is_empty());
}

/// A pane that comes to cover the board after the person's own
/// resize takes the keys, though the control channel acted before
/// it: the person acted last. A frame is not the control channel
/// acting, and is not refused, however the hands are set.
#[tokio::test]
async fn a_frame_drawn_after_a_control_command_is_not_the_control_channel_acting() {
    let (mut runtime, tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
    assert_eq!(reply.error, None);
    terminal.backend_mut().resize(100, 30);
    event::handle(&mut runtime.app, Event::Resize(100, 30));
    runtime.touch();
    runtime.draw(&mut terminal).unwrap();
    assert!(runtime.app.pane_covers_board());
    assert_eq!(keys(&runtime), Side::Pane);
    assert!(!runtime.app.control_refused);

    runtime.app.pane.as_mut().unwrap().keys = Side::Board;
    runtime.app.hands = Hands::Control;
    runtime.touch();
    runtime.draw(&mut terminal).unwrap();
    assert_eq!(keys(&runtime), Side::Pane);
    assert!(!runtime.app.control_refused);
}

/// While the pane has the keys, every command that acts is refused
/// before it does anything, one that acts only on the board too, and
/// under an overlay as well; nothing on screen changes. Reading the
/// screen still works.
#[tokio::test]
async fn every_command_that_acts_is_refused_while_the_pane_has_the_keys() {
    let acting = [
        press("j"),
        Command::Type { text: "x".into() },
        Command::Run {
            title: "Show keyboard shortcuts".into(),
        },
        Command::Run {
            title: "Toggle sidebar".into(),
        },
        Command::Open {
            issue: "ENG-51".into(),
        },
        Command::Quit,
    ];
    for help in [false, true] {
        for command in acting.clone() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            if help {
                runtime.app.open_help();
            }
            runtime.app.set_status("Saved");
            let at = (runtime.app.nav.dest, runtime.app.nav.screen);
            let reply = asked(&mut runtime, &tx, &mut terminal, command.clone());
            assert!(at_the_pane(&reply), "{command:?} help {help}: {reply:?}");
            assert_eq!(runtime.app.view.show_help, help, "{command:?}");
            assert!(runtime.app.view.sidebar.visible, "{command:?}");
            assert_eq!(runtime.app.selected_index(), 0, "{command:?}");
            assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), at);
            assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
            assert!(runtime.app.outbox.requests.is_empty(), "{command:?}");
            assert!(!runtime.app.should_quit, "{command:?}");
            assert!(!runtime.app.control_acted_last, "{command:?}");
            assert_eq!(keys(&runtime), Side::Pane, "{command:?}");
        }
        let (mut runtime, tx, mut terminal) = controlled();
        opened(&mut runtime, &mut terminal);
        if help {
            runtime.app.open_help();
        }
        let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
        assert_eq!(reply.error, None, "help {help}");
    }
}

/// ENG-42's pane open beside the board, which has the keys, on a
/// terminal 140 columns wide with the sidebar hidden: showing the
/// sidebar would bring the pane over the whole board.
fn beside_on_the_edge() -> (Runtime, mpsc::UnboundedSender<Asked>, Terminal<TestBackend>) {
    let (mut runtime, tx, _) = controlled();
    runtime.app.view.sidebar.visible = false;
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    runtime.touch();
    runtime.draw(&mut terminal).unwrap();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    draw_settled(&mut runtime, &mut terminal);
    assert!(!runtime.app.pane_covers_board());
    (runtime, tx, terminal)
}

/// A control command that brings the pane over the whole board
/// leaves the keys with the board, however many frames follow, and
/// the status bar says the pane waits for the person.
#[tokio::test]
async fn a_pane_the_control_channel_brings_over_the_board_waits_for_the_person() {
    let (mut runtime, tx, mut terminal) = beside_on_the_edge();
    let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
    assert_eq!(reply.error, None);
    draw_settled(&mut runtime, &mut terminal);
    assert!(runtime.app.pane_covers_board());
    assert_eq!(keys(&runtime), Side::Board);
    assert!(runtime.app.pane_waits());
    let drawn = text_of(terminal.backend().buffer(), None).join("\n");
    assert!(
        drawn.contains("the agent's terminal waits for you"),
        "{drawn}"
    );
}

/// The person's next key press gives the waiting pane the keys and
/// does nothing else: it reaches neither the agent nor the board.
#[tokio::test]
async fn the_persons_next_key_gives_a_waiting_pane_the_keys_and_nothing_else() {
    let (mut runtime, tx, mut terminal) = beside_on_the_edge();
    asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
    draw_settled(&mut runtime, &mut terminal);
    runtime.app.outbox.pane.clear();
    event::handle(&mut runtime.app, Event::Key(notation::char_key('j')));
    assert_eq!(keys(&runtime), Side::Pane);
    assert!(!typed_to_the_agent(&runtime.app));
    assert_eq!(runtime.app.selected_index(), 0);
    assert!(!runtime.app.control_acted_last);
}

/// The person's leave key closes a waiting pane, as it closes any
/// pane over the whole board.
#[tokio::test]
async fn the_leave_key_closes_a_waiting_pane() {
    let (mut runtime, tx, mut terminal) = beside_on_the_edge();
    asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
    draw_settled(&mut runtime, &mut terminal);
    let leave = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
    event::handle(&mut runtime.app, Event::Key(leave));
    assert_eq!(pane_requests(&runtime.app), 1);
    assert_eq!(keys(&runtime), Side::Board);
}

/// The person's own input ends the wait: after a resize of their
/// terminal, a pane over the whole board takes the keys.
#[tokio::test]
async fn the_persons_resize_ends_the_wait() {
    let (mut runtime, tx, mut terminal) = beside_on_the_edge();
    asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
    draw_settled(&mut runtime, &mut terminal);
    assert_eq!(keys(&runtime), Side::Board);
    terminal.backend_mut().resize(130, 40);
    event::handle(&mut runtime.app, Event::Resize(130, 40));
    runtime.touch();
    draw_settled(&mut runtime, &mut terminal);
    assert!(runtime.app.pane_covers_board());
    assert_eq!(keys(&runtime), Side::Pane);
}

/// The `OpenPane` and `ClosePane` requests queued.
fn pane_requests(app: &App) -> usize {
    app.outbox
        .requests
        .iter()
        .filter(|request| {
            matches!(
                request,
                Request::Agent(agent::Request::OpenPane { .. } | agent::Request::ClosePane)
            )
        })
        .count()
}

/// What slips past a refusal, from the control channel's hands, is
/// undone: the key for the agent, the pane's request and the keys
/// given to the pane all go, what else the action did stays, and the
/// command is refused.
#[tokio::test]
async fn the_backstop_undoes_a_key_that_slipped_past_a_refusal() {
    let (mut runtime, _tx, mut terminal) = controlled();
    opened(&mut runtime, &mut terminal);
    board_takes_the_keys(&mut runtime);
    runtime.app.outbox.pane.clear();
    runtime.app.hands = Hands::Control;
    let detail = Request::Issue(issue::Request::Detail {
        issue_id: "i1".into(),
    });
    let kept = detail.clone();
    let done = runtime.guarded(move |app| {
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let key = crate::interface::tui::pane_key::pane_key(&key).unwrap();
        app.outbox
            .pane
            .push(crate::core::entity::PaneCommand::Key(key));
        app.request(detail);
        app.request(agent::Request::ClosePane);
        app.pane.as_mut().unwrap().keys = Side::Pane;
    });
    assert_eq!(done.unwrap_err().error, Some(keyboard_only()));
    assert!(runtime.app.outbox.pane.is_empty());
    assert_eq!(pane_requests(&runtime.app), 0);
    assert_eq!(runtime.app.outbox.requests, [kept]);
    assert_eq!(keys(&runtime), Side::Board);
}

/// The states a pane can be in when a command comes.
#[derive(Debug, Clone, Copy)]
enum State {
    /// Open beside the board, which has the keys.
    BoardBeside,
    /// Open, with the keys.
    PaneHasKeys,
    /// Opening, with the keys.
    Opening,
    /// Open beside the board showing an issue's detail, which has the
    /// keys.
    DetailBeside,
    /// Open, with the keys, under the help.
    HelpOverPane,
    /// Open, with the keys, under a picker.
    PickerOverPane,
}

/// An app with ENG-42 hosted and its pane in `state`, nothing
/// queued. No frame is drawn, for speed: the frame's areas are set
/// as a 200 by 40 draw with the pane beside the board leaves them.
fn app_in(state: State) -> App {
    let mut app = app_with_issues();
    app.set_hosted(vec![Hosted {
        identifier: "ENG-42".into(),
        organization: Some("acme".into()),
        command: vec!["claude".into()],
        cwd: "/work".into(),
        status: AgentStatus::Working,
        title: String::new(),
        showable: true,
        launch_failed: None,
    }]);
    app.frame.content_area = Rect::new(26, 0, 174, 39);
    app.frame.pane_area = Rect::new(113, 0, 87, 39);
    app.frame.pane_inner = Rect::new(114, 1, 86, 38);
    app.pane_opening("ENG-42".into(), (86, 38));
    if !matches!(state, State::Opening) {
        app.pane_event(PaneEvent::Opened { cols: 86, rows: 38 }, Instant::now());
    }
    if matches!(state, State::BoardBeside | State::DetailBeside) {
        let leave = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
        event::handle(&mut app, Event::Key(leave));
        assert_eq!(app.pane.as_ref().unwrap().keys, Side::Board);
    }
    match state {
        State::DetailBeside => {
            app.open_issue_detail();
            assert_eq!(
                crate::interface::tui::keys::context(&app),
                crate::interface::tui::keys::Ctx::IssueDetail
            );
        }
        State::HelpOverPane => app.open_help(),
        State::PickerOverPane => app.open_group_by(),
        State::BoardBeside | State::PaneHasKeys | State::Opening => {}
    }
    app.outbox.pane.clear();
    app.outbox.requests.clear();
    app
}

/// `key` in the notation `tui press` reads.
fn notation_of(key: KeyEvent) -> String {
    let name = match key.code {
        KeyCode::Char(' ') => "Space".to_string(),
        KeyCode::Char('<') => "lt".to_string(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Enter => "Enter".into(),
        KeyCode::Esc => "Esc".into(),
        KeyCode::Tab => "Tab".into(),
        KeyCode::BackTab => "BackTab".into(),
        KeyCode::Backspace => "BS".into(),
        KeyCode::Delete => "Del".into(),
        KeyCode::Up => "Up".into(),
        KeyCode::Down => "Down".into(),
        KeyCode::Left => "Left".into(),
        KeyCode::Right => "Right".into(),
        KeyCode::Home => "Home".into(),
        KeyCode::End => "End".into(),
        KeyCode::PageUp => "PageUp".into(),
        KeyCode::PageDown => "PageDown".into(),
        KeyCode::F(n) => format!("F{n}"),
        other => panic!("no notation for {other:?}: teach the sweep its name"),
    };
    let mut mods = String::new();
    for (flag, prefix) in [
        (KeyModifiers::CONTROL, "C-"),
        (KeyModifiers::ALT, "A-"),
        (KeyModifiers::SHIFT, "S-"),
    ] {
        if key.modifiers.contains(flag) {
            mods.push_str(prefix);
        }
    }
    format!("<{mods}{name}>")
}

/// Every key the binding table binds, alone and after `g`, so the
/// chords are pressed too.
fn bound_presses() -> Vec<String> {
    let mut presses: Vec<String> = crate::interface::tui::keys::BINDINGS
        .iter()
        .flat_map(|binding| binding.keys.iter())
        .flat_map(|key| {
            let key = notation_of(key.example());
            [key.clone(), format!("g {key}")]
        })
        .collect();
    presses.sort();
    presses.dedup();
    presses
}

/// Every palette title offered in `state`.
fn offered_titles(state: State) -> Vec<&'static str> {
    let app = app_in(state);
    crate::interface::tui::keys::commands(
        crate::interface::tui::keys::context(&app),
        app.reaches_agents(),
    )
    .into_iter()
    .filter_map(|binding| binding.command.map(|command| command.title))
    .collect()
}

/// `g h` asked through the control channel, in linear-tui's own
/// terminal: the agent starts, but no pane opens, the keys stay on
/// the board, and the status line says `g w` opens its terminal.
/// The look and the launch are answered here, through the runtime's
/// own channel, as dispatch would answer them.
#[tokio::test]
async fn a_control_channel_g_h_never_moves_the_keys() {
    let mut app = app_with_issues();
    app.store.viewer_id = Some("me".into());
    app.handoff_settings = Some(crate::core::entity::HandoffSettings {
        terminal: crate::core::entity::Terminal::Embedded,
        handoff: None,
        here_harness: None,
        here_profile: None,
        harness_command: None,
        cmux: "cmux".into(),
        here: "/r/here".into(),
        teams: [("ENG".to_string(), vec!["/r/acme-app".into()])]
            .into_iter()
            .collect(),
        general: crate::core::entity::RepoSettings {
            harness: Some("claude".into()),
            worktree: Some(crate::core::entity::WorktreeKind::None),
            ..Default::default()
        },
        here_entry: Default::default(),
        repositories: Vec::new(),
    });
    let mut runtime = runtime_on(app);
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
    runtime.draw(&mut terminal).unwrap();
    let before = (runtime.app.hands, pane_has_the_keys(&runtime.app));

    let reply = asked(&mut runtime, &tx, &mut terminal, press("gh"));
    assert_eq!(reply.error, None);
    let inspect = runtime
        .app
        .outbox
        .requests
        .drain(..)
        .find_map(|r| match r {
            Request::Agent(agent::Request::Inspect(inspect)) => Some(inspect),
            _ => None,
        })
        .expect("g h asks to look at the repository");
    let found = crate::core::entity::Checkout {
        issue_id: inspect.issue_id,
        repository: inspect.repository,
        branch: inspect.branch,
        program: inspect.program,
        git: crate::core::entity::GitCheck::Repository,
        worktrees: Vec::new(),
        remotes: Vec::new(),
        branch_exists: false,
        program_found: true,
        cmux: inspect.cmux,
        cmux_found: false,
    };
    runtime
        .tx
        .send(Message::Inspected(Box::new(found)))
        .unwrap();
    assert!(runtime.receive());
    let launch = runtime
        .app
        .outbox
        .requests
        .drain(..)
        .find_map(|r| match r {
            Request::Agent(agent::Request::Launch(launch)) => Some(launch),
            _ => None,
        })
        .expect("what was found starts the agent");
    assert!(matches!(launch.starter, Starter::Embedded(_)));
    runtime
        .tx
        .send(Message::HandedOff(Box::new(launch)))
        .unwrap();
    assert!(runtime.receive());

    // No pane request is queued, so none can reach `carry_out_pane`.
    assert_eq!(pane_requests(&runtime.app), 0);
    assert!(runtime.app.pane.is_none());
    #[cfg(all(unix, feature = "agent-terminal"))]
    assert!(runtime.pane.is_none(), "no pane was opened");
    assert_eq!((runtime.app.hands, pane_has_the_keys(&runtime.app)), before);
    let status = runtime.app.view.status_message.clone().unwrap_or_default();
    assert!(status.ends_with("; g w opens its terminal"), "{status}");
}

/// No binding and no palette entry, from the control channel, puts
/// anything in front of the agent, opens or closes a pane, or moves
/// the keys to or from it, whatever state the pane is in. Each runs
/// on a fresh app; the runtime around it is kept, as building its
/// Linear client is slow and the client is never used here.
#[tokio::test]
async fn no_binding_or_palette_entry_reaches_the_pane_from_the_control_channel() {
    let presses = bound_presses();
    let mut runtime = runtime_on(app_with_issues());
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    for state in [
        State::BoardBeside,
        State::PaneHasKeys,
        State::Opening,
        State::DetailBeside,
        State::HelpOverPane,
        State::PickerOverPane,
    ] {
        let titles = offered_titles(state);
        let commands = titles
            .iter()
            .map(|title| Command::Run {
                title: (*title).to_string(),
            })
            .chain(presses.iter().map(|keys| press(keys)));
        for command in commands {
            runtime.app = app_in(state);
            runtime.waiting.clear();
            let before = keys(&runtime);
            // Checked as the command leaves it, before a frame;
            // `no_control_command_moves_the_keys_once_frames_are_drawn`
            // draws the frames after it too.
            let (answer, _answered) = oneshot::channel();
            tx.send((command.clone(), answer)).unwrap();
            assert!(runtime.serve_control());
            assert!(
                runtime.app.outbox.pane.is_empty(),
                "{state:?} {command:?} reached the agent"
            );
            assert_eq!(
                pane_requests(&runtime.app),
                0,
                "{state:?} {command:?} asked to open or close a pane"
            );
            assert_eq!(
                keys(&runtime),
                before,
                "{state:?} {command:?} moved the keys"
            );
        }
    }
}

/// The layouts a command can come in: the terminal's width and
/// height, and whether the sidebar is shown. At 140 columns the
/// pane is beside the board only while the sidebar is hidden.
const LAYOUTS: [(u16, u16, bool); 5] = [
    (200, 40, true),
    (200, 40, false),
    (140, 40, false),
    (140, 40, true),
    (100, 30, true),
];

/// Draw until a frame changes nothing more, as the main loop does.
fn draw_settled(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>) {
    for _ in 0..4 {
        runtime.draw(terminal).unwrap();
    }
    assert!(!runtime.will_draw(), "the frames did not settle");
}

/// Whether a key or a paste is queued for the agent.
fn typed_to_the_agent(app: &App) -> bool {
    app.outbox
        .pane
        .iter()
        .any(|command| matches!(command, PaneCommand::Key(_) | PaneCommand::Paste(_)))
}

/// No binding and no palette entry from the control channel moves
/// the keys to or from the agent's pane, puts anything in front of
/// the agent, or opens or closes a pane, even once the frames after
/// it are drawn: in every state of the pane, wide or narrow, with
/// the sidebar shown or hidden, the pane beside the board or over
/// it. Who has the keys is read both ways: the side that holds them,
/// and whether a key the person presses goes to the agent.
#[tokio::test]
async fn no_control_command_moves_the_keys_once_frames_are_drawn() {
    let presses = bound_presses();
    let mut runtime = runtime_on(app_with_issues());
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    for (width, height, sidebar) in LAYOUTS {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        for state in [
            State::BoardBeside,
            State::PaneHasKeys,
            State::Opening,
            State::DetailBeside,
            State::HelpOverPane,
            State::PickerOverPane,
        ] {
            let titles = offered_titles(state);
            let commands = titles
                .iter()
                .map(|title| Command::Run {
                    title: (*title).to_string(),
                })
                .chain(presses.iter().map(|keys| press(keys)));
            let layout = (width, height, sidebar);
            for command in commands {
                runtime.app = app_in(state);
                runtime.app.view.sidebar.visible = sidebar;
                runtime.waiting.clear();
                runtime.touch();
                draw_settled(&mut runtime, &mut terminal);
                let board_keys = matches!(state, State::BoardBeside | State::DetailBeside);
                if board_keys && keys(&runtime) == Side::Pane {
                    // The pane covers the board here, so it took the
                    // keys: the state cannot be had in this layout.
                    break;
                }
                runtime.app.outbox.pane.clear();
                runtime.app.outbox.requests.clear();
                let before = (keys(&runtime), runtime.app.pane_has_keys());
                let (answer, _answered) = oneshot::channel();
                tx.send((command.clone(), answer)).unwrap();
                assert!(runtime.serve_control());
                draw_settled(&mut runtime, &mut terminal);
                assert!(
                    !typed_to_the_agent(&runtime.app),
                    "{layout:?} {state:?} {command:?} reached the agent"
                );
                assert_eq!(
                    pane_requests(&runtime.app),
                    0,
                    "{layout:?} {state:?} {command:?} asked to open or close a pane"
                );
                assert_eq!(
                    (keys(&runtime), runtime.app.pane_has_keys()),
                    before,
                    "{layout:?} {state:?} {command:?} moved the keys"
                );
            }
        }
    }
}

/// While the pane has the keys, a palette command that would open a
/// picker or a text field over it is refused, and nothing opens: the
/// person's next keys were meant for the agent.
#[tokio::test]
async fn run_cannot_open_a_picker_or_a_text_field_over_the_pane() {
    for title in ["Change status\u{2026}", "Search in this list"] {
        let (mut runtime, tx, mut terminal) = controlled();
        opened(&mut runtime, &mut terminal);
        let reply = asked(
            &mut runtime,
            &tx,
            &mut terminal,
            Command::Run {
                title: title.into(),
            },
        );
        assert!(at_the_pane(&reply), "{title}: {reply:?}");
        assert_eq!(
            runtime.app.view.popup,
            crate::interface::tui::app::Popup::None,
            "{title}"
        );
        assert_eq!(
            runtime.app.view.input_mode,
            crate::interface::tui::app::InputMode::Normal,
            "{title}"
        );
        assert!(runtime.app.pane_has_keys(), "{title}");
    }
}

/// A view to reopen on launch, still on its way to its destination.
fn restoring(runtime: &mut Runtime) {
    let snapshot = serde_json::from_str(
        r#"{"version":1,"workspace":"/repo","cwd":"/repo","pid":1,
            "updated_at":"2026-12-01T10:00:00Z","destination":{"kind":"my_issues"},
            "screen":"issue_list","group_by":"status"}"#,
    )
    .unwrap();
    runtime.app.restore(snapshot);
    runtime.app.outbox.requests.clear();
}

/// A command the app refuses during a launch restore leaves the
/// restore where it was: the screen does not move to the team's
/// issues, nothing is fetched, and the restore goes on.
#[tokio::test]
async fn a_refused_command_leaves_a_launch_restore_where_it_was() {
    let (mut runtime, tx, mut terminal) = controlled();
    restoring(&mut runtime);
    let at = (runtime.app.nav.dest, runtime.app.nav.screen);
    let go = Command::Run {
        title: "Go to the agent working on this issue".into(),
    };
    let reply = asked(&mut runtime, &tx, &mut terminal, go);
    assert_eq!(reply.error, Some(keyboard_only()), "{reply:?}");
    assert!(runtime.app.pending_restore().is_some());
    assert!(
        runtime.app.outbox.requests.is_empty(),
        "{:?}",
        runtime.app.outbox.requests
    );
    assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), at);
}

/// A palette title that names no command, turned down during a
/// launch restore, leaves the restore where it was.
#[tokio::test]
async fn a_turned_down_title_leaves_a_launch_restore_where_it_was() {
    let (mut runtime, tx, mut terminal) = controlled();
    restoring(&mut runtime);
    let unknown = Command::Run {
        title: "No such command".into(),
    };
    let reply = asked(&mut runtime, &tx, &mut terminal, unknown);
    assert!(reply.error.is_some(), "{reply:?}");
    assert!(runtime.app.pending_restore().is_some());
    assert!(runtime.app.outbox.requests.is_empty());
}

/// A command carried out during a launch restore ends it, as a
/// person's key does: a restore still on its way goes to the
/// team's issues.
#[tokio::test]
async fn a_carried_out_command_ends_a_launch_restore() {
    let (mut runtime, tx, mut terminal) = controlled();
    restoring(&mut runtime);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
    assert_eq!(reply.error, None);
    assert!(runtime.app.pending_restore().is_none());
    assert!(!runtime.app.outbox.requests.is_empty());
}

/// How `g w` shows an agent outside linear-tui: herdr's plugin
/// focuses its pane, the `show` command brings its terminal beside
/// linear-tui, or, with `terminal = "cmux"`, a cmux agent is docked
/// beside linear-tui.
#[derive(Debug, Clone, Copy)]
enum Route {
    Herdr,
    Show,
    Cmux,
}

const ROUTES: [Route; 3] = [Route::Herdr, Route::Show, Route::Cmux];

/// The settings of `terminal = "cmux"`, the cmux program `cmux`.
fn cmux_settings() -> crate::core::entity::HandoffSettings {
    crate::core::entity::HandoffSettings {
        terminal: crate::core::entity::Terminal::Cmux,
        handoff: None,
        here_harness: None,
        here_profile: None,
        harness_command: None,
        cmux: "cmux".into(),
        here: std::path::PathBuf::from("/r/here"),
        teams: Default::default(),
        general: Default::default(),
        here_entry: Default::default(),
        repositories: Vec::new(),
    }
}

/// ENG-42 under the cursor, with an agent on it that `route` shows;
/// no host and no pane. Nothing is queued.
fn app_by(route: Route) -> App {
    let mut app = app_with_issues();
    let agents: Vec<crate::core::entity::AgentLink> = serde_json::from_str(
        r#"[{"pane":"w1:p1","agent":"claude","status":"working","issue":"ENG-42"}]"#,
    )
    .unwrap();
    match route {
        Route::Herdr => app.herdr = true,
        Route::Show => app.show = Some("dock".into()),
        Route::Cmux => app.handoff_settings = Some(cmux_settings()),
    }
    match route {
        Route::Herdr | Route::Show => app.set_agents(agents),
        Route::Cmux => app.set_cmux_agents(
            agents
                .into_iter()
                .map(|agent| crate::core::entity::AgentLink {
                    pane: "surface:7".into(),
                    source: crate::core::entity::AgentSource::Cmux,
                    ..agent
                })
                .collect(),
        ),
    }
    app.outbox.requests.clear();
    app.outbox.agents_changed = false;
    app
}

/// One note on the view in `app`, written by the person.
fn noted_on(app: &mut App) {
    app.start_note_on_view();
    app.view.note.insert('x');
    app.submit_note();
    app.view.status_message = None;
}

/// [`app_by`] in a runtime taking commands, on a 200 by 40 terminal
/// drawn once.
fn shown_by(route: Route) -> (Runtime, mpsc::UnboundedSender<Asked>, Terminal<TestBackend>) {
    let mut app = app_by(route);
    // No watch on cmux: the Cmux route's agent is set on the app, and
    // a test never runs the real cmux. The settings go back once the
    // runtime is built, so `g w` docks as with `terminal = "cmux"`.
    let settings = app.handoff_settings.take();
    let mut runtime = runtime_on(app);
    runtime.app.handoff_settings = settings;
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
    runtime.draw(&mut terminal).unwrap();
    (runtime, tx, terminal)
}

/// The herdr focus requests, `show` commands and cmux docks queued.
fn shows(app: &App) -> usize {
    app.outbox
        .requests
        .iter()
        .filter(|request| {
            matches!(
                request,
                Request::Agent(
                    agent::Request::Focus { .. }
                        | agent::Request::Show(_)
                        | agent::Request::Dock(_)
                )
            )
        })
        .count()
}

/// The notes handed to herdr for an agent.
fn delivers(app: &App) -> usize {
    app.outbox
        .requests
        .iter()
        .filter(|request| matches!(request, Request::Notes(notes::Request::Deliver(_))))
        .count()
}

/// Inside herdr with no pane open, the control channel cannot hand
/// the notes to an agent, by their key or by the palette: it is
/// refused, nothing is handed to herdr or copied, and the notes and
/// the status line are kept.
#[tokio::test]
async fn the_control_channel_cannot_hand_the_notes_to_an_agent_inside_herdr() {
    let send = [
        press("<C-s>"),
        Command::Run {
            title: "Send notes to your agent".into(),
        },
    ];
    for command in send {
        let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
        noted_on(&mut runtime.app);
        runtime.app.set_status("Saved");
        let reply = asked(&mut runtime, &tx, &mut terminal, command.clone());
        assert!(refused(&reply), "{command:?}: {reply:?}");
        assert_eq!(runtime.app.notes.len(), 1, "{command:?}");
        assert_eq!(delivers(&runtime.app), 0, "{command:?}");
        assert!(runtime.app.outbox.requests.is_empty(), "{command:?}");
        assert!(runtime.app.outbox.clipboard.is_none(), "{command:?}");
        assert_eq!(
            runtime.app.view.status_message.as_deref(),
            Some("Saved"),
            "{command:?}"
        );
    }
}

/// The control channel may still write a note on the board inside
/// herdr; only handing the notes to an agent is the person's.
#[tokio::test]
async fn the_control_channel_may_write_a_note_inside_herdr() {
    let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("N"));
    assert_eq!(reply.error, None, "{reply:?}");
    let reply = asked(
        &mut runtime,
        &tx,
        &mut terminal,
        Command::Type { text: "x".into() },
    );
    assert_eq!(reply.error, None, "{reply:?}");
    let reply = asked(&mut runtime, &tx, &mut terminal, press("<A-Enter>"));
    assert_eq!(reply.error, None, "{reply:?}");
    assert_eq!(runtime.app.notes.len(), 1);
}

/// The person's `Ctrl+S` inside herdr still hands the notes to the
/// agent, after the control channel's was refused.
#[tokio::test]
async fn the_persons_ctrl_s_still_hands_the_notes_to_herdr() {
    let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
    noted_on(&mut runtime.app);
    asked(&mut runtime, &tx, &mut terminal, press("<C-s>"));
    person_presses(&mut runtime.app, "<C-s>");
    assert_eq!(delivers(&runtime.app), 1);
    assert!(runtime.app.notes.is_empty());
}

/// A headless instance inside herdr refuses `Ctrl+S` before
/// anything is held.
#[tokio::test]
async fn a_headless_instance_refuses_to_hand_the_notes_to_herdr() {
    let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
    runtime.hold_external();
    noted_on(&mut runtime.app);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-s>"));
    assert!(refused(&reply), "{reply:?}");
    runtime.send_queued(Instant::now());
    assert!(runtime.held.is_empty(), "{:?}", runtime.held);
    assert_eq!(runtime.app.notes.len(), 1);
}

/// `g w` and its palette entry, as the control channel sends them.
/// The `g` of `press "g w"` stands as any key before a refused one
/// does, so it ends the status line, as a person's key would.
#[derive(Debug, Clone, Copy)]
enum Go {
    Keys,
    Palette,
}

/// Ask the control channel to go to the agent `how`; the reply to
/// what was refused, or carried out.
fn go_to_the_agent(
    runtime: &mut Runtime,
    tx: &mpsc::UnboundedSender<Asked>,
    terminal: &mut Terminal<TestBackend>,
    how: Go,
    before: impl FnOnce(&mut Runtime),
) -> Reply {
    let last = match how {
        Go::Keys => press("g w"),
        Go::Palette => Command::Run {
            title: "Go to the agent working on this issue".into(),
        },
    };
    before(runtime);
    asked(runtime, tx, terminal, last)
}

/// The control channel shows no agent through herdr, a `show`
/// command or a cmux dock: `g w` and its palette entry are refused,
/// nothing is asked of herdr, run or docked, and the agents list is
/// not read again;
/// the palette's leaves the status line as it was.
#[tokio::test]
async fn the_control_channel_cannot_show_an_agent_through_herdr_or_a_show_command() {
    for route in ROUTES {
        for how in [Go::Keys, Go::Palette] {
            let (mut runtime, tx, mut terminal) = shown_by(route);
            let reply = go_to_the_agent(&mut runtime, &tx, &mut terminal, how, |runtime| {
                runtime.app.outbox.requests.clear();
                runtime.app.outbox.agents_changed = false;
                runtime.app.set_status("Saved");
            });
            assert!(refused(&reply), "{route:?} {how:?}: {reply:?}");
            assert_eq!(shows(&runtime.app), 0, "{route:?} {how:?}");
            assert!(
                runtime.app.outbox.requests.is_empty(),
                "{route:?} {how:?}: {:?}",
                runtime.app.outbox.requests
            );
            assert!(!runtime.app.outbox.agents_changed, "{route:?} {how:?}");
            let status = match how {
                Go::Keys => None,
                Go::Palette => Some("Saved"),
            };
            assert_eq!(
                runtime.app.view.status_message.as_deref(),
                status,
                "{route:?} {how:?}"
            );
        }
    }
}

/// With no agent on the issue, `g w` from the control channel is
/// refused all the same: it is not the control channel's to ask.
#[tokio::test]
async fn g_w_from_the_control_channel_is_refused_with_no_agent_on_the_issue() {
    for route in ROUTES {
        let (mut runtime, tx, mut terminal) = shown_by(route);
        runtime.app.set_agents(vec![]);
        runtime.app.set_cmux_agents(vec![]);
        runtime.app.outbox.agents_changed = false;
        let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
        assert!(refused(&reply), "{route:?}: {reply:?}");
        assert_eq!(runtime.app.view.status_message, None, "{route:?}");
        assert!(!runtime.app.outbox.agents_changed, "{route:?}");
    }
}

/// A headless instance refuses `g w` through herdr, a `show`
/// command or a cmux dock before anything is held.
#[tokio::test]
async fn a_headless_instance_refuses_g_w_through_herdr_or_a_show_command() {
    for route in ROUTES {
        let (mut runtime, tx, mut terminal) = shown_by(route);
        runtime.hold_external();
        let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
        assert!(refused(&reply), "{route:?}: {reply:?}");
        runtime.send_queued(Instant::now());
        assert!(runtime.held.is_empty(), "{route:?}: {:?}", runtime.held);
    }
}

/// The palette's `g w` refused during a launch restore leaves the
/// restore where it was: nothing is asked of herdr or run, and the
/// screen stays. (A `g` pressed first ends the restore as any key
/// carried out does.)
#[tokio::test]
async fn a_refused_g_w_through_herdr_or_a_show_command_leaves_a_launch_restore() {
    for route in ROUTES {
        let (mut runtime, tx, mut terminal) = shown_by(route);
        restoring(&mut runtime);
        let at = (runtime.app.nav.dest, runtime.app.nav.screen);
        let reply = go_to_the_agent(&mut runtime, &tx, &mut terminal, Go::Palette, |_| {});
        assert!(refused(&reply), "{route:?}: {reply:?}");
        assert!(runtime.app.pending_restore().is_some(), "{route:?}");
        assert!(
            runtime.app.outbox.requests.is_empty(),
            "{route:?}: {:?}",
            runtime.app.outbox.requests
        );
        assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), at);
    }
}

/// What a key leaves on screen and asks for, to compare two ways of
/// getting there.
fn outcome(app: &App) -> String {
    format!(
        "{:?}",
        (
            &app.outbox.requests,
            app.nav.dest,
            app.nav.screen,
            app.selected_index(),
            &app.view.popup,
            app.view.input_mode,
            app.view.show_help,
            app.view.sidebar.visible,
            app.should_quit,
        )
    )
}

/// The person presses `keys`, in `tui press` notation.
fn person_presses(app: &mut App, keys: &str) {
    for key in notation::parse(keys).unwrap() {
        event::handle(app, Event::Key(key));
    }
}

/// A chord the control channel begins is gone when its command ends:
/// the person's next key is read on its own.
#[tokio::test]
async fn a_chord_the_control_channel_begins_ends_with_its_command() {
    let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("g"));
    assert_eq!(reply.error, None, "{reply:?}");
    assert_eq!(runtime.app.view.pending_chord, None);
    person_presses(&mut runtime.app, "w");
    assert_eq!(shows(&runtime.app), 0, "{:?}", runtime.app.outbox.requests);
}

/// A batch of the control channel may use a chord within itself.
#[tokio::test]
async fn a_control_batch_may_use_a_chord_within_itself() {
    let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
    asked(&mut runtime, &tx, &mut terminal, press("j"));
    assert_eq!(runtime.app.selected_index(), 1);
    let reply = asked(&mut runtime, &tx, &mut terminal, press("g g"));
    assert_eq!(reply.error, None, "{reply:?}");
    assert_eq!(runtime.app.selected_index(), 0);
    assert_eq!(runtime.app.view.pending_chord, None);
}

/// A chord the person began is not finished by a control command,
/// carried out or refused, and is theirs again after it: their next
/// key finishes it.
#[tokio::test]
async fn the_persons_chord_is_not_finished_by_a_control_command() {
    let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
    person_presses(&mut runtime.app, "g");
    assert_eq!(runtime.app.view.pending_chord, Some('g'));
    let reply = asked(&mut runtime, &tx, &mut terminal, press("w"));
    assert_eq!(reply.error, None, "{reply:?}");
    assert_eq!(shows(&runtime.app), 0, "{:?}", runtime.app.outbox.requests);
    assert_eq!(runtime.app.view.pending_chord, Some('g'));
    let go = Command::Run {
        title: "Go to the agent working on this issue".into(),
    };
    let reply = asked(&mut runtime, &tx, &mut terminal, go);
    assert!(refused(&reply), "{reply:?}");
    assert_eq!(runtime.app.view.pending_chord, Some('g'));
    person_presses(&mut runtime.app, "w");
    assert_eq!(shows(&runtime.app), 1, "{:?}", runtime.app.outbox.requests);
}

/// For every key that begins a chord: the control channel pressing
/// it alone, then the person pressing any bound key, acts as the
/// person's key alone; and the person pressing it, then the control
/// channel pressing any bound key, acts as the control channel's key
/// alone, the person's chord kept for them.
#[tokio::test]
async fn no_chord_is_finished_across_the_person_and_the_control_channel() {
    let mut runtime = runtime_on(app_with_issues());
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    let fresh = || {
        let mut app = app_by(Route::Herdr);
        noted_on(&mut app);
        app
    };
    let singles: Vec<String> = bound_presses()
        .into_iter()
        .filter(|keys| !keys.contains(' '))
        .collect();
    let prefixes: Vec<&String> = singles
        .iter()
        .filter(|keys| {
            let mut app = fresh();
            person_presses(&mut app, keys);
            app.view.pending_chord.is_some()
        })
        .collect();
    assert!(!prefixes.is_empty(), "no key begins a chord");
    let control = |runtime: &mut Runtime, keys: &str| {
        let (answer, _answered) = oneshot::channel();
        tx.send((press(keys), answer)).unwrap();
        assert!(runtime.serve_control());
        runtime.waiting.clear();
    };
    for prefix in &prefixes {
        for second in &singles {
            runtime.app = fresh();
            control(&mut runtime, prefix);
            runtime.app.outbox.requests.clear();
            person_presses(&mut runtime.app, second);
            let across = outcome(&runtime.app);
            let mut alone = fresh();
            person_presses(&mut alone, second);
            assert_eq!(
                across,
                outcome(&alone),
                "the control channel's {prefix} then the person's {second}"
            );

            runtime.app = fresh();
            person_presses(&mut runtime.app, prefix);
            control(&mut runtime, second);
            let across = outcome(&runtime.app);
            let chord = runtime.app.view.pending_chord;
            runtime.app = fresh();
            control(&mut runtime, second);
            assert_eq!(
                across,
                outcome(&runtime.app),
                "the person's {prefix} then the control channel's {second}"
            );
            let mut theirs = fresh();
            person_presses(&mut theirs, prefix);
            assert_eq!(
                chord, theirs.view.pending_chord,
                "the person's {prefix} then the control channel's {second}"
            );
        }
    }
}

/// The person's own `g w` still shows the agent through herdr, the
/// `show` command or a cmux dock, after the control channel's was
/// refused.
#[tokio::test]
async fn the_persons_g_w_still_shows_the_agent_through_herdr_or_a_show_command() {
    for route in ROUTES {
        let (mut runtime, tx, mut terminal) = shown_by(route);
        asked(&mut runtime, &tx, &mut terminal, press("gw"));
        for c in "gw".chars() {
            event::handle(&mut runtime.app, Event::Key(notation::char_key(c)));
        }
        let expected = match route {
            Route::Herdr => agent::Request::Focus {
                pane: "w1:p1".into(),
            },
            Route::Show => agent::Request::Show(crate::core::entity::Show {
                command: "dock".into(),
                identifier: "ENG-42".into(),
                pane: "w1:p1".into(),
            }),
            Route::Cmux => agent::Request::Dock(crate::core::entity::Dock {
                cmux: runtime.app.cmux_place().unwrap(),
                identifier: "ENG-42".into(),
                surface: "surface:7".into(),
                window: None,
                docked: None,
            }),
        };
        assert_eq!(
            runtime.app.outbox.requests,
            [Request::Agent(expected)],
            "{route:?}"
        );
        assert!(runtime.app.outbox.agents_changed, "{route:?}");
    }
}

/// No binding (alone and after `g`) and no palette entry from the
/// control channel asks herdr to focus an agent, runs the `show`
/// command, docks a cmux agent, or hands the notes to an agent, even
/// once the frames after it are drawn: with a herdr agent on the
/// issue, with a `show` command set, and with a cmux agent and
/// `terminal = "cmux"`, on the list and in the issue's detail, a
/// note written.
#[tokio::test]
async fn no_control_command_reaches_an_agent_through_herdr_or_a_show_command() {
    let presses = bound_presses();
    let mut runtime = runtime_on(app_with_issues());
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
    for route in ROUTES {
        for detail in [false, true] {
            let fresh = || {
                let mut app = app_by(route);
                noted_on(&mut app);
                if detail {
                    app.open_issue_detail();
                    app.outbox.requests.clear();
                }
                app
            };
            let app = fresh();
            let titles: Vec<&str> = crate::interface::tui::keys::commands(
                crate::interface::tui::keys::context(&app),
                app.reaches_agents(),
            )
            .into_iter()
            .filter_map(|binding| binding.command.map(|command| command.title))
            .collect();
            assert!(
                titles.contains(&"Go to the agent working on this issue"),
                "{route:?} detail {detail}: {titles:?}"
            );
            let commands = titles
                .iter()
                .map(|title| Command::Run {
                    title: (*title).to_string(),
                })
                .chain(presses.iter().map(|keys| press(keys)));
            for command in commands {
                runtime.app = fresh();
                runtime.waiting.clear();
                runtime.touch();
                draw_settled(&mut runtime, &mut terminal);
                runtime.app.outbox.requests.clear();
                let (answer, _answered) = oneshot::channel();
                tx.send((command.clone(), answer)).unwrap();
                assert!(runtime.serve_control());
                draw_settled(&mut runtime, &mut terminal);
                assert_eq!(
                    shows(&runtime.app),
                    0,
                    "{route:?} detail {detail} {command:?} showed an agent"
                );
                assert_eq!(
                    delivers(&runtime.app),
                    0,
                    "{route:?} detail {detail} {command:?} handed the notes to an agent"
                );
            }
        }
    }
}
