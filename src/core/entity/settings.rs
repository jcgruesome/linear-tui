//! The settings lineup understands, and the values a config file sets.
//!
//! Pure description: where each setting lives in `config.toml`, what kind of
//! value it takes, its default, and the words a person sees beside it. Reading
//! and writing the file belongs to the outer layers.

use std::collections::BTreeMap;
use std::fmt;

use super::pane::DEFAULT_LEAVE_KEY;
use super::{HARNESS_CHOICES, TERMINALS, WORKTREES, plain_words};
use crate::name::command;
use crate::name::env_prefix;

/// A setting's place in config.toml: `ui.theme` is ["ui", "theme"].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub Vec<String>);

impl Key {
    /// Dotted text, a segment in double quotes when it holds a dot or a slash.
    pub fn parse(text: &str) -> Option<Key> {
        let mut segments = Vec::new();
        let mut chars = text.chars().peekable();
        loop {
            let mut segment = String::new();
            if chars.peek() == Some(&'"') {
                chars.next();
                loop {
                    match chars.next()? {
                        '"' => break,
                        c => segment.push(c),
                    }
                }
                if !matches!(chars.peek(), None | Some('.')) {
                    return None;
                }
            } else {
                while let Some(&c) = chars.peek() {
                    if c == '.' {
                        break;
                    }
                    if c == '"' {
                        return None;
                    }
                    segment.push(c);
                    chars.next();
                }
            }
            if segment.is_empty() {
                return None;
            }
            segments.push(segment);
            if chars.next().is_none() {
                return Some(Key(segments));
            }
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, segment) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            if segment.contains(['.', '/']) {
                write!(f, "\"{segment}\"")?;
            } else {
                f.write_str(segment)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Text that passes [`plain_words`]: words separated by spaces, nothing
    /// a shell would read.
    Words,
    Number {
        min: i64,
        max: i64,
    },
    Switch,
    Choice(&'static [&'static str]),
    /// A key a person presses, spelled as `PaneKey::leave_key` reads it.
    KeyPress,
    /// A list of full paths (or paths from `~/`), typed separated by commas.
    Paths,
    /// A program: a name found on `PATH`, or a full path ([`is_program`]).
    Program,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(i64),
    Switch(bool),
    List(Vec<String>),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Number(number) => write!(f, "{number}"),
            Self::Switch(true) => f.write_str("on"),
            Self::Switch(false) => f.write_str("off"),
            Self::List(items) => f.write_str(&items.join(", ")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    General,
    Appearance,
    Agents,
    Directory,
    /// Each team's own settings, one row per team: its repositories.
    Teams,
}

/// One setting lineup understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Definition {
    /// "*" stands for a directory's path, or under `teams` for a team's key.
    pub path: &'static [&'static str],
    pub kind: Kind,
    /// As typed; `None` means "not set".
    pub default: Option<&'static str>,
    pub section: Section,
    /// The row's name on screen.
    pub label: &'static str,
    /// One or two sentences for the line below the row.
    pub help: &'static str,
}

