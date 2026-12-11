//! Turning a [`Request`] into the API calls it stands for.
//!
//! This runs on the tokio runtime, off the UI thread; the main loop spawns one
//! task per request and sends the resulting [`Message`] back over a channel.

use std::path::Path;

use anyhow::{Result, bail};

use crate::core::entity::Page;
use crate::core::entity::PluginRequest;
use crate::core::entity::Starter;
use crate::core::message::Message;
use crate::core::usecase::{
    Request, agent, cycle, favorite, issue, notes, project, settings, team, user, view,
};
use crate::infra::linear::client::LinearClient;

/// Run one request against the API, or against `config` (the path of
/// config.toml) for a settings read or write, and turn the outcome into a
/// [`Message`].
///
/// A failure comes back as [`Message::Failed`] carrying the request, so the app
/// can undo exactly what that request stood for. A settings read or write
/// that fails answers [`Message::SettingsRefused`] instead, so the reason
/// shows where the settings are.
pub async fn execute_request(
    client: &LinearClient,
    req: Request,
    per_page: u32,
    config: &Path,
) -> Message {
    match run_request(client, &req, per_page, config).await {
        Ok(msg) => msg,
        Err(e) => Message::Failed {
            request: Box::new(req),
            error: e.to_string(),
        },
    }
}

async fn run_request(
    client: &LinearClient,
    req: &Request,
    per_page: u32,
    config: &Path,
) -> Result<Message> {
    let append = req.cursor().is_some();
    match req {
        Request::Issue(req) => issue(client, req, per_page, append).await,
        Request::Project(req) => project(client, req, append).await,
        Request::Cycle(cycle::Request::TeamCycles { team_id, after }) => {
            let (cycles, info) = client.cycles(team_id, after.as_deref()).await?;
            Ok(Message::Cycles {
                team_id: team_id.clone(),
                page: Page::new(cycles, info, append),
            })
        }
        Request::Team(team::Request::Teams) => Ok(Message::Teams(client.teams().await?)),
        Request::Team(team::Request::Labels { team_id }) => Ok(Message::Labels {
            team_id: team_id.clone(),
            labels: client.labels(team_id).await?,
        }),
        Request::Team(team::Request::Context { team_id }) => {
            // Independent queries — fetch them concurrently.
            let (states, members) = tokio::join!(
                client.workflow_states(team_id),
                client.team_members(team_id)
            );
            Ok(Message::TeamContext {
                team_id: team_id.clone(),
                states: states?,
                members: members?,
            })
        }
        Request::View(view::Request::Views) => {
            Ok(Message::CustomViews(client.custom_views().await?))
        }
        Request::Favorite(favorite::Request::Favorites) => {
            Ok(Message::Favorites(client.favorites().await?))
        }
        Request::Favorite(favorite::Request::OpenInBrowser(url)) => open_in_browser(url),
        Request::User(user::Request::Viewer) => {
            let viewer = client.viewer().await?;
            Ok(Message::Viewer {
                id: viewer.id,
                organization: viewer.organization,
            })
        }
        Request::Notes(notes::Request::Deliver(request)) => {
            crate::infra::herdr::deliver(request).await?;
            Ok(Message::Mutated(request.done()))
        }
        Request::Agent(agent::Request::Focus { pane }) => {
            let request = PluginRequest::Focus { pane: pane.clone() };
            crate::infra::herdr::deliver(&request).await?;
            Ok(Message::Mutated(request.done()))
        }
        Request::Agent(agent::Request::Launch(launch)) => {
            let mut launched = launch.clone();
            match &mut launched.starter {
                Starter::Command(_) => crate::infra::build::launch(launch).await?,
                Starter::Embedded(_) => crate::infra::launch::start(launch).await?,
                // The new workspace's terminal, for a dock once building started.
                Starter::Cmux(cmux) => cmux.opened = Some(crate::infra::cmux::start(launch).await?),
            }
            Ok(Message::BuildStarted(Box::new(launched)))
        }
        Request::Agent(agent::Request::Inspect(inspect)) => {
            let checkout = crate::infra::launch::inspect::inspect(inspect).await?;
            Ok(Message::Inspected(Box::new(checkout)))
        }
        Request::Agent(agent::Request::Dock(dock)) => Ok(Message::CmuxDocked(
            crate::infra::cmux::dock::dock(dock).await?,
        )),
        Request::Agent(agent::Request::Show(show)) => {
            crate::infra::build::show(show).await?;
            Ok(Message::AgentShown)
        }
        Request::Agent(agent::Request::StartHost(start)) => {
            crate::infra::agent_host::start(start).await?;
            Ok(Message::HostStarted(Box::new(start.clone())))
        }
        Request::Agent(agent::Request::StopHost { identifier }) => {
            crate::infra::agent_host::stop(identifier).await?;
            Ok(Message::HostStopped(identifier.clone()))
        }
        Request::Agent(agent::Request::OpenPane { .. } | agent::Request::ClosePane) => {
            bail!("the pane is the runtime's to open and close")
        }
        Request::Settings(request) => Ok(settings_off_thread(config, request.clone()).await),
    }
}

