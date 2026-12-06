//! linear-tui's own hand-off to a coding agent: looking at the repository
//! before anything changes ([`inspect`]).
//!
//! Every git call here is run as a program with its arguments, never
//! through a shell, and nothing here fetches.

pub mod inspect;
