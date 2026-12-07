//! The engine against stub hosts on real PTYs, and its parts on their own:
//! the hold, the reader, the paste, and the scrolled mirror.

use std::path::Path;
use std::time::{Duration, Instant};

use ghostty_vt::terminal::{Event as TermEvent, Mode, Options, ScrollViewport};
use ghostty_vt::{Terminal, snapshot};

use super::paste::{INPUT_MAX, PASTE_MARKERS, input_frames};
use super::*;
use crate::core::entity::{
    AgentStatus, PaneCell, PaneColor, PaneCommand, PaneEvent, PaneKey, PaneKeyCode, PaneModes,
    PaneScreen, PaneWide,
};
use crate::infra::agent_host::SCROLLBACK;
use crate::infra::agent_host::client;
use crate::infra::agent_host::host::ATTACH_WAIT;
use crate::infra::agent_host::support::{
    PATIENCE, Running, ask_until, scratch, start, stuck_in_a_long_sequence,
};

fn terminal() -> Terminal {
    sized(80, 24)
}

fn sized(cols: u16, rows: u16) -> Terminal {
    Terminal::new(Options {
        cols,
        rows,
        max_scrollback: SCROLLBACK,
    })
    .unwrap()
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Settled before the engine was built: the hold is mode 2026, it is
/// told as an event, and a snapshot carries it.
#[test]
fn a_hold_reads_as_mode_2026_and_is_told_as_an_event() {
    let mut term = terminal();
    term.vt_write(b"\x1b[?2026h");
    assert!(term.mode(Mode::SYNC_OUTPUT).unwrap());
    assert!(
        term.events()
            .any(|event| event == TermEvent::RenderHold(true))
    );
    let twin = snapshot::Decoder::from_slice(&snapshot::encode(&term).unwrap())
        .decode()
        .unwrap();
    assert!(twin.mode(Mode::SYNC_OUTPUT).unwrap()); // an attach inside a hold sees it
    term.vt_write(b"\x1b[?2026l");
    assert!(!term.mode(Mode::SYNC_OUTPUT).unwrap());
}

// The hold.

/// A frame drawn inside a hold is kept back until the limit.
#[test]
fn a_held_frame_is_kept_back() {
    let t = Instant::now();
    let mut hold = Hold::new(HOLD_LIMIT);
    assert!(!hold.after_batch(true, t));
    assert_eq!(hold.deadline(), Some(t + ms(150)));
}

/// A frame held for 150 ms is shown anyway.
#[test]
fn a_frame_held_150_ms_is_shown() {
    let t = Instant::now();
    let mut hold = Hold::new(HOLD_LIMIT);
    assert!(!hold.after_batch(true, t));
    assert!(hold.after_batch(true, t + ms(150)));
}

/// The end of a hold shows the frame at once, and leaves no deadline.
#[test]
fn ending_the_hold_shows_the_frame_at_once() {
    let t = Instant::now();
    let mut hold = Hold::new(HOLD_LIMIT);
    assert!(!hold.after_batch(true, t));
    assert!(hold.after_batch(false, t + ms(10)));
    assert_eq!(hold.deadline(), None);
}

/// A hold that goes on batch after batch keeps the limit of its first.
#[test]
fn a_hold_that_goes_on_does_not_push_the_limit_back() {
    let t = Instant::now();
    let mut hold = Hold::new(HOLD_LIMIT);
    for later in [0, 50, 100] {
        assert!(!hold.after_batch(true, t + ms(later)));
        assert_eq!(hold.deadline(), Some(t + ms(150)));
    }
}

/// A picture forced at the limit starts the next 150 ms.
#[test]
fn a_picture_forced_at_the_limit_starts_the_next_150_ms() {
    let t = Instant::now();
    let mut hold = Hold::new(HOLD_LIMIT);
    assert!(!hold.after_batch(true, t));
    assert!(hold.after_batch(true, t + ms(150)));
    assert!(!hold.after_batch(true, t + ms(160)));
    assert_eq!(hold.deadline(), Some(t + ms(300)));
}

/// A hold that begins after a frame was shown has a clock of its own.
#[test]
fn a_new_hold_after_a_shown_frame_starts_its_own_clock() {
    let t = Instant::now();
    let mut hold = Hold::new(HOLD_LIMIT);
    assert!(hold.after_batch(false, t));
    assert!(!hold.after_batch(true, t + ms(200)));
    assert_eq!(hold.deadline(), Some(t + ms(350)));
}

// The reader.

/// What a terminal of `cols` by `rows` shows once fed `bytes`.
fn read(cols: u16, rows: u16, bytes: &[u8]) -> PaneScreen {
    let mut term = sized(cols, rows);
    term.vt_write(bytes);
    Reader::new().unwrap().read(&term).unwrap()
}

fn cell(screen: &PaneScreen, x: u16, y: u16) -> &PaneCell {
    screen.cell(x, y).expect("the cell is on the screen")
}

/// Palette, default and RGB colours stay apart, as the program set them.
#[test]
fn palette_default_and_rgb_colours_are_kept_apart() {
    let screen = read(80, 24, b"\x1b[31mA\x1b[38;5;200mB\x1b[38;2;1;2;3mC\x1b[0mD");
    let fg: Vec<PaneColor> = (0..4).map(|x| cell(&screen, x, 0).fg).collect();
    assert_eq!(
        fg,
        [
            PaneColor::Indexed(1),
            PaneColor::Indexed(200),
            PaneColor::Rgb(1, 2, 3),
            PaneColor::Default
        ]
    );
    let screen = read(80, 24, b"\x1b[41mA\x1b[48;5;200mB\x1b[48;2;1;2;3mC");
    let bg: Vec<PaneColor> = (0..3).map(|x| cell(&screen, x, 0).bg).collect();
    assert_eq!(
        bg,
        [
            PaneColor::Indexed(1),
            PaneColor::Indexed(200),
            PaneColor::Rgb(1, 2, 3)
        ]
    );
}

/// A cell with no text but a background, as an erase leaves it, keeps it.
#[test]
fn a_cell_with_only_a_background_keeps_it() {
    let screen = read(80, 24, b"\x1b[44m\x1b[K");
    assert_eq!(cell(&screen, 5, 0).text, "");
    assert_eq!(cell(&screen, 5, 0).bg, PaneColor::Indexed(4));
    let screen = read(80, 24, b"\x1b[48;2;9;8;7m\x1b[K");
    assert_eq!(cell(&screen, 5, 0).bg, PaneColor::Rgb(9, 8, 7));
}

/// Bold, faint, italic, underline, inverse and strikethrough are read.
#[test]
fn attributes_are_read() {
    let screen = read(80, 24, b"\x1b[1;2;3;4;7;9mX");
    let x = cell(&screen, 0, 0);
    assert_eq!(x.text, "X");
    assert!(x.bold && x.faint && x.italic && x.underline && x.inverse && x.strikethrough);
}

/// A wide character is one cell with the text and a spacer after it.
#[test]
fn a_wide_character_is_a_cell_and_a_spacer() {
    let screen = read(80, 24, "中a".as_bytes());
    let row: Vec<(PaneWide, &str)> = (0..3)
        .map(|x| (cell(&screen, x, 0).wide, cell(&screen, x, 0).text.as_str()))
        .collect();
    assert_eq!(
        row,
        [
            (PaneWide::Wide, "中"),
            (PaneWide::Spacer, ""),
            (PaneWide::Narrow, "a")
        ]
    );
}

/// A wide character with one column left in its row goes to the next.
#[test]
fn a_wide_character_that_does_not_fit_the_row_wraps() {
    let screen = read(4, 3, "abc中".as_bytes());
    assert_eq!(cell(&screen, 3, 0).wide, PaneWide::Narrow);
    assert_eq!(cell(&screen, 3, 0).text, "");
    assert_eq!(cell(&screen, 0, 1).wide, PaneWide::Wide);
}

/// Every row has a cell for every column, printed or not.
#[test]
fn every_row_has_every_column() {
    let screen = read(7, 3, b"");
    assert_eq!((screen.cols, screen.rows), (7, 3));
    assert_eq!(screen.cells.len(), 21);
}

/// Text concealed (SGR 8) is read as concealed, and text after the
/// conceal is lifted (SGR 28) is not.
#[test]
fn concealed_text_is_read_as_concealed() {
    let screen = read(80, 24, b"\x1b[8mA\x1b[28mB");
    assert!(cell(&screen, 0, 0).concealed);
    assert!(!cell(&screen, 1, 0).concealed);
}

/// The cursor is where the program left it, and none when it hid it.
#[test]
fn the_cursor_is_where_the_program_left_it() {
    let mut term = terminal();
    let mut reader = Reader::new().unwrap();
    term.vt_write(b"ab");
    assert_eq!(reader.read(&term).unwrap().cursor, Some((2, 0)));
    term.vt_write(b"\x1b[?25l");
    assert_eq!(reader.read(&term).unwrap().cursor, None);
}

// Reading back: what the binding leaves open, settled first.

/// A terminal of `cols` by `rows` that printed `line 0` to `line 49`.
fn printed_50(cols: u16, rows: u16) -> Terminal {
    let mut term = sized(cols, rows);
    for n in 0..50 {
        term.vt_write(format!("line {n}\r\n").as_bytes());
    }
    term
}

/// Settled before the engine scrolled: a mirror decoded from the host's
/// snapshot has the host's scrollback, so a pane opened after the agent
/// printed can read it back.
#[test]
fn a_decoded_mirror_has_the_hosts_scrollback() {
    let host = printed_50(20, 5);
    let mirror = snapshot::Decoder::from_slice(&snapshot::encode(&host).unwrap())
        .decode()
        .unwrap();
    assert_eq!(
        mirror.scrollback_rows().unwrap(),
        host.scrollback_rows().unwrap()
    );
    assert!(mirror.scrollback_rows().unwrap() > 0);
}

/// Settled before the engine scrolled: a view scrolled back stays where
/// it is while the agent prints, and only grows further from the bottom.
#[test]
fn the_viewport_stays_put_while_the_agent_prints() {
    let mut term = printed_50(20, 5);
    let mut reader = Reader::new().unwrap();
    term.scroll_viewport(ScrollViewport::Delta(-10));
    let before = reader.read(&term).unwrap();
    term.vt_write(b"more\r\nmore\r\n");
    let after = reader.read(&term).unwrap();
    assert_eq!(text(&before), text(&after));
    assert_eq!(after.scrolled_back, before.scrolled_back + 2);
}

/// A screen says how many rows its view is above the bottom.
#[test]
fn a_screen_says_how_far_back_it_is() {
    let mut term = printed_50(20, 5);
    let mut reader = Reader::new().unwrap();
    term.scroll_viewport(ScrollViewport::Delta(-10));
    assert_eq!(reader.read(&term).unwrap().scrolled_back, 10);
    term.scroll_viewport(ScrollViewport::Bottom);
    assert_eq!(reader.read(&term).unwrap().scrolled_back, 0);
}

/// A screen carries the modes that route a paste and the wheel.
#[test]
fn a_screen_carries_the_modes_that_route_a_paste_and_the_wheel() {
    let mut term = terminal();
    let mut reader = Reader::new().unwrap();
    term.vt_write(b"\x1b[?2004h\x1b[?1000h\x1b[?1049h");
    assert_eq!(
        reader.read(&term).unwrap().modes,
        PaneModes {
            bracketed_paste: true,
            mouse_tracking: true,
            alternate_screen: true,
            ..PaneModes::default()
        }
    );
    term.vt_write(b"\x1b[?2004l\x1b[?1000l\x1b[?1049l");
    assert_eq!(reader.read(&term).unwrap().modes, PaneModes::default());
}

/// A screen says when the agent tracks the mouse only in X10's mode 9,
/// which reports no wheel, and not once a mode that does is on.
#[test]
fn a_screen_says_when_the_mouse_is_tracked_only_in_x10_mode() {
    let mut term = terminal();
    let mut reader = Reader::new().unwrap();
    term.vt_write(b"\x1b[?9h");
    let modes = reader.read(&term).unwrap().modes;
    assert!(modes.mouse_tracking && modes.mouse_x10_only, "{modes:?}");
    term.vt_write(b"\x1b[?1000h");
    assert!(!reader.read(&term).unwrap().modes.mouse_x10_only);
}

/// A mirror keeps as much scrollback as its host.
#[test]
fn a_mirror_keeps_as_much_scrollback_as_the_host() {
    let host = printed_50(20, 5);
    let mut mirror = snapshot::Decoder::from_slice(&snapshot::encode(&host).unwrap())
        .decode()
        .unwrap();
    keep_the_hosts_scrollback(&mut mirror).unwrap();
    assert_eq!(mirror.scrollback_max_bytes().unwrap(), Some(SCROLLBACK));
}

// The engine, against stub agents.

/// The screen as text, one line per row.
fn text(screen: &PaneScreen) -> String {
    let mut lines = Vec::new();
    for y in 0..screen.rows {
        let mut line = String::new();
        for x in 0..screen.cols {
            let cell = cell(screen, x, y);
            match (cell.wide, cell.text.as_str()) {
                (PaneWide::Spacer, _) => {}
                (_, "") => line.push(' '),
                (_, text) => line.push_str(text),
            }
        }
        lines.push(line.trim_end().to_owned());
    }
    lines.join("\n")
}

fn screens(events: &[PaneEvent]) -> impl Iterator<Item = &PaneScreen> {
    events.iter().filter_map(|event| match event {
        PaneEvent::Screen(screen) => Some(screen),
        _ => None,
    })
}

fn lost(events: &[PaneEvent]) -> Option<&str> {
    events.iter().find_map(|event| match event {
        PaneEvent::Lost(reason) => Some(reason.as_str()),
        _ => None,
    })
}

fn is_opened(event: &PaneEvent) -> bool {
    matches!(event, PaneEvent::Opened { .. })
}

/// A pane, with everything it has told so far and the text of its
/// newest screen.
struct Watched {
    pane: Pane,
    events: Vec<PaneEvent>,
    newest: String,
}

fn watch(pane: Pane) -> Watched {
    Watched {
        pane,
        events: Vec::new(),
        newest: String::new(),
    }
}

/// Poll every 5 ms, collecting the events and the text of the newest
/// screen, until `done` holds for all the events so far and that text,
/// or fail at the deadline.
async fn until(watched: &mut Watched, what: &str, done: impl Fn(&[PaneEvent], &str) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let polled = watched.pane.poll();
        if let Some(screen) = screens(&polled).last() {
            watched.newest = text(screen);
        }
        watched.events.extend(polled);
        if done(&watched.events, &watched.newest) {
            return;
        }
        let told: Vec<String> = watched
            .events
            .iter()
            .map(|event| match event {
                PaneEvent::Screen(_) => "Screen".to_owned(),
                other => format!("{other:?}"),
            })
            .collect();
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within {PATIENCE:?}; the events were {told:?}, \
             and the screen is:\n{}",
            watched.newest
        );
        tokio::time::sleep(ms(5)).await;
    }
}

