//! The control channel: an agent's commands carried out on the app with the
//! keyboard's hands taken off it, answered once Linear has caught up, with
//! the frame as text and the agent's pane blanked in it.

use std::time::Instant;

use crossterm::event::Event;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use unicode_width::UnicodeWidthStr;

use super::{Runtime, SETTLE_TIMEOUT};
use crate::core::entity::PaneCommand;
use crate::core::usecase::{Refusal, Request, agent, notes};
use crate::infra::disk::snapshot::timestamp_now;
use crate::interface::control::{Command, Reply};
use crate::interface::control::{notation, screen};
use crate::interface::tui::app::{App, Hands, Redaction, Side};
use crate::interface::tui::{event, palette};

impl Runtime {
    /// Carry out the commands agents have sent. Returns whether any came.
    pub fn serve_control(&mut self) -> bool {
        let mut asked = Vec::new();
        if let Some(control) = &mut self.control {
            while let Ok(one) = control.try_recv() {
                asked.push(one);
            }
        }
        let moved = !asked.is_empty();
        for (command, answer) in asked {
            match self.carry_out(command) {
                Ok(()) => self.waiting.push((answer, Instant::now())),
                Err(reply) => {
                    let _ = answer.send(reply);
                }
            }
        }
        if moved {
            self.dirty = true;
        }
        moved
    }

    /// Do what a command asks. An error is answered at once; anything else
    /// is answered with the screen once Linear has caught up.
    ///
    /// For the length of the command the control channel has the hands, so
    /// the app refuses what only a person at the keyboard may do: reach an
    /// agent's terminal. The keyboard has them back on every way out.
    pub(super) fn carry_out(&mut self, command: Command) -> Result<(), Reply> {
        self.app.hands = Hands::Control;
        self.app.control_refused = false;
        let done = self.carry_out_as_control(command);
        self.app.hands = Hands::Keyboard;
        self.app.control_refused = false;
        done
    }

    /// [`Runtime::carry_out`], with the control channel's hands on the app.
    /// A refusal stops a batch where it came, the rest of it unpressed.
    ///
    /// While a pane has the keys a command that acts is refused before it
    /// does anything (`agent::drive`). One that goes ahead marks the control
    /// channel as having acted last, so a pane it leaves over the board waits
    /// for the person rather than take the keys after the next frame.
    ///
    /// A chord never spans the person and the control channel: the command
    /// runs with none pending, and the person's is put back however it ends.
    pub(super) fn carry_out_as_control(&mut self, command: Command) -> Result<(), Reply> {
        let acts = command != Command::Screen;
        let turn = agent::drive(
            acts,
            pane_has_the_keys(&self.app),
            self.app.view.pending_chord,
        )
        .map_err(|refusal| Reply::error(refusal.to_string()))?;
        if acts {
            self.app.control_acted_last = true;
        }
        self.app.view.pending_chord = turn.start;
        let done = self.act_as_control(command);
        self.app.view.pending_chord = turn.after;
        done
    }

    /// The command itself, once [`Runtime::carry_out_as_control`] let it
    /// through.
    pub(super) fn act_as_control(&mut self, command: Command) -> Result<(), Reply> {
        match command {
            Command::Screen => {}
            Command::Press { keys } => {
                let keys = notation::parse(&keys).map_err(|e| Reply::error(e.to_string()))?;
                for key in keys {
                    self.guarded(|app| event::handle(app, Event::Key(key)))?;
                }
            }
            Command::Type { text } => {
                for c in text.chars() {
                    self.guarded(|app| event::handle(app, Event::Key(notation::char_key(c))))?;
                }
            }
            Command::Run { title } => {
                // A title that names no single command here is turned down
                // before anything is done, the launch restore left going.
                palette::find_command(&self.app, &title).map_err(Reply::error)?;
                self.guarded(|app| {
                    app.cancel_restore();
                    palette::run_command(app, &title)
                })?
                .map_err(Reply::error)?;
            }
            Command::Open { issue } => {
                let key = crate::interface::cli::issue_key(&issue)
                    .map_err(|e| Reply::error(e.to_string()))?;
                // Opening an issue reaches no pane, so the app never refuses
                // it: the launch restore ends first, as for a person's key.
                self.app.cancel_restore();
                self.guarded(|app| app.open_issue_by_identifier(&key))?;
            }
            Command::Quit => {
                self.app.quit();
                return Err(Reply::done());
            }
        }
        Ok(())
    }