/// Read or write config.toml on a thread for blocking work, not on the
/// async runtime's: a write may wait up to two seconds for another
/// process's lock, and must not hold up the runtime meanwhile. Any failure,
/// a panic of that work among them, answers [`Message::SettingsRefused`].
async fn settings_off_thread(config: &Path, request: settings::Request) -> Message {
    let config = config.to_path_buf();
    let work = tokio::task::spawn_blocking(move || match request {
        settings::Request::Read => match crate::infra::settings::read(&config) {
            Ok(settings) => Message::SettingsRead(settings),
            Err(e) => Message::SettingsRefused(format!("{e:#}")),
        },
        settings::Request::Write(change) => match crate::infra::settings::write(&config, &change) {
            Ok(settings) => Message::SettingsChanged(settings),
            Err(e) => Message::SettingsRefused(format!("{e:#}")),
        },
    });
    match work.await {
        Ok(message) => message,
        Err(e) => {
            Message::SettingsRefused(format!("The settings could not be read or written: {e}"))
        }
    }
}

async fn issue(
    client: &LinearClient,
    req: &issue::Request,
    per_page: u32,
    append: bool,
) -> Result<Message> {
    use issue::Request as R;
    Ok(match req {
        R::TeamIssues {
            team_id,
            preset,
            after,
        } => {
            let (issues, info) = client
                .issues(team_id, preset.state_filter(), after.as_deref(), per_page)
                .await?;
            Message::Issues {
                team_id: team_id.clone(),
                preset: *preset,
                page: Page::new(issues, info, append),
            }
        }
        R::MyIssues { user_id, after } => {
            let (issues, info) = client
                .my_issues(user_id, after.as_deref(), per_page)
                .await?;
            Message::MyIssues(Page::new(issues, info, append))
        }
        R::ViewIssues { view_id, after } => {
            let (issues, info) = client
                .custom_view_issues(view_id, after.as_deref(), per_page)
                .await?;
            Message::ViewIssues {
                view_id: view_id.clone(),
                page: Page::new(issues, info, append),
            }
        }
        R::ProjectIssues { project_id, after } => {
            let (issues, info) = client.project_issues(project_id, after.as_deref()).await?;
            Message::ProjectIssues {
                project_id: project_id.clone(),
                page: Page::new(issues, info, append),
            }
        }
        R::CycleIssues { cycle_id, after } => {
            let (issues, info) = client.cycle_issues(cycle_id, after.as_deref()).await?;
            Message::CycleIssues {
                cycle_id: cycle_id.clone(),
                page: Page::new(issues, info, append),
            }
        }
        R::Detail { issue_id } => {
            Message::IssueDetail(Box::new(client.issue_detail(issue_id).await?))
        }
        R::Search { term, team_id } => {
            let (issues, _) = client
                .search_issues(term, team_id.as_ref(), per_page)
                .await?;
            Message::SearchResults {
                term: term.clone(),
                team_id: team_id.clone(),
                issues,
            }
        }
        R::QuickSearch { term, seq } => {
            let (issues, _) = client.search_issues(term, None, per_page).await?;
            Message::PaletteResults { seq: *seq, issues }
        }
        R::SetStatus { issue_id, state_id } => {
            client.update_issue_state(issue_id, state_id).await?;
            Message::Mutated("Status updated")
        }
        R::SetPriority { issue_id, priority } => {
            client.update_issue_priority(issue_id, *priority).await?;
            Message::Mutated("Priority updated")
        }
        R::SetAssignee {
            issue_id,
            assignee_id,
        } => {
            client
                .update_issue_assignee(issue_id, assignee_id.as_ref())
                .await?;
            Message::Mutated("Assignee updated")
        }
        R::Update { issue_id, changes } => {
            client.edit_issue(issue_id, changes).await?;
            Message::Mutated("Issue updated")
        }
        R::Comment {
            issue_id,
            body,
            parent_id,
        } => {
            let comment = client
                .create_comment(issue_id, body, parent_id.as_ref())
                .await?;
            Message::CommentPosted {
                issue_id: issue_id.clone(),
                comment: Box::new(comment),
            }
        }
        R::EditComment {
            comment_id, body, ..
        } => {
            client.update_comment(comment_id, body).await?;
            Message::Mutated("Comment edited")
        }
        R::DeleteComment { comment_id, .. } => {
            client.delete_comment(comment_id).await?;
            Message::Mutated("Comment deleted")
        }
        R::Create { team_id, draft } => {
            let issue = client.create_issue(team_id, draft).await?;
            Message::IssueCreated {
                team_id: team_id.clone(),
                issue: Box::new(issue),
            }
        }
        R::OpenInBrowser(url) => open_in_browser(url)?,
    })
}

