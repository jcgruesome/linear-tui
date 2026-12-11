//! The agent's pane as the runtime serves it: opened and closed as the app
//! asks, sent what the app queued for it, and heard from.

use std::time::Instant;

use super::Runtime;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::core::entity::PaneCommand;
use crate::core::usecase::agent;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::pane::Pane;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::protocol::Rgb;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::terminal::OuterColours;

/// The agent's pane: each method here as a build with the embedded terminal
/// has it, then as a build without it does.
impl Runtime {
    /// Open or close the agent's pane, as the app asked.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pub(super) fn carry_out_pane(&mut self, request: agent::Request) {
        match request {
            agent::Request::OpenPane { identifier } => self.open_pane(identifier),
            agent::Request::ClosePane => {
                self.close_pane();
                self.dirty = true;
            }
            other => unreachable!("{other:?} is not the pane's to carry out"),
        }
    }

    /// No pane is ever asked for: `App::panes` is false, and no watcher
    /// lists a hosted agent to ask for.
    #[cfg(not(all(unix, feature = "agent-terminal")))]
    pub(super) fn carry_out_pane(&mut self, _request: agent::Request) {
        unreachable!("`jump` refuses a pane in a copy of Lineup without the embedded terminal")
    }

    /// Begin attaching to the agent on `identifier` at the size its pane
    /// will be drawn at, in place of any pane open. Returns at once: whether
    /// the attach succeeded is told later, by the pane's events.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pub(super) fn open_pane(&mut self, identifier: String) {
        let Some((cols, rows)) = self.app.pane_attach_size() else {
            self.app
                .pane_refused("The terminal is too small to show an agent".into());
            self.dirty = true;
            return;
        };
        self.close_pane();
        let state_dir = self
            .state_dir
            .as_deref()
            .expect("a pane is asked for only for a listed host, and hosts are listed only once `watch_hosts` has set the state directory");
        let rgb = |colour: Option<(u8, u8, u8)>| colour.map(|(r, g, b)| Rgb(r, g, b));
        let OuterColours { fg, bg } = self.outer_colours;
        self.pane = Some(Pane::open(
            state_dir,
            &identifier,
            cols,
            rows,
            rgb(fg),
            rgb(bg),
        ));
        self.app.pane_opening(identifier, (cols, rows));
        if let Some(watch) = &self.hosts {
            watch.ask();
        }
        self.pane_dirty = true;
    }

    /// Close the pane open, if any, and tell the app. Its engine finishes
    /// a paste under way; the answers to its prompts come later
    /// (`serve_closing`), so none is left unanswered and none is wrong.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pub(super) fn close_pane(&mut self) {
        if let Some(mut pane) = self.pane.take() {
            pane.close();
            self.closing.push(pane);
        }
        self.app.pane_closed();
    }

    /// Give the app the answers closed panes told, and let go of each once
    /// its every prompt is answered.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pub(super) fn serve_closing(&mut self, now: Instant) {
        let mut answered_any = false;
        let app = &mut self.app;
        self.closing.retain_mut(|pane| {
            let (answers, done) = pane.closing_answers();
            for answer in answers {
                answered_any = true;
                app.pane_event(answer, now);
            }
            !done
        });
        if answered_any {
            self.dirty = true;
        }
    }

    /// Send the pane the keys and resizes the app queued for it, then give
    /// the app what the pane told. A lost pane's engine is dropped; the app
    /// keeps its last screen until `g w` closes it. With no pane open, what
    /// was queued for one is dropped, but for a prompt, which is given back.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pub(super) fn serve_pane(&mut self, now: Instant) {
        self.serve_closing(now);
        let commands = std::mem::take(&mut self.app.outbox.pane);
        let Some(pane) = &mut self.pane else {
            for command in commands {
                if let PaneCommand::Prompt(text) = command {
                    self.app
                        .pane_event(crate::core::entity::PaneEvent::PromptNotPasted(text), now);
                }
            }
            return;
        };
        for command in commands {
            pane.send(command);
        }
        let events = pane.poll();
        if events.is_empty() {
            return;
        }
        let lost = events
            .iter()
            .any(|event| matches!(event, crate::core::entity::PaneEvent::Lost(_)));
        for event in events {
            self.app.pane_event(event, now);
        }
        if lost {
            self.pane = None;
        }
        self.pane_dirty = true;
    }

    /// No pane is ever open, so nothing is queued for one.
    #[cfg(not(all(unix, feature = "agent-terminal")))]
    pub(super) fn serve_pane(&mut self, _now: Instant) {
        self.app.outbox.pane.clear();
    }
}
