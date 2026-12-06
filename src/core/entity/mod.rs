//! What linear-tui is about: Linear's issues, teams, projects, cycles, saved
//! views, and favorites, and the notes and agents it adds beside them.
//!
//! The innermost layer. It depends on nothing else in the crate, and on
//! nothing that draws, stores, or talks to the network: the Linear client
//! decodes into these types, the use cases change them, and the TUI shows
//! them. How a value looks on screen is `crate::interface::tui::look`'s business.
//!
//! The types keep their serde derives, and with them the field names
//! Linear's GraphQL API uses, so decoding needs no second set of types.

mod agent;
pub mod cmux;
mod cycle;
mod favorite;
mod harness;
pub mod ids;
mod instance;
mod issue;
mod launch;
mod note;
mod page;
mod pane;
mod preset;
mod project;
pub mod settings;
pub mod snapshot;
mod team;
pub mod timestamp;
mod view;

pub use agent::*;
// The tree's parts (`cmux::Workspace`, …) stay under `cmux::`: `Workspace`
// already names a Linear workspace here.
#[allow(
    unused_imports,
    reason = "used by the cmux hand-off, listing and dock, plan tasks 4 to 7"
)]
pub use cmux::{
    Cmux, CmuxLaunch, CmuxStep, CmuxTree, Dock, TreeTerminal, command_text, is_surface,
    issue_in_branch, same_tty,
};
pub use cycle::*;
pub use favorite::*;
pub use harness::*;
pub use ids::*;
pub use instance::*;
pub use issue::*;
pub use launch::*;
pub use note::*;
pub use page::*;
pub use pane::*;
pub use preset::*;
pub use project::*;
// `settings::Origin` is left out: `instance::Origin` already has that name here.
pub use settings::{
    DEFINITIONS, Definition, Key, Kind, Section, Settings, Value, definition, is_full_path,
    is_program, is_team_key,
};
pub use team::*;
pub use view::*;
