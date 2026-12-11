//! herdr agents and the issues they work on, as the plugin reports them.
//! The rules are `usecase::agent`; this resolves which issue is meant.

use super::*;
use crate::core::entity::{AgentLink, AgentStatus, Cmux, Hosted, Terminal, commands};

impl App {
    /// Take the latest list of agents from herdr or the `agents` command.
    pub fn set_agents(&mut self, agents: Vec<AgentLink>) {
        self.watched = agents;
        self.compose_agents();
    }

    /// Take the latest list of the agents in cmux terminals.
    pub fn set_cmux_agents(&mut self, agents: Vec<AgentLink>) {
        self.cmux_agents = agents;
        self.compose_agents();
    }

    /// `Some` while the terminal of the directory lineup runs in is
    /// cmux: the cmux program, and the agent commands its agents are
    /// listed by (every known agent's, and a custom agent's first word).
    pub fn cmux_place(&self) -> Option<Cmux> {
        let settings = self.build_settings.as_ref()?;
        (settings.terminal == Terminal::Cmux).then(|| Cmux {
            program: settings.cmux.clone(),
            names: commands(settings.custom_commands())
                .split(' ')
                .map(String::from)
                .collect(),
        })
    }

    /// Take the watcher's latest list of hosted agents.
    pub fn set_hosted(&mut self, hosted: Vec<Hosted>) {
        self.hosted = hosted;
        self.compose_agents();
    }

    /// The open pane heard its agent's state: the host of `identifier` (in
    /// any case) takes it at once, so its row and the pane say the same
    /// thing without waiting for the watcher. The watcher's next answer
    /// replaces the whole list as ever. A host the watcher has not listed is
    /// not added: the watcher alone says which hosts exist, and whose. An
    /// answer the watcher read before the pane heard this state, landing
    /// after it, puts the older state back on the row until its next answer
    /// (at most 10 seconds): left so, since the pane does not repeat a state.
    pub(super) fn follow_pane_status(&mut self, identifier: &str, status: AgentStatus) {
        let mut changed = false;
        for host in self
            .hosted
            .iter_mut()
            .filter(|h| h.identifier.eq_ignore_ascii_case(identifier))
        {
            host.status = status;
            changed = true;
        }
        if changed {
            self.compose_agents();
        }
    }

    /// The agents of every source, as rows show them: see
    /// `usecase::agent::hosted_rows`. Done again whenever a source, or the
    /// organisation they are judged against, changes.
    pub(super) fn compose_agents(&mut self) {
        let organization = self.store.organization.as_ref().map(|o| o.id.as_str());
        let rows = usecase::agent::hosted_rows(&self.hosted, organization);
        self.agents = rows.links;
        // Before the command's, so an `agents` recipe left set beside
        // `terminal = "cmux"` does not take `g w` from the built-in dock.
        self.agents.extend(self.cmux_agents.iter().cloned());
        self.agents.extend(self.watched.iter().cloned());
        self.hosted_here = rows.hosted;
    }

    /// The host of `identifier`, among those of the organisation on screen.
    pub fn hosted_on(&self, identifier: &str) -> Option<&Hosted> {
        self.hosted_here
            .iter()
            .find(|h| h.identifier.eq_ignore_ascii_case(identifier))
    }

    /// The agent shown on `identifier`'s row and detail.
    pub fn agent_for(&self, identifier: &str) -> Option<&AgentLink> {
        usecase::agent::agent_for(&self.agents, identifier)
    }

    /// Whether `g w` can reach an agent here: inside herdr, wherever a show
    /// command is configured or the terminal is cmux, where a hosted agent
    /// works on the focused issue, or where a pane shows the focused issue.
    pub fn reaches_agents(&self) -> bool {
        self.herdr
            || self.show.is_some()
            || self.cmux_place().is_some()
            || self.focused_issue().is_some_and(|issue| {
                self.hosted_on(&issue.identifier).is_some()
                    || self
                        .pane
                        .as_ref()
                        .is_some_and(|pane| pane.identifier.eq_ignore_ascii_case(&issue.identifier))
            })
    }

    /// `g w`: reach the agent working on the focused issue. herdr brings its
    /// pane to the front; in cmux it is docked beside lineup, or sent
    /// back; elsewhere the show command does that. From the control channel
    /// it is refused before anything changes: only a person shows an agent's
    /// terminal, so it neither opens nor closes a pane, nor docks one.
    pub fn jump_to_agent(&mut self) {
        let Some(identifier) = self.focused_issue().map(|i| i.identifier.clone()) else {
            return;
        };
        let outcome = usecase::agent::jump(
            &self.agents,
            &self.hosted_here,
            self.pane.as_ref().map(|pane| pane.identifier.as_str()),
            self.panes,
            &identifier,
            self.herdr,
            self.show.as_deref(),
            self.cmux_place().as_ref(),
            self.hands == Hands::Control,
        );
        if outcome == Err(usecase::Refusal::KeyboardOnly) {
            self.refuse_control();
            return;
        }
        // The agent may have moved, or the hosts changed since the last look.
        self.outbox.agents_changed = true;
        // A dock sends back only what this lineup docked last.
        let outcome = outcome.map(|request| match request {
            usecase::agent::Request::Dock(dock) => {
                usecase::agent::Request::Dock(crate::core::entity::Dock {
                    docked: self.cmux_docked.clone(),
                    ..dock
                })
            }
            other => other,
        });
        self.run(outcome);
    }

