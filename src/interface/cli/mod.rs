//! The `lineup <command>` subcommands, which run without the TUI.
//!
//! Besides signing in, these are how an agent reads what the user is looking
//! at (`context`) and does, without a TUI open, whatever a person can do in
//! one: list, read, change, and comment on issues (`issue …`), and read and
//! change teams, projects and their milestones, cycles, saved views, and
//! favorites. They use the same credentials and the same request code as
//! the TUI. `agent …` runs coding agents in host processes of lineup's
//! own, and asks nothing of Linear. Output is meant for agents first: plain, stable Markdown by
//! default, JSON with `--json`, and errors on stderr with a non-zero exit.
//! The contract is `docs/cli.md`.
//!
//! A subcommand never reaches for the infra. What it needs from outside
//! (Linear, the recorded views, the clock, the hosted agents) comes in
//! through a [`Host`], which `crate::commands` assembles. `lineup auth …` is handled there
//! too: signing in sets up the infra itself.
//!
//! Every use case can be carried out from here: each command names the
//! use cases it serves on a `Covers:` line, and `tests/usecase_spec.rs`
//! fails for one that none covers and that is not listed below. These are
//! what the TUI does on screen, with nothing left for a command to do:
//!
//! Not from the command line:
//! - `issue::quick_search`, `issue::take_search_results` — the palette's and
//!   a list's search as you type; `issue search` is the command line's
//! - `issue::ensure_thread` — keeps the open issue's thread on screen;
//!   `issue show` reads it whole every time
//! - `issue::created` — puts a new issue at the top of the list on screen;
//!   `issue create` prints it
//! - `issue::follow_link` — a click on a link in the issue on screen; from
//!   the command line the URL is in `issue show`
//! - `issue::change_refused` — takes back on screen a change Linear refused;
//!   a command reports the refusal
//! - `team::pick_initial`, `team::switch` — which team the TUI shows; a
//!   command names its team with `--team`
//! - `team::context_failed` — lets the TUI ask again; a command reports the
//!   failure
//! - `notes::add`, `notes::prompt`, `notes::send`, `notes::discard`,
//!   `notes::salvage`, `notes::not_taken` — notes are what a person writes for the agent in the
//!   TUI; the command line is the agent's side of them
//! - `agent::agent_for`, `agent::jump`: agents in terminals on the person's desktop, or in a pane of the TUI,
//!   shown only at the person's own keyboard (`lineup tui` is refused)
//! - `agent::prepare_build`: fills the TUI's Build dialog; `issue build`
//!   takes the same choices as options (`--agent`, `--environment`,
//!   `--repository`)
//! - `agent::dock`: moves terminals on the person's desktop beside a running
//!   TUI, at the person's own keyboard only
//! - `agent::scroll`: reading back an agent's terminal in a pane of the TUI; the command line has no pane
//! - `agent::covering_pane_takes_the_keys`, `agent::drive`: who has the keys
//!   of an agent's pane in the TUI, and what the control channel
//!   (`lineup tui …`) may do while one is open; there is no pane without
//!   the TUI
//! - `instance::to_reopen` — which view a TUI launch reopens
//! - `workspace::leave`, `workspace::view_on_return` — which page the TUI
//!   comes back to after a workspace switch

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::core::entity::{AgentLink, BuildSettings, Hosted, Instance, Organization, Settings};
use crate::core::message::Message;
use crate::core::usecase;
use crate::core::usecase::settings::{Change, Plan, Survey};
use crate::name::{COMMAND, command};

mod agent;
mod args;
mod browse;
mod config;
mod context;
mod headless;
mod issue;
mod migrate;
mod paths;
mod project;
mod resolve;
mod tui;

pub use headless::Linear;
pub use issue::issue_key;

/// What the subcommands need from the world outside lineup.
pub trait Host {
    type Linear: Linear;

    /// Linear, signed in the way `lineup auth` set up. Never prompts: a
    /// subcommand is often run by an agent with nobody at the keyboard.
    async fn linear(&self) -> Result<Self::Linear>;

    /// The repository `cwd` is in: the workspace lineup files views under.
    fn workspace_of(&self, cwd: &Path) -> PathBuf;

    /// The lineup instances recorded for a workspace.
    fn instances(&self, workspace: &Path) -> Result<Vec<Instance>>;

    /// Where an instance records its view; its control file sits beside it.
    fn snapshot_file(&self, workspace: &Path, pid: u32) -> Result<PathBuf>;

    /// Where the view snapshots live.
    fn state_dir(&self) -> Result<PathBuf>;

