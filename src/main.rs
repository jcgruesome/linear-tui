mod commands;
mod config;
mod core;
mod infra;
mod interface;
mod logging;
mod name;
mod private_file;
mod runtime;

use crate::core::{entity, usecase};
use infra::disk::snapshot;
use infra::herdr;
use infra::linear::auth;
use interface::tui::{app, event};
use interface::{cli, control};

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::{
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{
        EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
        supports_keyboard_enhancement,
    },
};
use ratatui::{
    Terminal,
    backend::{Backend, CrosstermBackend, TestBackend},
};

use base64::Engine;

use crate::name::{COMMAND, command};
use app::App;
use auth::token::TokenStore;
use config::Config;
use entity::OrganizationId;
use infra::linear::client::LinearClient;
use runtime::Runtime;

/// The size of the screen a headless instance draws, unless told otherwise.
const HEADLESS_SIZE: (u16, u16) = (120, 40);

/// How a launch runs the TUI.
#[derive(Clone, Copy)]
enum Mode {
    /// In this terminal.
    Terminal,
    /// With no terminal, for agents alone: they read and drive it through
    /// the control channel (`lineup tui …`).
    Headless { size: (u16, u16) },
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();

    // An embedded hand-off's launcher becomes the agent, in the agent's
    // terminal: it logs nothing and starts no runtime, and returns only to
    // say which step failed.
    if args.get(1).map(String::as_str) == Some("agent")
        && args.get(2).map(String::as_str) == Some("launch")
    {
        let failure = infra::launch::launcher::launch_from_args(&args[3..]);
        eprintln!("{failure}");
        // A cmux workspace's launcher keeps its terminal open on a shell.
        let status = if failure.keep_open {
            infra::launch::launcher::keep_open(&failure)
        } else {
            1
        };
        std::process::exit(status);
    }

    // The log goes to a file, so a host (whose stdout carries its one ready
    // line) logs as every other launch does.
    let _log_guard = logging::init();

    // A hosted agent's host builds a runtime of its own on the thread that
    // owns its terminal, so it runs outside the one every other launch uses.
    if args.get(1).map(String::as_str) == Some("agent")
        && args.get(2).map(String::as_str) == Some("host")
    {
        return infra::agent_host::serve_from_args(&args[3..]);
    }

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the runtime")?
        .block_on(run(args))
}

