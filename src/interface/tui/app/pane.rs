//! A hosted agent's terminal as the app holds it: who has the keys, where the
//! pane is in its life, and the last screen the agent drew.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use super::{App, InputMode, Popup};
use crate::core::entity::{AgentStatus, PaneCommand, PaneEvent, PaneKeyCode, PaneScreen};
use crate::core::usecase::{agent, notes};
use crate::interface::tui::keys::{TextField, handle_key, text_field};
use crate::interface::tui::layout::{first_row, inner, split};
use crate::interface::tui::pane_key::pane_key;

/// How long after the agent ends, or its connection goes, the key presses
/// typed for it are swallowed rather than run as the board's bindings.
// Only a build with the embedded terminal opens a pane, so only there does
// one end. rustc 1.88 counts a use inside code that is itself unused as a
// use, and later releases do not, so `expect` would fail on one or the other.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    allow(
        dead_code,
        reason = "only a build with the embedded terminal opens a pane"
    )
)]
pub const EXIT_GUARD: Duration = Duration::from_millis(750);

/// Whose hands are on linear-tui: the person at the keyboard's, or the
/// control channel's, for the length of one of its commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hands {
    #[default]
    Keyboard,
    Control,
}

/// Where the pane is drawn, as `tui screen` reads it: every cell of `area`
/// (the pane with its title) is blank, but for `line` on its first row and
/// the cells of `shown`, which overlays drew over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redaction {
    pub area: Rect,
    pub line: String,
    pub shown: Vec<Rect>,
}

/// The side of the screen that has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Board,
    Pane,
}

/// Where a pane is in its life. `Opening`: the attach has not answered yet.
// As for `EXIT_GUARD`: only the runtime of that build ends a pane.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    allow(
        dead_code,
        reason = "only a build with the embedded terminal opens a pane"
    )
)]
#[derive(Debug, Clone, PartialEq)]
pub enum PanePhase {
    Opening,
    Open,
    Exited,
    Lost(String),
}

/// The pane as the app holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneView {
    pub identifier: String,
    pub title: String,
    pub status: AgentStatus,
    /// The last one; empty while opening, kept after the agent ends.
    pub screen: PaneScreen,
    pub phase: PanePhase,
    /// Who has the keys.
    pub keys: Side,
    /// The agent's size as last known: the size last asked of the host, or
    /// the one it reported since, which another attacher (a second
    /// linear-tui on the same agent) may have given it.
    pub size: (u16, u16),
    /// The inner size the pane was last fitted to: drawn at that size, with
    /// the agent asked for it when it had another. `None` until the first
    /// fit after the attach.
    pub fitted: Option<(u16, u16)>,
}

impl PaneView {
    /// Whether the agent has exited or the connection to it is gone.
    pub fn has_ended(&self) -> bool {
        matches!(self.phase, PanePhase::Exited | PanePhase::Lost(_))
    }

    /// How an ended pane's agent is told: it `has exited`, or, when only the
    /// connection went and it may still run, it `is gone`.
    pub fn ended_as(&self) -> &'static str {
        match self.phase {
            PanePhase::Lost(_) => "is gone",
            _ => "has exited",
        }
    }

    /// Whether the agent can still be typed to: opening or open.
    fn is_live(&self) -> bool {
        !self.has_ended()
    }

    /// Give the board the keys; whether the pane had them.
    #[cfg_attr(
        all(not(test), not(all(unix, feature = "agent-terminal"))),
        allow(
            dead_code,
            reason = "only a build with the embedded terminal opens a pane"
        )
    )]
    fn take_keys(&mut self) -> bool {
        let had = self.keys == Side::Pane;
        self.keys = Side::Board;
        had
    }
}

/// What the runtime tells the app of the pane, and asks of it.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    expect(
        dead_code,
        reason = "only a build with the embedded terminal opens a pane"
    )
)]
impl App {
    /// The runtime began an attach at `size`: show the pane at once, in phase
    /// `Opening`, and give it the keys. Not refused: this is the runtime
    /// carrying out the person's own `g w`.
    pub fn pane_opening(&mut self, identifier: String, size: (u16, u16)) {
        self.pane = Some(PaneView {
            identifier,
            title: String::new(),
            status: AgentStatus::Unknown,
            screen: PaneScreen::default(),
            phase: PanePhase::Opening,
            keys: Side::Board,
            size,
            fitted: None,
        });
        self.hand_the_pane_the_keys();
    }

    /// The pane was closed: no pane.
    #[cfg_attr(
        not(all(unix, feature = "agent-terminal")),
        expect(
            dead_code,
            reason = "only a build with the embedded terminal closes a pane"
        )
    )]
    pub fn pane_closed(&mut self) {
        self.pane = None;
    }

    /// No attach was tried, so nothing changes: the pane open, if any,
    /// stays as it was, and the reason goes in the status line.
    pub fn pane_refused(&mut self, reason: String) {
        self.set_status(reason);
    }

    /// What the pane's engine said. With no pane it does nothing: the rest
    /// of a batch can follow the `Lost` that closed an opening pane.
    ///
    /// When the agent exits or its connection goes, the board gets the keys
    /// back; if the pane had them, the presses typed for the agent in the
    /// next [`EXIT_GUARD`] are swallowed, so they do not run as bindings.
    ///
    /// Notes the engine could not paste whole come back as
    /// `PromptNotPasted`, in any phase and with or without a pane: they go
    /// to the clipboard, so nothing written is lost.
    pub fn pane_event(&mut self, event: PaneEvent, now: Instant) {
        let Some(pane) = self.pane.as_mut() else {
            match event {
                PaneEvent::PromptPasted => self.notes_pasted(),
                PaneEvent::PromptNotPasted(text) => self.notes_not_pasted(text),
                _ => {}
            }
            return;
        };
        match event {
            PaneEvent::Opened { cols, rows } => {
                pane.phase = PanePhase::Open;
                pane.size = (cols, rows);
                pane.fitted = None;
            }
            PaneEvent::Resized { cols, rows } => pane.size = (cols, rows),
            PaneEvent::Screen(screen) => pane.screen = screen,
            PaneEvent::Title(title) => pane.title = title,
            PaneEvent::Status(status) => {
                pane.status = status;
                let identifier = pane.identifier.clone();
                self.follow_pane_status(&identifier, status);
            }
            PaneEvent::Exited => {
                pane.phase = PanePhase::Exited;
                let had_keys = pane.take_keys();
                let identifier = pane.identifier.clone();
                self.guard_keys(had_keys, now);
                // Its row is done at once, and the hosts are asked again.
                self.follow_pane_status(&identifier, AgentStatus::Done);
                self.outbox.agents_changed = true;
            }
            PaneEvent::Lost(reason) => match pane.phase {
                PanePhase::Open => {
                    let identifier = pane.identifier.clone();
                    pane.phase = PanePhase::Lost(reason.clone());
                    let had_keys = pane.take_keys();
                    self.guard_keys(had_keys, now);
                    self.set_status(format!("{identifier}: {reason}"));
                    self.outbox.agents_changed = true;
                }
                PanePhase::Opening => {
                    let identifier = pane.identifier.clone();
                    let had_keys = pane.keys == Side::Pane;
                    self.pane = None;
                    self.guard_keys(had_keys, now);
                    self.set_status(format!("{identifier} could not be shown: {reason}"));
                    self.outbox.agents_changed = true;
                }
                // Already ended: there is nothing more to lose.
                PanePhase::Exited | PanePhase::Lost(_) => {}
            },
            PaneEvent::PromptPasted => self.notes_pasted(),
            PaneEvent::PromptNotPasted(text) => self.notes_not_pasted(text),
        }
    }

    /// The agent took the notes' prompt whole: the notes it carried are
    /// gone, and the status says so.
    fn notes_pasted(&mut self) {
        if let Some(pasting) = self.notes_pasting.take() {
            self.set_status(format!(
                "Notes pasted into {}'s agent, not submitted: read them, then Enter",
                pasting.identifier
            ));
        }
    }

    /// The notes' prompt could not be pasted whole: on the clipboard
    /// instead, the notes it carried back in the list, and the status says
    /// so (`notes::not_taken`).
    fn notes_not_pasted(&mut self, text: String) {
        self.outbox.clipboard = Some(text);
        let status = match self.notes_pasting.take() {
            Some(pasting) => {
                notes::not_taken(&mut self.notes, pasting.sent);
                format!(
                    "{}'s agent could not take the notes whole, so they are on the clipboard \
                     instead, and kept as notes",
                    pasting.identifier
                )
            }
            None => {
                "The agent could not take the notes whole, so they are on the clipboard instead"
                    .to_owned()
            }
        };
        self.set_status(status);
    }

    /// Swallow key presses until [`EXIT_GUARD`] from `now`, when the pane
    /// had the keys.
    fn guard_keys(&mut self, had_keys: bool, now: Instant) {
        if had_keys {
            self.pane_guard = Some(now + EXIT_GUARD);
        }
    }

    /// Run after every frame; whether it changed anything, so the frame is
    /// drawn again. A live pane that the frame drew over the whole
    /// board takes the keys, as the board cannot be seen, unless the control
    /// channel acted since the person last did: then it waits for the person
    /// (`agent::covering_pane_takes_the_keys`). An open pane drawn
    /// at a new inner size (its first frame after the attach, or a changed
    /// layout) asks for it when the agent has another size; one still
    /// opening asks nothing, and a frame too small to draw the pane asks
    /// nothing, so the agent keeps its size.
    ///
    /// A size another attacher gives the agent is not fought here: two
    /// linear-tui on one agent would take turns resizing it for ever. The
    /// pane takes the size back when the person acts on it: a key or a
    /// paste sent to it, or the pane taking the keys.
    pub fn fit_pane(&mut self) -> bool {
        let covers = self.pane_covers_board();
        let drawn = self.frame.pane_inner;
        let Some(pane) = self.pane.as_ref() else {
            return false;
        };
        let take_keys = pane.keys == Side::Board
            && agent::covering_pane_takes_the_keys(covers, pane.is_live(), self.control_acted_last);
        let mut changed = false;
        // The new size first, so the keys taken after it ask for no other.
        let size = (drawn.width, drawn.height);
        if let Some(pane) = self.pane.as_mut()
            && pane.phase == PanePhase::Open
            && !drawn.is_empty()
            && pane.fitted != Some(size)
        {
            pane.fitted = Some(size);
            changed = self.reclaim_size();
        }
        if take_keys {
            self.hand_the_pane_the_keys();
            changed = true;
        }
        changed
    }

    /// Ask the agent for the size the pane was last fitted to, when it has
    /// another; whether it asked. Only an open pane asks.
    fn reclaim_size(&mut self) -> bool {
        let Some(pane) = self.pane.as_mut() else {
            return false;
        };
        let Some(size) = pane.fitted.filter(|_| pane.phase == PanePhase::Open) else {
            return false;
        };
        if size == pane.size {
            return false;
        }
        pane.size = size;
        self.outbox.pane.push(PaneCommand::Resize {
            cols: size.0,
            rows: size.1,
        });
        true
    }

    /// The size to attach at, from the last frame's content area; `None` when
    /// nothing was drawn.
    pub fn pane_attach_size(&self) -> Option<(u16, u16)> {
        let content = self.frame.content_area;
        if content.is_empty() {
            return None;
        }
        let shares = split(content, true);
        let area = inner(shares.pane, shares.board.width > 0);
        Some((area.width, area.height))
    }
}

