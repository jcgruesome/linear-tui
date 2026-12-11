//! Terminal events, routed: keys to the binding table, clicks and the wheel
//! to what the last frame drew, a paste to the app.

use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};

use crate::interface::tui::app::{App, Hands, Popup};
use crate::interface::tui::keys::handle_key;
use crate::interface::tui::palette;

/// How long to block waiting for input before returning to redraw.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// How long to block while an agent's pane is open: what the agent draws is
/// taken in the pass after, so it reaches the screen within a frame.
pub const PANE_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// How long the loop blocks waiting for input: [`PANE_POLL_INTERVAL`] while
/// a pane is open, [`POLL_INTERVAL`] otherwise.
pub fn poll_interval(app: &App) -> Duration {
    if app.pane.is_some() {
        PANE_POLL_INTERVAL
    } else {
        POLL_INTERVAL
    }
}

/// How long after lineup asked its terminal for its colours, and the
/// wait ended without both, an answer that comes late is dropped from the
/// keys: long enough for a slow ssh link, or a multiplexer that answers
/// DA1 itself and passes the colour queries on.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    allow(
        dead_code,
        reason = "only a copy of Lineup that asks for colours arms it"
    )
)]
pub const LATE_ANSWER_WINDOW: Duration = Duration::from_secs(5);

/// The most characters a colour answer carries after `10;` or `11;`
/// (`rgb:ffff/ffff/ffff` is 18).
const LATE_ANSWER_MAX: usize = 48;

/// Drops a late answer to lineup's colour query from the keys. crossterm
/// reads `ESC ] 1 1 ; rgb:… BEL` as Alt+], then `1`, `1`, `;`, `r`, `g`,
/// `b`… as key presses, and several of those letters are bindings.
///
/// Only while armed (`arm`, until the window ends): a key sequence that
/// starts with Alt+], goes on with `10;` or `11;` and the characters of a
/// colour, and ends with BEL (read as Ctrl+G) or ST (`ESC \`, read as
/// Alt+\), is dropped whole. Its keys are held while they may still be
/// one; the first key that cannot be is passed on with every key held
/// before it, in order, so a real Alt+] is never lost, only held until the
/// next key, or the end of the window. Unarmed, or once the window has
/// ended, every key passes as it comes.
#[derive(Debug, Default)]
pub struct LateAnswer {
    until: Option<Instant>,
    /// The keys so far of what may be an answer.
    held: Vec<KeyEvent>,
}

impl LateAnswer {
    /// Drop late answers until `until`.
    #[cfg_attr(
        all(not(test), not(all(unix, feature = "agent-terminal"))),
        allow(
            dead_code,
            reason = "only a copy of Lineup that asks for colours arms it"
        )
    )]
    pub fn arm(&mut self, until: Instant) {
        self.until = Some(until);
    }

    fn armed(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }

    /// A key press read from the terminal at `now`; the keys to handle, in
    /// order: none while it may be part of an answer.
    pub fn feed(&mut self, key: KeyEvent, now: Instant) -> Vec<KeyEvent> {
        if !self.armed(now) {
            let mut passed = std::mem::take(&mut self.held);
            passed.push(key);
            return passed;
        }
        if self.held.len() >= 4 && is_terminator(&key) {
            self.held.clear();
            return Vec::new();
        }
        if may_follow(self.held.len(), &key) {
            self.held.push(key);
            return Vec::new();
        }
        let mut passed = std::mem::take(&mut self.held);
        if may_follow(0, &key) {
            self.held.push(key);
        } else {
            passed.push(key);
        }
        passed
    }

    /// The keys held, once the window has ended at `now`, so a lone Alt+]
    /// is not held past it.
    pub fn release_if_over(&mut self, now: Instant) -> Vec<KeyEvent> {
        if self.armed(now) {
            return Vec::new();
        }
        std::mem::take(&mut self.held)
    }
}

/// Whether `key` may stand at `at` in an answer: Alt+], `1`, `0` or `1`,
/// `;`, then up to [`LATE_ANSWER_MAX`] characters of a colour.
fn may_follow(at: usize, key: &KeyEvent) -> bool {
    let plain = |key: &KeyEvent| match key.code {
        KeyCode::Char(c) if (key.modifiers - KeyModifiers::SHIFT).is_empty() => Some(c),
        _ => None,
    };
    match at {
        0 => key.code == KeyCode::Char(']') && key.modifiers == KeyModifiers::ALT,
        1 => plain(key) == Some('1'),
        2 => matches!(plain(key), Some('0' | '1')),
        3 => plain(key) == Some(';'),
        _ => {
            at < 4 + LATE_ANSWER_MAX
                && plain(key).is_some_and(|c| c.is_ascii_alphanumeric() || ":/#.".contains(c))
        }
    }
}