    /// `g h`: hand the focused issue off to a coding agent. One at a time:
    /// a second waits for the first. In lineup's own terminal the
    /// repository is looked at first, and the build goes on when what was
    /// found comes back ([`App::inspected`]).
    ///
    /// Once an agent has started in lineup's own terminal, its pane
    /// opens when a person asked for the build with a key. When the
    /// control channel asked, it does not, since the control channel never
    /// moves the keys into a pane: the status line adds that `g w` opens
    /// its terminal. A look at the repository that failed ends the build
    /// with an error saying what could not be looked at and that Linear was
    /// not changed, as a launch that failed does. A `--headless` instance
    /// holds an embedded launch, as it holds a command's.
    ///
    /// Once a cmux build has started, its workspace is docked beside
    /// lineup when a person asked for the build with a key and its
    /// terminal was found. When the control channel asked, or the terminal
    /// was not found (lineup not in a cmux terminal), nothing is docked,
    /// and the status line adds that `g w` docks it. A dock that then fails
    /// says so as any failed request does; the build stands.
    pub fn build(&mut self) {
        let Some(issue) = self.focused_issue() else {
            return;
        };
        let id = issue.id.clone();
        self.start_build(&id, crate::core::entity::BuildChoice::default());
    }

    /// Open the Build dialog on the issue under the cursor
    /// (`usecase::agent::prepare_build`), or say why there is nothing to
    /// build.
    pub fn open_build_form(&mut self) {
        let Some(issue) = self.focused_issue() else {
            return;
        };
        let id = issue.id.clone();
        if let Some(refusal) = self.build_under_way() {
            self.set_status(refusal);
            return;
        }
        let Some(settings) = self.build_settings.as_ref() else {
            self.set_status("Where Lineup runs is not known yet");
            return;
        };
        match usecase::agent::prepare_build(
            &self.store,
            &self.agents,
            &self.notes,
            &id,
            settings,
            self.panes,
        ) {
            Ok(draft) => {
                self.view.build_form = Some(BuildForm::new(draft));
                self.view.input_mode = InputMode::Build;
            }
            Err(refusal) => self.set_status(refusal.to_string()),
        }
    }

    /// Close the Build dialog, building nothing.
    pub fn cancel_build_form(&mut self) {
        self.view.build_form = None;
        self.view.input_mode = InputMode::Normal;
    }

    /// Move the focus to the next part of the Build dialog, or the previous.
    pub fn build_form_step(&mut self, forward: bool) {
        if let Some(form) = self.view.build_form.as_mut() {
            form.field = form.field.step(forward);
        }
    }

    /// Change the choice of the focused part of the Build dialog.
    pub fn build_form_cycle(&mut self, delta: isize) {
        if let Some(form) = self.view.build_form.as_mut() {
            form.cycle(delta);
        }
    }

    /// Build the dialog's issue with what it chose, and close it.
    pub fn submit_build_form(&mut self) {
        let Some(form) = self.view.build_form.take() else {
            return;
        };
        self.view.input_mode = InputMode::Normal;
        self.start_build(&form.draft.issue_id, form.choice());
    }

    /// The status that says a build is already under way, if one is.
    fn build_under_way(&self) -> Option<String> {
        let (under_way, _) = self.building.as_ref()?;
        let identifier = self
            .store
            .issue(under_way)
            .map_or_else(|| "an issue".to_string(), |issue| issue.identifier.clone());
        Some(format!("A build of {identifier} is under way"))
    }

    /// Build the issue `id` with `choice`, unless a build is under way.
    fn start_build(&mut self, id: &IssueId, choice: crate::core::entity::BuildChoice) {
        let Some(issue) = self.store.issue(id) else {
            self.set_status("That issue is not loaded");
            return;
        };
        let team_id = self.issue_team_id(issue).cloned();
        if let Some((under_way, _)) = &self.building {
            let under_way = self
                .store
                .issue(under_way)
                .map_or_else(|| "an issue".to_string(), |issue| issue.identifier.clone());
            self.set_status(format!("A build of {under_way} is under way"));
            return;
        }
        self.build_choice = choice;
        let Some(asked) = self.judge_build(id, self.hands, None) else {
            return;
        };
        // The team's states are wanted when the agent has started. Asked
        // for first, so they usually arrive before it has.
        if let Some(team_id) = team_id {
            self.ensure_team_context(team_id);
        }
        self.request(asked);
    }

    /// What was found when the repository of the build under way was
    /// looked at: the build goes on with it. An answer about any other
    /// issue is ignored.
    pub fn inspected(&mut self, checkout: &crate::core::entity::Checkout) {
        let Some((id, hands)) = self.building.clone() else {
            return;
        };
        if id != checkout.issue_id {
            return;
        }
        if let Some(asked) = self.judge_build(&id, hands, Some(checkout)) {
            self.request(asked);
        }
    }