/// Every launch but a host: the TUI, or a subcommand.
async fn run(args: Vec<String>) -> Result<()> {
    // Before anything else, and before the terminal is taken: Lineup does
    // not start beside linear-tui's settings without a word.
    commands::check_start(args.get(1).map(String::as_str))?;
    // `open <ID>` and `--headless` run the TUI; every other subcommand runs
    // without it.
    let (mode, open) = match args.get(1).map(String::as_str) {
        Some("open") => {
            let [_, _, key] = args.as_slice() else {
                anyhow::bail!("Usage: {COMMAND} open <ID>");
            };
            (Mode::Terminal, Some(cli::issue_key(key)?))
        }
        Some("--headless") => (headless_mode(&args[2..])?, None),
        Some(_) => return commands::run(&args[1..]).await,
        None => (Mode::Terminal, None),
    };

    // Load config and authenticate. The file's path is resolved once: the
    // runtime writes settings there and reads them back.
    let config_path = Config::path()?;
    let config = Config::load_from(&config_path)?;
    let token_store = TokenStore::new()?;
    let auth = match mode {
        Mode::Terminal => match authenticate(&token_store, &config, &config_path).await? {
            Some(auth) => auth,
            None => return Ok(()),
        },
        // Nobody is there to answer the first-run questions.
        Mode::Headless { .. } => {
            if !auth::has_credentials(&token_store, &config)? {
                anyhow::bail!(
                    "Not signed in. Run `{COMMAND} auth login` (or `{COMMAND} auth token <key>`) first."
                );
            }
            auth::resolve_auth(&token_store, config.auth.api_key.as_deref()).await?
        }
    };
    tracing::info!(method = auth.label(), "authenticated successfully");
    // Read again now: first-run setup may have written an API key, and the
    // settings' revision must be that of the file as it is now, or the first
    // change saved would be refused as made against an old reading.
    let (config, settings) = read_config(&config_path)?;
    let organization = auth.organization().map(|org| org.id.clone());

    // An entry for this directory in config.toml wins over the view
    // remembered for it.
    let origin = snapshot::this_process(std::env::current_dir()?);
    let pinned = config.workspace(&origin.workspace, &origin.cwd).cloned();
    let shelf = snapshot::state_dir()
        .map(|dir| snapshot::Shelf::new(&dir, &origin.workspace))
        .inspect_err(|e| tracing::warn!("snapshots disabled: {e:#}"))
        .ok();
    let restored = match &pinned {
        // Its team, if it names one, is opened on: see `App::apply_config`.
        Some(_) => None,
        // Asked for an issue, the remembered view is not reopened.
        None if open.is_some() => None,
        None => shelf
            .as_ref()
            .and_then(|s| reopen(s, &origin, organization.as_ref())),
    };
    let control_file = shelf
        .as_ref()
        .filter(|_| config.agent.control)
        .map(|s| control::endpoint_path(&s.path_for(origin.pid)));
    let recorder = shelf.as_ref().map(|shelf| {
        shelf.prune();
        snapshot::Recorder::new(shelf, origin.pid)
    });

    let client = LinearClient::new(auth.into_credentials(token_store.clone()));
    let app = new_app(
        &config,
        settings,
        &config_path,
        &token_store,
        &origin,
        restored,
        open.as_deref(),
    );
    let workspace = origin.workspace.clone();
    let mut runtime = Runtime::new(app, client, config_path.clone(), origin.clone(), recorder);
    // The agents lineup hosts, for the terminal and for `--headless`,
    // inside herdr and out.
    #[cfg(all(unix, feature = "agent-terminal"))]
    runtime.watch_hosts(snapshot::state_dir()?);

    // Agents drive this instance through the control channel.
    let endpoint = match control_file {
        Some(path) => match control::listen(path).await {
            Ok((commands, file)) => {
                runtime.accept_control(commands);
                Some(file)
            }
            Err(e) => {
                tracing::warn!("control channel disabled: {e:#}");
                None
            }
        },
        None => None,
    };

    let mut switcher = Switcher {
        config_path,
        token_store,
        origin,
        shelf,
        pinned: pinned.is_some(),
        organization,
        left: HashMap::new(),
    };
    let result = match mode {
        Mode::Terminal => run_in_terminal(&mut runtime, &mut switcher).await,
        Mode::Headless { size } => {
            if endpoint.is_none() {
                anyhow::bail!(
                    "A headless Lineup needs its control channel: set `[agent] control = true`."
                );
            }
            println!(
                "Lineup is running headless (pid {}) for {}; drive it with `{COMMAND} tui …` there.",
                std::process::id(),
                workspace.display()
            );
            run_headless(&mut runtime, size, &mut switcher).await
        }
    };
    // The control file goes once the instance stops.
    drop(endpoint);
    result
}

/// `--headless [--size <W>x<H>]`.
fn headless_mode(args: &[String]) -> Result<Mode> {
    let usage = concat!(
        "Usage: ",
        command!(),
        " --headless [--size <width>x<height>]"
    );
    let size = match args {
        [] => HEADLESS_SIZE,
        [flag, size] if flag == "--size" => {
            let (w, h) = size.split_once('x').context(usage)?;
            (w.parse().context(usage)?, h.parse().context(usage)?)
        }
        _ => anyhow::bail!("{usage}"),
    };
    Ok(Mode::Headless { size })
}

/// Resolve stored credentials, running first-run setup when there are none.
/// `None` means the user backed out of setup, which ends the run quietly.
async fn authenticate(
    token_store: &TokenStore,
    config: &Config,
    config_path: &Path,
) -> Result<Option<auth::AuthMethod>> {
    if auth::has_credentials(token_store, config)? {
        return auth::resolve_auth(token_store, config.auth.api_key.as_deref())
            .await
            .map(Some);
    }

    if !auth::setup::run(token_store).await? {
        return Ok(None);
    }

    // Setup may have written an API key, so the file on disk is newer than ours.
    let config = Config::load_from(config_path)?;
    auth::resolve_auth(token_store, config.auth.api_key.as_deref())
        .await
        .map(Some)
}

/// config.toml at `path`: as the app takes it, and as its settings.
fn read_config(path: &Path) -> Result<(Config, entity::Settings)> {
    Ok((Config::load_from(path)?, infra::settings::read(path)?))
}