/// BEL, read as Ctrl+G, or ST (`ESC \`), read as Alt+\.
fn is_terminator(key: &KeyEvent) -> bool {
    matches!(
        (key.code, key.modifiers),
        (KeyCode::Char('g'), KeyModifiers::CONTROL) | (KeyCode::Char('\\'), KeyModifiers::ALT)
    )
}

/// Drain all pending terminal events. Returns true if anything changed and the
/// frame should be redrawn. Key presses go through `late` first.
pub fn poll_and_handle(app: &mut App, late: &mut LateAnswer) -> Result<bool> {
    let mut dirty = false;
    for key in late.release_if_over(Instant::now()) {
        dirty |= handle(app, Event::Key(key));
    }

    // Block briefly so an idle TUI doesn't spin the CPU, then drain whatever
    // arrived without blocking again — this keeps held-down keys responsive.
    let mut timeout = poll_interval(app);
    while event::poll(timeout)? {
        timeout = Duration::ZERO;
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                for key in late.feed(key, Instant::now()) {
                    dirty |= handle(app, Event::Key(key));
                }
            }
            other => dirty |= handle(app, other),
        }
        if app.should_quit {
            break;
        }
    }

    Ok(dirty)
}

/// Route one event — from the terminal, or pressed by an agent. Returns
/// whether it may have changed the frame.
///
/// The person's own input (a key, a click, the wheel, a paste, a resize of
/// their terminal) ends the control channel's turn: a pane that comes to
/// cover the board may take the keys again. Their key press while a pane
/// waits for them only gives it the keys.
pub fn handle(app: &mut App, event: Event) -> bool {
    let person = app.hands == Hands::Keyboard;
    if let Event::Key(key) = &event
        && key.kind == KeyEventKind::Press
        && app.wake_waiting_pane(key)
    {
        return true;
    }
    let handled = route(app, event);
    if person && handled {
        app.control_acted_last = false;
    }
    handled
}