    /// The workspace `lineup issue …` acts in, read without the network;
    /// `None` when it cannot be told (an API key, or nothing stored).
    fn acting_organization(&self) -> Option<Organization>;

    /// Seconds since the Unix epoch, now.
    fn now(&self) -> u64;

    /// Everything a build judges, for lineup run in `cwd`. A config
    /// file that cannot be read is an error, not "nothing set".
    fn build_settings(&self, cwd: &Path) -> Result<BuildSettings>;

    /// Whether this copy of Lineup has lineup's own terminal, which an embedded
    /// build starts its agent in.
    fn panes(&self) -> bool;

    /// The coding agents known to work on issues: herdr's, inside herdr,
    /// and the running agents hosted by lineup in the acting workspace.
    /// Hosted agents that cannot be read are an error, not none.
    async fn agents(&self) -> Result<Vec<AgentLink>>;

    /// The agents in host processes of lineup's own.
    async fn hosted(&self) -> Result<Vec<Hosted>>;

    /// Whether `dir` is a directory.
    fn is_dir(&self, dir: &Path) -> bool;

    /// Carry out `StartHost` or `StopHost`.
    async fn agent(&self, request: usecase::agent::Request) -> Result<Message>;

    /// lineup's settings, as config.toml has them now.
    fn settings(&self) -> Result<Settings>;

    /// Write one change to config.toml.
    fn write_setting(&self, change: &Change) -> Result<Settings>;

    /// The key `directory`'s settings are filed under in config.toml, as
    /// the Settings screen files them: the spelling the file already has
    /// for that directory, else from `~` under the home directory, else
    /// the absolute path. `~` and a relative path (`.`) are resolved first,
    /// against the home and the current directory.
    fn settings_directory(&self, directory: &str) -> Result<String>;

    /// The key of exactly the folder `directory` names
    /// (`usecase::settings::named_entry`): the spelling the file already has
    /// for that folder's own entry, else from `~` under the home directory,
    /// else the absolute path. Never the entry of a folder above it.
    fn named_directory(&self, directory: &str) -> Result<String>;

    /// What is in linear-tui's folders and Lineup's
    /// (`usecase::settings::Survey`); `full` for a migration, which also
    /// needs the views, what still runs, and the commands set.
    fn survey(&self, full: bool) -> Result<Survey>;

    /// Carry out a migration's plan, which `survey` was made from.
    fn migrate(&self, survey: &Survey, plan: &Plan) -> Result<()>;

    /// The record of a migration, if Lineup was migrated.
    fn migrated_from(&self) -> Option<String>;
}

