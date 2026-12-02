//! The background host that runs an agent in a terminal of its own.
//!
//! The host itself exists only in a build with the `agent-terminal` feature;
//! a build without it says how to get one: [`list`], [`start`], [`stop`] and
//! [`serve_from_args`] fail there with [`NO_TERMINAL`].

#[cfg(not(all(unix, feature = "agent-terminal")))]
use anyhow::{Result, anyhow};

#[cfg(not(all(unix, feature = "agent-terminal")))]
use crate::core::entity::{HostStart, Hosted};

/// What every agent command says in a build without the feature.
#[cfg(any(test, not(all(unix, feature = "agent-terminal"))))]
pub const NO_TERMINAL: &str = "this build has no embedded terminal (install a release binary, \
     or build with `--features agent-terminal`)";

#[cfg(all(unix, feature = "agent-terminal"))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the host and the client use it from later tasks")
)]
pub mod protocol;

#[cfg(all(unix, feature = "agent-terminal"))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the host and the client use it from later tasks")
)]
pub mod files;

#[cfg(all(unix, feature = "agent-terminal"))]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the host reports its agent's state from a later task"
    )
)]
pub mod state;

#[cfg(all(unix, feature = "agent-terminal"))]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the agent commands run the host from a later task"
    )
)]
pub mod host;

#[cfg(all(unix, feature = "agent-terminal"))]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the agent commands and the pane use it from later tasks"
    )
)]
pub mod client;

#[cfg(all(unix, feature = "agent-terminal"))]
#[expect(
    dead_code,
    reason = "the agent commands list and host from the next commit"
)]
mod spawn;

#[cfg(all(unix, feature = "agent-terminal"))]
pub use spawn::{start, stop};

#[cfg(all(unix, feature = "agent-terminal"))]
#[expect(
    unused_imports,
    reason = "the agent commands list and host from the next commit"
)]
pub use spawn::{list, serve_from_args};

/// The agents hosted by linear-tui. This build has none to list.
#[cfg(not(all(unix, feature = "agent-terminal")))]
#[expect(dead_code, reason = "the agent commands call it from the next commit")]
pub async fn list() -> Result<Vec<Hosted>> {
    Err(anyhow!(NO_TERMINAL))
}

/// Start a host for `start`. This build cannot.
#[cfg(not(all(unix, feature = "agent-terminal")))]
pub async fn start(_start: &HostStart) -> Result<()> {
    Err(anyhow!(NO_TERMINAL))
}

/// Stop the host of an issue. This build has none.
#[cfg(not(all(unix, feature = "agent-terminal")))]
pub async fn stop(_identifier: &str) -> Result<()> {
    Err(anyhow!(NO_TERMINAL))
}

/// `linear-tui agent host …`. This build cannot be a host.
#[cfg(not(all(unix, feature = "agent-terminal")))]
#[expect(dead_code, reason = "the agent commands call it from the next commit")]
pub fn serve_from_args(_args: &[String]) -> Result<()> {
    Err(anyhow!(NO_TERMINAL))
}

#[cfg(all(test, unix, feature = "agent-terminal"))]
mod scratch;

/// The emulator version pinned in `Cargo.toml`.
#[cfg(all(unix, feature = "agent-terminal"))]
pub const EMULATOR: &str = "0.9.0+ghostty-vt.1.0.1";

/// Scrollback the emulator keeps, in bytes (`Options::max_scrollback` is a
/// byte limit, not a line count).
#[cfg(all(unix, feature = "agent-terminal"))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the host sizes its terminals from a later task")
)]
pub const SCROLLBACK: usize = 10_000_000;

#[cfg(test)]
mod tests {
    use super::*;

    /// A build without the feature says how to get one with it.
    #[test]
    fn a_build_without_the_feature_says_how_to_get_one() {
        assert_eq!(
            NO_TERMINAL,
            "this build has no embedded terminal (install a release binary, \
             or build with `--features agent-terminal`)"
        );
    }

    /// Without the feature, starting says how to get a build that has it.
    #[cfg(not(all(unix, feature = "agent-terminal")))]
    #[tokio::test]
    async fn without_the_feature_a_start_says_so() {
        let request = HostStart {
            identifier: "ENG-1".into(),
            cwd: std::path::PathBuf::from("/"),
            command: vec!["true".into()],
            organization: None,
        };
        assert_eq!(start(&request).await.unwrap_err().to_string(), NO_TERMINAL);
    }

    /// The emulator links, and its version is the one pinned.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[test]
    fn the_pinned_emulator_links() {
        let term = ghostty_vt::Terminal::new(ghostty_vt::terminal::Options {
            cols: 100,
            rows: 30,
            max_scrollback: SCROLLBACK,
        })
        .unwrap();
        drop(term);
        assert_eq!(EMULATOR, "0.9.0+ghostty-vt.1.0.1");
    }
}