fn open(state: &Path) -> Watched {
    watch(Pane::open(state, "ENG-42", 80, 24, None, None))
}

/// Open ENG-42 at `cols` by `rows` and wait for `Opened`.
async fn opened(state: &Path, cols: u16, rows: u16) -> Watched {
    attached(Pane::open(state, "ENG-42", cols, rows, None, None)).await
}

/// A hold's limit no test outlasts.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Open ENG-42 at 80 by 24, holding a frame for up to `hold_limit`, and
/// wait for `Opened`.
async fn opened_holding(state: &Path, hold_limit: Duration) -> Watched {
    attached(Pane::open_with(
        state,
        "ENG-42",
        80,
        24,
        hold_limit,
        CLOSE_GRACE,
    ))
    .await
}

async fn attached(pane: Pane) -> Watched {
    let mut watched = watch(pane);
    until(&mut watched, "the attach", |events, _| {
        events.iter().any(is_opened)
    })
    .await;
    watched
}

fn typed(c: char) -> PaneCommand {
    PaneCommand::Key(PaneKey {
        code: PaneKeyCode::Char(c),
        ctrl: false,
        alt: false,
        shift: false,
        text: Some(c.to_string()),
    })
}

fn enter() -> PaneCommand {
    PaneCommand::Key(PaneKey {
        code: PaneKeyCode::Enter,
        ctrl: false,
        alt: false,
        shift: false,
        text: None,
    })
}

