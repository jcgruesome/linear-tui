//! The subcommands, assembled: `main` hands them here, and they run against
//! the infra — each on its own, so each builds what it needs, as `main` does
//! for the TUI.
//!
//! [`Infra`] is the [`Host`] the subcommands in `crate::interface::cli` run
//! against. `lineup auth …` is handled here in full: signing in sets up
//! the infra itself, so there is nothing for a subcommand to ask of it.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::config::{self, Config};
use crate::core::entity::{AgentLink, HandoffSettings, Hosted, Instance, Organization, Settings};
use crate::core::message::Message;
use crate::core::usecase::settings::{self as settings_usecase, Change, Plan, Survey};
use crate::core::usecase::{Request, agent};
use crate::infra::agent_host;
use crate::infra::disk::snapshot::{self, Shelf};
use crate::infra::linear::auth;
use crate::infra::linear::auth::token::TokenStore;
use crate::infra::linear::client::LinearClient;
use crate::infra::{dispatch, herdr, migrate, settings};
use crate::interface::cli::{self, Host, Linear, USAGE};
use crate::name::COMMAND;

/// Run the subcommand `args` names.
pub async fn run(args: &[String]) -> Result<()> {
    match args[0].as_str() {
        "auth" => auth(&args[1..]).await,
        _ => cli::handle_subcommand(args, &Infra).await,
    }
}

/// The commands that run before linear-tui's settings are dealt with:
/// the migration itself, and those that only say where things are or
/// what the program is.
const BEFORE_MIGRATING: [&str; 7] = [
    "migrate",
    "paths",
    "help",
    "--help",
    "-h",
    "--version",
    "-V",
];

/// Refuse to start while `LINEAR_TUI_STATE_DIR` stands in for
/// `LINEUP_STATE_DIR`, or while linear-tui's settings are there and
/// Lineup has none (`usecase::settings::must_migrate`), unless the command
/// is one that runs before migrating. Run before the terminal is taken.
pub fn check_start(command: Option<&str>) -> Result<()> {
    if command.is_some_and(|command| BEFORE_MIGRATING.contains(&command)) {
        return Ok(());
    }
    // The variables first: the survey reads the state folder they choose.
    snapshot::state_dir()?;
    if let Some(refusal) = settings_usecase::must_migrate(&migrate::survey(false)?) {
        bail!(refusal);
    }
    Ok(())
}

/// What the subcommands run against: the credentials `lineup auth` set
/// up, and the view snapshots on disk.
struct Infra;

impl Host for Infra {
    type Linear = SignedIn;

    async fn linear(&self) -> Result<SignedIn> {
        let config_path = Config::path()?;
        let config = Config::load_from(&config_path)?;
        let token_store = TokenStore::new()?;
        if !auth::has_credentials(&token_store, &config)? {
            bail!(
                "Not signed in. Run `{COMMAND} auth login` (or `{COMMAND} auth token <key>`) first."
            );
        }
        let method = auth::resolve_auth(&token_store, config.auth.api_key.as_deref()).await?;
        Ok(SignedIn {
            client: LinearClient::new(method.into_credentials(token_store)),
            per_page: config.ui.items_per_page,
            config_path,
        })
    }

    fn workspace_of(&self, cwd: &Path) -> PathBuf {
        snapshot::workspace_of(cwd)
    }

    fn instances(&self, workspace: &Path) -> Result<Vec<Instance>> {
        Ok(Shelf::new(&snapshot::state_dir()?, workspace).instances())
    }

    fn snapshot_file(&self, workspace: &Path, pid: u32) -> Result<PathBuf> {
        Ok(Shelf::new(&snapshot::state_dir()?, workspace).path_for(pid))
    }

    fn state_dir(&self) -> Result<PathBuf> {
        snapshot::state_dir()
    }

    fn acting_organization(&self) -> Option<Organization> {
        TokenStore::new()
            .ok()?
            .load()
            .ok()?
            .current_account()?
            .organization
            .clone()
    }

    fn now(&self) -> u64 {
        snapshot::unix_now()
    }

    fn handoff_settings(&self, cwd: &Path) -> Result<HandoffSettings> {
        handoff_settings_in(&Config::path()?, cwd)
    }

    fn panes(&self) -> bool {
        crate::infra::agent_host::PANES
    }

    fn settings(&self) -> Result<Settings> {
        settings::read(&Config::path()?)
    }

    fn write_setting(&self, change: &Change) -> Result<Settings> {
        settings::write(&Config::path()?, change)
    }

    fn settings_directory(&self, directory: &str) -> Result<String> {
        let cwd = std::env::current_dir()?;
        let config = Config::load_from(&Config::path()?)?;
        filed_directory(&config, directory, &cwd)
    }

