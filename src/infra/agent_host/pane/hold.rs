//! The limit on a synchronized-output hold.

use std::time::{Duration, Instant};

/// Synchronized output (mode 2026): the agent asks for its frame to be held
/// back until it is drawn whole. The terminal never ends a hold itself and
/// has no clock, so the engine keeps the limit, without touching the
/// mirror's modes (it stays the host's twin).
///
/// The clock starts at the first batch held back and nothing pushes it back.
/// An agent that ends one hold and begins the next inside one batch (the
/// engine takes up to 64 frames in a batch) is held at the end of every
/// batch; were the clock
/// started again each time, the pane would show nothing for as long as the
/// agent kept printing. While the agent stays held, a picture is forced
/// every `limit` ([`HOLD_LIMIT`]), not on every batch. A snapshot carries the mode, so
/// an attach in the middle of a hold starts the clock then.
#[derive(Debug)]
pub(super) struct Hold {
    limit: Duration,
    since: Option<Instant>,
}

impl Hold {
    pub(super) fn new(limit: Duration) -> Self {
        Self { limit, since: None }
    }

    /// After a batch, or when the deadline comes: `held` says the terminal is held now
    /// (`term.mode(Mode::SYNC_OUTPUT)`). Whether to publish now.
    pub(super) fn after_batch(&mut self, held: bool, now: Instant) -> bool {
        if !held {
            self.since = None;
            return true;
        }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) < self.limit {
            return false;
        }
        self.since = Some(now); // shown anyway: the next forced picture is `limit` away
        true
    }

    /// When a frame held back must be shown anyway.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.since.map(|since| since + self.limit)
    }
}