/// The view a launch in `origin`'s repository reopens, signed in to
/// `organization`: see `usecase::instance::to_reopen`.
fn reopen(
    shelf: &snapshot::Shelf,
    origin: &entity::Origin,
    organization: Option<&OrganizationId>,
) -> Option<entity::snapshot::ViewSnapshot> {
    let instances = shelf.instances();
    usecase::instance::to_reopen(&instances, &origin.id(), organization).map(|i| i.view.clone())
}

/// A fresh session's state, reopening `restored` or the issue `open` names.
fn new_app(
    config: &Config,
    settings: entity::Settings,
    config_path: &Path,
    token_store: &TokenStore,
    origin: &entity::Origin,
    restored: Option<entity::snapshot::ViewSnapshot>,
    open: Option<&str>,
) -> App {
    // `App::new` seeds the initial Teams/Viewer requests.
    let mut app = App::new(config);
    // Inside herdr, the actions that hand work to its plugin are offered.
    app.herdr = herdr::available();
    app.panes = infra::agent_host::PANES;
    // The directory's own team and commands, now that it is known.
    app.directory = Some(app::Directory {
        workspace: origin.workspace.clone(),
        cwd: origin.cwd.clone(),
    });
    app.apply_config(config);
    app.settings = settings;
    app.config_file = Some(config::home_relative(config_path));
    app.workspaces = workspace_entries(token_store);
    if let Some(snapshot) = restored {
        tracing::info!(updated_at = %snapshot.updated_at, "restoring the last view");
        app.restore(snapshot);
    }
    if let Some(identifier) = open {
        app.open_on_launch(identifier);
    }
    app
}

/// The signed-in workspaces the switcher offers: see
/// `usecase::workspace::signed_in`.
fn workspace_entries(token_store: &TokenStore) -> Vec<entity::Workspace> {
    let Ok(accounts) = token_store.load() else {
        return Vec::new();
    };
    usecase::workspace::signed_in(
        accounts
            .accounts
            .iter()
            .map(|account| (account.organization.clone(), accounts.is_current(account))),
    )
}

/// Moving between workspaces: switching ends one session and starts another
/// on the same screen, with that workspace's credentials and a fresh app.
struct Switcher {
    /// config.toml, read again for each new session: a setting may have
    /// been saved since the last.
    config_path: PathBuf,
    token_store: TokenStore,
    origin: entity::Origin,
    /// Where a view to reopen is looked for after switching workspace.
    shelf: Option<snapshot::Shelf>,
    /// Whether config.toml pins this directory, which reopens no view.
    pinned: bool,
    /// The workspace the session in progress acts in.
    organization: Option<OrganizationId>,
    /// The view each workspace was left on this run, to come back to.
    left: usecase::workspace::LeftViews,
}

impl Switcher {
    /// Start the session the user asked for, if they picked a workspace.
    /// Returns whether lineup keeps running: false once they quit.
    async fn switch(&mut self, runtime: &mut Runtime) -> bool {
        let Some(target) = runtime.app.switch_to.take() else {
            return false;
        };
        let (config, settings) = match read_config(&self.config_path) {
            Ok(read) => read,
            Err(e) => {
                runtime
                    .app
                    .set_error(format!("Could not switch workspace: {e:#}"));
                return true;
            }
        };
        // The one await on the UI's path: a token past its expiry is renewed
        // before the new session can send anything. The status line says so.
        let api_key = config.auth.api_key.as_deref();
        match auth::switch_to(&self.token_store, api_key, &target).await {
            Ok(auth) => {
                tracing::info!(organization = %target, "switched workspace");
                if let Some(org) = self.organization.take() {
                    let view = runtime
                        .app
                        .snapshot(&self.origin, snapshot::timestamp_now());
                    usecase::workspace::leave(&mut self.left, org, view);
                }
                self.organization = Some(target.clone());
                let client = LinearClient::new(auth.into_credentials(self.token_store.clone()));
                let (shelf, origin) = (&self.shelf, &self.origin);
                let restored = usecase::workspace::view_on_return(
                    &mut self.left,
                    &target,
                    self.pinned,
                    || {
                        shelf
                            .as_ref()
                            .and_then(|s| reopen(s, origin, Some(&target)))
                    },
                );
                let app = new_app(
                    &config,
                    settings,
                    &self.config_path,
                    &self.token_store,
                    &self.origin,
                    restored,
                    None,
                );
                runtime.restart(app, client);
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not switch workspace");
                runtime
                    .app
                    .set_error(format!("Could not switch workspace: {e:#}"));
            }
        }
        true
    }
}