    fn named_directory(&self, directory: &str) -> Result<String> {
        let cwd = std::env::current_dir()?;
        let config = Config::load_from(&Config::path()?)?;
        Ok(config.named_key(&config::directory_named(directory, &cwd)?))
    }

    fn survey(&self, full: bool) -> Result<Survey> {
        migrate::survey(full)
    }

    fn migrate(&self, survey: &Survey, plan: &Plan) -> Result<()> {
        migrate::carry_out(survey, plan)
    }

    fn migrated_from(&self) -> Option<String> {
        migrate::record()
    }

    async fn agents(&self) -> Result<Vec<AgentLink>> {
        let mut agents = herdr_agents();
        let organization = self.acting_organization().map(|org| org.id.to_string());
        agents.extend(hosted_links(organization).await?);
        Ok(agents)
    }

    async fn hosted(&self) -> Result<Vec<Hosted>> {
        agent_host::list().await
    }

    fn is_dir(&self, dir: &Path) -> bool {
        dir.is_dir()
    }

    async fn agent(&self, request: agent::Request) -> Result<Message> {
        match request {
            agent::Request::StartHost(start) => {
                agent_host::start(&start).await?;
                Ok(Message::HostStarted(Box::new(start)))
            }
            agent::Request::StopHost { identifier } => {
                agent_host::stop(&identifier).await?;
                Ok(Message::HostStopped(identifier))
            }
            other => bail!("not a request for a hosted agent: {other:?}"),
        }
    }
}

/// What a hand-off judges, as the config file at `config_path` gives it for
/// `cwd`. A file that cannot be read or parsed is an error, never "nothing
/// set": the file can break between this load and the one in `linear()`.
fn handoff_settings_in(config_path: &Path, cwd: &Path) -> Result<HandoffSettings> {
    let config = Config::load_from(config_path)?;
    Ok(config.handoff_settings(&snapshot::workspace_of(cwd), cwd))
}

/// herdr's agents, inside herdr; none anywhere else.
fn herdr_agents() -> Vec<AgentLink> {
    if !herdr::available() {
        return Vec::new();
    }
    // No file, or one that cannot be read, means no agents are known.
    herdr::agents_file()
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| herdr::parse_agents(&text).ok())
        .unwrap_or_default()
}

/// The hosted agents of `organization`, as any agent is seen: an exited one
/// as done, which no hand-off counts as working. A copy of Lineup without the feature
/// hosts none.
///
/// Covers: agent::hosted_rows
async fn hosted_links(organization: Option<String>) -> Result<Vec<AgentLink>> {
    #[cfg(all(unix, feature = "agent-terminal"))]
    let hosted = {
        use anyhow::Context as _;
        agent_host::list()
            .await
            .context("reading the agents Lineup hosts")?
    };
    #[cfg(not(all(unix, feature = "agent-terminal")))]
    let hosted: Vec<Hosted> = Vec::new();
    Ok(agent::hosted_rows(&hosted, organization.as_deref()).links)
}

/// Linear, through the client the TUI uses and its request code.
struct SignedIn {
    client: LinearClient,
    per_page: u32,
    /// Where config.toml is, for a request that writes a setting.
    config_path: PathBuf,
}

impl Linear for SignedIn {
    async fn execute(&self, request: Request) -> Message {
        dispatch::execute_request(&self.client, request, self.per_page, &self.config_path).await
    }
}

