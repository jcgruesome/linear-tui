//! Coding agents working on issues, as herdr's plugin, the user's own
//! command, or a host process of linear-tui's own report them.
//!
//! [`hosted_rows`] says which hosted agents mark rows. [`agent_for`] says
//! which agent works on an issue; [`jump`] brings its pane to the front, or
//! opens a hosted agent's pane inside linear-tui, for a person only. [`hand_off`] starts a new agent on an issue, and
//! [`handed_off`] marks the issue picked up once it has started. [`start`],
//! [`stop`] and [`list`] run the agents hosted by linear-tui itself.
//! [`scroll`] says where a scroll in a hosted agent's pane goes.
//! [`covering_pane_takes_the_keys`] says when a pane over the whole board
//! takes the keys, and [`drive`] what an agent may do to a running
//! linear-tui through its control channel while a pane is open.

use std::path::Path;

use super::{Refusal, issue};
use crate::core::entity::{
    AgentLink, AgentSource, AgentStart, AgentStatus, CUSTOM, HostStart, Hosted, IssueId, Launch,
    Notes, PaneModes, ProfileFolder, Show, StateType, WorkflowState, harness, is_identifier,
    plain_words,
};
use crate::core::store::Store;

/// What the agent use cases ask of herdr, or of the user's own command.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Bring an agent's pane to the front.
    Focus { pane: String },
    /// Run the user's hand-off command, which starts an agent on an issue.
    Launch(Launch),
    /// Run the user's show command, which brings an agent beside linear-tui
    /// or sends it back.
    Show(Show),
    /// Ask the host process to start an agent.
    StartHost(HostStart),
    /// Ask the host process to stop the agent on an issue.
    StopHost { identifier: String },
    /// Show a hosted agent's terminal in a pane of linear-tui, in place of
    /// any pane already open.
    OpenPane { identifier: String },
    /// Close the pane that shows an agent's terminal.
    ClosePane,
}

/// The hosted agents of one organisation, as [`hosted_rows`] splits them.
#[derive(Debug, Clone, PartialEq)]
pub struct HostedRows {
    /// Every one of the organisation, as it marks its issue's row: a running
    /// one counts as working, an exited one marks the row done and counts as
    /// nothing.
    pub links: Vec<AgentLink>,
    /// Every one of the organisation, exited too: `g w` reaches them.
    pub hosted: Vec<Hosted>,
}

/// **See which hosted agents mark rows.**
///
/// Only the hosted agents of the organisation on screen count, since an
/// issue identifier alone does not tell two workspaces apart. Of those, the
/// ones still running mark their issue's row and count as working on it. One
/// that has exited marks its row as done for as long as its host keeps its
/// last screen, which `g w` shows; it does not count as working, so its issue
/// can be handed off again.
pub fn hosted_rows(hosted: &[Hosted], organization: Option<&str>) -> HostedRows {
    let hosted: Vec<Hosted> = hosted
        .iter()
        .filter(|h| h.organization.as_deref() == organization)
        .cloned()
        .collect();
    let links = hosted.iter().map(Hosted::link).collect();
    HostedRows { links, hosted }
}

/// Whether a link is a hosted agent still running.
fn is_running_hosted(agent: &AgentLink) -> bool {
    agent.source == AgentSource::Host && agent.status != AgentStatus::Done
}

/// **See which agent works on an issue.**
///
/// An agent works on the issue its checkout's branch names, whatever case
/// the branch spells the identifier in. When several agents work on one
/// issue, the one shown is the one that needs the user most: an agent
/// waiting for an answer comes before one at work, which comes before one
/// that is done or idle. An agent hosted by linear-tui itself that is still
/// running is the exception: it is shown before any other on the issue.
pub fn agent_for<'a>(agents: &'a [AgentLink], identifier: &str) -> Option<&'a AgentLink> {
    agents
        .iter()
        .filter(|a| {
            a.issue
                .as_deref()
                .is_some_and(|i| i.eq_ignore_ascii_case(identifier))
        })
        .min_by_key(|a| (!is_running_hosted(a), a.status.rank()))
}

/// **Jump to the agent working on an issue** (`g w`).
///
/// When the pane already shows this issue (`shown`, in any case), `g w`
/// closes it, whether or not its host still answers.
///
/// Otherwise, when a hosted agent of `hosted` works on the issue, running or
/// exited (an exited host lingers in the list, its last screen kept), `g w`
/// opens its pane inside linear-tui; when the pane shows another issue, this
/// swaps it. A build without the embedded terminal (`panes` false) says how
/// to get one. An agent started by another version of linear-tui is not
/// shown: it runs on, and the user is told to stop it and start it again.
///
/// With no hosted agent on the issue, `g w` goes where it went before.
/// Without herdr and without a `show` command the user is told every way to
/// reach an agent. When no agent works on the issue, the user is told so.
/// Inside herdr, herdr brings that agent's pane to the front. Elsewhere the
/// user's own `show` command does it, told the issue and the agent's pane:
/// it brings the agent beside linear-tui, or sends back one already there.
///
/// Only a person shows an agent's terminal. Asked through the control
/// channel (`control`: `linear-tui tui press` or `run`), `g w` is refused
/// before anything else, whatever it would have done: it opens, closes or
/// swaps no pane, asks herdr to focus no pane, and runs no `show` command,
/// since any of these can put an agent's terminal where the person's next
/// keys land. It is refused even where it would only have said why it
/// could not: the control channel is told only that a person does this.
#[expect(clippy::too_many_arguments, reason = "all g w weighs")]
pub fn jump(
    agents: &[AgentLink],
    hosted: &[Hosted],
    shown: Option<&str>,
    panes: bool,
    identifier: &str,
    herdr: bool,
    show: Option<&str>,
    control: bool,
) -> Result<Request, Refusal> {
    if control {
        return Err(Refusal::KeyboardOnly);
    }
    if shown.is_some_and(|s| s.eq_ignore_ascii_case(identifier)) {
        return Ok(Request::ClosePane);
    }
    if let Some(host) = hosted
        .iter()
        .find(|h| h.identifier.eq_ignore_ascii_case(identifier))
    {
        if !panes {
            return Err(Refusal::NoEmbeddedTerminal);
        }
        if !host.showable {
            return Err(Refusal::NotShowable(host.identifier.clone()));
        }
        return Ok(Request::OpenPane {
            identifier: host.identifier.clone(),
        });
    }
    if !herdr && show.is_none() {
        return Err(Refusal::NoShowCommand);
    }
    let agent =
        agent_for(agents, identifier).ok_or_else(|| Refusal::NoAgentOn(identifier.into()))?;
    if let (false, Some(command)) = (herdr, show) {
        return Ok(Request::Show(Show {
            command: command.to_string(),
            identifier: identifier.to_string(),
            pane: agent.pane.clone(),
        }));
    }
    Ok(Request::Focus {
        pane: agent.pane.clone(),
    })
}

/// Whether the agent tracks the mouse in a mode that reports the wheel (not
/// X10's mode 9 alone, which reports only presses of the three buttons), in
/// a form the pane can place exactly (not in pixels, mode 1016).
fn hears_the_wheel(modes: PaneModes) -> bool {
    modes.mouse_tracking && !modes.mouse_x10_only && !modes.mouse_pixels
}

/// How many rows a turn of the wheel scrolls.
pub const WHEEL_ROWS: isize = 3;

/// What a person did to read back an agent's terminal.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    expect(dead_code, reason = "only the agent-terminal engine scrolls a pane")
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scrolling {
    /// A turn of the wheel over the pane.
    Wheel { up: bool },
    /// `Shift+PageUp` (`up`) or `Shift+PageDown`.
    Page { up: bool },
}

/// Where a scroll goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scrolled {
    /// Encode it for the agent, which tracks the mouse.
    ToAgent,
    /// Move the pane's view by this many rows; up is negative.
    Scrollback(isize),
    Nothing,
}

// Above the doc comment, which must open the use case.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    expect(dead_code, reason = "only the agent-terminal engine scrolls a pane")
)]
/// **Read back what an agent printed** (`Shift+PageUp`, `Shift+PageDown`, the wheel over its pane).
///
/// The wheel goes to an agent that tracks the mouse, on either screen: the
/// agent scrolls itself. One that tracks it only in X10's mode 9 hears
/// presses of the three buttons and never the wheel, so for the wheel it
/// tracks nothing; so does one that asks for the mouse in pixels (mode
/// 1016), since the pane knows cells, not the pixels of the person's
/// terminal, and would tell it a made-up place. Otherwise the wheel scrolls the pane's scrollback by
/// three rows ([`WHEEL_ROWS`]). The alternate screen, where a full-screen
/// program draws, has no scrollback: the wheel there does nothing unless the
/// agent tracks the mouse, and a page key does nothing. A page key scrolls
/// by a page (`page`, the pane's rows) whatever the agent tracks, since the
/// keys are linear-tui's. An agent that has exited takes nothing: the wheel
/// scrolls its scrollback, or does nothing on the alternate screen, so its
/// last words can still be read.
///
/// Scrolling is the pane's own: the agent, its host and any other pane on it
/// are untouched. Anything sent to the agent (a key, a paste, the notes, a
/// wheel turn it tracks) returns the view to the bottom, which the pane's
/// engine carries out (its test `a_key_returns_the_view_to_the_bottom`);
/// sent while the alternate screen is up, it returns the primary screen's
/// view to the bottom once the agent is back on it. The
/// spec's "any key returns to the bottom" is taken as anything sent to the
/// agent, since a paste or a wheel turn sent while scrolled back would
/// otherwise land unseen.
pub fn scroll(how: Scrolling, modes: PaneModes, exited: bool, page: u16) -> Scrolled {
    let rows = match how {
        Scrolling::Wheel { .. } if hears_the_wheel(modes) && !exited => return Scrolled::ToAgent,
        _ if modes.alternate_screen => return Scrolled::Nothing,
        Scrolling::Wheel { .. } => WHEEL_ROWS,
        // A u16 always fits an isize on the platforms linear-tui builds for.
        Scrolling::Page { .. } => page as isize,
    };
    let (Scrolling::Wheel { up } | Scrolling::Page { up }) = how;
    Scrolled::Scrollback(if up { -rows } else { rows })
}

