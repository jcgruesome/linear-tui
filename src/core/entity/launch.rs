//! How a hand-off starts its coding agent: in which terminal, and in what
//! checkout of the repository.
//!
//! Pure description: the choices the settings offer, as values the core can
//! judge. Reading them from config.toml belongs to the outer layers.

// Until the hand-off use case reads these (plan task 7), only tests do.
#![allow(dead_code, reason = "read by agent::hand_off once it judges them")]

/// Where a hand-off starts its agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Terminal {
    /// linear-tui's own terminal: a hosted agent, shown in its pane.
    Embedded,
    /// The user's `handoff` command, run as before.
    Command,
}

/// The ids `agent.terminal` takes, in the order the settings offer them.
pub const TERMINALS: &[&str] = &["embedded", "command"];

/// How the checkout an agent works in is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeKind {
    /// A git worktree and branch, made from the remote's default branch.
    Git,
    /// The user's `worktree_command`, which adds one worktree.
    Command,
    /// No worktree: the agent works in the repository itself.
    None,
}

/// The ids `agent.worktree` takes, in the order the settings offer them.
pub const WORKTREES: &[&str] = &["git", "command", "none"];

impl Terminal {
    /// The terminal `id` names, if it is one of [`TERMINALS`].
    pub fn from_id(id: &str) -> Option<Terminal> {
        match id {
            "embedded" => Some(Terminal::Embedded),
            "command" => Some(Terminal::Command),
            _ => None,
        }
    }
}

impl WorktreeKind {
    /// The kind of worktree `id` names, if it is one of [`WORKTREES`].
    pub fn from_id(id: &str) -> Option<WorktreeKind> {
        match id {
            "git" => Some(WorktreeKind::Git),
            "command" => Some(WorktreeKind::Command),
            "none" => Some(WorktreeKind::None),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_read_back() {
        assert_eq!(
            TERMINALS
                .iter()
                .map(|id| Terminal::from_id(id))
                .collect::<Vec<_>>(),
            [Some(Terminal::Embedded), Some(Terminal::Command)]
        );
        assert_eq!(
            WORKTREES
                .iter()
                .map(|id| WorktreeKind::from_id(id))
                .collect::<Vec<_>>(),
            [
                Some(WorktreeKind::Git),
                Some(WorktreeKind::Command),
                Some(WorktreeKind::None)
            ]
        );
        assert_eq!(Terminal::from_id("cmux"), None);
        assert_eq!(WorktreeKind::from_id("cmux"), None);
    }
}
