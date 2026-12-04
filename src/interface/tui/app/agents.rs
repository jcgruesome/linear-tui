//! herdr agents and the issues they work on, as the plugin reports them.
//! The rules are `usecase::agent`; this resolves which issue is meant.

use super::*;
use crate::core::entity::AgentLink;

impl App {
    /// Take the plugin's latest list of agents.
    pub fn set_agents(&mut self, agents: Vec<AgentLink>) {
        self.agents = agents;
    }

    /// The agent shown on `identifier`'s row and detail.
    pub fn agent_for(&self, identifier: &str) -> Option<&AgentLink> {
        usecase::agent::agent_for(&self.agents, identifier)
    }

    /// Whether `g w` can reach an agent here: inside herdr, or wherever a
    /// show command is configured.
    pub fn reaches_agents(&self) -> bool {
        self.herdr || self.show.is_some()
    }

    /// `g w`: reach the agent working on the focused issue. herdr brings its
    /// pane to the front; elsewhere the show command brings it beside
    /// linear-tui, or sends it back.
    pub fn jump_to_agent(&mut self) {
        let Some(identifier) = self.focused_issue().map(|i| i.identifier.clone()) else {
            return;
        };
        let outcome =
            usecase::agent::jump(&self.agents, &identifier, self.herdr, self.show.as_deref());
        self.run(outcome);
    }

