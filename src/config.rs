use crate::core::entity::{DEFAULT_LEAVE_KEY, PaneKey};
use crate::core::entity::{
    HARNESS_CHOICES, ProfileFolder, is_full_path, is_program, is_team_key, plain_words,
};
use crate::core::entity::{
    HandoffSettings, RepoSettings, TERMINALS, Terminal, WORKTREES, WorktreeKind,
};
use crate::core::usecase::settings;
use crate::name;
use anyhow::{Context, Result};
use directories::ProjectDirs;
use ratatui::style::Color;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub ui: UiConfig,
    #[serde(default)]
    pub agent: AgentConfig,
    /// Settings for one directory, keyed by its path (`~` allowed).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workspaces: BTreeMap<String, WorkspaceConfig>,
    /// Settings for one team, keyed by its key (`ENG`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub teams: BTreeMap<String, TeamConfig>,
    /// What was wrong with the file as loaded — unknown keys, values out of
    /// range — for the app to surface. Never written back.
    #[serde(skip)]
    pub warnings: Vec<String>,
}

/// The keys each table of `config.toml` understands. A key outside these is
/// almost always a typo, which serde would otherwise ignore without a word.
const KNOWN_KEYS: &[(&str, &[&str])] = &[
    ("", &["auth", "ui", "agent", "workspaces", "teams"]),
    (
        "agent",
        &[
            "control",
            "leave_key",
            "handoff",
            "agents",
            "show",
            "harness",
            "harness_command",
            "harness_profile",
            "terminal",
            "cmux",
            "worktree",
            "worktree_dir",
            "worktree_command",
            "setup",
        ],
    ),
    (
        "auth",
        &["api_key", "oauth_client_id", "oauth_client_secret"],
    ),
    (
        "ui",
        &[
            "default_team",
            "items_per_page",
            "theme",
            "sidebar",
            "sidebar_width",
            "group_by",
        ],
    ),
];

/// Linear's largest page. A bigger `first` is refused by the API.
pub const MAX_ITEMS_PER_PAGE: u32 = 250;
pub const SIDEBAR_WIDTH: std::ops::RangeInclusive<u16> = 18..=48;

/// The keys a `[workspaces."<path>"]` table understands.
const WORKSPACE_KEYS: &[&str] = &[
    "team",
    "handoff",
    "agents",
    "show",
    "harness",
    "harness_command",
    "harness_profile",
    "terminal",
    "worktree",
    "worktree_dir",
    "worktree_command",
    "setup",
];

/// The keys a `[teams.<KEY>]` table understands.
const TEAM_KEYS: &[&str] = &["repositories"];

/// One team's settings: where its issues are worked.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TeamConfig {
    /// The repositories the team's issues are worked in, each a full path
    /// or from `~/`. The first is used unless lineup runs in another.
    #[serde(default)]
    pub repositories: Vec<String>,
}

/// How lineup opens in one directory. An entry here wins over the view
/// remembered for the directory.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    /// The team to open on, by name or key.
    pub team: Option<String>,
    /// The hand-off command for this directory, in place of `[agent]`'s.
    #[serde(default)]
    pub handoff: Option<String>,
    /// The command that lists the agents, in place of `[agent]`'s.
    #[serde(default)]
    pub agents: Option<String>,
    /// The command that shows an agent, in place of `[agent]`'s.
    #[serde(default)]
    pub show: Option<String>,
    /// The coding agent a hand-off starts here, in place of `[agent]`'s.
    #[serde(default)]
    pub harness: Option<String>,
    /// The words of a `custom` agent here, in place of `[agent]`'s.
    /// Checked when the file is loaded.
    #[serde(default)]
    pub harness_command: Option<String>,
    /// The agent's profile folder here, in place of `[agent]`'s.
    #[serde(default)]
    pub harness_profile: Option<String>,
    /// Where a hand-off starts its agent here, in place of `[agent]`'s:
    /// one of `TERMINALS`. Checked when the file is loaded.
    #[serde(default)]
    pub terminal: Option<String>,
    /// How the agent's checkout is made: one of `WORKTREES`. Checked when
    /// the file is loaded.
    #[serde(default)]
    pub worktree: Option<String>,
    /// Where a git worktree is made, relative to the repository.
    #[serde(default)]
    pub worktree_dir: Option<String>,
    /// The shell command that adds the worktree when `worktree` is command.
    #[serde(default)]
    pub worktree_command: Option<String>,
    /// The shell command run in the new worktree before the agent.
    #[serde(default)]
    pub setup: Option<String>,
}

/// How coding agents may work with lineup.
#[derive(Debug, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Whether a running instance takes commands from agents on its control
    /// channel (`lineup tui …`). On unless turned off.
    #[serde(default = "default_true")]
    pub control: bool,
    /// The shell command that starts a coding agent on an issue
    /// (`lineup issue handoff`). Unset, there is no hand-off.
    #[serde(default)]
    pub handoff: Option<String>,
    /// The shell command that prints the agents at work, as JSON in the
    /// shape of the herdr plugin's `agents.json`. Outside herdr it is how
    /// lineup knows which issues have an agent.
    #[serde(default)]
    pub agents: Option<String>,
    /// The shell command that brings an agent beside lineup, or sends
    /// it back (`g w` outside herdr).
    #[serde(default)]
    pub show: Option<String>,
    /// The coding agent a hand-off starts: one of the ids in
    /// `HARNESS_CHOICES`. Checked when the file is loaded.
    #[serde(default)]
    pub harness: Option<String>,
    /// The words that start the agent when `harness` is `custom`.
    #[serde(default)]
    pub harness_command: Option<String>,
    /// The folder the agent keeps its account in.
    #[serde(default)]
    pub harness_profile: Option<String>,
    /// Where a hand-off starts its agent: one of `TERMINALS`. Checked when
    /// the file is loaded.
    #[serde(default)]
    pub terminal: Option<String>,
    /// The cmux program, for `terminal = "cmux"`: a name found on `PATH` or
    /// a full path (`entity::is_program`). Checked when the file is loaded;
    /// `[agent]` only.
    #[serde(default)]
    pub cmux: Option<String>,
    /// How the agent's checkout is made: one of `WORKTREES`. Checked when
    /// the file is loaded.
    #[serde(default)]
    pub worktree: Option<String>,
    /// Where a git worktree is made, relative to the repository.
    #[serde(default)]
    pub worktree_dir: Option<String>,
    /// The shell command that adds the worktree when `worktree` is command.
    #[serde(default)]
    pub worktree_command: Option<String>,
    /// The shell command run in the new worktree before the agent.
    #[serde(default)]
    pub setup: Option<String>,
    /// The key that moves the keyboard between an agent's terminal and
    /// lineup, as the file spells it (`leave_key`), spelled as
    /// `PaneKey::leave_key` reads it. A value that does not read as a key
    /// fails the load ([`Config::parse`]).
    #[serde(rename = "leave_key", default = "default_leave_key")]
    leave_key_text: String,
    /// `leave_key` read as a key, once, when the file is loaded. Never
    /// written: the file keeps its own spelling.
    #[serde(skip, default = "default_leave_pane_key")]
    pub leave_key: PaneKey,
}

fn default_leave_key() -> String {
    DEFAULT_LEAVE_KEY.to_string()
}

fn default_leave_pane_key() -> PaneKey {
    PaneKey::leave_key(DEFAULT_LEAVE_KEY).expect("the default is a key")
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            control: true,
            handoff: None,
            agents: None,
            show: None,
            harness: None,
            harness_command: None,
            harness_profile: None,
            terminal: None,
            cmux: None,
            worktree: None,
            worktree_dir: None,
            worktree_command: None,
            setup: None,
            leave_key_text: default_leave_key(),
            leave_key: default_leave_pane_key(),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AuthConfig {
    pub api_key: Option<String>,
    pub oauth_client_id: Option<String>,
    pub oauth_client_secret: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UiConfig {
    pub default_team: Option<String>,
    #[serde(default = "default_items_per_page")]
    pub items_per_page: u32,
    #[serde(default)]
    pub theme: ThemeName,
    /// Show the navigation sidebar. It hides itself on narrow terminals
    /// regardless, so this is the preference, not the current state.
    #[serde(default = "default_true")]
    pub sidebar: bool,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: u16,
    /// How a list groups its issues out of the box.
    #[serde(default)]
    pub group_by: GroupByName,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            default_team: None,
            items_per_page: default_items_per_page(),
            theme: ThemeName::default(),
            sidebar: default_true(),
            sidebar_width: default_sidebar_width(),
            group_by: GroupByName::default(),
        }
    }
}

/// `path` with a leading `~/` taken as the home directory.
fn expand_home(path: &str) -> PathBuf {
    let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
    expand_home_with(path, home.as_deref())
}

