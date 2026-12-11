//! What the user can do, independent of how they asked — one module per
//! aggregate, each holding every use case on it: finding, reading, and
//! changing alike.
//!
//! | Module | Aggregate | Use cases |
//! | --- | --- | --- |
//! | [`issue`] | an issue, with its comments | list, page, narrow, search, read, change, edit, comment, reply, edit and delete a comment, create, copy, open |
//! | [`project`] | a project, with its milestones | list a team's or a view's, find by name, read, create, change, delete, add, change, and delete milestones, open |
//! | [`cycle`] | a cycle | list a team's |
//! | [`team`] | a team, its states, members, and labels | pick at startup, switch, know its states, members, and labels |
//! | [`view`] | a saved view | list, pick those a Views page shows |
//! | [`favorite`] | a favorite | list, where one leads |
//! | [`user`] | the signed-in user | know who that is |
//! | [`notes`] | notes for an agent | write, compose, send, discard |
//! | [`agent`] | a coding agent beside lineup | which one works on an issue, jump to it, hand an issue off to a new one, start, stop and list the ones lineup hosts |
//! | [`instance`] | a running lineup and the view it records | which to reopen, which an agent reads |
//! | [`workspace`] | a signed-in Linear workspace | offer, switch, come back to |
//! | [`settings`] | lineup's own settings | list, change, migrate from linear-tui |
//!
//! A use case takes the [`Store`](crate::core::store::Store) and explicit
//! arguments — which issue, which value — applies the optimistic change, and
//! returns the [`Request`] that makes it real. It never looks at a cursor or
//! a popup: resolving "the issue under the cursor" is the caller's job, so a
//! key, a click, the command palette, and a headless subcommand all end up
//! here. It never performs I/O either: `crate::infra::dispatch` carries the
//! request out.
//!
//! This layer is the specification. Each use case is a function whose doc
//! comment says, in plain words, what the user can do and the rules it
//! follows; its tests state those rules one by one. How to write them is in
//! `docs/development.md` ("The use case layer").

use crate::core::store::{ListOf, Opening, PageAsk};
use crate::name::COMMAND;
use crate::name::old::COMMAND as OLD;

pub mod agent;
pub mod cycle;
pub mod favorite;
pub mod instance;
pub mod issue;
pub mod notes;
pub mod project;
pub mod settings;
pub mod team;
pub mod user;
pub mod view;
pub mod workspace;

/// What a use case asks of the world outside lineup, by the aggregate it
/// is about. The use cases' output port: `dispatch` carries each out.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Issue(issue::Request),
    Project(project::Request),
    Cycle(cycle::Request),
    Team(team::Request),
    View(view::Request),
    Favorite(favorite::Request),
    User(user::Request),
    Notes(notes::Request),
    Agent(agent::Request),
    Settings(settings::Request),
}

macro_rules! from_aggregate {
    ($($variant:ident($module:ident)),* $(,)?) => {$(
        impl From<$module::Request> for Request {
            fn from(request: $module::Request) -> Self {
                Self::$variant(request)
            }
        }
    )*};
}

from_aggregate!(
    Issue(issue),
    Project(project),
    Cycle(cycle),
    Team(team),
    View(view),
    Favorite(favorite),
    User(user),
    Notes(notes),
    Agent(agent),
    Settings(settings),
);

impl Request {
    /// The request for a page the store asks for, from the aggregate the
    /// list is of.
    pub fn page(ask: PageAsk) -> Self {
        let PageAsk { of, after } = ask;
        match of {
            ListOf::TeamIssues { team_id, preset } => issue::Request::TeamIssues {
                team_id,
                preset,
                after,
            }
            .into(),
            ListOf::MyIssues(user_id) => issue::Request::MyIssues { user_id, after }.into(),
            ListOf::ViewIssues(view_id) => issue::Request::ViewIssues { view_id, after }.into(),
            ListOf::ProjectIssues(project_id) => {
                issue::Request::ProjectIssues { project_id, after }.into()
            }
            ListOf::CycleIssues(cycle_id) => issue::Request::CycleIssues { cycle_id, after }.into(),
            ListOf::TeamProjects(team_id) => {
                project::Request::TeamProjects { team_id, after }.into()
            }
            ListOf::ViewProjects(view_id) => {
                project::Request::ViewProjects { view_id, after }.into()
            }
            ListOf::TeamCycles(team_id) => cycle::Request::TeamCycles { team_id, after }.into(),
        }
    }

    /// The page cursor this request continues from, if it asks for a next
    /// page.
    pub fn cursor(&self) -> Option<&str> {
        match self {
            Self::Issue(request) => request.cursor(),
            Self::Project(request) => request.cursor(),
            Self::Cycle(request) => request.cursor(),
            _ => None,
        }
    }
}

