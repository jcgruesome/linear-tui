//! The main loop's work, one step at a time, apart from the terminal: send
//! what the app queued, fold in Linear's answers, draw, record the view,
//! and carry out what an agent asks on the control channel.
//!
//! `main` drives a [`Runtime`] against the real terminal, or — headless —
//! against an in-memory one that only agents read.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::{Terminal, backend::Backend};
use tokio::sync::{mpsc, oneshot};

use crate::config::Config;
use crate::core::entity::{Hosted, Origin, Starter};
use crate::core::message::Message;
use crate::core::usecase::{Request, agent, favorite, issue, project};
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::HostWatch;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::pane::Pane;
use crate::infra::agents::CommandWatch;
use crate::infra::cmux::agents::CmuxWatch;
use crate::infra::disk::snapshot::{Recorder, timestamp_now};
use crate::infra::dispatch;
use crate::infra::herdr::AgentWatch;
use crate::infra::linear::client::LinearClient;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::terminal::OuterColours;
use crate::interface::control::{Asked, Reply};
use crate::interface::tui::app::App;
use crate::interface::tui::ui;

use self::control::text_of;
use self::watch::{StartCmux, cmux_watch, command_watch, default_start_cmux};

/// Spinner advance interval.
const TICK: Duration = Duration::from_millis(80);

/// How long an agent's command waits for Linear before it is answered with
/// the screen as it is, still loading.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Runtime {
    pub app: App,
    cache: ui::Cache,
    client: Arc<LinearClient>,
    /// Where config.toml is: settings are written there, and read back.
    config_path: Arc<PathBuf>,
    tx: mpsc::UnboundedSender<Message>,
    rx: mpsc::UnboundedReceiver<Message>,
    origin: Origin,
    recorder: Option<Recorder>,
    /// What the herdr plugin says its agents work on; only inside herdr.
    agents: Option<AgentWatch>,
    /// What the user's own command says the agents work on; outside herdr.
    listed: Option<CommandWatch>,
    /// The agents in cmux terminals, listed while the terminal is cmux, and
    /// the cmux they are listed from.
    cmux: Option<(crate::core::entity::Cmux, CmuxWatch)>,
    /// How a watch on cmux is started: [`CmuxWatch::start`], but in tests,
    /// where it is a stub's and the real cmux can never be reached.
    start_cmux: StartCmux,
    /// The hosts linear-tui started, listed in the background; only once
    /// `watch_hosts` is called.
    #[cfg(all(unix, feature = "agent-terminal"))]
    hosts: Option<HostWatch>,
    /// The hosts the watcher last listed. It speaks only when its answer
    /// changes, so a new session is given them from here.
    hosted: Vec<Hosted>,
    /// The engine of the agent's pane that is open, if any.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pane: Option<Pane>,
    /// Panes closed with a prompt not yet answered, kept until it is: the
    /// engine finishes a paste under way before it ends, and says so.
    #[cfg(all(unix, feature = "agent-terminal"))]
    closing: Vec<Pane>,
    /// Where the hosts are, for a pane to attach to; set by `watch_hosts`.
    #[cfg(all(unix, feature = "agent-terminal"))]
    state_dir: Option<PathBuf>,
    /// The terminal linear-tui runs in's default colours, for a pane to
    /// attach with, so the agent's colour queries are answered with them.
    /// None known until `set_outer_colours`: headless there are none.
    #[cfg(all(unix, feature = "agent-terminal"))]
    outer_colours: OuterColours,
    last_tick: Instant,
    /// Whether the next [`Runtime::draw`] has anything new to show.
    dirty: bool,
    /// Whether the agent's pane has something new to show. Apart from
    /// `dirty`, so that an agent that never stops printing does not hold up
    /// the answer to a control command.
    pane_dirty: bool,
    /// Commands from agents, when the control channel is open.
    control: Option<mpsc::UnboundedReceiver<Asked>>,
    /// Commands carried out and waiting for Linear before they are answered.
    waiting: Vec<(oneshot::Sender<Reply>, Instant)>,
    /// The frame last drawn, as text, for agents.
    frame: Vec<String>,
    size: (u16, u16),
    /// What would act outside linear-tui — a browser, herdr — is held
    /// rather than done, when nobody is at the desktop (headless).
    hold_external: bool,
    held: Vec<String>,
}