/// What a paste goes to when the pane does not have the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasteFront {
    Nothing,
    Palette,
    Picker,
    Text(TextField),
}

/// `code` as a terminal sends it typed: an upper-case letter with Shift.
fn typed(code: KeyCode) -> KeyEvent {
    let modifiers = match code {
        KeyCode::Char(c) if c.is_uppercase() => KeyModifiers::SHIFT,
        _ => KeyModifiers::NONE,
    };
    KeyEvent::new(code, modifiers)
}

/// What the keyboard and the mouse do with a pane.
impl App {
    /// Whether the control channel is acting; if so, note that it was refused
    /// (`Refusal::KeyboardOnly`). Every action that would show or reach an
    /// agent's terminal asks this first and does nothing when it answers
    /// true: only a person at the keyboard opens, closes or focuses a pane,
    /// types into one, or has herdr or the `show` command bring an agent
    /// forward.
    pub(super) fn refuse_control(&mut self) -> bool {
        let control = self.hands == Hands::Control;
        if control {
            self.control_refused = true;
        }
        control
    }

    /// The line `tui screen` shows where the pane is drawn, and where.
    /// `None` when the last frame drew no pane. The overlays the frame drew
    /// are left to be read.
    pub fn pane_redaction(&self) -> Option<Redaction> {
        let pane = self.pane.as_ref()?;
        if self.frame.pane_area.is_empty() {
            return None;
        }
        Some(Redaction {
            area: self.frame.pane_area,
            line: format!(
                "{}: an agent's terminal, shown only to the person at the keyboard",
                pane.identifier
            ),
            shown: self.frame.overlay_areas.clone(),
        })
    }

    /// Whether key presses go to the agent: a pane opening or open holds
    /// the keys, and no overlay (an error, the help, a popup, a field being
    /// typed in) is over it.
    pub fn pane_has_keys(&self) -> bool {
        !self.overlay_open()
            && self
                .pane
                .as_ref()
                .is_some_and(|pane| pane.is_live() && pane.keys == Side::Pane)
    }

    /// Whether an overlay (an error, the help, a popup, a field being typed
    /// in) is over whatever holds the keys.
    fn overlay_open(&self) -> bool {
        self.view.error_popup.is_some()
            || self.view.show_help
            || self.view.popup != Popup::None
            || self.view.input_mode != InputMode::Normal
    }

    /// A key press while the pane holds the keys. The leave key closes a
    /// pane that covers the board, and otherwise gives the board the keys.
    /// `Shift+PageUp` and `Shift+PageDown` scroll the pane a page, once it is
    /// open (`agent::scroll`). Any other press a terminal sends is sent to
    /// the agent once the pane is open. Everything but the leave key is
    /// dropped while the pane is opening. None of this from the control
    /// channel.
    pub fn key_to_pane(&mut self, key: KeyEvent) {
        if self.refuse_control() {
            return;
        }
        let Some(pressed) = pane_key(&key) else {
            return;
        };
        if self.leave_key.is_pressed_as(&pressed) {
            if self.pane_covers_board() {
                self.request(agent::Request::ClosePane);
            } else if let Some(pane) = self.pane.as_mut() {
                pane.keys = Side::Board;
            }
            return;
        }
        let open = self
            .pane
            .as_ref()
            .is_some_and(|pane| pane.phase == PanePhase::Open);
        if !open {
            return;
        }
        if pressed.scrolls() {
            // A scroll reaches no agent, so the size is not taken back.
            let up = pressed.code == PaneKeyCode::PageUp;
            self.outbox.pane.push(PaneCommand::Page { up });
            return;
        }
        self.reclaim_size();
        self.outbox.pane.push(PaneCommand::Key(pressed));
    }

    /// The wheel over the pane, at frame cell `x`, `y`: up or down a turn.
    ///
    /// The pane's engine decides where the turn goes (`agent::scroll`): the
    /// agent's scrollback, the agent itself when it tracks the mouse, or
    /// nowhere. It is placed on the cell of the agent's screen under the
    /// pointer, as `paint` lays the screen out; over the title row or the
    /// left border, on the nearest cell, so the whole pane scrolls. An open
    /// pane or an exited one, whose last screen can still be read, takes it;
    /// one opening, lost, or with no screen yet has nothing to scroll. The
    /// wheel never moves the keys: a click does that. Refused for the
    /// control channel, which has no mouse today.
    pub(super) fn wheel_over_pane(&mut self, x: u16, y: u16, up: bool) {
        if self.refuse_control() {
            return;
        }
        let inner = self.frame.pane_inner;
        let Some(pane) = self.pane.as_ref() else {
            return;
        };
        if !matches!(pane.phase, PanePhase::Open | PanePhase::Exited) {
            return;
        }
        let screen = &pane.screen;
        if screen.cols == 0 || screen.rows == 0 {
            return;
        }
        let col = x.saturating_sub(inner.x).min(screen.cols - 1);
        let row = y
            .saturating_sub(inner.y)
            .saturating_add(first_row(screen.rows, inner.height))
            .min(screen.rows - 1);
        self.outbox.pane.push(PaneCommand::Wheel { up, col, row });
    }

