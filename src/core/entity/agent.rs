//! Coding agents beside linear-tui, as herdr's plugin reports them, and
//! what linear-tui hands to one. Talking to herdr is `crate::infra::herdr`'s job.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{Embedded, IssueId};

/// Where an agent was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentSource {
    /// herdr's plugin.
    #[default]
    Herdr,
    /// The user's own `agents` command.
    Command,
    /// A host process of linear-tui's own.
    Host,
}

/// An agent, and the issue it works on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AgentLink {
    pub pane: String,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub workspace_label: Option<String>,
    /// What herdr detected: `claude`, `codex`, …
    pub agent: String,
    pub status: AgentStatus,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// `ENG-42`, read by the plugin from the checkout's branch name.
    #[serde(default)]
    pub issue: Option<String>,
    /// Where the agent was found.
    #[serde(default)]
    pub source: AgentSource,
}

/// An agent in a host process of linear-tui's own.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hosted {
    /// `ENG-42`, upper case.
    pub identifier: String,
    /// The organisation's id.
    pub organization: Option<String>,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub status: AgentStatus,
    pub title: String,
    /// Whether this linear-tui can show it: same protocol and emulator.
    pub showable: bool,
    /// Why linear-tui's launcher stopped before the agent started, for a
    /// host whose launch failed; `None` for any other.
    pub launch_failed: Option<LaunchFailure>,
}

/// A step of an embedded hand-off's launcher that failed before the agent
/// started, as the launcher recorded it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaunchFailure {
    /// The step, as the launcher words it: `running setup`.
    pub step: String,
    /// Why it failed.
    pub reason: String,
}

impl Hosted {
    /// The agent's own words: those after `--` when the host runs
    /// linear-tui's launcher (`<program> agent launch <file> -- …`), else the
    /// whole command.
    pub fn agent_words(&self) -> &[String] {
        match self.command.as_slice() {
            [_, agent, launch, _, dashes, words @ ..]
                if agent == "agent"
                    && launch == "launch"
                    && dashes == "--"
                    && !words.is_empty() =>
            {
                words
            }
            whole => whole,
        }
    }

    /// The agent as the rest of linear-tui sees any agent: its pane is its
    /// identifier, and it is named by the program it runs (the agent, not
    /// the launcher that became it).
    pub fn link(&self) -> AgentLink {
        let agent = self
            .agent_words()
            .first()
            .and_then(|program| std::path::Path::new(program).file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        AgentLink {
            pane: self.identifier.clone(),
            workspace: None,
            workspace_label: None,
            agent,
            status: match self.launch_failed {
                Some(_) => AgentStatus::Failed,
                None => self.status,
            },
            cwd: Some(self.cwd.clone()),
            issue: Some(self.identifier.clone()),
            source: AgentSource::Host,
        }
    }
}

/// What starting a hosted agent takes.
#[derive(Debug, Clone, PartialEq)]
pub struct HostStart {
    pub identifier: String,
    pub cwd: PathBuf,
    pub command: Vec<String>,
    pub organization: Option<String>,
}

/// herdr's agent states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    Working,
    Blocked,
    Idle,
    Done,
    /// linear-tui's launcher stopped before the agent started (the
    /// worktree, `setup`, or the agent itself failed).
    Failed,
    #[serde(other)]
    Unknown,
}

impl AgentStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Blocked => "waiting for you",
            Self::Idle => "idle",
            Self::Done => "done",
            Self::Failed => "launch failed",
            Self::Unknown => "unknown",
        }
    }

    /// Which of several agents on one issue to show: the one that needs you,
    /// then one whose launch failed, then the one at work.
    pub fn rank(self) -> u8 {
        match self {
            Self::Blocked => 0,
            Self::Failed => 1,
            Self::Working => 2,
            Self::Done => 3,
            Self::Idle => 4,
            Self::Unknown => 5,
        }
    }
}

/// What the user's `show` command is told: the agent to bring beside
/// linear-tui, or to send back.
#[derive(Debug, Clone, PartialEq)]
pub struct Show {
    pub command: String,
    pub identifier: String,
    pub pane: String,
}

/// What linear-tui asks the plugin to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Handoff {
    /// Send the user's notes to the agent working next to linear-tui.
    Prompt {
        /// The whole prompt, ready to send as it is.
        text: String,
        /// Its parts, for a prompt template: the notes as a Markdown list,
        /// where the user is, and how to read more.
        notes: String,
        view: String,
        hint: String,
    },
    /// Bring an agent's pane to the front.
    Focus { pane: String },
}

impl Handoff {
    pub fn done(&self) -> &'static str {
        match self {
            Self::Prompt { .. } => "Notes handed to herdr for your agent",
            Self::Focus { .. } => "Switched to the agent",
        }
    }
}

/// How a hand-off starts its agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Starter {
    /// The user's `handoff` command, shell text run as before
    /// (`terminal = "command"`).
    Command(String),
    /// linear-tui's own terminal: a hosted agent running linear-tui's
    /// launcher, which makes the worktree and becomes the agent.
    Embedded(Box<Embedded>),
}