/// **A pane that covers the board takes the keys.**
///
/// When the agent's pane comes to be drawn over the whole board (the
/// terminal narrowed, or the sidebar was shown), the board cannot be seen,
/// so a pane whose agent still runs (opening or open) takes the keys. A
/// pane beside the board does not, and neither does one whose agent has
/// ended: there is nothing left to type to.
///
/// The keys move into a pane only by a person's own action. When the
/// control channel has acted since the person last did (a key, a click, a
/// paste, or their terminal resized), a pane that came to cover the board
/// does not take the keys: the board keeps them, however many frames are
/// drawn, and the pane waits for the person. Their next key press gives it
/// the keys and does nothing else, so a key meant for the agent never runs
/// unseen as one of the board's bindings; the leave key closes the pane
/// instead, as it closes any pane that covers the board. Their click,
/// paste or resize ends the wait too, and the pane takes the keys after it.
pub fn covering_pane_takes_the_keys(covers: bool, running: bool, control_acted_last: bool) -> bool {
    covers && running && !control_acted_last
}

/// **Drive a running linear-tui through its control channel**
/// (`linear-tui tui screen`, `press`, `type`, `run`, `open`, `quit`), while
/// it shows an agent's pane.
///
/// Only a person at the keyboard shows or reaches an agent's terminal. The
/// control channel never opens, closes or focuses a pane, sends it a key or
/// text, hands the notes to an agent (`notes::send`), or has herdr or the
/// `show` command bring an agent forward ([`jump`]); each of those is
/// refused where it is taken, with words saying that a person does it at
/// the keyboard.
///
/// While a pane has the keys, a person is using the agent's terminal, and
/// the control channel changes nothing on screen: every command that acts
/// (`press`, `type`, `run`, `open`, `quit`) is refused before it does
/// anything, even one that would act only on the board, since a picker or
/// a text field opened over the pane would take the person's next keys.
/// The pane has the keys under an overlay too (the help, a picker): closing
/// that overlay would give the person's next keys to the agent. Reading the
/// screen is never refused. While the board has the keys, every command is
/// carried out as a person's key would be, but for the refusals above.
///
/// A refused command changes nothing, a launch restore included: the view
/// being reopened stays on its way, and the screen does not move. A batch of
/// keys stops at the first refused one; the keys before it stand.
///
/// A chord (`g` and the key after it) is never finished across the person
/// and the control channel. A command that acts starts with no chord
/// pending, so a `g` the person has typed does not take its keys; it may use
/// a chord within itself (`press "g g"`). When it ends, carried out or
/// refused, a chord it began is gone and the person's is pending again as
/// it was, so the person's next key is read as they meant it. Reading the
/// screen leaves the chord as it is. `persons_chord` is the chord pending
/// when the command came; the [`Turn`] says what to set before and after.
pub fn drive(
    acts: bool,
    pane_has_the_keys: bool,
    persons_chord: Option<char>,
) -> Result<Turn, Refusal> {
    if acts && pane_has_the_keys {
        return Err(Refusal::PersonAtThePane);
    }
    Ok(Turn {
        start: if acts { None } else { persons_chord },
        after: persons_chord,
    })
}

/// The chord pending while a control command runs, and once it has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turn {
    /// The chord the command's keys are read with.
    pub start: Option<char>,
    /// The chord left for the person when the command ends, however it ends.
    pub after: Option<char>,
}

/// The settings that choose the agent, as the config gives them.
#[derive(Debug, Default)]
pub struct Chosen<'a> {
    /// `agent.harness`.
    pub harness: Option<&'a str>,
    /// `agent.harness_command`.
    pub command: Option<&'a str>,
    /// `agent.harness_profile`: the folder, and how the user reads it.
    pub profile: Option<&'a ProfileFolder>,
}

/// **Hand an issue off to a coding agent** (`g h`, or `linear-tui issue
/// handoff`).
///
/// The user's own command starts the agent, in a new terminal pane and its
/// own checkout; linear-tui only runs it, with the issue's identifier, title,
/// URL, and branch. Without a configured command the user is told which
/// setting to add. Until Linear has said who the user is, nothing is handed
/// off, since the issue is to be assigned to them. An issue linear-tui does
/// not hold cannot be handed off: there is nothing to tell the agent about
/// it. An issue an agent already works on is not handed off a second time:
/// the user is pointed to that agent instead.
///
/// The agent's first message names the issue and its URL, carries every note
/// the user wrote about the issue in the order written, and says in one
/// sentence where linear-tui has the description and the comments. Notes
/// about other issues or about the view stay behind. Nothing changes yet,
/// neither the issue nor the notes: that waits until the command has run
/// ([`handed_off`]), so a hand-off that fails to start leaves everything as
/// it was. A hosted agent that has exited does not count as working on the
/// issue, so the issue can be handed off again.
///
/// When the settings choose a coding agent, the launch names how to start
/// it; with none chosen, the launch names none. An agent in the table starts
/// with its program and its words, and is named as the table names it
/// (Claude Code). `custom` starts with the words of `harness_command`, and is
/// named by its first word; that command is ignored for any other agent. A
/// profile folder goes in the variable that names it for the chosen agent.
///
/// Some choices are refused. They come after the refusals above, and in this
/// order: a `custom` agent with no command, or a blank one (the user is told
/// which setting to add), before its profile is looked at; then a profile
/// folder for `custom`, or for an agent that has no such variable; and a
/// profile folder with no agent chosen.
pub fn hand_off(
    store: &Store,
    agents: &[AgentLink],
    notes: &Notes,
    issue_id: &IssueId,
    command: Option<&str>,
    chosen: &Chosen,
) -> Result<Request, Refusal> {
    let command = command.ok_or(Refusal::NoHandoffCommand)?;
    if store.viewer_id.is_none() {
        return Err(Refusal::ViewerNotLoaded);
    }
    let issue = store.issue(issue_id).ok_or(Refusal::IssueNotLoaded)?;
    let working: Vec<AgentLink> = agents
        .iter()
        .filter(|a| !(a.source == AgentSource::Host && a.status == AgentStatus::Done))
        .cloned()
        .collect();
    if agent_for(&working, &issue.identifier).is_some() {
        return Err(Refusal::AgentAlreadyOn(issue.identifier.clone()));
    }
    let agent = start_of(chosen)?;
    let url = issue.url.clone().unwrap_or_default();
    let about: Vec<String> = notes
        .about(&issue.identifier)
        .map(|note| format!("- {}", note.body.replace('\n', "\n  ")))
        .collect();
    let mut prompt = format!("Work on {}: {}\n", issue.identifier, issue.title);
    if !url.is_empty() {
        prompt.push_str(&format!("{url}\n"));
    }
    prompt.push('\n');
    if !about.is_empty() {
        prompt.push_str(&format!("My notes:\n\n{}\n\n", about.join("\n")));
    }
    prompt.push_str(&format!(
        "(`linear-tui issue show {}` has the description and the comments.)",
        issue.identifier
    ));
    Ok(Request::Launch(Launch {
        command: command.to_string(),
        issue_id: issue_id.clone(),
        identifier: issue.identifier.clone(),
        title: issue.title.clone(),
        url,
        branch: issue.branch_name.clone().unwrap_or_default(),
        prompt,
        notes: about.len(),
        agent,
    }))
}

/// How the chosen agent starts, or `None` when the settings chose none.
fn start_of(chosen: &Chosen) -> Result<Option<AgentStart>, Refusal> {
    let Some(id) = chosen.harness else {
        return match chosen.profile {
            Some(_) => Err(Refusal::ProfileNeedsHarness),
            None => Ok(None),
        };
    };
    if id == CUSTOM {
        let text = chosen.command.ok_or(Refusal::NoHarnessCommand)?;
        // A custom command passed `plain_words` when it was loaded and when it
        // was set, so no character is refused here.
        let words = plain_words(text).expect("the config holds only plain custom commands");
        if words.is_empty() {
            return Err(Refusal::NoHarnessCommand);
        }
        if chosen.profile.is_some() {
            return Err(Refusal::NoProfileFor("A custom agent".into()));
        }
        return Ok(Some(AgentStart {
            name: words[0].to_string(),
            command: words.into_iter().map(str::to_string).collect(),
            profile: None,
        }));
    }
    // The config load and `config set` refuse any other id.
    let harness = harness(id).expect("the config holds only known agents");
    let profile = match (chosen.profile, harness.profile_var) {
        (None, _) => None,
        (Some(folder), Some(var)) => Some((var, folder.clone())),
        (Some(_), None) => return Err(Refusal::NoProfileFor(harness.name.to_string())),
    };
    let mut command = vec![harness.command.to_string()];
    command.extend(harness.words.iter().map(|w| w.to_string()));
    Ok(Some(AgentStart {
        name: harness.name.to_string(),
        command,
        profile,
    }))
}