async fn project(client: &LinearClient, req: &project::Request, append: bool) -> Result<Message> {
    use project::Request as R;
    Ok(match req {
        R::TeamProjects { team_id, after } => {
            let (projects, info) = client.projects(team_id, after.as_deref()).await?;
            Message::Projects {
                team_id: team_id.clone(),
                page: Page::new(projects, info, append),
            }
        }
        R::ViewProjects { view_id, after } => {
            let (projects, info) = client
                .custom_view_projects(view_id, after.as_deref())
                .await?;
            Message::ViewProjects {
                view_id: view_id.clone(),
                page: Page::new(projects, info, append),
            }
        }
        R::OpenInBrowser(url) => open_in_browser(url)?,
        R::Find { name } => Message::ProjectsFound {
            name: name.clone(),
            projects: client.find_projects(name).await?,
        },
        R::Detail { project_id } => {
            Message::ProjectDetail(Box::new(client.project_detail(project_id).await?))
        }
        R::Statuses => Message::ProjectStatuses(client.project_statuses().await?),
        R::Create { draft } => {
            Message::ProjectCreated(Box::new(client.create_project(draft).await?))
        }
        R::Update {
            project_id,
            changes,
        } => {
            client.update_project(project_id, changes).await?;
            Message::Mutated("Project updated")
        }
        R::Delete { project_id } => {
            client.delete_project(project_id).await?;
            Message::Mutated("Project deleted")
        }
        R::CreateMilestone { project_id, draft } => Message::MilestoneCreated {
            project_id: project_id.clone(),
            milestone: Box::new(client.create_milestone(project_id, draft).await?),
        },
        R::UpdateMilestone {
            milestone_id,
            changes,
        } => {
            client.update_milestone(milestone_id, changes).await?;
            Message::Mutated("Milestone updated")
        }
        R::DeleteMilestone { milestone_id } => {
            client.delete_milestone(milestone_id).await?;
            Message::Mutated("Milestone deleted")
        }
    })
}