/// A mode lineup turns on in the terminal it runs in. `TerminalGuard`
/// turns them on in this order, and off in the reverse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TerminalMode {
    Raw,
    AlternateScreen,
    MouseCapture,
    /// A paste comes as one event, not as key presses: an agent's pane takes
    /// it as one paste, and the board never runs it as bindings.
    BracketedPaste,
    /// The kitty keyboard protocol. Linear binds actions to Ctrl+punctuation
    /// (copy ID, copy branch name) and to Ctrl+M, none of which a legacy
    /// terminal can distinguish; terminals without it fall back to the
    /// plain-key aliases in `keys.rs`.
    EnhancedKeys,
}

/// The terminal's modes, as `TerminalGuard` sets them.
trait Modes {
    fn turn_on(&self, mode: TerminalMode) -> io::Result<()>;
    /// Never fails: on the way out each mode is turned off whatever became
    /// of the one before.
    fn turn_off(&self, mode: TerminalMode);
    fn supports_enhanced_keys(&self) -> bool;
}

/// The terminal lineup runs in, through crossterm.
struct Crossterm;

impl Modes for Crossterm {
    fn turn_on(&self, mode: TerminalMode) -> io::Result<()> {
        let mut out = io::stdout();
        match mode {
            TerminalMode::Raw => enable_raw_mode(),
            TerminalMode::AlternateScreen => execute!(out, EnterAlternateScreen),
            TerminalMode::MouseCapture => execute!(out, EnableMouseCapture),
            TerminalMode::BracketedPaste => execute!(out, EnableBracketedPaste),
            TerminalMode::EnhancedKeys => execute!(
                out,
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            ),
        }
    }

    fn turn_off(&self, mode: TerminalMode) {
        let mut out = io::stdout();
        // On the way out there is nobody to tell: the next mode is tried.
        let _ = match mode {
            TerminalMode::Raw => disable_raw_mode(),
            TerminalMode::AlternateScreen => execute!(out, LeaveAlternateScreen),
            TerminalMode::MouseCapture => execute!(out, DisableMouseCapture),
            TerminalMode::BracketedPaste => execute!(out, DisableBracketedPaste),
            TerminalMode::EnhancedKeys => execute!(out, PopKeyboardEnhancementFlags),
        };
    }

    fn supports_enhanced_keys(&self) -> bool {
        supports_keyboard_enhancement().unwrap_or(false)
    }
}

/// RAII guard so the terminal is restored even if the loop returns an error.
struct TerminalGuard<M: Modes = Crossterm> {
    modes: M,
    /// The modes this terminal takes, in the order they are turned on: the
    /// kitty keyboard protocol only where the terminal has it.
    taken: Vec<TerminalMode>,
    /// Those on now, in the order they were turned on: all of `taken` but
    /// after a suspend, or a resume that failed partway. Only these are
    /// ever turned off.
    on: std::cell::RefCell<Vec<TerminalMode>>,
}

impl TerminalGuard {
    fn enter() -> Result<Self> {
        Ok(Self::enter_with(Crossterm)?)
    }
}

impl<M: Modes> TerminalGuard<M> {
    /// Turn on every mode, in order. One that fails turns off, in the
    /// reverse order, those already on, so a failed enter leaves the
    /// terminal as it found it (bracketed paste, raw mode and the rest).
    fn enter_with(modes: M) -> io::Result<Self> {
        let mut taken = Vec::new();
        for mode in [
            TerminalMode::Raw,
            TerminalMode::AlternateScreen,
            TerminalMode::MouseCapture,
            TerminalMode::BracketedPaste,
        ] {
            turn_on(&modes, &mut taken, mode)?;
        }
        // Asked once raw mode is on, as the query's answer must not echo.
        if modes.supports_enhanced_keys() {
            turn_on(&modes, &mut taken, TerminalMode::EnhancedKeys)?;
        }
        let on = std::cell::RefCell::new(taken.clone());
        Ok(Self { modes, taken, on })
    }

    /// Hand the terminal back as it was, for a program of the user's, or
    /// for the shell on the way out (dropped, on a quit, an error or a
    /// panic). Bracketed paste is turned off with the mouse: a terminal left
    /// in it wraps everything pasted into the shell in its markers.
    fn suspend(&self) {
        for mode in self.on.take().iter().rev() {
            self.modes.turn_off(*mode);
        }
    }