    /// `g h`: hand the focused issue off to a coding agent, with the
    /// configured command. One at a time: a second waits for the first.
    pub fn hand_off(&mut self) {
        let Some(issue) = self.focused_issue() else {
            return;
        };
        let (id, identifier) = (issue.id.clone(), issue.identifier.clone());
        let team_id = self.issue_team_id(issue).cloned();
        if let Some(under_way) = &self.handing_off {
            let under_way = self
                .store
                .issue(under_way)
                .map_or(identifier, |issue| issue.identifier.clone());
            self.set_status(format!("A hand-off of {under_way} is under way"));
            return;
        }
        let outcome = usecase::agent::hand_off(
            &self.store,
            &self.agents,
            &self.notes,
            &id,
            self.handoff.as_deref(),
            &usecase::agent::Chosen {
                harness: self.harness.as_deref(),
                command: self.harness_command.as_deref(),
                profile: self.harness_profile.as_deref(),
            },
        );
        let launch = match outcome {
            Ok(launch) => launch,
            Err(refusal) => return self.set_status(refusal.to_string()),
        };
        // The team's states are wanted when the command answers. Asked for
        // first, so they usually arrive before it does.
        if let Some(team_id) = team_id {
            self.ensure_team_context(team_id);
        }
        self.request(launch);
        self.handing_off = Some(id);
        self.set_status(format!("Handing {identifier} off…"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new(&Config::default());
        app.store.teams =
            vec![serde_json::from_str(r#"{"id":"t","name":"Engineering","key":"ENG"}"#).unwrap()];
        app.store.issues[IssueSource::Team].items = vec![
            serde_json::from_str(r#"{"id":"i1","identifier":"ENG-42","title":"t","priority":0}"#)
                .unwrap(),
        ];
        app.outbox.requests.clear();
        app
    }

    #[test]
    fn g_w_jumps_to_the_agent_on_the_issue_under_the_cursor() {
        let mut app = app();
        app.herdr = true;
        app.jump_to_agent();
        assert!(app.outbox.requests.is_empty());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("No agent is working on ENG-42")
        );

        app.set_agents(
            serde_json::from_str::<Vec<AgentLink>>(
                r#"[{"pane":"w1:p1","agent":"claude","status":"working","issue":"ENG-42"}]"#,
            )
            .unwrap(),
        );
        app.jump_to_agent();
        assert_eq!(
            app.outbox.requests.front(),
            Some(&Request::Agent(
                crate::core::usecase::agent::Request::Focus {
                    pane: "w1:p1".into()
                }
            ))
        );
    }

    /// Outside herdr, `g w` runs the show command for the issue's agent, and
    /// without one says which setting to add.
    #[test]
    fn g_w_outside_herdr_runs_the_show_command() {
        let mut app = app();
        app.herdr = false;
        app.set_agents(
            serde_json::from_str::<Vec<AgentLink>>(
                r#"[{"pane":"surface:7","agent":"claude","status":"working","issue":"ENG-42"}]"#,
            )
            .unwrap(),
        );
        app.jump_to_agent();
        assert!(app.outbox.requests.is_empty());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("Reaching an agent needs herdr, or `show` under `[agent]` in config.toml")
        );

        app.show = Some("dock".into());
        app.jump_to_agent();
        assert_eq!(
            app.outbox.requests.front(),
            Some(&Request::Agent(crate::core::usecase::agent::Request::Show(
                crate::core::entity::Show {
                    command: "dock".into(),
                    identifier: "ENG-42".into(),
                    pane: "surface:7".into(),
                }
            )))
        );
    }

    /// The host starting or stopping an agent is told in the status line.
    #[test]
    fn a_hosted_agent_starting_and_stopping_is_told() {
        let mut app = app();
        app.handle_message(Message::HostStarted(Box::new(
            crate::core::entity::HostStart {
                identifier: "ENG-42".into(),
                cwd: "/work".into(),
                command: vec!["claude".into()],
                organization: None,
            },
        )));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42: agent started")
        );
        app.handle_message(Message::HostStopped("ENG-42".into()));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42: agent stopped")
        );
    }

    /// Once the show command has run, the list of agents is read again.
    #[test]
    fn a_shown_agent_asks_for_the_agents_again() {
        let mut app = app();
        app.handle_message(crate::core::message::Message::AgentShown);
        assert!(app.outbox.agents_changed);
        assert_eq!(app.view.status_message.as_deref(), Some("Moved the agent"));
    }

    /// A launch for ENG-42 (`i1`) that took no notes along.
    fn launch() -> crate::core::entity::Launch {
        crate::core::entity::Launch {
            command: "run".into(),
            issue_id: "i1".into(),
            identifier: "ENG-42".into(),
            title: "t".into(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
            agent: None,
        }
    }

    #[test]
    fn a_hand_off_that_started_assigns_the_issue_and_says_so() {
        let mut app = app();
        app.store.viewer_id = Some("me".into());
        app.handle_message(Message::HandedOff(Box::new(launch())));
        assert_eq!(
            app.outbox.requests.front(),
            Some(&Request::Issue(
                crate::core::usecase::issue::Request::SetAssignee {
                    issue_id: "i1".into(),
                    assignee_id: Some("me".into())
                }
            ))
        );
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42: handed off (assigned to me)")
        );
    }

    /// An app holding ENG-42 (`i1`) unassigned in Todo, in team `t`, whose
    /// states are loaded only when `states` says so; the user is known.
    fn app_with_todo_issue(states: bool) -> App {
        let mut app = app();
        app.store.viewer_id = Some("me".into());
        app.store.issues[IssueSource::Team].items = vec![
            serde_json::from_str(
                r#"{"id":"i1","identifier":"ENG-42","title":"t","priority":0,
                    "team":{"id":"t"},
                    "state":{"id":"todo","name":"Todo","type":"unstarted","position":1}}"#,
            )
            .unwrap(),
        ];
        if states {
            app.store.team_contexts.insert(
                "t".into(),
                crate::core::store::TeamContext {
                    states: serde_json::from_str(
                        r#"[{"id":"todo","name":"Todo","type":"unstarted","position":1},
                            {"id":"doing","name":"In Progress","type":"started","position":2}]"#,
                    )
                    .unwrap(),
                    members: serde_json::from_str(r#"[{"id":"me","name":"Me"}]"#).unwrap(),
                },
            );
        }
        app
    }