    /// Text the person pasted, which reaches one of four places: the agent,
    /// a text field of linear-tui, the filter of the palette or a picker, or
    /// nowhere. It only ever comes from the terminal, so the control channel
    /// is not asked about. A paste never submits, confirms, picks, or moves
    /// between fields.
    ///
    /// In the moments after the agent ends (the key guard), it is dropped:
    /// it was meant for the agent. While the pane has the keys, it is sent
    /// to the agent whole, as one paste, once the pane is open, and dropped
    /// while it is opening. Otherwise it goes to what is in front:
    ///
    /// - an error or the help: nothing, and neither is dismissed;
    /// - the palette or a picker: its printable characters go into the
    ///   filter, in order, as typing them would, so the list narrows; line
    ///   breaks and every control character are dropped;
    /// - a single-line text field (Enter submits it or moves on): its
    ///   printable characters, typed; a run of line breaks inside the paste
    ///   as one space, and line breaks at either end dropped;
    /// - a multi-line text field (Enter makes a new line): its printable
    ///   characters, typed, and each line break (`\r\n` counts as one) as
    ///   a new line;
    /// - anything else, such as the board or a form field that is not text:
    ///   nothing, as the board never runs a paste as bindings.
    ///
    /// Everywhere a tab and every other control character are dropped, so
    /// a paste never moves the focus between the fields of a form. A chord
    /// begun on the board (`g`) ends with any paste, wherever it goes: the
    /// key typed after it starts afresh.
    pub fn paste(&mut self, text: String) {
        self.end_chord();
        let guarded = self.pane_guard.is_some_and(|until| Instant::now() < until);
        if guarded {
            return;
        }
        if self.pane_has_keys() {
            if self
                .pane
                .as_ref()
                .is_some_and(|pane| pane.phase == PanePhase::Open)
            {
                self.reclaim_size();
                self.outbox.pane.push(PaneCommand::Paste(text));
            }
            return;
        }
        // Line breaks seen since the last character typed, `\r\n` as one.
        let mut breaks = 0;
        let mut typed_any = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' || c == '\n' {
                if c == '\r' {
                    chars.next_if_eq(&'\n');
                }
                breaks += 1;
                continue;
            }
            if c.is_control() {
                continue;
            }
            match self.paste_front() {
                PasteFront::Nothing => return,
                PasteFront::Palette => handle_key(self, typed(KeyCode::Char(c))),
                // The path a typed character takes once a query is begun:
                // before one, `q`, `j`, `k`, `g` and digits would act.
                PasteFront::Picker => self.popup_type(c),
                PasteFront::Text(TextField::SingleLine) => {
                    if breaks > 0 && typed_any {
                        handle_key(self, typed(KeyCode::Char(' ')));
                    }
                    handle_key(self, typed(KeyCode::Char(c)));
                }
                PasteFront::Text(TextField::MultiLine) => {
                    for _ in 0..breaks {
                        handle_key(self, typed(KeyCode::Enter));
                    }
                    handle_key(self, typed(KeyCode::Char(c)));
                }
            }
            breaks = 0;
            typed_any = true;
        }
        // Line breaks that end the paste: only a multi-line field keeps them.
        if breaks > 0 && self.paste_front() == PasteFront::Text(TextField::MultiLine) {
            for _ in 0..breaks {
                handle_key(self, typed(KeyCode::Enter));
            }
        }
    }

    /// What a paste would go to, the pane aside: in the order a key press
    /// meets them in `handle_key`, a text field as the key handler's own
    /// contexts tell it.
    fn paste_front(&self) -> PasteFront {
        if self.view.error_popup.is_some() || self.view.show_help {
            PasteFront::Nothing
        } else if self.view.popup == Popup::Palette {
            PasteFront::Palette
        } else if self.view.popup != Popup::None {
            PasteFront::Picker
        } else {
            text_field(self).map_or(PasteFront::Nothing, PasteFront::Text)
        }
    }

    /// The leave key, pressed with the board holding the keys: it closes a
    /// pane that covers the board, says how to close a pane whose agent has
    /// ended, and otherwise gives the pane the keys. None of this from the
    /// control channel.
    pub fn leave_key_pressed(&mut self) {
        if self.refuse_control() {
            return;
        }
        if self.pane_covers_board() {
            self.request(agent::Request::ClosePane);
            return;
        }
        let Some(pane) = self.pane.as_mut() else {
            return;
        };
        if pane.has_ended() {
            let status = format!(
                "{}'s agent {}: g w closes its pane",
                pane.identifier,
                pane.ended_as()
            );
            self.set_status(status);
            return;
        }
        self.give_pane_the_keys();
    }

    /// Whether a pane waits for the person: it covers the board, its agent
    /// runs, the board has the keys and nothing is over it, because the
    /// control channel acted since the person last did.
    pub fn pane_waits(&self) -> bool {
        self.control_acted_last
            && self.pane_covers_board()
            && !self.overlay_open()
            && self
                .pane
                .as_ref()
                .is_some_and(|pane| pane.is_live() && pane.keys == Side::Board)
    }

    /// The person's key press while a pane waits for them: any key but the
    /// leave key gives it the keys and does nothing else, so a key meant for
    /// the agent never runs unseen as one of the board's bindings. Whether
    /// the press was taken so; the leave key is left to close the pane.
    pub fn wake_waiting_pane(&mut self, key: &KeyEvent) -> bool {
        if self.hands != Hands::Keyboard || !self.pane_waits() {
            return false;
        }
        if pane_key(key).is_some_and(|pressed| self.leave_key.is_pressed_as(&pressed)) {
            return false;
        }
        self.control_acted_last = false;
        self.hand_the_pane_the_keys();
        true
    }

    /// Give the pane the keys, unless the control channel asks: the one way a
    /// person's action (the leave key, a click) gives them.
    pub(super) fn give_pane_the_keys(&mut self) {
        if self.refuse_control() {
            return;
        }
        self.hand_the_pane_the_keys();
    }

    /// The pane takes the keys. The board gives them up, so a chord begun on
    /// it ends: a key typed after coming back must not finish it. Called
    /// unrefused only by `pane_opening` (the runtime carrying out `g w`),
    /// `fit_pane` (after a frame, and never while the control channel acted
    /// last) and `wake_waiting_pane` (the person's key), none of which is the
    /// control channel acting, however the hands are set.
    fn hand_the_pane_the_keys(&mut self) {
        if let Some(pane) = self.pane.as_mut() {
            pane.keys = Side::Pane;
            self.end_chord();
            self.reclaim_size();
        }
    }

    /// Whether the last frame drew the pane over the whole board.
    pub fn pane_covers_board(&self) -> bool {
        self.frame.pane_area != Rect::ZERO && self.frame.pane_area == self.frame.content_area
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::layout::Rect;

    use super::*;
    use crate::config::Config;
    use crate::core::entity::{Hosted, PaneCell, PaneCommand, PaneEvent, PaneKey, PaneModes};
    use crate::core::usecase::{Request, agent};
    use crate::interface::tui::app::{App, FormField, IssueSource, ListRow};
    use crate::interface::tui::pane_key::pane_key;

    fn hosted(identifier: &str) -> Hosted {
        Hosted {
            identifier: identifier.into(),
            organization: None,
            command: vec!["claude".into()],
            cwd: "/work".into(),
            status: AgentStatus::Working,
            title: String::new(),
            showable: true,
            launch_failed: None,
        }
    }

    /// `ENG-42` and `ENG-51`, both hosted, in a build that shows panes, with
    /// the frame's areas as a 200 by 40 draw with a pane leaves them.
    fn app() -> App {
        let mut app = App::new(&Config::default());
        app.store.teams =
            vec![serde_json::from_str(r#"{"id":"t","name":"Engineering","key":"ENG"}"#).unwrap()];
        app.store.issues[IssueSource::Team].items = vec![
            serde_json::from_str(r#"{"id":"i1","identifier":"ENG-42","title":"a","priority":0}"#)
                .unwrap(),
            serde_json::from_str(r#"{"id":"i2","identifier":"ENG-51","title":"b","priority":0}"#)
                .unwrap(),
        ];
        app.panes = true;
        app.set_hosted(vec![hosted("ENG-42"), hosted("ENG-51")]);
        app.frame.content_area = Rect::new(26, 0, 174, 39);
        app.frame.pane_area = Rect::new(113, 0, 87, 39);
        app.frame.pane_inner = Rect::new(114, 1, 86, 38);
        app.frame.list_area = Rect::new(26, 3, 87, 2);
        app.frame.list_rows = vec![
            ListRow::Issue {
                ordinal: 0,
                depth: 0,
            },
            ListRow::Issue {
                ordinal: 1,
                depth: 0,
            },
        ];
        app.outbox.requests.clear();
        app
    }

    fn opening(app: &mut App) {
        app.pane_opening("ENG-42".into(), (86, 38));
    }

    fn opened(app: &mut App) {
        opening(app);
        let now = Instant::now();
        app.pane_event(PaneEvent::Opened { cols: 86, rows: 38 }, now);
        app.pane_event(PaneEvent::Title("\u{2733} Claude Code".into()), now);
        app.pane_event(PaneEvent::Status(AgentStatus::Working), now);
    }

    fn press(app: &mut App, key: KeyEvent) {
        crate::interface::tui::keys::handle_key(app, key);
    }

    fn plain(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn leave() -> KeyEvent {
        ctrl('\\')
    }

    fn sent(app: &App) -> Vec<PaneCommand> {
        app.outbox.pane.clone()
    }

    fn pane(app: &App) -> &PaneView {
        app.pane.as_ref().expect("a pane")
    }

    fn keys(app: &App) -> Side {
        pane(app).keys
    }

    fn key_of(event: KeyEvent) -> PaneKey {
        pane_key(&event).expect("a key")
    }

    fn screen(text: &str) -> PaneScreen {
        PaneScreen {
            cols: 1,
            rows: 1,
            cells: vec![PaneCell {
                text: text.into(),
                ..PaneCell::default()
            }],
            cursor: None,
            ..PaneScreen::default()
        }
    }

    fn close_pane() -> Vec<Request> {
        vec![Request::Agent(agent::Request::ClosePane)]
    }

    fn requests(app: &App) -> Vec<Request> {
        app.outbox.requests.iter().cloned().collect()
    }

    /// Makes the pane cover the board, as a frame under 120 columns does.
    fn covering(app: &mut App) {
        app.frame.pane_area = app.frame.content_area;
        app.frame.pane_inner = Rect::new(26, 1, 174, 38);
    }

    /// A screen whose agent takes bracketed paste, or not.
    fn pasting(bracketed_paste: bool) -> PaneScreen {
        PaneScreen {
            modes: PaneModes {
                bracketed_paste,
                ..PaneModes::default()
            },
            ..screen("x")
        }
    }

    /// A note on the view, `look`, written by the person at the keyboard.
    fn noted(app: &mut App) {
        app.start_note_on_view();
        for c in "look".chars() {
            app.view.note.insert(c);
        }
        app.submit_note();
        assert_eq!(app.notes.len(), 1);
    }

    fn status(app: &App) -> Option<&str> {
        app.view.status_message.as_deref()
    }

    /// Ends the guard an exit or a loss set.
    fn guard_passed(app: &mut App) {
        app.pane_guard = Some(Instant::now() - Duration::from_secs(1));
    }

    /// The pane shows as soon as the attach begins, opening, with the keys.
    #[test]
    fn a_pane_shows_at_once_as_opening_and_has_the_keys() {
        let mut app = app();
        opening(&mut app);
        assert_eq!(pane(&app).phase, PanePhase::Opening);
        assert_eq!(keys(&app), Side::Pane);
        assert_eq!(pane(&app).screen, PaneScreen::default());
        assert!(app.pane_has_keys());
    }

    /// A key pressed before the attach answers is neither sent nor run as a
    /// binding.
    #[test]
    fn keys_pressed_while_opening_are_not_sent_and_run_no_binding() {
        let mut app = app();
        opening(&mut app);
        let (dest, screen) = (app.nav.dest, app.nav.screen);
        for c in ['q', 'g', 'm'] {
            press(&mut app, plain(c));
        }
        assert!(!app.should_quit);
        assert_eq!((app.nav.dest, app.nav.screen), (dest, screen));
        assert!(sent(&app).is_empty());
    }

    /// The leave key gives the keys to the board while the pane is opening.
    #[test]
    fn the_leave_key_works_while_opening() {
        let mut app = app();
        opening(&mut app);
        press(&mut app, leave());
        assert_eq!(keys(&app), Side::Board);
    }

    /// Once the attach answers, the pane is open at the size the host has.
    #[test]
    fn once_opened_the_pane_is_open_at_the_hosts_size() {
        let mut app = app();
        opening(&mut app);
        app.pane_event(PaneEvent::Opened { cols: 80, rows: 24 }, Instant::now());
        assert_eq!(pane(&app).phase, PanePhase::Open);
        assert_eq!(pane(&app).size, (80, 24));
    }

    /// An attach refused or failed closes the pane, says why, and guards
    /// the keys typed for the agent.
    #[test]
    fn an_attach_that_fails_closes_the_pane_and_says_why() {
        let mut app = app();
        opening(&mut app);
        app.pane_event(PaneEvent::Lost("no host".into()), Instant::now());
        assert!(app.pane.is_none());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42 could not be shown: no host")
        );
        assert!(app.outbox.agents_changed);
        press(&mut app, plain('q'));
        assert!(!app.should_quit);
    }

    /// While the attach has not answered, no resize is asked for.
    #[test]
    fn nothing_is_asked_of_the_host_while_opening() {
        let mut app = app();
        opening(&mut app);
        app.frame.pane_inner = Rect::new(114, 1, 80, 30);
        assert!(!app.fit_pane());
        assert!(sent(&app).is_empty());
    }

    /// With the pane holding the keys, a key goes to the agent, not to a
    /// binding.
    #[test]
    fn a_key_goes_to_the_agent_and_to_no_binding() {
        let mut app = app();
        opened(&mut app);
        let (dest, screen) = (app.nav.dest, app.nav.screen);
        for c in ['q', 'g', 'm'] {
            press(&mut app, plain(c));
        }
        assert!(!app.should_quit);
        assert_eq!((app.nav.dest, app.nav.screen), (dest, screen));
        assert_eq!(
            sent(&app),
            ['q', 'g', 'm']
                .map(|c| PaneCommand::Key(key_of(plain(c))))
                .to_vec()
        );
    }

    /// Ctrl+C reaches the agent and does not quit linear-tui.
    #[test]
    fn ctrl_c_goes_to_the_agent_and_does_not_quit() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, ctrl('c'));
        assert!(!app.should_quit);
        assert_eq!(sent(&app), [PaneCommand::Key(key_of(ctrl('c')))]);
    }

    /// The leave key gives the keys to the board, and again to the pane.
    #[test]
    fn the_leave_key_moves_the_keys_to_the_board_and_back() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, leave());
        assert_eq!(keys(&app), Side::Board);
        press(&mut app, leave());
        assert_eq!(keys(&app), Side::Pane);
        assert!(sent(&app).is_empty());
    }

    /// A terminal that reports Ctrl+\ as Ctrl+4 still leaves.
    #[test]
    fn ctrl_4_is_read_as_the_leave_key() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, ctrl('4'));
        assert_eq!(keys(&app), Side::Board);
        press(&mut app, ctrl('4'));
        assert_eq!(keys(&app), Side::Pane);
        assert!(sent(&app).is_empty());
    }

    /// A configured leave key leaves, and the default goes to the agent.
    #[test]
    fn a_configured_leave_key_replaces_the_default() {
        let mut app = app();
        app.leave_key = PaneKey::leave_key("alt+x").unwrap();
        opened(&mut app);
        press(&mut app, leave());
        assert_eq!(keys(&app), Side::Pane);
        assert_eq!(sent(&app), [PaneCommand::Key(key_of(leave()))]);
        press(
            &mut app,
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT),
        );
        assert_eq!(keys(&app), Side::Board);
    }

    /// The leave key closes a pane that covers the board, as there is no
    /// board to go back to.
    #[test]
    fn the_leave_key_closes_a_pane_that_covers_the_board() {
        let mut app = app();
        opened(&mut app);
        covering(&mut app);
        press(&mut app, leave());
        assert_eq!(requests(&app), close_pane());
        assert!(sent(&app).is_empty());
    }

    fn shift(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::SHIFT)
    }

    /// Shift+PageUp and Shift+PageDown scroll the pane, and run no binding.
    #[test]
    fn shift_page_up_and_down_scroll_the_pane() {
        let mut app = app();
        opened(&mut app);
        let selected = app.selected_index();
        press(&mut app, shift(KeyCode::PageUp));
        press(&mut app, shift(KeyCode::PageDown));
        assert_eq!(
            sent(&app),
            [
                PaneCommand::Page { up: true },
                PaneCommand::Page { up: false }
            ]
        );
        assert_eq!(keys(&app), Side::Pane);
        assert_eq!(app.selected_index(), selected);
    }

    /// While the pane opens, the scroll keys are dropped.
    #[test]
    fn the_scroll_keys_are_dropped_while_opening() {
        let mut app = app();
        opening(&mut app);
        press(&mut app, shift(KeyCode::PageUp));
        press(&mut app, shift(KeyCode::PageDown));
        assert!(sent(&app).is_empty());
    }

    /// A press no terminal sends bytes for is not sent.
    #[test]
    fn a_press_no_terminal_sends_is_not_sent() {
        let mut app = app();
        opened(&mut app);
        press(
            &mut app,
            KeyEvent::new(KeyCode::CapsLock, KeyModifiers::NONE),
        );
        assert!(sent(&app).is_empty());
    }

    /// A click gives the keys to the side it lands on.
    #[test]
    fn a_click_gives_the_keys_to_the_side_it_lands_on() {
        let mut app = app();
        opened(&mut app);
        app.click(50, 20);
        assert_eq!(keys(&app), Side::Board);
        app.click(150, 20);
        assert_eq!(keys(&app), Side::Pane);
    }

    /// A click on the board gives it the keys and selects the row clicked.
    #[test]
    fn a_click_on_the_board_still_selects_the_row() {
        let mut app = app();
        opened(&mut app);
        assert_eq!(app.selected_index(), 0);
        app.click(30, 4);
        assert_eq!(keys(&app), Side::Board);
        assert_eq!(app.selected_index(), 1);
    }

    /// A screen of 86 columns by `rows`, blank.
    fn screen_of(rows: u16) -> PaneScreen {
        PaneScreen {
            cols: 86,
            rows,
            cells: vec![PaneCell::default(); 86 * usize::from(rows)],
            ..PaneScreen::default()
        }
    }

    /// The pane open on a screen of 86 by `rows`, the board with the keys.
    fn shown(app: &mut App, rows: u16) {
        opened(app);
        app.pane_event(PaneEvent::Screen(screen_of(rows)), Instant::now());
        press(app, leave());
        assert_eq!(keys(app), Side::Board);
    }

    fn wheel(up: bool, col: u16, row: u16) -> PaneCommand {
        PaneCommand::Wheel { up, col, row }
    }

    /// The wheel over the pane scrolls it, and the board stays where it was.
    #[test]
    fn the_wheel_over_the_pane_scrolls_it_not_the_board() {
        let mut app = app();
        shown(&mut app, 38);
        let inner = app.frame.pane_inner;
        app.wheel(150, 20, -1);
        assert_eq!(sent(&app), [wheel(true, 150 - inner.x, 20 - inner.y)]);
        assert_eq!(app.selected_index(), 0);
        assert_eq!(keys(&app), Side::Board);
        app.wheel(30, 4, 1);
        assert_eq!(app.selected_index(), 1);
    }

    /// A screen taller than the pane is placed as it is painted, by its bottom rows.
    #[test]
    fn the_wheel_is_placed_on_the_screen_as_it_is_painted() {
        let mut app = app();
        shown(&mut app, 48);
        let inner = app.frame.pane_inner;
        app.wheel(150, inner.y, 1);
        assert_eq!(sent(&app), [wheel(false, 150 - inner.x, 10)]);
    }

    /// The wheel over the title row is placed on the top row.
    #[test]
    fn the_wheel_over_the_title_row_is_placed_on_the_top_row() {
        let mut app = app();
        shown(&mut app, 48);
        let area = app.frame.pane_area;
        app.wheel(area.x, area.y, -1);
        assert_eq!(sent(&app), [wheel(true, 0, 10)]);
    }

    /// The wheel over a pane that is opening, or whose connection is gone, does nothing.
    #[test]
    fn the_wheel_over_an_opening_or_lost_pane_does_nothing() {
        let mut opening_app = app();
        opening(&mut opening_app);
        opening_app.wheel(150, 20, -1);
        assert!(sent(&opening_app).is_empty());
        let mut lost = app();
        shown(&mut lost, 38);
        lost.pane_event(PaneEvent::Lost("gone".into()), Instant::now());
        lost.wheel(150, 20, -1);
        assert!(sent(&lost).is_empty());
    }

    /// The wheel over an exited pane still reads back.
    #[test]
    fn the_wheel_over_an_exited_pane_still_reads_back() {
        let mut app = app();
        shown(&mut app, 38);
        app.pane_event(PaneEvent::Exited, Instant::now());
        app.wheel(150, 20, -1);
        assert_eq!(sent(&app).len(), 1);
        assert!(matches!(sent(&app)[0], PaneCommand::Wheel { up: true, .. }));
    }

    /// The wheel does not give the pane the keys.
    #[test]
    fn the_wheel_does_not_move_the_keys() {
        let mut app = app();
        shown(&mut app, 38);
        app.wheel(150, 20, 1);
        assert_eq!(keys(&app), Side::Board);
        press(&mut app, leave());
        app.wheel(30, 4, 1);
        assert_eq!(keys(&app), Side::Pane);
    }

    /// An overlay over the pane takes the wheel.
    #[test]
    fn an_overlay_over_the_pane_takes_the_wheel() {
        let mut app = app();
        shown(&mut app, 38);
        app.open_help();
        app.wheel(150, 20, 1);
        assert_eq!(app.view.help_scroll, 1);
        assert!(sent(&app).is_empty());
    }

    /// `g w` on the issue the pane shows asks to close the pane.
    #[test]
    fn g_w_on_the_shown_issue_asks_to_close() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, leave());
        press(&mut app, plain('g'));
        press(&mut app, plain('w'));
        assert_eq!(requests(&app), close_pane());
    }

    /// `g w` on another hosted issue asks for its pane in place of this one.
    #[test]
    fn g_w_on_another_hosted_issue_asks_to_swap() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, leave());
        press(&mut app, plain('j'));
        press(&mut app, plain('g'));
        press(&mut app, plain('w'));
        assert_eq!(
            requests(&app),
            [Request::Agent(agent::Request::OpenPane {
                identifier: "ENG-51".into()
            })]
        );
    }

    /// A newer screen replaces the one shown.
    #[test]
    fn a_newer_screen_replaces_the_one_shown() {
        let mut app = app();
        opened(&mut app);
        let now = Instant::now();
        app.pane_event(PaneEvent::Screen(screen("a")), now);
        app.pane_event(PaneEvent::Screen(screen("b")), now);
        assert_eq!(pane(&app).screen, screen("b"));
    }

    /// The agent's title and its state are taken as they change.
    #[test]
    fn a_title_and_a_state_change_are_shown() {
        let mut app = app();
        opened(&mut app);
        assert_eq!(pane(&app).title, "\u{2733} Claude Code");
        assert_eq!(pane(&app).status, AgentStatus::Working);
        let now = Instant::now();
        app.pane_event(PaneEvent::Title("other".into()), now);
        app.pane_event(PaneEvent::Status(AgentStatus::Blocked), now);
        assert_eq!(pane(&app).title, "other");
        assert_eq!(pane(&app).status, AgentStatus::Blocked);
    }

    /// When the agent exits, the board gets the keys back and the last
    /// screen stays.
    #[test]
    fn when_the_agent_exits_the_keys_go_back_and_the_screen_stays() {
        let mut app = app();
        opened(&mut app);
        let now = Instant::now();
        app.pane_event(PaneEvent::Screen(screen("a")), now);
        app.pane_event(PaneEvent::Exited, now);
        assert_eq!(pane(&app).phase, PanePhase::Exited);
        assert_eq!(keys(&app), Side::Board);
        assert_eq!(pane(&app).screen, screen("a"));
    }

    /// When the agent exits, the hosts are asked again, so its row marks it
    /// done without waiting for the next look.
    #[test]
    fn when_the_agent_exits_its_row_follows() {
        let mut app = app();
        opened(&mut app);
        app.outbox.agents_changed = false;
        app.pane_event(PaneEvent::Exited, Instant::now());
        assert!(app.outbox.agents_changed);
    }

    /// The row of the issue in the pane takes the agent's state as soon as the pane hears it.
    #[test]
    fn the_row_takes_the_panes_state_at_once() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Status(AgentStatus::Blocked), Instant::now());
        assert_eq!(
            app.agent_for("ENG-42").map(|a| a.status),
            Some(AgentStatus::Blocked)
        );
    }

    /// When the agent in the pane exits, its row is marked done at once.
    #[test]
    fn when_the_agent_in_the_pane_exits_its_row_is_done_at_once() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Exited, Instant::now());
        assert_eq!(
            app.agent_for("ENG-42").map(|a| a.status),
            Some(AgentStatus::Done)
        );
        assert!(app.hosted_on("ENG-42").is_some());
    }

    /// The watcher's next answer is still the word on the row.
    #[test]
    fn the_watchers_next_answer_replaces_the_panes_word() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Status(AgentStatus::Blocked), Instant::now());
        let mut idle = hosted("ENG-42");
        idle.status = AgentStatus::Idle;
        app.set_hosted(vec![idle, hosted("ENG-51")]);
        assert_eq!(
            app.agent_for("ENG-42").map(|a| a.status),
            Some(AgentStatus::Idle)
        );
    }

    /// The pane's state does not touch another issue's row.
    #[test]
    fn the_panes_state_leaves_other_rows_alone() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Status(AgentStatus::Blocked), Instant::now());
        app.pane_event(PaneEvent::Exited, Instant::now());
        assert_eq!(
            app.agent_for("ENG-51").map(|a| a.status),
            Some(AgentStatus::Working)
        );
    }

    /// A pane whose host the watcher has not listed adds no row.
    #[test]
    fn the_panes_state_adds_no_host_the_watcher_has_not_listed() {
        let mut app = app();
        app.set_hosted(vec![hosted("ENG-51")]);
        opened(&mut app);
        app.pane_event(PaneEvent::Status(AgentStatus::Blocked), Instant::now());
        assert_eq!(app.agent_for("ENG-42"), None);
        assert_eq!(app.hosted.len(), 1);
    }

    /// Keys typed for the agent just after it exits are swallowed, not run
    /// as bindings; once the guard has passed they are bindings again.
    #[test]
    fn keys_typed_right_after_the_exit_are_swallowed_not_run_as_bindings() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Exited, Instant::now());
        press(&mut app, plain('q'));
        assert!(!app.should_quit);
        guard_passed(&mut app);
        press(&mut app, plain('q'));
        assert!(app.should_quit);
    }

    /// An exit while the board has the keys guards nothing.
    #[test]
    fn an_exit_while_the_board_has_the_keys_sets_no_guard() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, leave());
        app.pane_event(PaneEvent::Exited, Instant::now());
        assert_eq!(app.pane_guard, None);
        press(&mut app, plain('q'));
        assert!(app.should_quit);
    }

    /// A lost connection keeps the last screen, gives the board the keys,
    /// says why, and has the row follow.
    #[test]
    fn a_lost_pane_keeps_its_screen_and_gives_the_keys_back() {
        let mut app = app();
        opened(&mut app);
        let now = Instant::now();
        app.pane_event(PaneEvent::Screen(screen("a")), now);
        app.pane_event(
            PaneEvent::Lost("the host closed the connection".into()),
            now,
        );
        assert_eq!(
            pane(&app).phase,
            PanePhase::Lost("the host closed the connection".into())
        );
        assert_eq!(keys(&app), Side::Board);
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42: the host closed the connection")
        );
        assert!(app.outbox.agents_changed);
        assert_eq!(pane(&app).screen, screen("a"));
        assert!(app.pane_guard.is_some_and(|until| until > now));
    }

    /// A pane whose agent has ended cannot take the keys, by the leave key
    /// or by a click.
    #[test]
    fn an_ended_pane_cannot_take_the_keys() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Exited, Instant::now());
        guard_passed(&mut app);
        press(&mut app, leave());
        assert_eq!(keys(&app), Side::Board);
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42's agent has exited: g w closes its pane")
        );
        app.click(150, 20);
        assert_eq!(keys(&app), Side::Board);
        assert!(!app.pane_has_keys());
    }

    /// An overlay over the pane takes the next key.
    #[test]
    fn an_overlay_over_the_pane_takes_the_next_key() {
        let mut app = app();
        opened(&mut app);
        app.set_error("boom");
        assert!(!app.pane_has_keys());
        press(&mut app, plain('a'));
        assert_eq!(app.view.error_popup, None);
        assert!(sent(&app).is_empty());
        assert!(app.pane_has_keys());
    }

    /// The help over the pane takes the keys while it is open: `j` scrolls
    /// it, another key closes it, and the agent is sent neither. Then the
    /// pane has the keys again.
    #[test]
    fn the_help_over_the_pane_takes_the_keys() {
        let mut app = app();
        opened(&mut app);
        app.open_help();
        assert!(!app.pane_has_keys());
        press(&mut app, plain('j'));
        assert!(app.view.show_help);
        press(&mut app, plain('a'));
        assert!(!app.view.show_help);
        assert!(sent(&app).is_empty());
        assert!(app.pane_has_keys());
    }

    /// A picker over the pane takes the keys while it is open: the arrows
    /// move in it, Esc closes it, and the agent is sent neither. Then the
    /// pane has the keys again.
    #[test]
    fn a_picker_over_the_pane_takes_the_keys() {
        let mut app = app();
        opened(&mut app);
        app.open_group_by();
        assert!(!app.pane_has_keys());
        let at = app.view.popup_index;
        press(&mut app, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.view.popup, Popup::GroupBy);
        assert_ne!(app.view.popup_index, at);
        press(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.view.popup, Popup::None);
        assert!(sent(&app).is_empty());
        assert!(app.pane_has_keys());
    }

    /// A text field over the pane takes the keys while it is open: what is
    /// typed goes into it, Esc closes it, and the agent is sent none of it.
    /// Then the pane has the keys again.
    #[test]
    fn a_text_field_over_the_pane_takes_the_keys() {
        let mut app = app();
        opened(&mut app);
        app.start_comment();
        assert!(!app.pane_has_keys());
        press(&mut app, plain('h'));
        press(&mut app, plain('i'));
        assert_eq!(app.view.comment.value, "hi");
        press(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.view.input_mode, InputMode::Normal);
        assert!(sent(&app).is_empty());
        assert!(app.pane_has_keys());
    }

    /// A pane drawn at another size than the host's asks for a resize, once.
    #[test]
    fn a_changed_pane_size_asks_for_a_resize_once() {
        let mut app = app();
        opening(&mut app);
        app.pane_event(PaneEvent::Opened { cols: 80, rows: 24 }, Instant::now());
        assert!(app.fit_pane());
        assert!(!app.fit_pane());
        assert_eq!(sent(&app), [PaneCommand::Resize { cols: 86, rows: 38 }]);
        assert_eq!(pane(&app).size, (86, 38));
    }

    /// Another attacher (a second linear-tui on the same agent) that gives
    /// the agent its size is learned, and not fought: no resize is asked
    /// for back, so two linear-tui never take turns resizing the agent.
    #[test]
    fn a_size_another_attacher_gives_the_agent_is_learned_not_fought() {
        let mut app = app();
        opened(&mut app);
        assert!(!app.fit_pane());
        app.pane_event(PaneEvent::Resized { cols: 80, rows: 24 }, Instant::now());
        assert_eq!(pane(&app).size, (80, 24));
        assert!(!app.fit_pane());
        assert!(sent(&app).is_empty());
    }

    /// Once another attacher has resized the agent, a key typed in this
    /// pane takes the size back first, so the agent draws for this pane.
    #[test]
    fn a_key_takes_the_size_back_from_another_attacher() {
        let mut app = app();
        opened(&mut app);
        app.fit_pane();
        app.pane_event(PaneEvent::Resized { cols: 80, rows: 24 }, Instant::now());
        press(&mut app, plain('x'));
        assert_eq!(
            sent(&app),
            [
                PaneCommand::Resize { cols: 86, rows: 38 },
                PaneCommand::Key(key_of(plain('x')))
            ]
        );
        assert_eq!(pane(&app).size, (86, 38));
    }

    /// A paste, or the pane taking the keys, takes the size back too.
    #[test]
    fn a_paste_or_taking_the_keys_takes_the_size_back() {
        let mut app = app();
        opened(&mut app);
        app.fit_pane();
        app.pane_event(PaneEvent::Resized { cols: 80, rows: 24 }, Instant::now());
        app.paste("p".into());
        assert_eq!(
            sent(&app),
            [
                PaneCommand::Resize { cols: 86, rows: 38 },
                PaneCommand::Paste("p".into())
            ]
        );
        app.outbox.pane.clear();
        press(&mut app, leave());
        app.pane_event(PaneEvent::Resized { cols: 80, rows: 24 }, Instant::now());
        press(&mut app, leave());
        assert_eq!(sent(&app), [PaneCommand::Resize { cols: 86, rows: 38 }]);
    }

    /// The pane's own layout changing after another attacher resized the
    /// agent asks for the new size.
    #[test]
    fn a_layout_change_after_another_attacher_asks_for_the_new_size() {
        let mut app = app();
        opened(&mut app);
        app.fit_pane();
        app.pane_event(PaneEvent::Resized { cols: 80, rows: 24 }, Instant::now());
        app.frame.pane_inner = Rect::new(114, 1, 70, 30);
        assert!(app.fit_pane());
        assert_eq!(sent(&app), [PaneCommand::Resize { cols: 70, rows: 30 }]);
    }

    /// A frame too small to draw the pane leaves the agent at its size.
    #[test]
    fn a_frame_too_small_to_draw_sends_no_resize() {
        let mut app = app();
        opening(&mut app);
        app.pane_event(PaneEvent::Opened { cols: 80, rows: 24 }, Instant::now());
        app.frame.pane_inner = Rect::ZERO;
        assert!(!app.fit_pane());
        assert!(sent(&app).is_empty());
    }

    /// The size to attach at is the pane's inner size in the last frame's
    /// content area, beside the board or covering it.
    #[test]
    fn the_pane_is_sized_from_the_last_frame() {
        let mut app = app();
        app.frame.content_area = Rect::new(26, 0, 174, 39);
        assert_eq!(app.pane_attach_size(), Some((86, 38)));
        app.frame.content_area = Rect::new(0, 0, 100, 29);
        assert_eq!(app.pane_attach_size(), Some((100, 28)));
        app.frame.content_area = Rect::ZERO;
        assert_eq!(app.pane_attach_size(), None);
    }

    /// A pane that was not tried changes nothing: with none open none
    /// shows, an open one stays as it was, and the status says why.
    #[test]
    fn a_pane_that_was_not_tried_says_why() {
        let mut app = app();
        app.pane_refused("not this one".into());
        assert!(app.pane.is_none());
        assert_eq!(app.view.status_message.as_deref(), Some("not this one"));
        opened(&mut app);
        let before = app.pane.clone();
        app.pane_refused("not this one".into());
        assert_eq!(app.pane, before);
        assert_eq!(app.view.status_message.as_deref(), Some("not this one"));
    }

    /// A frame that comes to cover the board gives a live pane the keys.
    #[test]
    fn a_pane_that_comes_to_cover_the_board_takes_the_keys() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, leave());
        covering(&mut app);
        assert!(app.fit_pane());
        assert_eq!(keys(&app), Side::Pane);
        app.outbox.pane.clear();
        press(&mut app, plain('j'));
        assert_eq!(sent(&app), [PaneCommand::Key(key_of(plain('j')))]);
        assert_eq!(app.selected_index(), 0);
    }

    /// An ended pane covering the board answers only the leave key, which
    /// closes it.
    #[test]
    fn an_ended_pane_that_covers_the_board_answers_only_the_leave_key() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Exited, Instant::now());
        covering(&mut app);
        assert!(!app.fit_pane());
        guard_passed(&mut app);
        press(&mut app, plain('j'));
        assert_eq!(app.selected_index(), 0);
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42's agent has exited: Ctrl+\\ closes its pane")
        );
        press(&mut app, plain('q'));
        assert!(!app.should_quit);
        assert!(app.outbox.requests.is_empty());
        press(&mut app, leave());
        assert_eq!(requests(&app), close_pane());
    }

    /// An event that comes after its pane closed does nothing.
    #[test]
    fn an_event_with_no_pane_does_nothing() {
        let mut app = app();
        app.pane_event(PaneEvent::Screen(screen("a")), Instant::now());
        assert!(app.pane.is_none());
    }

    /// A chord begun on the board ends when the pane takes the keys, so a
    /// key typed after coming back does not finish it.
    #[test]
    fn a_chord_begun_on_the_board_ends_when_the_pane_takes_the_keys() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, leave());
        press(&mut app, plain('g'));
        press(&mut app, leave());
        assert_eq!(app.view.pending_chord, None);
        press(&mut app, leave());
        press(&mut app, plain('w'));
        assert!(app.outbox.requests.is_empty());
    }

    /// A lost pane covering the board says it is gone when a key is
    /// swallowed: its agent may still run.
    #[test]
    fn a_lost_pane_over_the_board_says_it_is_gone_when_a_key_is_swallowed() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Lost("x".into()), Instant::now());
        covering(&mut app);
        guard_passed(&mut app);
        press(&mut app, plain('j'));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42's agent is gone: Ctrl+\\ closes its pane")
        );
    }

    /// The leave key beside a lost pane says it is gone and how to close it.
    #[test]
    fn the_leave_key_beside_a_lost_pane_says_it_is_gone() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Lost("x".into()), Instant::now());
        guard_passed(&mut app);
        press(&mut app, leave());
        assert_eq!(keys(&app), Side::Board);
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42's agent is gone: g w closes its pane")
        );
    }

    /// A paste ends a chord begun on the board: the key typed after it
    /// starts afresh, so `g`, a paste, then `w` opens no pane.
    #[test]
    fn a_paste_ends_a_pending_chord() {
        let mut app = app();
        press(&mut app, plain('g'));
        assert!(app.view.pending_chord.is_some());
        app.paste("x".into());
        assert_eq!(app.view.pending_chord, None);
        press(&mut app, plain('w'));
        assert!(app.outbox.requests.is_empty());
    }

    /// A paste while the pane has the keys goes to the agent whole, as one
    /// paste.
    #[test]
    fn a_paste_goes_to_the_agent_when_the_pane_has_the_keys() {
        let mut app = app();
        opened(&mut app);
        app.paste("a\nb".into());
        assert_eq!(sent(&app), [PaneCommand::Paste("a\nb".into())]);
    }

    /// A paste before the attach answers is neither sent nor run as
    /// bindings.
    #[test]
    fn a_paste_while_opening_is_dropped() {
        let mut app = app();
        opening(&mut app);
        app.paste("q".into());
        assert!(sent(&app).is_empty());
        assert!(!app.should_quit);
    }

    /// A paste in the moments after the agent ends is dropped, even with a
    /// text field open: it was meant for the agent.
    #[test]
    fn a_paste_right_after_the_exit_is_dropped() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Exited, Instant::now());
        app.start_search();
        app.paste("ab".into());
        assert!(app.list().search.is_empty());
        assert!(sent(&app).is_empty());
    }

    /// An ended pane covering the board takes no paste, and the board under
    /// it runs nothing.
    #[test]
    fn a_paste_does_nothing_while_an_ended_pane_covers_the_board() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Exited, Instant::now());
        covering(&mut app);
        guard_passed(&mut app);
        app.paste("jq".into());
        assert!(sent(&app).is_empty());
        assert!(!app.should_quit);
        assert_eq!(app.selected_index(), 0);
        assert!(app.outbox.requests.is_empty());
    }

    /// A text field open over the pane takes the paste, not the agent.
    #[test]
    fn a_paste_goes_to_a_text_field_open_over_the_pane() {
        let mut app = app();
        opened(&mut app);
        app.start_comment();
        app.paste("a\nb".into());
        assert_eq!(app.view.comment.value, "a\nb");
        assert!(sent(&app).is_empty());
    }

    /// Into a multi-line text field, a line break (`\n`, `\r` or `\r\n`)
    /// is typed as Enter, and a tab and any other control character are
    /// dropped.
    #[test]
    fn a_pasted_line_break_is_enter_and_other_control_characters_are_dropped() {
        let mut app = app();
        app.start_comment();
        app.paste("a\r\nb\rc\nd\u{1b}[2De\u{7f}\u{0}f\tg".into());
        assert_eq!(app.view.comment.value, "a\nb\nc\nd[2Defg");
    }

    /// A paste never submits a single-line field: a line break at its end
    /// is dropped, and the field stays open with the text in it.
    #[test]
    fn a_paste_never_submits_a_single_line_field() {
        let mut app = app();
        app.start_rename();
        app.view.title.clear();
        app.paste("new title\n".into());
        assert_eq!(app.view.input_mode, InputMode::Title);
        assert_eq!(app.view.title.value, "new title");
        assert!(app.outbox.requests.is_empty());

        let mut app = self::app();
        app.start_search();
        app.paste("ab\n".into());
        assert_eq!(app.view.input_mode, InputMode::Search);
        assert_eq!(app.list().search.value, "ab");

        let mut app = self::app();
        for key in [plain('g'), plain('s')] {
            press(&mut app, key);
        }
        press(&mut app, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        for key in [plain('j'), plain('j')] {
            press(&mut app, key);
        }
        press(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.view.input_mode, InputMode::Setting);
        app.view.setting.clear();
        let queued = app.outbox.requests.len();
        app.paste("30\n".into());
        assert_eq!(app.view.input_mode, InputMode::Setting);
        assert_eq!(app.view.setting.value, "30");
        assert_eq!(app.view.setting_error, None);
        assert_eq!(app.outbox.requests.len(), queued);
    }

    /// In a single-line field, a run of line breaks inside the paste is one
    /// space, and `\r\n` is one line break.
    #[test]
    fn line_breaks_inside_a_single_line_paste_become_one_space() {
        let mut app = app();
        app.start_search();
        app.paste("\na\r\n\nb\r\n".into());
        assert_eq!(app.list().search.value, "a b");
    }

    /// In a multi-line field a line break is a line break, and nothing is
    /// submitted.
    #[test]
    fn a_paste_keeps_its_line_breaks_in_a_multi_line_field() {
        let mut app = app();
        app.start_comment();
        app.paste("a\nb".into());
        assert_eq!(app.view.input_mode, InputMode::Comment);
        assert_eq!(app.view.comment.value, "a\nb");
        assert!(app.outbox.requests.is_empty());
    }

    /// A tab in a paste is dropped: it never moves between the fields of a
    /// form, so no letter reaches the Priority field's bindings.
    #[test]
    fn a_paste_never_moves_between_the_fields_of_a_form() {
        let mut app = app();
        app.start_new_issue();
        let before = app.view.new_issue.as_ref().unwrap().priority;
        app.paste("t\td\tjjk".into());
        let form = app.view.new_issue.as_ref().expect("the new-issue form");
        assert_eq!(form.field, FormField::Title);
        assert_eq!(form.title.value, "tdjjk");
        assert_eq!(form.priority, before);
    }

    /// A field that is not text, as the new issue's Priority, takes nothing
    /// from a paste.
    #[test]
    fn a_paste_into_a_field_that_is_not_text_does_nothing() {
        let mut app = app();
        app.start_new_issue();
        app.new_issue_cycle_field(true);
        app.new_issue_cycle_field(true);
        let form = app.view.new_issue.as_ref().unwrap();
        assert_eq!(form.field, FormField::Priority);
        let before = form.priority;
        app.paste("jjk".into());
        let form = app.view.new_issue.as_ref().unwrap();
        assert_eq!(form.priority, before);
        assert_eq!(form.field, FormField::Priority);
        assert_eq!(form.description.value, "");
    }

    /// A paste into the palette goes into its filter, and its line break
    /// runs no command.
    #[test]
    fn a_paste_into_the_palette_filters_and_never_runs_a_command() {
        let mut app = app();
        app.open_palette();
        app.paste("quit\n".into());
        assert_eq!(app.view.popup, Popup::Palette);
        assert_eq!(app.view.palette.query.value, "quit");
        assert!(!app.should_quit);
    }

    /// A paste into a picker narrows it by its filter, and picks nothing:
    /// a `q` that would close it before a query is begun goes into the
    /// filter, and a line break does not pick.
    #[test]
    fn a_paste_into_a_picker_filters_and_never_picks() {
        let mut app = app();
        let grouped = app.view.group_by;
        app.open_group_by();
        app.paste("q".into());
        assert_eq!(app.view.popup, Popup::GroupBy);
        assert_eq!(app.view.popup_query.value, "q");
        app.view.popup_query.clear();
        app.paste("proj\n\t".into());
        assert_eq!(app.view.popup, Popup::GroupBy);
        assert_eq!(app.view.popup_query.value, "proj");
        assert_eq!(app.popup_rows(), [3]);
        assert_eq!(app.view.group_by, grouped);
    }

    /// An error or the help takes nothing from a paste and stays.
    #[test]
    fn a_paste_does_not_dismiss_an_error_or_the_help() {
        let mut app = app();
        app.set_error("boom");
        app.paste("x\n".into());
        assert_eq!(app.view.error_popup.as_deref(), Some("boom"));
        app.dismiss_error();
        app.open_help();
        app.paste("x\n".into());
        assert!(app.view.show_help);
    }

    // The notes into the pane.

    /// With the board focused, Ctrl+S pastes the notes into the agent in the
    /// pane, unsubmitted, and the pane takes the keys.
    #[test]
    fn ctrl_s_with_the_board_focused_pastes_the_notes_into_the_pane() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Screen(pasting(true)), Instant::now());
        press(&mut app, leave());
        noted(&mut app);
        press(&mut app, ctrl('s'));
        let sent = sent(&app);
        assert!(
            matches!(sent.as_slice(), [PaneCommand::Prompt(text)] if text.contains("look")),
            "{sent:?}"
        );
        assert_eq!(keys(&app), Side::Pane);
        assert!(app.notes.is_empty());
        assert_eq!(app.outbox.clipboard, None);
    }

    /// The notes are said to be pasted only once the agent's pane says it
    /// took them whole.
    #[test]
    fn the_notes_are_said_to_be_pasted_only_once_the_agent_took_them() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Screen(pasting(true)), Instant::now());
        press(&mut app, leave());
        noted(&mut app);
        press(&mut app, ctrl('s'));
        let pasted = "Notes pasted into ENG-42's agent, not submitted: read them, then Enter";
        assert_ne!(status(&app), Some(pasted));
        app.pane_event(PaneEvent::PromptPasted, Instant::now());
        assert_eq!(status(&app), Some(pasted));
        assert!(app.notes.is_empty());
        assert_eq!(app.outbox.clipboard, None);
    }

    /// Notes pasted into a pane that could not take them come back, and
    /// their prompt is on the clipboard.
    #[test]
    fn notes_a_pane_could_not_take_come_back_and_are_on_the_clipboard() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Screen(pasting(true)), Instant::now());
        press(&mut app, leave());
        noted(&mut app);
        press(&mut app, ctrl('s'));
        let Some(PaneCommand::Prompt(text)) = sent(&app).pop() else {
            panic!("a prompt");
        };
        app.pane_event(PaneEvent::PromptNotPasted(text.clone()), Instant::now());
        assert_eq!(app.outbox.clipboard, Some(text));
        assert_eq!(app.notes.len(), 1);
        assert_eq!(
            status(&app),
            Some(
                "ENG-42's agent could not take the notes whole, so they are on the clipboard \
                 instead, and kept as notes"
            )
        );
    }

    /// While notes are on their way to the pane's agent, Ctrl+S sends no
    /// more, and keeps them.
    #[test]
    fn while_notes_are_on_their_way_ctrl_s_sends_no_more() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Screen(pasting(true)), Instant::now());
        press(&mut app, leave());
        noted(&mut app);
        press(&mut app, ctrl('s'));
        app.outbox.pane.clear();
        press(&mut app, leave());
        noted(&mut app);
        press(&mut app, ctrl('s'));
        assert!(sent(&app).is_empty());
        assert_eq!(app.notes.len(), 1);
        assert_eq!(
            status(&app),
            Some("ENG-42's agent is still taking the last notes: send these once it has")
        );
    }

    /// Ctrl+S tells why an agent that does not take a paste whole is sent
    /// no notes, and keeps them.
    #[test]
    fn ctrl_s_tells_why_an_agent_that_does_not_take_a_paste_whole_gets_no_notes() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Screen(pasting(false)), Instant::now());
        press(&mut app, leave());
        noted(&mut app);
        press(&mut app, ctrl('s'));
        assert!(sent(&app).is_empty());
        assert_eq!(app.notes.len(), 1);
        assert_eq!(
            status(&app),
            Some(
                "ENG-42's agent does not take a paste whole, so the notes were not sent: \
                 their lines would be submitted one by one"
            )
        );
        assert_eq!(app.outbox.clipboard, None);
    }

    /// Ctrl+S while the pane opens keeps the notes, and says why.
    #[test]
    fn ctrl_s_while_the_pane_opens_keeps_the_notes() {
        let mut app = app();
        opening(&mut app);
        press(&mut app, leave());
        assert_eq!(keys(&app), Side::Board);
        noted(&mut app);
        press(&mut app, ctrl('s'));
        assert!(sent(&app).is_empty());
        assert_eq!(app.notes.len(), 1);
        assert_eq!(
            status(&app),
            Some("ENG-42's terminal is still opening: send the notes once it shows")
        );
    }

    /// Ctrl+S on a pane open with nothing shown yet keeps the notes, and says
    /// it is still opening: the agent's modes are not known before a screen.
    #[test]
    fn ctrl_s_before_the_first_screen_says_the_pane_is_still_opening() {
        let mut app = app();
        opened(&mut app);
        press(&mut app, leave());
        noted(&mut app);
        press(&mut app, ctrl('s'));
        assert!(sent(&app).is_empty());
        assert_eq!(app.notes.len(), 1);
        assert_eq!(
            status(&app),
            Some("ENG-42's terminal is still opening: send the notes once it shows")
        );
    }

    /// Ctrl+S with an exited pane copies the notes, as with no pane.
    #[test]
    fn ctrl_s_with_an_exited_pane_copies_the_notes() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Screen(pasting(true)), Instant::now());
        app.pane_event(PaneEvent::Exited, Instant::now());
        guard_passed(&mut app);
        noted(&mut app);
        press(&mut app, ctrl('s'));
        assert!(sent(&app).is_empty());
        assert!(
            app.outbox
                .clipboard
                .as_deref()
                .is_some_and(|t| t.contains("look"))
        );
        assert!(app.notes.is_empty());
    }

    /// A prompt handed back goes to the clipboard, with or without a pane,
    /// even with no notes on their way, and the status says so.
    #[test]
    fn notes_the_engine_hands_back_go_to_the_clipboard() {
        let mut with_pane = app();
        opened(&mut with_pane);
        with_pane.pane_event(PaneEvent::PromptNotPasted("x".into()), Instant::now());
        assert_eq!(with_pane.outbox.clipboard.as_deref(), Some("x"));
        assert_eq!(
            status(&with_pane),
            Some("The agent could not take the notes whole, so they are on the clipboard instead")
        );
        let mut no_pane = app();
        no_pane.pane_event(PaneEvent::PromptNotPasted("y".into()), Instant::now());
        assert_eq!(no_pane.outbox.clipboard.as_deref(), Some("y"));
        assert_eq!(
            status(&no_pane),
            Some("The agent could not take the notes whole, so they are on the clipboard instead")
        );
    }

    /// With the pane focused, Ctrl+S is the agent's, and the notes stay.
    #[test]
    fn ctrl_s_with_the_pane_focused_goes_to_the_agent() {
        let mut app = app();
        opened(&mut app);
        app.pane_event(PaneEvent::Screen(pasting(true)), Instant::now());
        noted(&mut app);
        assert_eq!(keys(&app), Side::Pane);
        press(&mut app, ctrl('s'));
        assert_eq!(sent(&app), [PaneCommand::Key(key_of(ctrl('s')))]);
        assert_eq!(app.notes.len(), 1);
    }

    /// While the pane covers the board, the wheel scrolls no list or detail.
    #[test]
    fn the_wheel_does_nothing_while_the_pane_covers_the_board() {
        let mut app = app();
        opened(&mut app);
        covering(&mut app);
        app.frame.pane_area = Rect::new(26, 0, 174, 39);
        app.wheel(30, 4, 1);
        app.wheel(30, 39, 1);
        app.wheel(5, 20, 1);
        assert_eq!(app.selected_index(), 0);
    }
}