impl Runtime {
    pub fn new(
        app: App,
        client: LinearClient,
        config_path: PathBuf,
        origin: Origin,
        recorder: Option<Recorder>,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        // Only the herdr plugin writes the agents file.
        let agents = app.herdr.then(AgentWatch::new).flatten();
        let listed = command_watch(&app, &origin);
        let start_cmux = default_start_cmux();
        let cmux = cmux_watch(&app, &start_cmux);
        Self {
            app,
            cache: ui::Cache::default(),
            client: Arc::new(client),
            config_path: Arc::new(config_path),
            tx,
            rx,
            origin,
            recorder,
            agents,
            listed,
            cmux,
            start_cmux,
            #[cfg(all(unix, feature = "agent-terminal"))]
            hosts: None,
            hosted: Vec::new(),
            #[cfg(all(unix, feature = "agent-terminal"))]
            pane: None,
            #[cfg(all(unix, feature = "agent-terminal"))]
            closing: Vec::new(),
            #[cfg(all(unix, feature = "agent-terminal"))]
            state_dir: None,
            #[cfg(all(unix, feature = "agent-terminal"))]
            outer_colours: OuterColours::default(),
            last_tick: Instant::now(),
            dirty: true,
            pane_dirty: false,
            control: None,
            waiting: Vec::new(),
            frame: Vec::new(),
            size: (0, 0),
            hold_external: false,
            held: Vec::new(),
        }
    }

    /// Start a new session in place: another workspace's `client`, and a
    /// fresh `app`, since nothing loaded from one workspace means anything in
    /// the next. Answers still on their way from the last session have
    /// nowhere to land. The view recorder, the control channel, and the
    /// commands waiting on it carry over. The agents are listed by the new
    /// app's command, which config.toml, read again, may have changed. The
    /// hosted agents carry over: they belong to this machine, not to a
    /// workspace. The new app has no pane, so the one open is closed; its
    /// agent runs on.
    pub fn restart(&mut self, mut app: App, client: LinearClient) {
        let (tx, rx) = mpsc::unbounded_channel();
        // A prompt still on its way is answered in the new session: given
        // back, it lands on the clipboard there.
        #[cfg(all(unix, feature = "agent-terminal"))]
        if let Some(mut pane) = self.pane.take() {
            pane.close();
            self.closing.push(pane);
        }
        self.listed = command_watch(&app, &self.origin);
        self.cmux = cmux_watch(&app, &self.start_cmux);
        app.set_hosted(self.hosted.clone());
        self.app = app;
        self.client = Arc::new(client);
        self.tx = tx;
        self.rx = rx;
        self.cache = ui::Cache::default();
        self.dirty = true;
    }