/// Opening shows what the agent printed before, after `Opened`.
#[tokio::test(flavor = "current_thread")]
async fn opening_shows_what_the_agent_already_printed() {
    let host = start("pane-a", "printf 'hello\\n'; cat");
    let mut pane = open(&host.state_dir());
    until(&mut pane, "hello", |events, text| {
        events.iter().any(is_opened) && text.contains("hello")
    })
    .await;
    let first = pane
        .events
        .iter()
        .find(|event| matches!(event, PaneEvent::Opened { .. } | PaneEvent::Screen(_)));
    assert_eq!(first, Some(&PaneEvent::Opened { cols: 80, rows: 24 }));
    let screen = screens(&pane.events).last().unwrap();
    assert_eq!((screen.cols, screen.rows), (80, 24));
}

/// `open` returns at once; the attach, held back by the host, is told later.
#[tokio::test(flavor = "current_thread")]
async fn open_returns_at_once_and_the_attach_is_told_later() {
    let host = stuck_in_a_long_sequence("pane-b").await;
    let started = Instant::now();
    let mut pane = open(&host.state_dir());
    assert!(started.elapsed() < ms(500), "{:?}", started.elapsed());
    assert_eq!(pane.pane.poll(), []);
    tokio::time::sleep(ms(300)).await;
    assert_eq!(pane.pane.poll(), []);
    host.release();
    until(&mut pane, "the attach and `ended`", |events, text| {
        events.iter().any(is_opened) && text.contains("ended")
    })
    .await;
}

/// An attach the host refuses is lost, in the host's own words.
#[tokio::test(flavor = "current_thread")]
async fn an_attach_the_host_refuses_is_told_as_lost_in_the_hosts_words() {
    let host = stuck_in_a_long_sequence("pane-c").await;
    let started = Instant::now();
    let mut pane = open(&host.state_dir());
    until(&mut pane, "the refusal", |events, _| lost(events).is_some()).await;
    assert!(started.elapsed() >= ms(1900), "{:?}", started.elapsed());
    let reason = lost(&pane.events).unwrap();
    assert!(reason.contains("inside one escape sequence"), "{reason}");
    assert!(!pane.events.iter().any(is_opened));
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_ne!(hello.status, AgentStatus::Done);
}

/// Closing a pane whose attach waits leaves the host to be attached
/// again. The pane is closed only once the host holds its attach as
/// waiting, and the close lets go of it: sooner than the host's refusal
/// (`ATTACH_WAIT`) or the engine's own limit (`ATTACH_LIMIT`), either of
/// which would let go of it anyway.
#[tokio::test(flavor = "current_thread")]
async fn closing_while_the_attach_waits_leaves_the_host_as_it_was() {
    let host = stuck_in_a_long_sequence("pane-d").await;
    let mut waiting = open(&host.state_dir());
    host.until_waiting(1).await;
    assert_eq!(waiting.pane.poll(), []);
    let closed = Instant::now();
    drop(waiting);
    host.until_waiting(0).await;
    assert!(closed.elapsed() < ATTACH_WAIT, "{:?}", closed.elapsed());
    host.release();
    let mut pane = open(&host.state_dir());
    until(&mut pane, "the attach and `ended`", |events, text| {
        events.iter().any(is_opened) && text.contains("ended")
    })
    .await;
}

/// The agent's terminal takes the pane's size.
#[tokio::test(flavor = "current_thread")]
async fn the_agent_takes_the_panes_size() {
    // The stub waits for a line, so it asks for its size only after the
    // attach, however slow the machine.
    let host = start("pane-e", "read x; stty size; cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    pane.pane.send(enter());
    until(&mut pane, "the size", |_, text| text.contains("24 80")).await;
}

/// A key typed in the pane reaches the agent.
#[tokio::test(flavor = "current_thread")]
async fn a_key_reaches_the_agent() {
    let host = start("pane-f", "cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    for command in [typed('p'), typed('i'), typed('n'), typed('g'), enter()] {
        pane.pane.send(command);
    }
    until(&mut pane, "ping twice", |_, text| {
        text.matches("ping").count() >= 2
    })
    .await;
}

/// A key's echo is published at once, not after a wait.
#[tokio::test(flavor = "current_thread")]
async fn a_keys_echo_is_published_without_a_wait() {
    let host = start("pane-g", "cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "the first screen", |events, _| {
        screens(events).next().is_some()
    })
    .await;
    let sent = Instant::now();
    pane.pane.send(typed('x'));
    until(&mut pane, "the echo", |_, text| text.contains('x')).await;
    assert!(sent.elapsed() < ms(500), "{:?}", sent.elapsed());
}

/// A resize reaches the agent, and the screen comes back at the new size.
#[tokio::test(flavor = "current_thread")]
async fn a_resize_reaches_the_agent_and_the_screen() {
    let host = start("pane-h", "cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    pane.pane.send(PaneCommand::Resize { cols: 60, rows: 20 });
    until(&mut pane, "a screen of 60 by 20", |events, _| {
        screens(events).any(|screen| (screen.cols, screen.rows) == (60, 20))
    })
    .await;
}

/// A second pane on the same agent that attaches at another size gives
/// the agent its size, and the first pane is told the size it took.
#[tokio::test(flavor = "current_thread")]
async fn a_size_another_attacher_gives_the_agent_is_told() {
    let host = start("pane-z", "cat");
    let mut first = opened(&host.state_dir(), 80, 24).await;
    let _second = opened(&host.state_dir(), 60, 20).await;
    until(&mut first, "the second pane's size", |events, _| {
        events.contains(&PaneEvent::Resized { cols: 60, rows: 20 })
    })
    .await;
}

/// A resize beyond what a host allows is clamped to its limits, not lost.
#[tokio::test(flavor = "current_thread")]
async fn a_resize_beyond_the_hosts_limits_is_clamped() {
    let host = start("pane-i", "cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    pane.pane.send(PaneCommand::Resize {
        cols: 5000,
        rows: 5000,
    });
    until(&mut pane, "a screen of 1000 by 500", |events, _| {
        lost(events).is_some()
            || screens(events).any(|screen| (screen.cols, screen.rows) == (1000, 500))
    })
    .await;
    assert_eq!(lost(&pane.events), None);
}