/// `path` with a leading `~/` taken as `home`. With no home directory found,
/// the path is left as written: a hand-off refuses a profile folder still
/// written from `~/` with a message that names the missing home.
fn expand_home_with(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// A command as configured; a blank one counts as none.
fn set(command: &Option<String>) -> Option<&str> {
    command.as_deref().filter(|c| !c.trim().is_empty())
}

fn unknown_keys(table: &toml::Table) -> Vec<String> {
    let mut unknown = Vec::new();
    for (section, known) in KNOWN_KEYS {
        let keys = if section.is_empty() {
            Some(table)
        } else {
            table.get(*section).and_then(toml::Value::as_table)
        };
        for key in keys.into_iter().flat_map(|t| t.keys()) {
            if !known.contains(&key.as_str()) {
                let path = if section.is_empty() {
                    key.clone()
                } else {
                    format!("{section}.{key}")
                };
                unknown.push(format!("unknown key `{path}` is ignored"));
            }
        }
    }
    let workspaces = table.get("workspaces").and_then(toml::Value::as_table);
    for (path, entry) in workspaces.into_iter().flatten() {
        let keys = entry.as_table().into_iter().flat_map(|t| t.keys());
        for key in keys.filter(|k| !WORKSPACE_KEYS.contains(&k.as_str())) {
            unknown.push(format!(
                "unknown key `workspaces.\"{path}\".{key}` is ignored"
            ));
        }
    }
    let teams = table.get("teams").and_then(toml::Value::as_table);
    for (team, entry) in teams.into_iter().flatten() {
        let keys = entry.as_table().into_iter().flat_map(|t| t.keys());
        for key in keys.filter(|k| !TEAM_KEYS.contains(&k.as_str())) {
            unknown.push(format!("unknown key `teams.{team}.{key}` is ignored"));
        }
    }
    unknown
}

fn default_items_per_page() -> u32 {
    50
}

fn default_true() -> bool {
    true
}

fn default_sidebar_width() -> u16 {
    26
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupByName {
    #[default]
    Status,
    Assignee,
    Priority,
    Project,
    None,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeName {
    #[default]
    Default,
    Light,
    Ocean,
}

/// Runtime color theme derived from ThemeName.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub accent: Color,
    pub secondary: Color,
    pub muted: Color,
    pub warning: Color,
    pub error: Color,
    pub success: Color,
    pub text: Color,
    pub text_dim: Color,
    pub border: Color,
    pub highlight_fg: Color,

    /// Background of the selected row. A tinted band reads far better than the
    /// reverse-video block a terminal gives you by default, and it leaves the
    /// row's own colours (status, priority, labels) legible instead of
    /// inverting them into mud.
    pub selection_bg: Color,
    /// Background of a group header band and of the sidebar's active entry.
    pub surface: Color,
    /// Background behind inline code and fenced blocks.
    pub code_bg: Color,
    /// Background of a label chip.
    pub chip_bg: Color,

    // Priority colors
    pub pri_urgent: Color,
    pub pri_high: Color,
    pub pri_medium: Color,
    pub pri_low: Color,
}

impl Theme {
    pub fn from_name(name: ThemeName) -> Self {
        match name {
            ThemeName::Default => Self::dark(),
            ThemeName::Light => Self::light(),
            ThemeName::Ocean => Self::ocean(),
        }
    }

    fn dark() -> Self {
        Self {
            accent: Color::Rgb(126, 138, 240),
            secondary: Color::Rgb(180, 140, 255),
            muted: Color::Rgb(110, 114, 126),
            warning: Color::Yellow,
            error: Color::Red,
            success: Color::Green,
            text: Color::White,
            text_dim: Color::Gray,
            border: Color::Rgb(60, 62, 70),
            highlight_fg: Color::White,
            selection_bg: Color::Rgb(40, 42, 54),
            surface: Color::Rgb(28, 28, 32),
            code_bg: Color::Rgb(38, 38, 44),
            chip_bg: Color::Rgb(45, 45, 52),
            pri_urgent: Color::Red,
            pri_high: Color::Rgb(255, 165, 0),
            pri_medium: Color::Yellow,
            pri_low: Color::Blue,
        }
    }

    fn light() -> Self {
        Self {
            accent: Color::Blue,
            secondary: Color::Magenta,
            muted: Color::Gray,
            warning: Color::Rgb(200, 150, 0),
            error: Color::Red,
            success: Color::Green,
            text: Color::Black,
            text_dim: Color::DarkGray,
            border: Color::Rgb(205, 205, 210),
            highlight_fg: Color::Black,
            selection_bg: Color::Rgb(225, 228, 240),
            surface: Color::Rgb(240, 240, 244),
            code_bg: Color::Rgb(233, 233, 238),
            chip_bg: Color::Rgb(228, 228, 234),
            pri_urgent: Color::Red,
            pri_high: Color::Rgb(200, 100, 0),
            pri_medium: Color::Rgb(180, 150, 0),
            pri_low: Color::Blue,
        }
    }

    fn ocean() -> Self {
        Self {
            accent: Color::Rgb(100, 200, 255),
            secondary: Color::Rgb(180, 140, 255),
            muted: Color::Rgb(80, 80, 100),
            warning: Color::Rgb(255, 200, 80),
            error: Color::Rgb(255, 100, 100),
            success: Color::Rgb(100, 220, 150),
            text: Color::Rgb(220, 230, 240),
            text_dim: Color::Rgb(140, 150, 170),
            border: Color::Rgb(55, 72, 96),
            highlight_fg: Color::Rgb(240, 245, 255),
            selection_bg: Color::Rgb(30, 48, 70),
            surface: Color::Rgb(21, 32, 46),
            code_bg: Color::Rgb(28, 42, 60),
            chip_bg: Color::Rgb(34, 50, 70),
            pri_urgent: Color::Rgb(255, 80, 80),
            pri_high: Color::Rgb(255, 165, 80),
            pri_medium: Color::Rgb(255, 220, 80),
            pri_low: Color::Rgb(80, 160, 255),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path()?)
    }

    /// The config in the file at `path`; an absent file is the defaults.
    pub fn load_from(path: &Path) -> Result<Self> {
        if path.exists() {
            let contents = fs::read_to_string(path)
                .with_context(|| format!("Failed to read config: {}", path.display()))?;
            Self::parse(&contents)
        } else {
            Ok(Self::default())
        }
    }

    /// Parse `config.toml`, then check what serde lets through: unknown keys,
    /// and values the app would otherwise only trip over later.
    pub fn parse(contents: &str) -> Result<Self> {
        let mut config: Self = toml::from_str(contents).context("Failed to parse config")?;
        let table: toml::Table = toml::from_str(contents).context("Failed to parse config")?;
        config.warnings = unknown_keys(&table);
        // Fail the load: no default stands in for a key that is not one.
        config.agent.leave_key =
            PaneKey::leave_key(&config.agent.leave_key_text).map_err(|reason| {
                anyhow::anyhow!(
                    "Failed to parse config: agent.leave_key = \"{}\": {reason}",
                    config.agent.leave_key_text
                )
            })?;
        config.validate();
        config.check_harness()?;
        config.check_choices()?;
        config.check_cmux()?;
        config.check_teams(&table)?;
        for warning in &config.warnings {
            tracing::warn!(%warning, "config.toml");
        }
        Ok(config)
    }

    fn validate(&mut self) {
        let per_page = self.ui.items_per_page;
        if !(1..=MAX_ITEMS_PER_PAGE).contains(&per_page) {
            self.ui.items_per_page = per_page.clamp(1, MAX_ITEMS_PER_PAGE);
            self.warnings.push(format!(
                "ui.items_per_page = {per_page} is outside 1–{MAX_ITEMS_PER_PAGE}; using {}",
                self.ui.items_per_page
            ));
        }
        let width = self.ui.sidebar_width;
        if !SIDEBAR_WIDTH.contains(&width) {
            self.ui.sidebar_width = width.clamp(*SIDEBAR_WIDTH.start(), *SIDEBAR_WIDTH.end());
            self.warnings.push(format!(
                "ui.sidebar_width = {width} is outside {}–{}; using {}",
                SIDEBAR_WIDTH.start(),
                SIDEBAR_WIDTH.end(),
                self.ui.sidebar_width
            ));
        }
    }

    /// Refuse an agent off the list and a custom command that is not plain
    /// words, naming the key. Nothing is guessed: a bad value fails the load.
    fn check_harness(&self) -> Result<()> {
        let agents = std::iter::once(("agent.harness".to_string(), &self.agent.harness)).chain(
            self.workspaces
                .iter()
                .map(|(path, entry)| (format!("workspaces.\"{path}\".harness"), &entry.harness)),
        );
        for (key, value) in agents {
            if let Some(value) = set(value)
                && !HARNESS_CHOICES.contains(&value)
            {
                anyhow::bail!(
                    "{key} = \"{value}\" in config.toml must be one of {}",
                    HARNESS_CHOICES.join(", ")
                );
            }
        }
        let commands = std::iter::once((
            "agent.harness_command".to_string(),
            &self.agent.harness_command,
        ))
        .chain(self.workspaces.iter().map(|(path, entry)| {
            (
                format!("workspaces.\"{path}\".harness_command"),
                &entry.harness_command,
            )
        }));
        for (key, value) in commands {
            if let Some(command) = set(value)
                && plain_words(command).is_err()
            {
                anyhow::bail!(
                    "{key} in config.toml may only hold plain words separated by spaces; put an argument with a space or a quote in a wrapper script; the command may not start with -"
                );
            }
        }
        Ok(())
    }

    /// Refuse a terminal or a worktree off its list, under `[agent]` or a
    /// directory, naming the key and the value, as `harness` is.
    fn check_choices(&self) -> Result<()> {
        let entries = std::iter::once((
            "agent".to_string(),
            &self.agent.terminal,
            &self.agent.worktree,
        ))
        .chain(self.workspaces.iter().map(|(path, entry)| {
            (
                format!("workspaces.\"{path}\""),
                &entry.terminal,
                &entry.worktree,
            )
        }));
        for (table, terminal, worktree) in entries {
            for (name, value, choices) in [
                ("terminal", terminal, TERMINALS),
                ("worktree", worktree, WORKTREES),
            ] {
                if let Some(value) = set(value)
                    && !choices.contains(&value)
                {
                    anyhow::bail!(
                        "{table}.{name} = \"{value}\" in config.toml must be one of {}",
                        choices.join(", ")
                    );
                }
            }
        }
        Ok(())
    }

    /// Refuse a cmux program that is neither a name nor a full path, naming
    /// the key, as the Settings screen refuses it.
    fn check_cmux(&self) -> Result<()> {
        if let Some(program) = set(&self.agent.cmux)
            && let Err(reason) = is_program(program)
        {
            anyhow::bail!("agent.cmux = \"{program}\" in config.toml: {reason}");
        }
        Ok(())
    }

    /// Refuse a team key that is not upper-case letters and digits, an empty
    /// list of repositories, and a repository that is neither a full path
    /// nor from `~/`, naming the key. `table` is the file as read, so a list
    /// written empty is told from one not written at all.
    fn check_teams(&self, table: &toml::Table) -> Result<()> {
        for (team, entry) in &self.teams {
            let key = format!("teams.{team}.repositories");
            if !is_team_key(team) {
                anyhow::bail!(
                    "{key} in config.toml: a team key is upper-case letters and digits, as in ENG"
                );
            }
            let written = table
                .get("teams")
                .and_then(|teams| teams.get(team))
                .and_then(|entry| entry.get("repositories"))
                .is_some();
            if written && entry.repositories.is_empty() {
                anyhow::bail!("{key} in config.toml is empty: unset it instead");
            }
            if let Some(path) = entry.repositories.iter().find(|p| !is_full_path(p)) {
                anyhow::bail!(
                    "{key} in config.toml: each path must be a full path or start with ~/, \
                     not {path}"
                );
            }
        }
        Ok(())
    }

    /// The entry that applies to `cwd`, of the repository `workspace`: see
    /// [`settings::directory_entry`].
    pub fn workspace(&self, workspace: &Path, cwd: &Path) -> Option<&WorkspaceConfig> {
        self.workspace_key(workspace, cwd)
            .and_then(|key| self.workspaces.get(key))
    }

    /// The path [`Config::workspace`]'s entry is filed under, as the file
    /// spells it (`~/dev/storefront`). Every path is resolved first, so `~`,
    /// a symbolic link, or another spelling of one folder is that folder.
    pub fn workspace_key(&self, workspace: &Path, cwd: &Path) -> Option<&str> {
        settings::directory_entry(
            &self.directory_entries(),
            &resolve(workspace.to_path_buf()),
            &resolve(cwd.to_path_buf()),
        )
    }

    /// The key a change to the folder `folder` names outright is filed
    /// under ([`settings::named_entry`]): the spelling the file has for that
    /// folder's own entry, else `folder` from `~` when it is under the home
    /// directory, else `folder` as an absolute path.
    pub fn named_key(&self, folder: &Path) -> String {
        settings::named_entry(&self.directory_entries(), &resolve(folder.to_path_buf()))
            .map_or_else(|| home_relative(folder), String::from)
    }

    /// Every `[workspaces."<path>"]` entry, its folder resolved.
    fn directory_entries(&self) -> Vec<settings::DirectoryEntry<'_>> {
        self.workspaces
            .keys()
            .map(|key| settings::DirectoryEntry {
                spelled: key,
                folder: resolve(expand_home(key)),
            })
            .collect()
    }

    /// The key the settings for `cwd`, of the repository `workspace`, are
    /// filed under: the spelling the file already has for the entry that
    /// applies ([`Config::workspace_key`]), else `workspace` from `~` when
    /// it is under the home directory, else `workspace` as an absolute path.
    /// The Settings screen and `lineup config` both file a directory's
    /// settings here, given the folder and its repository alike, so they
    /// reach one entry from any subfolder and neither makes a second entry
    /// for one directory.
    pub fn settings_key(&self, workspace: &Path, cwd: &Path) -> String {
        self.workspace_key(workspace, cwd)
            .map_or_else(|| home_relative(workspace), String::from)
    }

    /// The hand-off command for `workspace` (or `cwd`): the directory's own,
    /// else the one under `[agent]`. A blank command counts as none.
    pub fn handoff_command(&self, workspace: &Path, cwd: &Path) -> Option<&str> {
        self.workspace(workspace, cwd)
            .and_then(|entry| set(&entry.handoff))
            .or_else(|| set(&self.agent.handoff))
    }

    /// Where a hand-off for `workspace` (or `cwd`) starts its agent: the
    /// directory's own `terminal`, else `[agent]`'s, else the rule: the
    /// hand-off command when one is set for the directory, else lineup's
    /// own terminal. A blank value counts as none.
    pub fn terminal(&self, workspace: &Path, cwd: &Path) -> Terminal {
        let set_here = self
            .workspace(workspace, cwd)
            .and_then(|entry| set(&entry.terminal))
            .or_else(|| set(&self.agent.terminal));
        match set_here {
            Some(id) => Terminal::from_id(id)
                .unwrap_or_else(|| panic!("terminal {id:?} passed the load's check")),
            None if self.handoff_command(workspace, cwd).is_some() => Terminal::Command,
            None => Terminal::Embedded,
        }
    }

    /// Everything a hand-off judges, for lineup run in `cwd` of the
    /// repository `workspace`. `here` is `workspace`; it, each team's
    /// repositories, and each directory's path are expanded from `~/` and
    /// resolved as [`Config::workspace_key`] resolves them, a path that does
    /// not exist kept as written so a refusal can name it. The values for
    /// `terminal = "command"` are those of the accessors above.
    pub fn handoff_settings(&self, workspace: &Path, cwd: &Path) -> HandoffSettings {
        HandoffSettings {
            terminal: self.terminal(workspace, cwd),
            handoff: self.handoff_command(workspace, cwd).map(String::from),
            here_harness: self.harness(workspace, cwd).map(String::from),
            here_profile: self.harness_profile(workspace, cwd),
            here_command: self.harness_command(workspace, cwd).map(String::from),
            cmux: self.cmux_program(),
            here: resolve(workspace.to_path_buf()),
            teams: self
                .teams
                .iter()
                .map(|(key, team)| {
                    let paths = team
                        .repositories
                        .iter()
                        .map(|path| resolve(expand_home(path)))
                        .collect();
                    (key.clone(), paths)
                })
                .collect(),
            general: repo_settings(
                &self.agent.harness,
                &self.agent.harness_command,
                &self.agent.harness_profile,
                &self.agent.worktree,
                &self.agent.worktree_dir,
                &self.agent.worktree_command,
                &self.agent.setup,
            ),
            here_entry: self
                .workspace(workspace, cwd)
                .map(|entry| {
                    repo_settings(
                        &entry.harness,
                        &entry.harness_command,
                        &entry.harness_profile,
                        &entry.worktree,
                        &entry.worktree_dir,
                        &entry.worktree_command,
                        &entry.setup,
                    )
                })
                .unwrap_or_default(),
            repositories: self
                .workspaces
                .iter()
                .map(|(path, entry)| {
                    let settings = repo_settings(
                        &entry.harness,
                        &entry.harness_command,
                        &entry.harness_profile,
                        &entry.worktree,
                        &entry.worktree_dir,
                        &entry.worktree_command,
                        &entry.setup,
                    );
                    (resolve(expand_home(path)), settings)
                })
                .collect(),
        }
    }

    /// The coding agent a hand-off starts for `workspace` (or `cwd`): the
    /// directory's own, else the one under `[agent]`. A blank one counts as
    /// none.
    pub fn harness(&self, workspace: &Path, cwd: &Path) -> Option<&str> {
        self.workspace(workspace, cwd)
            .and_then(|entry| set(&entry.harness))
            .or_else(|| set(&self.agent.harness))
    }

    /// The words of the custom agent for `workspace` (or `cwd`): the
    /// directory's own, else `[agent]`'s. A blank one counts as none.
    pub fn harness_command(&self, workspace: &Path, cwd: &Path) -> Option<&str> {
        self.workspace(workspace, cwd)
            .and_then(|entry| set(&entry.harness_command))
            .or_else(|| set(&self.agent.harness_command))
    }

    /// The cmux program (`agent.cmux`, `[agent]` only), `cmux` unless set,
    /// with a leading `~/` taken as the home directory.
    pub fn cmux_program(&self) -> String {
        let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
        self.cmux_program_with(home.as_deref())
    }

    /// [`Config::cmux_program`], with `home` as the home directory. A home
    /// that is not UTF-8 is not used: the program stays as written, and a
    /// hand-off then refuses it naming `agent.cmux`.
    fn cmux_program_with(&self, home: Option<&Path>) -> String {
        let program = set(&self.agent.cmux).unwrap_or("cmux");
        match (program.strip_prefix("~/"), home.and_then(Path::to_str)) {
            (Some(rest), Some(home)) => format!("{}/{rest}", home.trim_end_matches('/')),
            _ => program.to_string(),
        }
    }

    /// The agent's profile folder for `workspace` (or `cwd`), chosen as the
    /// agent is, with a leading `~/` taken as the home directory; shown with
    /// the home directory written as `~`.
    pub fn harness_profile(&self, workspace: &Path, cwd: &Path) -> Option<ProfileFolder> {
        let profile = self
            .workspace(workspace, cwd)
            .and_then(|entry| set(&entry.harness_profile))
            .or_else(|| set(&self.agent.harness_profile))?;
        let path = expand_home(profile);
        Some(ProfileFolder {
            shown: home_relative(&path),
            path,
        })
    }

    /// The command that lists the agents, chosen as the hand-off command is.
    pub fn agents_command(&self, workspace: &Path, cwd: &Path) -> Option<&str> {
        self.workspace(workspace, cwd)
            .and_then(|entry| set(&entry.agents))
            .or_else(|| set(&self.agent.agents))
    }

    /// The command that shows an agent, chosen as the hand-off command is.
    pub fn show_command(&self, workspace: &Path, cwd: &Path) -> Option<&str> {
        self.workspace(workspace, cwd)
            .and_then(|entry| set(&entry.show))
            .or_else(|| set(&self.agent.show))
    }

    pub fn config_dir() -> Result<PathBuf> {
        let dirs = ProjectDirs::from(name::QUALIFIER, name::ORGANIZATION, name::APPLICATION)
            .context("Failed to determine config directory")?;
        Ok(dirs.config_dir().to_path_buf())
    }

    pub fn path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("config.toml"))
    }
}