    #[test]
    fn a_hand_off_says_what_it_did_in_the_words_the_cli_uses() {
        let mut app = app_with_todo_issue(true);
        app.handle_message(Message::HandedOff(Box::new(launch())));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42: handed off (assigned to me, Todo → In Progress)")
        );
    }

    #[test]
    fn a_hand_off_before_the_teams_states_arrived_says_how_to_finish() {
        let mut app = app_with_todo_issue(false);
        app.handle_message(Message::HandedOff(Box::new(launch())));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some(
                "ENG-42: handed off (assigned to me, still Todo, as its team's states were not \
                 loaded yet); press s to set its state"
            )
        );
    }

    #[test]
    fn g_h_asks_for_the_teams_states_before_running_the_command() {
        let mut app = app_with_todo_issue(false);
        app.handoff = Some("run".into());
        press(&mut app, "gh");
        let kinds: Vec<&str> = app
            .outbox
            .requests
            .iter()
            .map(|r| match r {
                Request::Team(crate::core::usecase::team::Request::Context { .. }) => "states",
                Request::Agent(crate::core::usecase::agent::Request::Launch(_)) => "launch",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["states", "launch"]);
    }

    #[test]
    fn a_hand_off_of_an_issue_no_longer_on_screen_says_it_was_not_picked_up() {
        let mut app = app();
        app.store.viewer_id = Some("me".into());
        app.store.issues[IssueSource::Team].items.clear();
        app.handle_message(Message::HandedOff(Box::new(launch())));
        assert!(app.outbox.requests.is_empty());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some(
                "ENG-42 handed off, but it is no longer on screen, so it was not assigned or \
                 started"
            )
        );
    }

    #[test]
    fn a_hand_off_that_failed_says_linear_was_not_changed() {
        let mut app = app();
        app.handle_message(Message::Failed {
            request: Box::new(crate::core::usecase::agent::Request::Launch(launch()).into()),
            error: "no pane".into(),
        });
        assert!(app.outbox.requests.is_empty());
        assert_eq!(
            app.view.error_popup.as_deref(),
            Some("Could not hand off ENG-42: no pane\n\nLinear was not changed.")
        );
    }

    fn press(app: &mut App, keys: &str) {
        use crate::interface::tui::keys::handle_key;
        use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
        for c in keys.chars() {
            handle_key(
                app,
                KeyEvent {
                    code: KeyCode::Char(c),
                    modifiers: KeyModifiers::NONE,
                    kind: KeyEventKind::Press,
                    state: KeyEventState::NONE,
                },
            );
        }
    }

    /// An app that can hand ENG-42 off: a command, and Linear's answer about
    /// who the user is.
    fn app_with_command() -> App {
        let mut app = app();
        app.handoff = Some("run".into());
        app.store.viewer_id = Some("me".into());
        app
    }

    fn launches(app: &App) -> usize {
        app.outbox
            .requests
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    Request::Agent(crate::core::usecase::agent::Request::Launch(_))
                )
            })
            .count()
    }

    #[test]
    fn g_h_hands_the_focused_issue_off() {
        let mut app = app_with_command();
        press(&mut app, "gh");
        assert_eq!(launches(&app), 1);
        assert!(app.outbox.requests.iter().any(|r| matches!(
            r,
            Request::Agent(crate::core::usecase::agent::Request::Launch(l))
                if l.identifier == "ENG-42"
        )));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("Handing ENG-42 off…")
        );
    }

    #[test]
    fn g_h_works_in_the_issue_detail_too() {
        let mut app = app_with_command();
        app.store.current_issue = app.store.issues[IssueSource::Team].items.first().cloned();
        app.nav.screen = Screen::IssueDetail;
        press(&mut app, "gh");
        assert_eq!(launches(&app), 1);
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("Handing ENG-42 off…")
        );
    }

    #[test]
    fn g_h_without_a_command_says_how_to_set_one() {
        let mut app = app_with_command();
        app.handoff = None;
        press(&mut app, "gh");
        assert_eq!(launches(&app), 0);
        assert!(app.handing_off.is_none());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some(
                crate::core::usecase::Refusal::NoHandoffCommand
                    .to_string()
                    .as_str()
            )
        );
    }

    #[test]
    fn a_second_g_h_waits_for_the_first() {
        let mut app = app_with_command();
        press(&mut app, "gh");
        press(&mut app, "gh");
        assert_eq!(launches(&app), 1);
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("A hand-off of ENG-42 is under way")
        );
    }

    #[test]
    fn a_finished_hand_off_can_be_followed_by_another() {
        let mut app = app_with_command();
        press(&mut app, "gh");
        assert!(app.handing_off.is_some());
        app.handle_message(Message::HandedOff(Box::new(launch())));
        assert!(app.handing_off.is_none());

        app.outbox.requests.clear();
        press(&mut app, "gh");
        assert!(app.handing_off.is_some());
        app.handle_message(Message::Failed {
            request: Box::new(crate::core::usecase::agent::Request::Launch(launch()).into()),
            error: "no pane".into(),
        });
        assert!(app.handing_off.is_none());
    }

    #[test]
    fn hand_off_is_offered_outside_herdr() {
        use crate::interface::tui::keys::{Ctx, commands};
        let mut app = app_with_command();
        app.herdr = false;
        assert!(
            commands(Ctx::IssueList, false)
                .iter()
                .any(|b| b.command.is_some_and(|c| c.title == "Hand off to agent"))
        );
        press(&mut app, "gh");
        assert_eq!(launches(&app), 1);
    }
}
