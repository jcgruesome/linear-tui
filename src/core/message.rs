//! Linear's answers: what comes back for each [`Request`] a use case made.
//!
//! The UI queues a [`Request`] (the use cases' output port), the main loop
//! hands it to `crate::infra::dispatch` on the tokio runtime, and the
//! resulting [`Message`] comes back over an mpsc channel. The UI thread never
//! awaits a network call, so input and animation stay responsive.

use crate::core::entity::*;
use crate::core::usecase::Request;

/// Every response that fills a list names what it was fetched for — the team,
/// view, project, or cycle — so a reply that lands after the user has moved
/// on can be told apart from one for the list on screen and dropped.
#[derive(Debug)]
pub enum Message {
    Teams(Vec<Team>),
    Viewer {
        id: UserId,
        organization: Option<Organization>,
    },
    TeamContext {
        team_id: TeamId,
        states: Vec<WorkflowState>,
        members: Vec<User>,
    },
    Issues {
        team_id: TeamId,
        /// Echoed back so a page fetched for another preset can be dropped.
        preset: Preset,
        page: Page<Issue>,
    },
    MyIssues(Page<Issue>),
    PaletteResults {
        seq: u64,
        issues: Vec<Issue>,
    },
    SearchResults {
        term: String,
        team_id: Option<TeamId>,
        issues: Vec<Issue>,
    },
    CustomViews(Vec<CustomView>),
    Favorites(Vec<Favorite>),
    ViewIssues {
        /// Echoed back so a late page cannot be filed under the wrong view.
        view_id: CustomViewId,
        page: Page<Issue>,
    },
    ViewProjects {
        view_id: CustomViewId,
        page: Page<Project>,
    },
    Projects {
        team_id: TeamId,
        page: Page<Project>,
    },
    Cycles {
        team_id: TeamId,
        page: Page<Cycle>,
    },
    IssueDetail(Box<Issue>),
    ProjectIssues {
        project_id: ProjectId,
        page: Page<Issue>,
    },
    CycleIssues {
        cycle_id: CycleId,
        page: Page<Issue>,
    },
    IssueCreated {
        team_id: TeamId,
        issue: Box<Issue>,
    },
    /// The labels a team's issues can carry.
    Labels {
        team_id: TeamId,
        labels: Vec<Label>,
    },
    /// The projects with a name, in any case.
    ProjectsFound {
        name: String,
        projects: Vec<Project>,
    },
    /// One project, with its teams and milestones.
    ProjectDetail(Box<Project>),
    ProjectStatuses(Vec<ProjectStatus>),
    ProjectCreated(Box<Project>),
    MilestoneCreated {
        project_id: ProjectId,
        milestone: Box<Milestone>,
    },
    /// A comment or reply is posted; Linear gives back its id and URL.
    CommentPosted {
        issue_id: IssueId,
        comment: Box<Comment>,
    },
    /// The hand-off command ran, or the agent's host started: an agent is
    /// starting on the issue.
    HandedOff(Box<Launch>),
    /// A repository was looked at before a hand-off.
    Inspected(Box<Checkout>),
    /// The host started an agent.
    HostStarted(Box<HostStart>),
    /// The host stopped the agent on this issue.
    HostStopped(String),
    /// The show command ran: an agent was brought beside linear-tui, or
    /// sent back.
    AgentShown,
    /// A dock in cmux was carried out: what linear-tui has docked beside
    /// itself now (the agent, or nothing once it was sent back).
    CmuxDocked(Option<crate::core::entity::Docked>),
    /// A setting is written: the settings as config.toml now holds them.
    SettingsChanged(Settings),
    /// The settings as config.toml holds them now, read again on request.
    SettingsRead(Settings),
    /// The settings could not be read or a setting could not be written,
    /// and why: the file changed since it was read, or could not be read or
    /// written. Nothing was changed.
    SettingsRefused(String),
    /// A mutation succeeded; carries the status line to show.
    Mutated(&'static str),
    /// A request failed. Carries the request itself, so the failure can be
    /// undone precisely: a page cursor made retryable, an optimistic patch
    /// re-read from the server.
    Failed {
        request: Box<Request>,
        error: String,
    },
}

/// What failed, as the error popup and the headless commands phrase it.
pub fn failure(request: &Request) -> &'static str {
    use crate::core::usecase::{
        agent, cycle, favorite, issue, notes, project, settings, team, user, view,
    };
    match request {
        Request::Issue(request) => match request {
            issue::Request::TeamIssues { .. } => "Failed to load issues",
            issue::Request::MyIssues { .. } => "Failed to load my issues",
            issue::Request::ViewIssues { .. } => "Failed to load view issues",
            issue::Request::ProjectIssues { .. } => "Failed to load project issues",
            issue::Request::CycleIssues { .. } => "Failed to load cycle issues",
            issue::Request::Detail { .. } => "Failed to load detail",
            issue::Request::Search { .. } | issue::Request::QuickSearch { .. } => "Search failed",
            issue::Request::SetStatus { .. } => "Failed to update status",
            issue::Request::SetPriority { .. } => "Failed to update priority",
            issue::Request::SetAssignee { .. } => "Failed to update assignee",
            issue::Request::Update { .. } => "Failed to update issue",
            issue::Request::Comment { .. } => "Failed to post comment",
            issue::Request::EditComment { .. } => "Failed to edit comment",
            issue::Request::DeleteComment { .. } => "Failed to delete comment",
            issue::Request::Create { .. } => "Failed to create issue",
            issue::Request::OpenInBrowser(_) => "Failed to open browser",
        },
        Request::Project(request) => match request {
            project::Request::TeamProjects { .. } => "Failed to load projects",
            project::Request::ViewProjects { .. } => "Failed to load view projects",
            project::Request::OpenInBrowser(_) => "Failed to open browser",
            project::Request::Find { .. } => "Failed to find the project",
            project::Request::Detail { .. } => "Failed to load the project",
            project::Request::Statuses => "Failed to load project statuses",
            project::Request::Create { .. } => "Failed to create project",
            project::Request::Update { .. } => "Failed to update project",
            project::Request::Delete { .. } => "Failed to delete project",
            project::Request::CreateMilestone { .. } => "Failed to create milestone",
            project::Request::UpdateMilestone { .. } => "Failed to update milestone",
            project::Request::DeleteMilestone { .. } => "Failed to delete milestone",
        },
        Request::Cycle(cycle::Request::TeamCycles { .. }) => "Failed to load cycles",
        Request::Team(team::Request::Teams) => "Failed to load teams",
        Request::Team(team::Request::Context { .. }) => "Failed to load team context",
        Request::Team(team::Request::Labels { .. }) => "Failed to load labels",
        Request::View(view::Request::Views) => "Failed to load views",
        Request::Favorite(favorite::Request::Favorites) => "Failed to load favorites",
        Request::Favorite(favorite::Request::OpenInBrowser(_)) => "Failed to open browser",
        Request::User(user::Request::Viewer) => "Failed to identify current user",
        Request::Notes(notes::Request::Deliver(_))
        | Request::Agent(agent::Request::Focus { .. }) => "Failed to reach herdr",
        Request::Agent(agent::Request::Launch(_)) => "Failed to hand off",
        Request::Agent(agent::Request::Inspect(_)) => "Failed to look at the repository",
        Request::Agent(agent::Request::Show(_)) => "Failed to show the agent",
        Request::Agent(agent::Request::StartHost(_)) => "Failed to start the agent",
        Request::Agent(agent::Request::StopHost { .. }) => "Failed to stop the agent",
        Request::Agent(agent::Request::OpenPane { .. }) => "Failed to open the agent's pane",
        Request::Agent(agent::Request::ClosePane) => "Failed to close the agent's pane",
        Request::Agent(agent::Request::Dock(_)) => "Failed to dock the agent",
        Request::Settings(settings::Request::Read) => "Failed to read the settings",
        Request::Settings(settings::Request::Write(_)) => "Failed to save the setting",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::entity::{Handoff, TeamId};
    use crate::core::usecase::{agent, cycle, favorite, issue, notes, project, team, user, view};

    /// A failed load says what could not be loaded, a failed change what
    /// could not be changed, and anything handed to herdr that herdr could
    /// not be reached.
    #[test]
    fn a_failure_says_what_could_not_be_done() {
        let team = || TeamId::from("t");
        let cases: Vec<(Request, &str)> = vec![
            (
                issue::Request::TeamIssues {
                    team_id: team(),
                    preset: Default::default(),
                    after: None,
                }
                .into(),
                "Failed to load issues",
            ),
            (
                issue::Request::MyIssues {
                    user_id: "u".into(),
                    after: None,
                }
                .into(),
                "Failed to load my issues",
            ),
            (
                issue::Request::ViewIssues {
                    view_id: "v".into(),
                    after: None,
                }
                .into(),
                "Failed to load view issues",
            ),
            (
                issue::Request::ProjectIssues {
                    project_id: "p".into(),
                    after: None,
                }
                .into(),
                "Failed to load project issues",
            ),
            (
                issue::Request::CycleIssues {
                    cycle_id: "c".into(),
                    after: None,
                }
                .into(),
                "Failed to load cycle issues",
            ),
            (
                issue::Request::Detail {
                    issue_id: "i".into(),
                }
                .into(),
                "Failed to load detail",
            ),
            (
                issue::Request::Search {
                    term: "x".into(),
                    team_id: None,
                }
                .into(),
                "Search failed",
            ),
            (
                issue::Request::QuickSearch {
                    term: "x".into(),
                    seq: 1,
                }
                .into(),
                "Search failed",
            ),
            (
                issue::Request::SetStatus {
                    issue_id: "i".into(),
                    state_id: "s".into(),
                }
                .into(),
                "Failed to update status",
            ),
            (
                issue::Request::SetPriority {
                    issue_id: "i".into(),
                    priority: Default::default(),
                }
                .into(),
                "Failed to update priority",
            ),
            (
                issue::Request::SetAssignee {
                    issue_id: "i".into(),
                    assignee_id: None,
                }
                .into(),
                "Failed to update assignee",
            ),
            (
                issue::Request::Update {
                    issue_id: "i".into(),
                    changes: Default::default(),
                }
                .into(),
                "Failed to update issue",
            ),
            (
                issue::Request::Comment {
                    issue_id: "i".into(),
                    body: "b".into(),
                    parent_id: None,
                }
                .into(),
                "Failed to post comment",
            ),
            (
                issue::Request::EditComment {
                    issue_id: "i".into(),
                    comment_id: "c".into(),
                    body: "b".into(),
                }
                .into(),
                "Failed to edit comment",
            ),
            (
                issue::Request::DeleteComment {
                    issue_id: "i".into(),
                    comment_id: "c".into(),
                }
                .into(),
                "Failed to delete comment",
            ),
            (
                issue::Request::Create {
                    team_id: team(),
                    draft: Default::default(),
                }
                .into(),
                "Failed to create issue",
            ),
            (
                issue::Request::OpenInBrowser("u".into()).into(),
                "Failed to open browser",
            ),
            (
                project::Request::TeamProjects {
                    team_id: team(),
                    after: None,
                }
                .into(),
                "Failed to load projects",
            ),
            (
                project::Request::ViewProjects {
                    view_id: "v".into(),
                    after: None,
                }
                .into(),
                "Failed to load view projects",
            ),
            (
                project::Request::OpenInBrowser("u".into()).into(),
                "Failed to open browser",
            ),
            (
                project::Request::Find { name: "p".into() }.into(),
                "Failed to find the project",
            ),
            (
                project::Request::Detail {
                    project_id: "p".into(),
                }
                .into(),
                "Failed to load the project",
            ),
            (
                project::Request::Statuses.into(),
                "Failed to load project statuses",
            ),
            (
                project::Request::Create {
                    draft: Default::default(),
                }
                .into(),
                "Failed to create project",
            ),
            (
                project::Request::Update {
                    project_id: "p".into(),
                    changes: Default::default(),
                }
                .into(),
                "Failed to update project",
            ),
            (
                project::Request::Delete {
                    project_id: "p".into(),
                }
                .into(),
                "Failed to delete project",
            ),
            (
                project::Request::CreateMilestone {
                    project_id: "p".into(),
                    draft: Default::default(),
                }
                .into(),
                "Failed to create milestone",
            ),
            (
                project::Request::UpdateMilestone {
                    milestone_id: "m".into(),
                    changes: Default::default(),
                }
                .into(),
                "Failed to update milestone",
            ),
            (
                project::Request::DeleteMilestone {
                    milestone_id: "m".into(),
                }
                .into(),
                "Failed to delete milestone",
            ),
            (
                cycle::Request::TeamCycles {
                    team_id: team(),
                    after: None,
                }
                .into(),
                "Failed to load cycles",
            ),
            (team::Request::Teams.into(), "Failed to load teams"),
            (
                team::Request::Context { team_id: team() }.into(),
                "Failed to load team context",
            ),
            (
                team::Request::Labels { team_id: team() }.into(),
                "Failed to load labels",
            ),
            (view::Request::Views.into(), "Failed to load views"),
            (
                favorite::Request::Favorites.into(),
                "Failed to load favorites",
            ),
            (
                favorite::Request::OpenInBrowser("u".into()).into(),
                "Failed to open browser",
            ),
            (
                user::Request::Viewer.into(),
                "Failed to identify current user",
            ),
            (
                notes::Request::Deliver(Handoff::Focus { pane: "p".into() }).into(),
                "Failed to reach herdr",
            ),
            (
                agent::Request::Focus { pane: "p".into() }.into(),
                "Failed to reach herdr",
            ),
        ];
        for (request, wording) in cases {
            assert_eq!(failure(&request), wording, "{request:?}");
        }
    }

    /// A hand-off whose command failed says the hand-off failed, not that
    /// herdr was out of reach.
    #[test]
    fn a_failed_hand_off_says_so() {
        let launch = Launch {
            starter: crate::core::entity::Starter::Command("run".into()),
            issue_id: "i".into(),
            identifier: "ENG-42".into(),
            title: String::new(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
            agent: None,
        };
        let request: Request = agent::Request::Launch(launch).into();
        assert_eq!(failure(&request), "Failed to hand off");
    }

    /// Starting and stopping a hosted agent have words of their own.
    #[test]
    fn a_failed_host_request_says_what_failed() {
        let start = HostStart {
            identifier: "ENG-42".into(),
            cwd: "/work".into(),
            command: vec!["claude".into()],
            organization: None,
        };
        let request: Request = agent::Request::StartHost(start).into();
        assert_eq!(failure(&request), "Failed to start the agent");
        let request: Request = agent::Request::StopHost {
            identifier: "ENG-42".into(),
        }
        .into();
        assert_eq!(failure(&request), "Failed to stop the agent");
    }
}