    /// List the hosts under `state_dir` in the background from now on. Not
    /// done by [`Runtime::new`], so that tests never read the real state
    /// directory.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pub fn watch_hosts(&mut self, state_dir: PathBuf) {
        self.hosts = Some(HostWatch::start(state_dir.clone()));
        self.state_dir = Some(state_dir);
    }

    /// The terminal linear-tui runs in's default colours, as it answered.
    #[cfg(all(unix, feature = "agent-terminal"))]
    pub fn set_outer_colours(&mut self, colours: OuterColours) {
        self.outer_colours = colours;
    }

    /// Take commands from agents.
    pub fn accept_control(&mut self, commands: mpsc::UnboundedReceiver<Asked>) {
        self.control = Some(commands);
    }

    /// Hold what would act outside linear-tui instead of doing it.
    pub fn hold_external(&mut self) {
        self.hold_external = true;
    }

    /// Say, in the screen agents read, what was not done at the desktop.
    pub fn note_held(&mut self, what: String) {
        self.held.push(what);
    }

    /// Spawn everything the UI has queued since the last pass, including a
    /// palette query that has rested until `now`. Each request runs on the
    /// tokio runtime, so the UI never blocks on the network. Opening and
    /// closing the agent's pane are the runtime's own, and no answer comes
    /// for them.
    pub fn send_queued(&mut self, now: Instant) {
        if self.app.flush_palette_search(now) {
            self.dirty = true;
        }
        while let Some(req) = self.app.outbox.requests.pop_front() {
            if self.hold_external
                && let Some((what, done)) = external(&req)
            {
                self.app.outbox.inflight += 1;
                self.dirty = true;
                self.held.push(what);
                // Held, so nothing is under way: no `HandedOff` will answer.
                if matches!(req, Request::Agent(agent::Request::Launch(_))) {
                    self.app.handing_off = None;
                }
                let _ = self.tx.send(Message::Mutated(done));
                continue;
            }
            if let Request::Agent(
                pane @ (agent::Request::OpenPane { .. } | agent::Request::ClosePane),
            ) = req
            {
                self.carry_out_pane(pane);
                continue;
            }
            self.app.outbox.inflight += 1;
            self.dirty = true;
            let client = Arc::clone(&self.client);
            let config_path = Arc::clone(&self.config_path);
            let tx = self.tx.clone();
            let per_page = self.app.items_per_page;
            if matches!(req, Request::Settings(_)) {
                // The app waits on every settings answer before a session
                // may end, so one must come even if the task dies.
                tokio::spawn(async move {
                    let work = tokio::spawn(async move {
                        dispatch::execute_request(&client, req, per_page, &config_path).await
                    });
                    let _ = tx.send(settings_answer(work.await));
                });
                continue;
            }
            tokio::spawn(async move {
                let msg = dispatch::execute_request(&client, req, per_page, &config_path).await;
                let _ = tx.send(msg);
            });
        }
    }

    /// Whether the next [`Runtime::draw`] will draw a frame.
    pub fn will_draw(&self) -> bool {
        self.dirty || self.pane_dirty
    }

    /// Draw a frame if anything changed since the last one, the agent's pane
    /// included. A frame after which the pane is fitted anew (a resize asked
    /// for, or the keys moved to a pane that came to cover the board) is
    /// stale, and the next is drawn too.
    pub fn draw<B>(&mut self, terminal: &mut Terminal<B>) -> Result<()>
    where
        B: Backend,
        B::Error: Send + Sync + 'static,
    {
        if !self.will_draw() {
            return Ok(());
        }
        let completed = terminal.draw(|f| ui::draw(f, &mut self.app, &mut self.cache))?;
        // Every reply carries this frame, so the agent's pane is hidden in
        // it, whatever the command was.
        if self.control.is_some() {
            self.frame = text_of(completed.buffer, self.app.pane_redaction().as_ref());
            self.size = (completed.area.width, completed.area.height);
        }
        self.dirty = false;
        self.pane_dirty = false;
        if self.app.fit_pane() {
            self.dirty = true;
        }
        Ok(())
    }

    /// Handle every answer that has arrived, without waiting for more.
    /// Returns whether there was one.
    pub fn receive(&mut self) -> bool {
        let mut moved = false;
        while let Ok(msg) = self.rx.try_recv() {
            self.app.outbox.inflight = self.app.outbox.inflight.saturating_sub(1);
            let saved = matches!(msg, Message::SettingsChanged(_));
            let read = saved || matches!(msg, Message::SettingsRead(_));
            self.app.handle_message(msg);
            if read {
                self.apply_read_config(saved);
            }
            moved = true;
        }
        moved
    }

    /// A setting was saved, or the settings read again: read config.toml
    /// back and apply what changed in it, so the change shows at once. A new
    /// agents command is run in place of the old. `saved` says which it was,
    /// for the words of a file that cannot be read.
    fn apply_read_config(&mut self, saved: bool) {
        let config = match Config::load_from(&self.config_path) {
            Ok(config) => config,
            Err(e) if saved => {
                return self.app.set_error(format!(
                    "Saved, but config.toml could not be read back: {e:#}"
                ));
            }
            Err(e) => {
                return self
                    .app
                    .set_error(format!("config.toml could not be read: {e:#}"));
            }
        };
        let watched = (
            self.app.agents_command.clone(),
            self.app.harness_command().map(String::from),
        );
        self.app.apply_config(&config);
        if (watched.0.as_deref(), watched.1.as_deref())
            != (
                self.app.agents_command.as_deref(),
                self.app.harness_command(),
            )
        {
            self.listed = command_watch(&self.app, &self.origin);
        }
        let place = self.app.cmux_place();
        if place.as_ref() != self.cmux.as_ref().map(|(cmux, _)| cmux) {
            self.cmux = cmux_watch(&self.app, &self.start_cmux);
            if self.cmux.is_none() {
                self.app.set_cmux_agents(Vec::new());
            }
        }
    }

    /// End a pass: record the view once it has rested, follow herdr's
    /// agents, serve the agent's pane, and advance the spinner. `moved` says
    /// whether input or an answer was handled in this pass.
    pub fn settle(&mut self, moved: bool, now: Instant) {
        // This is the only place a snapshot is written — never from rendering.
        if let Some(recorder) = &mut self.recorder {
            if moved {
                recorder.touch(now);
            }
            if recorder.is_due(now)
                && let Some(snapshot) = self.app.snapshot(&self.origin, timestamp_now())
            {
                recorder.record(snapshot);
            }
        }
        self.dirty |= moved;

        if let Some(watch) = &mut self.agents
            && let Some(list) = watch.poll(now)
        {
            self.app.set_agents(list);
            self.dirty = true;
        }
        // Taken once, before the watchers, so that each is asked.
        let agents_changed = std::mem::take(&mut self.app.outbox.agents_changed);
        if let Some(watch) = &mut self.listed {
            if agents_changed {
                watch.ask();
            }
            if let Some(list) = watch.poll() {
                self.app.set_agents(list);
                self.dirty = true;
            }
        }
        if let Some((_, watch)) = &mut self.cmux {
            if agents_changed {
                watch.ask();
            }
            if let Some(answer) = watch.poll() {
                self.app.set_cmux_agents(answer.agents);
                // A line in the status bar, once each way: not a popup that
                // comes back every ten seconds.
                if let Some(Ok(note) | Err(note)) = answer.note {
                    self.app.set_status(note);
                }
                self.dirty = true;
            }
        }
        #[cfg(all(unix, feature = "agent-terminal"))]
        if let Some(watch) = &mut self.hosts {
            if agents_changed {
                watch.ask();
            }
            match watch.poll() {
                Some(Ok(list)) => {
                    self.hosted.clone_from(&list);
                    self.app.set_hosted(list);
                    self.dirty = true;
                }
                // The rows stay as they were: what could not be read is not
                // known to have gone.
                Some(Err(reason)) => {
                    self.app
                        .set_status(format!("Hosted agents could not be read: {reason}"));
                    self.dirty = true;
                }
                None => {}
            }
        }
        self.serve_pane(now);

        if self.app.loading() && self.last_tick.elapsed() >= TICK {
            self.app.tick_spinner();
            self.last_tick = Instant::now();
            self.dirty = true;
        }
    }

    /// Draw the next frame even if nothing seems to have changed.
    pub fn touch(&mut self) {
        self.dirty = true;
    }

    /// The instance is quitting: write the view one last time.
    pub fn close(&mut self) {
        if let Some(recorder) = &mut self.recorder
            && let Some(snapshot) = self.app.snapshot(&self.origin, timestamp_now())
        {
            recorder.close(snapshot);
        }
    }
}

