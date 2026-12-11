use crate::config::{Config, Theme};
use crate::core::entity::*;
use crate::core::message::Message;
pub use crate::core::store::{IssueSource, PerSource, Store, TeamContext};
use crate::core::usecase::Request;
use crate::core::usecase::{self, Refusal};
use crate::interface::tui::grouping::{GroupBy, Preset, Section, group};

mod actions;
mod agents;
mod cursor;
mod edits;
mod frame;
mod front;
mod input;
mod lists;
mod messages;
mod mouse;
mod navigation;
mod notes;
pub use notes::NotesPasting;
mod outbox;
mod palette;
mod pane;
mod popups;
mod restore;
mod settings;
mod sidebar;
mod snapshot;
#[cfg(test)]
mod tests;
mod view;

pub use edits::*;
pub use frame::*;
pub use front::Front;
pub use input::*;
pub use lists::*;
pub use navigation::*;
pub use outbox::*;
pub use pane::*;
pub use settings::SettingsAsk;
pub use sidebar::*;
pub use view::*;

const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// How close to the bottom of the list the cursor must get before the next page
/// is requested.
const PREFETCH_MARGIN: usize = 5;

/// A destination in the sidebar — everything the content pane can be showing.
///
/// Linear's navigation is a tree of places, not a strip of four tabs, and the
/// team a place belongs to is part of the place: `Platform > Cycles` and
/// `Development > Cycles` are different destinations. Carrying the team index
/// here is what lets the sidebar jump between teams without a modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    MyIssues,
    /// The index of saved views.
    Views,
    /// One saved view, by its position in `custom_views`.
    View(usize),
    Team(usize, TeamSection),
    /// A favorite opened in place — a project, cycle, or issue — by its
    /// position in `favorites`. Favorites that point at a view or a team page
    /// use that destination instead, so the sidebar highlights one row.
    Favorite(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamSection {
    Issues,
    Cycles,
    Projects,
    /// Saved views scoped to the team.
    Views,
}

/// What a saved view lists — Linear's Issues / Projects tabs on a Views page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewKind {
    #[default]
    Issues,
    Projects,
}

impl ViewKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Issues => "Issues",
            Self::Projects => "Projects",
        }
    }

    fn of(view: &CustomView) -> Self {
        if view.lists_issues() {
            Self::Issues
        } else {
            Self::Projects
        }
    }
}

/// A clickable chip in a toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    Preset(Preset),
    ViewKind(ViewKind),
}

