//! The background host that runs an agent in a terminal of its own.
//!
//! The host itself exists only in a build with the `agent-terminal` feature;
//! a build without it says how to get one.

/// What every agent command says in a build without the feature.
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

#[cfg(all(test, unix, feature = "agent-terminal"))]
mod scratch;

/// The emulator version pinned in `Cargo.toml`.
#[cfg(all(unix, feature = "agent-terminal"))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the host reports it from a later task")
)]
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