/// The hand-off settings one entry sets, a blank value counting as none,
/// the home directory expanded in its folders. A worktree value has passed
/// the load's check ([`Config::parse`]), so one off the list is a bug.
fn repo_settings(
    harness: &Option<String>,
    harness_command: &Option<String>,
    harness_profile: &Option<String>,
    worktree: &Option<String>,
    worktree_dir: &Option<String>,
    worktree_command: &Option<String>,
    setup: &Option<String>,
) -> RepoSettings {
    RepoSettings {
        harness: set(harness).map(String::from),
        harness_command: set(harness_command).map(String::from),
        harness_profile: set(harness_profile).map(|profile| {
            let path = expand_home(profile);
            ProfileFolder {
                shown: home_relative(&path),
                path,
            }
        }),
        worktree: set(worktree).map(|id| {
            WorktreeKind::from_id(id)
                .unwrap_or_else(|| panic!("worktree {id:?} passed the load's check"))
        }),
        worktree_dir: set(worktree_dir).map(expand_home),
        worktree_command: set(worktree_command).map(String::from),
        setup: set(setup).map(String::from),
    }
}

/// `path` resolved to the real folder when it exists (so `~`, a symbolic
/// link, or another spelling of one folder is that folder), else as given.
fn resolve(path: PathBuf) -> PathBuf {
    fs::canonicalize(&path).unwrap_or(path)
}

/// `path` as a person writes it: under the home directory, from `~/` as
/// config.toml spells it (the rest keeps the platform's separators, so
/// `~/dev\app` on Windows), else as it is.
pub fn home_relative(path: &Path) -> String {
    let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
    match home.as_deref().map(|home| path.strip_prefix(home)) {
        Some(Ok(rest)) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(Ok(rest)) => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// The directory `typed` names, as an absolute path: `~` is the home
/// directory and a relative path (`.`) is taken from `cwd`. A path that
/// exists is resolved to its real one; one that does not yet is used as
/// written, without its `.` segments.
pub fn directory_named(typed: &str, cwd: &Path) -> Result<PathBuf> {
    let path = match typed.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let home = directories::BaseDirs::new()
                .context("Failed to determine the home directory")?
                .home_dir()
                .to_path_buf();
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(typed),
    };
    let path = cwd.join(path);
    if path.exists() {
        return fs::canonicalize(&path)
            .with_context(|| format!("Failed to resolve {}", path.display()));
    }
    Ok(path.components().collect())
}

/// The text of the config file at `path`, or `None` when there is no file.
pub fn read_file(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Failed to read config: {}", path.display())),
    }
}