impl Nav {
    /// The screen this destination opens.
    pub fn screen(&self) -> Screen {
        match self {
            // A project view opens a project list instead; see `App::screen_for`.
            Self::MyIssues | Self::View(_) | Self::Team(_, TeamSection::Issues) => {
                Screen::IssueList
            }
            Self::Views | Self::Team(_, TeamSection::Views) => Screen::ViewList,
            Self::Team(_, TeamSection::Cycles) => Screen::CycleList,
            Self::Team(_, TeamSection::Projects) => Screen::ProjectList,
            // Depends on what the favorite is; `App::activate` opens it.
            Self::Favorite(_) => Screen::ProjectDetail,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Screen {
    IssueList,
    IssueDetail,
    ProjectList,
    ProjectDetail,
    CycleList,
    CycleDetail,
    /// The index of saved views.
    ViewList,
    /// lineup's own settings (`g s`). It is never recorded: a snapshot
    /// taken on it records the screen it was opened from.
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputMode {
    Normal,
    Search,
    Comment,
    NewIssue,
    /// The Build dialog (`b`).
    Build,
    /// Typing a note for the agent.
    Note,
    /// Renaming an issue.
    Title,
    /// Rewriting an issue's description, where there is no `$EDITOR`.
    Description,
    /// Typing a setting's new value on the settings screen.
    Setting,
}

/// The open popup, and what it acts on.
///
/// The change popups hold the issue they were opened on by id: the cursor
/// can move under an open popup when a page lands, and Enter must change the
/// issue the user picked, not whichever one is under the cursor by then.
#[derive(Debug, Clone, PartialEq)]
pub enum Popup {
    None,
    /// The command palette; its query and cursor are in `ViewState::palette`.
    Palette,
    /// Pick how issue lists are grouped.
    GroupBy,
    TeamSelect,
    /// Pick another signed-in Linear workspace.
    WorkspaceSelect,
    /// The filter popup asks for a status, then a priority.
    Filter(FilterKind),
    StatusChange(IssueId),
    PriorityChange(IssueId),
    AssigneeChange(IssueId),
    /// Pick one of the open issue's comments to reply to, edit, or delete.
    CommentPick(CommentAction),
    /// Pick one of a setting's choices.
    SettingChoice(Key),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilterKind {
    Status,
    Priority,
}

pub struct App {
    /// Everything Linear has told us.
    pub store: Store,
    /// Where the user is.
    pub nav: Navigation,
    /// How the screen is shaped around it.
    pub view: ViewState,
    /// What the last frame drew, for hit-testing and page-sized moves.
    pub frame: FrameState,
    /// Requests and effects waiting for the main loop.
    pub outbox: Outbox,
    pub should_quit: bool,
    /// Whether lineup runs inside herdr, which enables the actions that
    /// hand work to its plugin.
    pub herdr: bool,
    /// Whether there is a terminal to lend `$EDITOR`. A headless instance
    /// has none, and edits a description in a field instead.
    pub external_editor: bool,
    /// The agents shown on rows and details: the hosted agents of the
    /// organisation, then `cmux_agents`, then `watched`. Composed by
    /// `compose_agents`.
    pub agents: Vec<crate::core::entity::AgentLink>,
    /// The agents in cmux terminals, as lineup last listed them, while
    /// the terminal is cmux.
    cmux_agents: Vec<crate::core::entity::AgentLink>,
    /// What herdr or the `agents` command last said.
    watched: Vec<crate::core::entity::AgentLink>,
    /// The cmux agent this lineup docked beside itself last, in this
    /// run: the only one a dock ever sends back. Never kept on disk, so
    /// after a restart nothing is sent back until something is docked.
    pub cmux_docked: Option<crate::core::entity::Docked>,
    /// Every host the watcher found, of any organisation.
    hosted: Vec<crate::core::entity::Hosted>,
    /// The hosts of the organisation on screen, exited ones too.
    hosted_here: Vec<crate::core::entity::Hosted>,
    /// Whether this copy of Lineup can show an agent's terminal in a pane.
    pub panes: bool,
    /// The agent's terminal on screen beside the board, if one is open.
    pub pane: Option<PaneView>,
    /// Key presses are swallowed until then: those typed for an agent that
    /// has just ended must not run as the board's bindings.
    pub pane_guard: Option<std::time::Instant>,
    /// Whose hands are on lineup: the control channel's only while the
    /// runtime carries out one of its commands.
    pub hands: Hands,
    /// Whether the control channel was refused during the command it is
    /// carrying out; the runtime takes it after each key.
    pub control_refused: bool,
    /// Whether the control channel has acted since the person last did: a
    /// pane that comes to cover the board then waits for the person rather
    /// than take the keys. Only the person's own input (`event::handle` with
    /// the keyboard's hands) ends it.
    pub control_acted_last: bool,
    /// Notes written for the agent and not yet sent.
    pub notes: Notes,
    /// Notes pasted into an agent's pane that it has not yet said it took.
    pub notes_pasting: Option<NotesPasting>,
    /// Everything a build judges, for the directory lineup runs in;
    /// `None` until the main loop says where that is.
    pub build_settings: Option<crate::core::entity::BuildSettings>,
    /// The command that lists the agents at work, outside herdr.
    pub agents_command: Option<String>,
    /// The command that brings an agent beside lineup or sends it back,
    /// outside herdr.
    pub show: Option<String>,
    /// The issue whose build is under way (its repository is being looked
    /// at, or its agent has not started), and whose hands asked for it: a
    /// person at the keyboard, or the control channel.
    pub building: Option<(IssueId, Hands)>,
    /// What the Build dialog chose for the build under way; the default
    /// (the settings as they are) for one asked without it.
    pub build_choice: crate::core::entity::BuildChoice,
    /// A snapshot being reopened, while it still has steps to take.
    restore: Option<restore::Restore>,
    /// The signed-in Linear workspaces, as the main loop read them.
    pub workspaces: Vec<Workspace>,
    /// The workspace the user picked. The main loop ends this session and
    /// opens a new one there, since nothing loaded here belongs to it.
    pub switch_to: Option<OrganizationId>,

    /// The directory lineup runs in, which config.toml can give its own
    /// team and commands. `None` until the main loop says where that is.
    pub directory: Option<Directory>,
    /// lineup's settings, as config.toml held them when last read or
    /// written.
    pub settings: Settings,
    /// Whether a settings request (a read or a write) is under way. At
    /// most one is, so each change is judged against what the one before
    /// it left.
    pub settings_busy: bool,
    /// What was asked of the settings while a request was under way, in
    /// the order asked; each is done once the answer before it has come.
    pub settings_held: std::collections::VecDeque<SettingsAsk>,
    /// config.toml's path as the settings screen shows it, the home
    /// directory written as `~`. `None` until the main loop says.
    pub config_file: Option<String>,
    /// The path this directory's settings are filed under in config.toml:
    /// as the file spells it when it has an entry here, else the repository
    /// from `~`. `None` while the directory is not known.
    pub settings_directory: Option<String>,

    // Taken from the config by `apply_config`.
    pub theme: Theme,
    pub items_per_page: u32,
    /// The key that moves the keyboard between an agent's pane and lineup.
    pub leave_key: PaneKey,
    default_team: Option<String>,
    /// What the config said when last applied, so a saved setting changes
    /// only what changed in the file. `None` before the first time.
    applied: Option<Applied>,
}

/// What the app takes from the config, as one reading of it said.
#[derive(Debug, Clone, PartialEq)]
struct Applied {
    theme: Theme,
    items_per_page: u32,
    default_team: Option<String>,
    sidebar: bool,
    sidebar_width: u16,
    group_by: GroupBy,
    build_settings: Option<crate::core::entity::BuildSettings>,
    agents_command: Option<String>,
    show: Option<String>,
    leave_key: PaneKey,
}

impl Applied {
    /// What `config` says for lineup running in `directory`. The
    /// directory's own team and commands win over the general ones; with no
    /// directory known there are no commands.
    fn read(config: &Config, directory: Option<&Directory>) -> Self {
        let (team, build_settings, agents_command, show) = match directory {
            Some(Directory { workspace, cwd }) => (
                config
                    .workspace(workspace, cwd)
                    .and_then(|entry| entry.team.clone()),
                Some(config.build_settings(workspace, cwd)),
                config.agents_command(workspace, cwd).map(String::from),
                config.show_command(workspace, cwd).map(String::from),
            ),
            None => (None, None, None, None),
        };
        Self {
            theme: Theme::from_name(config.ui.theme),
            items_per_page: config.ui.items_per_page,
            default_team: team.or_else(|| config.ui.default_team.clone()),
            sidebar: config.ui.sidebar,
            sidebar_width: config.ui.sidebar_width,
            group_by: GroupBy::from_config(config.ui.group_by),
            build_settings,
            agents_command,
            show,
            leave_key: config.agent.leave_key.clone(),
        }
    }
}

/// Where lineup runs: the repository and the directory it was started
/// in, the more specific of which config.toml's `[workspaces]` entry is
/// looked up by.
#[derive(Debug, Clone, PartialEq)]
pub struct Directory {
    pub workspace: std::path::PathBuf,
    pub cwd: std::path::PathBuf,
}

impl App {
    pub fn new(config: &Config) -> Self {
        let mut app = Self {
            store: Store::default(),
            nav: Navigation::default(),
            view: ViewState::new(),
            frame: FrameState::default(),
            outbox: Outbox::default(),
            should_quit: false,
            herdr: false,
            external_editor: false,
            agents: Vec::new(),
            cmux_agents: Vec::new(),
            watched: Vec::new(),
            cmux_docked: None,
            hosted: Vec::new(),
            hosted_here: Vec::new(),
            panes: false,
            pane: None,
            pane_guard: None,
            hands: Hands::Keyboard,
            control_refused: false,
            control_acted_last: false,
            notes: Default::default(),
            notes_pasting: None,
            build_settings: None,
            agents_command: None,
            show: None,
            building: None,
            build_choice: Default::default(),
            restore: None,
            workspaces: Vec::new(),
            switch_to: None,
            directory: None,
            settings: Settings::default(),
            settings_busy: false,
            settings_held: Default::default(),
            config_file: None,
            settings_directory: None,
            // Set by `apply_config` below.
            theme: Theme::from_name(Default::default()),
            items_per_page: 0,
            leave_key: PaneKey::leave_key(DEFAULT_LEAVE_KEY).expect("the default is a key"),
            default_team: None,
            applied: None,
        };
        app.apply_config(config);
        // The config loaded, but not as written. The popup goes on any key,
        // and unlike the status line it outlasts the first page arriving.
        if !config.warnings.is_empty() {
            app.set_error(format!("config.toml:\n{}", config.warnings.join("\n")));
        }
        // The sidebar shows the views and favorites whatever page is open,
        // and every page waits on the teams and on who the user is.
        app.request(usecase::team::load());
        app.request(usecase::user::load());
        let views = usecase::view::reload_views(&mut app.store);
        app.request(views);
        app.request(usecase::favorite::load());
        app
    }

    /// Take on what `config` says: the theme, the page size, the team to
    /// open on, the sidebar and its width, how lists are grouped, and the
    /// build, agents, and show commands for the directory (see
    /// [`Applied::read`]), and where the settings screen files this
    /// directory's settings. The one place config reaches the app: `new` calls
    /// it, the main loop again once it has said where lineup runs, and
    /// again once a setting is saved.
    ///
    /// The first time, everything is taken. After that, only what differs
    /// from the config last applied: a choice made on screen this session
    /// (the sidebar hidden, another grouping) stays unless that very setting
    /// changed in the file. A new page size applies to the next page
    /// fetched; the lists on screen are not fetched again.
    pub fn apply_config(&mut self, config: &Config) {
        self.settings_directory = self
            .directory
            .as_ref()
            .map(|d| config.settings_key(&d.workspace, &d.cwd));
        let next = Applied::read(config, self.directory.as_ref());
        let last = self.applied.replace(next.clone());
        // Whether a setting is taken: the first time, or when it changed.
        let take = |same: fn(&Applied, &Applied) -> bool| {
            last.as_ref().is_none_or(|last| !same(last, &next))
        };
        if take(|a, b| a.theme == b.theme) {
            self.theme = next.theme;
        }
        if take(|a, b| a.items_per_page == b.items_per_page) {
            self.items_per_page = next.items_per_page;
        }
        if take(|a, b| a.default_team == b.default_team) {
            self.default_team = next.default_team.clone();
        }
        if take(|a, b| a.sidebar == b.sidebar) {
            self.view.sidebar.visible = next.sidebar;
        }
        if take(|a, b| a.sidebar_width == b.sidebar_width) {
            self.view.sidebar.width = next.sidebar_width;
        }
        if take(|a, b| a.group_by == b.group_by) {
            self.view.group_by = next.group_by;
        }
        if take(|a, b| a.build_settings == b.build_settings) {
            self.build_settings = next.build_settings.clone();
        }
        if take(|a, b| a.agents_command == b.agents_command) {
            self.agents_command = next.agents_command.clone();
        }
        if take(|a, b| a.show == b.show) {
            self.show = next.show.clone();
        }
        if take(|a, b| a.leave_key == b.leave_key) {
            self.leave_key = next.leave_key.clone();
        }
    }

    /// The words of every custom agent config.toml sets, under `[agent]`
    /// and for each directory: the programs a listing of agents looks for
    /// besides the built-in ones.
    pub fn custom_commands(&self) -> Vec<&str> {
        self.build_settings
            .as_ref()
            .map(|settings| settings.custom_commands())
            .unwrap_or_default()
    }

    /// Send what a use case asked for, or say why it declined. True when it ran.
    fn run<R: Into<Request>>(&mut self, outcome: Result<R, Refusal>) -> bool {
        match outcome {
            Ok(request) => {
                self.request(request);
                true
            }
            Err(refusal) => {
                self.set_status(refusal.to_string());
                false
            }
        }
    }

    pub fn request(&mut self, req: impl Into<Request>) {
        self.outbox.push(req.into());
    }

    /// Send what a use case asked for, if it asked for anything.
    fn send(&mut self, req: Option<impl Into<Request>>) {
        if let Some(req) = req {
            self.request(req);
        }
    }

    pub fn loading(&self) -> bool {
        self.outbox.inflight > 0
    }

    pub fn team_id(&self) -> Option<TeamId> {
        self.current_team().map(|t| t.id.clone())
    }

    pub fn current_team(&self) -> Option<&Team> {
        self.store.teams.get(self.nav.team)
    }

    pub fn quit(&mut self) {
        self.should_quit = true;
    }

    pub fn open_help(&mut self) {
        self.view.show_help = true;
        self.view.help_scroll = 0;
    }

    pub fn close_help(&mut self) {
        self.view.show_help = false;
    }

    /// Scroll the help overlay. The renderer clamps the offset to what the
    /// overlay can show, so scrolling past the end does not bank rows that
    /// then have to be scrolled back through.
    pub fn scroll_help(&mut self, delta: i16) {
        self.view.help_scroll = self.view.help_scroll.saturating_add_signed(delta);
    }

    /// Begin Linear's `g …` chord; the next key completes it.
    pub fn start_goto_chord(&mut self) {
        self.view.pending_chord = Some('g');
    }

    pub fn end_chord(&mut self) {
        self.view.pending_chord = None;
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.view.status_message = Some(msg.into());
    }

    pub fn clear_status(&mut self) {
        self.view.status_message = None;
    }

    pub fn set_error(&mut self, msg: impl Into<String>) {
        self.view.error_popup = Some(msg.into());
    }

    pub fn dismiss_error(&mut self) {
        self.view.error_popup = None;
    }

    pub fn tick_spinner(&mut self) {
        self.view.spinner_frame = (self.view.spinner_frame + 1) % SPINNER_FRAMES.len();
    }

    pub fn spinner_symbol(&self) -> &'static str {
        SPINNER_FRAMES[self.view.spinner_frame]
    }
}
