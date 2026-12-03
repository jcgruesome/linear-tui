//! The systems outside linear-tui that it calls on.
//!
//! - [`linear`]: Linear's GraphQL API, and signing in to it.
//! - [`herdr`]: the herdr plugin, for the actions that exist only inside it.
//! - [`disk`]: what linear-tui keeps in files: the view snapshots.
//! - [`settings`]: the settings in `config.toml`, read and written one key at a time.
//! - [`editor`]: the user's `$EDITOR`, for writing a description.
//! - [`handoff`]: the user's hand-off command, which starts a coding agent.
//! - [`dispatch`]: carrying out a use case's `Request` through them.
//!
//! It depends on `crate::core`, never on `crate::interface`.

pub mod agents;
pub mod disk;
pub mod dispatch;
pub mod editor;
pub mod handoff;
pub mod herdr;
pub mod linear;
pub mod settings;
pub mod terminal;
