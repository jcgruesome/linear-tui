//! Coding agents working on issues, as herdr's plugin, the user's own
//! command, or a host process of lineup's own report them.
//!
//! [`hosted_rows`] says which hosted agents mark rows. [`agent_for`] says
//! which agent works on an issue; [`jump`] brings its pane to the front, or
//! opens a hosted agent's pane inside lineup, or [`dock`]s a cmux agent
//! beside it, for a person only. [`prepare_build`] fills the Build dialog,
//! [`build`] starts a new agent on an issue, and
//! [`build_started`] marks the issue picked up once it has started. [`start`],
//! [`stop`] and [`list`] run the agents hosted by lineup itself.
//! [`scroll`] says where a scroll in a hosted agent's pane goes.
//! [`covering_pane_takes_the_keys`] says when a pane over the whole board
//! takes the keys, and [`drive`] what an agent may do to a running
//! lineup through its control channel while a pane is open.

use std::path::Path;

use super::{Refusal, issue};
use crate::core::entity::cmux::Place as TreePlace;
use crate::core::entity::{
    AgentLink, AgentSource, AgentStart, AgentStatus, BuildChoice, BuildSettings, CUSTOM, Checkout,
    Cmux, CmuxLaunch, CmuxStep, CmuxTree, Dock, Docked, Embedded, GitCheck, HARNESS_CHOICES,
    HostStart, Hosted, Inspect, Issue, IssueId, Launch, Notes, PaneModes, ProfileFolder, RepoFrom,
    Show, Starter, StateType, TERMINALS, Terminal, WorkflowState, WorktreeKind, WorktreePlan,
    commands, harness, is_branch_name, is_identifier, is_issue_worktree, is_surface, plain_words,
    slug, worktree_path,
};
use crate::core::store::Store;
use crate::name::COMMAND;

/// What the agent use cases ask of herdr, or of the user's own command.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Bring an agent's pane to the front.
    Focus { pane: String },
    /// Start a coding agent on an issue: run the user's build command,
    /// or lineup's launcher in its own terminal.
    Launch(Launch),
    /// Look at a repository before a build in lineup's own terminal.
    Inspect(Inspect),
    /// Run the user's show command, which brings an agent beside lineup
    /// or sends it back.
    Show(Show),
    /// Ask the host process to start an agent.
    StartHost(HostStart),
    /// Ask the host process to stop the agent on an issue.
    StopHost { identifier: String },
    /// Show a hosted agent's terminal in a pane of lineup, in place of
    /// any pane already open.
    OpenPane { identifier: String },
    /// Close the pane that shows an agent's terminal.
    ClosePane,
    /// Dock a cmux agent beside lineup, or send it back ([`dock`]).
    Dock(Dock),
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
/// can be built again. One whose launch failed before the agent started
/// (the worktree, `setup`, or the agent itself, in lineup's own
/// terminal) marks its row as a failed launch, not as done, so it is not
/// taken for an agent that finished; it counts as exited too.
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
    agent.source == AgentSource::Host && !has_exited(agent.status)
}

/// Whether a status is that of an agent that has exited: it finished, or
/// its launch failed before it started.
fn has_exited(status: AgentStatus) -> bool {
    matches!(status, AgentStatus::Done | AgentStatus::Failed)
}

/// **See which agent works on an issue.**
///
/// An agent works on the issue its checkout's branch names, whatever case
/// the branch spells the identifier in. When several agents work on one
/// issue, the one shown is the one that needs the user most: an agent
/// waiting for an answer comes before one at work, which comes before one
/// that is done or idle. An agent hosted by lineup itself that is still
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

#[allow(
    clippy::too_many_arguments,
    reason = "each says where an agent can be reached"
)]
/// **Jump to the agent working on an issue** (`g w`).
///
/// When the pane already shows this issue (`shown`, in any case), `g w`
/// closes it, whether or not its host still answers.
///
/// Otherwise, when a hosted agent of `hosted` works on the issue, running or
/// exited (an exited host lingers in the list, its last screen kept), `g w`
/// opens its pane inside lineup; when the pane shows another issue, this
/// swaps it. A copy of Lineup without the embedded terminal (`panes` false) says how
/// to get one. An agent started by another version of lineup is not
/// shown: it runs on, and the user is told to stop it and start it again.
///
/// With no hosted agent on the issue, `g w` goes where it went before.
/// Without herdr, a `show` command or `terminal = "cmux"` (`cmux`), the user
/// is told every way to reach an agent. When no agent works on the issue,
/// the user is told so. The issue's agent is the one [`agent_for`] shows.
/// An agent in cmux, with `terminal = "cmux"`, is docked beside lineup
/// ([`dock`]); the dock is asked with what lineup docked last, which the
/// caller keeps. Otherwise, inside herdr, herdr brings that agent's pane to
/// the front. Elsewhere the user's own `show` command does it, told the
/// issue and the agent's pane: it brings the agent beside lineup, or
/// sends back one already there. With `terminal = "cmux"` and no `show`
/// command, an agent the `agents` command listed cannot be reached, and the
/// user is told to set `show` for it.
///
/// Only a person shows an agent's terminal. Asked through the control
/// channel (`control`: `lineup tui press` or `run`), `g w` is refused
/// before anything else, whatever it would have done: it opens, closes or
/// swaps no pane, asks herdr to focus no pane, docks no cmux agent, and
/// runs no `show` command, since any of these can put an agent's terminal
/// where the person's next keys land. It is refused even where it would
/// only have said why it could not: the control channel is told only that
/// a person does this.
pub fn jump(
    agents: &[AgentLink],
    hosted: &[Hosted],
    shown: Option<&str>,
    panes: bool,
    identifier: &str,
    herdr: bool,
    show: Option<&str>,
    cmux: Option<&Cmux>,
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
    if !herdr && show.is_none() && cmux.is_none() {
        return Err(Refusal::NoShowCommand);
    }
    let agent =
        agent_for(agents, identifier).ok_or_else(|| Refusal::NoAgentOn(identifier.into()))?;
    if let (AgentSource::Cmux, Some(cmux)) = (agent.source, cmux) {
        return Ok(Request::Dock(Dock {
            cmux: cmux.clone(),
            identifier: identifier.to_string(),
            surface: agent.pane.clone(),
            window: agent.window.clone(),
            docked: None,
        }));
    }
    if herdr {
        return Ok(Request::Focus {
            pane: agent.pane.clone(),
        });
    }
    match (show, cmux) {
        (Some(command), _) => Ok(Request::Show(Show {
            command: command.to_string(),
            identifier: identifier.to_string(),
            pane: agent.pane.clone(),
        })),
        (None, Some(_)) => Err(Refusal::NotACmuxAgent(identifier.to_string())),
        (None, None) => Err(Refusal::NoShowCommand),
    }
}

/// **Dock an agent beside lineup in cmux** (`g w`, and a person's
/// build).
///
/// `tree` is cmux's tree as just read, `tty` lineup's own terminal, and
/// `docked` the agent lineup itself docked last in this run, if any.
/// The agent's terminal must be a cmux surface (`surface:7`) and the issue
/// an identifier, else it is refused. lineup's place is the terminal on
/// its tty: without one, or when cmux gives its pane no reference,
/// lineup is not running in a cmux terminal and nothing moves. A ref
/// names a workspace, pane or surface within a window (cmux takes
/// `--window` as their context), so a dock is made within lineup's
/// window alone, every move naming it: when cmux gives that window no ref
/// nothing moves, and an agent in another window (`agent_window`, as it was
/// listed) is refused. A dock
/// of lineup's own terminal (an agent sharing its tty, such as one
/// suspended in the shell lineup runs in) is refused. The agent's
/// workspace is the one its terminal is in now: in none, its terminal is
/// gone. When that is lineup's own workspace, the agent is already
/// beside it and goes back: it is broken out to a workspace of its own,
/// which is named after its issue once it shows. Otherwise the agent
/// lineup docked last goes back first, named after its issue, but only
/// when the tree still shows it in lineup's workspace and it is not
/// this agent nor lineup's own terminal; nothing else in lineup's
/// workspace is ever moved (a split the user placed there by hand stays),
/// and after a restart nothing is sent back until lineup docks
/// something. Then the agent joins lineup's pane and is split off to
/// the right of it with the keys left on lineup. The workspace it left
/// is closed only when a tree read after the move shows it still there and
/// holding no surface of any kind: a workspace where anything else is (the
/// user's editor, another agent, a browser) is left as it is, and a tree
/// that cannot be read then closes nothing. lineup never closes a
/// workspace on an assumption of what cmux would refuse.
pub fn dock(
    tree: &CmuxTree,
    tty: &str,
    surface: &str,
    identifier: &str,
    agent_window: Option<&str>,
    docked: Option<&Docked>,
) -> Result<Vec<CmuxStep>, Refusal> {
    if !is_surface(surface) {
        return Err(Refusal::NotASurface(surface.to_string()));
    }
    if !is_identifier(identifier) {
        return Err(Refusal::NotAnIdentifier(identifier.to_string()));
    }
    let Some(TreePlace {
        surface: own,
        pane: Some(pane),
        workspace: here,
        window,
    }) = tree.place_of_tty(tty)
    else {
        return Err(Refusal::NotInCmux);
    };
    let Some(window) = window else {
        return Err(Refusal::NoWindowRef);
    };
    if agent_window != Some(window) {
        return Err(Refusal::OtherWindow(surface.to_string()));
    }
    if surface == own {
        return Err(Refusal::OwnTerminal(surface.to_string()));
    }
    let agent_workspace = tree
        .workspace_of(window, surface)
        .ok_or_else(|| Refusal::AgentGone(surface.to_string()))?;
    let send_back = |surface: &str, title: &str| {
        [
            CmuxStep::BreakPane {
                surface: surface.to_string(),
                workspace: here.to_string(),
                window: window.to_string(),
            },
            CmuxStep::RenameWhenMoved {
                surface: surface.to_string(),
                from: here.to_string(),
                title: title.to_string(),
                window: window.to_string(),
            },
        ]
    };
    if agent_workspace == here {
        return Ok(send_back(surface, identifier).to_vec());
    }
    let mut steps: Vec<CmuxStep> = docked
        .filter(|d| {
            d.surface != surface
                && d.surface != own
                && tree.workspace_of(window, &d.surface) == Some(here)
        })
        .map(|d| send_back(&d.surface, &d.identifier).to_vec())
        .unwrap_or_default();
    steps.extend([
        CmuxStep::MoveSurface {
            target_pane: pane.to_string(),
            surface: surface.to_string(),
            workspace: here.to_string(),
            window: window.to_string(),
        },
        CmuxStep::SplitOff {
            surface: surface.to_string(),
            workspace: here.to_string(),
            window: window.to_string(),
        },
        CmuxStep::CloseIfEmpty {
            workspace: agent_workspace.to_string(),
            window: window.to_string(),
        },
    ]);
    Ok(steps)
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
/// keys are lineup's. An agent that has exited takes nothing: the wheel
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
        // A u16 always fits an isize on the platforms lineup builds for.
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

/// **Drive a running lineup through its control channel**
/// (`lineup tui screen`, `press`, `type`, `run`, `open`, `quit`), while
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
struct Chosen<'a> {
    /// `agent.harness`.
    harness: Option<&'a str>,
    /// `harness_command`, the repository's own or `[agent]`'s.
    command: Option<&'a str>,
    /// `agent.harness_profile`: the folder, and how the user reads it.
    profile: Option<&'a ProfileFolder>,
}

/// The longest first message an embedded build gives its agent, in
/// bytes: it is the agent's last argument, and a system refuses to start a
/// program whose arguments are too long (about 128 KiB on Linux), which
/// would only show after the issue moved.
pub const PROMPT_LIMIT: usize = 96 * 1024;

/// The last line of the prompt when a worktree is made for the agent.
pub const WORKTREE_LINE: &str =
    "This worktree is the checkout for this issue. Do not create another.";