/// [`handle`], once the pane's wait is dealt with.
fn route(app: &mut App, event: Event) -> bool {
    match event {
        Event::Key(key) if key.kind == KeyEventKind::Press => {
            app.cancel_restore();
            // A status says how the last action went: the next key press
            // ends it, and may leave one of its own.
            app.clear_status();
            handle_key(app, key);
            true
        }
        Event::Mouse(mouse) => {
            if let MouseEventKind::Down(_) = mouse.kind {
                app.cancel_restore();
            }
            // The palette's rows come from the binding table, which the
            // app does not know about, so its clicks are routed here.
            let palette = app.view.popup == Popup::Palette;
            match mouse.kind {
                MouseEventKind::ScrollDown if palette => palette::wheel(app, 1),
                MouseEventKind::ScrollUp if palette => palette::wheel(app, -1),
                MouseEventKind::Down(MouseButton::Left) if palette => {
                    palette::click(app, mouse.column, mouse.row)
                }
                MouseEventKind::ScrollDown => app.wheel(mouse.column, mouse.row, 1),
                MouseEventKind::ScrollUp => app.wheel(mouse.column, mouse.row, -1),
                MouseEventKind::Down(MouseButton::Left) => app.click(mouse.column, mouse.row),
                _ => return false,
            }
            true
        }
        // Only the terminal pastes: the control channel has no paste.
        Event::Paste(text) => {
            // The person acting, as with a key press.
            app.cancel_restore();
            app.clear_status();
            app.paste(text);
            true
        }
        Event::Resize(_, _) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    use std::time::Instant;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn ch(c: char) -> KeyEvent {
        let modifiers = if c.is_ascii_uppercase() {
            KeyModifiers::SHIFT
        } else {
            KeyModifiers::NONE
        };
        KeyEvent::new(KeyCode::Char(c), modifiers)
    }

    fn alt(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    /// What crossterm reads from `ESC ] <text>` and its terminator: Alt+]
    /// then the text's characters.
    fn answer(text: &str, terminator: KeyEvent) -> Vec<KeyEvent> {
        let mut keys = vec![alt(']')];
        keys.extend(text.chars().map(ch));
        keys.push(terminator);
        keys
    }

    /// Feed `keys` at `now`, and give the keys passed on.
    fn fed(filter: &mut LateAnswer, keys: &[KeyEvent], now: Instant) -> Vec<KeyEvent> {
        keys.iter().flat_map(|key| filter.feed(*key, now)).collect()
    }

    fn armed(now: Instant) -> LateAnswer {
        let mut filter = LateAnswer::default();
        filter.arm(now + LATE_ANSWER_WINDOW);
        filter
    }

    /// A late answer to OSC 10 or 11, ended by BEL or ST, is dropped whole
    /// inside the window.
    #[test]
    fn a_late_colour_answer_is_dropped_whole_inside_the_window() {
        let now = Instant::now();
        let mut filter = armed(now);
        for keys in [
            answer("11;rgb:1010/2020/FFFF", ctrl('g')),
            answer("10;rgb:ff/ff/ff", alt('\\')),
        ] {
            assert_eq!(fed(&mut filter, &keys, now), []);
        }
        assert_eq!(fed(&mut filter, &[ch('j')], now), [ch('j')]);
    }

    /// Alt+] followed by anything but a colour answer is passed on, every
    /// key in order: a real Alt+] is never lost.
    #[test]
    fn an_alt_bracket_that_starts_no_answer_is_passed_on_in_order() {
        let now = Instant::now();
        for keys in [
            vec![alt(']'), ch('j')],
            vec![alt(']'), ch('1'), ch('2')],
            vec![alt(']'), ch('1'), ch('1'), ch('x')],
            vec![alt(']'), alt(']')],
        ] {
            let mut filter = armed(now);
            let mut passed = fed(&mut filter, &keys, now);
            passed.extend(filter.release_if_over(now + LATE_ANSWER_WINDOW));
            assert_eq!(passed, keys, "{keys:?}");
        }
        let mut filter = armed(now);
        let body = answer("11;rgb:1/1/1", ctrl('g'));
        let mut odd = body[..6].to_vec();
        odd.push(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(fed(&mut filter, &odd, now), odd);
    }

    /// After the window, and when never armed, nothing is held or dropped:
    /// an answer's keys pass as typed.
    #[test]
    fn after_the_window_nothing_is_dropped() {
        let now = Instant::now();
        let keys = answer("11;rgb:1/1/1", ctrl('g'));
        let mut filter = armed(now);
        assert_eq!(
            fed(&mut filter, &keys, now + LATE_ANSWER_WINDOW),
            keys.clone()
        );
        let mut never = LateAnswer::default();
        assert_eq!(fed(&mut never, &keys, now), keys);
    }

    /// Keys held when the window ends are passed on with the next key.
    #[test]
    fn keys_held_when_the_window_ends_are_passed_on() {
        let now = Instant::now();
        let mut filter = armed(now);
        assert_eq!(fed(&mut filter, &[alt(']'), ch('1')], now), []);
        assert_eq!(
            fed(&mut filter, &[ch('j')], now + LATE_ANSWER_WINDOW),
            [alt(']'), ch('1'), ch('j')]
        );
    }

    /// An answer far longer than any colour is not one: its keys pass.
    #[test]
    fn an_answer_too_long_to_be_a_colour_is_passed_on() {
        let now = Instant::now();
        let mut filter = armed(now);
        let mut keys = vec![alt(']'), ch('1'), ch('1'), ch(';')];
        keys.extend(std::iter::repeat_n(ch('a'), 80));
        assert_eq!(fed(&mut filter, &keys, now), keys);
    }

    /// While a pane is open the loop polls every 5 ms, so what the agent
    /// draws is on screen within a frame; otherwise every 50 ms.
    #[test]
    fn the_loop_polls_every_5_ms_while_a_pane_is_open() {
        let mut app = App::new(&Config::default());
        assert_eq!(poll_interval(&app), Duration::from_millis(50));
        app.pane_opening("ENG-42".into(), (80, 24));
        assert_eq!(poll_interval(&app), Duration::from_millis(5));
    }

    /// A paste on the board with no text field open runs none of its
    /// letters as bindings.
    #[test]
    fn a_paste_on_the_board_runs_no_binding() {
        let mut app = App::new(&Config::default());
        handle(&mut app, Event::Paste("q".into()));
        assert!(!app.should_quit);
    }

    /// A paste is the person acting: it ends the status, as a key press
    /// does.
    #[test]
    fn a_paste_ends_the_status_as_a_key_press_does() {
        let mut app = App::new(&Config::default());
        app.set_status("Copied ENG-42");
        handle(&mut app, Event::Paste("q".into()));
        assert_eq!(app.view.status_message, None);
    }

    /// A paste into a text field is typed into it.
    #[test]
    fn a_paste_into_a_text_field_is_typed_into_it() {
        let mut app = App::new(&Config::default());
        app.store.teams =
            vec![serde_json::from_str(r#"{"id":"t","name":"Engineering","key":"ENG"}"#).unwrap()];
        app.start_new_issue();
        handle(&mut app, Event::Paste("Fix the login".into()));
        let form = app.view.new_issue.as_ref().expect("the new-issue form");
        assert_eq!(form.title.value, "Fix the login");
    }
}