/// `lineup auth …`: signing in, and seeing which credentials are used.
async fn auth(args: &[String]) -> Result<()> {
    let token_store = TokenStore::new()?;

    match args.first().map(String::as_str) {
        Some("login") => {
            let tokens = auth::oauth::login().await?;
            let viewer = auth::add_account(&token_store, tokens).await?;
            println!("{}", auth::signed_in(&viewer));
            Ok(())
        }

        Some("status") => auth_status(&token_store).await,

        Some("list") => {
            list(&token_store)?;
            Ok(())
        }

        Some("switch") => {
            let Some(name) = args.get(1) else {
                list(&token_store)?;
                anyhow::bail!("Usage: {COMMAND} auth switch <workspace>");
            };
            let account = switch(&token_store, name)?;
            println!("Switched to {}.", account.label());
            Ok(())
        }

        Some("token") => {
            let Some(key) = args.get(1) else {
                anyhow::bail!("Usage: {COMMAND} auth token <api-key>");
            };
            // Verified before it is written, so a typo fails here and not at
            // the next launch.
            let viewer = auth::setup::save_api_key(key).await?;
            println!("API key saved. {}", auth::signed_in(&viewer));
            Ok(())
        }

        Some("set-oauth") => {
            let Some(client_id) = args.get(1) else {
                anyhow::bail!("Usage: {COMMAND} auth set-oauth <client-id> [client-secret]");
            };
            // No secret given removes the one stored before.
            config::edit_file(
                &Config::path()?,
                &[
                    (
                        &["auth", "oauth_client_id"],
                        Some(client_id.as_str().into()),
                    ),
                    (
                        &["auth", "oauth_client_secret"],
                        args.get(2).map(|secret| secret.as_str().into()),
                    ),
                ],
            )?;

            println!("Logins will now use your application ({client_id}).");
            println!("Register these redirect URIs on it:");
            for port in auth::oauth::callback_ports() {
                println!("  http://localhost:{port}/callback");
            }
            Ok(())
        }

        Some("logout") => {
            let clear_key = args.iter().any(|arg| arg == "--all");
            let name = args[1..].iter().find(|arg| !arg.starts_with("--"));
            let config = Config::load()?;

            if clear_key {
                token_store.clear()?;
                config::edit_file(&Config::path()?, &[(&["auth", "api_key"], None)])?;
                println!("Logged out of every workspace. Stored tokens and API key removed.");
                return Ok(());
            }

            let removed = token_store.update(|accounts| {
                let key = match name {
                    Some(name) => accounts.find(name).map(|a| a.key().cloned()),
                    None => accounts.current_account().map(|a| a.key().cloned()),
                };
                let removed = key.and_then(|key| accounts.remove(key.as_ref()));
                let next = accounts.current_account().map(|a| a.label());
                (removed, next)
            })?;
            match removed {
                (Some(account), next) => {
                    println!("Logged out of {}.", account.label());
                    if let Some(next) = next {
                        println!("Now using {next}.");
                    }
                }
                (None, _) => match name {
                    Some(name) => anyhow::bail!("No workspace named '{name}' is signed in."),
                    None => println!("No OAuth token was stored."),
                },
            }
            if config.auth.api_key.is_some() && token_store.load()?.is_empty() {
                println!(
                    "An API key is still set in config.toml — \
                     `{COMMAND} auth logout --all` removes that too."
                );
            }
            Ok(())
        }

        _ => {
            print!("{USAGE}");
            Ok(())
        }
    }
}

/// `auth list`: every signed-in workspace, the current one marked.
///
/// Covers: workspace::signed_in
fn list(token_store: &TokenStore) -> Result<()> {
    let accounts = token_store.load()?;
    if accounts.is_empty() {
        println!("No workspace is signed in through the browser. Run `{COMMAND} auth login`.");
        return Ok(());
    }
    for account in &accounts.accounts {
        let mark = if accounts.is_current(account) {
            "*"
        } else {
            " "
        };
        match &account.user {
            Some(user) => println!("{mark} {}  as {user}", account.label()),
            None => println!("{mark} {}", account.label()),
        }
    }
    Ok(())
}

/// `auth switch`: make the workspace `name` names the current one; with no
/// name, the workspaces to pick from are listed.
///
/// Covers: workspace::open_switcher, workspace::pick
fn switch(token_store: &TokenStore, name: &str) -> Result<auth::token::Account> {
    token_store
        .update(|accounts| {
            let account = accounts.find(name).cloned()?;
            accounts.current = account.key().cloned();
            Some(account)
        })?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "No workspace named '{name}' is signed in. \
                 `{COMMAND} auth list` shows them; `{COMMAND} auth login` adds one."
            )
        })
}

async fn auth_status(token_store: &TokenStore) -> Result<()> {
    let config = Config::load()?;
    let accounts = token_store.load()?;

    println!("Application  {}", auth::oauth::application_summary()?);
    match accounts.current_account() {
        Some(account) => {
            println!("Workspace    {}", account.label());
            let remaining = account.tokens.seconds_until_expiry();
            if remaining > 0 {
                println!("OAuth token  valid for {}", format_duration(remaining));
            } else {
                println!(
                    "OAuth token  expired {} ago, refreshes on next use",
                    format_duration(-remaining)
                );
            }
            if accounts.accounts.len() > 1 {
                println!(
                    "Workspaces   {} signed in (`{COMMAND} auth list`)",
                    accounts.accounts.len()
                );
            }
            println!("Stored in    {}", token_store.path().display());
        }
        None => println!("OAuth token  none"),
    }
    println!(
        "API key      {}",
        match config.auth.api_key {
            Some(_) => "set in config.toml",
            None => "none",
        }
    );

    println!();
    match auth::resolve_auth(token_store, config.auth.api_key.as_deref()).await {
        Ok(method) => match auth::identify(&method).await {
            Ok(viewer) => println!("{} Via {}.", auth::signed_in(&viewer), method.label()),
            Err(e) => println!("Stored credentials were rejected by the API: {e}"),
        },
        Err(e) => println!("{e}"),
    }
    Ok(())
}