    /// Take the terminal again after [`Self::suspend`]. A failure here
    /// leaves on what was turned on again, which the drop turns off.
    fn resume(&self) -> Result<()> {
        for mode in &self.taken {
            self.modes.turn_on(*mode)?;
            self.on.borrow_mut().push(*mode);
        }
        Ok(())
    }
}

/// Turn `mode` on and note it, or turn off what `on` holds, newest first,
/// and give the error.
fn turn_on(modes: &impl Modes, on: &mut Vec<TerminalMode>, mode: TerminalMode) -> io::Result<()> {
    if let Err(error) = modes.turn_on(mode) {
        for done in on.iter().rev() {
            modes.turn_off(*done);
        }
        return Err(error);
    }
    on.push(mode);
    Ok(())
}

impl<M: Modes> Drop for TerminalGuard<M> {
    fn drop(&mut self) {
        self.suspend();
    }
}

/// Write a description in `$EDITOR`, lending it the terminal, and hand what
/// was saved to the app.
fn edit_in_editor<B>(
    runtime: &mut Runtime,
    guard: &TerminalGuard,
    terminal: &mut Terminal<B>,
    job: app::EditorJob,
) -> Result<()>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
{
    guard.suspend();
    let edited = infra::editor::edit(&job.text);
    guard.resume()?;
    terminal.clear()?;
    match edited {
        Ok(text) => runtime.app.description_edited(&job.issue_id, text),
        Err(e) => runtime
            .app
            .set_error(format!("Could not open your editor: {e:#}")),
    }
    runtime.touch();
    Ok(())
}

/// Whether a session is over: the user quit, or picked another workspace.
/// Not while a settings change is being written or waits its turn: the
/// session ends once every one is answered, so a change asked for just
/// before is never dropped with the app that held it; meanwhile the status
/// line says the settings are being saved. Every settings request is
/// answered, even by a task that dies (`runtime::settings_answer`).
/// A switch is drawn first, so "Switching to …" shows while the next session
/// is prepared.
fn session_over<B>(runtime: &mut Runtime, terminal: &mut Terminal<B>) -> Result<bool>
where
    B: Backend,
    B::Error: Send + Sync + 'static,
{
    let ending = runtime.app.switch_to.is_some() || runtime.app.should_quit;
    if ending && !runtime.app.settings_settled() {
        const SAVING: &str = "Saving settings\u{2026}";
        if runtime.app.view.status_message.as_deref() != Some(SAVING) {
            runtime.app.set_status(SAVING);
            runtime.touch();
        }
        return Ok(false);
    }
    if runtime.app.switch_to.is_some() {
        runtime.touch();
        runtime.draw(terminal)?;
        return Ok(true);
    }
    Ok(runtime.app.should_quit)
}

/// Draw a frame, asking the terminal to show it only once it is complete
/// (synchronized output, mode 2026), so a large redraw never shows half
/// drawn. A terminal that does not know the mode ignores the request.
fn draw_whole_frames(
    runtime: &mut Runtime,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
) -> Result<()> {
    use crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
    if !runtime.will_draw() {
        return Ok(());
    }
    execute!(io::stdout(), BeginSynchronizedUpdate)?;
    let drawn = runtime.draw(terminal);
    // Ended even when drawing failed: a terminal left waiting shows nothing.
    execute!(io::stdout(), EndSynchronizedUpdate)?;
    drawn
}

