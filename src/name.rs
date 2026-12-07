//! The names linear-tui goes by while it runs, in one place: the folders it
//! keeps its config and state in, the environment variables it hands out
//! and reads, the command a person types, the title it shows, and the
//! herdr plugin it calls on. A rename of the app changes this file, and
//! the test at its foot says what each name is today.
//!
//! Plain constants, and the macros that spell them as literals for
//! `concat!`, with no I/O and no other module of the crate, so every
//! layer may read them, the core included.

/// The qualifier, organisation and application given to the `directories`
/// crate for the config and state folders, and the name of any folder or
/// file named after the app.
pub const QUALIFIER: &str = "";
pub const ORGANIZATION: &str = "";
pub const APPLICATION: &str = "linear-tui";

/// The command a person types to run linear-tui, as a literal, so
/// `concat!` can build usage lines and messages from it.
macro_rules! command {
    () => {
        "linear-tui"
    };
}
pub(crate) use command;

/// The command a person types to run linear-tui, for the messages that tell
/// them to run one (`format!("… {COMMAND} auth login …")`).
pub const COMMAND: &str = command!();

/// The title linear-tui shows: on its notifications, and on the page the
/// browser shows after signing in.
macro_rules! title {
    () => {
        "linear-tui"
    };
}
pub(crate) use title;

/// The title linear-tui shows, as a value.
pub const TITLE: &str = title!();

/// The id of linear-tui's herdr plugin, which its actions are named under.
macro_rules! herdr_plugin {
    () => {
        "k1-c.linear-tui"
    };
}
pub(crate) use herdr_plugin;

/// The prefix of every environment variable linear-tui sets or reads, as a
/// literal, so `concat!` can build names and messages from it.
macro_rules! env_prefix {
    () => {
        "LINEAR_TUI_"
    };
}
pub(crate) use env_prefix;

/// The environment variables linear-tui sets or reads, each built from
/// [`env_prefix!`].
pub mod env {
    /// The issue, for a hand-off, a `show`, a launcher's `setup` and
    /// `worktree_command`, and every hosted agent.
    pub const ISSUE: &str = concat!(env_prefix!(), "ISSUE");
    /// The issue's title.
    pub const TITLE: &str = concat!(env_prefix!(), "TITLE");
    /// The issue's URL.
    pub const URL: &str = concat!(env_prefix!(), "URL");
    /// The issue's branch.
    pub const BRANCH: &str = concat!(env_prefix!(), "BRANCH");
    /// The branch as a folder name, for `setup` and `worktree_command`.
    pub const SLUG: &str = concat!(env_prefix!(), "SLUG");
    /// The file holding a hand-off's first message.
    pub const PROMPT_FILE: &str = concat!(env_prefix!(), "PROMPT_FILE");
    /// The repository linear-tui runs in.
    pub const WORKSPACE: &str = concat!(env_prefix!(), "WORKSPACE");
    /// The coding agent's program.
    pub const AGENT: &str = concat!(env_prefix!(), "AGENT");
    /// The coding agent's whole command.
    pub const AGENT_COMMAND: &str = concat!(env_prefix!(), "AGENT_COMMAND");
    /// The variable that names the coding agent's profile folder.
    pub const AGENT_PROFILE_VAR: &str = concat!(env_prefix!(), "AGENT_PROFILE_VAR");
    /// The agent commands known, for the `agents` command.
    pub const AGENT_COMMANDS: &str = concat!(env_prefix!(), "AGENT_COMMANDS");
    /// The pane of the agent to show.
    pub const PANE: &str = concat!(env_prefix!(), "PANE");
    /// The state folder, when not the default one.
    pub const STATE_DIR: &str = concat!(env_prefix!(), "STATE_DIR");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name, as it is today. A rename changes these on purpose.
    #[test]
    fn the_names_are_those_of_today() {
        assert_eq!(QUALIFIER, "");
        assert_eq!(ORGANIZATION, "");
        assert_eq!(APPLICATION, "linear-tui");
        assert_eq!(COMMAND, "linear-tui");
        assert_eq!(command!(), "linear-tui");
        assert_eq!(TITLE, "linear-tui");
        assert_eq!(title!(), "linear-tui");
        assert_eq!(herdr_plugin!(), "k1-c.linear-tui");
        assert_eq!(env_prefix!(), "LINEAR_TUI_");
        assert_eq!(env::ISSUE, "LINEAR_TUI_ISSUE");
        assert_eq!(env::TITLE, "LINEAR_TUI_TITLE");
        assert_eq!(env::URL, "LINEAR_TUI_URL");
        assert_eq!(env::BRANCH, "LINEAR_TUI_BRANCH");
        assert_eq!(env::SLUG, "LINEAR_TUI_SLUG");
        assert_eq!(env::PROMPT_FILE, "LINEAR_TUI_PROMPT_FILE");
        assert_eq!(env::WORKSPACE, "LINEAR_TUI_WORKSPACE");
        assert_eq!(env::AGENT, "LINEAR_TUI_AGENT");
        assert_eq!(env::AGENT_COMMAND, "LINEAR_TUI_AGENT_COMMAND");
        assert_eq!(env::AGENT_PROFILE_VAR, "LINEAR_TUI_AGENT_PROFILE_VAR");
        assert_eq!(env::AGENT_COMMANDS, "LINEAR_TUI_AGENT_COMMANDS");
        assert_eq!(env::PANE, "LINEAR_TUI_PANE");
        assert_eq!(env::STATE_DIR, "LINEAR_TUI_STATE_DIR");
    }
}
