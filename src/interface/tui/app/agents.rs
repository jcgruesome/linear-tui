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

    /// `g w`: bring the pane of the agent working on the focused issue to
    /// the front.
    pub fn jump_to_agent(&mut self) {
        let Some(identifier) = self.focused_issue().map(|i| i.identifier.clone()) else {
            return;
        };
        let outcome = usecase::agent::jump(&self.agents, &identifier, self.herdr);
        self.run(outcome);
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
            Some("No herdr agent is working on ENG-42")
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
            Some("ENG-42 handed off")
        );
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
}