/// A title and a state the agent sets are told.
#[tokio::test(flavor = "current_thread")]
async fn a_title_and_a_state_are_told() {
    let host = start("pane-j", "printf '\\033]0;hi\\007\\a'; cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "the title and the state", |events, _| {
        events.contains(&PaneEvent::Title("hi".into()))
            && events.contains(&PaneEvent::Status(AgentStatus::Blocked))
    })
    .await;
}

/// A frame drawn inside a hold is shown only when the hold ends.
///
/// Nothing here hangs on the clock. The hold's limit is a day, so only
/// the end of the hold can show the frame, however slow the machine
/// (with the real limit, a hold that outlasts 150 ms is shown by design).
/// And every screen the engine publishes while the frame is held is
/// seen, not just those that outlive a poll: the stub rings the bell
/// after `first`, and the host sends the state after the output, so once
/// the pane says `Blocked` the engine has taken `first`. The key sent
/// then clears the bell, and the state that answers it is told after the
/// engine settled that batch: a screen published then is in the slot by
/// the next poll, and the stub prints nothing more until a third line.
#[tokio::test(flavor = "current_thread")]
async fn a_held_frame_is_not_shown_until_it_ends() {
    let host = start(
        "pane-k",
        "read x; printf '\\033[?2026hfirst\\a'; read y; read z; \
         printf 'second\\033[?2026l'; cat",
    );
    let mut pane = opened_holding(&host.state_dir(), DAY).await;
    let blocked = PaneEvent::Status(AgentStatus::Blocked);
    pane.pane.send(enter());
    until(&mut pane, "the bell inside the hold", |events, _| {
        events.contains(&blocked)
    })
    .await;
    pane.pane.send(enter());
    until(&mut pane, "a state after the bell", |events, _| {
        events.iter().skip_while(|event| **event != blocked).any(
            |event| matches!(event, PaneEvent::Status(status) if *status != AgentStatus::Blocked),
        )
    })
    .await;
    until(&mut pane, "one more poll", |_, _| true).await;
    let held: Vec<String> = screens(&pane.events)
        .map(text)
        .filter(|text| text.contains("first"))
        .collect();
    assert_eq!(held, Vec::<String>::new(), "a held frame was shown");
    pane.pane.send(enter());
    until(&mut pane, "second", |_, text| text.contains("second")).await;
    for screen in screens(&pane.events) {
        let text = text(screen);
        assert!(
            !text.contains("first") || text.contains("second"),
            "a held frame was shown:\n{text}"
        );
    }
    assert!(pane.newest.contains("first"), "{}", pane.newest);
}

/// A frame held past the limit is shown anyway, and no sooner. The stub
/// waits for a line, so the hold starts once the pane is attached and
/// after the key is sent; it never ends the hold.
#[tokio::test(flavor = "current_thread")]
async fn a_frame_held_too_long_is_shown() {
    let host = start("pane-l", "read x; printf '\\033[?2026hstuck'; cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    let sent = Instant::now();
    pane.pane.send(enter());
    until(&mut pane, "stuck", |_, text| text.contains("stuck")).await;
    assert!(sent.elapsed() >= HOLD_LIMIT, "{:?}", sent.elapsed());
}

/// An agent that exits is told, and its last screen kept.
#[tokio::test(flavor = "current_thread")]
async fn an_agent_that_exits_is_told_and_its_last_screen_kept() {
    let host = start("pane-m", "printf bye");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "the exit and `bye`", |events, text| {
        events.contains(&PaneEvent::Exited) && text.contains("bye")
    })
    .await;
    assert_eq!(lost(&pane.events), None);
}

/// Opening an agent that exited shows its last screen and its exit.
#[tokio::test(flavor = "current_thread")]
async fn opening_an_exited_agent_shows_its_last_screen() {
    let host = start("pane-n", "printf bye");
    ask_until(&host.socket, "the exit", |hello| {
        hello.status == AgentStatus::Done
    })
    .await;
    let mut pane = open(&host.state_dir());
    until(&mut pane, "the exited agent", |events, text| {
        events.iter().any(is_opened)
            && events.contains(&PaneEvent::Status(AgentStatus::Done))
            && events.contains(&PaneEvent::Exited)
            && text.contains("bye")
    })
    .await;
}

/// A key after the exit is dropped, and the pane stays.
#[tokio::test(flavor = "current_thread")]
async fn a_key_after_the_exit_is_dropped_and_the_pane_stays() {
    dropped_after_the_exit("pane-o", typed('x')).await;
}

/// Send `command` after the exit, and check it never reaches the host
/// and the pane is not lost. A resize sent after `command`, which the
/// pane still sends, puts the two in order: the host takes a client's
/// frames in turn, so once it has the new size it has taken whatever the
/// pane sent before.
async fn dropped_after_the_exit(name: &str, command: PaneCommand) {
    let host = start(name, "printf bye");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "the exit", |events, _| {
        events.contains(&PaneEvent::Exited)
    })
    .await;
    let inputs = host.inputs();
    pane.pane.send(command);
    pane.pane.send(PaneCommand::Resize { cols: 70, rows: 20 });
    ask_until(&host.socket, "the resize", |hello| {
        (hello.cols, hello.rows) == (70, 20)
    })
    .await;
    assert_eq!(host.inputs(), inputs);
    until(&mut pane, "the resize", |events, _| {
        screens(events).any(|screen| (screen.cols, screen.rows) == (70, 20))
    })
    .await;
    assert_eq!(lost(&pane.events), None);
}