/// The key the directory `typed` (from `cwd`) has its settings filed
/// under in `config`: resolved with the repository it belongs to, as the
/// Settings screen resolves the folder lineup runs in
/// (`usecase::settings::directory_entry`).
fn filed_directory(config: &Config, typed: &str, cwd: &Path) -> Result<String> {
    let folder = config::directory_named(typed, cwd)?;
    Ok(config.settings_key(&snapshot::workspace_of(&folder), &folder))
}

fn format_duration(seconds: i64) -> String {
    match seconds {
        s if s >= 3600 => format!("{}h {}m", s / 3600, (s % 3600) / 60),
        s if s >= 60 => format!("{}m", s / 60),
        s => format!("{s}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch directory holding a `config.toml` with `text`, for one test;
    /// never the real config directory.
    fn config_file(name: &str, text: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("lineup-commands-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    const BROKEN: &str = "[agent\nhandoff = \"run\"\n";

    /// A config file that cannot be parsed fails with the load error, not
    /// with "nothing set".
    #[test]
    fn a_broken_config_fails_the_hand_off_settings_with_its_load_error() {
        let (dir, path) = config_file("handoff-broken", BROKEN);
        let error = handoff_settings_in(&path, &dir).unwrap_err();
        assert!(
            format!("{error:#}").contains("Failed to parse config"),
            "{error:#}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A config file that reads gives its hand-off command and agent.
    #[test]
    fn a_config_that_reads_gives_its_hand_off_settings() {
        let (dir, path) = config_file(
            "handoff-ok",
            "[agent]\nhandoff = \"run\"\nharness = \"claude\"\n",
        );
        let settings = handoff_settings_in(&path, &dir).unwrap();
        assert_eq!(settings.handoff.as_deref(), Some("run"));
        assert_eq!(settings.here_harness.as_deref(), Some("claude"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A config file that cannot be read at all (here, a directory) fails
    /// the hand-off settings too.
    #[test]
    fn an_unreadable_config_fails_the_hand_off_settings() {
        let (dir, _) = config_file("agent-unreadable", "");
        let error = handoff_settings_in(&dir, &dir).unwrap_err();
        assert!(
            format!("{error:#}").contains("Failed to read config"),
            "{error:#}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    use std::fs;

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    /// A fresh git repository with the folder `web/src` in it, resolved.
    fn repository(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("lineup-commands-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("web").join("src")).unwrap();
        git(&root, &["init", "-q"]);
        fs::canonicalize(&root).unwrap()
    }

    /// A config whose only directory entry is `folder`, spelled as its
    /// absolute path. The path is a TOML literal string, so a Windows path's
    /// backslashes are kept as written.
    fn config_with_entry(folder: &Path) -> Config {
        Config::parse(&format!(
            "[workspaces.'{}']\nteam = \"WEB\"\n",
            folder.display()
        ))
        .unwrap()
    }

    /// From a subfolder of a repository, `lineup config` files a
    /// directory's settings under the entry the Settings screen does: the
    /// repository root's, when the root has one.
    #[test]
    fn a_subfolder_reaches_the_entry_the_settings_screen_does() {
        let root = repository("subfolder");
        let sub = root.join("web").join("src");
        let config = config_with_entry(&root);
        let screen = config.settings_key(&snapshot::workspace_of(&sub), &sub);
        assert_eq!(screen, root.display().to_string());
        assert_eq!(filed_directory(&config, ".", &sub).unwrap(), screen);
        assert_eq!(
            filed_directory(&config, sub.to_str().unwrap(), &root).unwrap(),
            screen
        );
    }

    /// A change naming a subfolder's path goes to that subfolder's own
    /// entry, even where the repository root's entry applies to it.
    #[test]
    fn a_named_subfolder_is_filed_under_its_own_path() {
        let root = repository("named");
        let sub = root.join("web").join("src");
        let config = config_with_entry(&root);
        assert_eq!(config.named_key(&sub), config::home_relative(&sub));
        assert_eq!(config.named_key(&root), root.display().to_string());
    }

    /// With no entry, both file a subfolder's settings under the
    /// repository's root, and a configured subfolder wins over the root.
    #[test]
    fn a_subfolder_is_filed_alike_with_no_entry_and_with_its_own() {
        let root = repository("no-entry");
        let sub = root.join("web").join("src");
        let config = Config::default();
        let screen = config.settings_key(&snapshot::workspace_of(&sub), &sub);
        assert_eq!(screen, config::home_relative(&root));
        assert_eq!(filed_directory(&config, ".", &sub).unwrap(), screen);

        let web = root.join("web");
        let config = config_with_entry(&web);
        let screen = config.settings_key(&snapshot::workspace_of(&sub), &sub);
        assert_eq!(screen, web.display().to_string());
        assert_eq!(filed_directory(&config, ".", &sub).unwrap(), screen);
    }
}