/// **Build an issue to a coding agent** (`g h`, or `lineup issue
/// build`).
///
/// Until Linear has said who the user is, nothing is built, since the
/// issue is to be assigned to them. An issue lineup does not hold cannot
/// be built: there is nothing to tell the agent about it. An issue an
/// agent already works on is not built a second time: the user is
/// pointed to that agent instead. A hosted agent that has exited does not
/// count as working on the issue, so the issue can be built again.
///
/// The agent's first message names the issue and its URL, carries every note
/// the user wrote about the issue in the order written, and says in one
/// sentence where lineup has the description and the comments. Notes
/// about other issues or about the view stay behind. Nothing changes yet,
/// neither the issue nor the notes: that waits until the agent has started
/// ([`build_started`]), so a build that fails to start leaves everything as
/// it was.
///
/// An agent in the table starts with its program and its words, and is
/// named as the table names it (Claude Code). `custom` starts with the words
/// of `harness_command`, the repository's own or else `[agent]`'s, as the
/// agent itself is chosen, and is named by its first word; that command is
/// ignored for any other agent. A profile folder goes in the variable that
/// names it for the chosen agent. Some choices are refused, in this order: a
/// `custom` agent with no command, or a blank one (the user is told which
/// setting to add), before its profile is looked at; then a profile folder
/// for `custom`, or for an agent that has no such variable; and a profile
/// folder with no agent chosen.
///
/// Where the agent starts is the setting `terminal` of the directory
/// lineup runs in.
///
/// With `terminal = "command"`, the user's own build command starts the
/// agent, in a new terminal pane and its own checkout; lineup only runs
/// it, with the issue's identifier, title, URL, and branch. Without a
/// configured command the user is told which setting to add, before
/// anything else. The agent is the one chosen for the directory lineup
/// runs in; with none chosen, the launch names none and the command decides.
/// Nothing below applies.
///
/// With `terminal = "embedded"`, lineup starts the agent in its own
/// terminal. A build without that terminal says how to get one, before
/// anything else. The repository is the issue's team's: the one lineup
/// runs in when it is one of the team's repositories, else the team's
/// first; a team with no repositories set works in the one lineup runs
/// in. That repository's own settings apply, each from its own entry, else
/// `[agent]`: for the repository lineup runs in, its own entry is the
/// one that applies to the folder it runs in, as Settings shows it (a
/// subfolder's or a worktree's own entry counts); for any other, the entry
/// of its root. With no coding agent set, the user is told where to choose
/// one, before the refusals about the agent's command and profile above. A
/// git worktree needs Linear's branch name for the issue, and one git can
/// make (by the rules of `git check-ref-format --branch`), so a name git
/// would refuse is refused before the issue moves; a worktree made by a
/// command needs that command. Notes so long that the agent's first
/// message would pass 96 KiB are refused too, as the system would refuse to
/// start the agent with them. An agent's program given as a relative path
/// (`./bin/agent`) is refused: it would be looked for from lineup's
/// folder but run from the worktree.
///
/// Then the repository is looked at first: the build asks for that, and
/// is asked again with what was found. What was found about another issue,
/// another repository, another branch or another agent (the settings
/// changed in between) is not trusted: the build asks to look again.
/// With what was found, it is refused when the folder is not a git
/// repository (naming the team's setting when no list of the team's chose
/// it), or is a folder inside another git repository rather than one of its
/// own (naming that repository, where a branch would otherwise be made), is
/// a bare repository, or is one git will not work in as someone else owns
/// it (each said as such), when the agent's program is not on `PATH`, and when a worktree of
/// the issue is already there (one whose path names the identifier between
/// a `-` or `/` and a `-` or its end; the repository's own folder never
/// counts). A git worktree is also refused when the issue's branch is
/// already there, and needs a remote: the only one, else `origin`; none, or
/// several without `origin`, is refused, and so is a remote whose default
/// branch is not known locally. A worktree command makes its own branch, so
/// an existing one is left to it.
///
/// The launch then names the repository, the worktree to make (a git one at
/// `worktree_dir/<slug>`, from the remote's default branch, the slug being
/// the branch after its last `/`, cut to 48 characters; the command's; or
/// none), `setup`, and the organisation on screen, which the hosted agent is
/// listed under. When a worktree is made, the prompt ends by saying it is
/// the issue's checkout.
///
/// With `terminal = "cmux"`, lineup opens a cmux workspace named after
/// the issue, running its launcher, which makes the checkout as the
/// embedded terminal's does: every rule of `embedded` above applies, with
/// these differences. No embedded terminal is needed. The identifier must
/// read as one (`ENG-42`), since it names the workspace; one that does not
/// is refused, after the refusal of an agent already on the issue and
/// before any look. The look asks for the cmux program (`agent.cmux`) too,
/// and what was found for another cmux program is not trusted: the
/// build asks to look again. With what was found, after the agent's
/// program, a cmux program that was not found is refused, naming
/// `agent.cmux`. The launch names the cmux program and the agent commands
/// its agents are listed by (every known agent's, and a custom agent's
/// first word); the checkout is listed under no organisation, as no host
/// of lineup's runs it.
pub fn build(
    store: &Store,
    agents: &[AgentLink],
    notes: &Notes,
    issue_id: &IssueId,
    (settings, choice): (&BuildSettings, &BuildChoice),
    panes: bool,
    looked: Option<&Checkout>,
) -> Result<Request, Refusal> {
    let team = store
        .issue(issue_id)
        .map(|issue| team_of(&issue.identifier).to_string())
        .unwrap_or_default();
    let settings = &settings.with_choice(&team, choice);
    let prompt = choice.prompt.as_deref();
    match settings.terminal {
        Terminal::Command => {
            let command = settings
                .build_command
                .as_deref()
                .ok_or(Refusal::NoBuildCommand)?;
            let issue = issue_to_build(store, agents, issue_id)?;
            let agent = start_of(&Chosen {
                harness: settings.here_harness.as_deref(),
                command: settings.here_command.as_deref(),
                profile: settings.here_profile.as_ref(),
            })?;
            let (prompt, notes) = prompt_or(prompt, issue, notes);
            Ok(Request::Launch(Launch {
                starter: Starter::Command(command.to_string()),
                issue_id: issue_id.clone(),
                identifier: issue.identifier.clone(),
                title: issue.title.clone(),
                url: issue.url.clone().unwrap_or_default(),
                branch: issue.branch_name.clone().unwrap_or_default(),
                prompt,
                notes,
                agent,
            }))
        }
        Terminal::Embedded => own_launcher(
            Place::Embedded { panes },
            store,
            agents,
            (notes, prompt),
            issue_id,
            settings,
            looked,
        ),
        Terminal::Cmux => own_launcher(
            Place::Cmux,
            store,
            agents,
            (notes, prompt),
            issue_id,
            settings,
            looked,
        ),
    }
}

/// Where a build that runs lineup's own launcher starts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// lineup's own terminal; `panes` is whether this copy of Lineup has it.
    Embedded { panes: bool },
    /// A cmux workspace.
    Cmux,
}

/// The issue to build, once the user is known, the issue held, and no
/// agent at work on it.
fn issue_to_build<'a>(
    store: &'a Store,
    agents: &[AgentLink],
    issue_id: &IssueId,
) -> Result<&'a Issue, Refusal> {
    if store.viewer_id.is_none() {
        return Err(Refusal::ViewerNotLoaded);
    }
    let issue = store.issue(issue_id).ok_or(Refusal::IssueNotLoaded)?;
    let working: Vec<AgentLink> = agents
        .iter()
        .filter(|a| !(a.source == AgentSource::Host && has_exited(a.status)))
        .cloned()
        .collect();
    if agent_for(&working, &issue.identifier).is_some() {
        return Err(Refusal::AgentAlreadyOn(issue.identifier.clone()));
    }
    Ok(issue)
}

/// The agent's first message about `issue`, and how many notes went in.
fn prompt_for(issue: &Issue, notes: &Notes) -> (String, usize) {
    let about: Vec<String> = notes
        .about(&issue.identifier)
        .map(|note| format!("- {}", note.body.replace('\n', "\n  ")))
        .collect();
    let mut prompt = format!("Work on {}: {}\n", issue.identifier, issue.title);
    if let Some(url) = issue.url.as_deref().filter(|url| !url.is_empty()) {
        prompt.push_str(&format!("{url}\n"));
    }
    prompt.push('\n');
    if !about.is_empty() {
        prompt.push_str(&format!("My notes:\n\n{}\n\n", about.join("\n")));
    }
    prompt.push_str(&format!(
        "(`{COMMAND} issue show {}` has the description and the comments.)",
        issue.identifier
    ));
    (prompt, about.len())
}

/// The first message the Build dialog wrote, else [`prompt_for`]'s; the
/// notes about the issue count as given either way, since the dialog
/// starts from them.
fn prompt_or(written: Option<&str>, issue: &Issue, notes: &Notes) -> (String, usize) {
    let (drafted, count) = prompt_for(issue, notes);
    (written.map_or(drafted, String::from), count)
}

/// The team key of an issue identifier: `ENG` for `ENG-42`.
fn team_of(identifier: &str) -> &str {
    identifier
        .rsplit_once('-')
        .map_or(identifier, |(key, _)| key)
}

/// What the Build dialog offers for an issue, and what it starts on.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildDraft {
    pub issue_id: IssueId,
    pub identifier: String,
    /// Every agent, as `harness` values, in the order the settings offer them.
    pub agents: Vec<String>,
    /// The repository's agent, when its settings give one.
    pub agent: Option<String>,
    /// Where an agent can start in this copy of Lineup.
    pub terminals: Vec<Terminal>,
    pub terminal: Terminal,
    /// The team's repositories, or the one Lineup runs in.
    pub repositories: Vec<std::path::PathBuf>,
    pub repository: std::path::PathBuf,
    /// The first message, as a build would send it.
    pub prompt: String,
}

/// **Prepare a build** (`b`): what the Build dialog offers, and what it
/// starts on.
///
/// Refused as a build is, before anything is offered: until Linear has
/// said who the user is, for an issue lineup does not hold, and for one an
/// agent already works on. Every agent is offered, the repository's own
/// (from its settings) chosen; with none set, none is chosen. Every place
/// an agent starts is offered, but Lineup's own terminal only in a copy of
/// Lineup that has it; the one the settings give is chosen, else the
/// first offered. The repositories offered are the team's, or the one
/// Lineup runs in when the team has none, the one a build would use
/// chosen. The first message is the one a build would send: the issue,
/// its link, and the notes about it.
pub fn prepare_build(
    store: &Store,
    agents: &[AgentLink],
    notes: &Notes,
    issue_id: &IssueId,
    settings: &BuildSettings,
    panes: bool,
) -> Result<BuildDraft, Refusal> {
    let issue = issue_to_build(store, agents, issue_id)?;
    let team = team_of(&issue.identifier);
    let (repository, _) = settings.repository_for(team);
    let repositories = match settings.teams.get(team).filter(|list| !list.is_empty()) {
        Some(list) => list.clone(),
        None => vec![settings.here.clone()],
    };
    let terminals: Vec<Terminal> = TERMINALS
        .iter()
        .filter_map(|id| Terminal::from_id(id))
        .filter(|terminal| panes || *terminal != Terminal::Embedded)
        .collect();
    let terminal = if terminals.contains(&settings.terminal) {
        settings.terminal
    } else {
        terminals[0]
    };
    let agent = match settings.terminal {
        Terminal::Command => settings.here_harness.clone(),
        _ => settings.resolve(&repository).harness,
    };
    Ok(BuildDraft {
        issue_id: issue_id.clone(),
        identifier: issue.identifier.clone(),
        agents: HARNESS_CHOICES.iter().map(|id| id.to_string()).collect(),
        agent,
        terminals,
        terminal,
        repositories,
        repository,
        prompt: prompt_for(issue, notes).0,
    })
}