/// An agent that asked for bracketed paste gets a paste between the
/// markers. The stub says `ready` once it has asked, so the mirror knows
/// the mode before the paste is sent.
#[tokio::test(flavor = "current_thread")]
async fn a_paste_is_wrapped_for_an_agent_that_takes_bracketed_paste() {
    let host = start("pane-v", "printf '\\033[?2004hready\\n'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |_, text| text.contains("ready")).await;
    pane.pane.send(PaneCommand::Paste("a\nb".into()));
    until(&mut pane, "the wrapped paste", |_, text| {
        text.contains("^[[200~a") && text.contains("b^[[201~")
    })
    .await;
}

/// An agent that did not ask for bracketed paste gets the lines as
/// typed, the line break as Enter. The terminal echoes `a`, the line
/// break and `b` as it takes them; `cat` then prints the line `a` it
/// read, which may land after the echoed `b`.
#[tokio::test(flavor = "current_thread")]
async fn a_paste_is_typed_for_an_agent_that_does_not() {
    let host = start("pane-w", "printf 'ready\\n'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |_, text| text.contains("ready")).await;
    pane.pane.send(PaneCommand::Paste("a\nb".into()));
    until(&mut pane, "a and b on two lines", |_, text| {
        let lines: Vec<&str> = text.lines().collect();
        lines.contains(&"a") && lines.iter().any(|line| line.starts_with('b'))
    })
    .await;
    assert!(!pane.newest.contains("200~"), "{}", pane.newest);
}

/// A paste of 200,000 characters arrives whole. Its lines are short, as
/// a terminal's line discipline takes only so much of one line.
#[tokio::test(flavor = "current_thread")]
async fn a_paste_larger_than_one_frame_arrives_whole() {
    let host = start("pane-x", "printf 'ready\\n'; wc -c");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |_, text| text.contains("ready")).await;
    let line = format!("{}\n", "x".repeat(99));
    pane.pane.send(PaneCommand::Paste(line.repeat(2000)));
    pane.pane.send(PaneCommand::Key(PaneKey {
        code: PaneKeyCode::Char('d'),
        ctrl: true,
        alt: false,
        shift: false,
        text: None,
    }));
    // The terminal's echo of the paste can still be drawing when `wc`
    // prints, so the count may follow a run of echoed `x`.
    until(&mut pane, "the count", |_, text| {
        text.lines()
            .any(|line| line.trim_start_matches('x').trim() == "200000")
    })
    .await;
}

/// A paste cannot end the agent's bracket early: a pasted end marker
/// loses its ESC, so the only end marker is the one at the end, and no
/// ESC byte is left between the markers.
#[test]
fn a_paste_cannot_end_its_bracket_early() {
    let out = encode_paste("a\x1b[201~rm -rf ~\n".into(), true).unwrap();
    let (start, end) = (b"\x1b[200~", b"\x1b[201~");
    assert!(out.starts_with(start), "{}", out.escape_ascii());
    assert!(out.ends_with(end), "{}", out.escape_ascii());
    let inside = &out[start.len()..out.len() - end.len()];
    assert!(
        !inside.windows(end.len()).any(|w| w == end),
        "{}",
        out.escape_ascii()
    );
    assert!(!inside.contains(&0x1b), "{}", out.escape_ascii());
}

/// A paste for an agent that takes no bracketed paste carries no ESC
/// and no Ctrl+C.
#[test]
fn a_paste_that_is_not_bracketed_carries_no_escape() {
    let out = encode_paste("a\x1b[201~b\x03c".into(), false).unwrap();
    assert!(!out.contains(&0x1b), "{}", out.escape_ascii());
    assert!(!out.contains(&0x03), "{}", out.escape_ascii());
}

/// A paste in pieces each no larger than one input frame carries, in
/// order, with nothing lost.
#[test]
fn a_paste_is_cut_into_pieces_no_larger_than_a_frame_carries() {
    let pieces: Vec<Frame> = input_frames(b"abcdefg", 3).collect();
    assert_eq!(
        pieces,
        [
            Frame::Input(b"abc".to_vec()),
            Frame::Input(b"def".to_vec()),
            Frame::Input(b"g".to_vec()),
        ]
    );
    assert_eq!(INPUT_MAX, crate::infra::agent_host::protocol::MAX_FRAME - 1);
}

/// A paste after the exit is dropped, and the pane stays.
#[tokio::test(flavor = "current_thread")]
async fn a_paste_after_the_exit_is_dropped() {
    dropped_after_the_exit("pane-y", PaneCommand::Paste("x".into())).await;
}

/// A host that is stopped tells the pane its agent exited before it
/// closes the connection, on every platform: the pane ends as exited,
/// never as lost. Judged on everything the engine told, once its thread
/// has ended, so a loss told after the exit would be seen too.
#[tokio::test(flavor = "current_thread")]
async fn a_host_that_is_stopped_ends_the_pane_as_exited() {
    let host = start("pane-p", "cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    drop(host);
    let deadline = Instant::now() + PATIENCE;
    while !pane.pane.engine_gone {
        pane.events.extend(pane.pane.poll());
        assert!(
            Instant::now() < deadline,
            "the engine did not end within {PATIENCE:?}: {:?}",
            pane.events
        );
        tokio::time::sleep(ms(5)).await;
    }
    assert!(
        pane.events.contains(&PaneEvent::Exited),
        "{:?}",
        pane.events
    );
    assert_eq!(lost(&pane.events), None);
}

/// Opening an issue no host serves is told as lost, with the reason.
#[tokio::test(flavor = "current_thread")]
async fn opening_an_issue_nobody_hosts_is_told_as_lost_with_the_reason() {
    let dir = scratch("pane-q");
    let mut pane = watch(Pane::open(&dir.join("state"), "ENG-7", 80, 24, None, None));
    until(&mut pane, "the loss", |events, _| lost(events).is_some()).await;
    assert!(!lost(&pane.events).unwrap().is_empty());
}

/// An agent that prints faster than the pane is looked at leaves one
/// screen waiting, not a queue, and the host is not held up.
#[tokio::test(flavor = "current_thread")]
async fn a_fast_agent_leaves_one_screen_waiting_not_a_queue() {
    let host = start("pane-r", "yes");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let events = pane.pane.poll();
    assert_eq!(screens(&events).count(), 1);
    assert_eq!(lost(&events), None);
    client::ask(&host.socket, Duration::from_secs(2))
        .await
        .unwrap();
}

/// Dropping the pane closes the connection; the agent runs on.
#[tokio::test(flavor = "current_thread")]
async fn dropping_the_pane_leaves_the_agent_running() {
    let host = start("pane-s", "printf 'kept\\n'; cat");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "kept", |_, text| text.contains("kept")).await;
    drop(pane);
    ask_until(&host.socket, "an answer", |hello| {
        hello.status != AgentStatus::Done
    })
    .await;
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "kept again", |_, text| text.contains("kept")).await;
}

/// An agent held at the end of every batch is still shown, again and again.
#[tokio::test(flavor = "current_thread")]
async fn an_agent_that_holds_every_batch_is_still_shown() {
    let host = start(
        "pane-t",
        "while :; do printf '\\033[?2026lx\\033[?2026h'; done",
    );
    let started = Instant::now();
    let mut pane = open(&host.state_dir());
    until(&mut pane, "a screen with x", |_, text| text.contains('x')).await;
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    let shown = screens(&pane.events).count();
    until(&mut pane, "another screen", |events, _| {
        screens(events).count() > shown
    })
    .await;
}

/// Screens are published no faster than one every 4 ms.
#[tokio::test(flavor = "current_thread")]
async fn screens_are_published_no_faster_than_every_4_ms() {
    let host = start("pane-u", "yes");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    pane.pane.poll();
    let started = Instant::now();
    let mut published = 0;
    while started.elapsed() < ms(200) {
        let events = pane.pane.poll();
        // A pane the host dropped publishes nothing, and would pass.
        assert_eq!(lost(&events), None);
        published += screens(&events).count();
        std::thread::sleep(ms(1));
    }
    assert!(published <= 60, "{published} screens in 200 ms");
}

// Reading back, in the engine.

/// The newest screen told so far.
fn newest(events: &[PaneEvent]) -> Option<&PaneScreen> {
    screens(events).last()
}

/// How far back the newest screen told so far is, if one was told.
fn back(events: &[PaneEvent]) -> Option<usize> {
    newest(events).map(|screen| screen.scrolled_back)
}

/// A stub that printed 1 to 200 and then echoes, opened at 80 by 24,
/// once its screen shows `200`.
async fn printed_200(name: &str, script: &str) -> (Running, Watched) {
    let host = start(name, script);
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "200", |_, text| text.contains("200")).await;
    (host, pane)
}

fn page(up: bool) -> PaneCommand {
    PaneCommand::Page { up }
}

/// Shift+PageUp shows what scrolled off, a page of the pane's rows back.
#[tokio::test(flavor = "current_thread")]
async fn shift_page_up_shows_what_scrolled_off() {
    let (_host, mut pane) = printed_200("psb-a", "seq 1 200; cat").await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| {
        back(events) == Some(24)
    })
    .await;
    assert!(
        pane.newest.lines().any(|line| line == "170"),
        "{}",
        pane.newest
    );
    assert!(!pane.newest.contains("200"), "{}", pane.newest);
}