    /// What the build of `id`, asked for by `hands`, asks for, with what
    /// was found of its repository if anything: the build is then under
    /// way, and the status says what it does. A refusal ends it, and says
    /// why.
    fn judge_build(
        &mut self,
        id: &IssueId,
        hands: Hands,
        looked: Option<&crate::core::entity::Checkout>,
    ) -> Option<usecase::agent::Request> {
        let Some(settings) = self.build_settings.as_ref() else {
            self.building = None;
            self.set_status("Where Lineup runs is not known yet");
            return None;
        };
        let outcome = usecase::agent::build(
            &self.store,
            &self.agents,
            &self.notes,
            id,
            (settings, &self.build_choice),
            self.panes,
            looked,
        );
        let status = match &outcome {
            Ok(usecase::agent::Request::Inspect(inspect)) => {
                format!("Looking at {}…", inspect.repository.display())
            }
            Ok(usecase::agent::Request::Launch(launch)) => {
                format!("Building {}…", launch.identifier)
            }
            Ok(other) => unreachable!("a build asks for nothing else: {other:?}"),
            Err(refusal) => {
                self.building = None;
                self.set_status(refusal.to_string());
                return None;
            }
        };
        self.building = Some((id.clone(), hands));
        self.set_status(status);
        outcome.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings for `terminal = "command"` with the build command
    /// `command`, and nothing else set.
    fn command_settings(command: Option<&str>) -> crate::core::entity::BuildSettings {
        crate::core::entity::BuildSettings {
            terminal: crate::core::entity::Terminal::Command,
            build_command: command.map(String::from),
            here_harness: None,
            here_profile: None,
            here_command: None,
            cmux: "cmux".into(),
            here: "/r/here".into(),
            teams: Default::default(),
            general: Default::default(),
            here_entry: Default::default(),
            repositories: Vec::new(),
        }
    }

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
            Some(
                "Reaching an agent needs one started with `lineup agent start`, herdr, `show` under `[agent]` in config.toml, or terminal = \"cmux\""
            )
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
            starter: crate::core::entity::Starter::Command("run".into()),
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
    fn a_build_that_started_assigns_the_issue_and_says_so() {
        let mut app = app();
        app.store.viewer_id = Some("me".into());
        app.handle_message(Message::BuildStarted(Box::new(launch())));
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
            Some("ENG-42: building (assigned to me)")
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
    fn a_build_says_what_it_did_in_the_words_the_cli_uses() {
        let mut app = app_with_todo_issue(true);
        app.handle_message(Message::BuildStarted(Box::new(launch())));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("ENG-42: building (assigned to me, Todo → In Progress)")
        );
    }

    /// The status line names the agent lineup started and the profile
    /// folder it ran under.
    #[test]
    fn a_build_names_its_agent_and_profile_folder_in_the_status_line() {
        let mut app = app_with_todo_issue(true);
        let launch = crate::core::entity::Launch {
            agent: Some(crate::core::entity::AgentStart {
                name: "Claude Code".into(),
                command: vec!["claude".into()],
                profile: Some((
                    "CLAUDE_CONFIG_DIR",
                    crate::core::entity::ProfileFolder {
                        path: "/home/me/.claude-acme".into(),
                        shown: "~/.claude-acme".into(),
                    },
                )),
            }),
            ..launch()
        };
        app.handle_message(Message::BuildStarted(Box::new(launch)));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some(
                "ENG-42: building with Claude Code under ~/.claude-acme (assigned to me, \
                 Todo → In Progress)"
            )
        );
    }

    #[test]
    fn a_build_before_the_teams_states_arrived_says_how_to_finish() {
        let mut app = app_with_todo_issue(false);
        app.handle_message(Message::BuildStarted(Box::new(launch())));
        assert_eq!(
            app.view.status_message.as_deref(),
            Some(
                "ENG-42: building (assigned to me, still Todo, as its team's states were not \
                 loaded yet); press s to set its state"
            )
        );
    }

    #[test]
    fn b_asks_for_the_teams_states_before_running_the_command() {
        let mut app = app_with_todo_issue(false);
        app.build_settings = Some(command_settings(Some("run")));
        press(&mut app, "b\n");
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
    fn a_build_of_an_issue_no_longer_on_screen_says_it_was_not_picked_up() {
        let mut app = app();
        app.store.viewer_id = Some("me".into());
        app.store.issues[IssueSource::Team].items.clear();
        app.handle_message(Message::BuildStarted(Box::new(launch())));
        assert!(app.outbox.requests.is_empty());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some(
                "ENG-42 is building, but it is no longer on screen, so it was not assigned or \
                 started"
            )
        );
    }

    #[test]
    fn a_build_that_failed_says_linear_was_not_changed() {
        let mut app = app();
        app.handle_message(Message::Failed {
            request: Box::new(crate::core::usecase::agent::Request::Launch(launch()).into()),
            error: "no pane".into(),
        });
        assert!(app.outbox.requests.is_empty());
        assert_eq!(
            app.view.error_popup.as_deref(),
            Some("Could not build ENG-42: no pane\n\nLinear was not changed.")
        );
    }

    fn press(app: &mut App, keys: &str) {
        use crate::interface::tui::keys::handle_key;
        use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
        for c in keys.chars() {
            handle_key(
                app,
                KeyEvent {
                    code: if c == '\n' {
                        KeyCode::Enter
                    } else {
                        KeyCode::Char(c)
                    },
                    modifiers: KeyModifiers::NONE,
                    kind: KeyEventKind::Press,
                    state: KeyEventState::NONE,
                },
            );
        }
    }

    /// A host of `identifier` in `organization`, as the watcher lists it.
    fn hosted(
        identifier: &str,
        status: crate::core::entity::AgentStatus,
        organization: Option<&str>,
    ) -> crate::core::entity::Hosted {
        crate::core::entity::Hosted {
            identifier: identifier.into(),
            organization: organization.map(String::from),
            command: vec!["claude".into()],
            cwd: "/work".into(),
            status,
            title: String::new(),
            showable: true,
            launch_failed: None,
        }
    }

    fn working(identifier: &str, organization: Option<&str>) -> crate::core::entity::Hosted {
        hosted(
            identifier,
            crate::core::entity::AgentStatus::Working,
            organization,
        )
    }