/// For a request that acts outside linear-tui rather than on Linear: what
/// it would do, and the status line it ends with. A headless instance is
/// worked only through the control channel, which is refused herdr's
/// focus, the `show` command and the notes for herdr (`agent::jump`,
/// `notes::send`), so none of those is held here.
fn external(request: &Request) -> Option<(String, &'static str)> {
    let browser = |url: &str| {
        (
            format!("would open {url} in a browser"),
            "Opened in browser",
        )
    };
    match request {
        Request::Issue(issue::Request::OpenInBrowser(url))
        | Request::Project(project::Request::OpenInBrowser(url))
        | Request::Favorite(favorite::Request::OpenInBrowser(url)) => Some(browser(url)),
        Request::Agent(agent::Request::Launch(launch)) => Some((
            match &launch.starter {
                Starter::Command(command) => {
                    format!("would hand {} off with `{command}`", launch.identifier)
                }
                Starter::Embedded(_) => format!(
                    "would start the agent on {} in linear-tui's own terminal",
                    launch.identifier
                ),
                Starter::Cmux(_) => {
                    format!("would open a cmux workspace for {}", launch.identifier)
                }
            },
            "Hand-off held: nobody is at the desktop",
        )),
        Request::Agent(agent::Request::Dock(dock)) => Some((
            format!(
                "would dock the agent on {} beside linear-tui",
                dock.identifier
            ),
            "Agent not moved: nobody is at the desktop",
        )),
        Request::Agent(agent::Request::OpenPane { identifier }) => Some((
            format!("would open the agent on {identifier} in a pane"),
            "Pane not opened: nobody is at the desktop",
        )),
        _ => None,
    }
}

/// The answer to a settings request from its task: what it answered, or,
/// when the task panicked or was cancelled before answering, the settings
/// refused with why.
fn settings_answer(outcome: Result<Message, tokio::task::JoinError>) -> Message {
    match outcome {
        Ok(message) => message,
        Err(e) if e.is_panic() => Message::SettingsRefused(
            "The settings could not be read or written: the work failed midway".to_string(),
        ),
        Err(_) => Message::SettingsRefused(
            "The settings could not be read or written: the work was cancelled".to_string(),
        ),
    }
}

mod control;
mod pane;
#[cfg(test)]
mod tests;
mod watch;
