//! The background host that runs an agent in a terminal of its own.
//!
//! The host itself exists only in a build with the `agent-terminal` feature;
//! a build without it says how to get one: [`list`], [`start`], [`stop`] and
//! [`serve_from_args`] fail there with [`NO_TERMINAL`].

#[cfg(not(all(unix, feature = "agent-terminal")))]
use anyhow::{Result, anyhow};

#[cfg(not(all(unix, feature = "agent-terminal")))]
use crate::core::entity::{HostStart, Hosted};

/// What every agent command, and an embedded hand-off, says in a copy of Lineup
/// without the feature.
pub const NO_TERMINAL: &str = "this copy of Lineup has no embedded terminal, which needs Linux or macOS: \
     install a Lineup release binary for Linux or macOS, or build with \
     `--features agent-terminal`";

#[cfg(all(unix, feature = "agent-terminal"))]
pub mod protocol;

#[cfg(all(unix, feature = "agent-terminal"))]
pub mod files;

#[cfg(all(unix, feature = "agent-terminal"))]
pub mod state;

#[cfg(all(unix, feature = "agent-terminal"))]
pub mod host;

#[cfg(all(unix, feature = "agent-terminal"))]
pub mod client;

#[cfg(all(unix, feature = "agent-terminal"))]
mod keys;

#[cfg(all(unix, feature = "agent-terminal"))]
mod mouse;

#[cfg(all(unix, feature = "agent-terminal"))]
mod spawn;

#[cfg(all(unix, feature = "agent-terminal"))]
pub mod pane;

#[cfg(all(unix, feature = "agent-terminal"))]
pub use spawn::{list, serve_from_args, start, stop};

/// Whether this copy of Lineup can show an agent's terminal in a pane.
pub const PANES: bool = cfg!(all(unix, feature = "agent-terminal"));

#[cfg(all(unix, feature = "agent-terminal"))]
mod watch;

#[cfg(all(unix, feature = "agent-terminal"))]
pub use watch::HostWatch;

/// The agents hosted by lineup. This copy of Lineup has none to list.
#[cfg(not(all(unix, feature = "agent-terminal")))]
pub async fn list() -> Result<Vec<Hosted>> {
    Err(anyhow!(NO_TERMINAL))
}

/// Start a host for `start`. This copy of Lineup cannot.
#[cfg(not(all(unix, feature = "agent-terminal")))]
pub async fn start(_start: &HostStart) -> Result<()> {
    Err(anyhow!(NO_TERMINAL))
}

/// Stop the host of an issue. This copy of Lineup has none.
#[cfg(not(all(unix, feature = "agent-terminal")))]
pub async fn stop(_identifier: &str) -> Result<()> {
    Err(anyhow!(NO_TERMINAL))
}

/// `lineup agent host …`. This copy of Lineup cannot be a host.
#[cfg(not(all(unix, feature = "agent-terminal")))]
pub fn serve_from_args(_args: &[String]) -> Result<()> {
    Err(anyhow!(NO_TERMINAL))
}

#[cfg(all(test, unix, feature = "agent-terminal"))]
mod scratch;

#[cfg(all(test, unix, feature = "agent-terminal"))]
pub(crate) mod support;

/// The emulator version pinned in `Cargo.toml`.
#[cfg(all(unix, feature = "agent-terminal"))]
pub const EMULATOR: &str = "0.9.0+ghostty-vt.1.0.1";

/// Scrollback the emulator keeps, in bytes (`Options::max_scrollback` is a
/// byte limit, not a line count).
#[cfg(all(unix, feature = "agent-terminal"))]
pub const SCROLLBACK: usize = 10_000_000;

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of Lineup without the feature says how to get one with it.
    #[test]
    fn a_build_without_the_feature_says_how_to_get_one() {
        assert_eq!(
            NO_TERMINAL,
            "this copy of Lineup has no embedded terminal, which needs Linux or macOS: \
             install a Lineup release binary for Linux or macOS, or build with \
             `--features agent-terminal`"
        );
    }

    /// Without the feature, starting says how to get a copy of Lineup that has it.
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

    /// The emulator links, and `EMULATOR` names the crate locked in
    /// `Cargo.lock` and the library linked, so a bumped pin with a stale
    /// constant fails here rather than counting two snapshot formats as one.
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
        let library = ghostty_vt::build_info::version_string().unwrap();
        assert_eq!(library, ghostty_vt::build_info::pinned_version());
        assert!(
            EMULATOR.ends_with(&format!("+ghostty-vt.{library}")),
            "EMULATOR is {EMULATOR}, the linked library {library}"
        );
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.lock")).unwrap();
        let locked = lock
            .split("[[package]]")
            .find(|package| package.contains("\nname = \"ghostty-vt\"\n"))
            .and_then(|package| {
                package
                    .lines()
                    .find_map(|line| line.strip_prefix("version = "))
            })
            .expect("Cargo.lock locks ghostty-vt");
        assert_eq!(locked, format!("\"{EMULATOR}\""));
    }
}
