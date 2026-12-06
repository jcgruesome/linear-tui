//! The systems outside linear-tui that it calls on.
//!
//! - [`linear`]: Linear's GraphQL API, and signing in to it.
//! - [`agent_host`]: the background host that runs an agent in a terminal of its own.
//! - [`herdr`]: the herdr plugin, for the actions that exist only inside it.
//! - [`disk`]: what linear-tui keeps in files: the view snapshots.
//! - [`settings`]: the settings in `config.toml`, read and written one key at a time.
//! - [`editor`]: the user's `$EDITOR`, for writing a description.
//! - [`handoff`]: the user's hand-off command, which starts a coding agent.
//! - [`launch`]: linear-tui's own hand-off: looking at the repository first.
//! - [`cmux`]: cmux, for `terminal = "cmux"`: a workspace per agent.
//! - [`dispatch`]: carrying out a use case's `Request` through them.
//!
//! It depends on `crate::core`, never on `crate::interface`.

pub mod agent_host;
pub mod agents;
pub mod cmux;
pub mod disk;
pub mod dispatch;
pub mod editor;
pub mod handoff;
pub mod herdr;
pub mod launch;
pub mod linear;
pub mod settings;
pub mod terminal;