/// What starting a coding agent on an issue takes: how it starts, and what
/// it is told about the issue.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    /// How the agent starts.
    pub starter: Starter,
    pub issue_id: IssueId,
    /// `ENG-42`.
    pub identifier: String,
    pub title: String,
    /// The issue's page on linear.app, or empty when Linear gave none.
    pub url: String,
    /// The branch name Linear suggests, or empty when it gave none.
    pub branch: String,
    /// The agent's first message.
    pub prompt: String,
    /// How many of the user's notes went into the prompt.
    pub notes: usize,
    /// The agent the settings chose, when they chose one.
    pub agent: Option<AgentStart>,
}

/// The agent a hand-off starts, when the settings choose one.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentStart {
    /// The agent as the user knows it: its name in the table, such as
    /// `Claude Code`, or a custom agent's first word.
    pub name: String,
    /// The program and the words before the prompt, such as `goose run -s
    /// -t`. Never empty.
    pub command: Vec<String>,
    /// The variable that names the agent's profile folder, and the folder.
    pub profile: Option<(&'static str, ProfileFolder)>,
}

/// The folder an agent keeps its account in, as the settings give it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileFolder {
    /// The folder as the agent is given it, the home directory expanded.
    pub path: PathBuf,
    /// The folder as the user reads it, the home directory written as `~/`,
    /// such as `~/.claude-acme` (the rest in the platform's separators).
    pub shown: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of several agents on one issue, the one waiting for the user shows
    /// first, then the one at work; an unknown status shows last.
    #[test]
    fn an_agent_waiting_for_you_shows_before_one_at_work() {
        let order = [
            AgentStatus::Blocked,
            AgentStatus::Failed,
            AgentStatus::Working,
            AgentStatus::Done,
            AgentStatus::Idle,
            AgentStatus::Unknown,
        ];
        assert!(order.windows(2).all(|w| w[0].rank() < w[1].rank()));
    }

    /// Each status reads as a person would say it: a blocked agent is
    /// waiting for you.
    #[test]
    fn each_status_reads_as_a_person_would_say_it() {
        let labels = [
            AgentStatus::Working,
            AgentStatus::Blocked,
            AgentStatus::Idle,
            AgentStatus::Done,
            AgentStatus::Failed,
            AgentStatus::Unknown,
        ]
        .map(AgentStatus::label);
        assert_eq!(
            labels,
            [
                "working",
                "waiting for you",
                "idle",
                "done",
                "launch failed",
                "unknown"
            ]
        );
    }

    /// A host running `command`, on ENG-1.
    fn host_running(command: &[&str]) -> Hosted {
        Hosted {
            identifier: "ENG-1".into(),
            organization: None,
            command: command.iter().map(|w| w.to_string()).collect(),
            cwd: PathBuf::from("/r"),
            status: AgentStatus::Working,
            title: String::new(),
            showable: true,
            launch_failed: None,
        }
    }

    /// A host whose launcher failed is marked as a failed launch, not as an
    /// agent that finished.
    #[test]
    fn a_host_whose_launch_failed_is_marked_so() {
        let mut host = host_running(&[
            "/x/linear-tui",
            "agent",
            "launch",
            "/s/f.json",
            "--",
            "claude",
        ]);
        host.status = AgentStatus::Done;
        assert_eq!(host.link().status, AgentStatus::Done);
        host.launch_failed = Some(LaunchFailure {
            step: "running setup".into(),
            reason: "setup ended with exit status 1".into(),
        });
        assert_eq!(host.link().status, AgentStatus::Failed);
    }

    /// A host running linear-tui's launcher is named after the agent the
    /// launcher becomes, by the words after `--`.
    #[test]
    fn a_launchers_host_is_named_after_its_agent() {
        let host = host_running(&[
            "/x/linear-tui",
            "agent",
            "launch",
            "/s/f.json",
            "--",
            "claude",
            "--x",
        ]);
        assert_eq!(host.agent_words(), ["claude", "--x"]);
        assert_eq!(host.link().agent, "claude");
    }

    /// Any other host is named by the program it runs, its words all its
    /// own.
    #[test]
    fn any_other_host_is_named_by_its_program() {
        let host = host_running(&["/usr/bin/claude", "--verbose"]);
        assert_eq!(host.agent_words(), ["/usr/bin/claude", "--verbose"]);
        assert_eq!(host.link().agent, "claude");
        let bare = host_running(&["/x/linear-tui", "agent", "launch", "/s/f.json", "--"]);
        assert_eq!(bare.agent_words().len(), 5);
    }

    /// A hand-off says what it did once herdr took it.
    #[test]
    fn a_handoff_says_what_it_did() {
        let prompt = Handoff::Prompt {
            text: String::new(),
            notes: String::new(),
            view: String::new(),
            hint: String::new(),
        };
        assert_eq!(prompt.done(), "Notes handed to herdr for your agent");
        let focus = Handoff::Focus { pane: "p".into() };
        assert_eq!(focus.done(), "Switched to the agent");
    }
}
