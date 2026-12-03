//! What an agent is doing, read from its bells and its quiet.
//!
//! A pure tracker: it holds instants and decides, with no clock of its own.
//! Every time is passed in.

use std::time::{Duration, Instant};

use crate::core::entity::AgentStatus;

/// How long after its last output an agent still counts as working.
pub const WORKING_FOR: Duration = Duration::from_secs(3);

/// After a resize, output for this long is the agent repainting, not work.
pub const QUIET_AFTER_RESIZE: Duration = Duration::from_secs(1);

/// Tracks one agent's state from the events its host sees.
#[derive(Debug)]
pub struct StateTracker {
    last_output: Option<Instant>,
    last_resize: Option<Instant>,
    asked_for_user: bool,
    exited: bool,
}

impl StateTracker {
    /// A tracker for an agent started at `_now`: quiet, so idle.
    pub fn new(_now: Instant) -> Self {
        Self {
            last_output: None,
            last_resize: None,
            asked_for_user: false,
            exited: false,
        }
    }

    /// The agent printed. Output in the second after a resize is a repaint
    /// and does not count.
    pub fn output(&mut self, now: Instant) {
        let repainting = self
            .last_resize
            .is_some_and(|resized| now < resized + QUIET_AFTER_RESIZE);
        if !repainting {
            self.last_output = Some(now);
        }
    }

    /// The agent rang the bell or asked for a notification (OSC 9, OSC 777).
    pub fn asked_for_user(&mut self) {
        self.asked_for_user = true;
    }

    /// The user typed.
    pub fn input(&mut self) {
        self.asked_for_user = false;
    }

    /// The terminal was resized.
    pub fn resized(&mut self, now: Instant) {
        self.last_resize = Some(now);
    }

    /// The agent exited.
    pub fn exited(&mut self) {
        self.exited = true;
    }

    /// Done, then blocked, then working, then idle.
    pub fn status(&self, now: Instant) -> AgentStatus {
        if self.exited {
            AgentStatus::Done
        } else if self.asked_for_user {
            AgentStatus::Blocked
        } else if self.working_until(now).is_some() {
            AgentStatus::Working
        } else {
            AgentStatus::Idle
        }
    }

    /// When `status` next changes by time alone, if it will: the end of the
    /// working window. Blocked, idle and done change only by events.
    pub fn next_change(&self, now: Instant) -> Option<Instant> {
        match self.status(now) {
            AgentStatus::Working => self.working_until(now),
            _ => None,
        }
    }

    /// The end of the working window, when `now` is inside it.
    fn working_until(&self, now: Instant) -> Option<Instant> {
        self.last_output
            .map(|at| at + WORKING_FOR)
            .filter(|until| now < *until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn secs(t: Instant, s: f64) -> Instant {
        t + Duration::from_secs_f64(s)
    }

    /// An agent that printed in the last three seconds is working.
    #[test]
    fn output_in_the_last_three_seconds_is_working() {
        let t = Instant::now();
        let mut tracker = StateTracker::new(t);
        tracker.output(t);
        assert_eq!(tracker.status(secs(t, 2.9)), AgentStatus::Working);
        assert_eq!(tracker.status(secs(t, 3.1)), AgentStatus::Idle);
    }

    /// An agent that rang the bell is waiting for you, whatever it prints.
    #[test]
    fn a_bell_blocks_until_the_users_next_input() {
        let t = Instant::now();
        let mut tracker = StateTracker::new(t);
        tracker.asked_for_user();
        assert_eq!(tracker.status(t), AgentStatus::Blocked);
        tracker.output(secs(t, 1.0));
        assert_eq!(tracker.status(secs(t, 1.5)), AgentStatus::Blocked);
        tracker.input();
        assert_ne!(tracker.status(secs(t, 1.5)), AgentStatus::Blocked);
    }

    /// Output in the second after a resize is a repaint, not work.
    #[test]
    fn output_right_after_a_resize_does_not_count() {
        let t = Instant::now();
        let mut tracker = StateTracker::new(t);
        tracker.resized(t);
        tracker.output(secs(t, 0.5));
        assert_eq!(tracker.status(secs(t, 0.6)), AgentStatus::Idle);
        tracker.output(secs(t, 1.1));
        assert_eq!(tracker.status(secs(t, 1.2)), AgentStatus::Working);
    }

    /// An agent that exited is done, whatever came before.
    #[test]
    fn an_exited_agent_is_done() {
        let t = Instant::now();
        let mut tracker = StateTracker::new(t);
        tracker.output(t);
        tracker.asked_for_user();
        tracker.exited();
        assert_eq!(tracker.status(t), AgentStatus::Done);
    }

    /// A quiet agent is idle.
    #[test]
    fn a_quiet_agent_is_idle() {
        let t = Instant::now();
        let tracker = StateTracker::new(t);
        assert_eq!(tracker.status(t + SECOND), AgentStatus::Idle);
    }

    /// The tracker says when a working agent falls idle.
    #[test]
    fn it_says_when_working_ends() {
        let t = Instant::now();
        let mut tracker = StateTracker::new(t);
        assert_eq!(tracker.next_change(t), None);
        tracker.output(t);
        assert_eq!(tracker.next_change(secs(t, 1.0)), Some(t + WORKING_FOR));
        assert_eq!(tracker.next_change(secs(t, 3.5)), None);
        tracker.output(secs(t, 4.0));
        tracker.asked_for_user();
        assert_eq!(tracker.next_change(secs(t, 4.5)), None);
    }
}