/// Held while config.toml is read, checked, and written back, so two tasks
/// of one process never interleave and one's change never drops the
/// other's. Another process is held off by the lock file (see
/// [`while_writing`]).
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How long a write of config.toml waits for another process's write to
/// finish before it gives up. A write takes milliseconds, so a lock held
/// longer is a process stuck or gone astray, not one about to let go.
const LOCK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// Run `work`, a read, check, and write back of the config file at `path`,
/// with every other write of it held off: another task of this process
/// waits its turn, and another process is kept out by an advisory lock on
/// `<path>.lock` beside it (created owner-only, and never removed, so two
/// processes always lock the same file). When `path` is a symbolic link,
/// the lock is beside the file it points to, the one the write replaces. The lock is never taken on
/// config.toml itself: on Windows a lock is mandatory and would stop the
/// file being read or replaced.
///
/// A lock another process holds is waited for a short while
/// ([`LOCK_PATIENCE`]), then the write fails, saying so: it never waits
/// forever, and `work` never runs without the lock.
pub fn while_writing<T>(path: &Path, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let _this_process = WRITING
        .lock()
        .map_err(|_| anyhow::anyhow!("An earlier write of config.toml failed midway"))?;
    // Beside the real file, the one the write replaces: a symbolic link is
    // followed as `private_file::write` follows it.
    let real = if path.exists() {
        fs::canonicalize(path).with_context(|| format!("Failed to resolve {}", path.display()))?
    } else {
        path.to_path_buf()
    };
    let name = real
        .file_name()
        .with_context(|| format!("{} has no file name", real.display()))?;
    let lock_path = real.with_file_name(format!("{}.lock", name.to_string_lossy()));
    if let Some(dir) = lock_path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    }
    let file = crate::private_file::open_for_lock(&lock_path)
        .with_context(|| format!("Failed to open {}", lock_path.display()))?;
    let mut lock = fd_lock::RwLock::new(file);
    let deadline = std::time::Instant::now() + LOCK_PATIENCE;
    let _other_processes = loop {
        match lock.try_write() {
            Ok(guard) => break guard,
            Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => {
                return Err(e).with_context(|| format!("Failed to lock {}", lock_path.display()));
            }
            Err(_) if std::time::Instant::now() >= deadline => anyhow::bail!(
                "config.toml is being changed by another Lineup ({} has been locked for \
                 over {}s): nothing was written, try again",
                lock_path.display(),
                LOCK_PATIENCE.as_secs()
            ),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    work()
}

/// Set or remove each key of `changes` in the config file at `path`, keep
/// everything else, and write the file back owner-only: it can hold an API
/// key and a client secret. Refused, with the file untouched, when the
/// result no longer parses as a config. Changes that leave the text as it
/// was write nothing, so an absent file stays absent. Held off while
/// another write is under way ([`while_writing`]).
pub fn edit_file(path: &Path, changes: &[(&[&str], Option<toml_edit::Value>)]) -> Result<()> {
    while_writing(path, || {
        let original = read_file(path)?.unwrap_or_default();
        let mut text = original.clone();
        for (key, value) in changes {
            let key: Vec<String> = key.iter().map(|segment| segment.to_string()).collect();
            text = edit(&text, &key, value.clone())?;
        }
        if text == original {
            return Ok(());
        }
        Config::parse(&text).context("The change would leave config.toml unreadable")?;
        crate::private_file::write(path, text.as_bytes())
    })
}

/// `text` with one key set or removed, everything else as it was.
/// Tables on the way to the key are created when missing.
///
/// A replaced value keeps the spacing and the comment that followed the old
/// one. A file whose lines end in CRLF keeps CRLF on every line. A key whose way runs through something other than a table is
/// refused, and so is replacing a table with a value.
///
/// A removal never deletes a comment. The comment above a removed key moves
/// to what follows it: the next key of its table, else the end of the
/// table. So does the comment beside the removed value, as a comment line of
/// its own at the key's indentation, so it reads where the line was. A table the removal left empty is removed too, unless a comment
/// belongs to it: above or beside its header, or between its header and the
/// next one (or the end of the file). That table keeps its empty header.
pub fn edit(text: &str, path: &[String], value: Option<toml_edit::Value>) -> Result<String> {
    let (name, tables) = path.split_last().context("An empty key names no setting")?;
    let mut document: toml_edit::DocumentMut = text.parse().context("Failed to parse config")?;
    match value {
        Some(value) => set_key(document.as_table_mut(), tables, name, value)?,
        None => remove_key(&mut document, tables, name)?,
    }
    let edited = document.to_string();
    // `toml_edit` prints every line with LF; a file written with CRLF keeps
    // CRLF on every line, the comment kept from an unset key's line too.
    if text.contains("\r\n") {
        return Ok(edited.replace("\r\n", "\n").replace('\n', "\r\n"));
    }
    Ok(edited)
}

/// Set `name` in the table `tables` leads to, creating the tables.
fn set_key(
    root: &mut dyn toml_edit::TableLike,
    tables: &[String],
    name: &str,
    mut value: toml_edit::Value,
) -> Result<()> {
    let mut table = root;
    for (depth, segment) in tables.iter().enumerate() {
        if !table.contains_key(segment) {
            // Implicit: a table holding only tables gets no header of its own.
            let mut created = toml_edit::Table::new();
            created.set_implicit(true);
            table.insert(segment, toml_edit::Item::Table(created));
        }
        table = table
            .get_mut(segment)
            .and_then(toml_edit::Item::as_table_like_mut)
            .with_context(|| not_a_table(&tables[..=depth]))?;
    }
    match table.get_mut(name) {
        Some(toml_edit::Item::Value(old)) => {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        Some(_) => anyhow::bail!(
            "`{}` in config.toml is a table, not a value",
            dotted(tables, name)
        ),
        None => {
            table.insert(name, toml_edit::Item::Value(value));
        }
    }
    Ok(())
}

/// Remove `name` from the table `tables` leads to, keeping the comment
/// above it, then every table on the way that the removal left empty and no
/// comment belongs to, innermost first.
fn remove_key(document: &mut toml_edit::DocumentMut, tables: &[String], name: &str) -> Result<()> {
    let root = document.as_table_mut() as &mut dyn toml_edit::TableLike;
    let Some(table) = table_at(root, tables)? else {
        return Ok(());
    };
    let above = match table.get(name) {
        None => return Ok(()),
        Some(toml_edit::Item::Value(value)) => {
            let key = table.key(name).context("a key without its name")?;
            let prefix = raw_text(key.leaf_decor().prefix())?;
            // The comment beside the value becomes a line of its own, at
            // the key's indentation: the prefix ends with it.
            let beside = raw_text(value.decor().suffix())?.trim();
            if beside.starts_with('#') {
                Some(format!("{prefix}{beside}\n"))
            } else {
                Some(prefix.to_string()).filter(|text| text.contains('#'))
            }
        }
        Some(_) => anyhow::bail!(
            "`{}` in config.toml is a table, not a value",
            dotted(tables, name)
        ),
    };
    if let Some(comment) = above {
        keep_comment_of(document, tables, name, &comment)?;
    }
    let root = document.as_table_mut() as &mut dyn toml_edit::TableLike;
    table_at(root, tables)?
        .context("the key's table vanished")?
        .remove(name);
    for depth in (1..=tables.len()).rev() {
        let (parent, child) = (&tables[..depth - 1], &tables[depth - 1]);
        let root = document.as_table() as &dyn toml_edit::TableLike;
        let table = table_ref(root, parent).context("a table on the way vanished")?;
        let empty = table
            .get(child)
            .and_then(toml_edit::Item::as_table_like)
            .is_some_and(|t| t.is_empty());
        if !empty || has_comment(document, parent, child)? {
            break;
        }
        let root = document.as_table_mut() as &mut dyn toml_edit::TableLike;
        table_at(root, parent)?
            .context("a table on the way vanished")?
            .remove(child);
    }
    Ok(())
}

/// Move `comment`, the text above the key `name` that is about to be
/// removed, to what follows the key: the next key printed under the same
/// header, else the end of that header's table (before the next header, or
/// at the end of the file).
fn keep_comment_of(
    document: &mut toml_edit::DocumentMut,
    tables: &[String],
    name: &str,
    comment: &str,
) -> Result<()> {
    let section = header_depth(document, tables);
    // Every table down to the header is a `Table`: an inline table holds
    // no table that prints a header.
    let header = header_ref(document.as_table(), &steps(&tables[..section]))
        .context("the key's header vanished")?;
    let own: Vec<&str> = tables[section..]
        .iter()
        .map(String::as_str)
        .chain([name])
        .collect();
    let printed = header.get_values();
    let at = printed
        .iter()
        .position(|(path, _)| path.iter().map(|key| key.get()).eq(own.iter().copied()))
        .context("the key is not printed under its header")?;
    let next: Option<Vec<String>> = printed
        .get(at + 1)
        .map(|(path, _)| path.iter().map(|key| key.get().to_string()).collect());
    match next {
        Some(next) => {
            let (last, on_the_way) = next.split_last().context("a key without its name")?;
            let root = document.as_table_mut() as &mut dyn toml_edit::TableLike;
            let mut path = tables[..section].to_vec();
            path.extend(on_the_way.iter().cloned());
            let mut key = table_at(root, &path)?
                .context("the next key's table vanished")?
                .key_mut(last)
                .context("the next key vanished")?;
            let decor = key.leaf_decor_mut();
            let old = raw_text(decor.prefix())?.to_string();
            decor.set_prefix(format!("{comment}{old}"));
        }
        None => {
            let own = headers(document)
                .into_iter()
                .position(|(path, _)| is_keys(&path, &tables[..section]))
                .context("the key's header is not printed")?;
            match next_header(document, own) {
                Some(path) => {
                    let table = header_mut(document.as_table_mut(), &path)
                        .context("the next header vanished")?;
                    let decor = table.decor_mut();
                    let old = match decor.prefix() {
                        Some(prefix) => raw_text(Some(prefix))?.to_string(),
                        None => "\n".to_string(),
                    };
                    decor.set_prefix(format!("{comment}{old}"));
                }
                None => {
                    let old = raw_text(Some(document.trailing()))?.to_string();
                    document.set_trailing(format!("{comment}{old}"));
                }
            }
        }
    }
    Ok(())
}

/// Whether a comment belongs to the table `child` of the table `parent`
/// leads to: in its header's decor, beside its name, or, for a table that
/// prints a header, between that header and the next one (or the end of
/// the file).
fn has_comment(document: &toml_edit::DocumentMut, parent: &[String], child: &str) -> Result<bool> {
    let table = table_ref(document.as_table(), parent).context("a table on the way vanished")?;
    let (key, item) = table.get_key_value(child).context("the table vanished")?;
    let mut texts = vec![
        raw_text(key.leaf_decor().prefix())?,
        raw_text(key.leaf_decor().suffix())?,
        raw_text(key.dotted_decor().prefix())?,
        raw_text(key.dotted_decor().suffix())?,
    ];
    let decor = match item {
        toml_edit::Item::Table(table) => Some(table.decor()),
        toml_edit::Item::Value(value) => Some(value.decor()),
        _ => None,
    };
    if let Some(decor) = decor {
        texts.push(raw_text(decor.prefix())?);
        texts.push(raw_text(decor.suffix())?);
    }
    let mut path = parent.to_vec();
    path.push(child.to_string());
    let printed = headers(document);
    if let Some(own) = printed.iter().position(|(p, _)| is_keys(p, &path)) {
        texts.push(match next_header(document, own) {
            Some(next) => {
                let next =
                    header_ref(document.as_table(), &next).context("the next header vanished")?;
                raw_text(next.decor().prefix())?
            }
            None => raw_text(Some(document.trailing()))?,
        });
    }
    Ok(texts.iter().any(|text| text.contains('#')))
}

/// One step from a table to a table under it: its key, and which of an
/// array of tables (`[[...]]`) when it is one.
type Step = (String, Option<usize>);

/// Every table of the document in the order it is printed, with whether it
/// prints a header. Dotted tables are left out: they print no header and
/// their keys are printed with the table they are under. The order follows
/// `toml_edit`'s own: by position, a table without one right after the
/// table before it.
fn headers(document: &toml_edit::DocumentMut) -> Vec<(Vec<Step>, bool)> {
    fn visit(
        table: &toml_edit::Table,
        path: &mut Vec<Step>,
        array: bool,
        last: &mut usize,
        out: &mut Vec<(usize, Vec<Step>, bool)>,
    ) {
        if !table.is_dotted() {
            if let Some(position) = table.position() {
                *last = position;
            }
            let prints = !path.is_empty()
                && (array || !(table.is_implicit() && table.get_values().is_empty()));
            out.push((*last, path.clone(), prints));
        }
        for (key, item) in table.iter() {
            match item {
                toml_edit::Item::Table(inner) => {
                    path.push((key.to_string(), None));
                    visit(inner, path, false, last, out);
                    path.pop();
                }
                toml_edit::Item::ArrayOfTables(array) => {
                    for (index, inner) in array.iter().enumerate() {
                        path.push((key.to_string(), Some(index)));
                        visit(inner, path, true, last, out);
                        path.pop();
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    visit(
        document.as_table(),
        &mut Vec::new(),
        false,
        &mut 0,
        &mut out,
    );
    out.sort_by_key(|(position, _, _)| *position);
    out.into_iter()
        .map(|(_, path, prints)| (path, prints))
        .collect()
}

/// The first table printed after the `own`th of [`headers`] that prints a
/// header.
fn next_header(document: &toml_edit::DocumentMut, own: usize) -> Option<Vec<Step>> {
    headers(document)
        .into_iter()
        .skip(own + 1)
        .find_map(|(path, prints)| prints.then_some(path))
}

fn is_keys(path: &[Step], keys: &[String]) -> bool {
    path.len() == keys.len()
        && path
            .iter()
            .zip(keys)
            .all(|((step, index), key)| index.is_none() && step == key)
}

fn header_ref<'a>(root: &'a toml_edit::Table, path: &[Step]) -> Option<&'a toml_edit::Table> {
    path.iter()
        .try_fold(root, |table, (key, index)| match (table.get(key)?, index) {
            (toml_edit::Item::Table(inner), None) => Some(inner),
            (toml_edit::Item::ArrayOfTables(array), Some(index)) => array.get(*index),
            _ => None,
        })
}

fn header_mut<'a>(
    root: &'a mut toml_edit::Table,
    path: &[Step],
) -> Option<&'a mut toml_edit::Table> {
    path.iter().try_fold(root, |table, (key, index)| {
        match (table.get_mut(key)?, index) {
            (toml_edit::Item::Table(inner), None) => Some(inner),
            (toml_edit::Item::ArrayOfTables(array), Some(index)) => array.get_mut(*index),
            _ => None,
        }
    })
}

/// How many of `tables` lead to the table whose header the key under them
/// is printed with: the last one that is not dotted.
fn header_depth(document: &toml_edit::DocumentMut, tables: &[String]) -> usize {
    let mut table = document.as_table() as &dyn toml_edit::TableLike;
    let mut depth = 0;
    for (at, segment) in tables.iter().enumerate() {
        match table.get(segment) {
            Some(toml_edit::Item::Table(inner)) => {
                if !inner.is_dotted() {
                    depth = at + 1;
                }
                table = inner;
            }
            Some(item) => match item.as_table_like() {
                Some(inner) => table = inner,
                None => break,
            },
            None => break,
        }
    }
    depth
}

/// `keys` as steps through tables that are no arrays of tables.
fn steps(keys: &[String]) -> Vec<Step> {
    keys.iter().map(|key| (key.clone(), None)).collect()
}

/// The text of a piece of decor; absent decor is printed as nothing.
fn raw_text(raw: Option<&toml_edit::RawString>) -> Result<&str> {
    match raw {
        None => Ok(""),
        Some(raw) => raw
            .as_str()
            .context("config.toml decor still points into the parsed text"),
    }
}

/// The table `tables` leads to from `root`, or `None` when one on the way is
/// missing or is not a table.
fn table_ref<'a>(
    root: &'a dyn toml_edit::TableLike,
    tables: &[String],
) -> Option<&'a dyn toml_edit::TableLike> {
    tables
        .iter()
        .try_fold(root, |table, segment| table.get(segment)?.as_table_like())
}

/// The table `tables` leads to from `root`, or `None` when one on the way is
/// missing.
fn table_at<'a>(
    root: &'a mut dyn toml_edit::TableLike,
    tables: &[String],
) -> Result<Option<&'a mut dyn toml_edit::TableLike>> {
    let mut table = root;
    for (depth, segment) in tables.iter().enumerate() {
        table = match table.get_mut(segment) {
            None => return Ok(None),
            Some(item) => item
                .as_table_like_mut()
                .with_context(|| not_a_table(&tables[..=depth]))?,
        };
    }
    Ok(Some(table))
}

