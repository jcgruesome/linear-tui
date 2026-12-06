//! A hosted agent's terminal as the app holds it: who has the keys, where the
//! pane is in its life, and the last screen the agent drew.

use std::time::{Duration, Instant};

use crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use super::{App, InputMode, Popup};
use crate::core::entity::{AgentStatus, PaneCommand, PaneEvent, PaneKeyCode, PaneScreen};
use crate::core::usecase::{agent, notes};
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

mod paste;
#[cfg(test)]
mod tests;