    fn acme() -> crate::core::entity::Organization {
        serde_json::from_str(r#"{"id":"acme","name":"Acme","urlKey":"acme"}"#).unwrap()
    }

    fn herdr_link() -> AgentLink {
        serde_json::from_str(
            r#"{"pane":"w1:p1","agent":"claude","status":"working","issue":"ENG-42"}"#,
        )
        .unwrap()
    }

    /// A hosted agent still running marks the row of its issue.
    #[test]
    fn a_hosted_agent_marks_its_issue_row() {
        let mut app = app();
        app.set_hosted(vec![working("ENG-42", None)]);
        let link = app.agent_for("ENG-42").unwrap();
        assert_eq!(link.source, crate::core::entity::AgentSource::Host);
    }

    /// A hosted agent that has exited marks its issue's row as done while
    /// its last screen is kept.
    #[test]
    fn an_exited_hosted_agent_marks_its_issue_row_done() {
        let mut app = app();
        app.set_hosted(vec![hosted(
            "ENG-42",
            crate::core::entity::AgentStatus::Done,
            None,
        )]);
        let link = app.agent_for("ENG-42").unwrap();
        assert_eq!(link.status, crate::core::entity::AgentStatus::Done);
    }

    /// The agents command or herdr answering does not forget the hosts.
    #[test]
    fn the_other_watchers_answer_does_not_drop_hosted_rows() {
        let mut app = app();
        app.set_hosted(vec![working("ENG-42", None)]);
        app.set_agents(vec![]);
        assert!(app.agent_for("ENG-42").is_some());
    }

    /// The hosts answering does not forget herdr's or the command's agents.
    #[test]
    fn hosted_rows_do_not_drop_the_other_watchers_agents() {
        let mut app = app();
        app.set_agents(vec![herdr_link()]);
        app.set_hosted(vec![]);
        assert!(app.agent_for("ENG-42").is_some());
    }

    /// An issue identifier does not tell two workspaces apart, so a host of
    /// another organisation marks nothing here.
    #[test]
    fn a_host_of_another_organisation_marks_no_row() {
        let mut app = app();
        app.store.organization = Some(acme());
        app.set_hosted(vec![working("ENG-42", Some("other"))]);
        assert!(app.agent_for("ENG-42").is_none());
        assert!(app.hosted_on("ENG-42").is_none());
    }

    /// Hosts listed before Linear says which workspace this is mark no row;
    /// once it does, they do.
    #[test]
    fn rows_follow_the_organisation_once_it_is_known() {
        let mut app = app();
        app.set_hosted(vec![working("ENG-42", Some("acme"))]);
        assert!(app.agent_for("ENG-42").is_none());
        app.handle_message(Message::Viewer {
            id: "me".into(),
            organization: Some(acme()),
        });
        assert!(app.agent_for("ENG-42").is_some());
        assert!(app.hosted_on("ENG-42").is_some());
    }

    /// With a hosted agent on the focused issue, `g w` answers by opening
    /// its pane, with no herdr and no show command.
    #[test]
    fn g_w_answers_for_a_hosted_agent_with_no_herdr_and_no_show_command() {
        let mut app = app();
        app.panes = true;
        app.set_hosted(vec![working("ENG-42", None)]);
        press(&mut app, "gw");
        assert_eq!(
            app.outbox.requests,
            [Request::Agent(
                crate::core::usecase::agent::Request::OpenPane {
                    identifier: "ENG-42".into()
                }
            )]
        );
    }

    /// With a pane showing the focused issue, `g w` answers by closing it,
    /// though its host is gone and there is no herdr and no show command.
    #[test]
    fn g_w_answers_on_the_issue_a_pane_shows_after_its_host_has_gone() {
        let mut app = app();
        app.panes = true;
        app.pane_opening("ENG-42".into(), (80, 24));
        app.pane_event(
            crate::core::entity::PaneEvent::Exited,
            std::time::Instant::now(),
        );
        // The keys typed for the agent just after its exit have passed.
        app.pane_guard = None;
        app.set_hosted(vec![]);
        assert!(app.reaches_agents());
        press(&mut app, "gw");
        assert_eq!(
            app.outbox.requests,
            [Request::Agent(
                crate::core::usecase::agent::Request::ClosePane
            )]
        );
    }

    /// Where `g w` reaches nothing, it is not offered, so it does nothing.
    #[test]
    fn g_w_stays_silent_without_herdr_a_show_command_or_a_hosted_agent() {
        let mut app = app();
        press(&mut app, "gw");
        assert!(app.outbox.requests.is_empty());
        assert_eq!(app.view.status_message, None);
    }

    /// `g w` lists the hosts again, as the agent may have moved.
    #[test]
    fn g_w_asks_the_hosts_again() {
        let mut app = app();
        app.panes = true;
        app.set_hosted(vec![working("ENG-42", None)]);
        press(&mut app, "gw");
        assert!(app.outbox.agents_changed);
    }

    /// An app that can build ENG-42: a command, and Linear's answer about
    /// who the user is.
    fn app_with_command() -> App {
        let mut app = app();
        app.build_settings = Some(command_settings(Some("run")));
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

    /// The launch in the outbox, if one was asked for.
    fn launched(app: &App) -> Option<crate::core::entity::Launch> {
        app.outbox.requests.iter().find_map(|r| match r {
            Request::Agent(crate::core::usecase::agent::Request::Launch(l)) => Some(l.clone()),
            _ => None,
        })
    }

    /// `b` opens the Build dialog on the issue under the cursor, with the
    /// repository's settings chosen, and builds nothing yet.
    #[test]
    fn b_opens_the_build_dialog() {
        let mut app = app_with_command();
        press(&mut app, "b");
        assert_eq!(app.view.input_mode, InputMode::Build);
        let form = app.view.build_form.as_ref().expect("the dialog");
        assert_eq!(form.draft.identifier, "ENG-42");
        assert_eq!(form.choice(), crate::core::entity::BuildChoice::default());
        assert_eq!(launches(&app), 0);
    }

    /// Esc closes the Build dialog and builds nothing.
    #[test]
    fn esc_closes_the_build_dialog() {
        use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
        let mut app = app_with_command();
        press(&mut app, "b");
        crate::interface::tui::keys::handle_key(
            &mut app,
            KeyEvent {
                code: KeyCode::Esc,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
        );
        assert!(app.view.build_form.is_none());
        assert_eq!(app.view.input_mode, InputMode::Normal);
        assert_eq!(launches(&app), 0);
    }

    /// What the dialog chose builds: another agent, and the first message
    /// as written in it.
    #[test]
    fn the_build_dialog_builds_what_it_chose() {
        let mut app = app_with_command();
        press(&mut app, "b");
        // The first agent, Claude Code, from none chosen.
        press(&mut app, "j");
        let form = app.view.build_form.as_mut().unwrap();
        form.description = crate::interface::tui::app::Input::with("Only the README");
        press(&mut app, "\n");
        assert!(app.view.build_form.is_none());
        let launch = launched(&app).expect("a launch");
        assert_eq!(launch.agent.unwrap().name, "Claude Code");
        assert_eq!(launch.prompt, "Only the README");
    }

    /// While a build is under way, the dialog does not open, and says so.
    #[test]
    fn the_build_dialog_waits_for_a_build_under_way() {
        let mut app = app_with_command();
        app.building = Some(("other".into(), Hands::Keyboard));
        press(&mut app, "b");
        assert!(app.view.build_form.is_none());
        assert!(
            app.view
                .status_message
                .as_deref()
                .is_some_and(|s| s.contains("is under way")),
            "{:?}",
            app.view.status_message
        );
    }

    /// The palette's Build now builds straight away, with the settings.
    #[test]
    fn build_now_builds_without_the_dialog() {
        let mut app = app_with_command();
        app.build();
        assert!(app.view.build_form.is_none());
        assert_eq!(launches(&app), 1);
    }

    #[test]
    fn b_hands_the_focused_issue_off() {
        let mut app = app_with_command();
        press(&mut app, "b\n");
        assert_eq!(launches(&app), 1);
        assert!(app.outbox.requests.iter().any(|r| matches!(
            r,
            Request::Agent(crate::core::usecase::agent::Request::Launch(l))
                if l.identifier == "ENG-42"
        )));
        assert_eq!(app.view.status_message.as_deref(), Some("Building ENG-42…"));
    }

    #[test]
    fn b_works_in_the_issue_detail_too() {
        let mut app = app_with_command();
        app.store.current_issue = app.store.issues[IssueSource::Team].items.first().cloned();
        app.nav.screen = Screen::IssueDetail;
        press(&mut app, "b\n");
        assert_eq!(launches(&app), 1);
        assert_eq!(app.view.status_message.as_deref(), Some("Building ENG-42…"));
    }

    #[test]
    fn b_without_a_command_says_how_to_set_one() {
        let mut app = app_with_command();
        app.build_settings = Some(command_settings(None));
        press(&mut app, "b\n");
        assert_eq!(launches(&app), 0);
        assert!(app.building.is_none());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some(
                crate::core::usecase::Refusal::NoBuildCommand
                    .to_string()
                    .as_str()
            )
        );
    }

    #[test]
    fn a_second_b_waits_for_the_first() {
        let mut app = app_with_command();
        press(&mut app, "b\n");
        press(&mut app, "b\n");
        assert_eq!(launches(&app), 1);
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("A build of ENG-42 is under way")
        );
    }

    #[test]
    fn a_finished_build_can_be_followed_by_another() {
        let mut app = app_with_command();
        press(&mut app, "b\n");
        assert!(app.building.is_some());
        app.handle_message(Message::BuildStarted(Box::new(launch())));
        assert!(app.building.is_none());

        app.outbox.requests.clear();
        press(&mut app, "b\n");
        assert!(app.building.is_some());
        app.handle_message(Message::Failed {
            request: Box::new(crate::core::usecase::agent::Request::Launch(launch()).into()),
            error: "no pane".into(),
        });
        assert!(app.building.is_none());
    }

    #[test]
    fn build_is_offered_outside_herdr() {
        use crate::interface::tui::keys::{Ctx, commands};
        let mut app = app_with_command();
        app.herdr = false;
        assert!(
            commands(Ctx::IssueList, false)
                .iter()
                .any(|b| b.command.is_some_and(|c| c.title == "Build…"))
        );
        press(&mut app, "b\n");
        assert_eq!(launches(&app), 1);
    }

    /// Settings for lineup's own terminal: Claude Code, in `/r/acme-app`
    /// for ENG, with no worktree.
    fn embedded_settings() -> crate::core::entity::BuildSettings {
        crate::core::entity::BuildSettings {
            terminal: crate::core::entity::Terminal::Embedded,
            teams: [("ENG".to_string(), vec!["/r/acme-app".into()])]
                .into_iter()
                .collect(),
            general: crate::core::entity::RepoSettings {
                harness: Some("claude".into()),
                worktree: Some(crate::core::entity::WorktreeKind::None),
                ..Default::default()
            },
            ..command_settings(None)
        }
    }

    /// An app that hands ENG-42 (`i1`) off in lineup's own terminal.
    fn app_embedded() -> App {
        let mut app = app();
        app.panes = true;
        app.store.viewer_id = Some("me".into());
        app.build_settings = Some(embedded_settings());
        app
    }

    /// What looking at `/r/acme-app` for `issue_id` found: a git repository
    /// with Claude Code on `PATH`; `is_git` as given.
    fn found(issue_id: &str, is_git: bool) -> crate::core::entity::Checkout {
        crate::core::entity::Checkout {
            issue_id: issue_id.into(),
            repository: "/r/acme-app".into(),
            branch: String::new(),
            program: "claude".into(),
            git: if is_git {
                crate::core::entity::GitCheck::Repository
            } else {
                crate::core::entity::GitCheck::NotARepository
            },
            worktrees: Vec::new(),
            remotes: Vec::new(),
            branch_exists: false,
            program_found: true,
            cmux: None,
            cmux_found: false,
        }
    }

    fn inspects(app: &App) -> usize {
        app.outbox
            .requests
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    Request::Agent(crate::core::usecase::agent::Request::Inspect(_))
                )
            })
            .count()
    }

    /// In lineup's own terminal, `g h` first asks to look at the
    /// repository, and says so; the build is under way.
    #[test]
    fn b_in_the_embedded_terminal_asks_to_look_first() {
        let mut app = app_embedded();
        press(&mut app, "b\n");
        assert_eq!(inspects(&app), 1);
        assert_eq!(launches(&app), 0);
        assert!(app.building.is_some());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("Looking at /r/acme-app…")
        );
    }

    /// What was found hands the issue off in lineup's own terminal.
    #[test]
    fn what_was_found_hands_the_issue_off() {
        let mut app = app_embedded();
        press(&mut app, "b\n");
        app.outbox.requests.clear();
        app.handle_message(Message::Inspected(Box::new(found("i1", true))));
        let launch = app.outbox.requests.iter().find_map(|r| match r {
            Request::Agent(crate::core::usecase::agent::Request::Launch(l)) => Some(l),
            _ => None,
        });
        assert!(
            matches!(
                launch.map(|l| &l.starter),
                Some(crate::core::entity::Starter::Embedded(_))
            ),
            "{:?}",
            app.outbox.requests
        );
        assert_eq!(app.view.status_message.as_deref(), Some("Building ENG-42…"));
    }

    /// With `terminal = "cmux"`, `g h` looks at the repository and for cmux,
    /// then hands the issue off in a cmux workspace, in a build with no
    /// embedded terminal too.
    #[test]
    fn b_in_cmux_looks_then_hands_off() {
        let mut app = app_embedded();
        app.panes = false;
        app.build_settings = Some(crate::core::entity::BuildSettings {
            terminal: crate::core::entity::Terminal::Cmux,
            ..embedded_settings()
        });
        press(&mut app, "b\n");
        let inspect = app.outbox.requests.iter().find_map(|r| match r {
            Request::Agent(crate::core::usecase::agent::Request::Inspect(i)) => Some(i.clone()),
            _ => None,
        });
        let inspect = inspect.expect("g h asks to look first");
        assert_eq!(inspect.cmux.as_deref(), Some("cmux"));
        app.outbox.requests.clear();
        let found = crate::core::entity::Checkout {
            cmux: Some("cmux".into()),
            cmux_found: true,
            ..found("i1", true)
        };
        app.handle_message(Message::Inspected(Box::new(found)));
        let launch = app.outbox.requests.iter().find_map(|r| match r {
            Request::Agent(crate::core::usecase::agent::Request::Launch(l)) => Some(l),
            _ => None,
        });
        assert!(
            matches!(
                launch.map(|l| &l.starter),
                Some(crate::core::entity::Starter::Cmux(_))
            ),
            "{:?}",
            app.outbox.requests
        );
    }

    /// A refusal once the repository was looked at ends the build, in
    /// the refusal's words.
    #[test]
    fn a_refusal_after_the_look_ends_the_build() {
        let mut app = app_embedded();
        press(&mut app, "b\n");
        app.outbox.requests.clear();
        app.handle_message(Message::Inspected(Box::new(found("i1", false))));
        assert_eq!(launches(&app), 0);
        assert!(app.building.is_none());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("/r/acme-app is not a git repository")
        );
    }

    /// What was found for another issue than the one being built is
    /// ignored.
    #[test]
    fn an_answer_for_another_issue_is_ignored() {
        let mut app = app_embedded();
        press(&mut app, "b\n");
        app.outbox.requests.clear();
        app.handle_message(Message::Inspected(Box::new(found("other", true))));
        assert!(app.outbox.requests.is_empty());
        assert!(app.building.is_some());
        assert_eq!(
            app.view.status_message.as_deref(),
            Some("Looking at /r/acme-app…")
        );
    }

    /// A terminal chosen in Settings applies to the next `g h` at once.
    #[test]
    fn changing_the_terminal_in_settings_takes_effect_at_once() {
        let mut app = app_embedded();
        app.directory = Some(Directory {
            workspace: "/nowhere/repo".into(),
            cwd: "/nowhere/repo".into(),
        });
        app.apply_config(
            &Config::parse("[agent]\nterminal = \"command\"\nbuild_command = \"run\"\n").unwrap(),
        );
        press(&mut app, "b\n");
        assert!(app.outbox.requests.iter().any(|r| matches!(
            r,
            Request::Agent(crate::core::usecase::agent::Request::Launch(l))
                if l.starter == crate::core::entity::Starter::Command("run".into())
        )));
    }

    /// The launch that what was found for ENG-42 makes, after `g h` pressed
    /// with `hands` on lineup; the outbox is left empty.
    fn embedded_launch_with(app: &mut App, hands: Hands) -> crate::core::entity::Launch {
        app.hands = hands;
        press(app, "b\n");
        app.hands = Hands::Keyboard;
        app.outbox.requests.clear();
        app.handle_message(Message::Inspected(Box::new(found("i1", true))));
        let launch = app
            .outbox
            .requests
            .iter()
            .find_map(|r| match r {
                Request::Agent(crate::core::usecase::agent::Request::Launch(l)) => Some(l.clone()),
                _ => None,
            })
            .expect("a launch");
        app.outbox.requests.clear();
        launch
    }

    fn opens_a_pane(app: &App) -> bool {
        app.outbox.requests.iter().any(|r| {
            matches!(
                r,
                Request::Agent(crate::core::usecase::agent::Request::OpenPane { .. })
            )
        })
    }

    /// Once an agent a person built with has started in lineup's own
    /// terminal, its pane opens.
    #[test]
    fn an_embedded_build_opens_the_pane_for_a_person() {
        let mut app = app_embedded();
        let launch = embedded_launch_with(&mut app, Hands::Keyboard);
        app.handle_message(Message::BuildStarted(Box::new(launch)));
        assert!(app.outbox.requests.contains(&Request::Agent(
            crate::core::usecase::agent::Request::OpenPane {
                identifier: "ENG-42".into()
            }
        )));
    }

    /// A build the control channel asked for starts the agent but opens
    /// no pane, and says how a person opens it.
    #[test]
    fn a_build_asked_through_the_control_channel_opens_no_pane() {
        let mut app = app_embedded();
        let launch = embedded_launch_with(&mut app, Hands::Control);
        app.handle_message(Message::BuildStarted(Box::new(launch)));
        assert!(!opens_a_pane(&app), "{:?}", app.outbox.requests);
        assert!(app.pane.is_none());
        let status = app.view.status_message.clone().unwrap_or_default();
        assert!(status.ends_with("; g w opens its terminal"), "{status}");
        assert!(
            status.starts_with("ENG-42: building with Claude Code"),
            "{status}"
        );
    }

    /// The user's own build command has no pane of lineup's to open.
    #[test]
    fn a_command_build_opens_no_pane() {
        let mut app = app_with_command();
        press(&mut app, "b\n");
        app.outbox.requests.clear();
        app.handle_message(Message::BuildStarted(Box::new(launch())));
        assert!(!opens_a_pane(&app), "{:?}", app.outbox.requests);
    }

    /// A look at the repository that failed ends the build, saying what
    /// could not be looked at and that Linear was not changed.
    #[test]
    fn a_failed_look_ends_the_build_and_says_linear_was_not_changed() {
        let mut app = app_embedded();
        press(&mut app, "b\n");
        let inspect = app
            .outbox
            .requests
            .iter()
            .find(|r| {
                matches!(
                    r,
                    Request::Agent(crate::core::usecase::agent::Request::Inspect(_))
                )
            })
            .cloned()
            .expect("a look");
        app.outbox.requests.clear();
        app.handle_message(Message::Failed {
            request: Box::new(inspect),
            error: "git could not be run".into(),
        });
        assert!(app.building.is_none());
        assert!(app.outbox.requests.is_empty());
        assert_eq!(
            app.view.error_popup.as_deref(),
            Some("Could not look at /r/acme-app: git could not be run\n\nLinear was not changed.")
        );
    }

    /// An agent found `source`, on `issue`, in the pane `pane`.
    fn found_agent(pane: &str, issue: &str, source: crate::core::entity::AgentSource) -> AgentLink {
        AgentLink {
            pane: pane.into(),
            workspace: None,
            workspace_label: None,
            agent: "claude".into(),
            status: crate::core::entity::AgentStatus::Unknown,
            cwd: None,
            issue: Some(issue.into()),
            source,
            window: Some("window:1".into()),
        }
    }

    /// The agents in cmux mark their issues' rows.
    #[test]
    fn cmux_agents_mark_their_issue_rows() {
        let mut app = app();
        app.set_cmux_agents(vec![found_agent(
            "surface:7",
            "ENG-42",
            crate::core::entity::AgentSource::Cmux,
        )]);
        assert_eq!(app.agent_for("eng-42").unwrap().pane, "surface:7");
    }

    /// The `agents` command answering keeps the agents in cmux.
    #[test]
    fn the_other_sources_answering_keeps_the_cmux_agents() {
        let mut app = app();
        app.set_cmux_agents(vec![found_agent(
            "surface:7",
            "ENG-42",
            crate::core::entity::AgentSource::Cmux,
        )]);
        app.set_agents(Vec::new());
        app.set_hosted(Vec::new());
        assert_eq!(app.agent_for("ENG-42").unwrap().pane, "surface:7");
    }

    /// The agents in cmux answering keeps the command's.
    #[test]
    fn the_cmux_agents_answering_keeps_the_other_sources() {
        let mut app = app();
        app.set_agents(vec![found_agent(
            "p1",
            "ENG-42",
            crate::core::entity::AgentSource::Command,
        )]);
        app.set_cmux_agents(Vec::new());
        assert_eq!(app.agent_for("ENG-42").unwrap().pane, "p1");
    }

    /// Of a cmux agent and a command's agent on one issue, the cmux agent is
    /// the issue's, so `g w` docks it.
    #[test]
    fn a_cmux_agent_comes_before_a_commands_agent_on_the_same_issue() {
        let mut app = app();
        app.set_agents(vec![found_agent(
            "p1",
            "ENG-42",
            crate::core::entity::AgentSource::Command,
        )]);
        app.set_cmux_agents(vec![found_agent(
            "surface:7",
            "ENG-42",
            crate::core::entity::AgentSource::Cmux,
        )]);
        assert_eq!(app.agent_for("ENG-42").unwrap().pane, "surface:7");
    }

    /// lineup looks for agents in cmux only while the terminal is cmux,
    /// by every known agent's command and a custom agent's.
    #[test]
    fn cmux_place_is_set_only_for_terminal_cmux() {
        let mut app = app();
        assert_eq!(app.cmux_place(), None);
        app.build_settings = Some(command_settings(Some("run")));
        assert_eq!(app.cmux_place(), None);
        app.build_settings = Some(crate::core::entity::BuildSettings {
            terminal: crate::core::entity::Terminal::Cmux,
            general: crate::core::entity::RepoSettings {
                harness_command: Some("mytool --chat".into()),
                ..Default::default()
            },
            ..command_settings(None)
        });
        let place = app.cmux_place().unwrap();
        assert_eq!(place.program, "cmux");
        assert_eq!(place.names.last().map(String::as_str), Some("mytool"));
        assert!(place.names.contains(&"claude".to_string()));
    }

    /// An app with `terminal = "cmux"` and a cmux agent on ENG-42.
    fn app_in_cmux() -> App {
        let mut app = app();
        app.build_settings = Some(crate::core::entity::BuildSettings {
            terminal: crate::core::entity::Terminal::Cmux,
            ..command_settings(None)
        });
        app.set_cmux_agents(vec![found_agent(
            "surface:7",
            "ENG-42",
            crate::core::entity::AgentSource::Cmux,
        )]);
        app
    }

    /// `g w` on a cmux agent asks to dock it beside lineup.
    #[test]
    fn g_w_on_a_cmux_agent_asks_to_dock_it() {
        let mut app = app_in_cmux();
        press(&mut app, "gw");
        let requests: Vec<Request> = app.outbox.requests.iter().cloned().collect();
        assert!(
            matches!(
                requests.as_slice(),
                [Request::Agent(crate::core::usecase::agent::Request::Dock(dock))]
                    if dock.surface == "surface:7" && dock.identifier == "ENG-42"
            ),
            "{:?}",
            app.outbox.requests
        );
    }

    /// `g w` through the control channel never docks: it is refused, and
    /// nothing is asked.
    #[test]
    fn g_w_through_the_control_channel_never_docks() {
        let mut app = app_in_cmux();
        app.hands = Hands::Control;
        press(&mut app, "gw");
        assert!(app.control_refused);
        assert!(
            !app.outbox.requests.iter().any(|r| matches!(
                r,
                Request::Agent(crate::core::usecase::agent::Request::Dock(_))
            )),
            "{:?}",
            app.outbox.requests
        );
    }

    /// With `terminal = "cmux"`, `g w` reaches agents.
    #[test]
    fn g_w_reaches_agents_with_terminal_cmux() {
        let mut app = app();
        assert!(!app.reaches_agents());
        app.build_settings = Some(crate::core::entity::BuildSettings {
            terminal: crate::core::entity::Terminal::Cmux,
            ..command_settings(None)
        });
        assert!(app.reaches_agents());
    }

    /// A cmux build of ENG-42 asked for by `hands`, carried out with the
    /// new workspace's terminal `opened`: the app once it has started.
    fn cmux_handed_off(hands: Hands, opened: Option<&str>) -> App {
        let mut app = app_embedded();
        app.build_settings = Some(crate::core::entity::BuildSettings {
            terminal: crate::core::entity::Terminal::Cmux,
            ..embedded_settings()
        });
        app.hands = hands;
        press(&mut app, "b\n");
        app.hands = Hands::Keyboard;
        app.outbox.requests.clear();
        let looked = crate::core::entity::Checkout {
            cmux: Some("cmux".into()),
            cmux_found: true,
            ..found("i1", true)
        };
        app.handle_message(Message::Inspected(Box::new(looked)));
        let mut launch = app
            .outbox
            .requests
            .iter()
            .find_map(|r| match r {
                Request::Agent(crate::core::usecase::agent::Request::Launch(l)) => Some(l.clone()),
                _ => None,
            })
            .expect("a launch");
        app.outbox.requests.clear();
        if let crate::core::entity::Starter::Cmux(cmux) = &mut launch.starter {
            cmux.opened = Some(match opened {
                Some(surface) => Ok(crate::core::entity::Opened {
                    surface: surface.to_string(),
                    window: "window:1".into(),
                }),
                None => Err("Lineup is not running in a cmux terminal".into()),
            });
        }
        app.handle_message(Message::BuildStarted(Box::new(launch)));
        app
    }

    fn docks(app: &App) -> bool {
        app.outbox.requests.iter().any(|r| {
            matches!(
                r,
                Request::Agent(crate::core::usecase::agent::Request::Dock(_))
            )
        })
    }

    /// A person's cmux build docks its workspace beside lineup at
    /// once.
    #[test]
    fn a_persons_cmux_build_docks_at_once() {
        let app = cmux_handed_off(Hands::Keyboard, Some("surface:9"));
        assert!(docks(&app), "{:?}", app.outbox.requests);
    }

    /// A cmux build asked through the control channel docks nothing, and
    /// says `g w` docks it.
    #[test]
    fn a_control_channel_cmux_build_docks_nothing() {
        let app = cmux_handed_off(Hands::Control, Some("surface:9"));
        assert!(!docks(&app), "{:?}", app.outbox.requests);
        let status = app.view.status_message.clone().unwrap_or_default();
        assert!(status.ends_with("; g w docks it"), "{status}");
    }

    /// A cmux build whose terminal was not found docks nothing, and says
    /// `g w` docks it.
    #[test]
    fn a_cmux_build_with_nothing_to_dock_says_g_w_docks_it() {
        let app = cmux_handed_off(Hands::Keyboard, None);
        assert!(!docks(&app));
        let status = app.view.status_message.clone().unwrap_or_default();
        assert!(
            status
                .ends_with("; not docked: Lineup is not running in a cmux terminal; g w docks it"),
            "{status}"
        );
    }

    /// `g w` asks the dock with what this lineup docked last, and the
    /// answer becomes what it has docked now.
    #[test]
    fn g_w_sends_back_only_what_lineup_docked() {
        let mut app = app_in_cmux();
        press(&mut app, "gw");
        let first = app.outbox.requests.iter().find_map(|r| match r {
            Request::Agent(crate::core::usecase::agent::Request::Dock(d)) => Some(d.clone()),
            _ => None,
        });
        assert_eq!(first.expect("a dock").docked, None);
        let docked = crate::core::entity::Docked {
            surface: "surface:7".into(),
            identifier: "ENG-42".into(),
        };
        app.handle_message(Message::CmuxDocked(Some(docked.clone())));
        assert_eq!(app.cmux_docked, Some(docked.clone()));
        app.outbox.requests.clear();
        press(&mut app, "gw");
        let second = app.outbox.requests.iter().find_map(|r| match r {
            Request::Agent(crate::core::usecase::agent::Request::Dock(d)) => Some(d.clone()),
            _ => None,
        });
        assert_eq!(second.expect("a dock").docked, Some(docked));
        app.handle_message(Message::CmuxDocked(None));
        assert_eq!(app.cmux_docked, None);
    }
}