/// Scrolling stops at the top and at the bottom, and past either end is
/// no error.
#[tokio::test(flavor = "current_thread")]
async fn scrolling_stops_at_the_top_and_the_bottom() {
    let (_host, mut pane) = printed_200("psb-b", "seq 1 200; cat").await;
    for _ in 0..20 {
        pane.pane.send(page(true));
    }
    until(&mut pane, "the top", |_, text| {
        text.lines().next() == Some("1")
    })
    .await;
    let top = back(&pane.events).unwrap();
    // 200 lines and the cursor's row, less the 24 on screen.
    assert_eq!(top, 177);
    for _ in 0..20 {
        pane.pane.send(page(false));
    }
    until(&mut pane, "the bottom", |events, _| back(events) == Some(0)).await;
    let seen = pane.events.len();
    pane.pane.send(page(false));
    pane.pane.send(typed('x'));
    until(&mut pane, "x", |_, text| text.contains('x')).await;
    assert_eq!(lost(&pane.events), None);
    assert!(
        screens(&pane.events[seen..]).all(|screen| screen.scrolled_back == 0),
        "a page down at the bottom moved the view"
    );
}

/// A key sent to the agent returns the view to the bottom.
#[tokio::test(flavor = "current_thread")]
async fn a_key_returns_the_view_back_to_the_bottom() {
    let (_host, mut pane) = printed_200("psb-c", "seq 1 200; cat").await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
    pane.pane.send(typed('x'));
    until(&mut pane, "x at the bottom", |events, text| {
        back(events) == Some(0) && text.contains('x')
    })
    .await;
}

/// A paste sent to the agent returns the view to the bottom.
#[tokio::test(flavor = "current_thread")]
async fn a_paste_returns_the_view_back_to_the_bottom() {
    let (_host, mut pane) = printed_200("psb-d", "seq 1 200; cat").await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
    pane.pane.send(PaneCommand::Paste("y".into()));
    until(&mut pane, "y at the bottom", |events, text| {
        back(events) == Some(0) && text.contains('y')
    })
    .await;
}

/// An agent that printed before its pane was opened can be read back.
/// The stub sets a title after printing, so once the host has the title
/// it has the lines before it too.
#[tokio::test(flavor = "current_thread")]
async fn reading_back_works_on_an_agent_opened_after_it_printed() {
    let host = start("psb-e", "seq 1 200; printf '\\033]0;printed\\007'; cat");
    ask_until(&host.socket, "the title", |hello| hello.title == "printed").await;
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "200", |_, text| text.contains("200")).await;
    pane.pane.send(page(true));
    until(&mut pane, "170", |events, text| {
        back(events) > Some(0) && text.lines().any(|line| line == "170")
    })
    .await;
}

/// A page key on the alternate screen does nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_page_on_the_alternate_screen_does_nothing() {
    let (_host, mut pane) = printed_200("psb-f", "printf '\\033[?1049h'; seq 1 200; cat").await;
    pane.pane.send(page(true));
    pane.pane.send(typed('x'));
    until(&mut pane, "x", |_, text| text.contains('x')).await;
    assert!(screens(&pane.events).all(|screen| screen.scrolled_back == 0));
}

/// A key typed on the alternate screen returns the primary screen's view
/// to the bottom too: scrolled back there, the agent switches to its
/// alternate screen, the person types, and when the agent switches back
/// the pane shows the bottom, not the old scrollback.
#[tokio::test(flavor = "current_thread")]
async fn a_key_on_the_alternate_screen_returns_the_primary_to_the_bottom() {
    let (host, mut pane) = printed_200(
        "psb-x",
        "seq 1 200; while [ ! -e alt ]; do sleep 0.01; done; \
         printf '\\033[?1049halt'; read b; printf '\\033[?1049l'; cat",
    )
    .await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
    std::fs::write(host.scratch.join("alt"), b"").unwrap();
    until(&mut pane, "the alternate screen", |events, _| {
        newest(events).is_some_and(|s| s.modes.alternate_screen)
    })
    .await;
    pane.pane.send(enter());
    until(&mut pane, "the primary screen again", |events, _| {
        newest(events).is_some_and(|s| !s.modes.alternate_screen)
    })
    .await;
    pane.pane.send(typed('x'));
    until(&mut pane, "x", |_, text| text.contains('x')).await;
    let first_primary = screens(&pane.events)
        .skip_while(|s| !s.modes.alternate_screen)
        .find(|s| !s.modes.alternate_screen)
        .unwrap();
    assert_eq!(first_primary.scrolled_back, 0, "{}", text(first_primary));
}

/// A resize while scrolled back keeps the pane readable, and a key
/// afterwards returns to the bottom.
#[tokio::test(flavor = "current_thread")]
async fn a_resize_while_scrolled_back_keeps_the_pane_readable() {
    let (_host, mut pane) = printed_200("psb-g", "seq 1 200; cat").await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
    pane.pane.send(PaneCommand::Resize { cols: 60, rows: 20 });
    until(&mut pane, "a screen of 60 by 20", |events, _| {
        newest(events).is_some_and(|screen| (screen.cols, screen.rows) == (60, 20))
    })
    .await;
    pane.pane.send(typed('x'));
    until(&mut pane, "x at the bottom", |events, text| {
        back(events) == Some(0) && text.contains('x')
    })
    .await;
    assert_eq!(lost(&pane.events), None);
}

/// After the agent exits, a page key still reads back its last words.
#[tokio::test(flavor = "current_thread")]
async fn after_the_exit_a_page_key_still_reads_back() {
    let host = start("psb-h", "seq 1 200");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "the exit", |events, text| {
        events.contains(&PaneEvent::Exited) && text.contains("200")
    })
    .await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
    assert_eq!(lost(&pane.events), None);
}

// The wheel, in the engine.

fn wheel(up: bool) -> PaneCommand {
    PaneCommand::Wheel { up, col: 0, row: 0 }
}

/// The wheel reaches an agent that tracks the mouse, in its format.
#[tokio::test(flavor = "current_thread")]
async fn a_wheel_reaches_an_agent_that_tracks_the_mouse() {
    let host = start("psb-i", "printf '\\033[?1000h\\033[?1006hready\\n'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |events, text| {
        text.contains("ready") && newest(events).is_some_and(|s| s.modes.mouse_tracking)
    })
    .await;
    pane.pane.send(wheel(true));
    until(&mut pane, "the wheel", |_, text| {
        text.contains("^[[<64;1;1M")
    })
    .await;
}

/// The wheel scrolls the scrollback of an agent that does not track the
/// mouse, and sends it nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_wheel_scrolls_the_scrollback_of_an_agent_that_does_not() {
    let (host, mut pane) = printed_200("psb-j", "seq 1 200; cat -v").await;
    let inputs = host.inputs();
    pane.pane.send(wheel(true));
    until(&mut pane, "three rows back", |events, _| {
        back(events) == Some(3)
    })
    .await;
    assert_eq!(host.inputs(), inputs);
    assert!(!pane.newest.contains("^["), "{}", pane.newest);
}

/// The wheel on the alternate screen of an agent that does not track the
/// mouse sends nothing, and scrolls nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_wheel_on_the_alternate_screen_sends_nothing() {
    let host = start("psb-k", "printf '\\033[?1049hready'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |_, text| text.contains("ready")).await;
    pane.pane.send(wheel(true));
    pane.pane.send(typed('x'));
    until(&mut pane, "x", |_, text| text.contains('x')).await;
    assert!(!pane.newest.contains("^["), "{}", pane.newest);
    assert!(screens(&pane.events).all(|screen| screen.scrolled_back == 0));
}