/// What opening a list takes.
#[derive(Debug, Clone, PartialEq)]
pub enum Open {
    /// It already holds a first page of what was asked for: nothing to fetch.
    Cached,
    /// It holds the same thing in another slice; its rows stay on screen
    /// until the new first page lands.
    Fetch(Request),
    /// It held something else, and its rows are gone: the cursor belongs at
    /// the top.
    Replace(Request),
}

impl Open {
    /// The request to send, if any.
    pub fn request(self) -> Option<Request> {
        match self {
            Self::Cached => None,
            Self::Fetch(request) | Self::Replace(request) => Some(request),
        }
    }

    /// Whether the list's old rows are gone.
    pub fn replaced(&self) -> bool {
        matches!(self, Self::Replace(_))
    }
}

impl From<Opening> for Open {
    fn from(opening: Opening) -> Self {
        match opening {
            Opening::Cached => Self::Cached,
            Opening::Fetch(ask) => Self::Fetch(Request::page(ask)),
            Opening::Replace(ask) => Self::Replace(Request::page(ask)),
        }
    }
}

/// Why a use case declined to run. The text is shown to the user as is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// "Myself" is not known until Linear answers the startup query.
    #[error("Current user is not loaded yet")]
    ViewerNotLoaded,
    /// An issue needs a title.
    #[error("A title is required")]
    TitleRequired,
    /// A project or milestone needs a name.
    #[error("A name is required")]
    NameRequired,
    /// A project belongs to at least one team.
    #[error("A project needs at least one team")]
    TeamRequired,
    /// A target date before the start date.
    #[error("The target date {target} is before the start date {start}")]
    EndsBeforeItStarts { start: String, target: String },
    /// An edit that changes nothing.
    #[error("Nothing to change")]
    NothingToChange,
    /// An issue cannot be filed under itself.
    #[error("An issue cannot be its own parent")]
    OwnParent,
    /// A label named both to add and to remove.
    #[error("Label {0} is both added and removed")]
    LabelAddedAndRemoved(String),
    /// A comment needs a body.
    #[error("The comment is empty")]
    EmptyComment,
    /// The comment named is not in the issue's thread.
    #[error("No comment {0} on this issue")]
    NoSuchComment(String),
    /// Linear lets only a comment's author change it.
    #[error("Only {0}, who wrote it, can edit or delete this comment")]
    NotYourComment(String),
    /// The issue has no value for what was to be copied, or there is no issue.
    #[error("No {0} to copy")]
    NothingToCopy(&'static str),
    /// Nothing here has a page on linear.app.
    #[error("Nothing to open here")]
    NothingToOpen,
    /// Nothing can reach an agent: herdr is not running and no `show`
    /// command is configured.
    #[error(
        "Reaching an agent needs one started with `{COMMAND} agent start`, herdr, `show` under `[agent]` in config.toml, or terminal = \"cmux\""
    )]
    NoShowCommand,
    /// A dock in cmux, but lineup's own terminal is not one of cmux's.
    #[error("Lineup is not running in a cmux terminal")]
    NotInCmux,
    /// The agent to dock is in no cmux terminal any more.
    #[error("The agent's terminal is gone: {0}")]
    AgentGone(String),
    /// With `terminal = "cmux"`, the issue's agent came from the `agents`
    /// command, which Lineup does not dock, and no `show` command is set.
    #[error(
        "The agent on {0} was listed by your `agents` command, which Lineup does not dock in cmux: set `show` under `[agent]` to reach it"
    )]
    NotACmuxAgent(String),
    /// cmux gave lineup's window no ref, so no move can name it.
    #[error("cmux did not say which window Lineup is in, so nothing is moved")]
    NoWindowRef,
    /// The agent's terminal is in another cmux window than lineup's.
    #[error(
        "The agent's terminal {0} is in another cmux window: move it to Lineup's window to dock it"
    )]
    OtherWindow(String),
    /// The terminal to dock is lineup's own.
    #[error("`{0}` is Lineup's own terminal: it is not docked")]
    OwnTerminal(String),
    /// What names the agent's terminal is not a cmux surface.
    #[error("`{0}` is not a cmux surface")]
    NotASurface(String),
    /// A hosted agent was started by another version of lineup, which
    /// this one cannot show.
    #[error(
        "{0}'s agent runs on, but was started by another version of Lineup: stop it and start it again to show it here"
    )]
    NotShowable(String),
    /// This copy of Lineup has no embedded terminal to show a hosted agent in.
    #[error(
        "this copy of Lineup has no embedded terminal, which needs Linux or macOS: install a Lineup release binary for Linux or macOS, or build with `--features agent-terminal`"
    )]
    NoEmbeddedTerminal,
    /// Only a person at the keyboard shows an agent's terminal or reaches
    /// into one; the control channel asked.
    #[error(
        "A person does this at the keyboard: the control channel does not show or reach an agent's terminal"
    )]
    KeyboardOnly,
    /// A person is typing in an agent's pane, so the control channel acts on
    /// nothing on screen.
    #[error(
        "A person is using an agent's terminal in Lineup: the control channel changes nothing on screen until they give the board the keys"
    )]
    PersonAtThePane,
    /// No hand-off command is configured.
    #[error("No hand-off command is set: add `handoff` under `[agent]` in config.toml")]
    NoHandoffCommand,
    /// The coding agent is `custom`, and no command says how to start it.
    #[error(
        "The coding agent is set to custom: set harness_command (under [agent], or for the repository) to the command that starts it"
    )]
    NoHarnessCommand,
    /// A profile folder is set, but no coding agent says whose it is.
    #[error("A profile folder is set: set agent.harness to say which coding agent it is for")]
    ProfileNeedsHarness,
    /// The coding agent chosen has no variable that names a profile folder.
    #[error(
        "{0} has no profile folder that Lineup knows of: unset harness_profile, or start it from a wrapper script"
    )]
    NoProfileFor(String),
    /// A hand-off in lineup's own terminal, with no coding agent set.
    #[error(
        "No coding agent is set: choose one under Agents in Settings (g s), or `{COMMAND} config set agent.harness <agent>`"
    )]
    NoHarness,
    /// A git worktree is to be made, and Linear gave the issue no branch.
    #[error(
        "Linear gave no branch name for {0}, and a git worktree needs one: set agent.worktree to command or none"
    )]
    NoBranchName(String),
    /// Linear's branch name for the issue is not one git can make.
    #[error(
        "Linear's branch name for {identifier}, {branch:?}, is not one git can make: set agent.worktree to command or none"
    )]
    BadBranchName { identifier: String, branch: String },
    /// The first message of an embedded hand-off is too long to pass to the
    /// agent as an argument.
    #[error(
        "The notes for {0} are too long for Lineup's own terminal (the agent's first message would be over 96 KiB): shorten them, or hand off with terminal = \"command\""
    )]
    PromptTooLong(String),
    /// The worktree is to be made by a command, and none is set.
    #[error("agent.worktree is command, but agent.worktree_command is not set")]
    NoWorktreeCommand,
    /// The repository a hand-off chose is not a git repository; `team` is
    /// the team key when no list of the team's chose it.
    #[error("{path} is not a git repository{}", repositories_hint(team.as_deref()))]
    NotARepository { path: String, team: Option<String> },
    /// The repository a hand-off chose is a folder inside another git
    /// repository, not one of its own.
    #[error("{path} is inside the git repository {outer}, not a git repository of its own")]
    NotOwnRepository { path: String, outer: String },
    /// The repository a hand-off chose is a bare repository.
    #[error(
        "{0} is a bare repository: set the team's repositories to a clone or one of its worktrees"
    )]
    BareRepository(String),
    /// git will not work in the repository, as someone else owns it.
    #[error(
        "git will not work in {0}, as it is owned by someone else (dubious ownership): see `git help config` for safe.directory"
    )]
    UntrustedRepository(String),
    /// The agent's program is a relative path, which would be found from
    /// lineup's folder but run from the worktree.
    #[error(
        "{0} is a relative path, but the agent starts in its worktree: give harness_command a full path, or a program name on PATH"
    )]
    RelativeProgram(String),
    /// The agent's program cannot be found.
    #[error("{0} is not on PATH")]
    NotOnPath(String),
    /// The cmux program (`agent.cmux`) names no program lineup can run.
    #[error("{}", cmux_not_found(.0))]
    CmuxNotFound(String),
    /// A worktree of the issue is already in the repository.
    #[error("A worktree for {identifier} already exists: {path}")]
    WorktreeExists { identifier: String, path: String },
    /// The branch a git worktree would make is already there.
    #[error("The branch {branch} already exists in {path}")]
    BranchExists { branch: String, path: String },
    /// The repository has no remote to make a worktree from.
    #[error("{0} has no remote to make the worktree from")]
    NoRemote(String),
    /// Several remotes, and none is `origin`.
    #[error("{0} has several remotes and none is origin: set agent.worktree to command")]
    WhichRemote(String),
    /// The remote's default branch is not known in the repository.
    #[error(
        "The default branch of {remote} is not known in {path}: run `git remote set-head {remote} --auto` there"
    )]
    NoDefaultBranch { remote: String, path: String },
    /// An agent already works on the issue to hand off.
    #[error("An agent is already working on {0}: `g w` goes to it")]
    AgentAlreadyOn(String),
    /// lineup does not hold the issue to hand off, or no longer holds the
    /// one handed off.
    #[error("That issue is not loaded")]
    IssueNotLoaded,
    /// No herdr agent works on the issue named.
    #[error("No agent is working on {0}")]
    NoAgentOn(String),
    /// The name given is not an issue identifier.
    #[error("`{0}` is not an issue identifier (expected something like ENG-123)")]
    NotAnIdentifier(String),
    /// The directory to start an agent in does not exist.
    #[error("No such directory: {0}")]
    NoSuchDirectory(String),
    /// An agent was to be started with no command.
    #[error("An agent needs a command to run")]
    NoCommand,
    /// No hosted agent works on the issue named.
    #[error("No hosted agent is working on {0}")]
    NoHostedAgentOn(String),
    /// There are no notes to send.
    #[error("No notes yet")]
    NoNotes,
    /// The agent in the pane open does not take a paste whole.
    #[error(
        "{0}'s agent does not take a paste whole, so the notes were not sent: their lines would be submitted one by one"
    )]
    NoBracketedPaste(String),
    /// The pane open is still opening, so where the notes would go is not
    /// known yet.
    #[error("{0}'s terminal is still opening: send the notes once it shows")]
    PaneOpening(String),
    /// Notes pasted into the pane's agent are still on their way.
    #[error("{0}'s agent is still taking the last notes: send these once it has")]
    NotesOnTheirWay(String),
    /// Switching workspace needs another one signed in.
    #[error("Only one workspace is signed in \u{2014} `{COMMAND} auth login` adds another")]
    OnlyOneWorkspace,
    /// A setting key that lineup has no setting for.
    #[error("No such setting: {0} (see `{COMMAND} config list`)")]
    NoSuchSetting(String),
    /// A credential, which `auth` changes, not the settings.
    #[error("{0} is not changed here: use `{COMMAND} auth`")]
    NotASetting(String),
    /// A value the setting's kind does not allow.
    #[error("{key}: {reason}")]
    BadValue { key: String, reason: String },
    /// linear-tui's settings are there and Lineup has none: copying them,
    /// or choosing not to, comes first.
    #[error(
        "Found {OLD}'s settings in {old}. Run \"{COMMAND} migrate\" to copy them to \
         {new} (nothing is moved or deleted), or \"{COMMAND} migrate --fresh\" to start \
         without them."
    )]
    MigrateFirst { old: String, new: String },
    /// A linear-tui instance still runs, which would go on writing what is
    /// being copied.
    #[error("{OLD} is still running (pid {0}); quit it first")]
    OldInstanceRunning(u32),
    /// An agent linear-tui hosts still runs, which Lineup cannot see.
    #[error("{0} has an agent hosted by {OLD}; let it finish or run \"{OLD} agent stop {0}\"")]
    OldHostRunning(String),
    /// Lineup has settings already, which a copy would overwrite.
    #[error("Lineup already has settings in {0}; nothing was copied.")]
    AlreadyMigrated(String),
    /// There is nothing of linear-tui's to copy.
    #[error("Found no {OLD} settings in {0}; nothing to copy. Lineup starts without them.")]
    NothingToMigrate(String),
}