fn not_a_table(path: &[String]) -> String {
    format!("`{}` in config.toml is not a table", path.join("."))
}

fn dotted(tables: &[String], name: &str) -> String {
    tables
        .iter()
        .map(String::as_str)
        .chain([name])
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typo_is_reported_rather_than_silently_ignored() {
        let config =
            Config::parse("theem = 1\n[ui]\ntheem = \"light\"\n[auth]\napi_key = \"k\"\n").unwrap();
        assert_eq!(
            config.warnings,
            [
                "unknown key `theem` is ignored",
                "unknown key `ui.theem` is ignored"
            ]
        );
        assert_eq!(config.auth.api_key.as_deref(), Some("k"));
    }

    #[test]
    fn out_of_range_values_are_clamped_with_a_warning() {
        let config = Config::parse("[ui]\nitems_per_page = 1000\nsidebar_width = 3\n").unwrap();
        assert_eq!(config.ui.items_per_page, MAX_ITEMS_PER_PAGE);
        assert_eq!(config.ui.sidebar_width, *SIDEBAR_WIDTH.start());
        assert_eq!(config.warnings.len(), 2);
    }

    #[test]
    fn a_workspace_entry_is_found_by_path_and_checked_for_typos() {
        let config = Config::parse(
            "[workspaces.\"/tmp\"]\nteam = \"ENG\"\n[workspaces.\"/nowhere\"]\ntaem = \"X\"\n",
        )
        .unwrap();
        assert_eq!(
            config.warnings,
            ["unknown key `workspaces.\"/nowhere\".taem` is ignored"]
        );
        let entry = config.workspace(Path::new("/elsewhere"), Path::new("/tmp"));
        assert_eq!(entry.and_then(|e| e.team.as_deref()), Some("ENG"));
        assert!(config.workspace(Path::new("/a"), Path::new("/b")).is_none());
    }

    /// A `handoff` under `[agent]` is the command for every directory.
    #[test]
    fn the_agent_handoff_command_applies_everywhere() {
        let config = Config::parse("[agent]\nhandoff = \"run-agent\"\n").unwrap();
        assert_eq!(
            config.handoff_command(Path::new("/r"), Path::new("/r")),
            Some("run-agent")
        );
        assert!(config.warnings.is_empty());
    }

    /// A workspace's own `handoff` wins over the one under `[agent]`.
    #[test]
    fn a_workspaces_handoff_command_wins() {
        let config =
            Config::parse("[agent]\nhandoff = \"a\"\n[workspaces.\"/r\"]\nhandoff = \"b\"\n")
                .unwrap();
        assert_eq!(
            config.handoff_command(Path::new("/r"), Path::new("/r")),
            Some("b")
        );
        assert_eq!(
            config.handoff_command(Path::new("/x"), Path::new("/x")),
            Some("a")
        );
        assert!(config.warnings.is_empty());
    }

    /// With neither set there is no command, and an empty one counts as none.
    #[test]
    fn no_handoff_command_unless_one_is_set() {
        assert_eq!(
            Config::default().handoff_command(Path::new("/r"), Path::new("/r")),
            None
        );
        let blank = Config::parse("[agent]\nhandoff = \"  \"\n").unwrap();
        assert_eq!(
            blank.handoff_command(Path::new("/r"), Path::new("/r")),
            None
        );
    }

    /// A directory's own agent wins over the one under `[agent]`.
    #[test]
    fn a_directorys_agent_wins() {
        let config = Config::parse(
            "[agent]\nharness = \"claude\"\n[workspaces.\"~/dev/app\"]\nharness = \"pi\"\n",
        )
        .unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        let home = directories::BaseDirs::new()
            .unwrap()
            .home_dir()
            .join("dev/app");
        assert_eq!(config.harness(&home, &home), Some("pi"));
        let elsewhere = Path::new("/elsewhere");
        assert_eq!(config.harness(elsewhere, elsewhere), Some("claude"));
    }

    /// A directory's own profile wins, and a leading `~/` is the home
    /// directory, as for a directory's key.
    #[test]
    fn a_directorys_profile_wins_and_its_home_is_expanded() {
        let config = Config::parse(
            "[agent]\nharness_profile = \"/shared\"\n\
             [workspaces.\"/r\"]\nharness_profile = \"~/profiles/pi\"\n",
        )
        .unwrap();
        let home = directories::BaseDirs::new()
            .unwrap()
            .home_dir()
            .to_path_buf();
        let (r, other) = (Path::new("/r"), Path::new("/other"));
        assert_eq!(
            config.harness_profile(r, r),
            Some(ProfileFolder {
                path: home.join("profiles/pi"),
                shown: "~/profiles/pi".into(),
            })
        );
        assert_eq!(
            config.harness_profile(other, other),
            Some(ProfileFolder {
                path: PathBuf::from("/shared"),
                shown: "/shared".into(),
            })
        );
    }

    /// A profile folder written as a full path under the home directory is
    /// shown from `~`, so a status line stays short.
    #[test]
    fn a_profile_under_home_is_shown_from_tilde() {
        let home = directories::BaseDirs::new()
            .unwrap()
            .home_dir()
            .to_path_buf();
        // Quoted by TOML's own rules: a Windows home (`C:\Users\…`) spliced
        // into a basic string would read as escapes.
        let folder = toml::Value::String(home.join(".claude-acme").display().to_string());
        let text = format!("[agent]\nharness_profile = {folder}\n");
        let config = Config::parse(&text).unwrap();
        let r = Path::new("/r");
        let profile = config.harness_profile(r, r).unwrap();
        assert_eq!(profile.path, home.join(".claude-acme"));
        assert_eq!(profile.shown, "~/.claude-acme");
    }

    /// A leading `~/` is the home directory found; with none found, the
    /// path is left as written, `~/` and all, for the hand-off to refuse
    /// with its own message.
    #[test]
    fn a_leading_tilde_is_left_as_written_without_a_home() {
        let home = Path::new("/home/me");
        assert_eq!(
            expand_home_with("~/x", Some(home)),
            PathBuf::from("/home/me/x")
        );
        assert_eq!(expand_home_with("~/x", None), PathBuf::from("~/x"));
        assert_eq!(expand_home_with("/abs", None), PathBuf::from("/abs"));
    }

    /// A blank agent, command, or profile counts as unset.
    #[test]
    fn a_blank_agent_counts_as_none() {
        let config = Config::parse(
            "[agent]\nharness = \" \"\nharness_command = \" \"\nharness_profile = \" \"\n\
             [workspaces.\"/r\"]\nharness = \"\"\nharness_profile = \" \"\n",
        )
        .unwrap();
        let r = Path::new("/r");
        assert_eq!(config.harness(r, r), None);
        assert_eq!(config.harness_command(r, r), None);
        assert_eq!(config.harness_profile(r, r), None);
    }

    /// An agent off the list fails the load, naming the key and the value.
    #[test]
    fn an_unknown_agent_fails_the_load() {
        let error = Config::parse("[agent]\nharness = \"aider\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.contains("agent.harness") && text.contains("aider"),
            "{text}"
        );
        let error = Config::parse("[workspaces.\"/r\"]\nharness = \"aider\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("harness") && text.contains("aider"), "{text}");
    }

    /// A directory's own custom command wins over `[agent]`'s, there only.
    #[test]
    fn a_directorys_own_custom_command_wins() {
        let config = Config::parse(
            "[agent]\nharness_command = \"pi-uprys\"\n\
             [workspaces.\"/r\"]\nharness_command = \"pi-client --x\"\n",
        )
        .unwrap();
        let (r, other) = (Path::new("/r"), Path::new("/elsewhere"));
        assert_eq!(config.harness_command(r, r), Some("pi-client --x"));
        assert_eq!(config.harness_command(other, other), Some("pi-uprys"));
    }

    /// A directory's custom command that is not plain words fails the load,
    /// naming its key.
    #[test]
    fn a_directorys_custom_command_that_is_not_plain_words_fails_the_load() {
        let error =
            Config::parse("[workspaces.\"/r\"]\nharness_command = \"a $(b)\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("workspaces.\"/r\".harness_command"), "{text}");
    }

    /// A custom command that is not plain words fails the load.
    #[test]
    fn a_custom_command_that_is_not_plain_words_fails_the_load() {
        let error = Config::parse("[agent]\nharness_command = \"a $(b)\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("agent.harness_command"), "{text}");
        assert!(text.contains("wrapper script"), "{text}");
    }

    /// A custom command that starts with a dash fails the load.
    #[test]
    fn a_custom_command_that_starts_with_a_dash_fails_the_load() {
        let error = Config::parse("[agent]\nharness_command = \"-v x\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("agent.harness_command"), "{text}");
        assert!(text.contains("may not start with -"), "{text}");
    }

    /// The five new keys are known: none is flagged as a typo.
    #[test]
    fn the_new_keys_are_known() {
        let config = Config::parse(
            "[agent]\nharness = \"custom\"\nharness_command = \"my-agent\"\nharness_profile = \"/p\"\n\
             [workspaces.\"/r\"]\nharness = \"pi\"\nharness_profile = \"/q\"\n",
        )
        .unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    }

    /// The commands that list and show agents are chosen as the hand-off
    /// command is: the directory's own wins, and a blank one counts as none.
    #[test]
    fn the_agents_and_show_commands_follow_the_hand_off_rules() {
        let config = Config::parse(
            "[agent]\nagents = \"list\"\nshow = \"show\"\n\
             [workspaces.\"/r\"]\nagents = \"list-here\"\nshow = \" \"\n",
        )
        .unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        let (r, other) = (Path::new("/r"), Path::new("/other"));
        assert_eq!(config.agents_command(r, r), Some("list-here"));
        assert_eq!(config.agents_command(other, other), Some("list"));
        // A blank entry for the directory falls through to `[agent]`.
        assert_eq!(config.show_command(r, r), Some("show"));
        assert_eq!(Config::default().show_command(r, r), None);
    }

    /// A team's repositories are read as written, in order.
    #[test]
    fn a_teams_repositories_are_read() {
        let config = Config::parse(
            "[teams.ENG]\nrepositories = [\"~/dev/acme-app\", \"~/dev/acme-infra\"]\n",
        )
        .unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        assert_eq!(
            config.teams["ENG"].repositories,
            ["~/dev/acme-app", "~/dev/acme-infra"]
        );
    }

    /// An empty list of repositories fails the load, naming the key.
    #[test]
    fn an_empty_repository_list_fails_the_load() {
        let error = Config::parse("[teams.ENG]\nrepositories = []\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("teams.ENG.repositories"), "{text}");
        assert!(text.contains("is empty"), "{text}");
    }

    /// A relative repository fails the load, naming the key.
    #[test]
    fn a_relative_repository_fails_the_load() {
        let error = Config::parse("[teams.ENG]\nrepositories = [\"dev/acme-app\"]\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("teams.ENG.repositories"), "{text}");
        assert!(
            text.contains("must be a full path or start with ~/"),
            "{text}"
        );
    }

    /// A team key that is not upper-case letters and digits fails the load.
    #[test]
    fn a_lower_case_team_key_fails_the_load() {
        let error =
            Config::parse("[teams.eng]\nrepositories = [\"~/dev/acme-app\"]\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("teams.eng.repositories"), "{text}");
        assert!(text.contains("upper-case letters and digits"), "{text}");
    }

    /// A key under a team that lineup does not know warns, as any
    /// unknown key does.
    #[test]
    fn an_unknown_key_under_a_team_warns() {
        let config =
            Config::parse("[teams.ENG]\nrepositories = [\"~/a\"]\nrepos = [\"~/b\"]\n").unwrap();
        assert_eq!(
            config.warnings,
            ["unknown key `teams.ENG.repos` is ignored"]
        );
    }

    /// The `[teams]` table is known: it raises no warning.
    #[test]
    fn the_teams_table_is_known() {
        let config = Config::parse("[teams.ENG]\nrepositories = [\"~/dev/acme-app\"]\n").unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    }

    /// Unset, where agents start is the hand-off command when one is set
    /// (under `[agent]` or for the directory), else lineup's own terminal.
    #[test]
    fn the_terminal_follows_the_rule_when_unset() {
        let (r, other) = (Path::new("/r"), Path::new("/other"));
        assert_eq!(Config::default().terminal(r, r), Terminal::Embedded);
        let config = Config::parse("[agent]\nhandoff = \"run\"\n").unwrap();
        assert_eq!(config.terminal(r, r), Terminal::Command);
        let config = Config::parse("[workspaces.\"/r\"]\nhandoff = \"run\"\n").unwrap();
        assert_eq!(config.terminal(r, r), Terminal::Command);
        assert_eq!(config.terminal(other, other), Terminal::Embedded);
    }

    /// A directory's own terminal wins over `[agent]`'s and over the rule.
    #[test]
    fn a_directorys_terminal_wins() {
        let config = Config::parse(
            "[agent]\nterminal = \"command\"\nhandoff = \"run\"\n\
             [workspaces.\"/r\"]\nterminal = \"embedded\"\n",
        )
        .unwrap();
        let (r, other) = (Path::new("/r"), Path::new("/other"));
        assert_eq!(config.terminal(r, r), Terminal::Embedded);
        assert_eq!(config.terminal(other, other), Terminal::Command);
    }

    /// cmux is a terminal the file may set, under `[agent]` or for a
    /// directory.
    #[test]
    fn cmux_is_a_terminal_the_file_may_set() {
        let config = Config::parse("[agent]\nterminal = \"cmux\"\n").unwrap();
        let r = Path::new("/r");
        assert_eq!(config.terminal(r, r), Terminal::Cmux);
        let here = Config::parse("[workspaces.\"/r\"]\nterminal = \"cmux\"\n").unwrap();
        assert_eq!(here.terminal(r, r), Terminal::Cmux);
    }

    /// A terminal off the list fails the load, naming the key and value.
    #[test]
    fn an_unknown_terminal_fails_the_load() {
        let error = Config::parse("[agent]\nterminal = \"kitty\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.contains("agent.terminal") && text.contains("kitty"),
            "{text}"
        );
        let error = Config::parse("[workspaces.\"/r\"]\nterminal = \"tmux\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.contains(".terminal") && text.contains("tmux"),
            "{text}"
        );
    }

    /// A worktree off the list fails the load, naming the key and value.
    #[test]
    fn an_unknown_worktree_fails_the_load() {
        let error = Config::parse("[agent]\nworktree = \"jj\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.contains("agent.worktree") && text.contains("jj"),
            "{text}"
        );
        let error = Config::parse("[workspaces.\"/r\"]\nworktree = \"jj\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains(".worktree") && text.contains("jj"), "{text}");
    }

    /// The hand-off's new keys are known, under `[agent]` and a directory.
    #[test]
    fn the_hand_off_keys_are_known() {
        let config = Config::parse(
            "[agent]\nterminal = \"embedded\"\nworktree = \"git\"\nworktree_dir = \"../w\"\n\
             worktree_command = \"make-lane\"\nsetup = \"pnpm install\"\n\
             [workspaces.\"/r\"]\nterminal = \"command\"\nworktree = \"none\"\n\
             worktree_dir = \"../w\"\nworktree_command = \"x\"\nsetup = \"y\"\n",
        )
        .unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    }

    /// A fresh scratch folder under the temporary directory, holding the
    /// folders `names`, each made; the scratch folder resolved.
    fn scratch_folders(name: &str, names: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "lineup-handoff-settings-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        for name in names {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::canonicalize(&root).unwrap()
    }

    /// `path` as a TOML string, quoted by TOML's own rules, so a Windows
    /// path is not read as escapes.
    fn quoted(path: &Path) -> String {
        toml::Value::String(path.display().to_string()).to_string()
    }

    /// The settings carry each team's repositories, `[agent]`'s settings
    /// and each directory's, resolved.
    #[test]
    fn handoff_settings_carry_the_teams_and_entries() {
        let root = scratch_folders("carry", &["app", "infra"]);
        let (app, infra) = (root.join("app"), root.join("infra"));
        let text = format!(
            "[agent]\nworktree = \"none\"\nsetup = \"make\"\n\
             [teams.ENG]\nrepositories = [{}, {}]\n\
             [workspaces.{}]\nharness = \"codex\"\nworktree_dir = \"../lanes\"\n",
            quoted(&infra),
            quoted(&app),
            quoted(&app),
        );
        let config = Config::parse(&text).unwrap();
        let settings = config.handoff_settings(&app, &app);
        assert_eq!(settings.here, app);
        assert_eq!(settings.teams["ENG"], [infra.clone(), app.clone()]);
        assert_eq!(settings.general.worktree, Some(WorktreeKind::None));
        assert_eq!(settings.general.setup.as_deref(), Some("make"));
        assert_eq!(settings.repositories.len(), 1);
        let (path, entry) = &settings.repositories[0];
        assert_eq!(path, &app);
        assert_eq!(entry.harness.as_deref(), Some("codex"));
        assert_eq!(entry.worktree_dir, Some(PathBuf::from("../lanes")));
        let resolved = settings.resolve(&app);
        assert_eq!(resolved.harness.as_deref(), Some("codex"));
        assert_eq!(resolved.worktree, WorktreeKind::None);
        assert_eq!(resolved.setup.as_deref(), Some("make"));
        let _ = fs::remove_dir_all(&root);
    }

    /// When the hand-off chose the repository lineup runs in, the entry
    /// that applies to the folder it runs in is that repository's, as the
    /// Settings screen's "This directory" shows it: a subfolder's own entry
    /// wins over the repository root's.
    #[test]
    fn here_the_entry_that_applies_to_the_folder_lineup_runs_in_is_used() {
        let root = scratch_folders("here-entry", &["app/web"]);
        let (app, web) = (root.join("app"), root.join("app/web"));
        let text = format!(
            "[workspaces.{}]\nharness = \"pi\"\n\
             [workspaces.{}]\nharness = \"codex\"\nharness_profile = \"/p/codex\"\n",
            quoted(&app),
            quoted(&web),
        );
        let config = Config::parse(&text).unwrap();
        let settings = config.handoff_settings(&app, &web);
        let resolved = settings.resolve(&settings.here.clone());
        assert_eq!(resolved.harness.as_deref(), Some("codex"));
        assert_eq!(
            resolved.harness_profile.map(|p| p.path),
            Some(PathBuf::from("/p/codex"))
        );
        assert_eq!(resolved.harness, settings.here_harness);
        let _ = fs::remove_dir_all(&root);
    }

    /// Any other repository the hand-off chose takes the entry of its root,
    /// never one of a folder inside it.
    #[test]
    fn another_repository_takes_the_entry_of_its_root() {
        let root = scratch_folders("other-entry", &["here", "infra/sub"]);
        let (here, infra) = (root.join("here"), root.join("infra"));
        let text = format!(
            "[workspaces.{}]\nharness = \"pi\"\n\
             [workspaces.{}]\nharness = \"codex\"\n",
            quoted(&infra),
            quoted(&infra.join("sub")),
        );
        let config = Config::parse(&text).unwrap();
        let settings = config.handoff_settings(&here, &here);
        assert_eq!(settings.resolve(&infra).harness.as_deref(), Some("pi"));
        let _ = fs::remove_dir_all(&root);
    }

    /// A team's repository written through a symbolic link is still the
    /// repository lineup runs in.
    #[cfg(unix)]
    #[test]
    fn a_team_repository_through_a_symlink_is_still_here() {
        use crate::core::entity::RepoFrom;
        let root = scratch_folders("symlink", &["app"]);
        let app = root.join("app");
        let link = root.join("link");
        std::os::unix::fs::symlink(&app, &link).unwrap();
        let text = format!(
            "[teams.ENG]\nrepositories = [{}, {}]\n",
            quoted(&root.join("other")),
            quoted(&link)
        );
        let config = Config::parse(&text).unwrap();
        let settings = config.handoff_settings(&app, &app);
        assert_eq!(
            settings.repository_for("ENG"),
            (app.clone(), RepoFrom::Team)
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A repository with a space in its path is still the one lineup
    /// runs in.
    #[test]
    fn a_repository_with_a_space_in_its_path_is_here() {
        use crate::core::entity::RepoFrom;
        let root = scratch_folders("space", &["acme app"]);
        let app = root.join("acme app");
        let text = format!(
            "[teams.ENG]\nrepositories = [{}, {}]\n",
            quoted(&root.join("other")),
            quoted(&app)
        );
        let config = Config::parse(&text).unwrap();
        let settings = config.handoff_settings(&app, &app);
        assert_eq!(
            settings.repository_for("ENG"),
            (app.clone(), RepoFrom::Team)
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The values a command hand-off reads are today's, for the same
    /// directory.
    #[test]
    fn the_command_mode_values_are_todays() {
        let config = Config::parse(
            "[agent]\nhandoff = \"run\"\nharness = \"claude\"\nharness_profile = \"/p\"\n\
             [workspaces.\"/r\"]\nharness = \"pi\"\nharness_profile = \"/q\"\n",
        )
        .unwrap();
        for dir in [Path::new("/r"), Path::new("/other")] {
            let settings = config.handoff_settings(dir, dir);
            assert_eq!(
                settings.handoff.as_deref(),
                config.handoff_command(dir, dir)
            );
            assert_eq!(settings.here_harness.as_deref(), config.harness(dir, dir));
            assert_eq!(settings.here_profile, config.harness_profile(dir, dir));
            assert_eq!(
                settings.here_command.as_deref(),
                config.harness_command(dir, dir)
            );
            assert_eq!(settings.terminal, Terminal::Command);
        }
    }

    #[test]
    fn a_valid_file_has_no_warnings() {
        let config = Config::parse("[ui]\ntheme = \"light\"\nitems_per_page = 100\n").unwrap();
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    }

    /// Every key the structs define is in `KNOWN_KEYS`, so a new setting cannot
    /// be flagged as a typo.
    #[test]
    fn known_keys_cover_every_field() {
        let mut config = Config::default();
        config.auth.api_key = Some("k".into());
        config.auth.oauth_client_id = Some("id".into());
        config.auth.oauth_client_secret = Some("secret".into());
        config.ui.default_team = Some("ENG".into());
        config.workspaces.insert(
            "~/dev/app".into(),
            WorkspaceConfig {
                team: Some("ENG".into()),
                handoff: Some("run-agent".into()),
                agents: Some("list-agents".into()),
                show: Some("show-agent".into()),
                harness: Some("pi".into()),
                harness_command: Some("pi-launcher".into()),
                harness_profile: Some("~/profiles/pi".into()),
                terminal: Some("command".into()),
                worktree: Some("none".into()),
                worktree_dir: Some("../w".into()),
                worktree_command: Some("make-lane".into()),
                setup: Some("pnpm install".into()),
            },
        );
        config.agent.handoff = Some("run-agent".into());
        config.agent.agents = Some("list-agents".into());
        config.agent.show = Some("show-agent".into());
        config.agent.harness = Some("custom".into());
        config.agent.harness_command = Some("my-agent --flag".into());
        config.agent.harness_profile = Some("~/profiles/agent".into());
        config.agent.leave_key_text = "alt+x".into();
        config.agent.terminal = Some("embedded".into());
        config.agent.cmux = Some("/opt/cmux".into());
        config.agent.worktree = Some("git".into());
        config.agent.worktree_dir = Some("../w".into());
        config.agent.worktree_command = Some("make-lane".into());
        config.agent.setup = Some("pnpm install".into());
        config.teams.insert(
            "ENG".into(),
            TeamConfig {
                repositories: vec!["~/dev/acme-app".into()],
            },
        );
        let written = toml::to_string(&config).unwrap();
        assert!(Config::parse(&written).unwrap().warnings.is_empty());
        let table: toml::Table = toml::from_str(&written).unwrap();
        for (section, known) in KNOWN_KEYS {
            let keys: Vec<&str> = if section.is_empty() {
                table.keys().map(String::as_str).collect()
            } else {
                table[*section]
                    .as_table()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect()
            };
            assert_eq!(keys.len(), known.len(), "[{section}] {keys:?}");
        }
        let entry = table["workspaces"]["~/dev/app"].as_table().unwrap();
        assert_eq!(entry.len(), WORKSPACE_KEYS.len(), "{entry:?}");
        let team = table["teams"]["ENG"].as_table().unwrap();
        assert_eq!(team.len(), TEAM_KEYS.len(), "{team:?}");
    }

    #[test]
    fn an_edit_changes_one_key_and_nothing_else() {
        let before = "# mine\n[ui]\ntheme = \"default\"   # dark\nsidebar_width = 30\n\n[agent]\nhandoff = \"run\"\nmystery = 1\n";
        let after = edit(before, &["ui".into(), "theme".into()], Some("light".into())).unwrap();
        assert_eq!(after, before.replace("\"default\"", "\"light\""));
    }

    /// An inline table elsewhere in the file is kept byte for byte, and a key
    /// inside one is changed in place.
    #[test]
    fn an_edit_keeps_an_inline_table_as_written() {
        let before = "[ui]\ntheme = \"default\"\n\n[workspaces]\n\"~/dev/app\" = { team = \"WEB\",  handoff = \"run\" }  # mine\n";
        let after = edit(before, &key("ui.theme"), Some("light".into())).unwrap();
        assert_eq!(after, before.replace("\"default\"", "\"light\""));

        let path = vec![
            "workspaces".to_string(),
            "~/dev/app".to_string(),
            "team".to_string(),
        ];
        let after = edit(before, &path, Some("SHOP".into())).unwrap();
        assert_eq!(after, before.replace("\"WEB\"", "\"SHOP\""));
    }

    /// Every key config.toml understands outside `auth` is a setting the
    /// Settings screen and `lineup config` show, so a new key cannot be
    /// left out of them unnoticed.
    #[test]
    fn every_known_key_outside_auth_is_a_setting() {
        use crate::core::entity::{Key, definition};
        let known = KNOWN_KEYS
            .iter()
            .filter(|(section, _)| !section.is_empty() && *section != "auth")
            .flat_map(|(section, keys)| keys.iter().map(|key| vec![*section, *key]));
        let workspace = WORKSPACE_KEYS
            .iter()
            .map(|key| vec!["workspaces", "~/dev/app", *key]);
        let team = TEAM_KEYS.iter().map(|key| vec!["teams", "ENG", *key]);
        for path in known.chain(workspace).chain(team) {
            let key = Key(path.iter().map(|segment| segment.to_string()).collect());
            assert!(definition(&key).is_some(), "{key} has no setting");
        }
    }

    #[test]
    fn an_edit_creates_the_tables_it_needs() {
        let after = edit(
            "",
            &["workspaces".into(), "~/dev/app".into(), "team".into()],
            Some("WEB".into()),
        )
        .unwrap();
        let config = Config::parse(&after).unwrap();
        assert_eq!(config.workspaces["~/dev/app"].team.as_deref(), Some("WEB"));
    }

    #[test]
    fn removing_a_tables_last_key_removes_the_table() {
        let after = edit(
            "[ui]\ntheme = \"light\"\n",
            &["ui".into(), "theme".into()],
            None,
        )
        .unwrap();
        assert_eq!(after.trim(), "");
    }

    /// The comments of `text`, trimmed and sorted, so two texts can be
    /// compared for having lost or gained one: a line that is a comment, and
    /// the comment beside a value (from a `#` after a space; the texts
    /// compared hold no `#` inside a string).
    fn comment_lines(text: &str) -> Vec<&str> {
        let mut lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter_map(|line| {
                if line.starts_with('#') {
                    Some(line)
                } else {
                    line.find(" #").map(|at| line[at..].trim())
                }
            })
            .collect();
        lines.sort_unstable();
        lines
    }

    fn key(text: &str) -> Vec<String> {
        text.split('.').map(str::to_string).collect()
    }

    /// The example `config.toml` in `docs/configuration.md`.
    fn documented_example() -> String {
        let doc = include_str!("../docs/configuration.md");
        // A Windows checkout ends the lines in `\r\n`, and an edit writes
        // `\n` back, so the example is compared with `\n` throughout.
        let doc = doc.replace("\r\n", "\n");
        let start = doc.find("```toml\n").expect("the example") + "```toml\n".len();
        let end = start + doc[start..].find("```").expect("the example's end");
        doc[start..end].to_string()
    }

    /// An unset never deletes a comment: not the commented-out keys under
    /// `[agent]`, not the comment above `[workspaces."~/dev/storefront"]`,
    /// however many keys are taken out and in what order.
    #[test]
    fn an_unset_on_the_documented_example_keeps_every_comment() {
        let example = documented_example();
        let example = example.as_str();
        let storefront = || {
            vec![
                "workspaces".to_string(),
                "~/dev/storefront".to_string(),
                "team".to_string(),
            ]
        };
        let keys = [
            storefront(),
            key("agent.control"),
            key("ui.default_team"),
            key("ui.items_per_page"),
            key("ui.theme"),
            key("ui.sidebar"),
            key("ui.sidebar_width"),
            key("ui.group_by"),
        ];
        for key in &keys {
            let after = edit(example, key, None).unwrap();
            assert_eq!(
                comment_lines(&after),
                comment_lines(example),
                "{}:\n{after}",
                key.join(".")
            );
            Config::parse(&after).unwrap();
        }
        let mut text = example.to_string();
        for key in &keys {
            text = edit(&text, key, None).unwrap();
            assert_eq!(comment_lines(&text), comment_lines(example), "{text}");
        }
        let after_storefront = edit(example, &storefront(), None).unwrap();
        assert_eq!(
            after_storefront,
            example.replace("team = \"WEB\"\n", ""),
            "the table, its comment, and the comments under it all stay"
        );
    }

    /// Emptying the first table keeps the comment at the top of the file,
    /// and with it the table's header.
    #[test]
    fn unsetting_the_only_key_of_the_first_table_keeps_the_files_top_comment() {
        let before = "# my Lineup\n[auth]\napi_key = \"k\"\n\n[ui]\ntheme = \"light\"\n";
        let after = edit(before, &key("auth.api_key"), None).unwrap();
        assert_eq!(after, before.replace("api_key = \"k\"\n", ""));
        assert_eq!(comment_lines(&after), comment_lines(before));
    }

    /// The comment above a removed key moves to what follows it: the next
    /// key, or the end of the table, which then keeps its header.
    #[test]
    fn unsetting_a_key_keeps_the_comment_above_it() {
        let before = "[ui]\n# the look\ntheme = \"light\"\nsidebar = true\n";
        let after = edit(before, &key("ui.theme"), None).unwrap();
        assert_eq!(after, "[ui]\n# the look\nsidebar = true\n");

        let before =
            "[ui]\nsidebar = true\n# the look\ntheme = \"light\"\n\n[agent]\ncontrol = true\n";
        let after = edit(before, &key("ui.theme"), None).unwrap();
        assert_eq!(
            after,
            "[ui]\nsidebar = true\n# the look\n\n[agent]\ncontrol = true\n"
        );

        let before = "[ui]\n# the look\ntheme = \"light\"\n";
        let after = edit(before, &key("ui.theme"), None).unwrap();
        assert_eq!(after, "[ui]\n# the look\n");
        assert_eq!(comment_lines(&after), comment_lines(before));

        // Written with dotted keys, the comment follows the same rule.
        let before = "[workspaces]\n# here\n\"~/a\".team = \"A\"\n# there\n\"~/b\".team = \"B\"\n";
        let path = |dir: &str| vec!["workspaces".into(), dir.into(), "team".into()];
        let after = edit(before, &path("~/a"), None).unwrap();
        assert_eq!(
            after,
            "[workspaces]\n# here\n# there\n\"~/b\".team = \"B\"\n"
        );
        let after = edit(&after, &path("~/b"), None).unwrap();
        assert_eq!(after, "[workspaces]\n# here\n# there\n");
    }

    /// The comment beside a removed value stays where the line was, as a
    /// comment line of its own at the key's indentation; the comment above
    /// the key stays above it.
    #[test]
    fn unsetting_a_key_keeps_the_comment_beside_it_as_its_own_line() {
        let before = "[ui]\ntheme = \"light\"   # the look\nsidebar = true\n";
        let after = edit(before, &key("ui.theme"), None).unwrap();
        assert_eq!(after, "[ui]\n# the look\nsidebar = true\n");

        // Above and beside at once, the last key of a table before the next.
        let before = "[ui]\nsidebar = true\n# above\n  theme = \"light\" # beside\n\n[agent]\ncontrol = true\n";
        let after = edit(before, &key("ui.theme"), None).unwrap();
        assert_eq!(
            after,
            "[ui]\nsidebar = true\n# above\n  # beside\n\n[agent]\ncontrol = true\n"
        );
        assert_eq!(comment_lines(&after), comment_lines(before));

        // The last key of the file, whose table then keeps its header.
        let before = "[ui]\ntheme = \"light\" # beside\n";
        let after = edit(before, &key("ui.theme"), None).unwrap();
        assert_eq!(after, "[ui]\n# beside\n");
        Config::parse(&after).unwrap();

        // Written with dotted keys, beside a value of a dotted table.
        let before = "[workspaces]\n\"~/a\".team = \"A\" # a's\n\"~/b\".team = \"B\"\n";
        let path = vec!["workspaces".into(), "~/a".into(), "team".into()];
        let after = edit(before, &path, None).unwrap();
        assert_eq!(after, "[workspaces]\n# a's\n\"~/b\".team = \"B\"\n");
    }

    /// In a file whose lines end in CRLF, every line still ends in CRLF
    /// after an edit, the comment kept from beside an unset value too.
    #[test]
    fn a_kept_comment_ends_its_line_as_the_file_does() {
        let before = "[ui]\r\ntheme = \"light\" # beside\r\nsidebar = true\r\n";
        let after = edit(before, &key("ui.theme"), None).unwrap();
        assert_eq!(after, "[ui]\r\n# beside\r\nsidebar = true\r\n");
        let after = edit(before, &key("ui.sidebar"), Some(false.into())).unwrap();
        assert_eq!(after, before.replace("true", "false"));
    }

    /// The nearest entry applies whole: from `app/docs/x`, with entries for
    /// `app` (a team) and `app/docs` (no team), `app/docs` applies and there
    /// is no team. Nothing is taken from the entry further up.
    #[test]
    fn the_nearest_entry_applies_whole_and_nothing_is_inherited() {
        let root = std::env::temp_dir().join(format!("lineup-whole-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let app = root.join("app");
        let docs = app.join("docs");
        let here = docs.join("x");
        fs::create_dir_all(&here).unwrap();
        let (app, docs, here) = (
            fs::canonicalize(&app).unwrap(),
            fs::canonicalize(&docs).unwrap(),
            fs::canonicalize(&here).unwrap(),
        );
        // Literal strings, so a Windows path's backslashes stay as written.
        let config = Config::parse(&format!(
            "[workspaces.'{}']\nteam = \"WEB\"\n\n[workspaces.'{}']\nhandoff = \"run\"\n",
            app.display(),
            docs.display()
        ))
        .unwrap();
        let entry = config.workspace(&app, &here).unwrap();
        assert_eq!(entry.handoff.as_deref(), Some("run"));
        assert_eq!(entry.team, None, "the team is not inherited from app");
        assert_eq!(
            config.workspace_key(&app, &here),
            Some(docs.display().to_string().as_str())
        );
    }

    /// A directory is filed under the spelling the file already has for it,
    /// however it is named: from `~` or as an absolute path.
    #[test]
    fn a_directory_is_filed_under_the_files_own_spelling() {
        let home = directories::BaseDirs::new()
            .unwrap()
            .home_dir()
            .to_path_buf();
        let name = format!("lineup-no-such-dir-{}", std::process::id());
        let absolute = home.join(&name);
        let tilde = format!("~/{name}");
        let cwd = std::env::temp_dir();

        let config = Config::parse(&format!("[workspaces.\"{tilde}\"]\nteam = \"WEB\"\n")).unwrap();
        let dir = directory_named(absolute.to_str().unwrap(), &cwd).unwrap();
        assert_eq!(config.settings_key(&dir, &dir), tilde);

        let spelled = absolute.display().to_string();
        let config = Config::parse(&format!("[workspaces.'{spelled}']\nteam = \"WEB\"\n")).unwrap();
        let dir = directory_named(&tilde, &cwd).unwrap();
        assert_eq!(config.settings_key(&dir, &dir), spelled);

        // Not in the file: from `~` under the home directory, else absolute.
        assert_eq!(Config::default().settings_key(&dir, &dir), tilde);
        // `/nowhere` is only an absolute path where roots have no drive.
        #[cfg(unix)]
        {
            let dir = directory_named("/nowhere/at/all", &cwd).unwrap();
            assert_eq!(
                Config::default().settings_key(&dir, &dir),
                "/nowhere/at/all"
            );
        }
    }

    /// `.` and other relative paths are taken from the current directory.
    #[test]
    fn a_relative_directory_is_taken_from_the_current_one() {
        let cwd = std::env::temp_dir();
        let real = fs::canonicalize(&cwd).unwrap();
        assert_eq!(directory_named(".", &cwd).unwrap(), real);
        assert_eq!(
            directory_named("./not-made-yet/.", &cwd).unwrap(),
            cwd.join("not-made-yet")
        );
        let key = Config::default().settings_key(&real, &real);
        assert!(!key.ends_with('.'), "{key}");
    }

    /// Removing keys the file does not hold writes nothing: `auth logout
    /// --all` with no config.toml leaves none behind, and a file is not
    /// rewritten.
    #[cfg(unix)]
    #[test]
    fn an_edit_of_the_file_that_changes_nothing_writes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lineup-config-no-op-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");
        let logout: &[(&[&str], Option<toml_edit::Value>)] = &[
            (&["auth", "api_key"], None),
            (&["auth", "oauth_client_id"], None),
        ];
        edit_file(&path, logout).unwrap();
        assert!(!path.exists(), "an absent file stays absent");

        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "[ui]\ntheme = \"light\"\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        edit_file(&path, logout).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644, "the file was rewritten");
    }

    /// `lineup auth`'s writes take their turn with the settings' own.
    #[test]
    fn an_edit_of_the_file_waits_for_another_under_way() {
        let dir = std::env::temp_dir().join(format!("lineup-config-turns-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");
        let other = held_here(&path);
        let writer = {
            let path = path.clone();
            std::thread::spawn(move || {
                edit_file(&path, &[(&["auth", "api_key"], Some("k".into()))])
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!writer.is_finished(), "the edit did not wait its turn");
        assert!(!path.exists());
        drop(other);
        writer.join().unwrap().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[auth]\napi_key = \"k\"\n"
        );
    }

    /// Hold config.toml at `path` for writing from another task of this
    /// process, until the returned sender is dropped. Returns once it is
    /// held.
    fn held_here(path: &Path) -> std::sync::mpsc::Sender<()> {
        let path = path.to_path_buf();
        let (held, is_held) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            while_writing(&path, || {
                held.send(()).unwrap();
                let _ = released.recv();
                Ok(())
            })
            .unwrap();
        });
        is_held.recv().unwrap();
        release
    }

    /// A config file path in a fresh temporary directory, holding `text`.
    fn config_in(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lineup-config-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(&path, text).unwrap();
        path
    }

    /// Hold config.toml's lock file as another process would, through a
    /// handle of its own, until something is sent on the returned channel
    /// (or it is dropped). Returns once the lock is held.
    fn held_elsewhere(path: &Path) -> std::sync::mpsc::Sender<()> {
        let lock_path = path.with_file_name("config.toml.lock");
        let (held, is_held) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let file = crate::private_file::open_for_lock(&lock_path).unwrap();
            let mut lock = fd_lock::RwLock::new(file);
            let _guard = lock.write().unwrap();
            held.send(()).unwrap();
            let _ = released.recv();
        });
        is_held.recv().unwrap();
        release
    }

    /// While another process holds config.toml, a write waits only a short
    /// while, then fails saying so and leaves the file as it was: it never
    /// waits forever, and never writes without the lock.
    #[test]
    fn a_write_while_another_process_holds_the_file_fails_and_writes_nothing() {
        let before = "[ui]\ntheme = \"ocean\"\n";
        let path = config_in("held", before);
        let _other = held_elsewhere(&path);
        let started = std::time::Instant::now();
        let error = edit_file(&path, &[(&["ui", "theme"], Some("light".into()))]).unwrap_err();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "it waited {:?}",
            started.elapsed()
        );
        assert!(error.to_string().contains("another Lineup"), "{error:#}");
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    /// Through a symbolic link, the lock is taken beside the real file,
    /// the one the write replaces, so a program writing the real file by
    /// its own path takes turns with it.
    #[cfg(unix)]
    #[test]
    fn through_a_symbolic_link_the_lock_is_beside_the_real_file() {
        let real = config_in("link-real", "[ui]\ntheme = \"ocean\"\n");
        let link_dir =
            std::env::temp_dir().join(format!("lineup-config-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&link_dir);
        fs::create_dir_all(&link_dir).unwrap();
        let link = link_dir.join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        edit_file(&link, &[(&["ui", "theme"], Some("light".into()))]).unwrap();
        assert!(real.with_file_name("config.toml.lock").exists());
        assert!(!link_dir.join("config.toml.lock").exists());
        assert_eq!(
            fs::read_to_string(&real).unwrap(),
            "[ui]\ntheme = \"light\"\n"
        );
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    /// A lock another process lets go of soon is waited for, and the write
    /// then lands.
    #[test]
    fn a_write_waits_briefly_for_another_process_to_finish() {
        let path = config_in("released", "[ui]\ntheme = \"ocean\"\n");
        let other = held_elsewhere(&path);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            other.send(()).unwrap();
        });
        edit_file(&path, &[(&["ui", "theme"], Some("light".into()))]).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[ui]\ntheme = \"light\"\n"
        );
    }

    /// Removing a key the file does not hold leaves the file as it was.
    #[test]
    fn removing_an_absent_key_changes_nothing() {
        let before = "# mine\n[ui]\ntheme = \"light\"\n";
        let after = edit(before, &["agent".into(), "handoff".into()], None).unwrap();
        assert_eq!(after, before);
    }

    /// A key whose way passes through a value, not a table, is refused.
    #[test]
    fn an_edit_through_a_value_is_refused() {
        let error = edit(
            "ui = 1\n",
            &["ui".into(), "theme".into()],
            Some("light".into()),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "`ui` in config.toml is not a table");
    }

    /// The cmux program is `cmux`, found on `PATH`, unless set.
    #[test]
    fn the_cmux_program_defaults_to_cmux() {
        assert_eq!(Config::default().cmux_program(), "cmux");
        let blank = Config::parse("[agent]\ncmux = \" \"\n").unwrap();
        assert_eq!(blank.cmux_program(), "cmux");
        let named = Config::parse("[agent]\ncmux = \"mycmux\"\n").unwrap();
        assert_eq!(named.cmux_program(), "mycmux");
    }

    /// A cmux program from `~/` has the home directory expanded; a full
    /// path is kept as written.
    #[test]
    fn a_full_cmux_path_has_its_home_expanded() {
        let home = std::env::temp_dir().join("cmux-home");
        let config = Config::parse("[agent]\ncmux = \"~/bin/cmux\"\n").unwrap();
        assert_eq!(
            config.cmux_program_with(Some(&home)),
            format!("{}/bin/cmux", home.display())
        );
        assert_eq!(config.cmux_program_with(None), "~/bin/cmux");
        let full = Config::parse("[agent]\ncmux = \"/opt/my apps/cmux\"\n").unwrap();
        assert_eq!(full.cmux_program_with(Some(&home)), "/opt/my apps/cmux");
    }

    /// A relative cmux program fails the load, naming `agent.cmux`.
    #[test]
    fn a_relative_cmux_program_fails_the_load() {
        let error = Config::parse("[agent]\ncmux = \"bin/cmux\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("agent.cmux"), "{text}");
        assert!(text.contains("full path"), "{text}");
    }

    /// `cmux` is not a directory's setting: the load warns of it as of any
    /// unknown key.
    #[test]
    fn a_directorys_cmux_is_an_unknown_key() {
        let config = Config::parse("[workspaces.\"/r\"]\ncmux = \"/opt/cmux\"\n").unwrap();
        assert_eq!(
            config.warnings,
            ["unknown key `workspaces.\"/r\".cmux` is ignored"]
        );
    }

    /// The hand-off settings carry the cmux program.
    #[test]
    fn handoff_settings_carry_the_cmux_program() {
        let config = Config::parse("[agent]\ncmux = \"/opt/cmux\"\n").unwrap();
        let r = Path::new("/r");
        assert_eq!(config.handoff_settings(r, r).cmux, "/opt/cmux");
        assert_eq!(Config::default().handoff_settings(r, r).cmux, "cmux");
    }

    /// A leave key that does not read as a key stops the load. No default
    /// stands in for it and no warning is raised.
    #[test]
    fn a_leave_key_that_is_not_a_key_fails_the_load_naming_it() {
        let error = Config::parse("[agent]\nleave_key = \"x\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("agent.leave_key"), "{text}");
        assert!(text.contains("\"x\""), "{text}");
        assert!(text.contains("Ctrl or Alt"), "{text}");
    }

    /// A leave key of `ctrl+h`, once accepted, now stops the load with the
    /// reason: it would take the Backspace of many terminals.
    #[test]
    fn a_leave_key_of_ctrl_h_fails_the_load_with_the_reason() {
        let error = Config::parse("[agent]\nleave_key = \"ctrl+h\"\n").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("agent.leave_key"), "{text}");
        assert!(text.contains("Backspace"), "{text}");
    }

    /// A leave key of the wrong type fails the load, as any value of the wrong type does.
    #[test]
    fn a_leave_key_of_the_wrong_type_fails_the_load() {
        assert!(Config::parse("[agent]\nleave_key = 4\n").is_err());
    }

    #[test]
    fn every_definition_round_trips_through_the_writer_and_the_reader() {
        use crate::core::entity::{DEFINITIONS, Kind};
        for definition in DEFINITIONS {
            let path: Vec<String> = definition
                .path
                .iter()
                .map(|segment| match *segment {
                    "*" if definition.path[0] == "teams" => "ENG".to_string(),
                    "*" => "~/dev/app".to_string(),
                    segment => segment.to_string(),
                })
                .collect();
            let value: toml_edit::Value = match definition.kind {
                Kind::Paths => toml_edit::Value::Array(["~/dev/app"].into_iter().collect()),
                Kind::Text | Kind::Words => "some text".into(),
                Kind::Number { min, .. } => min.into(),
                Kind::Switch => false.into(),
                Kind::Choice(choices) => choices[choices.len() - 1].into(),
                Kind::KeyPress => "alt+x".into(),
                Kind::Program => "~/bin/cmux".into(),
            };
            let written = edit("", &path, Some(value)).unwrap();
            let config = Config::parse(&written)
                .unwrap_or_else(|e| panic!("{}: {e:#}\n{written}", path.join(".")));
            assert!(config.warnings.is_empty(), "{:?}", config.warnings);
        }
    }
}