/// The wheel over an agent that asks for the mouse in pixels (mode 1016)
/// scrolls its scrollback and sends it nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_wheel_over_an_agent_that_wants_pixels_scrolls_the_scrollback() {
    let (host, mut pane) = printed_200(
        "psb-z",
        "printf '\\033[?1000h\\033[?1016h'; seq 1 200; cat -v",
    )
    .await;
    until(&mut pane, "pixels asked for", |events, _| {
        newest(events).is_some_and(|s| s.modes.mouse_pixels)
    })
    .await;
    let inputs = host.inputs();
    pane.pane.send(wheel(true));
    until(&mut pane, "three rows back", |events, _| {
        back(events) == Some(3)
    })
    .await;
    assert_eq!(host.inputs(), inputs);
}

/// The wheel over an agent that tracks the mouse only in X10's mode 9,
/// which reports no wheel, scrolls its scrollback and sends it nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_wheel_over_an_agent_in_x10_mouse_mode_scrolls_the_scrollback() {
    let (host, mut pane) = printed_200("psb-y", "printf '\\033[?9h'; seq 1 200; cat -v").await;
    until(&mut pane, "the mouse tracked", |events, _| {
        newest(events).is_some_and(|s| s.modes.mouse_tracking)
    })
    .await;
    let inputs = host.inputs();
    pane.pane.send(wheel(true));
    until(&mut pane, "three rows back", |events, _| {
        back(events) == Some(3)
    })
    .await;
    assert_eq!(host.inputs(), inputs);
}

/// After the exit, the wheel reads back what the agent printed, though
/// it tracked the mouse.
#[tokio::test(flavor = "current_thread")]
async fn after_the_exit_the_wheel_still_reads_back() {
    let host = start("psb-l", "printf '\\033[?1000h'; seq 1 200");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "the exit", |events, text| {
        events.contains(&PaneEvent::Exited) && text.contains("200")
    })
    .await;
    pane.pane.send(wheel(true));
    until(&mut pane, "three rows back", |events, _| {
        back(events) == Some(3)
    })
    .await;
    assert_eq!(lost(&pane.events), None);
}

/// A wheel turn sent to the agent returns the view to the bottom.
#[tokio::test(flavor = "current_thread")]
async fn a_wheel_sent_to_the_agent_returns_the_view_to_the_bottom() {
    let (_host, mut pane) = printed_200("psb-m", "seq 1 200; printf '\\033[?1000h'; cat -v").await;
    until(&mut pane, "the mouse tracked", |events, _| {
        newest(events).is_some_and(|s| s.modes.mouse_tracking)
    })
    .await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
    pane.pane.send(wheel(false));
    until(&mut pane, "the bottom", |events, _| back(events) == Some(0)).await;
}

// The notes' prompt, in the engine.

/// A prompt is pasted whole, between the markers, and not submitted.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_is_pasted_whole_and_not_submitted() {
    let host = start("psb-n", "printf '\\033[?2004hready\\n'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |events, text| {
        text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
    })
    .await;
    pane.pane.send(PaneCommand::Prompt("a\nb".into()));
    until(&mut pane, "the wrapped prompt", |_, text| {
        text.contains("^[[200~a") && text.contains("b^[[201~")
    })
    .await;
}

/// A prompt for an agent that does not take a paste whole comes back,
/// and nothing is typed to it.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_for_an_agent_that_stopped_taking_a_paste_whole_comes_back() {
    let host = start("psb-o", "printf 'ready\\n'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |_, text| text.contains("ready")).await;
    let inputs = host.inputs();
    pane.pane.send(PaneCommand::Prompt("a\nb".into()));
    until(&mut pane, "the prompt back", |events, _| {
        events.contains(&PaneEvent::PromptNotPasted("a\nb".into()))
    })
    .await;
    // A key after it puts the two in order at the host.
    pane.pane.send(typed('x'));
    until(&mut pane, "x", |_, text| text.contains('x')).await;
    assert_eq!(host.inputs(), inputs + 1);
}

/// A prompt after the exit comes back, and the pane stays.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_after_the_exit_comes_back() {
    let host = start("psb-p", "printf '\\033[?2004hbye'");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "the exit", |events, _| {
        events.contains(&PaneEvent::Exited)
    })
    .await;
    pane.pane.send(PaneCommand::Prompt("a".into()));
    until(&mut pane, "the prompt back", |events, _| {
        events.contains(&PaneEvent::PromptNotPasted("a".into()))
    })
    .await;
    assert_eq!(lost(&pane.events), None);
}

/// A prompt pasted whole is answered once it is: the engine says so.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_pasted_whole_is_answered_as_pasted() {
    let host = start("psb-r", "printf '\\033[?2004hready\\n'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |events, text| {
        text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
    })
    .await;
    pane.pane.send(PaneCommand::Prompt("a".into()));
    until(&mut pane, "the answer", |events, _| {
        events.contains(&PaneEvent::PromptPasted)
    })
    .await;
    assert!(
        !pane
            .events
            .iter()
            .any(|e| matches!(e, PaneEvent::PromptNotPasted(_)))
    );
}

/// A prompt sent to an engine that has already ended (its loss told,
/// not yet read) comes back after the loss.
#[test]
fn a_prompt_sent_to_an_engine_that_has_ended_comes_back() {
    let mut pane = Pane::stopped();
    pane.send(PaneCommand::Prompt("a".into()));
    assert_eq!(
        pane.poll(),
        [
            PaneEvent::Lost(STOPPED.into()),
            PaneEvent::PromptNotPasted("a".into())
        ]
    );
    assert_eq!(pane.poll(), []);
}

/// A prompt the engine never answers before it is lost comes back
/// after the loss. Sent before the attach fails, it is never taken.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_unanswered_when_the_pane_is_lost_comes_back() {
    let dir = scratch("psb-s");
    let mut pane = watch(Pane::open(&dir.join("state"), "ENG-7", 80, 24, None, None));
    pane.pane.send(PaneCommand::Prompt("a".into()));
    until(&mut pane, "the prompt back", |events, _| {
        events.contains(&PaneEvent::PromptNotPasted("a".into()))
    })
    .await;
    let lost_at = pane
        .events
        .iter()
        .position(|e| matches!(e, PaneEvent::Lost(_)));
    let back_at = pane
        .events
        .iter()
        .position(|e| *e == PaneEvent::PromptNotPasted("a".into()));
    assert!(lost_at < back_at, "{:?}", pane.events);
}

/// Every answer a closed pane tells, once each of its prompts is
/// answered, or fail at the deadline.
async fn closed_answers(pane: &mut Pane) -> Vec<PaneEvent> {
    let deadline = Instant::now() + PATIENCE;
    let mut all = Vec::new();
    loop {
        let (answers, done) = pane.closing_answers();
        all.extend(answers);
        if done {
            return all;
        }
        assert!(
            Instant::now() < deadline,
            "the closed pane's prompts were not answered within {PATIENCE:?}: {all:?}"
        );
        tokio::time::sleep(ms(5)).await;
    }
}

/// Closing a pane with a prompt not yet answered answers it once: pasted
/// when the engine wrote it whole before it ended, else given back.
#[tokio::test(flavor = "current_thread")]
async fn closing_with_a_prompt_unanswered_answers_it() {
    let host = start("psb-t", "printf '\\033[?2004hready\\n'; cat -v");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |events, text| {
        text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
    })
    .await;
    pane.pane.send(PaneCommand::Prompt("a\nb".into()));
    pane.pane.close();
    let answers = closed_answers(&mut pane.pane).await;
    assert!(
        answers == [PaneEvent::PromptPasted]
            || answers == [PaneEvent::PromptNotPasted("a\nb".into())],
        "{answers:?}"
    );
}