/// Why the cmux program `program` was not found, and what to set: a name
/// was looked for on `PATH`, a path was looked at as written.
fn cmux_not_found(program: &str) -> String {
    if program.contains('/') {
        format!("{program} is not a program Lineup can run: check agent.cmux")
    } else {
        format!(
            "{program} is not on PATH: set agent.cmux to its full path, such as /Applications/cmux.app/Contents/Resources/bin/cmux"
        )
    }
}

/// How to give `team` its repositories, after a repository that is not git.
fn repositories_hint(team: Option<&str>) -> String {
    match team {
        Some(team) => format!(
            ": set the repositories for {team} with `{COMMAND} config set teams.{team}.repositories <path>`"
        ),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::entity::{Preset, TeamId};

    /// A request for a next page carries the cursor it continues from,
    /// whichever list it pages; any other request carries none.
    #[test]
    fn a_next_page_request_carries_its_cursor() {
        let lists = [
            ListOf::TeamIssues {
                team_id: TeamId::from("t"),
                preset: Preset::All,
            },
            ListOf::MyIssues("u".into()),
            ListOf::ViewIssues("v".into()),
            ListOf::ProjectIssues("p".into()),
            ListOf::CycleIssues("c".into()),
            ListOf::TeamProjects(TeamId::from("t")),
            ListOf::ViewProjects("v".into()),
            ListOf::TeamCycles(TeamId::from("t")),
        ];
        for of in lists {
            let request = Request::page(PageAsk {
                of,
                after: Some("next".into()),
            });
            assert_eq!(request.cursor(), Some("next"), "{request:?}");
        }
        for other in [
            Request::from(team::Request::Teams),
            issue::Request::Detail {
                issue_id: "i".into(),
            }
            .into(),
            project::Request::OpenInBrowser("u".into()).into(),
        ] {
            assert_eq!(other.cursor(), None, "{other:?}");
        }
    }
}