    /// One action of the control channel (a key, a character, a palette
    /// command, an opened issue), refused when the app refused it.
    ///
    /// The app's refusals are the first line: an action that would show or
    /// reach an agent's terminal asks `refuse_control` before it does
    /// anything, and a new one must too. This is the second, and fails
    /// closed: should an action that forgot to ask put a key in front of the
    /// agent, ask to open or close a pane, ask herdr to focus an agent's
    /// pane, run the `show` command, dock a cmux agent, hand the notes to
    /// herdr, or give the pane the keys, exactly that is undone here and the
    /// command is refused.
    ///
    /// A refused action leaves what the person sees as it was: a key press
    /// ends the status line and cancels a pending restore before the key is
    /// looked at, so both are noted first and put back on a refusal. A
    /// restore still on its way to its destination would move the screen to
    /// the team's issues as it ends, which cannot be put back, so the action
    /// runs with it set aside, and it ends only once the action is carried
    /// out: to the team's issues, unless the action went somewhere itself.
    pub(super) fn guarded<R>(&mut self, action: impl FnOnce(&mut App) -> R) -> Result<R, Reply> {
        let before = Reach::of(&self.app);
        let status = self.app.view.status_message.clone();
        let restore = self.app.pending_restore();
        let gives_way = self.app.restore_gives_way();
        if gives_way {
            self.app.put_back_restore(None);
        }
        let at = (self.app.nav.dest, self.app.nav.screen);
        let done = action(&mut self.app);
        let slipped = before.undo(&mut self.app);
        let refused = std::mem::take(&mut self.app.control_refused);
        if refused || slipped {
            self.app.view.status_message = status;
            self.app.put_back_restore(restore);
            return Err(Reply::error(Refusal::KeyboardOnly.to_string()));
        }
        if gives_way && (self.app.nav.dest, self.app.nav.screen) == at {
            self.app.put_back_restore(restore);
            self.app.cancel_restore();
        }
        Ok(done)
    }

    /// Whether everything asked of Linear has been answered and drawn.
    pub(super) fn settled(&self) -> bool {
        self.app.outbox.requests.is_empty()
            && self.app.outbox.inflight == 0
            && self.app.view.palette.search_due.is_none()
            && !self.dirty
    }

    /// Answer the commands waiting on Linear, once it has answered — or once
    /// they have waited long enough, with the screen still loading.
    pub fn answer_waiting(&mut self, now: Instant) {
        if self.waiting.is_empty() {
            return;
        }
        let settled = self.settled();
        let (ready, still): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|(_, since)| settled || now.duration_since(*since) >= SETTLE_TIMEOUT);
        self.waiting = still;
        if ready.is_empty() {
            return;
        }
        // The agent may read `linear-tui context` next: record the view it
        // is about to be told of, rather than after the usual rest.
        if let Some(recorder) = &mut self.recorder
            && let Some(snapshot) = self.app.snapshot(&self.origin, timestamp_now())
        {
            recorder.record(snapshot);
        }
        let report = screen::report(&self.app, self.frame.clone(), self.size, self.held.clone());
        for (answer, _) in ready {
            let _ = answer.send(Reply::screen(&report));
        }
    }
}

/// How far the app reaches into an agent's pane, or shows an agent's
/// terminal elsewhere, noted before an action of the control channel so
/// that whatever the action changed can be undone. A snapshot, not a count,
/// so an action that took one thing out and put another in is caught too.
pub(super) struct Reach {
    /// What was queued for the pane's engine.
    sent: Vec<PaneCommand>,
    /// The requests that reach an agent queued (`OpenPane`, `ClosePane`,
    /// herdr's `Focus`, the `show` command, a cmux `Dock`, the notes for
    /// herdr), each with where it stood in the queue.
    asked: Vec<(usize, Request)>,
    /// Whether the pane had the keys.
    keys: bool,
}