/// Hand a URL to the desktop's default browser.
fn open_in_browser(url: &str) -> Result<Message> {
    open::that_detached(url)?;
    Ok(Message::Mutated("Opened in browser"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::core::entity::{Key, TeamId, Value};
    use crate::infra::linear::client::StaticCredentials;

    fn client(server: &MockServer) -> LinearClient {
        LinearClient::with_endpoint(server.uri(), Arc::new(StaticCredentials("key".into())))
    }

    #[tokio::test]
    async fn a_page_names_the_team_it_was_fetched_for() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "data": { "team": {
                "cycles": { "nodes": [], "pageInfo": { "hasNextPage": false } }
            } } })),
            )
            .mount(&server)
            .await;

        let request = Request::Cycle(cycle::Request::TeamCycles {
            team_id: TeamId::new("t1"),
            after: Some("c1".into()),
        });
        match execute_request(
            &client(&server),
            request,
            50,
            Path::new("/nonexistent/config.toml"),
        )
        .await
        {
            Message::Cycles { team_id, page } => {
                assert_eq!(team_id, "t1");
                assert!(page.append, "a page after a cursor extends the list");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_failure_carries_the_request_back() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let request = Request::Team(team::Request::Teams);
        match execute_request(
            &client(&server),
            request.clone(),
            50,
            Path::new("/nonexistent/config.toml"),
        )
        .await
        {
            Message::Failed {
                request: failed,
                error,
            } => {
                assert_eq!(*failed, request);
                assert!(error.contains("500"), "{error}");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// A config file path inside a fresh temporary directory, holding `text`.
    fn config_file(name: &str, text: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("lineup-dispatch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        path
    }

    /// A client that must not be called: a settings write is not Linear's.
    fn no_client() -> LinearClient {
        LinearClient::with_header("unused".into())
    }

    #[tokio::test]
    async fn a_settings_write_answers_with_the_new_settings() {
        let path = config_file("write", "[ui]\ntheme = \"ocean\"\n");
        let before = crate::infra::settings::read(&path).unwrap();
        let change = settings::Change {
            key: Key::parse("ui.theme").unwrap(),
            value: Some(Value::Text("light".into())),
            revision: before.revision,
        };
        let request = Request::Settings(settings::Request::Write(change));
        match execute_request(&no_client(), request, 50, &path).await {
            Message::SettingsChanged(after) => {
                assert_eq!(
                    after.values[&Key::parse("ui.theme").unwrap()],
                    Value::Text("light".into())
                );
                assert_eq!(after, crate::infra::settings::read(&path).unwrap());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// A settings write waiting for config.toml's lock does not hold up the
    /// runtime's other work: it waits off the async threads. The runtime
    /// here has one thread, so a write waiting on it would stop the timer.
    #[tokio::test(flavor = "current_thread")]
    async fn a_settings_write_waiting_for_the_lock_leaves_the_runtime_free() {
        let path = config_file("off-thread", "[ui]\ntheme = \"ocean\"\n");
        let before = crate::infra::settings::read(&path).unwrap();
        let (held, is_held) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = {
            let path = path.clone();
            std::thread::spawn(move || {
                crate::config::while_writing(&path, || {
                    held.send(()).unwrap();
                    let _ = released.recv();
                    Ok(())
                })
                .unwrap();
            })
        };
        is_held.recv().unwrap();
        let change = settings::Change {
            key: Key::parse("ui.theme").unwrap(),
            value: Some(Value::Text("light".into())),
            revision: before.revision,
        };
        let request = Request::Settings(settings::Request::Write(change));
        let write = tokio::spawn({
            let path = path.clone();
            async move { execute_request(&no_client(), request, 50, &path).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!write.is_finished(), "the write did not wait for the lock");
        release.send(()).unwrap();
        holder.join().unwrap();
        assert!(matches!(write.await.unwrap(), Message::SettingsChanged(_)));
    }

    #[tokio::test]
    async fn a_settings_write_that_fails_answers_with_the_reason() {
        let path = config_file("refused", "[ui]\ntheme = \"ocean\"\n");
        let stale = settings::Change {
            key: Key::parse("ui.theme").unwrap(),
            value: Some(Value::Text("light".into())),
            revision: 1,
        };
        let request = Request::Settings(settings::Request::Write(stale));
        match execute_request(&no_client(), request, 50, &path).await {
            Message::SettingsRefused(reason) => {
                assert_eq!(reason, "config.toml changed on disk: reopen Settings");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[ui]\ntheme = \"ocean\"\n"
        );
    }

    #[tokio::test]
    async fn a_settings_read_answers_with_the_file_as_it_is_now() {
        let path = config_file("read", "[ui]\ntheme = \"ocean\"\n");
        std::fs::write(&path, "[ui]\ntheme = \"light\"\n").unwrap();
        let request = Request::Settings(settings::Request::Read);
        match execute_request(&no_client(), request, 50, &path).await {
            Message::SettingsRead(now) => {
                assert_eq!(now, crate::infra::settings::read(&path).unwrap());
                assert_eq!(
                    now.values[&Key::parse("ui.theme").unwrap()],
                    Value::Text("light".into())
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_settings_read_that_fails_answers_with_the_reason() {
        let path = config_file("unreadable", "[ui]\nsidebar = \"yes\"\n");
        let request = Request::Settings(settings::Request::Read);
        match execute_request(&no_client(), request, 50, &path).await {
            Message::SettingsRefused(reason) => {
                assert_eq!(reason, "ui.sidebar in config.toml must be true or false");
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