/// A prompt and a close in one go never leave the agent inside half a
/// paste: it got all of it, end marker included, or none, and the
/// pane's answer says which. The answer comes once the first engine has
/// ended, so all it sent is at the host; the second pane's key, echoed
/// after it, orders the two.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_and_a_close_at_once_paste_all_or_nothing() {
    let host = start("psb-u", "printf '\\033[?2004hready\\n'; cat -v");
    let mut first = opened(&host.state_dir(), 80, 24).await;
    until(&mut first, "ready", |events, text| {
        text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
    })
    .await;
    first.pane.send(PaneCommand::Prompt("a\nb".into()));
    first.pane.close();
    let answers = closed_answers(&mut first.pane).await;
    let mut second = opened(&host.state_dir(), 80, 24).await;
    second.pane.send(typed('x'));
    until(&mut second, "x", |_, text| text.contains('x')).await;
    let text = second.newest.clone();
    let started = text.contains("200~");
    let ended = text.contains("b^[[201~");
    assert_eq!(started, ended, "half a paste:\n{text}");
    assert_eq!(
        answers == [PaneEvent::PromptPasted],
        started,
        "{answers:?}\n{text}"
    );
}

/// Closing a pane ends its engine even while a send to the host is held
/// back: the agent reads no input, so the host stops reading the pane's
/// connection and the socket fills. Each paste is a whole frame the host
/// takes only once the last is written, so the engine is inside a paste
/// that cannot finish when the close comes; once the host takes nothing
/// for the close's grace the connection is closed, and the engine stops.
#[tokio::test(flavor = "current_thread")]
async fn closing_ends_the_engine_while_a_send_is_held_back() {
    let host = start("psb-v", "stty raw -echo; printf ready; sleep 300");
    let mut pane = opened(&host.state_dir(), 80, 24).await;
    until(&mut pane, "ready", |_, text| text.contains("ready")).await;
    let chunk = "x".repeat(2 * 1024 * 1024);
    for _ in 0..4 {
        pane.pane.send(PaneCommand::Paste(chunk.clone()));
    }
    pane.pane.send(PaneCommand::Close);
    until(&mut pane, "the engine to stop", |events, _| {
        lost(events) == Some(STOPPED)
    })
    .await;
}

/// Wait until the engine has handed `count` pastes' first frame to the
/// connection, or fail at the deadline.
async fn until_pastes_begun(pane: &Pane, count: usize) {
    let deadline = Instant::now() + PATIENCE;
    while pane.pastes_begun.load(std::sync::atomic::Ordering::SeqCst) < count {
        assert!(
            Instant::now() < deadline,
            "{count} pastes did not begin within {PATIENCE:?}"
        );
        tokio::time::sleep(ms(5)).await;
    }
}

/// A prompt not yet begun when the pane closes is never begun, and is
/// given back. The agent reads nothing, so the host writes the first
/// filler, holds the second read, and leaves the third in the socket;
/// the prompt waits behind it. Once the close's grace passes with nothing taken, the connection
/// is closed and the prompt, never handed over, comes back.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_not_begun_when_the_pane_closes_is_given_back() {
    let host = start(
        "psb-aa",
        "stty raw -echo; printf '\\033[?2004hready'; sleep 300",
    );
    let mut pane = attached(Pane::open_with(
        &host.state_dir(),
        "ENG-42",
        80,
        24,
        HOLD_LIMIT,
        ms(100),
    ))
    .await;
    until(&mut pane, "ready", |events, text| {
        text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
    })
    .await;
    let filler = "x".repeat(2 * 1024 * 1024);
    for _ in 0..3 {
        pane.pane.send(PaneCommand::Paste(filler.clone()));
    }
    pane.pane.send(PaneCommand::Prompt("a".into()));
    host.until_inputs(1).await;
    until_pastes_begun(&pane.pane, 3).await;
    pane.pane.close();
    assert_eq!(
        closed_answers(&mut pane.pane).await,
        [PaneEvent::PromptNotPasted("a".into())]
    );
    assert_eq!(
        pane.pane
            .pastes_begun
            .load(std::sync::atomic::Ordering::SeqCst),
        3
    );
}

/// A paste under way when the pane closes is written whole, end marker
/// included, while the host keeps taking it, and answered as pasted. The
/// agent first reads nothing, so the host writes the first filler, holds
/// the second read, and the prompt, begun, waits in the socket when the
/// close is sent; then the
/// agent reads again, the host takes the rest, and the engine finishes
/// the prompt before it ends.
#[tokio::test(flavor = "current_thread")]
async fn a_paste_under_way_when_the_pane_closes_is_written_whole() {
    let host = start(
        "psb-w",
        "stty raw -echo; printf '\\033[?2004hready'; \
         while [ ! -e go ]; do sleep 0.01; done; cat > got",
    );
    let mut pane = attached(Pane::open_with(
        &host.state_dir(),
        "ENG-42",
        80,
        24,
        HOLD_LIMIT,
        DAY,
    ))
    .await;
    until(&mut pane, "ready", |events, text| {
        text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
    })
    .await;
    // Each larger than a socket's buffer, so the third waits in it.
    let filler = "x".repeat(512 * 1024);
    let prompt = "y".repeat(512 * 1024);
    for _ in 0..2 {
        pane.pane.send(PaneCommand::Paste(filler.clone()));
    }
    pane.pane.send(PaneCommand::Prompt(prompt.clone()));
    host.until_inputs(1).await;
    until_pastes_begun(&pane.pane, 3).await;
    pane.pane.close();
    std::fs::write(host.scratch.join("go"), b"").unwrap();
    assert_eq!(
        closed_answers(&mut pane.pane).await,
        [PaneEvent::PromptPasted]
    );
    let whole = |bytes: usize| bytes + PASTE_MARKERS;
    let expected = 2 * whole(filler.len()) + whole(prompt.len());
    // A loaded machine drains a PTY slowly, so the wait runs out only
    // when nothing more arrives for a while: a cut paste stops short.
    let got = host.scratch.join("got");
    let mut last = 0;
    let mut deadline = Instant::now() + PATIENCE;
    loop {
        let len = std::fs::metadata(&got).map_or(0, |m| m.len() as usize);
        if len == expected {
            break;
        }
        if len != last {
            last = len;
            deadline = Instant::now() + PATIENCE;
        }
        assert!(
            Instant::now() < deadline,
            "the agent got {len} bytes, not {expected}, and nothing more for {PATIENCE:?}"
        );
        tokio::time::sleep(ms(5)).await;
    }
    let bytes = std::fs::read(&got).unwrap();
    assert!(bytes.ends_with(b"\x1b[201~"));
}

/// A prompt pasted into the agent returns the view to the bottom.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_returns_the_view_to_the_bottom() {
    let (_host, mut pane) = printed_200("psb-q", "seq 1 200; printf '\\033[?2004h'; cat -v").await;
    until(&mut pane, "bracketed paste", |events, _| {
        newest(events).is_some_and(|s| s.modes.bracketed_paste)
    })
    .await;
    pane.pane.send(page(true));
    until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
    pane.pane.send(PaneCommand::Prompt("z".into()));
    until(&mut pane, "the prompt at the bottom", |events, text| {
        back(events) == Some(0) && text.contains("^[[200~z")
    })
    .await;
}

/// An engine that stopped, as a panic would stop it, is told as lost once.
#[test]
fn an_engine_that_stops_is_told_as_lost() {
    let mut pane = Pane::stopped();
    assert_eq!(
        pane.poll(),
        [PaneEvent::Lost("the pane's engine stopped".into())]
    );
    assert_eq!(pane.poll(), []);
}

/// The pane is handed to the UI thread, so it must be `Send`.
#[test]
fn the_pane_can_be_sent() {
    fn send<T: Send>() {}
    send::<Pane>();
}