impl Reach {
    pub(super) fn of(app: &App) -> Self {
        Self {
            sent: app.outbox.pane.clone(),
            asked: app
                .outbox
                .requests
                .iter()
                .enumerate()
                .filter(|(_, request)| reaches_an_agent(request))
                .map(|(at, request)| (at, request.clone()))
                .collect(),
            keys: pane_has_the_keys(app),
        }
    }

    /// Undo what changed in `app` since `self` was noted: what is queued
    /// for the pane and the requests that reach an agent are put back as
    /// they were, each where it stood, and the keys given to the pane are
    /// taken back. Other requests stay as the action left them.
    /// Whether there was anything to undo.
    pub(super) fn undo(&self, app: &mut App) -> bool {
        let mut slipped = false;
        if app.outbox.pane != self.sent {
            app.outbox.pane.clone_from(&self.sent);
            slipped = true;
        }
        let asked_now = app.outbox.requests.iter().filter(|r| reaches_an_agent(r));
        if !asked_now.eq(self.asked.iter().map(|(_, request)| request)) {
            app.outbox
                .requests
                .retain(|request| !reaches_an_agent(request));
            for (at, request) in &self.asked {
                let at = (*at).min(app.outbox.requests.len());
                app.outbox.requests.insert(at, request.clone());
            }
            slipped = true;
        }
        if !self.keys && pane_has_the_keys(app) {
            if let Some(pane) = app.pane.as_mut() {
                pane.keys = Side::Board;
            }
            slipped = true;
        }
        slipped
    }
}

/// Whether `request` would show an agent's terminal, send one back, or hand
/// an agent text: open or close a pane, ask herdr to focus an agent's pane,
/// run the `show` command, dock a cmux agent beside linear-tui or send it
/// back, or hand the notes to herdr's agent.
pub(super) fn reaches_an_agent(request: &Request) -> bool {
    matches!(
        request,
        Request::Agent(
            agent::Request::OpenPane { .. }
                | agent::Request::ClosePane
                | agent::Request::Focus { .. }
                | agent::Request::Show(_)
                | agent::Request::Dock(_)
        ) | Request::Notes(notes::Request::Deliver(_))
    )
}

pub(super) fn pane_has_the_keys(app: &App) -> bool {
    app.pane
        .as_ref()
        .is_some_and(|pane| pane.keys == Side::Pane)
}

/// A frame as text, one line per row, trailing blanks trimmed. A wide
/// character is one `char`, though it fills two cells. What `hidden` covers
/// reads as it says: only a person at the keyboard reads an agent's pane.
pub(super) fn text_of(buffer: &Buffer, hidden: Option<&Redaction>) -> Vec<String> {
    let redacted;
    let buffer = match hidden {
        Some(hidden) => {
            redacted = redact(buffer, hidden);
            &redacted
        }
        None => buffer,
    };
    let area = buffer.area;
    (area.y..area.y + area.height)
        .map(|y| {
            let mut line = String::new();
            let mut x = area.x;
            while x < area.x + area.width {
                let symbol = buffer[(x, y)].symbol();
                line.push_str(symbol);
                x += symbol.width().max(1) as u16;
            }
            line.trim_end().to_string()
        })
        .collect()
}

/// `buffer` with every cell of `hidden.area` blank, its first row carrying
/// `hidden.line` cut to the area's width, but for the cells an overlay drew
/// (`hidden.shown`), which are left as drawn.
pub(super) fn redact(buffer: &Buffer, hidden: &Redaction) -> Buffer {
    let area = hidden.area.intersection(buffer.area);
    let shown = |x: u16, y: u16| {
        hidden
            .shown
            .iter()
            .any(|overlay| overlay.contains(Position::new(x, y)))
    };
    let mut line = Buffer::empty(Rect { height: 1, ..area });
    line.set_stringn(
        area.x,
        area.y,
        &hidden.line,
        usize::from(area.width),
        Style::default(),
    );
    let mut out = buffer.clone();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if shown(x, y) {
                continue;
            }
            out[(x, y)] = if y == area.y {
                line[(x, y)].clone()
            } else {
                Cell::default()
            };
        }
    }
    out
}