#[rustfmt::skip]
pub const USAGE: &str = concat!(
command!(), " — a terminal UI for Linear

Usage:
  ", command!(), "                     Open the TUI (sets up credentials on first run)
  ", command!(), " open <ID>           Open the TUI on an issue (ENG-123 or its URL)
  ", command!(), " --headless [--size <W>x<H>]
                                 Run the TUI with no terminal, for agents to drive
  ", command!(), " auth login          Sign in to a workspace through the browser
  ", command!(), " auth list           List the signed-in workspaces
  ", command!(), " auth switch <workspace>
                                 Use another signed-in workspace (by URL key or name)
  ", command!(), " auth status         Show which credentials are in use
  ", command!(), " auth token <key>    Sign in with a personal API key
  ", command!(), " auth logout [<workspace>] [--all]
                                 Forget a workspace's token (--all: every token and the API key)
  ", command!(), " auth set-oauth <client-id> [client-secret]
                                 Authorize against your own Linear application

For agents and scripts (Markdown by default, --json for JSON):
  ", command!(), " context [--json] [--workspace <path>]
                                 What Lineup is showing in this repository
  ", command!(), " issue list (--team <key> [--preset active|backlog|all] | --mine
                        | --view <name> | --project <name> | --cycle <name|current> --team <key>)
                        [--status <name>] [--priority <level>] [--query <text>] [--limit <n>]
                                 A list of issues, as the TUI shows it
  ", command!(), " issue search <text> [--team <key>]
                                 Search all of Linear, or one team
  ", command!(), " issue show <ID> [--json]
                                 An issue with its description and comments
  ", command!(), " issue create --team <key> --title <text> [--description <text>]
                          [--priority <urgent|high|medium|low|none>]
                          [--assignee <me|name|email>] [--estimate <n>]
                          [--label <name>]... [--project <name>] [--milestone <name>]
                          [--cycle <name|current>] [--parent <ID>] [--json]
  ", command!(), " issue update <ID> [--title <text>] [--description <text>]
                          [--priority <level>] [--assignee <me|name|email|none>]
                          [--estimate <n|none>] [--label <name>]... [--unlabel <name>]...
                          [--project <name|none>] [--milestone <name|none>]
                          [--cycle <name|current|none>] [--parent <ID|none>] [--json]
  ", command!(), " issue comment <ID> <body> [--reply-to <comment-id>] [--json]
  ", command!(), " issue comment edit <ID> <comment-id> <body> [--json]
  ", command!(), " issue comment delete <ID> <comment-id> [--json]
  ", command!(), " issue status <ID> <state> [--json]
  ", command!(), " issue build <ID> [--note <text>] [--json]
                                 Start a coding agent on an issue, then pick it up
  ", command!(), " agent start <ISSUE> [--cwd <dir>] -- <command…>
                                 Run a coding agent that outlives Lineup
  ", command!(), " agent list [--json] The agents running that way
  ", command!(), " agent stop <ISSUE>  Stop one
  ", command!(), " project list (--team <key> | --view <name>)
  ", command!(), " project show <project>
  ", command!(), " project create --team <key>... --name <text> [--description <text>]
                            [--content <markdown>] [--lead <who>] [--status <name>]
                            [--priority <level>] [--start <date>] [--target <date>]
  ", command!(), " project update <project> [--name] [--description] [--content]
                            [--lead|none] [--status] [--priority] [--start|none]
                            [--target|none]
  ", command!(), " project delete <project>
  ", command!(), " milestone list <project>
  ", command!(), " milestone create <project> --name <text> [--description] [--target <date>]
  ", command!(), " milestone update <project> <milestone> [--name] [--description] [--target|none]
  ", command!(), " milestone delete <project> <milestone>
  ", command!(), " team list | team show <key>
                                 Teams; a team's states, members, and labels
  ", command!(), " cycle list --team <key>
  ", command!(), " view list [--team <key>]
  ", command!(), " favorite list       Each of these takes --json too
  ", command!(), " tui screen [--json]
                                 The screen of the Lineup running here
  ", command!(), " tui press <keys>    Press keys in it (`g m`, `<Enter>`, `<C-k>`)
  ", command!(), " tui type <text>     Type into the field that has focus
  ", command!(), " tui run <title>     Run a command palette entry by its title
  ", command!(), " tui open <ID>       Open an issue in it
  ", command!(), " tui quit            Quit it
  ", command!(), " config list [--directory <path>]
                                 Every setting, its value, and where the value is from
  ", command!(), " config get <key>    One setting's value alone
  ", command!(), " config set <key> <value>
                                 Change a setting in config.toml
  ", command!(), " config unset <key>  Remove it from config.toml, so its default applies
                                 Each of these takes --json too
  ", command!(), " paths [--json]      Where the config and the state (view snapshots) live
  ", command!(), " migrate [--fresh]   Copy linear-tui's settings to Lineup, once
                                 (--fresh: start without them)

<ID> is an identifier (ENG-123) or an issue URL. A <body> or <text> of `-`
is read from stdin, by one argument at most.
");

/// Run the subcommand `args` names — all but `auth`, which
/// `crate::commands` handles.
pub async fn handle_subcommand(args: &[String], host: &impl Host) -> Result<()> {
    match args[0].as_str() {
        "context" => context::run(&args[1..], host),
        "tui" => tui::run(&args[1..], host).await,
        "issue" => issue::run(&args[1..], host).await,
        "agent" => agent::run(&args[1..], host).await,
        "project" | "milestone" | "team" | "cycle" | "view" | "favorite" => {
            let linear = host.linear().await?;
            let rest = &args[1..];
            let out = match args[0].as_str() {
                "project" => project::run(rest, &linear).await?,
                "milestone" => project::run_milestone(rest, &linear).await?,
                "team" => browse::team(rest, &linear).await?,
                "cycle" => browse::cycles(rest, &linear, host.now()).await?,
                "view" => browse::views(rest, &linear).await?,
                _ => browse::favorites(rest, &linear).await?,
            };
            println!("{}", out.trim_end());
            Ok(())
        }
        "config" => {
            println!("{}", config::run(&args[1..], host)?.trim_end());
            Ok(())
        }
        "paths" => paths::run(&args[1..], host),
        "migrate" => {
            print!("{}", migrate::run(&args[1..], host)?);
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        "--version" | "-V" => {
            println!("{COMMAND} {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => {
            eprint!("{USAGE}");
            anyhow::bail!("unknown command: {other}")
        }
    }
}
