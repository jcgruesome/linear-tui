//! linear-tui's own hand-off to a coding agent: looking at the repository
//! before anything changes ([`inspect`]), the private file a hand-off
//! hands its launcher ([`file`]), and the launcher itself, which makes the
//! worktree, runs `setup` and becomes the agent ([`launcher`]).
//!
//! Every git call here is run as a program with its arguments, never
//! through a shell. Looking at a repository never fetches; the launcher
//! fetches the remote it makes a git worktree from.

pub mod file;
pub mod inspect;
pub mod launcher;