/// The half of [`build`] that runs lineup's own launcher, in its own
/// terminal or in cmux.
fn own_launcher(
    place: Place,
    store: &Store,
    agents: &[AgentLink],
    (notes, prompt): (&Notes, Option<&str>),
    issue_id: &IssueId,
    settings: &BuildSettings,
    looked: Option<&Checkout>,
) -> Result<Request, Refusal> {
    if place == (Place::Embedded { panes: false }) {
        return Err(Refusal::NoEmbeddedTerminal);
    }
    let issue = issue_to_build(store, agents, issue_id)?;
    let identifier = &issue.identifier;
    if place == Place::Cmux && !is_identifier(identifier) {
        return Err(Refusal::NotAnIdentifier(identifier.clone()));
    }
    let cmux = (place == Place::Cmux).then(|| settings.cmux.clone());
    let team = team_of(identifier);
    let (repository, from) = settings.repository_for(team);
    let resolved = settings.resolve(&repository);
    let harness = resolved.harness.as_deref().ok_or(Refusal::NoHarness)?;
    let agent = start_of(&Chosen {
        harness: Some(harness),
        command: resolved.harness_command.as_deref(),
        profile: resolved.harness_profile.as_ref(),
    })?
    .expect("an agent is chosen when harness is set");
    let branch = issue.branch_name.clone().unwrap_or_default();
    match resolved.worktree {
        WorktreeKind::Git if branch.is_empty() => {
            return Err(Refusal::NoBranchName(identifier.clone()));
        }
        WorktreeKind::Git if !is_branch_name(&branch) => {
            return Err(Refusal::BadBranchName {
                identifier: identifier.clone(),
                branch,
            });
        }
        WorktreeKind::Command if resolved.worktree_command.is_none() => {
            return Err(Refusal::NoWorktreeCommand);
        }
        _ => {}
    }
    let (mut prompt, notes) = prompt_or(prompt, issue, notes);
    // Counted with the worktree line, which most launches end with.
    if prompt.len() + 2 + WORKTREE_LINE.len() > PROMPT_LIMIT {
        return Err(Refusal::PromptTooLong(identifier.clone()));
    }
    let program = agent.command[0].clone();
    if program.contains('/') && !program.starts_with('/') {
        return Err(Refusal::RelativeProgram(program));
    }
    let checkout = looked.filter(|c| {
        c.issue_id == *issue_id
            && c.repository == repository
            && c.branch == branch
            && c.program == program
            && c.cmux == cmux
    });
    let Some(checkout) = checkout else {
        return Ok(Request::Inspect(Inspect {
            issue_id: issue_id.clone(),
            repository,
            branch,
            program,
            cmux,
        }));
    };
    let shown = repository.display().to_string();
    match &checkout.git {
        GitCheck::Repository => {}
        GitCheck::NotARepository => {
            return Err(Refusal::NotARepository {
                path: shown,
                team: (from == RepoFrom::Here).then(|| team.to_string()),
            });
        }
        GitCheck::Bare => return Err(Refusal::BareRepository(shown)),
        GitCheck::Untrusted => return Err(Refusal::UntrustedRepository(shown)),
        GitCheck::Inside(outer) => {
            return Err(Refusal::NotOwnRepository {
                path: shown,
                outer: outer.display().to_string(),
            });
        }
    }
    if !checkout.program_found {
        return Err(Refusal::NotOnPath(program));
    }
    if let Some(cmux) = &cmux
        && !checkout.cmux_found
    {
        return Err(Refusal::CmuxNotFound(cmux.clone()));
    }
    if let Some(found) = checkout
        .worktrees
        .iter()
        .find(|w| is_issue_worktree(w, identifier))
    {
        return Err(Refusal::WorktreeExists {
            identifier: identifier.clone(),
            path: found.display().to_string(),
        });
    }
    let worktree = match resolved.worktree {
        WorktreeKind::Git => {
            if checkout.branch_exists {
                return Err(Refusal::BranchExists {
                    branch,
                    path: shown,
                });
            }
            let remote = match checkout.remotes.as_slice() {
                [] => return Err(Refusal::NoRemote(shown)),
                [one] => one,
                several => several
                    .iter()
                    .find(|r| r.name == "origin")
                    .ok_or_else(|| Refusal::WhichRemote(shown.clone()))?,
            };
            let head = remote
                .head
                .clone()
                .ok_or_else(|| Refusal::NoDefaultBranch {
                    remote: remote.name.clone(),
                    path: shown.clone(),
                })?;
            WorktreePlan::Git {
                path: worktree_path(&repository, &resolved.worktree_dir, &slug(&branch)),
                branch: branch.clone(),
                remote: remote.name.clone(),
                head,
            }
        }
        WorktreeKind::Command => WorktreePlan::Command(
            resolved
                .worktree_command
                .clone()
                .expect("a worktree command was checked to be set"),
        ),
        WorktreeKind::None => WorktreePlan::None,
    };
    if worktree != WorktreePlan::None {
        prompt.push_str("\n\n");
        prompt.push_str(WORKTREE_LINE);
    }
    let starter = match cmux {
        None => Starter::Embedded(Box::new(Embedded {
            repository,
            worktree,
            setup: resolved.setup.clone(),
            organization: store.organization.as_ref().map(|o| o.id.to_string()),
        })),
        Some(program) => Starter::Cmux(Box::new(CmuxLaunch {
            cmux: Cmux {
                program,
                names: commands(settings.custom_commands())
                    .split(' ')
                    .map(String::from)
                    .collect(),
            },
            checkout: Embedded {
                repository,
                worktree,
                setup: resolved.setup.clone(),
                organization: None,
            },
            opened: None,
        })),
    };
    Ok(Request::Launch(Launch {
        starter,
        issue_id: issue_id.clone(),
        identifier: identifier.clone(),
        title: issue.title.clone(),
        url: issue.url.clone().unwrap_or_default(),
        branch,
        prompt,
        notes,
        agent: Some(agent),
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

/// **Start a hosted agent** (`lineup agent start`).
///
/// The host process of lineup runs the agent in `cwd`, which must exist,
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

/// **Stop a hosted agent** (`lineup agent stop`).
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

/// **List hosted agents** (`lineup agent list`).
///
/// Every agent the host runs, running or exited, in order of their
/// identifiers. One whose launch failed before the agent started says so,
/// with the step that failed, apart from an agent that finished.
pub fn list(hosted: &[Hosted]) -> Vec<&Hosted> {
    let mut all: Vec<&Hosted> = hosted.iter().collect();
    all.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    all
}

/// What [`build_started`] did to the issue, and what it asks of Linear.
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
    /// The agent lineup started, as the user knows it, or `None` when
    /// the settings chose none and the recipe decided.
    pub agent: Option<String>,
    /// The profile folder the agent ran under, as the user reads it, when
    /// one is set.
    pub profile: Option<String>,
    /// The identifier of the agent's pane, for an agent started in
    /// lineup's own terminal; `None` for the user's build command.
    pub pane: Option<String>,
    /// The dock that would bring a cmux agent's new workspace beside
    /// lineup, when its terminal was found; `None` for any other.
    pub dock: Option<Dock>,
    /// Why a cmux build's new workspace cannot be docked, when it
    /// cannot; `None` for any other.
    pub undocked: Option<String>,
}

impl PickedUp {
    /// The line that says what the build did, the same in the TUI and on
    /// the command line: `ENG-42: building with Claude Code under
    /// ~/.claude-acme (assigned to me, Todo → In Progress)`.
    pub fn summary(&self) -> String {
        let mut handed = format!("{}: building", self.identifier);
        if let Some(agent) = &self.agent {
            handed.push_str(&format!(" with {agent}"));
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

/// **A build started.** The command ran, or the agent's host started,
/// so the issue is picked up.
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
/// The words name the agent lineup started and, when one is set, the
/// profile folder it ran under, the home directory written as `~`, so a
/// build under the wrong account shows at once. With no agent chosen in
/// the settings, the recipe chose it, so the words name none. A build
/// that changed nothing in Linear still names its agent.
///
/// An agent started in lineup's own terminal has a pane, named by the
/// issue's identifier, for the caller to open; one the user's command
/// started, or one in a cmux workspace, has none. A cmux workspace whose
/// terminal was found once it opened (lineup runs in cmux) can be
/// docked beside lineup: the caller is given that dock, for the cmux
/// program, the issue and that terminal. One that cannot be docked says why
/// (lineup is not in a cmux terminal, cmux did not show the workspace,
/// and so on), for the caller to say. Any other build has neither.
///
/// These rules are judged against the issue as lineup holds it when the
/// command has run; it is not read again from Linear first. When lineup
/// no longer holds the issue (the user moved to another list while the
/// command ran), nothing in Linear is changed and the caller is told so;
/// the notes that went along are still cleared, since the agent has them.
pub fn build_started(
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
        pane: matches!(launch.starter, Starter::Embedded(_)).then(|| launch.identifier.clone()),
        dock: match &launch.starter {
            Starter::Cmux(cmux) => {
                cmux.opened
                    .as_ref()
                    .and_then(|o| o.as_ref().ok())
                    .map(|opened| Dock {
                        cmux: cmux.cmux.clone(),
                        identifier: launch.identifier.clone(),
                        surface: opened.surface.clone(),
                        window: Some(opened.window.clone()),
                        docked: None,
                    })
            }
            _ => None,
        },
        undocked: match &launch.starter {
            Starter::Cmux(cmux) => cmux.opened.clone().and_then(Result::err),
            _ => None,
        },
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
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-42",
                true,
                None,
                None,
                false
            ),
            Ok(Request::Focus {
                pane: "w2:p1".into()
            })
        );
    }

    /// With no agent on the issue, the user is told so and nothing is sent.
    #[test]
    fn jumping_to_an_issue_nobody_works_on_says_so() {
        assert_eq!(
            jump(&agents(), &[], None, true, "ENG-7", true, None, None, false),
            Err(Refusal::NoAgentOn("ENG-7".into()))
        );
    }

    /// Outside herdr and without a show command, the user is told which
    /// setting to add.
    #[test]
    fn jumping_needs_herdr_or_a_show_command() {
        assert_eq!(
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-42",
                false,
                None,
                None,
                false
            ),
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
                None,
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
                None,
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
                None,
                false
            ),
            Err(Refusal::NoAgentOn("ENG-7".into()))
        );
    }

    // --------------------------------------------------------- build

    /// Settings for `terminal = "command"`: the build command `command`,
    /// and the agent `chosen` names for the directory lineup runs in.
    fn command_mode(command: Option<&str>, chosen: &Chosen) -> BuildSettings {
        BuildSettings {
            terminal: Terminal::Command,
            build_command: command.map(String::from),
            here_harness: chosen.harness.map(String::from),
            here_profile: chosen.profile.cloned(),
            here_command: chosen.command.map(String::from),
            cmux: "cmux".into(),
            here: PathBuf::from("/r/here"),
            teams: Default::default(),
            general: Default::default(),
            here_entry: Default::default(),
            repositories: Vec::new(),
        }
    }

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
        match build(
            store,
            &[],
            notes,
            &eng_42(),
            (
                &command_mode(Some("run"), &Chosen::default()),
                &BuildChoice::default(),
            ),
            false,
            None,
        ) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    /// Building asks for the configured command to be run, with the
    /// issue's identifier, title, URL, and branch.
    #[test]
    fn handing_off_asks_for_the_configured_command() {
        let launch = launch(&store_with_eng_42(), &Notes::default());
        assert_eq!(launch.starter, Starter::Command("run".into()));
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
            build(
                &store,
                &[],
                &Notes::default(),
                &eng_42(),
                (
                    &command_mode(None, &Chosen::default()),
                    &BuildChoice::default()
                ),
                false,
                None,
            ),
            Err(Refusal::NoBuildCommand)
        );
    }

    /// A build with `chosen`, of ENG-42 with the command `run`.
    fn build_with(chosen: &Chosen) -> Result<Request, Refusal> {
        build(
            &store_with_eng_42(),
            &[],
            &Notes::default(),
            &eng_42(),
            (&command_mode(Some("run"), chosen), &BuildChoice::default()),
            false,
            None,
        )
    }

    /// The agent a build with `chosen` starts.
    fn started_by(chosen: &Chosen) -> Option<AgentStart> {
        match build_with(chosen) {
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
                build_with(&chosen),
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
        assert_eq!(build_with(&chosen), Err(Refusal::NoHarnessCommand));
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
        assert_eq!(build_with(&chosen), Err(Refusal::ProfileNeedsHarness));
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
            build_with(&droid),
            Err(Refusal::NoProfileFor("Droid".into()))
        );
        let custom = Chosen {
            harness: Some("custom"),
            command: Some("mytool"),
            profile: Some(&p),
        };
        assert_eq!(
            build_with(&custom),
            Err(Refusal::NoProfileFor("A custom agent".into()))
        );
    }

    /// The refusals about the agent come after the others: with no build
    /// command, that is what the user is told.
    #[test]
    fn the_agent_is_judged_after_the_build_command() {
        let chosen = Chosen {
            harness: Some("custom"),
            ..Chosen::default()
        };
        assert_eq!(
            build(
                &store_with_eng_42(),
                &[],
                &Notes::default(),
                &eng_42(),
                (&command_mode(None, &chosen), &BuildChoice::default()),
                false,
                None,
            ),
            Err(Refusal::NoBuildCommand)
        );
    }

    /// An issue an agent already works on is not built again; the user
    /// is pointed to that agent.
    #[test]
    fn handing_off_an_issue_an_agent_works_on_points_to_that_agent() {
        let store = store_with_eng_42();
        let agents: Vec<AgentLink> = serde_json::from_str(
            r#"[{"pane":"w1:p1","agent":"claude","status":"working","issue":"eng-42"}]"#,
        )
        .unwrap();
        assert_eq!(
            build(
                &store,
                &agents,
                &Notes::default(),
                &eng_42(),
                (
                    &command_mode(Some("run"), &Chosen::default()),
                    &BuildChoice::default()
                ),
                false,
                None,
            ),
            Err(Refusal::AgentAlreadyOn("ENG-42".into()))
        );
    }

    /// Until Linear has said who the user is, nothing is built.
    #[test]
    fn handing_off_waits_until_the_user_is_known() {
        let mut store = store_with_eng_42();
        store.viewer_id = None;
        assert_eq!(
            build(
                &store,
                &[],
                &Notes::default(),
                &eng_42(),
                (
                    &command_mode(Some("run"), &Chosen::default()),
                    &BuildChoice::default()
                ),
                false,
                None,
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
             (`lineup issue show ENG-42` has the description and the comments.)"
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
                 (`lineup issue show ENG-42` has the description and the comments.)"
        );
        assert_eq!(launch.notes, 0);
    }

    /// An issue Linear gave no branch or URL for is still built, with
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
            "Work on ENG-42: Checkout fails on empty cart\n\n(`lineup issue show ENG-42`"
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

    /// What `build_started` did, after handing ENG-42 off in `store`.
    fn picked_up(store: &mut Store, notes: &mut Notes) -> PickedUp {
        let launch = launch(store, notes);
        build_started(store, notes, &launch).unwrap()
    }

    /// The requests `build_started` returns, after handing ENG-42 off in `store`.
    fn build_and_start(store: &mut Store, notes: &mut Notes) -> Vec<usecase::Request> {
        picked_up(store, notes).requests
    }

    /// Once the command has run, the issue is assigned to the user and moves
    /// to In Progress, at once and in Linear.
    #[test]
    fn a_handed_off_issue_is_assigned_to_me_and_started() {
        let mut store = store_with_eng_42();
        let requests = build_and_start(&mut store, &mut Notes::default());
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
        build_and_start(&mut store, &mut Notes::default());
        let issue = store.issue(&eng_42()).unwrap();
        assert_eq!(issue.state.as_ref().unwrap().name, "In Review");
    }

    /// An issue assigned to someone else stays theirs.
    #[test]
    fn an_issue_assigned_to_someone_else_stays_theirs() {
        let mut store = store_with_eng_42();
        let them: User = serde_json::from_str(r#"{"id":"them","name":"Them"}"#).unwrap();
        store.patch_issue(&eng_42(), |i| i.assignee = Some(them.clone()));
        let requests = build_and_start(&mut store, &mut Notes::default());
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
            let requests = build_and_start(&mut store, &mut Notes::default());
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
    fn what_a_build_did_comes_back_as_one_value() {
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
            "ENG-42: building (assigned to me, Todo → In Progress)"
        );
    }

    /// An issue already assigned and under way is built with nothing
    /// changed, and the words say only that.
    #[test]
    fn a_build_that_changed_nothing_says_only_handed_off() {
        let mut store = store_with_eng_42();
        let them: User = serde_json::from_str(r#"{"id":"them","name":"Them"}"#).unwrap();
        store.patch_issue(&eng_42(), |i| {
            i.assignee = Some(them.clone());
            i.state.as_mut().unwrap().state_type = Some(StateType::Started);
        });
        let done = picked_up(&mut store, &mut Notes::default());
        assert!(done.requests.is_empty());
        assert_eq!(done.from, done.to);
        assert_eq!(done.summary(), "ENG-42: building");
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
        let requests = build_and_start(&mut store, &mut Notes::default());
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
            "ENG-42: building (assigned to me, still Todo, as its team's states were \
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

    /// What `build_started` did, after handing ENG-42 off with `chosen`.
    fn picked_up_with(chosen: &Chosen) -> PickedUp {
        let mut store = store_with_eng_42();
        let launch = match build_with(chosen) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        };
        build_started(&mut store, &mut Notes::default(), &launch).unwrap()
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

    /// The words name the agent lineup started and the profile folder it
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
            "ENG-42: building with Claude Code under ~/.claude-acme (assigned to me, \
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
            "ENG-42: building with mytool (assigned to me, Todo → In Progress)"
        );
    }

    /// With no agent chosen in the settings, the recipe chose it, so the
    /// words name none.
    #[test]
    fn with_no_agent_chosen_the_words_name_none() {
        let done = picked_up_with(&Chosen::default());
        assert_eq!(
            done.summary(),
            "ENG-42: building (assigned to me, Todo → In Progress)"
        );
        assert_eq!((done.agent, done.profile), (None, None));
    }

    /// A build that changed nothing in Linear still names its agent.
    #[test]
    fn a_build_that_changed_nothing_still_names_its_agent() {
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
        let launch = match build(
            &store,
            &[],
            &Notes::default(),
            &eng_42(),
            (&command_mode(Some("run"), &chosen), &BuildChoice::default()),
            false,
            None,
        ) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        };
        let done = build_started(&mut store, &mut Notes::default(), &launch).unwrap();
        assert_eq!(done.summary(), "ENG-42: building with Codex");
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
        build_started(&mut store, &mut notes, &launch).unwrap();
        let left: Vec<&str> = notes.iter().map(|n| n.body.as_str()).collect();
        assert_eq!(left, ["b", "c", "d"]);
    }

    /// An issue lineup does not hold is not built.
    #[test]
    fn handing_off_an_issue_not_loaded_is_refused() {
        let store = store_with_eng_42();
        assert_eq!(
            build(
                &store,
                &[],
                &Notes::default(),
                &IssueId::from("elsewhere"),
                (
                    &command_mode(Some("run"), &Chosen::default()),
                    &BuildChoice::default()
                ),
                false,
                None,
            ),
            Err(Refusal::IssueNotLoaded)
        );
    }

    /// When lineup no longer holds the issue once the command has run,
    /// nothing in Linear changes and the caller is told; the notes that went
    /// along are cleared all the same.
    #[test]
    fn an_issue_no_longer_held_is_left_alone_and_the_caller_told() {
        let mut store = store_with_eng_42();
        let mut notes = notes(&[(Some("ENG-42"), "a")]);
        let launch = launch(&store, &notes);
        store.issues[IssueSource::Team].items.clear();
        assert_eq!(
            build_started(&mut store, &mut notes, &launch),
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
             (`lineup issue show ENG-42` has the description and the comments.)"
        );
        assert_eq!(launch.notes, 2);
    }

    // ------------------------------------------- build, own terminal

    use crate::core::entity::{Checkout, Inspect, Remote, RepoSettings};

    /// Settings for lineup's own terminal: lineup runs in
    /// `/r/here`, the team ENG works in `/r/acme-app`, the agent is Goose,
    /// and the worktree is `worktree` (made in the default folder).
    fn settings(worktree: WorktreeKind) -> BuildSettings {
        BuildSettings {
            terminal: Terminal::Embedded,
            build_command: None,
            here_harness: None,
            here_profile: None,
            here_command: None,
            cmux: "cmux".into(),
            here: PathBuf::from("/r/here"),
            teams: [("ENG".to_string(), vec![PathBuf::from("/r/acme-app")])]
                .into_iter()
                .collect(),
            general: RepoSettings {
                harness: Some("goose".into()),
                worktree: Some(worktree),
                ..RepoSettings::default()
            },
            here_entry: Default::default(),
            repositories: Vec::new(),
        }
    }

    /// What looking at `/r/acme-app` for ENG-42 found: a git repository
    /// with `origin` at `main`, no worktrees, the branch not there yet, and
    /// Goose on `PATH`.
    fn checkout() -> Checkout {
        Checkout {
            issue_id: eng_42(),
            repository: PathBuf::from("/r/acme-app"),
            branch: "me/eng-42-checkout".into(),
            program: "goose".into(),
            git: GitCheck::Repository,
            worktrees: Vec::new(),
            remotes: vec![Remote {
                name: "origin".into(),
                head: Some("main".into()),
            }],
            branch_exists: false,
            program_found: true,
            cmux: None,
            cmux_found: false,
        }
    }

    /// ENG-42's store, with the organisation `acme` on screen.
    fn store_in_acme() -> Store {
        let mut store = store_with_eng_42();
        store.organization =
            Some(serde_json::from_str(r#"{"id":"acme","name":"Acme","urlKey":"acme"}"#).unwrap());
        store
    }

    /// A build of ENG-42 in lineup's own terminal, with `settings`
    /// and what was found, if anything.
    fn embedded_with(
        settings: &BuildSettings,
        looked: Option<&Checkout>,
    ) -> Result<Request, Refusal> {
        build(
            &store_in_acme(),
            &[],
            &Notes::default(),
            &eng_42(),
            (settings, &BuildChoice::default()),
            true,
            looked,
        )
    }

    /// The launch a build of ENG-42 with `settings` and `looked` makes.
    fn embedded_launch(settings: &BuildSettings, looked: &Checkout) -> Launch {
        match embedded_with(settings, Some(looked)) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    /// A build of ENG-42 in lineup's own terminal with `choice`, found as
    /// `looked`.
    fn chosen_launch(settings: &BuildSettings, choice: &BuildChoice, looked: &Checkout) -> Launch {
        match build(
            &store_in_acme(),
            &[],
            &Notes::default(),
            &eng_42(),
            (settings, choice),
            true,
            Some(looked),
        ) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    /// The Build dialog offers every agent and chooses the repository's
    /// own, offers the team's repositories and the one a build would use,
    /// and starts from the message a build would send.
    #[test]
    fn a_build_draft_offers_every_agent_and_the_teams_repositories() {
        let settings = settings(WorktreeKind::Git);
        let draft = prepare_build(
            &store_in_acme(),
            &[],
            &Notes::default(),
            &eng_42(),
            &settings,
            true,
        )
        .unwrap();
        assert_eq!(draft.identifier, "ENG-42");
        assert_eq!(draft.agents.len(), HARNESS_CHOICES.len());
        assert_eq!(draft.agent.as_deref(), Some("goose"));
        assert_eq!(draft.repositories, [PathBuf::from("/r/acme-app")]);
        assert_eq!(draft.repository, PathBuf::from("/r/acme-app"));
        assert_eq!(draft.terminal, Terminal::Embedded);
        assert!(
            draft.prompt.starts_with("Work on ENG-42"),
            "{}",
            draft.prompt
        );
    }

    /// Lineup's own terminal is not offered in a copy of Lineup without it.
    #[test]
    fn a_build_draft_without_the_embedded_terminal_does_not_offer_it() {
        let settings = settings(WorktreeKind::Git);
        let draft = prepare_build(
            &store_in_acme(),
            &[],
            &Notes::default(),
            &eng_42(),
            &settings,
            false,
        )
        .unwrap();
        assert!(!draft.terminals.contains(&Terminal::Embedded));
        assert_eq!(draft.terminal, draft.terminals[0]);
    }

    /// The Build dialog is refused, as a build is, for an issue an agent
    /// already works on.
    #[test]
    fn a_build_draft_is_refused_for_an_issue_with_an_agent() {
        let agents = [found_on("ENG-42", "p1", AgentSource::Herdr)];
        let settings = settings(WorktreeKind::Git);
        assert_eq!(
            prepare_build(
                &store_in_acme(),
                &agents,
                &Notes::default(),
                &eng_42(),
                &settings,
                true
            ),
            Err(Refusal::AgentAlreadyOn("ENG-42".into()))
        );
    }

    /// An agent chosen in the dialog starts in place of the repository's,
    /// without the profile folder that belongs to the repository's; the
    /// written message replaces the drafted one.
    #[test]
    fn a_chosen_agent_starts_without_another_agents_profile_folder() {
        let mut settings = settings(WorktreeKind::Git);
        settings.repositories = vec![(
            PathBuf::from("/r/acme-app"),
            RepoSettings {
                harness: Some("codex".into()),
                harness_profile: Some(folder("/p/codex-acme")),
                ..RepoSettings::default()
            },
        )];
        let choice = BuildChoice {
            harness: Some("claude".into()),
            prompt: Some("Fix the flaky test".into()),
            ..BuildChoice::default()
        };
        let found = Checkout {
            program: "claude".into(),
            ..checkout()
        };
        let launch = chosen_launch(&settings, &choice, &found);
        let agent = launch.agent.unwrap();
        assert_eq!(agent.command, words(&["claude"]));
        assert_eq!(agent.profile, None);
        assert!(
            launch.prompt.starts_with("Fix the flaky test"),
            "{}",
            launch.prompt
        );
    }

    /// Choosing the agent the repository already has keeps its folder.
    #[test]
    fn choosing_the_repositorys_own_agent_keeps_its_folder() {
        let mut settings = settings(WorktreeKind::Git);
        settings.repositories = vec![(
            PathBuf::from("/r/acme-app"),
            RepoSettings {
                harness: Some("codex".into()),
                harness_profile: Some(folder("/p/codex-acme")),
                ..RepoSettings::default()
            },
        )];
        let choice = BuildChoice {
            harness: Some("codex".into()),
            ..BuildChoice::default()
        };
        let found = Checkout {
            program: "codex".into(),
            ..checkout()
        };
        let agent = chosen_launch(&settings, &choice, &found).agent.unwrap();
        assert_eq!(agent.profile, Some(("CODEX_HOME", folder("/p/codex-acme"))));
    }

    /// What an embedded launch says of how it starts.
    fn embedded_of(launch: &Launch) -> &Embedded {
        match &launch.starter {
            Starter::Embedded(embedded) => embedded,
            other => panic!("expected an embedded launch, got {other:?}"),
        }
    }

    /// Without the embedded terminal, the build is refused first, before
    /// the user is known.
    #[test]
    fn an_embedded_build_without_the_embedded_terminal_is_refused() {
        let mut store = store_with_eng_42();
        store.viewer_id = None;
        assert_eq!(
            build(
                &store,
                &[],
                &Notes::default(),
                &eng_42(),
                (&settings(WorktreeKind::Git), &BuildChoice::default()),
                false,
                None
            ),
            Err(Refusal::NoEmbeddedTerminal)
        );
    }

    /// The build first asks to look at the team's repository, for the
    /// issue's branch and the agent's program.
    #[test]
    fn an_embedded_build_first_asks_to_look_at_the_repository() {
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Git), None),
            Ok(Request::Inspect(Inspect {
                issue_id: eng_42(),
                repository: PathBuf::from("/r/acme-app"),
                branch: "me/eng-42-checkout".into(),
                program: "goose".into(),
                cmux: None,
            }))
        );
    }

    /// With no coding agent set, the user is told where to choose one.
    #[test]
    fn an_embedded_build_without_an_agent_is_refused() {
        let mut settings = settings(WorktreeKind::Git);
        settings.general.harness = None;
        let refusal = embedded_with(&settings, None).unwrap_err();
        assert_eq!(refusal, Refusal::NoHarness);
        assert!(refusal.to_string().contains("agent.harness"));
        assert!(refusal.to_string().contains("(g s)"));
    }

    /// A custom agent with no command is refused here as in command mode.
    #[test]
    fn a_custom_agent_without_a_command_is_refused_in_the_embedded_terminal_too() {
        let mut settings = settings(WorktreeKind::Git);
        settings.general.harness = Some("custom".into());
        assert_eq!(
            embedded_with(&settings, None),
            Err(Refusal::NoHarnessCommand)
        );
    }

    /// A git worktree needs Linear's branch name for the issue.
    #[test]
    fn a_git_worktree_needs_a_branch_name() {
        let mut store = store_in_acme();
        store.patch_issue(&eng_42(), |i| i.branch_name = None);
        assert_eq!(
            build(
                &store,
                &[],
                &Notes::default(),
                &eng_42(),
                (&settings(WorktreeKind::Git), &BuildChoice::default()),
                true,
                None
            ),
            Err(Refusal::NoBranchName("ENG-42".into()))
        );
    }

    /// A git worktree is refused for a branch name git cannot make, before
    /// anything changes.
    #[test]
    fn a_git_worktree_needs_a_branch_name_git_can_make() {
        for branch in ["me/", "me/..", "a b"] {
            let mut store = store_in_acme();
            store.patch_issue(&eng_42(), |i| i.branch_name = Some(branch.into()));
            assert_eq!(
                build(
                    &store,
                    &[],
                    &Notes::default(),
                    &eng_42(),
                    (&settings(WorktreeKind::Git), &BuildChoice::default()),
                    true,
                    None
                ),
                Err(Refusal::BadBranchName {
                    identifier: "ENG-42".into(),
                    branch: branch.into()
                }),
                "{branch}"
            );
        }
    }

    /// Notes too long to pass to the agent are refused before anything
    /// changes, naming the issue.
    #[test]
    fn notes_too_long_for_the_embedded_terminal_are_refused() {
        let hand = |notes: &Notes| {
            build(
                &store_in_acme(),
                &[],
                notes,
                &eng_42(),
                (&settings(WorktreeKind::Git), &BuildChoice::default()),
                true,
                None,
            )
        };
        assert_eq!(
            hand(&notes_of_size(PROMPT_LIMIT)),
            Err(Refusal::PromptTooLong("ENG-42".into()))
        );
        assert!(matches!(
            hand(&notes_of_size(1024)),
            Ok(Request::Inspect(_))
        ));
    }

    /// One note about ENG-42 of `size` bytes.
    fn notes_of_size(size: usize) -> Notes {
        notes(&[(Some("ENG-42"), "x".repeat(size).as_str())])
    }

    /// A custom agent whose program is a relative path is refused; a full
    /// path or a name on `PATH` is not.
    #[test]
    fn a_relative_program_is_refused_in_the_embedded_terminal() {
        let mut settings = settings(WorktreeKind::Git);
        settings.general.harness = Some("custom".into());
        settings.general.harness_command = Some("./bin/agent --chat".into());
        assert_eq!(
            embedded_with(&settings, None),
            Err(Refusal::RelativeProgram("./bin/agent".into()))
        );
        for fine in ["/opt/bin/agent", "agent"] {
            settings.general.harness_command = Some(fine.into());
            assert!(
                matches!(embedded_with(&settings, None), Ok(Request::Inspect(_))),
                "{fine}"
            );
        }
    }

    /// A worktree made by a command needs that command.
    #[test]
    fn a_worktree_command_must_be_set() {
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Command), None),
            Err(Refusal::NoWorktreeCommand)
        );
    }

    /// What was found about another repository than the one chosen now is
    /// not trusted: the build asks to look again, at the new one.
    #[test]
    fn a_look_at_another_repository_asks_to_look_again() {
        let mut settings = settings(WorktreeKind::Git);
        settings
            .teams
            .insert("ENG".into(), vec![PathBuf::from("/new")]);
        let old = Checkout {
            repository: PathBuf::from("/old"),
            ..checkout()
        };
        match embedded_with(&settings, Some(&old)) {
            Ok(Request::Inspect(inspect)) => {
                assert_eq!(inspect.repository, PathBuf::from("/new"))
            }
            other => panic!("expected to look again, got {other:?}"),
        }
    }

    /// What was found for another agent or another issue is not trusted
    /// either.
    #[test]
    fn a_look_for_another_agent_or_issue_asks_to_look_again() {
        for stale in [
            Checkout {
                program: "claude".into(),
                ..checkout()
            },
            Checkout {
                issue_id: IssueId::from("other"),
                ..checkout()
            },
            Checkout {
                branch: "me/other".into(),
                ..checkout()
            },
        ] {
            assert!(matches!(
                embedded_with(&settings(WorktreeKind::Git), Some(&stale)),
                Ok(Request::Inspect(_))
            ));
        }
    }

    /// A folder that is not a git repository is refused, naming it.
    #[test]
    fn a_folder_that_is_not_git_is_refused() {
        let found = Checkout {
            git: GitCheck::NotARepository,
            ..checkout()
        };
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Git), Some(&found)),
            Err(Refusal::NotARepository {
                path: "/r/acme-app".into(),
                team: None
            })
        );
    }

    /// A folder inside another git repository is refused, naming that
    /// repository: a branch and a worktree would be made there.
    #[test]
    fn a_folder_inside_another_repository_is_refused() {
        let found = Checkout {
            git: GitCheck::Inside(PathBuf::from("/r")),
            ..checkout()
        };
        let refusal = embedded_with(&settings(WorktreeKind::Git), Some(&found)).unwrap_err();
        assert_eq!(
            refusal,
            Refusal::NotOwnRepository {
                path: "/r/acme-app".into(),
                outer: "/r".into()
            }
        );
        assert_eq!(
            refusal.to_string(),
            "/r/acme-app is inside the git repository /r, not a git repository of its own"
        );
    }

    /// A bare repository, and one git will not work in for its owner, are
    /// refused, each said as such.
    #[test]
    fn a_bare_or_untrusted_repository_is_refused_as_such() {
        for (git, refusal) in [
            (
                GitCheck::Bare,
                Refusal::BareRepository("/r/acme-app".into()),
            ),
            (
                GitCheck::Untrusted,
                Refusal::UntrustedRepository("/r/acme-app".into()),
            ),
        ] {
            let found = Checkout { git, ..checkout() };
            assert_eq!(
                embedded_with(&settings(WorktreeKind::Git), Some(&found)),
                Err(refusal)
            );
        }
    }

    /// When the team has no repositories set and lineup runs in a folder
    /// that is not git, the refusal names the team's setting.
    #[test]
    fn a_team_with_no_entry_names_its_setting_when_here_is_not_git() {
        let mut settings = settings(WorktreeKind::Git);
        settings.teams.clear();
        let found = Checkout {
            repository: PathBuf::from("/r/here"),
            git: GitCheck::NotARepository,
            ..checkout()
        };
        let refusal = embedded_with(&settings, Some(&found)).unwrap_err();
        assert_eq!(
            refusal,
            Refusal::NotARepository {
                path: "/r/here".into(),
                team: Some("ENG".into())
            }
        );
        assert!(refusal.to_string().contains("teams.ENG.repositories"));
    }

    /// An agent whose program is not on `PATH` is refused.
    #[test]
    fn an_agent_not_on_path_is_refused() {
        let found = Checkout {
            program_found: false,
            ..checkout()
        };
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Git), Some(&found)),
            Err(Refusal::NotOnPath("goose".into()))
        );
    }

    /// An issue that already has a worktree in the repository is refused,
    /// naming it.
    #[test]
    fn an_issue_with_a_worktree_is_refused() {
        let found = Checkout {
            worktrees: vec![PathBuf::from("/w/eng-42-old")],
            ..checkout()
        };
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Git), Some(&found)),
            Err(Refusal::WorktreeExists {
                identifier: "ENG-42".into(),
                path: "/w/eng-42-old".into()
            })
        );
    }

    /// The repository's own folder never counts as the issue's worktree,
    /// whatever its name.
    #[test]
    fn the_repositorys_own_folder_does_not_count() {
        let mut settings = settings(WorktreeKind::Git);
        settings
            .teams
            .insert("ENG".into(), vec![PathBuf::from("/r/eng-42-app")]);
        let found = Checkout {
            repository: PathBuf::from("/r/eng-42-app"),
            ..checkout()
        };
        assert!(matches!(
            embedded_with(&settings, Some(&found)),
            Ok(Request::Launch(_))
        ));
    }

    /// A git worktree is refused when the issue's branch is already there.
    #[test]
    fn an_existing_branch_is_refused_for_a_git_worktree() {
        let found = Checkout {
            branch_exists: true,
            ..checkout()
        };
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Git), Some(&found)),
            Err(Refusal::BranchExists {
                branch: "me/eng-42-checkout".into(),
                path: "/r/acme-app".into()
            })
        );
    }

    /// A worktree command makes its own branch, so an existing one is left
    /// to it.
    #[test]
    fn an_existing_branch_is_left_to_a_worktree_command() {
        let mut settings = settings(WorktreeKind::Command);
        settings.general.worktree_command = Some("make-worktree".into());
        let found = Checkout {
            branch_exists: true,
            remotes: Vec::new(),
            ..checkout()
        };
        let launch = embedded_launch(&settings, &found);
        assert_eq!(
            embedded_of(&launch).worktree,
            WorktreePlan::Command("make-worktree".into())
        );
    }

    /// A git worktree needs a remote to be made from.
    #[test]
    fn a_repository_with_no_remote_is_refused() {
        let found = Checkout {
            remotes: Vec::new(),
            ..checkout()
        };
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Git), Some(&found)),
            Err(Refusal::NoRemote("/r/acme-app".into()))
        );
    }

    /// Of several remotes, `origin` is the one.
    #[test]
    fn of_several_remotes_origin_is_used() {
        let found = Checkout {
            remotes: vec![
                Remote {
                    name: "fork".into(),
                    head: Some("dev".into()),
                },
                Remote {
                    name: "origin".into(),
                    head: Some("main".into()),
                },
            ],
            ..checkout()
        };
        let launch = embedded_launch(&settings(WorktreeKind::Git), &found);
        assert!(matches!(
            &embedded_of(&launch).worktree,
            WorktreePlan::Git { remote, head, .. } if remote == "origin" && head == "main"
        ));
    }

    /// Several remotes, none of them `origin`, are refused.
    #[test]
    fn several_remotes_without_origin_are_refused() {
        let remote = |name: &str| Remote {
            name: name.into(),
            head: Some("main".into()),
        };
        let found = Checkout {
            remotes: vec![remote("a"), remote("b")],
            ..checkout()
        };
        assert_eq!(
            embedded_with(&settings(WorktreeKind::Git), Some(&found)),
            Err(Refusal::WhichRemote("/r/acme-app".into()))
        );
    }

    /// A remote whose default branch is not known locally is refused, and
    /// the user is told how to make it known.
    #[test]
    fn a_remote_with_no_default_branch_is_refused() {
        let found = Checkout {
            remotes: vec![Remote {
                name: "origin".into(),
                head: None,
            }],
            ..checkout()
        };
        let refusal = embedded_with(&settings(WorktreeKind::Git), Some(&found)).unwrap_err();
        assert_eq!(
            refusal,
            Refusal::NoDefaultBranch {
                remote: "origin".into(),
                path: "/r/acme-app".into()
            }
        );
        assert!(
            refusal
                .to_string()
                .contains("git remote set-head origin --auto")
        );
    }

    /// The launch names the repository, the git worktree beside it on the
    /// issue's branch from the remote's default branch, `setup`, and the
    /// organisation on screen.
    #[test]
    fn an_embedded_launch_names_its_worktree_and_setup() {
        let mut settings = settings(WorktreeKind::Git);
        settings.general.setup = Some("pnpm install".into());
        let launch = embedded_launch(&settings, &checkout());
        assert_eq!(
            embedded_of(&launch),
            &Embedded {
                repository: PathBuf::from("/r/acme-app"),
                worktree: WorktreePlan::Git {
                    path: PathBuf::from("/r/acme-app-worktrees/eng-42-checkout"),
                    branch: "me/eng-42-checkout".into(),
                    remote: "origin".into(),
                    head: "main".into(),
                },
                setup: Some("pnpm install".into()),
                organization: Some("acme".into()),
            }
        );
        assert_eq!(
            launch.agent.unwrap().command,
            words(&["goose", "run", "-s", "-t"])
        );
    }

    /// The repository's own entry chooses its agent and profile folder.
    #[test]
    fn a_repositorys_own_agent_and_profile_are_used() {
        let mut settings = settings(WorktreeKind::Git);
        settings.repositories = vec![(
            PathBuf::from("/r/acme-app"),
            RepoSettings {
                harness: Some("codex".into()),
                harness_profile: Some(folder("/p/codex-acme")),
                ..RepoSettings::default()
            },
        )];
        let found = Checkout {
            program: "codex".into(),
            ..checkout()
        };
        let agent = embedded_launch(&settings, &found).agent.unwrap();
        assert_eq!(agent.command, words(&["codex"]));
        assert_eq!(agent.profile, Some(("CODEX_HOME", folder("/p/codex-acme"))));
    }

    /// A repository's own custom command wins over `[agent]`'s, so each
    /// repository can start its own launcher; another repository keeps
    /// `[agent]`'s.
    #[test]
    fn a_repositorys_own_custom_command_is_used() {
        let mut settings = settings(WorktreeKind::Git);
        settings.general.harness = Some("custom".into());
        settings.general.harness_command = Some("pi-uprys".into());
        settings.repositories = vec![(
            PathBuf::from("/r/acme-app"),
            RepoSettings {
                harness_command: Some("pi-acme --fast".into()),
                ..RepoSettings::default()
            },
        )];
        let found = Checkout {
            program: "pi-acme".into(),
            ..checkout()
        };
        let agent = embedded_launch(&settings, &found).agent.unwrap();
        assert_eq!(agent.command, words(&["pi-acme", "--fast"]));
        settings.repositories.clear();
        let found = Checkout {
            program: "pi-uprys".into(),
            ..checkout()
        };
        let agent = embedded_launch(&settings, &found).agent.unwrap();
        assert_eq!(agent.command, words(&["pi-uprys"]));
    }

    /// When a worktree is made, the prompt ends by saying it is the issue's
    /// checkout.
    #[test]
    fn the_prompt_says_the_worktree_is_the_checkout() {
        let launch = embedded_launch(&settings(WorktreeKind::Git), &checkout());
        assert!(
            launch.prompt.ends_with(
                "\n\nThis worktree is the checkout for this issue. Do not create another."
            ),
            "{}",
            launch.prompt
        );
    }

    /// With no worktree, the prompt says nothing of one.
    #[test]
    fn with_no_worktree_the_prompt_says_nothing_of_one() {
        let launch = embedded_launch(&settings(WorktreeKind::None), &checkout());
        assert_eq!(embedded_of(&launch).worktree, WorktreePlan::None);
        assert!(!launch.prompt.contains("worktree"), "{}", launch.prompt);
        assert!(
            launch
                .prompt
                .ends_with("has the description and the comments.)")
        );
    }

    /// Once an agent in lineup's own terminal has started, its pane is
    /// the issue's.
    #[test]
    fn an_embedded_build_opens_the_agents_pane_once_started() {
        let mut store = store_in_acme();
        let launch = embedded_launch(&settings(WorktreeKind::Git), &checkout());
        let done = build_started(&mut store, &mut Notes::default(), &launch).unwrap();
        assert_eq!(done.pane.as_deref(), Some("ENG-42"));
    }

    /// The user's build command has no pane of lineup's.
    #[test]
    fn a_command_build_opens_no_pane() {
        let mut store = store_with_eng_42();
        assert_eq!(picked_up(&mut store, &mut Notes::default()).pane, None);
    }

    // ------------------------------------------------------- dock in cmux

    /// lineup on `ttys001` in `pane:1` of `workspace:1`; the agent on
    /// ENG-7 (`surface:7`) alone in `workspace:3`, and the one on ENG-5
    /// (`surface:5`) in `workspace:1`, beside lineup.
    fn dock_tree() -> CmuxTree {
        CmuxTree::parse(&dock_tree_json()).unwrap()
    }

    /// [`dock_tree`] as cmux prints it.
    fn dock_tree_json() -> String {
        r#"{"windows":[{"ref":"window:1","workspaces":[
                {"ref":"workspace:1","title":"linear","panes":[
                    {"ref":"pane:1","surfaces":[{"ref":"surface:1","type":"terminal","tty":"ttys001"}]},
                    {"ref":"pane:2","surfaces":[{"ref":"surface:5","type":"terminal","tty":"ttys005"}]}]},
                {"ref":"workspace:3","title":"ENG-7","panes":[
                    {"ref":"pane:3","surfaces":[{"ref":"surface:7","type":"terminal","tty":"ttys007"}]}]}
            ]}]}"#.to_string()
    }

    /// The three moves that dock `surface:7` from `workspace:3`.
    fn docks_7() -> Vec<CmuxStep> {
        vec![
            CmuxStep::MoveSurface {
                target_pane: "pane:1".into(),
                surface: "surface:7".into(),
                workspace: "workspace:1".into(),
                window: "window:1".into(),
            },
            CmuxStep::SplitOff {
                surface: "surface:7".into(),
                workspace: "workspace:1".into(),
                window: "window:1".into(),
            },
            CmuxStep::CloseIfEmpty {
                workspace: "workspace:3".into(),
                window: "window:1".into(),
            },
        ]
    }

    /// The two moves that send `surface:5` back, named ENG-5.
    fn sends_5_back() -> Vec<CmuxStep> {
        vec![
            CmuxStep::BreakPane {
                surface: "surface:5".into(),
                workspace: "workspace:1".into(),
                window: "window:1".into(),
            },
            CmuxStep::RenameWhenMoved {
                surface: "surface:5".into(),
                from: "workspace:1".into(),
                title: "ENG-5".into(),
                window: "window:1".into(),
            },
        ]
    }

    /// Docking joins the agent to lineup's pane, splits it off to the
    /// right, and closes the workspace it left.
    #[test]
    fn docking_moves_the_agent_beside_lineup() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                None
            ),
            Ok(docks_7())
        );
    }

    /// The workspace the agent left is closed only when a fresh tree shows
    /// it holding nothing: the lone agent's workspace is closed.
    #[test]
    fn the_lone_agents_workspace_is_closed() {
        let after = CmuxTree::parse(
            r#"{"windows":[{"ref":"window:1","workspaces":[{"ref":"workspace:3","panes":[]}]}]}"#,
        )
        .unwrap();
        let steps = dock(
            &dock_tree(),
            "ttys001",
            "surface:7",
            "ENG-7",
            Some("window:1"),
            None,
        )
        .unwrap();
        let Some(CmuxStep::CloseIfEmpty { workspace, window }) = steps.last() else {
            panic!("{steps:?}");
        };
        assert!(after.is_empty_workspace(window, workspace));
    }

    /// A workspace with any other surface, of any kind, is left as it is.
    #[test]
    fn a_workspace_with_any_other_surface_is_left() {
        let after = CmuxTree::parse(
            r#"{"windows":[{"ref":"window:1","workspaces":[{"ref":"workspace:3","panes":[
                {"ref":"pane:4","surfaces":[{"ref":"surface:8","type":"terminal","tty":"ttys008"}]}]}]}]}"#,
        )
        .unwrap();
        assert!(!after.is_empty_workspace("window:1", "workspace:3"));
        let gone = CmuxTree::parse(r#"{"windows":[]}"#).unwrap();
        assert!(!gone.is_empty_workspace("window:1", "workspace:3"));
    }

    /// What lineup docked last, `surface:5` on ENG-5.
    fn docked_5() -> Docked {
        Docked {
            surface: "surface:5".into(),
            identifier: "ENG-5".into(),
        }
    }

    /// The agent lineup docked last goes back first, named after its
    /// issue.
    #[test]
    fn the_agent_docked_before_is_sent_back_first() {
        let mut wanted = sends_5_back();
        wanted.extend(docks_7());
        assert_eq!(
            dock(
                &dock_tree(),
                "/dev/ttys001",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                Some(&docked_5()),
            ),
            Ok(wanted)
        );
    }

    /// An agent beside lineup that lineup did not dock (a split the
    /// user placed there, or one from before a restart) is never moved.
    #[test]
    fn an_agent_lineup_did_not_dock_is_never_sent_back() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                None
            ),
            Ok(docks_7())
        );
    }

    /// What lineup docked but is now elsewhere, or is the one docking,
    /// is left alone.
    #[test]
    fn an_agent_listed_as_docked_but_now_elsewhere_is_left_alone() {
        let this = Docked {
            surface: "surface:7".into(),
            identifier: "ENG-7".into(),
        };
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                Some(&this)
            ),
            Ok(docks_7())
        );
        let elsewhere = Docked {
            surface: "surface:9".into(),
            identifier: "ENG-9".into(),
        };
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                Some(&elsewhere),
            ),
            Ok(docks_7())
        );
    }

    /// When cmux names no window for lineup, nothing moves: no move
    /// could say which window its refs are in.
    #[test]
    fn without_lineups_window_nothing_docks() {
        let tree = CmuxTree::parse(
            &dock_tree_json().replace(r#"{"ref":"window:1","workspaces""#, r#"{"workspaces""#),
        )
        .unwrap();
        assert_eq!(
            dock(&tree, "ttys001", "surface:7", "ENG-7", None, None),
            Err(Refusal::NoWindowRef)
        );
    }

    /// An agent listed in another window than lineup's is refused, and
    /// so is one whose window cmux did not name.
    #[test]
    fn an_agent_in_another_window_is_refused() {
        for window in [Some("window:2"), None] {
            assert_eq!(
                dock(&dock_tree(), "ttys001", "surface:7", "ENG-7", window, None),
                Err(Refusal::OtherWindow("surface:7".into())),
                "{window:?}"
            );
        }
    }

    /// Every move names lineup's window.
    #[test]
    fn every_move_names_lineups_window() {
        let docked = Docked {
            surface: "surface:5".into(),
            identifier: "ENG-5".into(),
        };
        let steps = dock(
            &dock_tree(),
            "ttys001",
            "surface:7",
            "ENG-7",
            Some("window:1"),
            Some(&docked),
        )
        .unwrap();
        assert_eq!(steps.len(), 5);
        for step in steps {
            let args = step.args(Some("workspace:9"));
            let at = args.iter().position(|a| a == "--window").expect("a window");
            assert_eq!(args[at + 1], "window:1", "{args:?}");
        }
    }

    /// lineup's own terminal is never docked, nor sent back as the one
    /// docked before.
    #[test]
    fn lineups_own_terminal_is_never_docked_or_sent_back() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:1",
                "ENG-1",
                Some("window:1"),
                None
            ),
            Err(Refusal::OwnTerminal("surface:1".into()))
        );
        let own = Docked {
            surface: "surface:1".into(),
            identifier: "ENG-1".into(),
        };
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                Some(&own)
            ),
            Ok(docks_7())
        );
    }

    /// An agent already beside lineup is sent back to a workspace named
    /// after its issue.
    #[test]
    fn an_agent_already_beside_lineup_is_sent_back() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:5",
                "ENG-5",
                Some("window:1"),
                None
            ),
            Ok(sends_5_back())
        );
    }

    /// Outside a cmux terminal nothing docks.
    #[test]
    fn outside_a_cmux_terminal_nothing_docks() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys009",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                None
            ),
            Err(Refusal::NotInCmux)
        );
    }

    /// A pane cmux gives no reference cannot be docked into.
    #[test]
    fn a_pane_with_no_ref_cannot_be_docked_into() {
        let tree = CmuxTree::parse(
            r#"{"windows":[{"ref":"window:1","workspaces":[
                {"ref":"workspace:1","panes":[{"surfaces":[{"ref":"surface:1","type":"terminal","tty":"ttys001"}]}]},
                {"ref":"workspace:3","panes":[{"surfaces":[{"ref":"surface:7","type":"terminal","tty":"ttys007"}]}]}
            ]}]}"#,
        )
        .unwrap();
        assert_eq!(
            dock(
                &tree,
                "ttys001",
                "surface:7",
                "ENG-7",
                Some("window:1"),
                None
            ),
            Err(Refusal::NotInCmux)
        );
    }

    /// An agent whose terminal is in no workspace any more is refused.
    #[test]
    fn an_agent_whose_terminal_is_gone_is_refused() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:99",
                "ENG-7",
                Some("window:1"),
                None
            ),
            Err(Refusal::AgentGone("surface:99".into()))
        );
    }

    /// What is not a cmux surface is refused.
    #[test]
    fn a_pane_that_is_not_a_surface_is_refused() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "w1:p1",
                "ENG-7",
                Some("window:1"),
                None
            ),
            Err(Refusal::NotASurface("w1:p1".into()))
        );
    }

    /// An issue that is not an identifier is refused.
    #[test]
    fn an_identifier_that_is_not_one_is_refused() {
        assert_eq!(
            dock(
                &dock_tree(),
                "ttys001",
                "surface:7",
                "ENG-7; x",
                Some("window:1"),
                None
            ),
            Err(Refusal::NotAnIdentifier("ENG-7; x".into()))
        );
    }

    /// The cmux of `terminal = "cmux"`.
    fn a_cmux() -> Cmux {
        Cmux {
            program: "cmux".into(),
            names: vec!["claude".into()],
        }
    }

    /// An agent on `issue` in `pane`, found `source`.
    fn found_on(issue: &str, pane: &str, source: AgentSource) -> AgentLink {
        AgentLink {
            pane: pane.into(),
            workspace: None,
            workspace_label: None,
            agent: "claude".into(),
            status: AgentStatus::Unknown,
            cwd: None,
            issue: Some(issue.into()),
            source,
            window: Some("window:1".into()),
        }
    }

    /// `g w` on a cmux agent, with `terminal = "cmux"`, docks it.
    #[test]
    fn g_w_on_a_cmux_agent_docks_it() {
        let agents = [found_on("ENG-7", "surface:7", AgentSource::Cmux)];
        assert_eq!(
            jump(
                &agents,
                &[],
                None,
                true,
                "ENG-7",
                false,
                None,
                Some(&a_cmux()),
                false
            ),
            Ok(Request::Dock(Dock {
                cmux: a_cmux(),
                identifier: "ENG-7".into(),
                surface: "surface:7".into(),
                window: Some("window:1".into()),
                docked: None,
            }))
        );
    }

    /// With `terminal = "cmux"`, a command's agent still goes to the show
    /// command.
    #[test]
    fn with_terminal_cmux_a_commands_agent_still_goes_to_the_show_command() {
        let agents = [found_on("ENG-7", "w1:p1", AgentSource::Command)];
        assert!(matches!(
            jump(
                &agents,
                &[],
                None,
                true,
                "ENG-7",
                false,
                Some("dock"),
                Some(&a_cmux()),
                false
            ),
            Ok(Request::Show(_))
        ));
    }

    /// With `terminal = "cmux"` and no show command, a command's agent
    /// cannot be reached, and the user is told why in words that fit: not
    /// to set the terminal they have set.
    #[test]
    fn with_terminal_cmux_and_no_show_command_a_commands_agent_is_refused() {
        let agents = [found_on("ENG-7", "w1:p1", AgentSource::Command)];
        let refusal = jump(
            &agents,
            &[],
            None,
            true,
            "ENG-7",
            false,
            None,
            Some(&a_cmux()),
            false,
        )
        .unwrap_err();
        assert_eq!(refusal, Refusal::NotACmuxAgent("ENG-7".into()));
        let words = refusal.to_string();
        assert!(!words.contains("terminal = \"cmux\""), "{words}");
        assert!(words.contains("`show`"), "{words}");
    }

    /// A hosted agent still opens its pane with `terminal = "cmux"`.
    #[test]
    fn a_hosted_agent_still_opens_its_pane_with_terminal_cmux() {
        let h = hosted("ENG-42", AgentStatus::Working);
        assert_eq!(
            jump(
                &[],
                &[h],
                None,
                true,
                "ENG-42",
                false,
                None,
                Some(&a_cmux()),
                false
            ),
            Ok(Request::OpenPane {
                identifier: "ENG-42".into()
            })
        );
    }

    /// Without herdr, a show command or cmux, every way to reach an agent is
    /// named, cmux last.
    #[test]
    fn without_herdr_show_or_cmux_every_way_is_named() {
        let refusal = jump(
            &agents(),
            &[],
            None,
            true,
            "ENG-42",
            false,
            None,
            None,
            false,
        )
        .unwrap_err();
        assert_eq!(refusal, Refusal::NoShowCommand);
        assert!(
            refusal.to_string().ends_with(", or terminal = \"cmux\""),
            "{refusal}"
        );
    }

    // ------------------------------------------------- build, in cmux

    /// Settings for a cmux build: as [`settings`] (Goose, the team ENG in
    /// `/r/acme-app`), with `terminal = "cmux"` and the cmux program `cmux`.
    fn cmux_settings(worktree: WorktreeKind) -> BuildSettings {
        BuildSettings {
            terminal: Terminal::Cmux,
            ..settings(worktree)
        }
    }

    /// What looking for a cmux build found: [`checkout`], with the cmux
    /// program `cmux` found.
    fn cmux_checkout() -> Checkout {
        Checkout {
            cmux: Some("cmux".into()),
            cmux_found: true,
            ..checkout()
        }
    }

    /// A cmux build of ENG-42, from a build with no embedded terminal.
    fn cmux_with(settings: &BuildSettings, looked: Option<&Checkout>) -> Result<Request, Refusal> {
        build(
            &store_in_acme(),
            &[],
            &Notes::default(),
            &eng_42(),
            (settings, &BuildChoice::default()),
            false,
            looked,
        )
    }

    /// A cmux build first asks to look at the repository, and for the
    /// cmux program too.
    #[test]
    fn a_cmux_build_first_asks_to_look_for_cmux_too() {
        assert_eq!(
            cmux_with(&cmux_settings(WorktreeKind::Git), None),
            Ok(Request::Inspect(Inspect {
                issue_id: eng_42(),
                repository: PathBuf::from("/r/acme-app"),
                branch: "me/eng-42-checkout".into(),
                program: "goose".into(),
                cmux: Some("cmux".into()),
            }))
        );
    }

    /// A cmux build needs no embedded terminal: without one it still
    /// asks to look.
    #[test]
    fn a_cmux_build_needs_no_embedded_terminal() {
        assert!(matches!(
            cmux_with(&cmux_settings(WorktreeKind::Git), None),
            Ok(Request::Inspect(_))
        ));
    }

    /// An embedded build looks for no cmux program.
    #[test]
    fn an_embedded_build_looks_for_no_cmux() {
        match embedded_with(&settings(WorktreeKind::Git), None) {
            Ok(Request::Inspect(inspect)) => assert_eq!(inspect.cmux, None),
            other => panic!("{other:?}"),
        }
    }

    /// What was found for another cmux program (the setting changed in
    /// between) is not trusted: the build asks to look again.
    #[test]
    fn a_look_for_another_cmux_program_asks_again() {
        let mut settings = cmux_settings(WorktreeKind::Git);
        settings.cmux = "/opt/cmux".into();
        match cmux_with(&settings, Some(&cmux_checkout())) {
            Ok(Request::Inspect(inspect)) => {
                assert_eq!(inspect.cmux.as_deref(), Some("/opt/cmux"))
            }
            other => panic!("{other:?}"),
        }
        let embedded_look = checkout();
        assert!(matches!(
            cmux_with(&cmux_settings(WorktreeKind::Git), Some(&embedded_look)),
            Ok(Request::Inspect(_))
        ));
    }

    /// A cmux program that was not found is refused, naming its setting,
    /// whether it was a name or a path.
    #[test]
    fn cmux_not_found_is_refused_naming_its_setting() {
        for program in ["cmux", "/opt/cmux"] {
            let mut settings = cmux_settings(WorktreeKind::Git);
            settings.cmux = program.into();
            let looked = Checkout {
                cmux: Some(program.into()),
                cmux_found: false,
                ..checkout()
            };
            let refusal = cmux_with(&settings, Some(&looked)).unwrap_err();
            assert_eq!(refusal, Refusal::CmuxNotFound(program.into()));
            assert!(refusal.to_string().contains("agent.cmux"), "{refusal}");
        }
    }

    /// An identifier that cannot name a workspace is refused, before any
    /// look.
    #[test]
    fn an_identifier_that_cannot_name_a_workspace_is_refused() {
        let mut store = store_in_acme();
        store.issues[IssueSource::Team].items[0].identifier = "ENG-42; x".into();
        assert_eq!(
            build(
                &store,
                &[],
                &Notes::default(),
                &eng_42(),
                (&cmux_settings(WorktreeKind::Git), &BuildChoice::default()),
                false,
                None,
            ),
            Err(Refusal::NotAnIdentifier("ENG-42; x".into()))
        );
    }

    /// A folder that is not git is refused in cmux too.
    #[test]
    fn a_folder_that_is_not_git_is_refused_in_cmux_too() {
        let looked = Checkout {
            git: GitCheck::NotARepository,
            ..cmux_checkout()
        };
        assert!(matches!(
            cmux_with(&cmux_settings(WorktreeKind::Git), Some(&looked)),
            Err(Refusal::NotARepository { .. })
        ));
    }

    /// A cmux launch names the checkout to make, listed under no
    /// organisation, the cmux program, and the agent commands its agents
    /// are listed by; the prompt says the worktree is the checkout.
    #[test]
    fn a_cmux_launch_names_its_checkout_and_agent() {
        let launch = match cmux_with(&cmux_settings(WorktreeKind::Git), Some(&cmux_checkout())) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("{other:?}"),
        };
        let Starter::Cmux(cmux) = &launch.starter else {
            panic!("{launch:?}");
        };
        assert_eq!(cmux.cmux.program, "cmux");
        assert!(cmux.cmux.names.contains(&"claude".to_string()));
        assert!(cmux.cmux.names.contains(&"goose".to_string()));
        assert_eq!(cmux.checkout.repository, PathBuf::from("/r/acme-app"));
        assert!(matches!(cmux.checkout.worktree, WorktreePlan::Git { .. }));
        assert_eq!(cmux.checkout.setup, None);
        assert_eq!(cmux.checkout.organization, None);
        assert!(launch.prompt.ends_with(WORKTREE_LINE), "{}", launch.prompt);
    }

    /// A cmux build has no pane of lineup's once started.
    #[test]
    fn a_cmux_build_has_no_pane_once_started() {
        let launch = match cmux_with(&cmux_settings(WorktreeKind::Git), Some(&cmux_checkout())) {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("{other:?}"),
        };
        let mut store = store_in_acme();
        let done = build_started(&mut store, &mut Notes::default(), &launch).unwrap();
        assert_eq!(done.pane, None);
    }

    /// A cmux launch of ENG-42 whose new terminal is `opened`.
    fn cmux_launch_opened(opened: Option<&str>) -> Launch {
        let mut launch = match cmux_with(&cmux_settings(WorktreeKind::Git), Some(&cmux_checkout()))
        {
            Ok(Request::Launch(launch)) => launch,
            other => panic!("{other:?}"),
        };
        if let Starter::Cmux(cmux) = &mut launch.starter {
            cmux.opened = Some(match opened {
                Some(surface) => Ok(crate::core::entity::Opened {
                    surface: surface.to_string(),
                    window: "window:1".into(),
                }),
                None => Err("Lineup is not running in a cmux terminal".into()),
            });
        }
        launch
    }

    /// A cmux build whose new terminal was found can be docked: the
    /// dock names the cmux program, the issue and that terminal.
    #[test]
    fn a_cmux_build_whose_terminal_was_found_can_be_docked() {
        let mut store = store_in_acme();
        let launch = cmux_launch_opened(Some("surface:9"));
        let Starter::Cmux(cmux) = &launch.starter else {
            panic!("{launch:?}");
        };
        let wanted = Dock {
            cmux: cmux.cmux.clone(),
            identifier: "ENG-42".into(),
            surface: "surface:9".into(),
            window: Some("window:1".into()),
            docked: None,
        };
        let done = build_started(&mut store, &mut Notes::default(), &launch).unwrap();
        assert_eq!(done.dock, Some(wanted));
    }

    /// One whose new terminal was not found has nothing to dock, and says
    /// why.
    #[test]
    fn one_whose_terminal_was_not_found_has_nothing_to_dock() {
        let mut store = store_in_acme();
        let launch = cmux_launch_opened(None);
        let done = build_started(&mut store, &mut Notes::default(), &launch).unwrap();
        assert_eq!(done.dock, None);
        assert_eq!(
            done.undocked.as_deref(),
            Some("Lineup is not running in a cmux terminal")
        );
    }

    /// An embedded or a command build has nothing to dock.
    #[test]
    fn an_embedded_or_command_build_has_nothing_to_dock() {
        let mut store = store_in_acme();
        let launch = embedded_launch(&settings(WorktreeKind::Git), &checkout());
        let done = build_started(&mut store, &mut Notes::default(), &launch).unwrap();
        assert_eq!(done.dock, None);
        let mut store = store_with_eng_42();
        assert_eq!(picked_up(&mut store, &mut Notes::default()).dock, None);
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
            launch_failed: None,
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

    /// A hosted agent that has exited does not stop a build.
    #[test]
    fn an_exited_hosted_agent_does_not_stop_a_build() {
        let exited = vec![hosted("ENG-42", AgentStatus::Done).link()];
        assert!(
            build(
                &store_with_eng_42(),
                &exited,
                &Notes::default(),
                &eng_42(),
                (
                    &command_mode(Some("run"), &Chosen::default()),
                    &BuildChoice::default()
                ),
                false,
                None,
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

    /// A hosted agent whose launch failed marks its row as a failed launch,
    /// not as done, and counts as exited: its issue can be built again.
    #[test]
    fn a_hosted_agent_whose_launch_failed_marks_its_row_so() {
        let mut failed = hosted("ENG-42", AgentStatus::Done);
        failed.launch_failed = Some(crate::core::entity::LaunchFailure {
            step: "running setup".into(),
            reason: "setup ended with exit status 1".into(),
        });
        let rows = hosted_rows(&[failed], Some("acme"));
        assert_eq!(rows.links[0].status, AgentStatus::Failed);
        assert!(
            build(
                &store_with_eng_42(),
                &rows.links,
                &Notes::default(),
                &eng_42(),
                (
                    &command_mode(Some("run"), &Chosen::default()),
                    &BuildChoice::default()
                ),
                false,
                None,
            )
            .is_ok()
        );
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
            jump(&[], &[h], None, true, "eng-42", false, None, None, false),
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
            jump(&[], &[h], None, true, "ENG-42", false, None, None, false),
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
            jump(
                &[],
                &[],
                Some("ENG-42"),
                true,
                "ENG-42",
                false,
                None,
                None,
                false
            ),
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
        let refusal = jump(&[], &[h], None, true, "ENG-42", false, None, None, false).unwrap_err();
        assert_eq!(refusal, Refusal::NotShowable("ENG-42".into()));
        assert_eq!(
            refusal.to_string(),
            "ENG-42's agent runs on, but was started by another version of Lineup: \
             stop it and start it again to show it here"
        );
    }

    /// A copy of Lineup without the embedded terminal says how to get one with it.
    #[test]
    fn a_build_without_the_embedded_terminal_says_so() {
        let h = hosted("ENG-42", AgentStatus::Working);
        let refusal = jump(&[], &[h], None, false, "ENG-42", false, None, None, false).unwrap_err();
        assert_eq!(refusal, Refusal::NoEmbeddedTerminal);
        assert_eq!(
            refusal.to_string(),
            "this copy of Lineup has no embedded terminal, which needs Linux or macOS: install a Lineup release \
             binary for Linux or macOS, or build with `--features agent-terminal`"
        );
    }

    /// A hosted agent is reached through its pane inside herdr too.
    #[test]
    fn a_hosted_agent_is_reached_through_its_pane_inside_herdr_too() {
        let h = hosted("ENG-42", AgentStatus::Working);
        let mut links = agents();
        links.push(h.link());
        assert_eq!(
            jump(&links, &[h], None, true, "ENG-42", true, None, None, false),
            Ok(Request::OpenPane {
                identifier: "ENG-42".into()
            })
        );
    }

    /// With no hosted agent on the issue, `g w` goes where it went before.
    #[test]
    fn with_no_hosted_agent_g_w_goes_where_it_went() {
        assert!(matches!(
            jump(
                &agents(),
                &[],
                None,
                true,
                "ENG-42",
                true,
                None,
                None,
                false
            ),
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
                None,
                false
            ),
            Ok(Request::Show(_))
        ));
    }

    /// Without herdr, a show command or a hosted agent, the user is told every way to reach one.
    #[test]
    fn the_refusal_names_both_ways_to_reach_an_agent() {
        let refusal = jump(
            &agents(),
            &[],
            None,
            true,
            "ENG-42",
            false,
            None,
            None,
            false,
        )
        .unwrap_err();
        assert_eq!(refusal, Refusal::NoShowCommand);
        let words = refusal.to_string();
        assert!(words.contains("lineup agent start"), "{words}");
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

    // ------------------------------------------- g w from the control channel

    /// From the control channel, `g w` asks herdr to focus no agent's pane.
    #[test]
    fn g_w_from_the_control_channel_asks_herdr_to_focus_nothing() {
        assert_eq!(
            jump(&agents(), &[], None, true, "ENG-42", true, None, None, true),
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
                None,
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
                    None,
                    true
                ),
                Err(Refusal::KeyboardOnly),
                "{shown:?}"
            );
        }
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
                None,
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
            jump(&[], &[], None, true, "ENG-42", false, None, None, true),
            jump(&agents(), &[], None, true, "ENG-7", true, None, None, true),
            jump(
                &[],
                &[fresh],
                None,
                false,
                "ENG-42",
                false,
                None,
                None,
                true,
            ),
            jump(&[], &[stale], None, true, "ENG-42", false, None, None, true),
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

    /// From the control channel, `g w` docks no cmux agent beside lineup.
    #[test]
    fn g_w_from_the_control_channel_docks_no_cmux_agent() {
        let agents = [found_on("ENG-7", "surface:7", AgentSource::Cmux)];
        assert_eq!(
            jump(
                &agents,
                &[],
                None,
                true,
                "ENG-7",
                false,
                None,
                Some(&a_cmux()),
                true
            ),
            Err(Refusal::KeyboardOnly)
        );
    }
}
