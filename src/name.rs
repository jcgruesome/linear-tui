//! The names lineup goes by while it runs, in one place: the folders it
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
pub const APPLICATION: &str = "lineup";

/// The command a person types to run lineup, as a literal, so
/// `concat!` can build usage lines and messages from it.
macro_rules! command {
    () => {
        "lineup"
    };
}
pub(crate) use command;

/// The command a person types to run lineup, for the messages that tell
/// them to run one (`format!("… {COMMAND} auth login …")`).
pub const COMMAND: &str = command!();

/// The title lineup shows: on its notifications, and on the page the
/// browser shows after signing in.
macro_rules! title {
    () => {
        "Lineup"
    };
}
pub(crate) use title;

/// The title lineup shows, as a value.
pub const TITLE: &str = title!();

/// The id of lineup's herdr plugin, which its actions are named under.
macro_rules! herdr_plugin {
    () => {
        "jcgruesome.lineup"
    };
}
pub(crate) use herdr_plugin;

/// The prefix of every environment variable lineup sets or reads, as a
/// literal, so `concat!` can build names and messages from it.
macro_rules! env_prefix {
    () => {
        "LINEUP_"
    };
}
pub(crate) use env_prefix;

/// The environment variables lineup sets or reads, each built from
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
    /// The repository lineup runs in.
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

/// The names the app went by as linear-tui, before Lineup. Lineup never
/// reads its folders silently: `lineup migrate` copies them, and the start
/// check refuses until that is done. Its variables are handed out beside
/// Lineup's for one minor release ([`twinned`]), and one set alone in place
/// of Lineup's is refused.
pub mod old {
    /// The application name its folders were made under.
    pub const APPLICATION: &str = "linear-tui";
    /// The command it was run as.
    pub const COMMAND: &str = "linear-tui";
    /// The prefix of its variables.
    pub const ENV_PREFIX: &str = "LINEAR_TUI_";
}

/// The name `var`, one of Lineup's variables, had under linear-tui
/// (`LINEUP_ISSUE` → `LINEAR_TUI_ISSUE`); `None` for any other variable.
pub fn twin(var: &str) -> Option<String> {
    var.strip_prefix(env_prefix!())
        .map(|rest| format!("{}{rest}", old::ENV_PREFIX))
}

/// `vars` with each of Lineup's variables followed by its linear-tui twin,
/// set to the same value, so recipes written for linear-tui keep working
/// for one minor release. Other variables pass through alone. Every
/// variable the app hands out goes through here, so the two names can
/// never differ.
pub fn twinned<K, V>(vars: impl IntoIterator<Item = (K, V)>) -> Vec<(String, V)>
where
    K: AsRef<str>,
    V: Clone,
{
    let mut out = Vec::new();
    for (key, value) in vars {
        let key = key.as_ref();
        let twin = twin(key);
        out.push((key.to_string(), value.clone()));
        if let Some(twin) = twin {
            out.push((twin, value));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name, as it is today. A rename changes these on purpose.
    #[test]
    fn the_names_are_those_of_today() {
        assert_eq!(QUALIFIER, "");
        assert_eq!(ORGANIZATION, "");
        assert_eq!(APPLICATION, "lineup");
        assert_eq!(COMMAND, "lineup");
        assert_eq!(command!(), "lineup");
        assert_eq!(TITLE, "Lineup");
        assert_eq!(title!(), "Lineup");
        assert_eq!(herdr_plugin!(), "jcgruesome.lineup");
        assert_eq!(env_prefix!(), "LINEUP_");
        assert_eq!(env::ISSUE, "LINEUP_ISSUE");
        assert_eq!(env::TITLE, "LINEUP_TITLE");
        assert_eq!(env::URL, "LINEUP_URL");
        assert_eq!(env::BRANCH, "LINEUP_BRANCH");
        assert_eq!(env::SLUG, "LINEUP_SLUG");
        assert_eq!(env::PROMPT_FILE, "LINEUP_PROMPT_FILE");
        assert_eq!(env::WORKSPACE, "LINEUP_WORKSPACE");
        assert_eq!(env::AGENT, "LINEUP_AGENT");
        assert_eq!(env::AGENT_COMMAND, "LINEUP_AGENT_COMMAND");
        assert_eq!(env::AGENT_PROFILE_VAR, "LINEUP_AGENT_PROFILE_VAR");
        assert_eq!(env::AGENT_COMMANDS, "LINEUP_AGENT_COMMANDS");
        assert_eq!(env::PANE, "LINEUP_PANE");
        assert_eq!(env::STATE_DIR, "LINEUP_STATE_DIR");
        assert_eq!(old::APPLICATION, "linear-tui");
        assert_eq!(old::COMMAND, "linear-tui");
        assert_eq!(old::ENV_PREFIX, "LINEAR_TUI_");
    }

    /// Every variable Lineup hands out is handed out under linear-tui's
    /// name too, with the same value, right after its own.
    #[test]
    fn every_variable_has_its_linear_tui_twin() {
        let all = [
            env::ISSUE,
            env::TITLE,
            env::URL,
            env::BRANCH,
            env::SLUG,
            env::PROMPT_FILE,
            env::WORKSPACE,
            env::AGENT,
            env::AGENT_COMMAND,
            env::AGENT_PROFILE_VAR,
            env::AGENT_COMMANDS,
            env::PANE,
            env::STATE_DIR,
        ];
        for var in all {
            let rest = var.strip_prefix("LINEUP_").unwrap();
            assert_eq!(
                twinned([(var, "v")]),
                [(var.to_string(), "v"), (format!("LINEAR_TUI_{rest}"), "v")]
            );
        }
    }

    /// A variable that is not Lineup's, such as an agent's profile
    /// variable, is handed out alone.
    #[test]
    fn another_variable_has_no_twin() {
        assert_eq!(twin("CLAUDE_CONFIG_DIR"), None);
        assert_eq!(
            twinned([("CLAUDE_CONFIG_DIR", "/p")]),
            [("CLAUDE_CONFIG_DIR".to_string(), "/p")]
        );
    }
}