pub const DEFINITIONS: &[Definition] = &[
    Definition {
        path: &["ui", "default_team"],
        kind: Kind::Text,
        default: None,
        section: Section::General,
        label: "Default team",
        help: "The team lineup opens on, by name or key. Leave it unset to open on the first team.",
    },
    Definition {
        path: &["ui", "items_per_page"],
        kind: Kind::Number { min: 1, max: 250 },
        default: Some("50"),
        section: Section::General,
        label: "Issues per page",
        help: "How many issues a list loads at a time. Linear allows at most 250.",
    },
    Definition {
        path: &["ui", "group_by"],
        kind: Kind::Choice(&["status", "assignee", "priority", "project", "none"]),
        default: Some("status"),
        section: Section::General,
        label: "Group issues by",
        help: "How a list groups its issues when it opens. Choose none for one flat list.",
    },
    Definition {
        path: &["ui", "theme"],
        kind: Kind::Choice(&["default", "light", "ocean"]),
        default: Some("default"),
        section: Section::Appearance,
        label: "Theme",
        help: "The colors Lineup draws with. Default is for dark terminals, light for bright ones.",
    },
    Definition {
        path: &["ui", "sidebar"],
        kind: Kind::Switch,
        default: Some("on"),
        section: Section::Appearance,
        label: "Sidebar",
        help: "Show the navigation sidebar. It hides itself on a narrow terminal either way.",
    },
    Definition {
        path: &["ui", "sidebar_width"],
        kind: Kind::Number { min: 18, max: 48 },
        default: Some("26"),
        section: Section::Appearance,
        label: "Sidebar width",
        help: "How many columns the sidebar takes, from 18 to 48.",
    },
    Definition {
        path: &["agent", "control"],
        kind: Kind::Switch,
        default: Some("on"),
        section: Section::Agents,
        label: "Let agents control this app",
        help: concat!(
            "Whether a coding agent can read and drive a running Lineup with `",
            command!(),
            " tui`. Takes effect the next time Lineup starts."
        ),
    },
    Definition {
        path: &["agent", "handoff"],
        kind: Kind::Text,
        default: None,
        section: Section::Agents,
        label: "Hand-off command",
        help: "The shell command that starts a coding agent on an issue. Unset, there is no hand-off.",
    },
    Definition {
        path: &["agent", "agents"],
        kind: Kind::Text,
        default: None,
        section: Section::Agents,
        label: "List-agents command",
        help: "The shell command that prints the agents at work, as JSON. It is how Lineup knows which issues have an agent.",
    },
    Definition {
        path: &["agent", "show"],
        kind: Kind::Text,
        default: None,
        section: Section::Agents,
        label: "Show-agent command",
        help: "The shell command that brings an agent beside Lineup, or sends it back.",
    },
    Definition {
        path: &["agent", "harness"],
        kind: Kind::Choice(HARNESS_CHOICES),
        default: None,
        section: Section::Agents,
        label: "Coding agent",
        help: concat!(
            "The coding agent a hand-off starts. Unset leaves the choice to the recipe, which is Claude Code unless changed. Once set it wins over ",
            env_prefix!(),
            "AGENT. In Lineup's own terminal a hand-off needs it."
        ),
    },
    Definition {
        path: &["agent", "harness_command"],
        kind: Kind::Words,
        default: None,
        section: Section::Agents,
        label: "Custom agent command",
        help: "Used only when the agent is custom. Words separated by spaces, with no quoting. The prompt is added as its last argument. A directory can set its own.",
    },
    Definition {
        path: &["agent", "harness_profile"],
        kind: Kind::Text,
        default: None,
        section: Section::Agents,
        label: "Profile folder",
        help: "The folder the agent keeps its account in. It needs the agent to be set.",
    },
    Definition {
        path: &["agent", "terminal"],
        kind: Kind::Choice(TERMINALS),
        default: None,
        section: Section::Agents,
        label: "Where agents start",
        help: "Embedded is Lineup's own terminal; command runs the hand-off command; cmux opens a cmux workspace per agent. Unset, it is command when a hand-off command is set, else embedded.",
    },
    Definition {
        path: &["agent", "cmux"],
        kind: Kind::Program,
        default: Some("cmux"),
        section: Section::Agents,
        label: "cmux program",
        help: "The cmux program, for terminal = cmux: a name found on PATH, or a full path, such as /Applications/cmux.app/Contents/Resources/bin/cmux, for an app started outside a shell.",
    },
    Definition {
        path: &["agent", "worktree"],
        kind: Kind::Choice(WORKTREES),
        default: Some("git"),
        section: Section::Agents,
        label: "Worktree",
        help: "Git makes a worktree and a branch for the issue from the remote's default branch; command runs the worktree command; none works in the repository itself.",
    },
    Definition {
        path: &["agent", "worktree_dir"],
        kind: Kind::Text,
        default: Some("../{repo}-worktrees"),
        section: Section::Agents,
        label: "Worktree folder",
        help: "Where a git worktree is made, relative to the repository; {repo} stands for the repository's folder name.",
    },
    Definition {
        path: &["agent", "worktree_command"],
        kind: Kind::Text,
        default: None,
        section: Section::Agents,
        label: "Worktree command",
        help: concat!(
            "A shell command run in the repository when the worktree is command, told the issue in ",
            env_prefix!(),
            "ISSUE, ",
            env_prefix!(),
            "BRANCH, ",
            env_prefix!(),
            "TITLE and ",
            env_prefix!(),
            "SLUG. It must add exactly one worktree."
        ),
    },
    Definition {
        path: &["agent", "setup"],
        kind: Kind::Text,
        default: None,
        section: Section::Agents,
        label: "Setup command",
        help: "A shell command run in the new worktree before the agent starts, such as pnpm install.",
    },
    Definition {
        path: &["agent", "leave_key"],
        kind: Kind::KeyPress,
        default: Some(DEFAULT_LEAVE_KEY),
        section: Section::Agents,
        label: "Key that leaves the agent's terminal",
        help: "The key that moves the keys between an agent's terminal and Lineup, such as ctrl+\\ or f12, but not ctrl+c, which quits Lineup, nor ctrl+h, which many terminals send for Backspace, nor a key a terminal without the Kitty keyboard protocol cannot send, such as ctrl+m, ctrl+i or ctrl+[. Every other key goes to the agent while its terminal has the keys.",
    },
    Definition {
        path: &["workspaces", "*", "team"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "Team",
        help: "The team to open on in this directory, by name or key. It wins over the view Lineup remembers here.",
    },
    Definition {
        path: &["workspaces", "*", "handoff"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "Hand-off command",
        help: "The hand-off command for this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["workspaces", "*", "agents"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "List-agents command",
        help: "The command that lists the agents for this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["workspaces", "*", "show"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "Show-agent command",
        help: "The command that shows an agent for this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["workspaces", "*", "harness"],
        kind: Kind::Choice(HARNESS_CHOICES),
        default: None,
        section: Section::Directory,
        label: "Coding agent",
        help: "The coding agent a hand-off starts in this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["workspaces", "*", "harness_command"],
        kind: Kind::Words,
        default: None,
        section: Section::Directory,
        label: "Custom agent command",
        help: "Used only when the agent is custom, in place of the one under Agents: a launcher per repository, such as one per client. Words separated by spaces, with no quoting.",
    },
    Definition {
        path: &["workspaces", "*", "harness_profile"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "Profile folder",
        help: "The folder the agent keeps its account in for this directory. It needs the agent to be set.",
    },
    Definition {
        path: &["workspaces", "*", "terminal"],
        kind: Kind::Choice(TERMINALS),
        default: None,
        section: Section::Directory,
        label: "Where agents start",
        help: "Embedded is Lineup's own terminal; command runs the hand-off command; cmux opens a cmux workspace per agent. Unset, it is command when a hand-off command is set, else embedded. For this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["workspaces", "*", "worktree"],
        kind: Kind::Choice(WORKTREES),
        default: None,
        section: Section::Directory,
        label: "Worktree",
        help: "Git makes a worktree and a branch for the issue from the remote's default branch; command runs the worktree command; none works in the repository itself. For this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["workspaces", "*", "worktree_dir"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "Worktree folder",
        help: "Where a git worktree is made, relative to the repository; {repo} stands for the repository's folder name. For this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["workspaces", "*", "worktree_command"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "Worktree command",
        help: concat!(
            "A shell command run in the repository when the worktree is command, told the issue in ",
            env_prefix!(),
            "ISSUE, ",
            env_prefix!(),
            "BRANCH, ",
            env_prefix!(),
            "TITLE and ",
            env_prefix!(),
            "SLUG. It must add exactly one worktree. For this directory, used in place of the one under Agents."
        ),
    },
    Definition {
        path: &["workspaces", "*", "setup"],
        kind: Kind::Text,
        default: None,
        section: Section::Directory,
        label: "Setup command",
        help: "A shell command run in the new worktree before the agent starts, such as pnpm install. For this directory, used in place of the one under Agents.",
    },
    Definition {
        path: &["teams", "*", "repositories"],
        kind: Kind::Paths,
        default: None,
        section: Section::Teams,
        label: "Repositories",
        help: "The repositories this team's issues are worked in. The first is used, unless Lineup runs in another of them. Full paths or from ~/, separated by commas.",
    },
];

/// Whether `path` is written in full, or from the home directory (`~/`),
/// as every path a setting holds must be: a relative path would depend on
/// where lineup happens to run.
pub fn is_full_path(path: &str) -> bool {
    path.starts_with("~/") || path.starts_with('/') || std::path::Path::new(path).is_absolute()
}

/// Why `text` is not a program setting: a name with no `/` (one plain
/// word, not starting with `-`), or a full path (`/…` or `~/…`) with no
/// control character. A path with a `/` that is neither is refused, since
/// it would depend on where lineup happens to run.
pub fn is_program(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("is empty: unset it instead");
    }
    if !text.contains('/') {
        return match plain_words(text) {
            Ok(words) if words.len() == 1 => Ok(()),
            _ => Err("a program is a name found on PATH, or a full path"),
        };
    }
    if !is_full_path(text) {
        return Err("a path must be a full path or start with ~/");
    }
    if text.chars().any(char::is_control) {
        return Err("a program's path may not hold a control character");
    }
    Ok(())
}

/// Whether `key` is spelled as Linear spells a team's key: upper-case
/// letters and digits, as in `ENG`.
pub fn is_team_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// The definition of the setting `key` names, if lineup has one. A
/// directory's settings are defined for any path.
pub fn definition(key: &Key) -> Option<&'static Definition> {
    DEFINITIONS.iter().find(|definition| {
        definition.path.len() == key.0.len()
            && definition
                .path
                .iter()
                .zip(&key.0)
                .all(|(wanted, segment)| *wanted == "*" || wanted == segment)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    File,
    Default,
}

/// The settings as read from config.toml, and which reading this is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// Only what the file sets.
    pub values: BTreeMap<Key, Value>,
    /// Changes when the file does.
    pub revision: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::entity::PaneKey;

    #[test]
    fn a_key_is_its_dotted_path() {
        let key = Key::parse("ui.theme").unwrap();
        assert_eq!(key.0, ["ui", "theme"]);
        assert_eq!(key.to_string(), "ui.theme");
    }

    #[test]
    fn a_quoted_segment_may_hold_dots_and_slashes() {
        let key = Key::parse(r#"workspaces."~/dev/my.app".team"#).unwrap();
        assert_eq!(key.0, ["workspaces", "~/dev/my.app", "team"]);
        assert_eq!(key.to_string(), r#"workspaces."~/dev/my.app".team"#);
    }

    #[test]
    fn a_malformed_key_is_no_key() {
        for text in [
            "",
            ".",
            "ui.",
            r#"workspaces."open"#,
            "ui..theme",
            r#"ui."theme"x"#,
            r#"ui.th"eme"#,
            r#"workspaces."".team"#,
        ] {
            assert_eq!(Key::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_directorys_settings_are_defined_for_any_path() {
        let key = Key::parse(r#"workspaces."/r".team"#).unwrap();
        assert_eq!(definition(&key).unwrap().section, Section::Directory);
        assert!(definition(&Key::parse("auth.api_key").unwrap()).is_none());
        assert!(definition(&Key::parse("ui.theem").unwrap()).is_none());
    }

    #[test]
    fn every_default_satisfies_its_own_kind() {
        for definition in DEFINITIONS {
            let Some(default) = definition.default else {
                continue;
            };
            let name = definition.path.join(".");
            match definition.kind {
                Kind::Text | Kind::Words | Kind::Paths => {}
                Kind::Program => {
                    is_program(default).unwrap_or_else(|reason| panic!("{name}: {reason}"))
                }
                Kind::Number { min, max } => {
                    let number: i64 = default.parse().unwrap_or_else(|_| panic!("{name}"));
                    assert!((min..=max).contains(&number), "{name}");
                }
                Kind::Choice(choices) => assert!(choices.contains(&default), "{name}"),
                Kind::Switch => assert!(["on", "off"].contains(&default), "{name}"),
                Kind::KeyPress => {
                    PaneKey::leave_key(default).unwrap_or_else(|reason| panic!("{name}: {reason}"));
                }
            }
        }
    }
}