/// **Start a hosted agent** (`linear-tui agent start`).
///
/// The host process of linear-tui runs the agent in `cwd`, which must exist,
/// with `command`, which must not be empty. The issue is named by its
/// identifier, such as ENG-123, in whatever case; the host is asked with it in
/// upper case. A name that does not read as an identifier is refused. There
/// is one agent per issue: while a hosted agent still runs on the issue a
/// second start is refused, and the user is pointed to `g w`. A hosted agent
/// that has exited is replaced by the new one.
pub fn start(
    hosted: &[Hosted],
    identifier: &str,
    cwd: &Path,
    cwd_exists: bool,
    command: &[String],
    organization: Option<&str>,
) -> Result<Request, Refusal> {
    if !is_identifier(identifier) {
        return Err(Refusal::NotAnIdentifier(identifier.into()));
    }
    let identifier = identifier.to_ascii_uppercase();
    if command.is_empty() {
        return Err(Refusal::NoCommand);
    }
    if !cwd_exists {
        return Err(Refusal::NoSuchDirectory(cwd.display().to_string()));
    }
    if hosted
        .iter()
        .any(|h| h.identifier == identifier && h.status != AgentStatus::Done)
    {
        return Err(Refusal::AgentAlreadyOn(identifier));
    }
    Ok(Request::StartHost(HostStart {
        identifier,
        cwd: cwd.to_path_buf(),
        command: command.to_vec(),
        organization: organization.map(str::to_string),
    }))
}

/// **Stop a hosted agent** (`linear-tui agent stop`).
///
/// The host of that issue is asked to stop its agent, whatever case names the
/// issue; it is asked with the identifier in upper case. When no hosted agent
/// works on the issue, the user is told so and nothing is sent.
pub fn stop(hosted: &[Hosted], identifier: &str) -> Result<Request, Refusal> {
    let identifier = identifier.to_ascii_uppercase();
    if !hosted.iter().any(|h| h.identifier == identifier) {
        return Err(Refusal::NoHostedAgentOn(identifier));
    }
    Ok(Request::StopHost { identifier })
}

/// **List hosted agents** (`linear-tui agent list`).
///
/// Every agent the host runs, running or exited, in order of their
/// identifiers.
pub fn list(hosted: &[Hosted]) -> Vec<&Hosted> {
    let mut all: Vec<&Hosted> = hosted.iter().collect();
    all.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    all
}

/// What [`handed_off`] did to the issue, and what it asks of Linear.
#[derive(Debug, Clone, PartialEq)]
pub struct PickedUp {
    /// `ENG-42`.
    pub identifier: String,
    /// The changes to send to Linear, in order.
    pub requests: Vec<super::Request>,
    /// Whether the issue was assigned to the user.
    pub assigned: bool,
    /// The issue's state before, by name, or a dash when it had none.
    pub from: String,
    /// The issue's state after; the same name as `from` when it was kept.
    pub to: String,
    /// Whether the state was kept only because its team's states were not
    /// known yet, though the issue had not started.
    pub states_unknown: bool,
    /// The agent linear-tui started, as the user knows it, or `None` when
    /// the settings chose none and the recipe decided.
    pub agent: Option<String>,
    /// The profile folder the agent ran under, as the user reads it, when
    /// one is set.
    pub profile: Option<String>,
}

impl PickedUp {
    /// The line that says what the hand-off did, the same in the TUI and on
    /// the command line: `ENG-42: handed off to Claude Code under
    /// ~/.claude-acme (assigned to me, Todo → In Progress)`.
    pub fn summary(&self) -> String {
        let mut handed = format!("{}: handed off", self.identifier);
        if let Some(agent) = &self.agent {
            handed.push_str(&format!(" to {agent}"));
        }
        if let Some(profile) = &self.profile {
            handed.push_str(&format!(" under {profile}"));
        }
        let mut what = Vec::new();
        if self.assigned {
            what.push("assigned to me".to_string());
        }
        if self.from != self.to {
            what.push(format!("{} → {}", self.from, self.to));
        }
        if self.states_unknown {
            what.push(format!(
                "still {}, as its team's states were not loaded yet",
                self.from
            ));
        }
        match what.is_empty() {
            true => handed,
            false => format!("{handed} ({})", what.join(", ")),
        }
    }
}