/// The TUI in this terminal, until the user quits.
async fn run_in_terminal(runtime: &mut Runtime, switcher: &mut Switcher) -> Result<()> {
    let guard = TerminalGuard::enter()?;
    // Asked once, in raw mode and before anything reads the terminal's input:
    // an agent's pane answers the agent's colour queries with them. Only from
    // a terminal on stdin, which is where crossterm reads keys from too.
    // An answer the wait did not see may come later, read as key presses:
    // dropped for a few seconds (`LateAnswer`).
    let mut late = event::LateAnswer::default();
    #[cfg(all(unix, feature = "agent-terminal"))]
    if io::IsTerminal::is_terminal(&io::stdin()) {
        let colours = infra::terminal::ask_outer_colours(
            io::stdin(),
            &mut io::stdout(),
            Duration::from_secs(1),
        );
        if colours.fg.is_none() || colours.bg.is_none() {
            late.arm(Instant::now() + event::LATE_ANSWER_WINDOW);
        }
        runtime.set_outer_colours(colours);
    }
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    terminal.hide_cursor()?;

    loop {
        // There is a terminal to lend $EDITOR, in every session.
        runtime.app.external_editor = true;
        let progress = infra::terminal::shows_progress(
            std::env::var("TERM_PROGRAM").ok().as_deref(),
            std::env::var("TERM").ok().as_deref(),
        );
        let mut handing_off = runtime.app.handing_off.is_some();
        loop {
            runtime.send_queued(Instant::now());
            draw_whole_frames(runtime, &mut terminal)?;
            runtime.answer_waiting(Instant::now());

            // Drain completed requests without blocking.
            let mut moved = runtime.receive();

            if let Some(text) = runtime.app.outbox.clipboard.take() {
                copy_to_clipboard(&text)?;
            }
            // Tell the terminal when a hand-off starts and how it ended.
            let now_handing_off = runtime.app.handing_off.is_some();
            let signals = infra::terminal::hand_off_signals(
                handing_off,
                now_handing_off,
                runtime.app.view.status_message.as_deref(),
            );
            handing_off = now_handing_off;
            tell_terminal(&signals, progress)?;

            moved |= event::poll_and_handle(&mut runtime.app, &mut late)?;
            moved |= runtime.serve_control();
            if let Some(job) = runtime.app.outbox.editor.take() {
                edit_in_editor(runtime, &guard, &mut terminal, job)?;
                moved = true;
            }
            runtime.settle(moved, Instant::now());

            if session_over(runtime, &mut terminal)? {
                break;
            }
        }
        if !switcher.switch(runtime).await {
            break;
        }
    }

    runtime.close();
    Ok(())
}

/// How often a headless instance looks for work when it has none.
const HEADLESS_IDLE: Duration = Duration::from_millis(20);

/// The TUI with no terminal, until an agent quits it or the process is
/// interrupted.
async fn run_headless(
    runtime: &mut Runtime,
    size: (u16, u16),
    switcher: &mut Switcher,
) -> Result<()> {
    runtime.hold_external();
    let mut terminal = Terminal::new(TestBackend::new(size.0, size.1))?;
    let interrupted = tokio::signal::ctrl_c();
    tokio::pin!(interrupted);

    'run: loop {
        loop {
            runtime.send_queued(Instant::now());
            runtime.draw(&mut terminal)?;
            runtime.answer_waiting(Instant::now());

            let mut moved = runtime.receive();
            moved |= runtime.serve_control();
            // Noted in the same pass as the key that copied, so the answer to
            // that key already says so.
            if let Some(text) = runtime.app.outbox.clipboard.take() {
                runtime.note_held(format!("would copy {text:?} to the clipboard"));
            }
            runtime.settle(moved, Instant::now());

            if session_over(runtime, &mut terminal)? {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep(HEADLESS_IDLE) => {}
                _ = &mut interrupted => break 'run,
            }
        }
        if !switcher.switch(runtime).await {
            break;
        }
    }

    runtime.close();
    Ok(())
}

/// Push `text` to the system clipboard with an OSC 52 escape sequence.
///
/// This goes through the terminal rather than a platform clipboard API, so it
/// also works over SSH. Terminals that disable OSC 52 will simply ignore it,
/// and tmux needs `set -g set-clipboard on`.
/// Write `signals` to the terminal.
fn tell_terminal(signals: &[infra::terminal::Signal], progress: bool) -> Result<()> {
    if signals.is_empty() {
        return Ok(());
    }
    let mut stdout = io::stdout();
    for signal in signals {
        write!(stdout, "{}", infra::terminal::encode(signal, progress))?;
    }
    stdout.flush()?;
    Ok(())
}

