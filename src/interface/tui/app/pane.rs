//! A hosted agent's terminal as the app holds it: who has the keys, where the
//! pane is in its life, and the last screen the agent drew.

use crate::core::entity::{AgentStatus, PaneScreen};

/// The side of the screen that has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Board,
    Pane,
}

/// Where a pane is in its life. `Opening`: the attach has not answered yet.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the app opens and ends panes in a later change")
)]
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
    /// The size last asked of the host.
    pub size: (u16, u16),
}

impl PaneView {
    /// Whether the agent has exited or the connection to it is gone.
    #[expect(dead_code, reason = "the app ends panes in a later change")]
    pub fn has_ended(&self) -> bool {
        matches!(self.phase, PanePhase::Exited | PanePhase::Lost(_))
    }
}