/// **A hand-off started.** The command ran, so the issue is picked up.
///
/// An issue with no assignee is assigned to the user; one assigned to
/// someone else stays theirs. An issue in triage, the backlog, or not yet
/// started moves to the first started state of its team's workflow; one
/// already started, completed, or cancelled keeps its state, and so does
/// one whose team's states are not known, which the caller is told so it
/// can say how to finish. Both changes show at once and are asked of
/// Linear. The notes that went into the prompt are cleared; any written
/// since, and notes about anything else, stay.
///
/// What was done comes back as one value, the changes to send to Linear
/// and the words that say what happened, so every caller reports it alike.
/// The words name the agent linear-tui started and, when one is set, the
/// profile folder it ran under, the home directory written as `~`, so a
/// hand-off under the wrong account shows at once. With no agent chosen in
/// the settings, the recipe chose it, so the words name none. A hand-off
/// that changed nothing in Linear still names its agent.
///
/// These rules are judged against the issue as linear-tui holds it when the
/// command has run; it is not read again from Linear first. When linear-tui
/// no longer holds the issue (the user moved to another list while the
/// command ran), nothing in Linear is changed and the caller is told so;
/// the notes that went along are still cleared, since the agent has them.
pub fn handed_off(
    store: &mut Store,
    notes: &mut Notes,
    launch: &Launch,
) -> Result<PickedUp, Refusal> {
    notes.remove_first_about(&launch.identifier, launch.notes);
    let issue = store
        .issue(&launch.issue_id)
        .ok_or(Refusal::IssueNotLoaded)?;
    let unassigned = issue.assignee.is_none();
    let not_started = matches!(
        issue.state.as_ref().and_then(|s| s.state_type),
        Some(StateType::Triage | StateType::Backlog | StateType::Unstarted)
    );
    let from = state_name(issue.state.as_ref());
    let states = store
        .issue_team_id(issue, None)
        .and_then(|team_id| store.team_contexts.get(team_id))
        .map(|context| context.states.as_slice())
        .filter(|states| !states.is_empty());
    let started = states.and_then(|states| {
        states
            .iter()
            .filter(|s| s.state_type == Some(StateType::Started))
            .min_by(|a, b| match (a.position, b.position) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .cloned()
    });
    let states_unknown = not_started && states.is_none();
    let mut requests = Vec::new();
    let mut assigned = false;
    if unassigned && let Ok(request) = issue::assign_to_me(store, &launch.issue_id) {
        requests.push(request.into());
        assigned = true;
    }
    let mut to = from.clone();
    if not_started && let Some(state) = started {
        to = state.name.clone();
        requests.push(issue::set_status(store, &launch.issue_id, state).into());
    }
    let agent = launch.agent.as_ref();
    Ok(PickedUp {
        identifier: launch.identifier.clone(),
        requests,
        assigned,
        from,
        to,
        states_unknown,
        agent: agent.map(|a| a.name.clone()),
        profile: agent
            .and_then(|a| a.profile.as_ref())
            .map(|(_, folder)| folder.shown.clone()),
    })
}

/// A state's name as a person reads it, or a dash for none.
fn state_name(state: Option<&WorkflowState>) -> String {
    state.map_or("—", |s| s.name.as_str()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three agents: one at work on ENG-42, one waiting for an answer on it
    /// (with the identifier in lower case), and one on no issue.
    fn agents() -> Vec<AgentLink> {
        serde_json::from_str(
            r#"[
            {"pane":"w1:p1","agent":"claude","status":"working","issue":"ENG-42"},
            {"pane":"w2:p1","agent":"codex","status":"blocked","issue":"eng-42"},
            {"pane":"w3:p1","agent":"claude","status":"idle"}]"#,
        )
        .unwrap()
    }

    /// A running pane drawn over the whole board takes the keys, as the
    /// board cannot be seen.
    #[test]
    fn a_running_pane_over_the_whole_board_takes_the_keys() {
        assert!(covering_pane_takes_the_keys(true, true, false));
    }

    /// A pane beside the board leaves the keys where they are.
    #[test]
    fn a_pane_beside_the_board_does_not_take_the_keys() {
        assert!(!covering_pane_takes_the_keys(false, true, false));
    }

    /// A pane whose agent has ended does not take the keys, even over the
    /// whole board.
    #[test]
    fn a_pane_whose_agent_has_ended_does_not_take_the_keys() {
        assert!(!covering_pane_takes_the_keys(true, false, false));
    }

    /// After the control channel acted, a pane that came to cover the board
    /// waits for the person: it does not take the keys.
    #[test]
    fn a_covering_pane_waits_for_the_person_after_the_control_channel_acted() {
        assert!(!covering_pane_takes_the_keys(true, true, true));
    }

    /// Reading the screen is never refused, whoever has the keys.
    #[test]
    fn reading_the_screen_is_never_refused() {
        assert!(drive(false, true, None).is_ok());
        assert!(drive(false, false, None).is_ok());
    }

    /// While a pane has the keys, a command that acts is refused: a person
    /// is using the agent's terminal.
    #[test]
    fn a_command_that_acts_is_refused_while_a_pane_has_the_keys() {
        assert_eq!(drive(true, true, None), Err(Refusal::PersonAtThePane));
    }

    /// While the board has the keys, a command that acts is carried out.
    #[test]
    fn a_command_that_acts_is_carried_out_while_the_board_has_the_keys() {
        assert!(drive(true, false, None).is_ok());
    }

    /// A command that acts starts with no chord: a `g` the person typed does
    /// not take its keys.
    #[test]
    fn a_command_that_acts_does_not_finish_the_persons_chord() {
        assert_eq!(drive(true, false, Some('g')).unwrap().start, None);
    }

    /// When a command that acts ends, the person's chord is pending again
    /// as it was.
    #[test]
    fn the_persons_chord_is_theirs_again_when_a_command_ends() {
        assert_eq!(drive(true, false, Some('g')).unwrap().after, Some('g'));
    }

    /// A chord a command began ends with it: the person's next key is read
    /// on its own.
    #[test]
    fn a_chord_a_command_began_ends_with_it() {
        assert_eq!(drive(true, false, None).unwrap().after, None);
    }

    /// Reading the screen leaves the chord as it is.
    #[test]
    fn reading_the_screen_leaves_the_chord_as_it_is() {
        assert_eq!(
            drive(false, false, Some('g')),
            Ok(Turn {
                start: Some('g'),
                after: Some('g'),
            })
        );
    }

    /// Of two agents on one issue, the one waiting for the user is shown.
    #[test]
    fn the_agent_waiting_for_you_is_shown_before_the_one_at_work() {
        assert_eq!(agent_for(&agents(), "ENG-42").unwrap().pane, "w2:p1");
    }

    /// An issue no agent names has no agent.
    #[test]
    fn an_issue_nobody_works_on_has_no_agent() {
        assert!(agent_for(&agents(), "ENG-7").is_none());
    }

    /// Jumping asks herdr to focus the pane of the agent shown.
    #[test]
    fn jumping_focuses_that_agents_pane() {
        assert_eq!(
            jump(&agents(), &[], None, true, "ENG-42", true, None, false),
            Ok(Request::Focus {
                pane: "w2:p1".into()
            })
        );
    }

    /// With no agent on the issue, the user is told so and nothing is sent.
    #[test]
    fn jumping_to_an_issue_nobody_works_on_says_so() {
        assert_eq!(
            jump(&agents(), &[], None, true, "ENG-7", true, None, false),
            Err(Refusal::NoAgentOn("ENG-7".into()))
        );
    }

    /// Outside herdr and without a show command, the user is told which
    /// setting to add.
    #[test]
    fn jumping_needs_herdr_or_a_show_command() {
        assert_eq!(
            jump(&agents(), &[], None, true, "ENG-42", false, None, false),
            Err(Refusal::NoShowCommand)
        );
    }

    /// Outside herdr, the user's show command is told the issue and the
    /// pane of the agent shown.
    #[test]
    fn outside_herdr_the_show_command_reaches_the_agent() {
        assert_eq!(
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-42",
                false,
                Some("dock"),
                false
            ),
            Ok(Request::Show(Show {
                command: "dock".into(),
                identifier: "ENG-42".into(),
                pane: "w2:p1".into(),
            }))
        );
    }

    /// Inside herdr, herdr is asked even when a show command is set.
    #[test]
    fn inside_herdr_herdr_reaches_the_agent() {
        assert!(matches!(
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-42",
                true,
                Some("dock"),
                false
            ),
            Ok(Request::Focus { .. })
        ));
    }

    /// With a show command but no agent on the issue, the user is told so.
    #[test]
    fn the_show_command_is_not_run_for_an_issue_nobody_works_on() {
        assert_eq!(
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-7",
                false,
                Some("dock"),
                false
            ),
            Err(Refusal::NoAgentOn("ENG-7".into()))
        );
    }

    // --------------------------------------------------------- hand off

    use crate::core::entity::{
        Issue, IssueId, Note, Notes, StateType, Subject, TeamId, User, UserId, WorkflowState,
    };
    use crate::core::store::{IssueSource, TeamContext};
    use crate::core::usecase::{self, issue};

    /// ENG-42, unassigned and in Todo, in a team whose states are Triage,
    /// Todo, In Progress, In Review, and Done; the user is known.
    fn store_with_eng_42() -> Store {
        let issue: Issue = serde_json::from_str(
            r#"{"id":"i42","identifier":"ENG-42","title":"Checkout fails on empty cart",
                "url":"https://linear.app/acme/issue/ENG-42","branchName":"me/eng-42-checkout",
                "team":{"id":"t"},
                "state":{"id":"todo","name":"Todo","type":"unstarted","position":1}}"#,
        )
        .unwrap();
        let states: Vec<WorkflowState> = serde_json::from_str(
            r#"[{"id":"triage","name":"Triage","type":"triage","position":0},
                {"id":"todo","name":"Todo","type":"unstarted","position":1},
                {"id":"progress","name":"In Progress","type":"started","position":2},
                {"id":"review","name":"In Review","type":"started","position":3},
                {"id":"done","name":"Done","type":"completed","position":4}]"#,
        )
        .unwrap();
        let me: User = serde_json::from_str(r#"{"id":"me","name":"Me"}"#).unwrap();
        let mut store = Store::default();
        store.issues[IssueSource::Team].items = vec![issue];
        store.team_contexts.insert(
            TeamId::from("t"),
            TeamContext {
                states,
                members: vec![me],
            },
        );
        store.viewer_id = Some(UserId::from("me"));
        store
    }

    fn eng_42() -> IssueId {
        IssueId::from("i42")
    }

    /// A note about `identifier`, or about the view when `None`.
    fn note(identifier: Option<&str>, body: &str) -> Note {
        Note {
            about: identifier.map(|identifier| Subject {
                identifier: identifier.into(),
                title: "t".into(),
            }),
            body: body.into(),
        }
    }

    fn notes(list: &[(Option<&str>, &str)]) -> Notes {
        let mut notes = Notes::default();
        for (identifier, body) in list {
            notes.push(note(*identifier, body));
        }
        notes
    }

    /// The `Launch` handing ENG-42 off with the command `run` asks for.
    fn launch(store: &Store, notes: &Notes) -> Launch {
        match hand_off(
            store,
            &[],
            notes,
            &eng_42(),
            Some("run"),
            &Chosen::default(),
        ) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    /// Handing off asks for the configured command to be run, with the
    /// issue's identifier, title, URL, and branch.
    #[test]
    fn handing_off_asks_for_the_configured_command() {
        let launch = launch(&store_with_eng_42(), &Notes::default());
        assert_eq!(launch.command, "run");
        assert_eq!(launch.issue_id, eng_42());
        assert_eq!(launch.identifier, "ENG-42");
        assert_eq!(launch.title, "Checkout fails on empty cart");
        assert_eq!(launch.url, "https://linear.app/acme/issue/ENG-42");
        assert_eq!(launch.branch, "me/eng-42-checkout");
    }

    /// With no command configured, the user is told which setting to add.
    #[test]
    fn handing_off_without_a_command_says_which_setting_to_add() {
        let store = store_with_eng_42();
        assert_eq!(
            hand_off(
                &store,
                &[],
                &Notes::default(),
                &eng_42(),
                None,
                &Chosen::default()
            ),
            Err(Refusal::NoHandoffCommand)
        );
    }

    /// A hand-off with `chosen`, of ENG-42 with the command `run`.
    fn hand_off_with(chosen: &Chosen) -> Result<Request, Refusal> {
        hand_off(
            &store_with_eng_42(),
            &[],
            &Notes::default(),
            &eng_42(),
            Some("run"),
            chosen,
        )
    }

    /// The agent a hand-off with `chosen` starts.
    fn started_by(chosen: &Chosen) -> Option<AgentStart> {
        match hand_off_with(chosen) {
            Ok(Request::Launch(launch)) => launch.agent,
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    /// A profile folder at `path`, shown as written.
    fn folder(path: &str) -> ProfileFolder {
        ProfileFolder {
            path: PathBuf::from(path),
            shown: path.into(),
        }
    }

    /// With no agent chosen, the launch names none, and the user's command
    /// is all there is.
    #[test]
    fn with_no_agent_chosen_the_launch_names_none() {
        assert_eq!(started_by(&Chosen::default()), None);
    }

    /// A chosen agent starts with its program and its words.
    #[test]
    fn a_chosen_agent_starts_with_its_words() {
        let chosen = Chosen {
            harness: Some("goose"),
            ..Chosen::default()
        };
        assert_eq!(
            started_by(&chosen),
            Some(AgentStart {
                name: "Goose".into(),
                command: words(&["goose", "run", "-s", "-t"]),
                profile: None,
            })
        );
    }

    /// A custom agent starts with the words of its command.
    #[test]
    fn a_custom_agent_starts_with_its_command() {
        let chosen = Chosen {
            harness: Some("custom"),
            command: Some("mytool --chat"),
            ..Chosen::default()
        };
        assert_eq!(
            started_by(&chosen),
            Some(AgentStart {
                name: "mytool".into(),
                command: words(&["mytool", "--chat"]),
                profile: None,
            })
        );
    }

    /// A custom agent with no command, or a blank one, is refused.
    #[test]
    fn a_custom_agent_without_a_command_is_refused() {
        for command in [None, Some(""), Some("   ")] {
            let chosen = Chosen {
                harness: Some("custom"),
                command,
                ..Chosen::default()
            };
            assert_eq!(
                hand_off_with(&chosen),
                Err(Refusal::NoHarnessCommand),
                "{command:?}"
            );
        }
    }

    /// The missing command is the refusal, whatever the profile: the profile
    /// of a custom agent is not looked at first.
    #[test]
    fn a_custom_agent_with_no_command_is_refused_before_its_profile() {
        let p = folder("/p");
        let chosen = Chosen {
            harness: Some("custom"),
            command: None,
            profile: Some(&p),
        };
        assert_eq!(hand_off_with(&chosen), Err(Refusal::NoHarnessCommand));
    }

    /// The custom command is for `custom` alone.
    #[test]
    fn a_custom_command_is_ignored_for_another_agent() {
        let chosen = Chosen {
            harness: Some("pi"),
            command: Some("mytool"),
            ..Chosen::default()
        };
        assert_eq!(
            started_by(&chosen),
            Some(AgentStart {
                name: "pi".into(),
                command: words(&["pi"]),
                profile: None,
            })
        );
    }

    /// A profile folder goes in the variable the agent reads it from.
    #[test]
    fn a_profile_goes_in_the_agents_own_variable() {
        let p = folder("/p");
        for (id, var) in [("claude", "CLAUDE_CONFIG_DIR"), ("codex", "CODEX_HOME")] {
            let chosen = Chosen {
                harness: Some(id),
                profile: Some(&p),
                ..Chosen::default()
            };
            let start = started_by(&chosen).unwrap();
            assert_eq!(start.profile, Some((var, p.clone())), "{id}");
        }
    }

    /// A profile folder says nothing without an agent to read it.
    #[test]
    fn a_profile_without_an_agent_is_refused() {
        let p = folder("/p");
        let chosen = Chosen {
            profile: Some(&p),
            ..Chosen::default()
        };
        assert_eq!(hand_off_with(&chosen), Err(Refusal::ProfileNeedsHarness));
    }

    /// An agent with no profile variable cannot be given a profile folder.
    #[test]
    fn a_profile_for_an_agent_with_no_variable_is_refused() {
        let p = folder("/p");
        let droid = Chosen {
            harness: Some("droid"),
            profile: Some(&p),
            ..Chosen::default()
        };
        assert_eq!(
            hand_off_with(&droid),
            Err(Refusal::NoProfileFor("Droid".into()))
        );
        let custom = Chosen {
            harness: Some("custom"),
            command: Some("mytool"),
            profile: Some(&p),
        };
        assert_eq!(
            hand_off_with(&custom),
            Err(Refusal::NoProfileFor("A custom agent".into()))
        );
    }

    /// The refusals about the agent come after the others: with no hand-off
    /// command, that is what the user is told.
    #[test]
    fn the_agent_is_judged_after_the_hand_off_command() {
        let chosen = Chosen {
            harness: Some("custom"),
            ..Chosen::default()
        };
        assert_eq!(
            hand_off(
                &store_with_eng_42(),
                &[],
                &Notes::default(),
                &eng_42(),
                None,
                &chosen
            ),
            Err(Refusal::NoHandoffCommand)
        );
    }

    /// An issue an agent already works on is not handed off again; the user
    /// is pointed to that agent.
    #[test]
    fn handing_off_an_issue_an_agent_works_on_points_to_that_agent() {
        let store = store_with_eng_42();
        let agents: Vec<AgentLink> = serde_json::from_str(
            r#"[{"pane":"w1:p1","agent":"claude","status":"working","issue":"eng-42"}]"#,
        )
        .unwrap();
        assert_eq!(
            hand_off(
                &store,
                &agents,
                &Notes::default(),
                &eng_42(),
                Some("run"),
                &Chosen::default()
            ),
            Err(Refusal::AgentAlreadyOn("ENG-42".into()))
        );
    }

    /// Until Linear has said who the user is, nothing is handed off.
    #[test]
    fn handing_off_waits_until_the_user_is_known() {
        let mut store = store_with_eng_42();
        store.viewer_id = None;
        assert_eq!(
            hand_off(
                &store,
                &[],
                &Notes::default(),
                &eng_42(),
                Some("run"),
                &Chosen::default()
            ),
            Err(Refusal::ViewerNotLoaded)
        );
    }

    /// The prompt names the issue and carries every note about it, a note
    /// of several lines kept inside its list item; notes about other issues
    /// or the view stay behind.
    #[test]
    fn the_prompt_names_the_issue_and_carries_its_notes() {
        let notes = notes(&[
            (Some("ENG-7"), "unrelated"),
            (
                Some("eng-42"),
                "reproduce with an expired coupon first\nthen fix",
            ),
            (None, "the view"),
        ]);
        let launch = launch(&store_with_eng_42(), &notes);
        assert_eq!(
            launch.prompt,
            "Work on ENG-42: Checkout fails on empty cart\n\
             https://linear.app/acme/issue/ENG-42\n\
             \n\
             My notes:\n\
             \n\
             - reproduce with an expired coupon first\n  then fix\n\
             \n\
             (`linear-tui issue show ENG-42` has the description and the comments.)"
        );
        assert_eq!(launch.notes, 1);
        assert!(!launch.prompt.contains("unrelated"));
        assert!(!launch.prompt.contains("the view"));
    }

    /// Without notes about the issue, the prompt has no notes section.
    #[test]
    fn the_prompt_of_an_issue_without_notes_has_no_notes_section() {
        let launch = launch(&store_with_eng_42(), &Notes::default());
        assert_eq!(
            launch.prompt,
            "Work on ENG-42: Checkout fails on empty cart\n\
                 https://linear.app/acme/issue/ENG-42\n\
                 \n\
                 (`linear-tui issue show ENG-42` has the description and the comments.)"
        );
        assert_eq!(launch.notes, 0);
    }

    /// An issue Linear gave no branch or URL for is still handed off, with
    /// both empty and no URL line in the prompt.
    #[test]
    fn an_issue_without_a_branch_or_url_still_hands_off() {
        let mut store = store_with_eng_42();
        store.patch_issue(&eng_42(), |i| {
            i.branch_name = None;
            i.url = None;
        });
        let launch = launch(&store, &Notes::default());
        assert_eq!(launch.branch, "");
        assert_eq!(launch.url, "");
        assert!(launch.prompt.starts_with(
            "Work on ENG-42: Checkout fails on empty cart\n\n(`linear-tui issue show ENG-42`"
        ));
    }

    /// Asking for the command changes nothing: the issue and the notes stay
    /// as they were until the command has run.
    #[test]
    fn handing_off_changes_nothing_by_itself() {
        let store = store_with_eng_42();
        let before = format!("{:?}", store.issue(&eng_42()));
        let notes = notes(&[(Some("ENG-42"), "a")]);
        launch(&store, &notes);
        assert_eq!(format!("{:?}", store.issue(&eng_42())), before);
        assert_eq!(notes.len(), 1);
    }

    /// What `handed_off` did, after handing ENG-42 off in `store`.
    fn picked_up(store: &mut Store, notes: &mut Notes) -> PickedUp {
        let launch = launch(store, notes);
        handed_off(store, notes, &launch).unwrap()
    }

    /// The requests `handed_off` returns, after handing ENG-42 off in `store`.
    fn hand_off_and_start(store: &mut Store, notes: &mut Notes) -> Vec<usecase::Request> {
        picked_up(store, notes).requests
    }

    /// Once the command has run, the issue is assigned to the user and moves
    /// to In Progress, at once and in Linear.
    #[test]
    fn a_handed_off_issue_is_assigned_to_me_and_started() {
        let mut store = store_with_eng_42();
        let requests = hand_off_and_start(&mut store, &mut Notes::default());
        assert_eq!(
            requests,
            vec![
                issue::Request::SetAssignee {
                    issue_id: eng_42(),
                    assignee_id: Some("me".into())
                }
                .into(),
                issue::Request::SetStatus {
                    issue_id: eng_42(),
                    state_id: "progress".into()
                }
                .into(),
            ]
        );
        let issue = store.issue(&eng_42()).unwrap();
        assert_eq!(issue.assignee.as_ref().unwrap().name, "Me");
        assert_eq!(issue.state.as_ref().unwrap().name, "In Progress");
    }

    /// The issue moves to the started state that comes first in its team's
    /// workflow.
    #[test]
    fn the_first_started_state_is_the_one_it_moves_to() {
        let mut store = store_with_eng_42();
        let states = &mut store
            .team_contexts
            .get_mut(&TeamId::from("t"))
            .unwrap()
            .states;
        states
            .iter_mut()
            .find(|s| s.name == "In Review")
            .unwrap()
            .position = Some(1.5);
        hand_off_and_start(&mut store, &mut Notes::default());
        let issue = store.issue(&eng_42()).unwrap();
        assert_eq!(issue.state.as_ref().unwrap().name, "In Review");
    }

    /// An issue assigned to someone else stays theirs.
    #[test]
    fn an_issue_assigned_to_someone_else_stays_theirs() {
        let mut store = store_with_eng_42();
        let them: User = serde_json::from_str(r#"{"id":"them","name":"Them"}"#).unwrap();
        store.patch_issue(&eng_42(), |i| i.assignee = Some(them.clone()));
        let requests = hand_off_and_start(&mut store, &mut Notes::default());
        assert!(!requests.iter().any(|r| matches!(
            r,
            usecase::Request::Issue(issue::Request::SetAssignee { .. })
        )));
        let issue = store.issue(&eng_42()).unwrap();
        assert_eq!(issue.assignee.as_ref().unwrap().name, "Them");
    }

    /// An issue already started, completed, or cancelled keeps its state.
    #[test]
    fn an_issue_already_under_way_keeps_its_state() {
        for state_type in [
            StateType::Started,
            StateType::Completed,
            StateType::Cancelled,
        ] {
            let mut store = store_with_eng_42();
            store.patch_issue(&eng_42(), |i| {
                i.state.as_mut().unwrap().state_type = Some(state_type)
            });
            let requests = hand_off_and_start(&mut store, &mut Notes::default());
            assert!(
                !requests.iter().any(|r| matches!(
                    r,
                    usecase::Request::Issue(issue::Request::SetStatus { .. })
                )),
                "{state_type:?}"
            );
            let issue = store.issue(&eng_42()).unwrap();
            assert_eq!(issue.state.as_ref().unwrap().name, "Todo");
        }
    }

    /// What was done comes back as one value: assigned, the state moved
    /// from and to, and the words that say so.
    #[test]
    fn what_a_hand_off_did_comes_back_as_one_value() {
        let mut store = store_with_eng_42();
        let done = picked_up(&mut store, &mut Notes::default());
        assert!(done.assigned);
        assert_eq!(
            (done.from.as_str(), done.to.as_str()),
            ("Todo", "In Progress")
        );
        assert!(!done.states_unknown);
        assert_eq!(
            done.summary(),
            "ENG-42: handed off (assigned to me, Todo → In Progress)"
        );
    }

    /// An issue already assigned and under way is handed off with nothing
    /// changed, and the words say only that.
    #[test]
    fn a_hand_off_that_changed_nothing_says_only_handed_off() {
        let mut store = store_with_eng_42();
        let them: User = serde_json::from_str(r#"{"id":"them","name":"Them"}"#).unwrap();
        store.patch_issue(&eng_42(), |i| {
            i.assignee = Some(them.clone());
            i.state.as_mut().unwrap().state_type = Some(StateType::Started);
        });
        let done = picked_up(&mut store, &mut Notes::default());
        assert!(done.requests.is_empty());
        assert_eq!(done.from, done.to);
        assert_eq!(done.summary(), "ENG-42: handed off");
    }

    /// When the issue's team's states are not known, the issue keeps its
    /// state, and is still assigned.
    #[test]
    fn an_issue_whose_teams_states_are_unknown_keeps_its_state() {
        let mut store = store_with_eng_42();
        let members = store
            .team_contexts
            .remove(&TeamId::from("t"))
            .unwrap()
            .members;
        store.team_contexts.insert(
            TeamId::from("other"),
            TeamContext {
                states: Vec::new(),
                members,
            },
        );
        let requests = hand_off_and_start(&mut store, &mut Notes::default());
        assert_eq!(
            requests,
            vec![
                issue::Request::SetAssignee {
                    issue_id: eng_42(),
                    assignee_id: Some("me".into())
                }
                .into()
            ]
        );
    }

    /// When the state was kept only because the team's states are not
    /// known, the caller is told so, in the words too.
    #[test]
    fn a_state_kept_for_want_of_the_teams_states_is_reported() {
        let mut store = store_with_eng_42();
        store.team_contexts.clear();
        let done = picked_up(&mut store, &mut Notes::default());
        assert!(done.states_unknown);
        assert_eq!(done.from, "Todo");
        assert_eq!(done.to, "Todo");
        assert_eq!(
            done.summary(),
            "ENG-42: handed off (assigned to me, still Todo, as its team's states were \
             not loaded yet)"
        );
    }

    /// An issue already under way that keeps its state is not reported as
    /// waiting for its team's states, known or not.
    #[test]
    fn a_started_issue_is_not_reported_as_waiting_for_states() {
        let mut store = store_with_eng_42();
        store.team_contexts.clear();
        store.patch_issue(&eng_42(), |i| {
            i.state.as_mut().unwrap().state_type = Some(StateType::Started)
        });
        assert!(!picked_up(&mut store, &mut Notes::default()).states_unknown);
    }

    /// What `handed_off` did, after handing ENG-42 off with `chosen`.
    fn picked_up_with(chosen: &Chosen) -> PickedUp {
        let mut store = store_with_eng_42();
        let launch = match hand_off_with(chosen) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        };
        handed_off(&mut store, &mut Notes::default(), &launch).unwrap()
    }

    /// An agent in the table is named as the table names it.
    #[test]
    fn a_chosen_agent_is_named_as_the_table_names_it() {
        let chosen = Chosen {
            harness: Some("claude"),
            ..Chosen::default()
        };
        assert_eq!(started_by(&chosen).unwrap().name, "Claude Code");
    }

    /// A custom agent is named by the first word of its command, as written.
    #[test]
    fn a_custom_agent_is_named_by_its_first_word() {
        let chosen = Chosen {
            harness: Some("custom"),
            command: Some("  /opt/bin/mytool-chat --title x"),
            ..Chosen::default()
        };
        assert_eq!(started_by(&chosen).unwrap().name, "/opt/bin/mytool-chat");
    }

    /// The words name the agent linear-tui started and the profile folder it
    /// ran under, as the user reads it.
    #[test]
    fn the_words_name_the_agent_and_its_profile_folder() {
        let p = ProfileFolder {
            path: PathBuf::from("/home/me/.claude-acme"),
            shown: "~/.claude-acme".into(),
        };
        let done = picked_up_with(&Chosen {
            harness: Some("claude"),
            profile: Some(&p),
            ..Chosen::default()
        });
        assert_eq!(done.agent.as_deref(), Some("Claude Code"));
        assert_eq!(done.profile.as_deref(), Some("~/.claude-acme"));
        assert_eq!(
            done.summary(),
            "ENG-42: handed off to Claude Code under ~/.claude-acme (assigned to me, \
             Todo → In Progress)"
        );
    }

    /// With no profile folder set, the words name the agent alone.
    #[test]
    fn without_a_profile_folder_the_words_name_the_agent_alone() {
        let done = picked_up_with(&Chosen {
            harness: Some("custom"),
            command: Some("mytool --chat"),
            ..Chosen::default()
        });
        assert_eq!(done.profile, None);
        assert_eq!(
            done.summary(),
            "ENG-42: handed off to mytool (assigned to me, Todo → In Progress)"
        );
    }

    /// With no agent chosen in the settings, the recipe chose it, so the
    /// words name none.
    #[test]
    fn with_no_agent_chosen_the_words_name_none() {
        let done = picked_up_with(&Chosen::default());
        assert_eq!(
            done.summary(),
            "ENG-42: handed off (assigned to me, Todo → In Progress)"
        );
        assert_eq!((done.agent, done.profile), (None, None));
    }

    /// A hand-off that changed nothing in Linear still names its agent.
    #[test]
    fn a_hand_off_that_changed_nothing_still_names_its_agent() {
        let mut store = store_with_eng_42();
        let them: User = serde_json::from_str(r#"{"id":"them","name":"Them"}"#).unwrap();
        store.patch_issue(&eng_42(), |i| {
            i.assignee = Some(them.clone());
            i.state.as_mut().unwrap().state_type = Some(StateType::Started);
        });
        let chosen = Chosen {
            harness: Some("codex"),
            ..Chosen::default()
        };
        let launch = match hand_off(
            &store,
            &[],
            &Notes::default(),
            &eng_42(),
            Some("run"),
            &chosen,
        ) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        };
        let done = handed_off(&mut store, &mut Notes::default(), &launch).unwrap();
        assert_eq!(done.summary(), "ENG-42: handed off to Codex");
    }

    /// Only the notes that went into the prompt are cleared; notes about
    /// other issues, the view, and one written since stay.
    #[test]
    fn only_the_notes_that_went_along_are_cleared() {
        let mut store = store_with_eng_42();
        let mut notes = notes(&[
            (Some("ENG-42"), "a"),
            (Some("ENG-7"), "b"),
            (None, "c"),
            (Some("ENG-42"), "d"),
        ]);
        let launch = Launch {
            notes: 1,
            ..launch(&store, &notes)
        };
        handed_off(&mut store, &mut notes, &launch).unwrap();
        let left: Vec<&str> = notes.iter().map(|n| n.body.as_str()).collect();
        assert_eq!(left, ["b", "c", "d"]);
    }

    /// An issue linear-tui does not hold is not handed off.
    #[test]
    fn handing_off_an_issue_not_loaded_is_refused() {
        let store = store_with_eng_42();
        assert_eq!(
            hand_off(
                &store,
                &[],
                &Notes::default(),
                &IssueId::from("elsewhere"),
                Some("run"),
                &Chosen::default()
            ),
            Err(Refusal::IssueNotLoaded)
        );
    }

    /// When linear-tui no longer holds the issue once the command has run,
    /// nothing in Linear changes and the caller is told; the notes that went
    /// along are cleared all the same.
    #[test]
    fn an_issue_no_longer_held_is_left_alone_and_the_caller_told() {
        let mut store = store_with_eng_42();
        let mut notes = notes(&[(Some("ENG-42"), "a")]);
        let launch = launch(&store, &notes);
        store.issues[IssueSource::Team].items.clear();
        assert_eq!(
            handed_off(&mut store, &mut notes, &launch),
            Err(Refusal::IssueNotLoaded)
        );
        assert!(notes.is_empty());
    }

    /// Two notes about the issue both go into the prompt, in the order
    /// written.
    #[test]
    fn the_prompt_carries_every_note_about_the_issue() {
        let notes = notes(&[
            (Some("ENG-42"), "reproduce with an expired coupon first"),
            (Some("ENG-42"), "check the webhook too"),
        ]);
        let launch = launch(&store_with_eng_42(), &notes);
        assert_eq!(
            launch.prompt,
            "Work on ENG-42: Checkout fails on empty cart\n\
             https://linear.app/acme/issue/ENG-42\n\
             \n\
             My notes:\n\
             \n\
             - reproduce with an expired coupon first\n\
             - check the webhook too\n\
             \n\
             (`linear-tui issue show ENG-42` has the description and the comments.)"
        );
        assert_eq!(launch.notes, 2);
    }

    // ----------------------------------------------------- hosted agents

    use crate::core::entity::{AgentSource, AgentStatus, HostStart, Hosted};
    use std::path::{Path, PathBuf};

    fn hosted(identifier: &str, status: AgentStatus) -> Hosted {
        Hosted {
            identifier: identifier.into(),
            organization: Some("acme".into()),
            command: vec!["/usr/bin/claude".into()],
            cwd: PathBuf::from("/work"),
            status,
            title: String::new(),
            showable: true,
        }
    }

    fn claude() -> Vec<String> {
        vec!["claude".into()]
    }

    /// A start is asked of the host with the identifier in upper case.
    #[test]
    fn an_identifier_is_folded_to_upper_case() {
        assert_eq!(
            start(
                &[],
                "eng-42",
                Path::new("/work"),
                true,
                &claude(),
                Some("org")
            ),
            Ok(Request::StartHost(HostStart {
                identifier: "ENG-42".into(),
                cwd: PathBuf::from("/work"),
                command: claude(),
                organization: Some("org".into()),
            }))
        );
    }

    /// A name that does not read as an issue identifier is refused.
    #[test]
    fn a_start_needs_an_issue_identifier() {
        assert_eq!(
            start(&[], "../x", Path::new("/work"), true, &claude(), None),
            Err(Refusal::NotAnIdentifier("../x".into()))
        );
    }

    /// The directory the agent starts in must exist.
    #[test]
    fn a_start_needs_a_directory_that_exists() {
        assert_eq!(
            start(&[], "ENG-42", Path::new("/nope"), false, &claude(), None),
            Err(Refusal::NoSuchDirectory("/nope".into()))
        );
    }

    /// An agent needs a command.
    #[test]
    fn a_start_needs_a_command() {
        assert_eq!(
            start(&[], "ENG-42", Path::new("/work"), true, &[], None),
            Err(Refusal::NoCommand)
        );
    }

    /// One agent per issue: a second start is refused and names `g w`.
    #[test]
    fn a_second_agent_on_an_issue_is_refused() {
        let running = [hosted("ENG-42", AgentStatus::Working)];
        let refusal = start(
            &running,
            "eng-42",
            Path::new("/work"),
            true,
            &claude(),
            None,
        )
        .unwrap_err();
        assert_eq!(refusal, Refusal::AgentAlreadyOn("ENG-42".into()));
        assert!(refusal.to_string().contains("`g w`"));
    }

    /// An agent that has exited is replaced by a new start.
    #[test]
    fn an_exited_agent_is_replaced() {
        let exited = [hosted("ENG-42", AgentStatus::Done)];
        assert!(matches!(
            start(&exited, "ENG-42", Path::new("/work"), true, &claude(), None),
            Ok(Request::StartHost(_))
        ));
    }

    /// Stopping asks the host of that issue, whatever case names it.
    #[test]
    fn stopping_asks_that_issues_host() {
        let running = [hosted("ENG-42", AgentStatus::Working)];
        assert_eq!(
            stop(&running, "eng-42"),
            Ok(Request::StopHost {
                identifier: "ENG-42".into()
            })
        );
    }

    /// With no hosted agent on the issue, the user is told so.
    #[test]
    fn stopping_an_issue_nobody_hosts_says_so() {
        let running = [hosted("ENG-42", AgentStatus::Working)];
        assert_eq!(
            stop(&running, "ENG-7"),
            Err(Refusal::NoHostedAgentOn("ENG-7".into()))
        );
    }

    /// Hosted agents list in order of their identifiers.
    #[test]
    fn hosted_agents_list_by_identifier() {
        let all = [
            hosted("ENG-9", AgentStatus::Idle),
            hosted("ABC-1", AgentStatus::Working),
            hosted("ENG-10", AgentStatus::Done),
        ];
        let listed: Vec<&str> = list(&all).iter().map(|h| h.identifier.as_str()).collect();
        assert_eq!(listed, ["ABC-1", "ENG-10", "ENG-9"]);
    }

    /// A running hosted agent is the one shown, before any other on the issue.
    #[test]
    fn a_running_hosted_agent_shows_before_any_other() {
        let mut links = agents();
        links[1].status = AgentStatus::Blocked;
        links.push(hosted("ENG-42", AgentStatus::Working).link());
        assert_eq!(
            agent_for(&links, "ENG-42").unwrap().source,
            AgentSource::Host
        );
    }

    /// A hosted agent that has exited does not stop a hand-off.
    #[test]
    fn an_exited_hosted_agent_does_not_stop_a_hand_off() {
        let exited = vec![hosted("ENG-42", AgentStatus::Done).link()];
        assert!(
            hand_off(
                &store_with_eng_42(),
                &exited,
                &Notes::default(),
                &eng_42(),
                Some("run"),
                &Chosen::default(),
            )
            .is_ok()
        );
    }

    // ------------------------------------------------- hosted rows, panes

    /// Rows show only the hosted agents of the organisation on screen.
    #[test]
    fn rows_show_only_hosts_of_the_organisation_on_screen() {
        let mut other = hosted("ENG-7", AgentStatus::Working);
        other.organization = Some("other".into());
        let all = [hosted("ENG-42", AgentStatus::Working), other];
        let rows = hosted_rows(&all, Some("acme"));
        assert_eq!(rows.links.len(), 1);
        assert_eq!(rows.hosted.len(), 1);
        assert_eq!(rows.hosted[0].identifier, "ENG-42");
    }

    /// A hosted agent that has exited marks its row as done while its last
    /// screen is kept, and is kept for `g w`.
    #[test]
    fn an_exited_hosted_agent_marks_its_row_done_and_is_kept_for_g_w() {
        let rows = hosted_rows(&[hosted("ENG-42", AgentStatus::Done)], Some("acme"));
        assert_eq!(rows.links.len(), 1);
        assert_eq!(rows.links[0].status, AgentStatus::Done);
        assert_eq!(rows.links[0].issue.as_deref(), Some("ENG-42"));
        assert_eq!(rows.hosted.len(), 1);
    }

    /// A running hosted agent marks its row as any agent does.
    #[test]
    fn a_running_hosted_agent_marks_its_row() {
        let rows = hosted_rows(&[hosted("ENG-42", AgentStatus::Working)], Some("acme"));
        assert_eq!(rows.links[0].source, AgentSource::Host);
        assert_eq!(rows.links[0].issue.as_deref(), Some("ENG-42"));
    }

    /// `g w` on an issue a hosted agent runs on opens its pane.
    #[test]
    fn g_w_on_a_running_hosted_agent_opens_its_pane() {
        let h = hosted("ENG-42", AgentStatus::Working);
        assert_eq!(
            jump(&[], &[h], None, true, "eng-42", false, None, false),
            Ok(Request::OpenPane {
                identifier: "ENG-42".into()
            })
        );
    }

    /// An agent that has exited is still shown while its last screen is kept.
    #[test]
    fn g_w_on_an_exited_hosted_agent_still_opens_its_pane() {
        let h = hosted("ENG-42", AgentStatus::Done);
        assert_eq!(
            jump(&[], &[h], None, true, "ENG-42", false, None, false),
            Ok(Request::OpenPane {
                identifier: "ENG-42".into()
            })
        );
    }

    /// `g w` on the issue the pane shows closes the pane.
    #[test]
    fn g_w_on_the_issue_the_pane_shows_closes_it() {
        let h = hosted("ENG-42", AgentStatus::Working);
        assert_eq!(
            jump(
                &[],
                &[h],
                Some("ENG-42"),
                true,
                "eng-42",
                false,
                None,
                false
            ),
            Ok(Request::ClosePane)
        );
    }

    /// The pane closes even when its host has gone.
    #[test]
    fn g_w_closes_a_pane_whose_host_has_gone() {
        assert_eq!(
            jump(&[], &[], Some("ENG-42"), true, "ENG-42", false, None, false),
            Ok(Request::ClosePane)
        );
    }

    /// `g w` on another hosted agent swaps the pane to it.
    #[test]
    fn g_w_on_another_hosted_agent_swaps_the_pane() {
        let h = hosted("ENG-42", AgentStatus::Working);
        assert_eq!(
            jump(
                &[],
                &[h],
                Some("ENG-51"),
                true,
                "ENG-42",
                false,
                None,
                false
            ),
            Ok(Request::OpenPane {
                identifier: "ENG-42".into()
            })
        );
    }

    /// An agent started by another version is not shown: it runs on, and the user is told to restart it.
    #[test]
    fn a_hosted_agent_of_another_version_is_refused_and_runs_on() {
        let mut h = hosted("ENG-42", AgentStatus::Working);
        h.showable = false;
        let refusal = jump(&[], &[h], None, true, "ENG-42", false, None, false).unwrap_err();
        assert_eq!(refusal, Refusal::NotShowable("ENG-42".into()));
        assert_eq!(
            refusal.to_string(),
            "ENG-42's agent runs on, but was started by another version of linear-tui: \
             stop it and start it again to show it here"
        );
    }

    /// A build without the embedded terminal says how to get one with it.
    #[test]
    fn a_build_without_the_embedded_terminal_says_so() {
        let h = hosted("ENG-42", AgentStatus::Working);
        let refusal = jump(&[], &[h], None, false, "ENG-42", false, None, false).unwrap_err();
        assert_eq!(refusal, Refusal::NoEmbeddedTerminal);
        assert_eq!(
            refusal.to_string(),
            "this build has no embedded terminal (install a release binary, or build with \
             `--features agent-terminal`)"
        );
    }

    /// A hosted agent is reached through its pane inside herdr too.
    #[test]
    fn a_hosted_agent_is_reached_through_its_pane_inside_herdr_too() {
        let h = hosted("ENG-42", AgentStatus::Working);
        let mut links = agents();
        links.push(h.link());
        assert_eq!(
            jump(&links, &[h], None, true, "ENG-42", true, None, false),
            Ok(Request::OpenPane {
                identifier: "ENG-42".into()
            })
        );
    }

    /// With no hosted agent on the issue, `g w` goes where it went before.
    #[test]
    fn with_no_hosted_agent_g_w_goes_where_it_went() {
        assert!(matches!(
            jump(&agents(), &[], None, true, "ENG-42", true, None, false),
            Ok(Request::Focus { .. })
        ));
        assert!(matches!(
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-42",
                false,
                Some("dock"),
                false
            ),
            Ok(Request::Show(_))
        ));
    }

    /// Without herdr, a show command or a hosted agent, the user is told every way to reach one.
    #[test]
    fn the_refusal_names_both_ways_to_reach_an_agent() {
        let refusal = jump(&agents(), &[], None, true, "ENG-42", false, None, false).unwrap_err();
        assert_eq!(refusal, Refusal::NoShowCommand);
        let words = refusal.to_string();
        assert!(words.contains("linear-tui agent start"), "{words}");
        assert!(words.contains("`show`"), "{words}");
    }

    // ------------------------------------------------- reading back a pane

    /// An agent that tracks the mouse or not, on its alternate screen or not,
    /// and taking bracketed paste either way (it routes no scroll).
    fn modes(mouse: bool, alternate: bool) -> PaneModes {
        PaneModes {
            bracketed_paste: true,
            mouse_tracking: mouse,
            alternate_screen: alternate,
            ..PaneModes::default()
        }
    }

    /// An agent that asks for the mouse in pixels (mode 1016) is not sent the
    /// wheel, as the pane does not know its pixels: the scrollback scrolls.
    #[test]
    fn an_agent_that_asks_for_the_mouse_in_pixels_is_not_sent_the_wheel() {
        let pixels = PaneModes {
            mouse_pixels: true,
            ..modes(true, false)
        };
        assert_eq!(
            scroll(Scrolling::Wheel { up: false }, pixels, false, 30),
            Scrolled::Scrollback(3)
        );
    }

    /// An agent that tracks the mouse only in X10's mode 9 hears no wheel,
    /// so the wheel scrolls its scrollback.
    #[test]
    fn the_wheel_scrolls_the_scrollback_of_an_agent_that_tracks_the_mouse_only_in_x10_mode() {
        let x10 = PaneModes {
            mouse_x10_only: true,
            ..modes(true, false)
        };
        assert_eq!(
            scroll(Scrolling::Wheel { up: true }, x10, false, 30),
            Scrolled::Scrollback(-3)
        );
        let x10_alternate = PaneModes {
            mouse_x10_only: true,
            ..modes(true, true)
        };
        assert_eq!(
            scroll(Scrolling::Wheel { up: true }, x10_alternate, false, 30),
            Scrolled::Nothing
        );
    }

    /// The wheel goes to an agent that tracks the mouse.
    #[test]
    fn the_wheel_goes_to_an_agent_that_tracks_the_mouse() {
        for alternate in [false, true] {
            for up in [true, false] {
                assert_eq!(
                    scroll(Scrolling::Wheel { up }, modes(true, alternate), false, 30),
                    Scrolled::ToAgent
                );
            }
        }
    }

    /// Otherwise the wheel scrolls the pane's scrollback by three rows.
    #[test]
    fn otherwise_the_wheel_scrolls_the_scrollback_three_rows() {
        assert_eq!(
            scroll(
                Scrolling::Wheel { up: true },
                modes(false, false),
                false,
                30
            ),
            Scrolled::Scrollback(-3)
        );
        assert_eq!(
            scroll(
                Scrolling::Wheel { up: false },
                modes(false, false),
                false,
                30
            ),
            Scrolled::Scrollback(3)
        );
        assert_eq!(WHEEL_ROWS, 3);
    }

    /// The wheel does nothing on the alternate screen of an agent that does not track the mouse.
    #[test]
    fn the_wheel_does_nothing_on_the_alternate_screen_of_an_agent_that_does_not_track_the_mouse() {
        for up in [true, false] {
            assert_eq!(
                scroll(Scrolling::Wheel { up }, modes(false, true), false, 30),
                Scrolled::Nothing
            );
        }
    }

    /// A page key scrolls by a page, even when the agent tracks the mouse.
    #[test]
    fn a_page_key_scrolls_by_a_page_whatever_the_agent_tracks() {
        for mouse in [false, true] {
            assert_eq!(
                scroll(Scrolling::Page { up: true }, modes(mouse, false), false, 28),
                Scrolled::Scrollback(-28)
            );
            assert_eq!(
                scroll(
                    Scrolling::Page { up: false },
                    modes(mouse, false),
                    false,
                    28
                ),
                Scrolled::Scrollback(28)
            );
        }
    }

    // ------------------------------------------- g w from the control channel

    /// From the control channel, `g w` asks herdr to focus no agent's pane.
    #[test]
    fn g_w_from_the_control_channel_asks_herdr_to_focus_nothing() {
        assert_eq!(
            jump(&agents(), &[], None, true, "ENG-42", true, None, true),
            Err(Refusal::KeyboardOnly)
        );
    }

    /// From the control channel, `g w` runs no `show` command.
    #[test]
    fn g_w_from_the_control_channel_runs_no_show_command() {
        assert_eq!(
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-42",
                false,
                Some("dock"),
                true
            ),
            Err(Refusal::KeyboardOnly)
        );
    }

    /// From the control channel, `g w` opens no hosted agent's pane, and
    /// swaps none for it.
    #[test]
    fn g_w_from_the_control_channel_opens_no_pane() {
        let h = hosted("ENG-42", AgentStatus::Working);
        for shown in [None, Some("ENG-51")] {
            assert_eq!(
                jump(
                    &[],
                    std::slice::from_ref(&h),
                    shown,
                    true,
                    "ENG-42",
                    false,
                    None,
                    true
                ),
                Err(Refusal::KeyboardOnly),
                "{shown:?}"
            );
        }
    }

    /// A page key does nothing on the alternate screen.
    #[test]
    fn a_page_key_does_nothing_on_the_alternate_screen() {
        for mouse in [false, true] {
            for up in [true, false] {
                assert_eq!(
                    scroll(Scrolling::Page { up }, modes(mouse, true), false, 28),
                    Scrolled::Nothing
                );
            }
        }
    }

    /// An agent that has exited takes no wheel: its scrollback scrolls instead.
    #[test]
    fn an_exited_agent_takes_no_wheel_and_its_scrollback_scrolls() {
        assert_eq!(
            scroll(Scrolling::Wheel { up: true }, modes(true, false), true, 30),
            Scrolled::Scrollback(-3)
        );
        assert_eq!(
            scroll(Scrolling::Wheel { up: true }, modes(true, true), true, 30),
            Scrolled::Nothing
        );
        assert_eq!(
            scroll(Scrolling::Page { up: true }, modes(true, false), true, 30),
            Scrolled::Scrollback(-30)
        );
    }

    /// From the control channel, `g w` closes no pane.
    #[test]
    fn g_w_from_the_control_channel_closes_no_pane() {
        assert_eq!(
            jump(
                &[],
                &[],
                Some("ENG-42"),
                true,
                "ENG-42",
                true,
                Some("dock"),
                true
            ),
            Err(Refusal::KeyboardOnly)
        );
    }

    /// From the control channel, `g w` is refused even where it would only
    /// have said why it could not reach an agent.
    #[test]
    fn g_w_from_the_control_channel_is_refused_before_any_other_answer() {
        let mut stale = hosted("ENG-42", AgentStatus::Working);
        stale.showable = false;
        let fresh = hosted("ENG-42", AgentStatus::Working);
        let cases = [
            jump(&[], &[], None, true, "ENG-42", false, None, true),
            jump(&agents(), &[], None, true, "ENG-7", true, None, true),
            jump(&[], &[fresh], None, false, "ENG-42", false, None, true),
            jump(&[], &[stale], None, true, "ENG-42", false, None, true),
        ];
        for (n, outcome) in cases.into_iter().enumerate() {
            assert_eq!(outcome, Err(Refusal::KeyboardOnly), "case {n}");
        }
    }

    /// The refusal says a person does this, and that the control channel
    /// neither shows nor reaches an agent's terminal.
    #[test]
    fn the_control_channels_refusal_says_a_person_does_this() {
        assert_eq!(
            Refusal::KeyboardOnly.to_string(),
            "A person does this at the keyboard: the control channel does not show or reach an \
             agent's terminal"
        );
    }
}