fn copy_to_clipboard(text: &str) -> Result<()> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(text);
    let mut stdout = io::stdout();
    write!(stdout, "\x1b]52;c;{encoded}\x07")?;
    stdout.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal that records what was turned on and off, and fails to
    /// turn on `fails` when it is asked to.
    struct Recorded {
        fails: std::cell::Cell<Option<TerminalMode>>,
        enhanced: bool,
        log: std::cell::RefCell<Vec<(bool, TerminalMode)>>,
    }

    impl Recorded {
        fn new(fails: Option<TerminalMode>, enhanced: bool) -> Self {
            Self {
                fails: std::cell::Cell::new(fails),
                enhanced,
                log: std::cell::RefCell::default(),
            }
        }

        fn log(&self) -> Vec<(bool, TerminalMode)> {
            self.log.borrow().clone()
        }
    }

    impl Modes for &Recorded {
        fn turn_on(&self, mode: TerminalMode) -> io::Result<()> {
            if self.fails.get() == Some(mode) {
                return Err(io::Error::other("refused"));
            }
            self.log.borrow_mut().push((true, mode));
            Ok(())
        }

        fn turn_off(&self, mode: TerminalMode) {
            self.log.borrow_mut().push((false, mode));
        }

        fn supports_enhanced_keys(&self) -> bool {
            self.enhanced
        }
    }

    /// A terminal that turns on every mode is handed back with all of them
    /// off, in the reverse order.
    #[test]
    fn the_terminal_is_handed_back_with_every_mode_off_in_reverse() {
        let terminal = Recorded::new(None, true);
        drop(TerminalGuard::enter_with(&terminal).unwrap());
        let on = [
            TerminalMode::Raw,
            TerminalMode::AlternateScreen,
            TerminalMode::MouseCapture,
            TerminalMode::BracketedPaste,
            TerminalMode::EnhancedKeys,
        ];
        let expected: Vec<(bool, TerminalMode)> = on
            .iter()
            .map(|mode| (true, *mode))
            .chain(on.iter().rev().map(|mode| (false, *mode)))
            .collect();
        assert_eq!(terminal.log(), expected);
    }

    /// A resume that fails partway leaves only what it turned on again to
    /// be turned off: no mode it did not get back to is turned off twice,
    /// so no unmatched pop of the keyboard flags reaches the terminal.
    #[test]
    fn a_resume_that_fails_partway_turns_off_only_what_it_turned_on() {
        let terminal = Recorded::new(None, true);
        let guard = TerminalGuard::enter_with(&terminal).unwrap();
        guard.suspend();
        let before = terminal.log().len();
        terminal.fails.set(Some(TerminalMode::MouseCapture));
        assert!(guard.resume().is_err());
        drop(guard);
        assert_eq!(
            terminal.log()[before..],
            [
                (true, TerminalMode::Raw),
                (true, TerminalMode::AlternateScreen),
                (false, TerminalMode::AlternateScreen),
                (false, TerminalMode::Raw),
            ]
        );
    }

    /// An enter that fails partway turns off what it had turned on, in the
    /// reverse order, and nothing it had not.
    #[test]
    fn an_enter_that_fails_partway_undoes_what_it_turned_on() {
        let terminal = Recorded::new(Some(TerminalMode::BracketedPaste), true);
        assert!(TerminalGuard::enter_with(&terminal).is_err());
        assert_eq!(
            terminal.log(),
            [
                (true, TerminalMode::Raw),
                (true, TerminalMode::AlternateScreen),
                (true, TerminalMode::MouseCapture),
                (false, TerminalMode::MouseCapture),
                (false, TerminalMode::AlternateScreen),
                (false, TerminalMode::Raw),
            ]
        );
    }

    /// A terminal without the kitty keyboard protocol is never asked for it,
    /// on the way in or out.
    #[test]
    fn enhanced_keys_are_left_alone_where_the_terminal_lacks_them() {
        let terminal = Recorded::new(None, false);
        drop(TerminalGuard::enter_with(&terminal).unwrap());
        assert!(
            !terminal
                .log()
                .iter()
                .any(|(_, mode)| *mode == TerminalMode::EnhancedKeys)
        );
    }

    /// A config file path inside a fresh temporary directory, holding `text`.
    fn config_file(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lineup-main-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        path
    }

    /// What first-run setup does to the file: it writes an API key.
    fn set_up_api_key(path: &Path) {
        config::edit_file(path, &[(&["auth", "api_key"], Some("lin_api_k".into()))]).unwrap();
    }

    fn light_theme(revision: u64) -> usecase::settings::Change {
        usecase::settings::Change {
            key: entity::Key::parse("ui.theme").unwrap(),
            value: Some(entity::Value::Text("light".into())),
            revision,
        }
    }

    /// The settings are read once setup has written the file, so the first
    /// change saved is judged against the file as it is, and is written. A
    /// reading taken before setup would be refused.
    #[test]
    fn the_settings_read_after_setup_take_the_first_change() {
        let path = config_file("setup", "[ui]\ntheme = \"ocean\"\n");
        let (_, before_setup) = read_config(&path).unwrap();
        set_up_api_key(&path);
        let (_, after_setup) = read_config(&path).unwrap();

        let stale = infra::settings::write(&path, &light_theme(before_setup.revision));
        assert_eq!(
            stale.unwrap_err().to_string(),
            "config.toml changed on disk: reopen Settings"
        );
        let saved = infra::settings::write(&path, &light_theme(after_setup.revision)).unwrap();
        assert_eq!(
            saved.values[&entity::Key::parse("ui.theme").unwrap()],
            entity::Value::Text("light".into())
        );
    }

    /// A runtime on the settings screen over the config file at `path`, its
    /// settings as read from it.
    fn on_settings(path: &Path) -> Runtime {
        let mut app = App::new(&Config::load_from(path).unwrap());
        app.settings = infra::settings::read(path).unwrap();
        app.outbox.requests.clear();
        app.nav.screen = app::Screen::Settings;
        let origin = entity::Origin {
            workspace: "/repo".into(),
            cwd: "/repo".into(),
            pid: 1,
            herdr_pane: None,
        };
        let client = LinearClient::with_header("unused".into());
        Runtime::new(app, client, path.to_path_buf(), origin, None)
    }

    /// Ask for `ending` to end the session, then run the main loop's steps
    /// until it says the session is over. Returns how many passes that took.
    async fn end_session(runtime: &mut Runtime, ending: impl FnOnce(&mut App)) -> usize {
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        ending(&mut runtime.app);
        for pass in 0..300 {
            runtime.send_queued(Instant::now());
            runtime.receive();
            if session_over(runtime, &mut terminal).unwrap() {
                return pass;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the session never ended");
    }

    /// Settings changes asked for while one is still being written are all
    /// written before the session moves to another workspace or quits:
    /// none is dropped.
    #[tokio::test]
    async fn queued_settings_changes_are_written_before_the_session_ends() {
        /// A way to end a session.
        type Ending = fn(&mut App);
        let endings: [(&str, Ending); 2] = [
            ("switch", |app| app.switch_to = Some("o2".into())),
            ("quit", App::quit),
        ];
        for (name, ending) in endings {
            let path = config_file(
                &format!("queued-{name}"),
                "[ui]\ntheme = \"ocean\"\nsidebar = true\n",
            );
            let mut runtime = on_settings(&path);
            // Appearance: theme, sidebar, sidebar width.
            runtime.app.view.settings_section = 1;
            runtime.app.view.settings_row = 1;
            runtime.app.change_setting_under_cursor();
            runtime.app.view.settings_row = 0;
            runtime.app.unset_setting_under_cursor();
            assert!(!runtime.app.settings_held.is_empty(), "{name}");

            end_session(&mut runtime, ending).await;
            assert!(runtime.app.settings_held.is_empty(), "{name}");
            assert!(!runtime.app.settings_busy, "{name}");
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                "[ui]\nsidebar = false\n",
                "{name}"
            );
        }
    }

    /// While the session waits for a settings change to be written, the
    /// status line says so.
    #[tokio::test]
    async fn a_session_waiting_on_settings_says_so() {
        let path = config_file("saying", "[ui]\ntheme = \"ocean\"\nsidebar = true\n");
        let mut runtime = on_settings(&path);
        runtime.app.view.settings_section = 1;
        runtime.app.view.settings_row = 1;
        runtime.app.change_setting_under_cursor();
        runtime.app.quit();
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        assert!(!session_over(&mut runtime, &mut terminal).unwrap());
        assert_eq!(
            runtime.app.view.status_message.as_deref(),
            Some("Saving settings\u{2026}")
        );
        end_session(&mut runtime, |_| {}).await;
    }

    /// With nothing being written, the session ends at once.
    #[tokio::test]
    async fn with_no_settings_change_under_way_the_session_ends_at_once() {
        let path = config_file("nothing-queued", "[ui]\ntheme = \"ocean\"\n");
        let mut runtime = on_settings(&path);
        let passes = end_session(&mut runtime, |app| app.switch_to = Some("o2".into())).await;
        assert_eq!(passes, 0);
    }
}
