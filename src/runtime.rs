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
use crossterm::event::Event;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::{Terminal, backend::Backend};
use tokio::sync::{mpsc, oneshot};
use unicode_width::UnicodeWidthStr;

use crate::config::Config;
use crate::core::entity::{Hosted, Origin, PaneCommand, Starter};
use crate::core::message::Message;
use crate::core::usecase::{Refusal, Request, agent, favorite, issue, notes, project};
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::HostWatch;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::pane::Pane;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::protocol::Rgb;
use crate::infra::agents::CommandWatch;
use crate::infra::cmux::agents::CmuxWatch;
use crate::infra::disk::snapshot::{Recorder, timestamp_now};
use crate::infra::dispatch;
use crate::infra::herdr::AgentWatch;
use crate::infra::linear::client::LinearClient;
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::terminal::OuterColours;
use crate::interface::control::{Asked, Command, Reply};
use crate::interface::control::{notation, screen};
use crate::interface::tui::app::{App, Hands, Redaction, Side};
use crate::interface::tui::{event, palette, ui};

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

    /// Carry out the commands agents have sent. Returns whether any came.
    pub fn serve_control(&mut self) -> bool {
        let mut asked = Vec::new();
        if let Some(control) = &mut self.control {
            while let Ok(one) = control.try_recv() {
                asked.push(one);
            }
        }
        let moved = !asked.is_empty();
        for (command, answer) in asked {
            match self.carry_out(command) {
                Ok(()) => self.waiting.push((answer, Instant::now())),
                Err(reply) => {
                    let _ = answer.send(reply);
                }
            }
        }
        if moved {
            self.dirty = true;
        }
        moved
    }

    /// Do what a command asks. An error is answered at once; anything else
    /// is answered with the screen once Linear has caught up.
    ///
    /// For the length of the command the control channel has the hands, so
    /// the app refuses what only a person at the keyboard may do: reach an
    /// agent's terminal. The keyboard has them back on every way out.
    fn carry_out(&mut self, command: Command) -> Result<(), Reply> {
        self.app.hands = Hands::Control;
        self.app.control_refused = false;
        let done = self.carry_out_as_control(command);
        self.app.hands = Hands::Keyboard;
        self.app.control_refused = false;
        done
    }

    /// [`Runtime::carry_out`], with the control channel's hands on the app.
    /// A refusal stops a batch where it came, the rest of it unpressed.
    ///
    /// While a pane has the keys a command that acts is refused before it
    /// does anything (`agent::drive`). One that goes ahead marks the control
    /// channel as having acted last, so a pane it leaves over the board waits
    /// for the person rather than take the keys after the next frame.
    ///
    /// A chord never spans the person and the control channel: the command
    /// runs with none pending, and the person's is put back however it ends.
    fn carry_out_as_control(&mut self, command: Command) -> Result<(), Reply> {
        let acts = command != Command::Screen;
        let turn = agent::drive(
            acts,
            pane_has_the_keys(&self.app),
            self.app.view.pending_chord,
        )
        .map_err(|refusal| Reply::error(refusal.to_string()))?;
        if acts {
            self.app.control_acted_last = true;
        }
        self.app.view.pending_chord = turn.start;
        let done = self.act_as_control(command);
        self.app.view.pending_chord = turn.after;
        done
    }

    /// The command itself, once [`Runtime::carry_out_as_control`] let it
    /// through.
    fn act_as_control(&mut self, command: Command) -> Result<(), Reply> {
        match command {
            Command::Screen => {}
            Command::Press { keys } => {
                let keys = notation::parse(&keys).map_err(|e| Reply::error(e.to_string()))?;
                for key in keys {
                    self.guarded(|app| event::handle(app, Event::Key(key)))?;
                }
            }
            Command::Type { text } => {
                for c in text.chars() {
                    self.guarded(|app| event::handle(app, Event::Key(notation::char_key(c))))?;
                }
            }
            Command::Run { title } => {
                // A title that names no single command here is turned down
                // before anything is done, the launch restore left going.
                palette::find_command(&self.app, &title).map_err(Reply::error)?;
                self.guarded(|app| {
                    app.cancel_restore();
                    palette::run_command(app, &title)
                })?
                .map_err(Reply::error)?;
            }
            Command::Open { issue } => {
                let key = crate::interface::cli::issue_key(&issue)
                    .map_err(|e| Reply::error(e.to_string()))?;
                // Opening an issue reaches no pane, so the app never refuses
                // it: the launch restore ends first, as for a person's key.
                self.app.cancel_restore();
                self.guarded(|app| app.open_issue_by_identifier(&key))?;
            }
            Command::Quit => {
                self.app.quit();
                return Err(Reply::done());
            }
        }
        Ok(())
    }

    /// One action of the control channel (a key, a character, a palette
    /// command, an opened issue), refused when the app refused it.
    ///
    /// The app's refusals are the first line: an action that would show or
    /// reach an agent's terminal asks `refuse_control` before it does
    /// anything, and a new one must too. This is the second, and fails
    /// closed: should an action that forgot to ask put a key in front of the
    /// agent, ask to open or close a pane, ask herdr to focus an agent's
    /// pane, run the `show` command, dock a cmux agent, hand the notes to
    /// herdr, or give the pane the keys, exactly that is undone here and the
    /// command is refused.
    ///
    /// A refused action leaves what the person sees as it was: a key press
    /// ends the status line and cancels a pending restore before the key is
    /// looked at, so both are noted first and put back on a refusal. A
    /// restore still on its way to its destination would move the screen to
    /// the team's issues as it ends, which cannot be put back, so the action
    /// runs with it set aside, and it ends only once the action is carried
    /// out: to the team's issues, unless the action went somewhere itself.
    fn guarded<R>(&mut self, action: impl FnOnce(&mut App) -> R) -> Result<R, Reply> {
        let before = Reach::of(&self.app);
        let status = self.app.view.status_message.clone();
        let restore = self.app.pending_restore();
        let gives_way = self.app.restore_gives_way();
        if gives_way {
            self.app.put_back_restore(None);
        }
        let at = (self.app.nav.dest, self.app.nav.screen);
        let done = action(&mut self.app);
        let slipped = before.undo(&mut self.app);
        let refused = std::mem::take(&mut self.app.control_refused);
        if refused || slipped {
            self.app.view.status_message = status;
            self.app.put_back_restore(restore);
            return Err(Reply::error(Refusal::KeyboardOnly.to_string()));
        }
        if gives_way && (self.app.nav.dest, self.app.nav.screen) == at {
            self.app.put_back_restore(restore);
            self.app.cancel_restore();
        }
        Ok(done)
    }

    /// Whether everything asked of Linear has been answered and drawn.
    fn settled(&self) -> bool {
        self.app.outbox.requests.is_empty()
            && self.app.outbox.inflight == 0
            && self.app.view.palette.search_due.is_none()
            && !self.dirty
    }

    /// Answer the commands waiting on Linear, once it has answered — or once
    /// they have waited long enough, with the screen still loading.
    pub fn answer_waiting(&mut self, now: Instant) {
        if self.waiting.is_empty() {
            return;
        }
        let settled = self.settled();
        let (ready, still): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|(_, since)| settled || now.duration_since(*since) >= SETTLE_TIMEOUT);
        self.waiting = still;
        if ready.is_empty() {
            return;
        }
        // The agent may read `linear-tui context` next: record the view it
        // is about to be told of, rather than after the usual rest.
        if let Some(recorder) = &mut self.recorder
            && let Some(snapshot) = self.app.snapshot(&self.origin, timestamp_now())
        {
            recorder.record(snapshot);
        }
        let report = screen::report(&self.app, self.frame.clone(), self.size, self.held.clone());
        for (answer, _) in ready {
            let _ = answer.send(Reply::screen(&report));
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

/// The agent's pane: each method here as a build with the embedded terminal
/// has it, then as a build without it does.
impl Runtime {
    /// Open or close the agent's pane, as the app asked.
    #[cfg(all(unix, feature = "agent-terminal"))]
    fn carry_out_pane(&mut self, request: agent::Request) {
        match request {
            agent::Request::OpenPane { identifier } => self.open_pane(identifier),
            agent::Request::ClosePane => {
                self.close_pane();
                self.dirty = true;
            }
            other => unreachable!("{other:?} is not the pane's to carry out"),
        }
    }

    /// No pane is ever asked for: `App::panes` is false, and no watcher
    /// lists a hosted agent to ask for.
    #[cfg(not(all(unix, feature = "agent-terminal")))]
    fn carry_out_pane(&mut self, _request: agent::Request) {
        unreachable!("`jump` refuses a pane in a build without the embedded terminal")
    }

    /// Begin attaching to the agent on `identifier` at the size its pane
    /// will be drawn at, in place of any pane open. Returns at once: whether
    /// the attach succeeded is told later, by the pane's events.
    #[cfg(all(unix, feature = "agent-terminal"))]
    fn open_pane(&mut self, identifier: String) {
        let Some((cols, rows)) = self.app.pane_attach_size() else {
            self.app
                .pane_refused("The terminal is too small to show an agent".into());
            self.dirty = true;
            return;
        };
        self.close_pane();
        let state_dir = self
            .state_dir
            .as_deref()
            .expect("a pane is asked for only for a listed host, and hosts are listed only once `watch_hosts` has set the state directory");
        let rgb = |colour: Option<(u8, u8, u8)>| colour.map(|(r, g, b)| Rgb(r, g, b));
        let OuterColours { fg, bg } = self.outer_colours;
        self.pane = Some(Pane::open(
            state_dir,
            &identifier,
            cols,
            rows,
            rgb(fg),
            rgb(bg),
        ));
        self.app.pane_opening(identifier, (cols, rows));
        if let Some(watch) = &self.hosts {
            watch.ask();
        }
        self.pane_dirty = true;
    }

    /// Close the pane open, if any, and tell the app. Its engine finishes
    /// a paste under way; the answers to its prompts come later
    /// (`serve_closing`), so none is left unanswered and none is wrong.
    #[cfg(all(unix, feature = "agent-terminal"))]
    fn close_pane(&mut self) {
        if let Some(mut pane) = self.pane.take() {
            pane.close();
            self.closing.push(pane);
        }
        self.app.pane_closed();
    }

    /// Give the app the answers closed panes told, and let go of each once
    /// its every prompt is answered.
    #[cfg(all(unix, feature = "agent-terminal"))]
    fn serve_closing(&mut self, now: Instant) {
        let mut answered_any = false;
        let app = &mut self.app;
        self.closing.retain_mut(|pane| {
            let (answers, done) = pane.closing_answers();
            for answer in answers {
                answered_any = true;
                app.pane_event(answer, now);
            }
            !done
        });
        if answered_any {
            self.dirty = true;
        }
    }

    /// Send the pane the keys and resizes the app queued for it, then give
    /// the app what the pane told. A lost pane's engine is dropped; the app
    /// keeps its last screen until `g w` closes it. With no pane open, what
    /// was queued for one is dropped, but for a prompt, which is given back.
    #[cfg(all(unix, feature = "agent-terminal"))]
    fn serve_pane(&mut self, now: Instant) {
        self.serve_closing(now);
        let commands = std::mem::take(&mut self.app.outbox.pane);
        let Some(pane) = &mut self.pane else {
            for command in commands {
                if let PaneCommand::Prompt(text) = command {
                    self.app
                        .pane_event(crate::core::entity::PaneEvent::PromptNotPasted(text), now);
                }
            }
            return;
        };
        for command in commands {
            pane.send(command);
        }
        let events = pane.poll();
        if events.is_empty() {
            return;
        }
        let lost = events
            .iter()
            .any(|event| matches!(event, crate::core::entity::PaneEvent::Lost(_)));
        for event in events {
            self.app.pane_event(event, now);
        }
        if lost {
            self.pane = None;
        }
        self.pane_dirty = true;
    }

    /// No pane is ever open, so nothing is queued for one.
    #[cfg(not(all(unix, feature = "agent-terminal")))]
    fn serve_pane(&mut self, _now: Instant) {
        self.app.outbox.pane.clear();
    }
}

/// How far the app reaches into an agent's pane, or shows an agent's
/// terminal elsewhere, noted before an action of the control channel so
/// that whatever the action changed can be undone. A snapshot, not a count,
/// so an action that took one thing out and put another in is caught too.
struct Reach {
    /// What was queued for the pane's engine.
    sent: Vec<PaneCommand>,
    /// The requests that reach an agent queued (`OpenPane`, `ClosePane`,
    /// herdr's `Focus`, the `show` command, a cmux `Dock`, the notes for
    /// herdr), each with where it stood in the queue.
    asked: Vec<(usize, Request)>,
    /// Whether the pane had the keys.
    keys: bool,
}

impl Reach {
    fn of(app: &App) -> Self {
        Self {
            sent: app.outbox.pane.clone(),
            asked: app
                .outbox
                .requests
                .iter()
                .enumerate()
                .filter(|(_, request)| reaches_an_agent(request))
                .map(|(at, request)| (at, request.clone()))
                .collect(),
            keys: pane_has_the_keys(app),
        }
    }

    /// Undo what changed in `app` since `self` was noted: what is queued
    /// for the pane and the requests that reach an agent are put back as
    /// they were, each where it stood, and the keys given to the pane are
    /// taken back. Other requests stay as the action left them.
    /// Whether there was anything to undo.
    fn undo(&self, app: &mut App) -> bool {
        let mut slipped = false;
        if app.outbox.pane != self.sent {
            app.outbox.pane.clone_from(&self.sent);
            slipped = true;
        }
        let asked_now = app.outbox.requests.iter().filter(|r| reaches_an_agent(r));
        if !asked_now.eq(self.asked.iter().map(|(_, request)| request)) {
            app.outbox
                .requests
                .retain(|request| !reaches_an_agent(request));
            for (at, request) in &self.asked {
                let at = (*at).min(app.outbox.requests.len());
                app.outbox.requests.insert(at, request.clone());
            }
            slipped = true;
        }
        if !self.keys && pane_has_the_keys(app) {
            if let Some(pane) = app.pane.as_mut() {
                pane.keys = Side::Board;
            }
            slipped = true;
        }
        slipped
    }
}

/// Whether `request` would show an agent's terminal, send one back, or hand
/// an agent text: open or close a pane, ask herdr to focus an agent's pane,
/// run the `show` command, dock a cmux agent beside linear-tui or send it
/// back, or hand the notes to herdr's agent.
fn reaches_an_agent(request: &Request) -> bool {
    matches!(
        request,
        Request::Agent(
            agent::Request::OpenPane { .. }
                | agent::Request::ClosePane
                | agent::Request::Focus { .. }
                | agent::Request::Show(_)
                | agent::Request::Dock(_)
        ) | Request::Notes(notes::Request::Deliver(_))
    )
}

fn pane_has_the_keys(app: &App) -> bool {
    app.pane
        .as_ref()
        .is_some_and(|pane| pane.keys == Side::Pane)
}

/// The watch on the user's own `agents` command, which lists the agents
/// outside herdr; none inside herdr, or with no command set.
fn command_watch(app: &App, origin: &Origin) -> Option<CommandWatch> {
    (!app.herdr)
        .then(|| app.agents_command.clone())
        .flatten()
        .map(|command| {
            let commands = crate::core::entity::commands(app.harness_command());
            CommandWatch::start(command, origin.workspace.clone(), commands)
        })
}

/// How the runtime starts a watch on cmux.
type StartCmux = Box<dyn Fn(crate::core::entity::Cmux) -> CmuxWatch>;

/// The watch on the agents in cmux, while the terminal of the directory
/// linear-tui runs in is cmux; none otherwise.
fn cmux_watch(app: &App, start: &StartCmux) -> Option<(crate::core::entity::Cmux, CmuxWatch)> {
    app.cmux_place().map(|cmux| (cmux.clone(), start(cmux)))
}

/// The real watch.
#[cfg(not(test))]
fn default_start_cmux() -> StartCmux {
    Box::new(CmuxWatch::start)
}

/// Tests never run the real cmux: a runtime of theirs that would watch it
/// stops the test. Each that wants a watch gives it a stub's
/// (`Runtime::start_cmux`).
#[cfg(test)]
fn default_start_cmux() -> StartCmux {
    Box::new(|cmux| {
        panic!(
            "a test would watch the real cmux ({}): give the runtime a stub watch",
            cmux.program
        )
    })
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

/// A frame as text, one line per row, trailing blanks trimmed. A wide
/// character is one `char`, though it fills two cells. What `hidden` covers
/// reads as it says: only a person at the keyboard reads an agent's pane.
fn text_of(buffer: &Buffer, hidden: Option<&Redaction>) -> Vec<String> {
    let redacted;
    let buffer = match hidden {
        Some(hidden) => {
            redacted = redact(buffer, hidden);
            &redacted
        }
        None => buffer,
    };
    let area = buffer.area;
    (area.y..area.y + area.height)
        .map(|y| {
            let mut line = String::new();
            let mut x = area.x;
            while x < area.x + area.width {
                let symbol = buffer[(x, y)].symbol();
                line.push_str(symbol);
                x += symbol.width().max(1) as u16;
            }
            line.trim_end().to_string()
        })
        .collect()
}

/// `buffer` with every cell of `hidden.area` blank, its first row carrying
/// `hidden.line` cut to the area's width, but for the cells an overlay drew
/// (`hidden.shown`), which are left as drawn.
fn redact(buffer: &Buffer, hidden: &Redaction) -> Buffer {
    let area = hidden.area.intersection(buffer.area);
    let shown = |x: u16, y: u16| {
        hidden
            .shown
            .iter()
            .any(|overlay| overlay.contains(Position::new(x, y)))
    };
    let mut line = Buffer::empty(Rect { height: 1, ..area });
    line.set_stringn(
        area.x,
        area.y,
        &hidden.line,
        usize::from(area.width),
        Style::default(),
    );
    let mut out = buffer.clone();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if shown(x, y) {
                continue;
            }
            out[(x, y)] = if y == area.y {
                line[(x, y)].clone()
            } else {
                Cell::default()
            };
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::usecase::settings;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    fn open_pane(identifier: &str) -> Request {
        Request::Agent(agent::Request::OpenPane {
            identifier: identifier.into(),
        })
    }

    fn key(c: char) -> crate::core::entity::PaneCommand {
        crate::core::entity::PaneCommand::Key(crate::core::entity::PaneKey {
            code: crate::core::entity::PaneKeyCode::Char(c),
            ctrl: false,
            alt: false,
            shift: false,
            text: Some(c.to_string()),
        })
    }

    /// An action that took a pane request out and put another in, as many
    /// as there were, is caught and undone: the requests are put back as
    /// they were, and a board request it added stays.
    #[test]
    fn undo_catches_a_pane_request_swapped_for_another() {
        let mut app = App::new(&Config::default());
        let board = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
        app.outbox.requests = [open_pane("ENG-1")].into();
        let before = Reach::of(&app);
        app.outbox.requests = [open_pane("ENG-2"), board.clone()].into();
        assert!(before.undo(&mut app));
        assert_eq!(app.outbox.requests, [open_pane("ENG-1"), board]);
    }

    /// An action that took a key queued for the pane out and put another
    /// in is caught and undone: the queue is put back as it was.
    #[test]
    fn undo_catches_a_key_for_the_pane_swapped_for_another() {
        let mut app = App::new(&Config::default());
        app.outbox.pane = vec![key('a')];
        let before = Reach::of(&app);
        app.outbox.pane = vec![key('b')];
        assert!(before.undo(&mut app));
        assert_eq!(app.outbox.pane, [key('a')]);
    }

    /// An action that asked herdr to focus an agent's pane, queued the
    /// `show` command, docked a cmux agent, or handed the notes to herdr, is
    /// caught and undone,
    /// though it forgot to ask `refuse_control`; a board request it added
    /// stays.
    #[test]
    fn undo_catches_a_herdr_focus_a_show_command_or_notes_for_herdr() {
        let board = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
        let focus = Request::Agent(agent::Request::Focus {
            pane: "w1:p1".into(),
        });
        let show = Request::Agent(agent::Request::Show(crate::core::entity::Show {
            command: "dock".into(),
            identifier: "ENG-42".into(),
            pane: "w1:p1".into(),
        }));
        let deliver = Request::Notes(notes::Request::Deliver(
            crate::core::entity::Handoff::Focus {
                pane: "w1:p1".into(),
            },
        ));
        let dock = Request::Agent(agent::Request::Dock(crate::core::entity::Dock {
            cmux: crate::core::entity::Cmux {
                program: "cmux".into(),
                names: vec!["claude".into()],
            },
            identifier: "ENG-42".into(),
            surface: "surface:7".into(),
            window: None,
            docked: None,
        }));
        for shown in [focus, show, deliver, dock] {
            let mut app = App::new(&Config::default());
            let before = Reach::of(&app);
            app.outbox.requests = [shown.clone(), board.clone()].into();
            assert!(before.undo(&mut app), "{shown:?}");
            assert_eq!(
                app.outbox.requests,
                std::slice::from_ref(&board),
                "{shown:?}"
            );
        }
    }

    /// An action that reached nothing of the pane has nothing undone.
    #[test]
    fn undo_leaves_an_action_that_reached_nothing_of_the_pane() {
        let mut app = App::new(&Config::default());
        let board = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
        app.outbox.requests = [open_pane("ENG-1")].into();
        app.outbox.pane = vec![key('a')];
        let before = Reach::of(&app);
        app.outbox.requests.push_back(board.clone());
        assert!(!before.undo(&mut app));
        assert_eq!(app.outbox.requests, [open_pane("ENG-1"), board]);
        assert_eq!(app.outbox.pane, [key('a')]);
    }

    #[test]
    fn a_frame_reads_as_text_with_wide_characters_whole() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 10, 2));
        buffer.set_string(0, 0, "天気 ok", ratatui::style::Style::default());
        buffer.set_string(0, 1, "row two", ratatui::style::Style::default());
        assert_eq!(text_of(&buffer, None), ["天気 ok", "row two"]);
    }

    #[test]
    fn a_browser_or_herdr_hand_off_is_external() {
        let open = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
        assert_eq!(
            external(&open),
            Some((
                "would open https://x in a browser".into(),
                "Opened in browser"
            ))
        );
        let launch = Request::Agent(agent::Request::Launch(crate::core::entity::Launch {
            starter: crate::core::entity::Starter::Command("run".into()),
            issue_id: "i1".into(),
            identifier: "ENG-42".into(),
            title: "t".into(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
            agent: None,
        }));
        assert_eq!(
            external(&launch),
            Some((
                "would hand ENG-42 off with `run`".into(),
                "Hand-off held: nobody is at the desktop"
            ))
        );
        let status = Request::Issue(issue::Request::Detail {
            issue_id: "i".into(),
        });
        assert_eq!(external(&status), None);
    }

    #[tokio::test]
    async fn a_held_hand_off_is_no_longer_under_way() {
        let mut app = App::new(&crate::config::Config::default());
        app.outbox.requests.clear();
        app.handing_off = Some(("i1".into(), Hands::Keyboard));
        app.request(Request::Agent(agent::Request::Launch(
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
            },
        )));
        let origin = Origin {
            workspace: "/repo".into(),
            cwd: "/repo".into(),
            pid: 1,
            herdr_pane: None,
        };
        let client = LinearClient::with_header("unused".into());
        let mut runtime =
            Runtime::new(app, client, "/nonexistent/config.toml".into(), origin, None);
        runtime.hold_external();
        runtime.send_queued(Instant::now());
        assert!(runtime.app.handing_off.is_none());
        assert_eq!(runtime.held, ["would hand ENG-42 off with `run`"]);
    }

    /// A headless instance holds a hand-off in linear-tui's own terminal as
    /// it holds a command's: nothing starts, the hand-off is no longer under
    /// way, and the answer says nobody is at the desktop.
    #[tokio::test]
    async fn a_headless_instance_holds_an_embedded_hand_off() {
        let mut app = App::new(&crate::config::Config::default());
        app.outbox.requests.clear();
        app.handing_off = Some(("i1".into(), Hands::Keyboard));
        app.request(Request::Agent(agent::Request::Launch(
            crate::core::entity::Launch {
                starter: Starter::Embedded(Box::new(crate::core::entity::Embedded {
                    repository: "/r/acme-app".into(),
                    worktree: crate::core::entity::WorktreePlan::None,
                    setup: None,
                    organization: None,
                })),
                issue_id: "i1".into(),
                identifier: "ENG-42".into(),
                title: "t".into(),
                url: String::new(),
                branch: String::new(),
                prompt: String::new(),
                notes: 0,
                agent: None,
            },
        )));
        let mut runtime = runtime_on(app);
        runtime.hold_external();
        runtime.send_queued(Instant::now());
        assert!(runtime.app.handing_off.is_none());
        assert_eq!(
            runtime.held,
            ["would start the agent on ENG-42 in linear-tui's own terminal"]
        );
        assert!(runtime.receive());
        assert_eq!(
            runtime.app.view.status_message.as_deref(),
            Some("Hand-off held: nobody is at the desktop")
        );
    }

    /// A headless instance holds a cmux hand-off as it holds an embedded
    /// one: no workspace opens, and the answer says nobody is at the
    /// desktop.
    #[tokio::test]
    async fn a_headless_instance_holds_a_cmux_hand_off() {
        let mut app = App::new(&crate::config::Config::default());
        app.outbox.requests.clear();
        app.handing_off = Some(("i1".into(), Hands::Keyboard));
        app.request(Request::Agent(agent::Request::Launch(
            crate::core::entity::Launch {
                starter: Starter::Cmux(Box::new(crate::core::entity::CmuxLaunch {
                    cmux: crate::core::entity::Cmux {
                        program: "cmux".into(),
                        names: vec!["claude".into()],
                    },
                    checkout: crate::core::entity::Embedded {
                        repository: "/r/acme-app".into(),
                        worktree: crate::core::entity::WorktreePlan::None,
                        setup: None,
                        organization: None,
                    },
                    opened: None,
                })),
                issue_id: "i1".into(),
                identifier: "ENG-42".into(),
                title: "t".into(),
                url: String::new(),
                branch: String::new(),
                prompt: String::new(),
                notes: 0,
                agent: None,
            },
        )));
        let mut runtime = runtime_on(app);
        runtime.hold_external();
        runtime.send_queued(Instant::now());
        assert!(runtime.app.handing_off.is_none());
        assert_eq!(runtime.held, ["would open a cmux workspace for ENG-42"]);
        assert!(runtime.receive());
        assert_eq!(
            runtime.app.view.status_message.as_deref(),
            Some("Hand-off held: nobody is at the desktop")
        );
    }

    /// Once a setting is saved, the main loop reads config.toml back and
    /// the app takes it on: the change shows without a restart.
    #[tokio::test]
    async fn a_saved_setting_is_read_back_and_applied() {
        let dir = std::env::temp_dir().join(format!("linear-tui-runtime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[ui]\ntheme = \"ocean\"\nsidebar_width = 40\n").unwrap();

        let mut app = App::new(&Config::default());
        app.outbox.requests.clear();
        let origin = Origin {
            workspace: "/repo".into(),
            cwd: "/repo".into(),
            pid: 1,
            herdr_pane: None,
        };
        let client = LinearClient::with_header("unused".into());
        let mut runtime = Runtime::new(app, client, path, origin, None);
        runtime
            .tx
            .send(Message::SettingsChanged(Default::default()))
            .unwrap();
        assert!(runtime.receive());

        let ocean = crate::config::Theme::from_name(crate::config::ThemeName::Ocean);
        assert_eq!(runtime.app.theme, ocean);
        assert_eq!(runtime.app.view.sidebar.width, 40);
        assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
    }

    /// A runtime in a scratch directory whose config.toml says `text`, its
    /// watch on cmux started by a stub that lists `agents` and counts its
    /// starts (and which cmux each was for).
    fn runtime_watching_cmux(
        name: &str,
        text: &str,
        agents: Vec<crate::core::entity::AgentLink>,
    ) -> (
        Runtime,
        PathBuf,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let dir = std::env::temp_dir().join(format!(
            "linear-tui-runtime-cmux-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        let mut app = App::new(&Config::default());
        app.outbox.requests.clear();
        app.directory = Some(crate::interface::tui::app::Directory {
            workspace: dir.clone(),
            cwd: dir.clone(),
        });
        let origin = Origin {
            workspace: dir.clone(),
            cwd: dir.clone(),
            pid: 1,
            herdr_pane: None,
        };
        let client = LinearClient::with_header("unused".into());
        let mut runtime = Runtime::new(app, client, path.clone(), origin, None);
        let started = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&started);
        runtime.start_cmux = Box::new(move |cmux| {
            seen.lock().unwrap().push(cmux.program.clone());
            let agents = agents.clone();
            CmuxWatch::from_lister(move || Ok(agents.clone()))
        });
        (runtime, path, started)
    }

    /// The config read back.
    fn read_back(runtime: &mut Runtime) {
        runtime
            .tx
            .send(Message::SettingsChanged(Default::default()))
            .unwrap();
        assert!(runtime.receive());
    }

    /// Settle until `cond` holds of the app, or fail after a while.
    fn settle_for(runtime: &mut Runtime, what: &str, cond: impl Fn(&App) -> bool) {
        let started = Instant::now();
        while !cond(&runtime.app) {
            assert!(started.elapsed() < Duration::from_secs(10), "{what}");
            runtime.settle(false, Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The watch on cmux starts once the terminal becomes cmux, starts again
    /// when the cmux program changes, and its answers mark the rows; once
    /// the terminal leaves cmux, it stops and its agents are cleared.
    #[tokio::test]
    async fn the_cmux_watch_follows_the_settings() {
        let agent = crate::core::entity::AgentLink {
            pane: "surface:7".into(),
            workspace: None,
            workspace_label: None,
            agent: "claude".into(),
            status: crate::core::entity::AgentStatus::Unknown,
            cwd: None,
            issue: Some("ENG-42".into()),
            source: crate::core::entity::AgentSource::Cmux,
            window: Some("window:1".into()),
        };
        let (mut runtime, path, started) = runtime_watching_cmux("follows", "", vec![agent]);
        assert!(runtime.cmux.is_none());
        std::fs::write(
            &path,
            "[agent]\nterminal = \"cmux\"\ncmux = \"/nowhere/cmux\"\n",
        )
        .unwrap();
        read_back(&mut runtime);
        assert_eq!(*started.lock().unwrap(), ["/nowhere/cmux"]);
        settle_for(&mut runtime, "the cmux agent marking its row", |app| {
            app.agent_for("ENG-42").is_some()
        });
        std::fs::write(
            &path,
            "[agent]\nterminal = \"cmux\"\ncmux = \"/elsewhere/cmux\"\n",
        )
        .unwrap();
        read_back(&mut runtime);
        assert_eq!(
            *started.lock().unwrap(),
            ["/nowhere/cmux", "/elsewhere/cmux"]
        );
        read_back(&mut runtime);
        assert_eq!(
            started.lock().unwrap().len(),
            2,
            "unchanged settings keep the watch"
        );
        std::fs::write(&path, "[agent]\nterminal = \"embedded\"\n").unwrap();
        read_back(&mut runtime);
        assert!(runtime.cmux.is_none());
        assert!(runtime.app.agent_for("ENG-42").is_none());
    }

    /// A listing that starts failing says so once in the status bar.
    #[tokio::test]
    async fn a_failing_cmux_listing_shows_once() {
        let (mut runtime, path, _) = runtime_watching_cmux("failing", "", Vec::new());
        runtime.start_cmux = Box::new(|_| {
            CmuxWatch::from_lister(|| anyhow::bail!("cmux did not answer: no socket"))
        });
        std::fs::write(&path, "[agent]\nterminal = \"cmux\"\n").unwrap();
        read_back(&mut runtime);
        settle_for(&mut runtime, "the failure said", |app| {
            app.view.status_message.as_deref()
                == Some("The agents in cmux could not be listed: cmux did not answer: no socket")
        });
    }

    /// A new session lists the agents with its own command.
    #[tokio::test]
    async fn a_new_session_lists_the_agents_with_its_own_command() {
        let origin = Origin {
            workspace: std::env::temp_dir(),
            cwd: std::env::temp_dir(),
            pid: 1,
            herdr_pane: None,
        };
        let client = || LinearClient::with_header("unused".into());
        let mut runtime = Runtime::new(
            App::new(&Config::default()),
            client(),
            "/nonexistent/config.toml".into(),
            origin,
            None,
        );
        assert!(runtime.listed.is_none());

        let mut app = App::new(&Config::default());
        app.agents_command = Some("echo []".into());
        runtime.restart(app, client());
        assert!(runtime.listed.is_some());
    }

    /// The watch on the agents command starts again when the custom agent's
    /// command changes, since the command it runs is told that command's
    /// program. The agents command here names the last program it is told.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_changed_custom_agent_command_restarts_the_agents_watch() {
        let path = std::env::temp_dir().join(format!(
            "linear-tui-runtime-custom-{}.toml",
            std::process::id()
        ));
        let agents = "agents = \"printf '{\\\"version\\\":1,\\\"agents\\\":[{\\\"pane\\\":\\\"p\\\",\\\"agent\\\":\\\"%s\\\",\\\"status\\\":\\\"working\\\"}]}' \\\"${LINEAR_TUI_AGENT_COMMANDS##* }\\\"\"\n";
        std::fs::write(&path, format!("[agent]\n{agents}")).unwrap();
        let origin = Origin {
            workspace: std::env::temp_dir(),
            cwd: std::env::temp_dir(),
            pid: 1,
            herdr_pane: None,
        };
        let mut app = App::new(&Config::default());
        // The custom agent's words are read for the directory linear-tui
        // runs in, as every hand-off setting is.
        app.directory = Some(crate::interface::tui::app::Directory {
            workspace: origin.workspace.clone(),
            cwd: origin.cwd.clone(),
        });
        app.agents_command = Some(Config::load_from(&path).unwrap().agent.agents.unwrap());
        let client = LinearClient::with_header("unused".into());
        let mut runtime = Runtime::new(app, client, path.clone(), origin, None);
        assert!(runtime.listed.is_some());

        std::fs::write(
            &path,
            format!("[agent]\n{agents}harness = \"custom\"\nharness_command = \"mine -x\"\n"),
        )
        .unwrap();
        runtime.apply_read_config(true);
        assert_eq!(runtime.app.harness_command(), Some("mine -x"));

        let mut seen = Vec::new();
        for _ in 0..300 {
            if let Some(watch) = &mut runtime.listed
                && let Some(agents) = watch.poll()
            {
                seen = agents.into_iter().map(|a| a.agent).collect();
                if seen == ["mine"] {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _ = std::fs::remove_file(&path);
        assert_eq!(seen, ["mine"], "the watch was not restarted");
    }

    /// An app in the organisation `acme`, which the stub hosts run for.
    #[cfg(all(unix, feature = "agent-terminal"))]
    fn app_in_acme() -> App {
        let mut app = App::new(&Config::default());
        app.store.organization =
            Some(serde_json::from_str(r#"{"id":"acme","name":"Acme","urlKey":"acme"}"#).unwrap());
        app
    }

    /// A runtime for the tests of the host watcher.
    #[cfg(all(unix, feature = "agent-terminal"))]
    fn watching_runtime() -> Runtime {
        let origin = Origin {
            workspace: std::env::temp_dir(),
            cwd: std::env::temp_dir(),
            pid: 1,
            herdr_pane: None,
        };
        Runtime::new(
            app_in_acme(),
            LinearClient::with_header("unused".into()),
            "/nonexistent/config.toml".into(),
            origin,
            None,
        )
    }

    /// Settle until `done` holds of the app, or fail at the deadline.
    #[cfg(all(unix, feature = "agent-terminal"))]
    async fn settle_until(runtime: &mut Runtime, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + crate::infra::agent_host::support::PATIENCE;
        while !done(&runtime.app) {
            assert!(Instant::now() < deadline, "{what} did not happen");
            runtime.settle(false, Instant::now());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The runtime feeds the watcher's hosts to the app.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[tokio::test]
    async fn hosted_agents_reach_the_rows() {
        let running = crate::infra::agent_host::support::start("rows", "cat");
        let mut runtime = watching_runtime();
        runtime.watch_hosts(running.state_dir());
        settle_until(&mut runtime, "the host reaching the app", |app| {
            app.hosted_on("ENG-42").is_some()
        })
        .await;
    }

    /// A workspace switch keeps the hosted agents.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[tokio::test]
    async fn a_workspace_switch_keeps_the_hosted_agents() {
        let running = crate::infra::agent_host::support::start("keeps", "cat");
        let mut runtime = watching_runtime();
        runtime.watch_hosts(running.state_dir());
        settle_until(&mut runtime, "the host reaching the app", |app| {
            app.hosted_on("ENG-42").is_some()
        })
        .await;
        runtime.restart(app_in_acme(), LinearClient::with_header("unused".into()));
        assert!(runtime.app.hosted_on("ENG-42").is_some());
    }

    /// Wait for the runtime to receive an answer to what it sent.
    async fn answered(runtime: &mut Runtime) {
        for _ in 0..200 {
            if runtime.receive() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no answer came");
    }

    /// A file changed by hand is read again on request: the change shows,
    /// and the next change saved is judged against the new reading.
    #[tokio::test]
    async fn a_file_changed_by_hand_is_read_again_and_written_against() {
        let dir =
            std::env::temp_dir().join(format!("linear-tui-runtime-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[ui]\ntheme = \"ocean\"\n").unwrap();

        let mut app = App::new(&Config::load_from(&path).unwrap());
        app.settings = crate::infra::settings::read(&path).unwrap();
        app.outbox.requests.clear();
        let origin = Origin {
            workspace: "/repo".into(),
            cwd: "/repo".into(),
            pid: 1,
            herdr_pane: None,
        };
        let client = LinearClient::with_header("unused".into());
        let mut runtime = Runtime::new(app, client, path.clone(), origin, None);

        std::fs::write(&path, "[ui]\ntheme = \"ocean\"\nsidebar_width = 40\n").unwrap();
        runtime.app.request(settings::Request::Read);
        runtime.send_queued(Instant::now());
        answered(&mut runtime).await;
        assert_eq!(
            runtime.app.settings,
            crate::infra::settings::read(&path).unwrap()
        );
        assert_eq!(runtime.app.view.sidebar.width, 40);

        let change = settings::change(&runtime.app.settings, "ui.theme", Some("light")).unwrap();
        runtime.app.request(settings::Request::Write(change));
        runtime.send_queued(Instant::now());
        answered(&mut runtime).await;
        assert_eq!(runtime.app.view.error_popup, None);
        assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
        let light = crate::config::Theme::from_name(crate::config::ThemeName::Light);
        assert_eq!(runtime.app.theme, light);
    }

    /// A runtime working on the config file at `path`, its settings as read
    /// from it (or none, when `read` is false).
    fn on_config(path: &std::path::Path, read: bool) -> Runtime {
        let mut app = App::new(&Config::load_from(path).unwrap());
        if read {
            app.settings = crate::infra::settings::read(path).unwrap();
        }
        app.outbox.requests.clear();
        let origin = Origin {
            workspace: "/repo".into(),
            cwd: "/repo".into(),
            pid: 1,
            herdr_pane: None,
        };
        let client = LinearClient::with_header("unused".into());
        Runtime::new(app, client, path.to_path_buf(), origin, None)
    }

    /// Send what the app queued and take the answers, until nothing is left
    /// to send or to wait for.
    async fn settle(runtime: &mut Runtime) {
        for _ in 0..200 {
            runtime.send_queued(Instant::now());
            if runtime.app.outbox.inflight == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            runtime.receive();
        }
        panic!("the settings never settled");
    }

    fn scratch_config(name: &str, text: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("linear-tui-runtime-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        path
    }

    /// Two changes asked for before the first is answered both land: the
    /// second waits for the first and is judged against what it left.
    #[tokio::test]
    async fn two_changes_asked_back_to_back_both_land() {
        let path = scratch_config("back-to-back", "[ui]\ntheme = \"ocean\"\nsidebar = true\n");
        let mut runtime = on_config(&path, true);
        runtime.app.nav.screen = crate::interface::tui::app::Screen::Settings;
        // Appearance: theme, sidebar, sidebar width.
        runtime.app.view.settings_section = 1;
        runtime.app.view.settings_row = 1;
        runtime.app.change_setting_under_cursor();
        runtime.app.view.settings_row = 0;
        runtime.app.unset_setting_under_cursor();
        settle(&mut runtime).await;

        assert_eq!(runtime.app.view.error_popup, None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[ui]\nsidebar = false\n"
        );
        assert_eq!(
            runtime.app.settings,
            crate::infra::settings::read(&path).unwrap()
        );
    }

    /// Opening the settings and changing a row in one go: the change waits
    /// for the file to be read, and the screen ends with the new value.
    #[tokio::test]
    async fn opening_the_settings_and_changing_a_row_at_once_shows_the_change() {
        let path = scratch_config("open-and-change", "[ui]\ntheme = \"ocean\"\n");
        let mut runtime = on_config(&path, false);
        runtime.app.open_settings();
        runtime.app.view.settings_section = 1;
        runtime.app.view.settings_row = 1;
        runtime.app.change_setting_under_cursor();
        settle(&mut runtime).await;

        assert_eq!(runtime.app.view.error_popup, None);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[ui]\ntheme = \"ocean\"\nsidebar = false\n"
        );
        let row = runtime.app.setting_under_cursor().unwrap();
        assert_eq!(row.value, Some(crate::core::entity::Value::Switch(false)));
    }

    /// A settings task that panics, or is cancelled, still answers: with
    /// the settings refused and why, so nothing waits on it for ever.
    #[tokio::test]
    async fn a_settings_task_that_dies_answers_refused() {
        let died = tokio::spawn(async { panic!("boom") }).await;
        match settings_answer(died) {
            Message::SettingsRefused(reason) => {
                assert!(reason.contains("settings"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
        let pending = tokio::spawn(std::future::pending::<Message>());
        pending.abort();
        match settings_answer(pending.await) {
            Message::SettingsRefused(reason) => assert!(reason.contains("cancelled"), "{reason}"),
            other => panic!("{other:?}"),
        }
        let fine = tokio::spawn(async { Message::SettingsRead(Default::default()) }).await;
        assert!(matches!(settings_answer(fine), Message::SettingsRead(_)));
    }

    /// A test terminal the runtime can draw on.
    fn terminal() -> Terminal<TestBackend> {
        Terminal::new(TestBackend::new(80, 20)).unwrap()
    }

    #[tokio::test]
    async fn an_agents_keys_are_answered_with_the_screen_they_lead_to() {
        let mut app = App::new(&crate::config::Config::default());
        app.outbox.requests.clear();
        app.store.teams =
            vec![serde_json::from_str(r#"{"id":"t","name":"Engineering","key":"ENG"}"#).unwrap()];
        let client = LinearClient::with_header("unused".into());
        let origin = Origin {
            workspace: "/repo".into(),
            cwd: "/repo".into(),
            pid: 1,
            herdr_pane: None,
        };
        let mut runtime =
            Runtime::new(app, client, "/nonexistent/config.toml".into(), origin, None);
        let (tx, rx) = mpsc::unbounded_channel();
        runtime.accept_control(rx);
        let mut terminal = terminal();

        let (answer, answered) = oneshot::channel();
        tx.send((Command::Press { keys: "?".into() }, answer))
            .unwrap();
        assert!(runtime.serve_control());
        runtime.draw(&mut terminal).unwrap();
        runtime.answer_waiting(Instant::now());
        let reply = answered.await.unwrap();
        let screen = reply.screen.unwrap();
        assert!(screen["overlay"].as_str().unwrap().starts_with("help"));
        assert!(
            screen["lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l.as_str().unwrap().contains("Help"))
        );

        let (answer, answered) = oneshot::channel();
        tx.send((
            Command::Press {
                keys: "<Nope>".into(),
            },
            answer,
        ))
        .unwrap();
        runtime.serve_control();
        assert!(
            answered
                .await
                .unwrap()
                .error
                .unwrap()
                .contains("unknown key")
        );
    }

    /// `ENG-42` and `ENG-51` in the team's list, `ENG-42` under the cursor,
    /// in the organisation `acme`, in an app that shows panes.
    fn app_with_issues() -> App {
        let mut app = App::new(&Config::default());
        app.store.organization =
            Some(serde_json::from_str(r#"{"id":"acme","name":"Acme","urlKey":"acme"}"#).unwrap());
        app.store.teams =
            vec![serde_json::from_str(r#"{"id":"t","name":"Engineering","key":"ENG"}"#).unwrap()];
        app.store.issues[crate::interface::tui::app::IssueSource::Team].items = vec![
            serde_json::from_str(r#"{"id":"i1","identifier":"ENG-42","title":"a","priority":0}"#)
                .unwrap(),
            serde_json::from_str(r#"{"id":"i2","identifier":"ENG-51","title":"b","priority":0}"#)
                .unwrap(),
        ];
        app.panes = true;
        app.outbox.requests.clear();
        app
    }

    /// A runtime on `app`, with no Linear behind it.
    fn runtime_on(app: App) -> Runtime {
        let origin = Origin {
            workspace: std::env::temp_dir(),
            cwd: std::env::temp_dir(),
            pid: 1,
            herdr_pane: None,
        };
        Runtime::new(
            app,
            LinearClient::with_header("unused".into()),
            "/nonexistent/config.toml".into(),
            origin,
            None,
        )
    }

    /// Press `keys`, one character each, as the terminal would deliver them.
    fn press(runtime: &mut Runtime, keys: &str) {
        for c in keys.chars() {
            event::handle(&mut runtime.app, Event::Key(notation::char_key(c)));
        }
        runtime.touch();
    }

    /// A headless instance has nobody at the desktop to show a pane to: the
    /// pane is held, and the status says so.
    #[tokio::test]
    async fn a_headless_instance_holds_the_pane() {
        let mut runtime = runtime_on(app_with_issues());
        runtime.hold_external();
        runtime.app.set_hosted(vec![Hosted {
            identifier: "ENG-42".into(),
            organization: Some("acme".into()),
            command: vec!["claude".into()],
            cwd: "/work".into(),
            status: crate::core::entity::AgentStatus::Working,
            title: String::new(),
            showable: true,
            launch_failed: None,
        }]);
        press(&mut runtime, "gw");
        runtime.send_queued(Instant::now());
        assert_eq!(runtime.held, ["would open the agent on ENG-42 in a pane"]);
        assert!(runtime.receive());
        assert_eq!(
            runtime.app.view.status_message.as_deref(),
            Some("Pane not opened: nobody is at the desktop")
        );
        assert!(runtime.app.pane.is_none());
    }

    /// The control channel: only a person at the keyboard reaches an agent's
    /// terminal. The pane is set through the app, so no host is needed.
    mod control {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        use super::*;
        use crate::core::entity::{AgentStatus, PaneCell, PaneEvent, PaneScreen};
        use crate::interface::tui::app::{Hands, Side};

        /// The refusal of what only a person at the keyboard does.
        fn keyboard_only() -> String {
            Refusal::KeyboardOnly.to_string()
        }

        /// ENG-42 hosted, under the cursor, in a runtime taking commands on a
        /// 200 by 40 terminal drawn once. No pane is open.
        fn controlled() -> (Runtime, mpsc::UnboundedSender<Asked>, Terminal<TestBackend>) {
            let mut runtime = runtime_on(app_with_issues());
            runtime.app.set_hosted(vec![Hosted {
                identifier: "ENG-42".into(),
                organization: Some("acme".into()),
                command: vec!["claude".into()],
                cwd: "/work".into(),
                status: AgentStatus::Working,
                title: String::new(),
                showable: true,
                launch_failed: None,
            }]);
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
            runtime.draw(&mut terminal).unwrap();
            (runtime, tx, terminal)
        }

        /// Ask `command` on the control channel and take the reply: at once
        /// for a refusal, else with the screen after a frame, as the wait for
        /// Linear runs out.
        fn asked(
            runtime: &mut Runtime,
            tx: &mpsc::UnboundedSender<Asked>,
            terminal: &mut Terminal<TestBackend>,
            command: Command,
        ) -> Reply {
            let (answer, mut answered) = oneshot::channel();
            tx.send((command, answer)).unwrap();
            assert!(runtime.serve_control());
            runtime.draw(terminal).unwrap();
            runtime.answer_waiting(Instant::now() + SETTLE_TIMEOUT);
            answered.try_recv().expect("an answer")
        }

        fn press(keys: &str) -> Command {
            Command::Press { keys: keys.into() }
        }

        /// Refused as reaching an agent's terminal, or as acting while a
        /// person uses one.
        fn refused(reply: &Reply) -> bool {
            reply.error == Some(keyboard_only()) || at_the_pane(reply)
        }

        /// Refused because a person is using an agent's terminal.
        fn at_the_pane(reply: &Reply) -> bool {
            reply.error == Some(crate::core::usecase::Refusal::PersonAtThePane.to_string())
        }

        /// A screen of one row that reads `text`.
        fn screen_of(text: &str) -> PaneScreen {
            PaneScreen {
                cols: text.chars().count() as u16,
                rows: 1,
                cells: text
                    .chars()
                    .map(|c| PaneCell {
                        text: c.to_string(),
                        ..PaneCell::default()
                    })
                    .collect(),
                cursor: None,
                ..PaneScreen::default()
            }
        }

        /// ENG-42's pane, opening and with the keys, drawn.
        fn opening(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>) {
            runtime.app.pane_opening("ENG-42".into(), (86, 38));
            runtime.touch();
            runtime.draw(terminal).unwrap();
        }

        /// ENG-42's pane, open, showing `secret` under the title `✳ Claude
        /// Code`, with the keys, drawn.
        fn opened(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>) {
            opening(runtime, terminal);
            let now = Instant::now();
            runtime
                .app
                .pane_event(PaneEvent::Opened { cols: 86, rows: 38 }, now);
            runtime
                .app
                .pane_event(PaneEvent::Title("\u{2733} Claude Code".into()), now);
            runtime
                .app
                .pane_event(PaneEvent::Screen(screen_of("secret")), now);
            runtime.touch();
            runtime.draw(terminal).unwrap();
        }

        /// The person at the keyboard gives the board the keys.
        fn board_takes_the_keys(runtime: &mut Runtime) {
            let leave = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
            event::handle(&mut runtime.app, Event::Key(leave));
            runtime.touch();
            assert_eq!(keys(runtime), Side::Board);
        }

        fn keys(runtime: &Runtime) -> Side {
            runtime.app.pane.as_ref().expect("a pane").keys
        }

        fn lines(reply: &Reply) -> Vec<String> {
            reply.screen.as_ref().expect("a screen")["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap().to_string())
                .collect()
        }

        /// `g w` from the control channel opens no pane.
        #[tokio::test]
        async fn the_control_channel_cannot_open_a_pane() {
            let (mut runtime, tx, mut terminal) = controlled();
            let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
            assert_eq!(reply.error, Some(keyboard_only()));
            assert!(runtime.app.outbox.requests.is_empty());
            assert!(runtime.app.pane.is_none());
        }

        /// `g w` from the control channel closes no pane.
        #[tokio::test]
        async fn the_control_channel_cannot_close_a_pane() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
            assert!(refused(&reply), "{reply:?}");
            assert!(runtime.app.outbox.requests.is_empty());
            assert!(runtime.app.pane.is_some());
        }

        /// The leave key from the control channel gives the pane no keys.
        #[tokio::test]
        async fn the_control_channel_cannot_focus_the_pane() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-\\>"));
            assert!(refused(&reply), "{reply:?}");
            assert_eq!(keys(&runtime), Side::Board);
        }

        /// No key from the control channel reaches the agent, whatever the
        /// key, open or opening, the leave key and the scroll keys included.
        #[tokio::test]
        async fn a_key_from_the_control_channel_never_reaches_the_agent() {
            for key in ["x", "<C-c>", "<S-PageUp>", "<C-\\>"] {
                let (mut runtime, tx, mut terminal) = controlled();
                opened(&mut runtime, &mut terminal);
                let reply = asked(&mut runtime, &tx, &mut terminal, press(key));
                assert!(refused(&reply), "{key}: {reply:?}");
                assert!(runtime.app.outbox.pane.is_empty(), "{key}");
                assert_eq!(keys(&runtime), Side::Pane, "{key}");
                assert!(!runtime.app.should_quit, "{key}");

                let (mut runtime, tx, mut terminal) = controlled();
                opening(&mut runtime, &mut terminal);
                let reply = asked(&mut runtime, &tx, &mut terminal, press(key));
                assert!(refused(&reply), "{key} while opening: {reply:?}");
                assert!(runtime.app.outbox.pane.is_empty(), "{key} while opening");
                assert_eq!(keys(&runtime), Side::Pane, "{key} while opening");
            }
        }

        /// The control channel cannot scroll a pane: the scroll keys are keys
        /// the pane holds, and the pane is the person's. While the pane has
        /// the keys, the control channel changes nothing on screen
        /// (`agent::drive`), so the scroll is refused as every acting command
        /// is.
        #[tokio::test]
        async fn the_control_channel_cannot_scroll_a_pane() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            for key in ["<S-PageUp>", "<S-PageDown>"] {
                let reply = asked(&mut runtime, &tx, &mut terminal, press(key));
                assert_eq!(
                    reply.error,
                    Some(Refusal::PersonAtThePane.to_string()),
                    "{key}"
                );
                assert!(runtime.app.outbox.pane.is_empty(), "{key}");
            }
        }

        /// A refused key from the control channel leaves the status line the
        /// person was reading as it was.
        #[tokio::test]
        async fn a_refused_control_key_leaves_the_status_line_as_it_was() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            runtime.app.set_status("Saved");
            let reply = asked(&mut runtime, &tx, &mut terminal, press("x"));
            assert!(refused(&reply), "{reply:?}");
            assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
        }

        /// No text from the control channel reaches the agent.
        #[tokio::test]
        async fn text_from_the_control_channel_never_reaches_the_agent() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            let reply = asked(
                &mut runtime,
                &tx,
                &mut terminal,
                Command::Type {
                    text: "rm -rf".into(),
                },
            );
            assert!(refused(&reply), "{reply:?}");
            assert!(runtime.app.outbox.pane.is_empty());
        }

        /// A batch stops at its first refused key: the keys after it are not
        /// pressed.
        #[tokio::test]
        async fn a_batch_stops_at_the_first_refused_key() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            assert_eq!(runtime.app.selected_index(), 0);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("j <C-\\> j"));
            assert!(refused(&reply), "{reply:?}");
            assert_eq!(runtime.app.selected_index(), 1);
            assert_eq!(keys(&runtime), Side::Board);
        }

        /// A palette command run from the control channel opens and closes
        /// no pane.
        #[tokio::test]
        async fn run_cannot_open_or_close_a_pane() {
            let go = || Command::Run {
                title: "Go to the agent working on this issue".into(),
            };
            let (mut runtime, tx, mut terminal) = controlled();
            let reply = asked(&mut runtime, &tx, &mut terminal, go());
            assert!(refused(&reply), "{reply:?}");
            assert!(runtime.app.outbox.requests.is_empty());

            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            let reply = asked(&mut runtime, &tx, &mut terminal, go());
            assert!(refused(&reply), "{reply:?}");
            assert!(runtime.app.outbox.requests.is_empty());
            assert!(runtime.app.pane.is_some());
        }

        /// One note, written by the person at the keyboard.
        fn noted(runtime: &mut Runtime) {
            runtime.app.start_note_on_view();
            runtime.app.view.note.insert('x');
            runtime.app.submit_note();
            assert_eq!(runtime.app.notes.len(), 1);
        }

        /// While a pane is open the control channel cannot send the notes,
        /// by their key or by the palette: they are kept.
        #[tokio::test]
        async fn the_control_channel_cannot_send_the_notes_while_a_pane_is_open() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            noted(&mut runtime);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-s>"));
            assert!(refused(&reply), "{reply:?}");
            assert_eq!(runtime.app.notes.len(), 1);
            let reply = asked(
                &mut runtime,
                &tx,
                &mut terminal,
                Command::Run {
                    title: "Send notes to your agent".into(),
                },
            );
            assert!(refused(&reply), "{reply:?}");
            assert_eq!(runtime.app.notes.len(), 1);
            assert!(runtime.app.outbox.clipboard.is_none());
        }

        /// With no pane open, the control channel sends the notes.
        #[tokio::test]
        async fn with_no_pane_the_control_channel_sends_the_notes() {
            let (mut runtime, tx, mut terminal) = controlled();
            noted(&mut runtime);
            let reply = asked(
                &mut runtime,
                &tx,
                &mut terminal,
                Command::Run {
                    title: "Send notes to your agent".into(),
                },
            );
            assert_eq!(reply.error, None);
            assert!(runtime.app.notes.is_empty());
            assert!(runtime.app.outbox.clipboard.is_some());
        }

        /// After a command, refused or carried out, the keyboard has the
        /// hands again and no refusal is left over.
        #[tokio::test]
        async fn the_hands_are_the_keyboards_again_after_a_command() {
            let (mut runtime, tx, mut terminal) = controlled();
            let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
            assert!(refused(&reply), "{reply:?}");
            assert_eq!(runtime.app.hands, Hands::Keyboard);
            assert!(!runtime.app.control_refused);

            let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
            assert_eq!(reply.error, None);
            assert_eq!(runtime.app.hands, Hands::Keyboard);
            assert!(!runtime.app.control_refused);

            let reply = asked(&mut runtime, &tx, &mut terminal, press("<Nope>"));
            assert!(reply.error.is_some());
            assert_eq!(runtime.app.hands, Hands::Keyboard);
            assert!(!runtime.app.control_refused);
        }

        /// With a pane open, a command the runtime turns down before it acts
        /// (a palette title that is not there, an issue key that is not one)
        /// and a quit each leave the keyboard with the hands, no refusal over,
        /// and the pane as it was.
        #[tokio::test]
        async fn the_hands_are_the_keyboards_again_after_quit_and_turned_down_commands() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            let unknown = Command::Run {
                title: "No such command".into(),
            };
            let bad = Command::Open {
                issue: "not a key".into(),
            };
            for command in [unknown, bad] {
                let reply = asked(&mut runtime, &tx, &mut terminal, command.clone());
                assert!(reply.error.is_some(), "{command:?}: {reply:?}");
                assert!(!refused(&reply), "{command:?}: {reply:?}");
                assert_eq!(runtime.app.hands, Hands::Keyboard, "{command:?}");
                assert!(!runtime.app.control_refused, "{command:?}");
                assert_eq!(keys(&runtime), Side::Board, "{command:?}");
                assert!(runtime.app.outbox.pane.is_empty(), "{command:?}");
                assert!(runtime.app.outbox.requests.is_empty(), "{command:?}");
            }
            let reply = asked(&mut runtime, &tx, &mut terminal, Command::Quit);
            assert_eq!(reply.error, None, "{reply:?}");
            assert!(runtime.app.should_quit);
            assert_eq!(runtime.app.hands, Hands::Keyboard);
            assert!(!runtime.app.control_refused);
            assert_eq!(keys(&runtime), Side::Board);
            assert!(runtime.app.outbox.pane.is_empty());
        }

        /// While the pane covers the board, as on a terminal under 120
        /// columns, the screen an agent reads is the one line in the pane's
        /// place, and nothing the agent drew.
        #[tokio::test]
        async fn a_pane_that_covers_the_board_is_hidden_from_the_screen() {
            let (mut runtime, tx, _) = controlled();
            let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
            runtime.draw(&mut terminal).unwrap();
            opened(&mut runtime, &mut terminal);
            assert!(runtime.app.pane_covers_board());
            assert!(
                text_of(terminal.backend().buffer(), None)
                    .join("\n")
                    .contains("secret")
            );
            let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
            let lines = lines(&reply);
            assert!(
                lines
                    .iter()
                    .all(|l| !l.contains("secret") && !l.contains("Claude Code")),
                "{lines:#?}"
            );
            assert_eq!(
                lines
                    .iter()
                    .filter(|l| l.contains("ENG-42: an agent's terminal"))
                    .count(),
                1,
                "{lines:#?}"
            );
            assert_eq!(reply.screen.as_ref().unwrap()["pane"], "ENG-42");
        }

        /// The screen an agent reads names the issue in the pane's place and
        /// shows nothing the agent drew, not even its title; the board is
        /// read as ever.
        #[tokio::test]
        async fn the_screen_names_the_issue_and_hides_the_pane() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            assert!(
                text_of(terminal.backend().buffer(), None)
                    .join("\n")
                    .contains("secret")
            );
            let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
            let lines = lines(&reply);
            assert!(
                lines
                    .iter()
                    .all(|l| !l.contains("secret") && !l.contains("Claude Code")),
                "{lines:#?}"
            );
            assert_eq!(
                lines
                    .iter()
                    .filter(|l| l.contains(
                        "ENG-42: an agent's terminal, shown only to the person at the keyboard"
                    ))
                    .count(),
                1,
                "{lines:#?}"
            );
            assert_eq!(reply.screen.as_ref().unwrap()["pane"], "ENG-42");
            assert!(lines.iter().any(|l| l.contains("ENG-51")), "{lines:#?}");
        }

        /// While the pane has the keys, the report says so and offers no key.
        #[tokio::test]
        async fn the_report_says_the_pane_has_the_keys() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
            let screen = reply.screen.unwrap();
            assert_eq!(screen["focus"], "agent_pane");
            assert!(screen["keys"].as_array().unwrap().is_empty());
        }

        /// An overlay over the pane is linear-tui's own, and is read whole;
        /// the pane around it is not.
        #[tokio::test]
        async fn an_overlay_over_the_pane_is_read_whole() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            runtime.app.open_help();
            runtime.touch();
            runtime.draw(&mut terminal).unwrap();
            let help = runtime.app.frame.overlay_areas.clone();
            assert_eq!(help.len(), 1);
            let help = help[0];
            assert!(help.intersects(runtime.app.frame.pane_area));
            let drawn = terminal.backend().buffer().clone();
            let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
            let lines = lines(&reply);
            for y in help.y..help.y + help.height {
                let row: String = (help.x..help.x + help.width)
                    .map(|x| drawn[(x, y)].symbol().to_string())
                    .collect();
                assert!(
                    lines[y as usize].contains(row.trim_end()),
                    "row {y}: {row:?} is not whole in {:?}",
                    lines[y as usize]
                );
            }
            assert!(lines.iter().all(|l| !l.contains("secret")), "{lines:#?}");
        }

        /// The guard after an exit swallows the person's keys, never the
        /// control channel's.
        #[tokio::test]
        async fn a_key_from_the_control_channel_is_not_swallowed_after_an_exit() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            runtime.app.pane_event(PaneEvent::Exited, Instant::now());
            assert!(runtime.app.pane_guard.is_some());
            let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
            assert_eq!(reply.error, None);
            assert_eq!(runtime.app.selected_index(), 1);
        }

        /// `g w` on a cmux agent from the control channel is refused: nothing
        /// is held, and no dock is sent.
        #[tokio::test]
        async fn g_w_on_a_cmux_agent_from_the_control_channel_is_refused() {
            let (mut runtime, tx, mut terminal) = controlled();
            runtime.hold_external();
            runtime.app.set_hosted(Vec::new());
            runtime.app.handoff_settings = Some(crate::core::entity::HandoffSettings {
                terminal: crate::core::entity::Terminal::Cmux,
                handoff: None,
                here_harness: None,
                here_profile: None,
                harness_command: None,
                cmux: "cmux".into(),
                here: "/r/here".into(),
                teams: Default::default(),
                general: Default::default(),
                here_entry: Default::default(),
                repositories: Vec::new(),
            });
            runtime
                .app
                .set_cmux_agents(vec![crate::core::entity::AgentLink {
                    pane: "surface:7".into(),
                    workspace: None,
                    workspace_label: None,
                    agent: "claude".into(),
                    status: AgentStatus::Unknown,
                    cwd: None,
                    issue: Some("ENG-42".into()),
                    source: crate::core::entity::AgentSource::Cmux,
                    window: Some("window:1".into()),
                }]);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
            assert_eq!(reply.error, Some(keyboard_only()));
            runtime.send_queued(Instant::now());
            assert!(runtime.held.is_empty(), "{:?}", runtime.held);
            assert!(
                !runtime
                    .app
                    .outbox
                    .requests
                    .iter()
                    .any(|r| matches!(r, Request::Agent(agent::Request::Dock(_))))
            );
        }

        /// A headless instance refuses `g w` from the control channel before
        /// anything is held.
        #[tokio::test]
        async fn a_headless_instance_refuses_g_w_on_a_hosted_agent() {
            let (mut runtime, tx, mut terminal) = controlled();
            runtime.hold_external();
            let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
            assert_eq!(reply.error, Some(keyboard_only()));
            runtime.send_queued(Instant::now());
            assert!(runtime.held.is_empty());
        }

        /// A pane that comes to cover the board after the person's own
        /// resize takes the keys, though the control channel acted before
        /// it: the person acted last. A frame is not the control channel
        /// acting, and is not refused, however the hands are set.
        #[tokio::test]
        async fn a_frame_drawn_after_a_control_command_is_not_the_control_channel_acting() {
            let (mut runtime, tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
            assert_eq!(reply.error, None);
            terminal.backend_mut().resize(100, 30);
            event::handle(&mut runtime.app, Event::Resize(100, 30));
            runtime.touch();
            runtime.draw(&mut terminal).unwrap();
            assert!(runtime.app.pane_covers_board());
            assert_eq!(keys(&runtime), Side::Pane);
            assert!(!runtime.app.control_refused);

            runtime.app.pane.as_mut().unwrap().keys = Side::Board;
            runtime.app.hands = Hands::Control;
            runtime.touch();
            runtime.draw(&mut terminal).unwrap();
            assert_eq!(keys(&runtime), Side::Pane);
            assert!(!runtime.app.control_refused);
        }

        /// While the pane has the keys, every command that acts is refused
        /// before it does anything, one that acts only on the board too, and
        /// under an overlay as well; nothing on screen changes. Reading the
        /// screen still works.
        #[tokio::test]
        async fn every_command_that_acts_is_refused_while_the_pane_has_the_keys() {
            let acting = [
                press("j"),
                Command::Type { text: "x".into() },
                Command::Run {
                    title: "Show keyboard shortcuts".into(),
                },
                Command::Run {
                    title: "Toggle sidebar".into(),
                },
                Command::Open {
                    issue: "ENG-51".into(),
                },
                Command::Quit,
            ];
            for help in [false, true] {
                for command in acting.clone() {
                    let (mut runtime, tx, mut terminal) = controlled();
                    opened(&mut runtime, &mut terminal);
                    if help {
                        runtime.app.open_help();
                    }
                    runtime.app.set_status("Saved");
                    let at = (runtime.app.nav.dest, runtime.app.nav.screen);
                    let reply = asked(&mut runtime, &tx, &mut terminal, command.clone());
                    assert!(at_the_pane(&reply), "{command:?} help {help}: {reply:?}");
                    assert_eq!(runtime.app.view.show_help, help, "{command:?}");
                    assert!(runtime.app.view.sidebar.visible, "{command:?}");
                    assert_eq!(runtime.app.selected_index(), 0, "{command:?}");
                    assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), at);
                    assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
                    assert!(runtime.app.outbox.requests.is_empty(), "{command:?}");
                    assert!(!runtime.app.should_quit, "{command:?}");
                    assert!(!runtime.app.control_acted_last, "{command:?}");
                    assert_eq!(keys(&runtime), Side::Pane, "{command:?}");
                }
                let (mut runtime, tx, mut terminal) = controlled();
                opened(&mut runtime, &mut terminal);
                if help {
                    runtime.app.open_help();
                }
                let reply = asked(&mut runtime, &tx, &mut terminal, Command::Screen);
                assert_eq!(reply.error, None, "help {help}");
            }
        }

        /// ENG-42's pane open beside the board, which has the keys, on a
        /// terminal 140 columns wide with the sidebar hidden: showing the
        /// sidebar would bring the pane over the whole board.
        fn beside_on_the_edge() -> (Runtime, mpsc::UnboundedSender<Asked>, Terminal<TestBackend>) {
            let (mut runtime, tx, _) = controlled();
            runtime.app.view.sidebar.visible = false;
            let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
            runtime.touch();
            runtime.draw(&mut terminal).unwrap();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            draw_settled(&mut runtime, &mut terminal);
            assert!(!runtime.app.pane_covers_board());
            (runtime, tx, terminal)
        }

        /// A control command that brings the pane over the whole board
        /// leaves the keys with the board, however many frames follow, and
        /// the status bar says the pane waits for the person.
        #[tokio::test]
        async fn a_pane_the_control_channel_brings_over_the_board_waits_for_the_person() {
            let (mut runtime, tx, mut terminal) = beside_on_the_edge();
            let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
            assert_eq!(reply.error, None);
            draw_settled(&mut runtime, &mut terminal);
            assert!(runtime.app.pane_covers_board());
            assert_eq!(keys(&runtime), Side::Board);
            assert!(runtime.app.pane_waits());
            let drawn = text_of(terminal.backend().buffer(), None).join("\n");
            assert!(
                drawn.contains("the agent's terminal waits for you"),
                "{drawn}"
            );
        }

        /// The person's next key press gives the waiting pane the keys and
        /// does nothing else: it reaches neither the agent nor the board.
        #[tokio::test]
        async fn the_persons_next_key_gives_a_waiting_pane_the_keys_and_nothing_else() {
            let (mut runtime, tx, mut terminal) = beside_on_the_edge();
            asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
            draw_settled(&mut runtime, &mut terminal);
            runtime.app.outbox.pane.clear();
            event::handle(&mut runtime.app, Event::Key(notation::char_key('j')));
            assert_eq!(keys(&runtime), Side::Pane);
            assert!(!typed_to_the_agent(&runtime.app));
            assert_eq!(runtime.app.selected_index(), 0);
            assert!(!runtime.app.control_acted_last);
        }

        /// The person's leave key closes a waiting pane, as it closes any
        /// pane over the whole board.
        #[tokio::test]
        async fn the_leave_key_closes_a_waiting_pane() {
            let (mut runtime, tx, mut terminal) = beside_on_the_edge();
            asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
            draw_settled(&mut runtime, &mut terminal);
            let leave = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
            event::handle(&mut runtime.app, Event::Key(leave));
            assert_eq!(pane_requests(&runtime.app), 1);
            assert_eq!(keys(&runtime), Side::Board);
        }

        /// The person's own input ends the wait: after a resize of their
        /// terminal, a pane over the whole board takes the keys.
        #[tokio::test]
        async fn the_persons_resize_ends_the_wait() {
            let (mut runtime, tx, mut terminal) = beside_on_the_edge();
            asked(&mut runtime, &tx, &mut terminal, press("<C-b>"));
            draw_settled(&mut runtime, &mut terminal);
            assert_eq!(keys(&runtime), Side::Board);
            terminal.backend_mut().resize(130, 40);
            event::handle(&mut runtime.app, Event::Resize(130, 40));
            runtime.touch();
            draw_settled(&mut runtime, &mut terminal);
            assert!(runtime.app.pane_covers_board());
            assert_eq!(keys(&runtime), Side::Pane);
        }

        /// The `OpenPane` and `ClosePane` requests queued.
        fn pane_requests(app: &App) -> usize {
            app.outbox
                .requests
                .iter()
                .filter(|request| {
                    matches!(
                        request,
                        Request::Agent(agent::Request::OpenPane { .. } | agent::Request::ClosePane)
                    )
                })
                .count()
        }

        /// What slips past a refusal, from the control channel's hands, is
        /// undone: the key for the agent, the pane's request and the keys
        /// given to the pane all go, what else the action did stays, and the
        /// command is refused.
        #[tokio::test]
        async fn the_backstop_undoes_a_key_that_slipped_past_a_refusal() {
            let (mut runtime, _tx, mut terminal) = controlled();
            opened(&mut runtime, &mut terminal);
            board_takes_the_keys(&mut runtime);
            runtime.app.outbox.pane.clear();
            runtime.app.hands = Hands::Control;
            let detail = Request::Issue(issue::Request::Detail {
                issue_id: "i1".into(),
            });
            let kept = detail.clone();
            let done = runtime.guarded(move |app| {
                let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
                let key = crate::interface::tui::pane_key::pane_key(&key).unwrap();
                app.outbox
                    .pane
                    .push(crate::core::entity::PaneCommand::Key(key));
                app.request(detail);
                app.request(agent::Request::ClosePane);
                app.pane.as_mut().unwrap().keys = Side::Pane;
            });
            assert_eq!(done.unwrap_err().error, Some(keyboard_only()));
            assert!(runtime.app.outbox.pane.is_empty());
            assert_eq!(pane_requests(&runtime.app), 0);
            assert_eq!(runtime.app.outbox.requests, [kept]);
            assert_eq!(keys(&runtime), Side::Board);
        }

        /// The states a pane can be in when a command comes.
        #[derive(Debug, Clone, Copy)]
        enum State {
            /// Open beside the board, which has the keys.
            BoardBeside,
            /// Open, with the keys.
            PaneHasKeys,
            /// Opening, with the keys.
            Opening,
            /// Open beside the board showing an issue's detail, which has the
            /// keys.
            DetailBeside,
            /// Open, with the keys, under the help.
            HelpOverPane,
            /// Open, with the keys, under a picker.
            PickerOverPane,
        }

        /// An app with ENG-42 hosted and its pane in `state`, nothing
        /// queued. No frame is drawn, for speed: the frame's areas are set
        /// as a 200 by 40 draw with the pane beside the board leaves them.
        fn app_in(state: State) -> App {
            let mut app = app_with_issues();
            app.set_hosted(vec![Hosted {
                identifier: "ENG-42".into(),
                organization: Some("acme".into()),
                command: vec!["claude".into()],
                cwd: "/work".into(),
                status: AgentStatus::Working,
                title: String::new(),
                showable: true,
                launch_failed: None,
            }]);
            app.frame.content_area = Rect::new(26, 0, 174, 39);
            app.frame.pane_area = Rect::new(113, 0, 87, 39);
            app.frame.pane_inner = Rect::new(114, 1, 86, 38);
            app.pane_opening("ENG-42".into(), (86, 38));
            if !matches!(state, State::Opening) {
                app.pane_event(PaneEvent::Opened { cols: 86, rows: 38 }, Instant::now());
            }
            if matches!(state, State::BoardBeside | State::DetailBeside) {
                let leave = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
                event::handle(&mut app, Event::Key(leave));
                assert_eq!(app.pane.as_ref().unwrap().keys, Side::Board);
            }
            match state {
                State::DetailBeside => {
                    app.open_issue_detail();
                    assert_eq!(
                        crate::interface::tui::keys::context(&app),
                        crate::interface::tui::keys::Ctx::IssueDetail
                    );
                }
                State::HelpOverPane => app.open_help(),
                State::PickerOverPane => app.open_group_by(),
                State::BoardBeside | State::PaneHasKeys | State::Opening => {}
            }
            app.outbox.pane.clear();
            app.outbox.requests.clear();
            app
        }

        /// `key` in the notation `tui press` reads.
        fn notation_of(key: KeyEvent) -> String {
            let name = match key.code {
                KeyCode::Char(' ') => "Space".to_string(),
                KeyCode::Char('<') => "lt".to_string(),
                KeyCode::Char(c) => c.to_string(),
                KeyCode::Enter => "Enter".into(),
                KeyCode::Esc => "Esc".into(),
                KeyCode::Tab => "Tab".into(),
                KeyCode::BackTab => "BackTab".into(),
                KeyCode::Backspace => "BS".into(),
                KeyCode::Delete => "Del".into(),
                KeyCode::Up => "Up".into(),
                KeyCode::Down => "Down".into(),
                KeyCode::Left => "Left".into(),
                KeyCode::Right => "Right".into(),
                KeyCode::Home => "Home".into(),
                KeyCode::End => "End".into(),
                KeyCode::PageUp => "PageUp".into(),
                KeyCode::PageDown => "PageDown".into(),
                KeyCode::F(n) => format!("F{n}"),
                other => panic!("no notation for {other:?}: teach the sweep its name"),
            };
            let mut mods = String::new();
            for (flag, prefix) in [
                (KeyModifiers::CONTROL, "C-"),
                (KeyModifiers::ALT, "A-"),
                (KeyModifiers::SHIFT, "S-"),
            ] {
                if key.modifiers.contains(flag) {
                    mods.push_str(prefix);
                }
            }
            format!("<{mods}{name}>")
        }

        /// Every key the binding table binds, alone and after `g`, so the
        /// chords are pressed too.
        fn bound_presses() -> Vec<String> {
            let mut presses: Vec<String> = crate::interface::tui::keys::BINDINGS
                .iter()
                .flat_map(|binding| binding.keys.iter())
                .flat_map(|key| {
                    let key = notation_of(key.example());
                    [key.clone(), format!("g {key}")]
                })
                .collect();
            presses.sort();
            presses.dedup();
            presses
        }

        /// Every palette title offered in `state`.
        fn offered_titles(state: State) -> Vec<&'static str> {
            let app = app_in(state);
            crate::interface::tui::keys::commands(
                crate::interface::tui::keys::context(&app),
                app.reaches_agents(),
            )
            .into_iter()
            .filter_map(|binding| binding.command.map(|command| command.title))
            .collect()
        }

        /// `g h` asked through the control channel, in linear-tui's own
        /// terminal: the agent starts, but no pane opens, the keys stay on
        /// the board, and the status line says `g w` opens its terminal.
        /// The look and the launch are answered here, through the runtime's
        /// own channel, as dispatch would answer them.
        #[tokio::test]
        async fn a_control_channel_g_h_never_moves_the_keys() {
            let mut app = app_with_issues();
            app.store.viewer_id = Some("me".into());
            app.handoff_settings = Some(crate::core::entity::HandoffSettings {
                terminal: crate::core::entity::Terminal::Embedded,
                handoff: None,
                here_harness: None,
                here_profile: None,
                harness_command: None,
                cmux: "cmux".into(),
                here: "/r/here".into(),
                teams: [("ENG".to_string(), vec!["/r/acme-app".into()])]
                    .into_iter()
                    .collect(),
                general: crate::core::entity::RepoSettings {
                    harness: Some("claude".into()),
                    worktree: Some(crate::core::entity::WorktreeKind::None),
                    ..Default::default()
                },
                here_entry: Default::default(),
                repositories: Vec::new(),
            });
            let mut runtime = runtime_on(app);
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
            runtime.draw(&mut terminal).unwrap();
            let before = (runtime.app.hands, pane_has_the_keys(&runtime.app));

            let reply = asked(&mut runtime, &tx, &mut terminal, press("gh"));
            assert_eq!(reply.error, None);
            let inspect = runtime
                .app
                .outbox
                .requests
                .drain(..)
                .find_map(|r| match r {
                    Request::Agent(agent::Request::Inspect(inspect)) => Some(inspect),
                    _ => None,
                })
                .expect("g h asks to look at the repository");
            let found = crate::core::entity::Checkout {
                issue_id: inspect.issue_id,
                repository: inspect.repository,
                branch: inspect.branch,
                program: inspect.program,
                git: crate::core::entity::GitCheck::Repository,
                worktrees: Vec::new(),
                remotes: Vec::new(),
                branch_exists: false,
                program_found: true,
                cmux: inspect.cmux,
                cmux_found: false,
            };
            runtime
                .tx
                .send(Message::Inspected(Box::new(found)))
                .unwrap();
            assert!(runtime.receive());
            let launch = runtime
                .app
                .outbox
                .requests
                .drain(..)
                .find_map(|r| match r {
                    Request::Agent(agent::Request::Launch(launch)) => Some(launch),
                    _ => None,
                })
                .expect("what was found starts the agent");
            assert!(matches!(launch.starter, Starter::Embedded(_)));
            runtime
                .tx
                .send(Message::HandedOff(Box::new(launch)))
                .unwrap();
            assert!(runtime.receive());

            // No pane request is queued, so none can reach `carry_out_pane`.
            assert_eq!(pane_requests(&runtime.app), 0);
            assert!(runtime.app.pane.is_none());
            #[cfg(all(unix, feature = "agent-terminal"))]
            assert!(runtime.pane.is_none(), "no pane was opened");
            assert_eq!((runtime.app.hands, pane_has_the_keys(&runtime.app)), before);
            let status = runtime.app.view.status_message.clone().unwrap_or_default();
            assert!(status.ends_with("; g w opens its terminal"), "{status}");
        }

        /// No binding and no palette entry, from the control channel, puts
        /// anything in front of the agent, opens or closes a pane, or moves
        /// the keys to or from it, whatever state the pane is in. Each runs
        /// on a fresh app; the runtime around it is kept, as building its
        /// Linear client is slow and the client is never used here.
        #[tokio::test]
        async fn no_binding_or_palette_entry_reaches_the_pane_from_the_control_channel() {
            let presses = bound_presses();
            let mut runtime = runtime_on(app_with_issues());
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            for state in [
                State::BoardBeside,
                State::PaneHasKeys,
                State::Opening,
                State::DetailBeside,
                State::HelpOverPane,
                State::PickerOverPane,
            ] {
                let titles = offered_titles(state);
                let commands = titles
                    .iter()
                    .map(|title| Command::Run {
                        title: (*title).to_string(),
                    })
                    .chain(presses.iter().map(|keys| press(keys)));
                for command in commands {
                    runtime.app = app_in(state);
                    runtime.waiting.clear();
                    let before = keys(&runtime);
                    // Checked as the command leaves it, before a frame;
                    // `no_control_command_moves_the_keys_once_frames_are_drawn`
                    // draws the frames after it too.
                    let (answer, _answered) = oneshot::channel();
                    tx.send((command.clone(), answer)).unwrap();
                    assert!(runtime.serve_control());
                    assert!(
                        runtime.app.outbox.pane.is_empty(),
                        "{state:?} {command:?} reached the agent"
                    );
                    assert_eq!(
                        pane_requests(&runtime.app),
                        0,
                        "{state:?} {command:?} asked to open or close a pane"
                    );
                    assert_eq!(
                        keys(&runtime),
                        before,
                        "{state:?} {command:?} moved the keys"
                    );
                }
            }
        }

        /// The layouts a command can come in: the terminal's width and
        /// height, and whether the sidebar is shown. At 140 columns the
        /// pane is beside the board only while the sidebar is hidden.
        const LAYOUTS: [(u16, u16, bool); 5] = [
            (200, 40, true),
            (200, 40, false),
            (140, 40, false),
            (140, 40, true),
            (100, 30, true),
        ];

        /// Draw until a frame changes nothing more, as the main loop does.
        fn draw_settled(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>) {
            for _ in 0..4 {
                runtime.draw(terminal).unwrap();
            }
            assert!(!runtime.will_draw(), "the frames did not settle");
        }

        /// Whether a key or a paste is queued for the agent.
        fn typed_to_the_agent(app: &App) -> bool {
            app.outbox
                .pane
                .iter()
                .any(|command| matches!(command, PaneCommand::Key(_) | PaneCommand::Paste(_)))
        }

        /// No binding and no palette entry from the control channel moves
        /// the keys to or from the agent's pane, puts anything in front of
        /// the agent, or opens or closes a pane, even once the frames after
        /// it are drawn: in every state of the pane, wide or narrow, with
        /// the sidebar shown or hidden, the pane beside the board or over
        /// it. Who has the keys is read both ways: the side that holds them,
        /// and whether a key the person presses goes to the agent.
        #[tokio::test]
        async fn no_control_command_moves_the_keys_once_frames_are_drawn() {
            let presses = bound_presses();
            let mut runtime = runtime_on(app_with_issues());
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            for (width, height, sidebar) in LAYOUTS {
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                for state in [
                    State::BoardBeside,
                    State::PaneHasKeys,
                    State::Opening,
                    State::DetailBeside,
                    State::HelpOverPane,
                    State::PickerOverPane,
                ] {
                    let titles = offered_titles(state);
                    let commands = titles
                        .iter()
                        .map(|title| Command::Run {
                            title: (*title).to_string(),
                        })
                        .chain(presses.iter().map(|keys| press(keys)));
                    let layout = (width, height, sidebar);
                    for command in commands {
                        runtime.app = app_in(state);
                        runtime.app.view.sidebar.visible = sidebar;
                        runtime.waiting.clear();
                        runtime.touch();
                        draw_settled(&mut runtime, &mut terminal);
                        let board_keys = matches!(state, State::BoardBeside | State::DetailBeside);
                        if board_keys && keys(&runtime) == Side::Pane {
                            // The pane covers the board here, so it took the
                            // keys: the state cannot be had in this layout.
                            break;
                        }
                        runtime.app.outbox.pane.clear();
                        runtime.app.outbox.requests.clear();
                        let before = (keys(&runtime), runtime.app.pane_has_keys());
                        let (answer, _answered) = oneshot::channel();
                        tx.send((command.clone(), answer)).unwrap();
                        assert!(runtime.serve_control());
                        draw_settled(&mut runtime, &mut terminal);
                        assert!(
                            !typed_to_the_agent(&runtime.app),
                            "{layout:?} {state:?} {command:?} reached the agent"
                        );
                        assert_eq!(
                            pane_requests(&runtime.app),
                            0,
                            "{layout:?} {state:?} {command:?} asked to open or close a pane"
                        );
                        assert_eq!(
                            (keys(&runtime), runtime.app.pane_has_keys()),
                            before,
                            "{layout:?} {state:?} {command:?} moved the keys"
                        );
                    }
                }
            }
        }

        /// While the pane has the keys, a palette command that would open a
        /// picker or a text field over it is refused, and nothing opens: the
        /// person's next keys were meant for the agent.
        #[tokio::test]
        async fn run_cannot_open_a_picker_or_a_text_field_over_the_pane() {
            for title in ["Change status\u{2026}", "Search in this list"] {
                let (mut runtime, tx, mut terminal) = controlled();
                opened(&mut runtime, &mut terminal);
                let reply = asked(
                    &mut runtime,
                    &tx,
                    &mut terminal,
                    Command::Run {
                        title: title.into(),
                    },
                );
                assert!(at_the_pane(&reply), "{title}: {reply:?}");
                assert_eq!(
                    runtime.app.view.popup,
                    crate::interface::tui::app::Popup::None,
                    "{title}"
                );
                assert_eq!(
                    runtime.app.view.input_mode,
                    crate::interface::tui::app::InputMode::Normal,
                    "{title}"
                );
                assert!(runtime.app.pane_has_keys(), "{title}");
            }
        }

        /// A view to reopen on launch, still on its way to its destination.
        fn restoring(runtime: &mut Runtime) {
            let snapshot = serde_json::from_str(
                r#"{"version":1,"workspace":"/repo","cwd":"/repo","pid":1,
                    "updated_at":"2026-12-01T10:00:00Z","destination":{"kind":"my_issues"},
                    "screen":"issue_list","group_by":"status"}"#,
            )
            .unwrap();
            runtime.app.restore(snapshot);
            runtime.app.outbox.requests.clear();
        }

        /// A command the app refuses during a launch restore leaves the
        /// restore where it was: the screen does not move to the team's
        /// issues, nothing is fetched, and the restore goes on.
        #[tokio::test]
        async fn a_refused_command_leaves_a_launch_restore_where_it_was() {
            let (mut runtime, tx, mut terminal) = controlled();
            restoring(&mut runtime);
            let at = (runtime.app.nav.dest, runtime.app.nav.screen);
            let go = Command::Run {
                title: "Go to the agent working on this issue".into(),
            };
            let reply = asked(&mut runtime, &tx, &mut terminal, go);
            assert_eq!(reply.error, Some(keyboard_only()), "{reply:?}");
            assert!(runtime.app.pending_restore().is_some());
            assert!(
                runtime.app.outbox.requests.is_empty(),
                "{:?}",
                runtime.app.outbox.requests
            );
            assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), at);
        }

        /// A palette title that names no command, turned down during a
        /// launch restore, leaves the restore where it was.
        #[tokio::test]
        async fn a_turned_down_title_leaves_a_launch_restore_where_it_was() {
            let (mut runtime, tx, mut terminal) = controlled();
            restoring(&mut runtime);
            let unknown = Command::Run {
                title: "No such command".into(),
            };
            let reply = asked(&mut runtime, &tx, &mut terminal, unknown);
            assert!(reply.error.is_some(), "{reply:?}");
            assert!(runtime.app.pending_restore().is_some());
            assert!(runtime.app.outbox.requests.is_empty());
        }

        /// A command carried out during a launch restore ends it, as a
        /// person's key does: a restore still on its way goes to the
        /// team's issues.
        #[tokio::test]
        async fn a_carried_out_command_ends_a_launch_restore() {
            let (mut runtime, tx, mut terminal) = controlled();
            restoring(&mut runtime);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("j"));
            assert_eq!(reply.error, None);
            assert!(runtime.app.pending_restore().is_none());
            assert!(!runtime.app.outbox.requests.is_empty());
        }

        /// How `g w` shows an agent outside linear-tui: herdr's plugin
        /// focuses its pane, the `show` command brings its terminal beside
        /// linear-tui, or, with `terminal = "cmux"`, a cmux agent is docked
        /// beside linear-tui.
        #[derive(Debug, Clone, Copy)]
        enum Route {
            Herdr,
            Show,
            Cmux,
        }

        const ROUTES: [Route; 3] = [Route::Herdr, Route::Show, Route::Cmux];

        /// The settings of `terminal = "cmux"`, the cmux program `cmux`.
        fn cmux_settings() -> crate::core::entity::HandoffSettings {
            crate::core::entity::HandoffSettings {
                terminal: crate::core::entity::Terminal::Cmux,
                handoff: None,
                here_harness: None,
                here_profile: None,
                harness_command: None,
                cmux: "cmux".into(),
                here: std::path::PathBuf::from("/r/here"),
                teams: Default::default(),
                general: Default::default(),
                here_entry: Default::default(),
                repositories: Vec::new(),
            }
        }

        /// ENG-42 under the cursor, with an agent on it that `route` shows;
        /// no host and no pane. Nothing is queued.
        fn app_by(route: Route) -> App {
            let mut app = app_with_issues();
            let agents: Vec<crate::core::entity::AgentLink> = serde_json::from_str(
                r#"[{"pane":"w1:p1","agent":"claude","status":"working","issue":"ENG-42"}]"#,
            )
            .unwrap();
            match route {
                Route::Herdr => app.herdr = true,
                Route::Show => app.show = Some("dock".into()),
                Route::Cmux => app.handoff_settings = Some(cmux_settings()),
            }
            match route {
                Route::Herdr | Route::Show => app.set_agents(agents),
                Route::Cmux => app.set_cmux_agents(
                    agents
                        .into_iter()
                        .map(|agent| crate::core::entity::AgentLink {
                            pane: "surface:7".into(),
                            source: crate::core::entity::AgentSource::Cmux,
                            ..agent
                        })
                        .collect(),
                ),
            }
            app.outbox.requests.clear();
            app.outbox.agents_changed = false;
            app
        }

        /// One note on the view in `app`, written by the person.
        fn noted_on(app: &mut App) {
            app.start_note_on_view();
            app.view.note.insert('x');
            app.submit_note();
            app.view.status_message = None;
        }

        /// [`app_by`] in a runtime taking commands, on a 200 by 40 terminal
        /// drawn once.
        fn shown_by(
            route: Route,
        ) -> (Runtime, mpsc::UnboundedSender<Asked>, Terminal<TestBackend>) {
            let mut app = app_by(route);
            // No watch on cmux: the Cmux route's agent is set on the app, and
            // a test never runs the real cmux. The settings go back once the
            // runtime is built, so `g w` docks as with `terminal = "cmux"`.
            let settings = app.handoff_settings.take();
            let mut runtime = runtime_on(app);
            runtime.app.handoff_settings = settings;
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
            runtime.draw(&mut terminal).unwrap();
            (runtime, tx, terminal)
        }

        /// The herdr focus requests, `show` commands and cmux docks queued.
        fn shows(app: &App) -> usize {
            app.outbox
                .requests
                .iter()
                .filter(|request| {
                    matches!(
                        request,
                        Request::Agent(
                            agent::Request::Focus { .. }
                                | agent::Request::Show(_)
                                | agent::Request::Dock(_)
                        )
                    )
                })
                .count()
        }

        /// The notes handed to herdr for an agent.
        fn delivers(app: &App) -> usize {
            app.outbox
                .requests
                .iter()
                .filter(|request| matches!(request, Request::Notes(notes::Request::Deliver(_))))
                .count()
        }

        /// Inside herdr with no pane open, the control channel cannot hand
        /// the notes to an agent, by their key or by the palette: it is
        /// refused, nothing is handed to herdr or copied, and the notes and
        /// the status line are kept.
        #[tokio::test]
        async fn the_control_channel_cannot_hand_the_notes_to_an_agent_inside_herdr() {
            let send = [
                press("<C-s>"),
                Command::Run {
                    title: "Send notes to your agent".into(),
                },
            ];
            for command in send {
                let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
                noted_on(&mut runtime.app);
                runtime.app.set_status("Saved");
                let reply = asked(&mut runtime, &tx, &mut terminal, command.clone());
                assert!(refused(&reply), "{command:?}: {reply:?}");
                assert_eq!(runtime.app.notes.len(), 1, "{command:?}");
                assert_eq!(delivers(&runtime.app), 0, "{command:?}");
                assert!(runtime.app.outbox.requests.is_empty(), "{command:?}");
                assert!(runtime.app.outbox.clipboard.is_none(), "{command:?}");
                assert_eq!(
                    runtime.app.view.status_message.as_deref(),
                    Some("Saved"),
                    "{command:?}"
                );
            }
        }

        /// The control channel may still write a note on the board inside
        /// herdr; only handing the notes to an agent is the person's.
        #[tokio::test]
        async fn the_control_channel_may_write_a_note_inside_herdr() {
            let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("N"));
            assert_eq!(reply.error, None, "{reply:?}");
            let reply = asked(
                &mut runtime,
                &tx,
                &mut terminal,
                Command::Type { text: "x".into() },
            );
            assert_eq!(reply.error, None, "{reply:?}");
            let reply = asked(&mut runtime, &tx, &mut terminal, press("<A-Enter>"));
            assert_eq!(reply.error, None, "{reply:?}");
            assert_eq!(runtime.app.notes.len(), 1);
        }

        /// The person's `Ctrl+S` inside herdr still hands the notes to the
        /// agent, after the control channel's was refused.
        #[tokio::test]
        async fn the_persons_ctrl_s_still_hands_the_notes_to_herdr() {
            let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
            noted_on(&mut runtime.app);
            asked(&mut runtime, &tx, &mut terminal, press("<C-s>"));
            person_presses(&mut runtime.app, "<C-s>");
            assert_eq!(delivers(&runtime.app), 1);
            assert!(runtime.app.notes.is_empty());
        }

        /// A headless instance inside herdr refuses `Ctrl+S` before
        /// anything is held.
        #[tokio::test]
        async fn a_headless_instance_refuses_to_hand_the_notes_to_herdr() {
            let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
            runtime.hold_external();
            noted_on(&mut runtime.app);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("<C-s>"));
            assert!(refused(&reply), "{reply:?}");
            runtime.send_queued(Instant::now());
            assert!(runtime.held.is_empty(), "{:?}", runtime.held);
            assert_eq!(runtime.app.notes.len(), 1);
        }

        /// `g w` and its palette entry, as the control channel sends them.
        /// The `g` of `press "g w"` stands as any key before a refused one
        /// does, so it ends the status line, as a person's key would.
        #[derive(Debug, Clone, Copy)]
        enum Go {
            Keys,
            Palette,
        }

        /// Ask the control channel to go to the agent `how`; the reply to
        /// what was refused, or carried out.
        fn go_to_the_agent(
            runtime: &mut Runtime,
            tx: &mpsc::UnboundedSender<Asked>,
            terminal: &mut Terminal<TestBackend>,
            how: Go,
            before: impl FnOnce(&mut Runtime),
        ) -> Reply {
            let last = match how {
                Go::Keys => press("g w"),
                Go::Palette => Command::Run {
                    title: "Go to the agent working on this issue".into(),
                },
            };
            before(runtime);
            asked(runtime, tx, terminal, last)
        }

        /// The control channel shows no agent through herdr, a `show`
        /// command or a cmux dock: `g w` and its palette entry are refused,
        /// nothing is asked of herdr, run or docked, and the agents list is
        /// not read again;
        /// the palette's leaves the status line as it was.
        #[tokio::test]
        async fn the_control_channel_cannot_show_an_agent_through_herdr_or_a_show_command() {
            for route in ROUTES {
                for how in [Go::Keys, Go::Palette] {
                    let (mut runtime, tx, mut terminal) = shown_by(route);
                    let reply = go_to_the_agent(&mut runtime, &tx, &mut terminal, how, |runtime| {
                        runtime.app.outbox.requests.clear();
                        runtime.app.outbox.agents_changed = false;
                        runtime.app.set_status("Saved");
                    });
                    assert!(refused(&reply), "{route:?} {how:?}: {reply:?}");
                    assert_eq!(shows(&runtime.app), 0, "{route:?} {how:?}");
                    assert!(
                        runtime.app.outbox.requests.is_empty(),
                        "{route:?} {how:?}: {:?}",
                        runtime.app.outbox.requests
                    );
                    assert!(!runtime.app.outbox.agents_changed, "{route:?} {how:?}");
                    let status = match how {
                        Go::Keys => None,
                        Go::Palette => Some("Saved"),
                    };
                    assert_eq!(
                        runtime.app.view.status_message.as_deref(),
                        status,
                        "{route:?} {how:?}"
                    );
                }
            }
        }

        /// With no agent on the issue, `g w` from the control channel is
        /// refused all the same: it is not the control channel's to ask.
        #[tokio::test]
        async fn g_w_from_the_control_channel_is_refused_with_no_agent_on_the_issue() {
            for route in ROUTES {
                let (mut runtime, tx, mut terminal) = shown_by(route);
                runtime.app.set_agents(vec![]);
                runtime.app.set_cmux_agents(vec![]);
                runtime.app.outbox.agents_changed = false;
                let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
                assert!(refused(&reply), "{route:?}: {reply:?}");
                assert_eq!(runtime.app.view.status_message, None, "{route:?}");
                assert!(!runtime.app.outbox.agents_changed, "{route:?}");
            }
        }

        /// A headless instance refuses `g w` through herdr, a `show`
        /// command or a cmux dock before anything is held.
        #[tokio::test]
        async fn a_headless_instance_refuses_g_w_through_herdr_or_a_show_command() {
            for route in ROUTES {
                let (mut runtime, tx, mut terminal) = shown_by(route);
                runtime.hold_external();
                let reply = asked(&mut runtime, &tx, &mut terminal, press("gw"));
                assert!(refused(&reply), "{route:?}: {reply:?}");
                runtime.send_queued(Instant::now());
                assert!(runtime.held.is_empty(), "{route:?}: {:?}", runtime.held);
            }
        }

        /// The palette's `g w` refused during a launch restore leaves the
        /// restore where it was: nothing is asked of herdr or run, and the
        /// screen stays. (A `g` pressed first ends the restore as any key
        /// carried out does.)
        #[tokio::test]
        async fn a_refused_g_w_through_herdr_or_a_show_command_leaves_a_launch_restore() {
            for route in ROUTES {
                let (mut runtime, tx, mut terminal) = shown_by(route);
                restoring(&mut runtime);
                let at = (runtime.app.nav.dest, runtime.app.nav.screen);
                let reply = go_to_the_agent(&mut runtime, &tx, &mut terminal, Go::Palette, |_| {});
                assert!(refused(&reply), "{route:?}: {reply:?}");
                assert!(runtime.app.pending_restore().is_some(), "{route:?}");
                assert!(
                    runtime.app.outbox.requests.is_empty(),
                    "{route:?}: {:?}",
                    runtime.app.outbox.requests
                );
                assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), at);
            }
        }

        /// What a key leaves on screen and asks for, to compare two ways of
        /// getting there.
        fn outcome(app: &App) -> String {
            format!(
                "{:?}",
                (
                    &app.outbox.requests,
                    app.nav.dest,
                    app.nav.screen,
                    app.selected_index(),
                    &app.view.popup,
                    app.view.input_mode,
                    app.view.show_help,
                    app.view.sidebar.visible,
                    app.should_quit,
                )
            )
        }

        /// The person presses `keys`, in `tui press` notation.
        fn person_presses(app: &mut App, keys: &str) {
            for key in notation::parse(keys).unwrap() {
                event::handle(app, Event::Key(key));
            }
        }

        /// A chord the control channel begins is gone when its command ends:
        /// the person's next key is read on its own.
        #[tokio::test]
        async fn a_chord_the_control_channel_begins_ends_with_its_command() {
            let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("g"));
            assert_eq!(reply.error, None, "{reply:?}");
            assert_eq!(runtime.app.view.pending_chord, None);
            person_presses(&mut runtime.app, "w");
            assert_eq!(shows(&runtime.app), 0, "{:?}", runtime.app.outbox.requests);
        }

        /// A batch of the control channel may use a chord within itself.
        #[tokio::test]
        async fn a_control_batch_may_use_a_chord_within_itself() {
            let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
            asked(&mut runtime, &tx, &mut terminal, press("j"));
            assert_eq!(runtime.app.selected_index(), 1);
            let reply = asked(&mut runtime, &tx, &mut terminal, press("g g"));
            assert_eq!(reply.error, None, "{reply:?}");
            assert_eq!(runtime.app.selected_index(), 0);
            assert_eq!(runtime.app.view.pending_chord, None);
        }

        /// A chord the person began is not finished by a control command,
        /// carried out or refused, and is theirs again after it: their next
        /// key finishes it.
        #[tokio::test]
        async fn the_persons_chord_is_not_finished_by_a_control_command() {
            let (mut runtime, tx, mut terminal) = shown_by(Route::Herdr);
            person_presses(&mut runtime.app, "g");
            assert_eq!(runtime.app.view.pending_chord, Some('g'));
            let reply = asked(&mut runtime, &tx, &mut terminal, press("w"));
            assert_eq!(reply.error, None, "{reply:?}");
            assert_eq!(shows(&runtime.app), 0, "{:?}", runtime.app.outbox.requests);
            assert_eq!(runtime.app.view.pending_chord, Some('g'));
            let go = Command::Run {
                title: "Go to the agent working on this issue".into(),
            };
            let reply = asked(&mut runtime, &tx, &mut terminal, go);
            assert!(refused(&reply), "{reply:?}");
            assert_eq!(runtime.app.view.pending_chord, Some('g'));
            person_presses(&mut runtime.app, "w");
            assert_eq!(shows(&runtime.app), 1, "{:?}", runtime.app.outbox.requests);
        }

        /// For every key that begins a chord: the control channel pressing
        /// it alone, then the person pressing any bound key, acts as the
        /// person's key alone; and the person pressing it, then the control
        /// channel pressing any bound key, acts as the control channel's key
        /// alone, the person's chord kept for them.
        #[tokio::test]
        async fn no_chord_is_finished_across_the_person_and_the_control_channel() {
            let mut runtime = runtime_on(app_with_issues());
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            let fresh = || {
                let mut app = app_by(Route::Herdr);
                noted_on(&mut app);
                app
            };
            let singles: Vec<String> = bound_presses()
                .into_iter()
                .filter(|keys| !keys.contains(' '))
                .collect();
            let prefixes: Vec<&String> = singles
                .iter()
                .filter(|keys| {
                    let mut app = fresh();
                    person_presses(&mut app, keys);
                    app.view.pending_chord.is_some()
                })
                .collect();
            assert!(!prefixes.is_empty(), "no key begins a chord");
            let control = |runtime: &mut Runtime, keys: &str| {
                let (answer, _answered) = oneshot::channel();
                tx.send((press(keys), answer)).unwrap();
                assert!(runtime.serve_control());
                runtime.waiting.clear();
            };
            for prefix in &prefixes {
                for second in &singles {
                    runtime.app = fresh();
                    control(&mut runtime, prefix);
                    runtime.app.outbox.requests.clear();
                    person_presses(&mut runtime.app, second);
                    let across = outcome(&runtime.app);
                    let mut alone = fresh();
                    person_presses(&mut alone, second);
                    assert_eq!(
                        across,
                        outcome(&alone),
                        "the control channel's {prefix} then the person's {second}"
                    );

                    runtime.app = fresh();
                    person_presses(&mut runtime.app, prefix);
                    control(&mut runtime, second);
                    let across = outcome(&runtime.app);
                    let chord = runtime.app.view.pending_chord;
                    runtime.app = fresh();
                    control(&mut runtime, second);
                    assert_eq!(
                        across,
                        outcome(&runtime.app),
                        "the person's {prefix} then the control channel's {second}"
                    );
                    let mut theirs = fresh();
                    person_presses(&mut theirs, prefix);
                    assert_eq!(
                        chord, theirs.view.pending_chord,
                        "the person's {prefix} then the control channel's {second}"
                    );
                }
            }
        }

        /// The person's own `g w` still shows the agent through herdr, the
        /// `show` command or a cmux dock, after the control channel's was
        /// refused.
        #[tokio::test]
        async fn the_persons_g_w_still_shows_the_agent_through_herdr_or_a_show_command() {
            for route in ROUTES {
                let (mut runtime, tx, mut terminal) = shown_by(route);
                asked(&mut runtime, &tx, &mut terminal, press("gw"));
                for c in "gw".chars() {
                    event::handle(&mut runtime.app, Event::Key(notation::char_key(c)));
                }
                let expected = match route {
                    Route::Herdr => agent::Request::Focus {
                        pane: "w1:p1".into(),
                    },
                    Route::Show => agent::Request::Show(crate::core::entity::Show {
                        command: "dock".into(),
                        identifier: "ENG-42".into(),
                        pane: "w1:p1".into(),
                    }),
                    Route::Cmux => agent::Request::Dock(crate::core::entity::Dock {
                        cmux: runtime.app.cmux_place().unwrap(),
                        identifier: "ENG-42".into(),
                        surface: "surface:7".into(),
                        window: None,
                        docked: None,
                    }),
                };
                assert_eq!(
                    runtime.app.outbox.requests,
                    [Request::Agent(expected)],
                    "{route:?}"
                );
                assert!(runtime.app.outbox.agents_changed, "{route:?}");
            }
        }

        /// No binding (alone and after `g`) and no palette entry from the
        /// control channel asks herdr to focus an agent, runs the `show`
        /// command, docks a cmux agent, or hands the notes to an agent, even
        /// once the frames after it are drawn: with a herdr agent on the
        /// issue, with a `show` command set, and with a cmux agent and
        /// `terminal = "cmux"`, on the list and in the issue's detail, a
        /// note written.
        #[tokio::test]
        async fn no_control_command_reaches_an_agent_through_herdr_or_a_show_command() {
            let presses = bound_presses();
            let mut runtime = runtime_on(app_with_issues());
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
            for route in ROUTES {
                for detail in [false, true] {
                    let fresh = || {
                        let mut app = app_by(route);
                        noted_on(&mut app);
                        if detail {
                            app.open_issue_detail();
                            app.outbox.requests.clear();
                        }
                        app
                    };
                    let app = fresh();
                    let titles: Vec<&str> = crate::interface::tui::keys::commands(
                        crate::interface::tui::keys::context(&app),
                        app.reaches_agents(),
                    )
                    .into_iter()
                    .filter_map(|binding| binding.command.map(|command| command.title))
                    .collect();
                    assert!(
                        titles.contains(&"Go to the agent working on this issue"),
                        "{route:?} detail {detail}: {titles:?}"
                    );
                    let commands = titles
                        .iter()
                        .map(|title| Command::Run {
                            title: (*title).to_string(),
                        })
                        .chain(presses.iter().map(|keys| press(keys)));
                    for command in commands {
                        runtime.app = fresh();
                        runtime.waiting.clear();
                        runtime.touch();
                        draw_settled(&mut runtime, &mut terminal);
                        runtime.app.outbox.requests.clear();
                        let (answer, _answered) = oneshot::channel();
                        tx.send((command.clone(), answer)).unwrap();
                        assert!(runtime.serve_control());
                        draw_settled(&mut runtime, &mut terminal);
                        assert_eq!(
                            shows(&runtime.app),
                            0,
                            "{route:?} detail {detail} {command:?} showed an agent"
                        );
                        assert_eq!(
                            delivers(&runtime.app),
                            0,
                            "{route:?} detail {detail} {command:?} handed the notes to an agent"
                        );
                    }
                }
            }
        }
    }

    /// `g w` in a build without the embedded terminal says what the host
    /// commands say there.
    #[test]
    fn the_refusal_is_worded_as_the_host_commands_word_it() {
        assert_eq!(
            crate::core::usecase::Refusal::NoEmbeddedTerminal.to_string(),
            crate::infra::agent_host::NO_TERMINAL
        );
    }

    /// Against stub agents on real PTYs: `g w` through the runtime to the
    /// agent's terminal on screen, and back.
    #[cfg(all(unix, feature = "agent-terminal"))]
    mod panes {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use ratatui::style::Color;

        use super::*;
        use crate::core::entity::AgentStatus;
        use crate::infra::agent_host::support::{
            PATIENCE, Running, ask_until, start, start_beside, stuck_in_a_long_sequence,
        };
        use crate::interface::tui::app::PanePhase;

        fn ms(n: u64) -> Duration {
            Duration::from_millis(n)
        }

        /// A host on `sh -c script` for ENG-42, and a runtime watching it on
        /// a 200 by 40 terminal drawn once, ENG-42 under the cursor.
        async fn shown(name: &str, script: &str) -> (Running, Runtime, Terminal<TestBackend>) {
            on_screen(start(name, script)).await
        }

        /// A runtime watching `running`'s state directory on a 200 by 40
        /// terminal drawn once, settled until the host is listed.
        async fn on_screen(running: Running) -> (Running, Runtime, Terminal<TestBackend>) {
            let mut runtime = runtime_on(app_with_issues());
            runtime.watch_hosts(running.state_dir());
            let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
            runtime.draw(&mut terminal).unwrap();
            settle_until(&mut runtime, "the host being listed", |app| {
                app.hosted_on("ENG-42").is_some()
            })
            .await;
            runtime.draw(&mut terminal).unwrap();
            (running, runtime, terminal)
        }

        /// The terminal's last frame as text.
        fn text(terminal: &Terminal<TestBackend>) -> String {
            text_of(terminal.backend().buffer(), None).join("\n")
        }

        /// Pass after pass (send, settle, draw), 5 ms apart, until `done`
        /// holds of the runtime and the frame's text, or fail at the deadline.
        async fn until(
            runtime: &mut Runtime,
            terminal: &mut Terminal<TestBackend>,
            what: &str,
            done: impl Fn(&Runtime, &str) -> bool,
        ) {
            let deadline = Instant::now() + PATIENCE;
            loop {
                runtime.send_queued(Instant::now());
                runtime.settle(false, Instant::now());
                runtime.draw(terminal).unwrap();
                let shown = text(terminal);
                if done(runtime, &shown) {
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "{what} did not happen within {PATIENCE:?}; the status is {:?}, and the \
                     screen:\n{shown}",
                    runtime.app.view.status_message
                );
                tokio::time::sleep(ms(5)).await;
            }
        }

        fn phase(runtime: &Runtime) -> Option<PanePhase> {
            runtime.app.pane.as_ref().map(|pane| pane.phase.clone())
        }

        /// The leave key, as the terminal delivers it.
        fn leave(runtime: &mut Runtime) {
            let key = KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::CONTROL);
            event::handle(&mut runtime.app, Event::Key(key));
            runtime.touch();
        }

        /// `g w`, then passes until the pane is open and shows `shows`.
        async fn open(runtime: &mut Runtime, terminal: &mut Terminal<TestBackend>, shows: &str) {
            press(runtime, "gw");
            until(runtime, terminal, "the pane opening", |runtime, text| {
                phase(runtime) == Some(PanePhase::Open) && text.contains(shows)
            })
            .await;
        }

        /// The agent still runs: its host says it is not done.
        async fn runs_on(running: &Running) {
            ask_until(&running.socket, "the agent running on", |hello| {
                hello.status != AgentStatus::Done
            })
            .await;
        }

        /// `g w` on a hosted agent's issue opens its terminal beside the
        /// board, with the keys. The stub sets no title of its own, so the
        /// pane's title is the issue alone once it is open.
        #[tokio::test]
        async fn g_w_opens_the_pane_and_draws_the_agents_screen() {
            let (_running, mut runtime, mut terminal) = shown("rt-open", "printf hello; cat").await;
            press(&mut runtime, "gw");
            until(
                &mut runtime,
                &mut terminal,
                "the agent's screen",
                |_, text| text.contains("hello") && text.contains("\u{250c}ENG-42\u{2500}"),
            )
            .await;
            assert!(runtime.app.pane_has_keys());
        }

        /// A key typed with the pane holding the keys reaches the agent, and
        /// its echo comes back on screen.
        #[tokio::test]
        async fn a_key_typed_into_the_pane_comes_back_on_screen() {
            let (_running, mut runtime, mut terminal) = shown("rt-key", "printf hello; cat").await;
            open(&mut runtime, &mut terminal, "hello").await;
            press(&mut runtime, "x");
            until(&mut runtime, &mut terminal, "the echo", |_, text| {
                text.contains("hellox")
            })
            .await;
        }

        /// A block pasted with the pane holding the keys reaches an agent
        /// that asked for bracketed paste as one paste, between the markers.
        #[tokio::test]
        async fn a_pasted_block_comes_back_on_screen_as_one_paste() {
            let (_running, mut runtime, mut terminal) =
                shown("rt-paste", "printf '\\033[?2004hready'; cat -v").await;
            open(&mut runtime, &mut terminal, "ready").await;
            event::handle(&mut runtime.app, Event::Paste("a\nb".into()));
            runtime.touch();
            until(
                &mut runtime,
                &mut terminal,
                "the wrapped paste",
                |_, text| text.contains("^[[200~a") && text.contains("b^[[201~"),
            )
            .await;
        }

        /// The agent is attached at the size the pane is drawn at. The stub
        /// reads its size once a key comes, which is after the attach.
        #[tokio::test]
        async fn the_agent_is_attached_at_the_panes_size() {
            let (_running, mut runtime, mut terminal) =
                shown("rt-size", "read x; stty size; cat").await;
            open(&mut runtime, &mut terminal, "ENG-42").await;
            let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
            event::handle(&mut runtime.app, Event::Key(enter));
            runtime.touch();
            until(&mut runtime, &mut terminal, "the size", |_, text| {
                text.contains("38 86")
            })
            .await;
        }

        /// An agent that asks for the background colour hears the outer
        /// terminal's, once linear-tui has learned it. The stub asks once a
        /// key comes, which is after the attach, and `cat -v` shows the
        /// answer the host wrote to it, whole once canonical mode is off.
        #[tokio::test]
        async fn an_agent_hears_the_outer_terminals_colours() {
            let (_running, mut runtime, mut terminal) = shown(
                "rt-colours",
                "read x; stty -echo -icanon; printf '\\033]11;?\\007'; cat -v",
            )
            .await;
            runtime.set_outer_colours(crate::infra::terminal::OuterColours {
                fg: Some((1, 2, 3)),
                bg: Some((0x10, 0x20, 0xff)),
            });
            open(&mut runtime, &mut terminal, "ENG-42").await;
            let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
            event::handle(&mut runtime.app, Event::Key(enter));
            runtime.touch();
            until(&mut runtime, &mut terminal, "the answer", |_, text| {
                text.contains("]11;rgb:")
            })
            .await;
            let shown = text(&terminal);
            assert!(
                shown.contains("]11;rgb:1010/2020/ffff") || shown.contains("]11;rgb:10/20/ff"),
                "{shown}"
            );
        }

        /// A terminal resized resizes the agent to the pane's new inside.
        #[tokio::test]
        async fn a_resized_terminal_resizes_the_agent() {
            let (_running, mut runtime, mut terminal) = shown("rt-resize", "cat").await;
            open(&mut runtime, &mut terminal, "ENG-42").await;
            terminal.backend_mut().resize(160, 30);
            event::handle(&mut runtime.app, Event::Resize(160, 30));
            runtime.touch();
            // The content area is 134 wide: a pane of 67, less its border,
            // and 29 rows less the title.
            until(
                &mut runtime,
                &mut terminal,
                "the agent's new size",
                |runtime, _| {
                    runtime
                        .app
                        .pane
                        .as_ref()
                        .is_some_and(|pane| (pane.screen.cols, pane.screen.rows) == (66, 28))
                },
            )
            .await;
        }

        /// An attach the host holds back for its full wait shows the pane as
        /// opening at once, and every pass of the loop goes on meanwhile.
        #[tokio::test]
        async fn an_attach_that_takes_the_hosts_full_wait_does_not_stall_the_loop() {
            let stuck = stuck_in_a_long_sequence("rt-stall").await;
            let (running, mut runtime, mut terminal) = on_screen(stuck).await;
            press(&mut runtime, "gw");
            let sent = Instant::now();
            runtime.send_queued(Instant::now());
            assert!(sent.elapsed() < ms(500), "{:?}", sent.elapsed());
            assert_eq!(phase(&runtime), Some(PanePhase::Opening));
            runtime.draw(&mut terminal).unwrap();
            assert!(text(&terminal).contains("ENG-42 \u{b7} opening"));

            let before = (runtime.app.nav.dest, runtime.app.nav.screen);
            // 1.2 s from `g w`, which leaves about 0.8 s before the host's
            // 2 s wait would end in a refusal.
            let window = sent + ms(1200);
            let mut pressed = false;
            while Instant::now() < window {
                let pass = Instant::now();
                runtime.send_queued(Instant::now());
                runtime.settle(false, Instant::now());
                runtime.draw(&mut terminal).unwrap();
                assert!(pass.elapsed() < ms(500), "a pass took {:?}", pass.elapsed());
                if !pressed {
                    press(&mut runtime, "x");
                    pressed = true;
                    assert!(runtime.app.outbox.pane.is_empty());
                    assert!(runtime.app.outbox.requests.is_empty());
                    assert_eq!((runtime.app.nav.dest, runtime.app.nav.screen), before);
                    assert!(!runtime.app.should_quit);
                }
                tokio::time::sleep(ms(5)).await;
            }
            assert_eq!(phase(&runtime), Some(PanePhase::Opening));
            running.release();
            until(
                &mut runtime,
                &mut terminal,
                "the attach",
                |runtime, text| phase(runtime) == Some(PanePhase::Open) && text.contains("ended"),
            )
            .await;
        }

        /// An attach the host refuses closes the pane, says why in the
        /// host's words, and leaves the agent running.
        #[tokio::test]
        async fn a_refused_attach_closes_the_pane_and_says_why() {
            let stuck = stuck_in_a_long_sequence("rt-refuse").await;
            let (running, mut runtime, mut terminal) = on_screen(stuck).await;
            press(&mut runtime, "gw");
            until(&mut runtime, &mut terminal, "the refusal", |runtime, _| {
                runtime.app.pane.is_none()
            })
            .await;
            let status = runtime.app.view.status_message.clone().unwrap_or_default();
            assert!(
                status.starts_with("ENG-42 could not be shown: ")
                    && status.contains("inside one escape sequence"),
                "{status}"
            );
            assert!(runtime.pane.is_none());
            runs_on(&running).await;
        }

        /// `g w` on the issue the pane shows closes the pane; the agent runs
        /// on.
        #[tokio::test]
        async fn g_w_again_closes_the_pane_and_the_agent_runs_on() {
            let (running, mut runtime, mut terminal) = shown("rt-close", "printf hello; cat").await;
            open(&mut runtime, &mut terminal, "hello").await;
            leave(&mut runtime);
            press(&mut runtime, "gw");
            runtime.send_queued(Instant::now());
            assert!(runtime.app.pane.is_none());
            assert!(runtime.pane.is_none());
            runs_on(&running).await;
        }

        /// `g w` on another hosted issue shows its agent in place of the
        /// one shown.
        #[tokio::test]
        async fn g_w_on_another_issue_swaps_the_pane() {
            let (running, mut runtime, mut terminal) = shown("rt-swap", "printf hello; cat").await;
            let _other = start_beside(&running, "ENG-51", "printf other; cat");
            runtime.app.outbox.agents_changed = true;
            settle_until(&mut runtime, "ENG-51 being listed", |app| {
                app.hosted_on("ENG-51").is_some()
            })
            .await;
            open(&mut runtime, &mut terminal, "hello").await;
            leave(&mut runtime);
            press(&mut runtime, "jgw");
            until(
                &mut runtime,
                &mut terminal,
                "ENG-51's screen",
                |runtime, text| {
                    runtime.app.pane.as_ref().is_some_and(|pane| {
                        pane.identifier == "ENG-51" && pane.phase == PanePhase::Open
                    }) && text.contains("other")
                        && !text.contains("hello")
                },
            )
            .await;
            assert!(runtime.pane.is_some());
        }

        /// A host that is stopped leaves its last screen in the pane, which
        /// says how it ended, and `g w` closes it. The stop ends the agent,
        /// so the pane ends as exited or, when the host closes the connection
        /// before it tells the exit, as gone: which comes first differs by
        /// platform, and both are right.
        #[tokio::test]
        async fn a_host_that_is_stopped_leaves_the_last_screen_and_says_how() {
            let (running, mut runtime, mut terminal) = shown("rt-gone", "printf hello; cat").await;
            open(&mut runtime, &mut terminal, "hello").await;
            drop(running);
            until(&mut runtime, &mut terminal, "the end", |runtime, _| {
                matches!(phase(runtime), Some(PanePhase::Exited | PanePhase::Lost(_)))
            })
            .await;
            runtime.draw(&mut terminal).unwrap();
            let shown = text(&terminal);
            assert!(shown.contains("hello"), "{shown}");
            assert!(!runtime.app.pane_has_keys());
            match phase(&runtime) {
                Some(PanePhase::Lost(reason)) => {
                    assert!(shown.contains("\u{b7} gone"), "{shown}");
                    assert!(!reason.is_empty());
                    assert!(
                        runtime
                            .app
                            .view
                            .status_message
                            .as_deref()
                            .is_some_and(|status| status
                                .strip_prefix("ENG-42: ")
                                .is_some_and(|rest| !rest.is_empty())),
                        "{:?}",
                        runtime.app.view.status_message
                    );
                    assert!(runtime.pane.is_none());
                }
                Some(PanePhase::Exited) => {
                    assert!(shown.contains("\u{b7} exited"), "{shown}");
                }
                other => panic!("the pane ended as {other:?}"),
            }
            // The keys that ended the pane were guarded; past the guard, `g w` closes it.
            runtime.app.pane_guard = None;
            press(&mut runtime, "gw");
            runtime.send_queued(Instant::now());
            assert!(runtime.app.pane.is_none());
            assert!(runtime.pane.is_none());
        }

        /// A workspace switch closes the pane, as the new session has none;
        /// the agent runs on.
        #[tokio::test]
        async fn a_workspace_switch_closes_the_pane_and_the_agent_runs_on() {
            let (running, mut runtime, mut terminal) =
                shown("rt-switch", "printf hello; cat").await;
            open(&mut runtime, &mut terminal, "hello").await;
            runtime.restart(
                app_with_issues(),
                LinearClient::with_header("unused".into()),
            );
            assert!(runtime.pane.is_none());
            assert!(runtime.app.pane.is_none());
            runs_on(&running).await;
        }

        /// An agent that never stops printing does not hold up the answer
        /// to a command on the control channel.
        #[tokio::test]
        async fn a_busy_pane_does_not_hold_up_a_control_reply() {
            let (_running, mut runtime, mut terminal) = shown("rt-busy", "yes").await;
            open(&mut runtime, &mut terminal, "ENG-42").await;
            // A screen from `yes` waits to be drawn, and yet the runtime is
            // settled: only `dirty` counts toward a control reply.
            runtime.draw(&mut terminal).unwrap();
            let deadline = Instant::now() + PATIENCE;
            loop {
                runtime.settle(false, Instant::now());
                if runtime.will_draw() {
                    break;
                }
                assert!(Instant::now() < deadline, "no screen came from `yes`");
                tokio::time::sleep(ms(5)).await;
            }
            assert!(runtime.will_draw() && runtime.settled());
            let (tx, rx) = mpsc::unbounded_channel();
            runtime.accept_control(rx);
            let (answer, mut answered) = oneshot::channel();
            tx.send((Command::Screen, answer)).unwrap();
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                runtime.send_queued(Instant::now());
                runtime.draw(&mut terminal).unwrap();
                runtime.answer_waiting(Instant::now());
                if let Ok(reply) = answered.try_recv() {
                    assert!(reply.screen.is_some(), "{reply:?}");
                    return;
                }
                assert!(Instant::now() < deadline, "no reply within a second");
                let moved = runtime.receive() | runtime.serve_control();
                runtime.settle(moved, Instant::now());
                tokio::time::sleep(ms(5)).await;
            }
        }

        /// A swap refused because the terminal is too small tried nothing:
        /// the pane open stays as it was, view and engine both, and only the
        /// status says why.
        #[tokio::test]
        async fn a_swap_refused_for_size_leaves_the_open_pane_as_it_was() {
            let (running, mut runtime, mut terminal) =
                shown("rt-small-swap", "printf hello; cat").await;
            let _other = start_beside(&running, "ENG-51", "printf other; cat");
            runtime.app.outbox.agents_changed = true;
            settle_until(&mut runtime, "ENG-51 being listed", |app| {
                app.hosted_on("ENG-51").is_some()
            })
            .await;
            open(&mut runtime, &mut terminal, "hello").await;
            leave(&mut runtime);
            terminal.backend_mut().resize(10, 4);
            event::handle(&mut runtime.app, Event::Resize(10, 4));
            runtime.touch();
            runtime.draw(&mut terminal).unwrap();
            press(&mut runtime, "jgw");
            assert_eq!(
                runtime.app.outbox.requests,
                [Request::Agent(agent::Request::OpenPane {
                    identifier: "ENG-51".into()
                })]
            );
            runtime.send_queued(Instant::now());
            assert_eq!(
                runtime.app.view.status_message.as_deref(),
                Some("The terminal is too small to show an agent")
            );
            assert!(runtime.app.pane.as_ref().is_some_and(|pane| {
                pane.identifier == "ENG-42" && pane.phase == PanePhase::Open
            }));
            assert!(runtime.pane.is_some());

            terminal.backend_mut().resize(200, 40);
            event::handle(&mut runtime.app, Event::Resize(200, 40));
            runtime.touch();
            runtime.draw(&mut terminal).unwrap();
            leave(&mut runtime);
            press(&mut runtime, "x");
            until(&mut runtime, &mut terminal, "the echo", |_, text| {
                text.contains("hellox")
            })
            .await;
        }

        /// With no pane open, an open refused because the terminal is too
        /// small opens nothing.
        #[tokio::test]
        async fn an_open_refused_for_size_opens_nothing() {
            let (_running, mut runtime, mut terminal) = shown("rt-small-open", "cat").await;
            terminal.backend_mut().resize(10, 4);
            event::handle(&mut runtime.app, Event::Resize(10, 4));
            runtime.touch();
            runtime.draw(&mut terminal).unwrap();
            press(&mut runtime, "gw");
            runtime.send_queued(Instant::now());
            assert_eq!(
                runtime.app.view.status_message.as_deref(),
                Some("The terminal is too small to show an agent")
            );
            assert!(runtime.app.pane.is_none());
            assert!(runtime.pane.is_none());
        }

        /// Known bytes fed to a terminal come out painted with their colours:
        /// through the reader (infra) and the painter (interface) both.
        #[test]
        fn a_terminal_fed_known_bytes_is_painted_with_its_colours() {
            let mut term = ghostty_vt::Terminal::new(ghostty_vt::terminal::Options {
                cols: 10,
                rows: 2,
                max_scrollback: crate::infra::agent_host::SCROLLBACK,
            })
            .unwrap();
            term.vt_write(b"\x1b[31mA\x1b[38;2;1;2;3mB\x1b[0mC");
            let screen = crate::infra::agent_host::pane::Reader::new()
                .unwrap()
                .read(&term)
                .unwrap();
            let area = Rect::new(0, 0, 10, 2);
            let mut buf = Buffer::empty(area);
            ui::pane::paint(&screen, area, &mut buf);
            let painted: Vec<(&str, Color)> = (0..3)
                .map(|x| (buf[(x, 0)].symbol(), buf[(x, 0)].fg))
                .collect();
            assert_eq!(
                painted,
                [
                    ("A", Color::Indexed(1)),
                    ("B", Color::Rgb(1, 2, 3)),
                    ("C", Color::Reset)
                ]
            );
        }

        // Reading back, the wheel and the notes, end to end.

        /// The pane's last screen, as text, one line per row.
        fn pane_text(runtime: &Runtime) -> String {
            let Some(pane) = runtime.app.pane.as_ref() else {
                return String::new();
            };
            let screen = &pane.screen;
            (0..screen.rows)
                .map(|y| {
                    let line: String = (0..screen.cols)
                        .filter_map(|x| screen.cell(x, y))
                        .map(|cell| match cell.text.as_str() {
                            "" => " ",
                            text => text,
                        })
                        .collect();
                    line.trim_end().to_owned()
                })
                .collect::<Vec<_>>()
                .join("\n")
        }

        /// How far back the pane's view is.
        fn back(runtime: &Runtime) -> usize {
            runtime
                .app
                .pane
                .as_ref()
                .map_or(0, |pane| pane.screen.scrolled_back)
        }

        /// The frame's first row, where the pane's title is.
        fn title_row(text: &str) -> &str {
            text.lines().next().unwrap_or_default()
        }

        /// `Shift+PageUp` or `Shift+PageDown`, as the terminal delivers it.
        fn page(runtime: &mut Runtime, up: bool) {
            let code = if up {
                KeyCode::PageUp
            } else {
                KeyCode::PageDown
            };
            event::handle(
                &mut runtime.app,
                Event::Key(KeyEvent::new(code, KeyModifiers::SHIFT)),
            );
            runtime.touch();
        }

        /// A turn of the wheel up over the middle of the pane, as the
        /// terminal delivers it.
        fn wheel_up_over_the_pane(runtime: &mut Runtime) {
            let inner = runtime.app.frame.pane_inner;
            let mouse = crossterm::event::MouseEvent {
                kind: crossterm::event::MouseEventKind::ScrollUp,
                column: inner.x + inner.width / 2,
                row: inner.y + inner.height / 2,
                modifiers: KeyModifiers::NONE,
            };
            event::handle(&mut runtime.app, Event::Mouse(mouse));
            runtime.touch();
        }

        /// A note on the view, `look`, written by the person at the keyboard.
        fn noted(runtime: &mut Runtime) {
            runtime.app.start_note_on_view();
            for c in "look".chars() {
                runtime.app.view.note.insert(c);
            }
            runtime.app.submit_note();
            assert_eq!(runtime.app.notes.len(), 1);
        }

        /// `Ctrl+S`, as the terminal delivers it.
        fn ctrl_s(runtime: &mut Runtime) {
            let key = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
            event::handle(&mut runtime.app, Event::Key(key));
            runtime.touch();
        }

        /// Shift+PageUp reads back what the agent printed, and the title
        /// says the view is back from the bottom. The pane is 38 rows high,
        /// so a page up from the bottom (`200`) shows `126` to `163`.
        #[tokio::test]
        async fn shift_page_up_reads_back_what_the_agent_printed() {
            let (_running, mut runtime, mut terminal) = shown("rt-sb-a", "seq 1 200; cat").await;
            open(&mut runtime, &mut terminal, "200").await;
            page(&mut runtime, true);
            until(
                &mut runtime,
                &mut terminal,
                "a page back",
                |runtime, text| {
                    let shown = pane_text(runtime);
                    shown.lines().any(|line| line == "150")
                        && !shown.lines().any(|line| line == "200")
                        && title_row(text).contains("lines back")
                },
            )
            .await;
        }

        /// While the person reads back, the agent's output does not move the
        /// view: it stays where it was put, and the count in the title grows.
        /// The stub prints one line for each step file the test makes, so
        /// every line is waited for, not timed.
        #[tokio::test]
        async fn reading_back_stays_put_while_the_agent_prints() {
            let (running, mut runtime, mut terminal) = shown(
                "rt-sb-b",
                "seq 1 200; n=0; while :; do if [ -e step$n ]; then echo tick$n; \
                 n=$((n+1)); else sleep 0.01; fi; done",
            )
            .await;
            open(&mut runtime, &mut terminal, "200").await;
            page(&mut runtime, true);
            until(&mut runtime, &mut terminal, "a page back", |runtime, _| {
                back(runtime) > 0
            })
            .await;
            let read = pane_text(&runtime);
            let first = back(&runtime);
            for step in 0..5 {
                std::fs::write(running.scratch.join(format!("step{step}")), b"").unwrap();
                let lines = first + step + 1;
                until(
                    &mut runtime,
                    &mut terminal,
                    "the next line",
                    |runtime, text| {
                        assert_eq!(pane_text(runtime), read, "the view moved");
                        back(runtime) == lines
                            && title_row(text).contains(&format!("{lines} lines back"))
                    },
                )
                .await;
            }
        }

        /// A key typed after reading back shows the bottom again.
        #[tokio::test]
        async fn a_key_after_reading_back_shows_the_bottom() {
            let (_running, mut runtime, mut terminal) = shown("rt-sb-c", "seq 1 200; cat").await;
            open(&mut runtime, &mut terminal, "200").await;
            page(&mut runtime, true);
            until(&mut runtime, &mut terminal, "a page back", |_, text| {
                title_row(text).contains("lines back")
            })
            .await;
            press(&mut runtime, "x");
            until(
                &mut runtime,
                &mut terminal,
                "x at the bottom",
                |runtime, text| {
                    back(runtime) == 0
                        && pane_text(runtime).lines().any(|line| line == "x")
                        && !title_row(text).contains("lines back")
                },
            )
            .await;
        }

        /// The wheel over the pane reads back, and the board's cursor stays.
        #[tokio::test]
        async fn the_wheel_over_the_pane_reads_back() {
            let (_running, mut runtime, mut terminal) = shown("rt-sb-d", "seq 1 200; cat").await;
            open(&mut runtime, &mut terminal, "200").await;
            leave(&mut runtime);
            let selected = runtime.app.selected_index();
            wheel_up_over_the_pane(&mut runtime);
            until(&mut runtime, &mut terminal, "three rows back", |_, text| {
                title_row(text).contains("3 lines back")
            })
            .await;
            assert_eq!(runtime.app.selected_index(), selected);
        }

        /// The wheel reaches an agent that tracks the mouse.
        #[tokio::test]
        async fn the_wheel_reaches_an_agent_that_tracks_the_mouse() {
            let (_running, mut runtime, mut terminal) =
                shown("rt-sb-e", "printf '\\033[?1000h\\033[?1006hready'; cat -v").await;
            open(&mut runtime, &mut terminal, "ready").await;
            wheel_up_over_the_pane(&mut runtime);
            until(&mut runtime, &mut terminal, "the wheel", |runtime, _| {
                pane_text(runtime).contains("^[[<64;")
            })
            .await;
        }

        /// Ctrl+S with the board focused pastes the notes into the agent,
        /// between the markers, and submits nothing.
        #[tokio::test]
        async fn ctrl_s_pastes_the_notes_into_the_pane_unsubmitted() {
            let (_running, mut runtime, mut terminal) =
                shown("rt-sb-f", "printf '\\033[?2004hready'; cat -v").await;
            open(&mut runtime, &mut terminal, "ready").await;
            leave(&mut runtime);
            noted(&mut runtime);
            ctrl_s(&mut runtime);
            until(
                &mut runtime,
                &mut terminal,
                "the pasted notes",
                |runtime, _| {
                    let shown = pane_text(runtime);
                    shown.contains("^[[200~") && shown.contains("look") && shown.contains("^[[201~")
                },
            )
            .await;
            assert!(runtime.app.notes.is_empty());
            assert!(runtime.app.pane_has_keys());
        }

        /// Ctrl+S to an agent that does not take a paste whole sends it
        /// nothing, says why, and keeps the note. A key typed after it puts
        /// the two in order at the host.
        #[tokio::test]
        async fn ctrl_s_to_an_agent_that_does_not_take_a_paste_whole_sends_nothing() {
            let (running, mut runtime, mut terminal) =
                shown("rt-sb-g", "printf 'ready'; cat -v").await;
            open(&mut runtime, &mut terminal, "ready").await;
            leave(&mut runtime);
            noted(&mut runtime);
            let inputs = running.inputs();
            ctrl_s(&mut runtime);
            assert_eq!(
                runtime.app.view.status_message.as_deref(),
                Some(
                    "ENG-42's agent does not take a paste whole, so the notes were not sent: \
                     their lines would be submitted one by one"
                )
            );
            assert_eq!(runtime.app.notes.len(), 1);
            leave(&mut runtime);
            press(&mut runtime, "x");
            until(&mut runtime, &mut terminal, "x", |runtime, _| {
                pane_text(runtime).contains("readyx")
            })
            .await;
            assert_eq!(running.inputs(), inputs + 1);
        }

        /// Ctrl+S then `g w` before the next pass: the notes are pasted and
        /// said so, or they come back and are on the clipboard. Never lost.
        #[tokio::test]
        async fn ctrl_s_then_closing_at_once_loses_no_notes() {
            let (_running, mut runtime, mut terminal) =
                shown("rt-sb-i", "printf '\\033[?2004hready'; cat -v").await;
            open(&mut runtime, &mut terminal, "ready").await;
            leave(&mut runtime);
            noted(&mut runtime);
            ctrl_s(&mut runtime);
            leave(&mut runtime);
            press(&mut runtime, "gw");
            until(
                &mut runtime,
                &mut terminal,
                "the notes answered",
                |runtime, _| runtime.app.notes_pasting.is_none(),
            )
            .await;
            assert!(runtime.pane.is_none());
            let status = runtime.app.view.status_message.clone().unwrap_or_default();
            if status.starts_with("Notes pasted") {
                assert!(runtime.app.notes.is_empty());
            } else {
                assert!(status.contains("on the clipboard"), "{status}");
                assert_eq!(runtime.app.notes.len(), 1);
                assert!(runtime.app.outbox.clipboard.is_some());
            }
        }

        /// The row beside the pane turns `Blocked` as soon as the agent in
        /// the pane rings, from the pane, not the watcher: the watcher is
        /// stopped before the bell.
        #[tokio::test]
        async fn the_row_beside_the_pane_turns_blocked_when_the_agent_rings() {
            let (_running, mut runtime, mut terminal) =
                shown("rt-sb-h", "printf ready; read x; printf '\\a'; cat").await;
            open(&mut runtime, &mut terminal, "ready").await;
            runtime.hosts = None;
            assert_ne!(
                runtime.app.agent_for("ENG-42").map(|a| a.status),
                Some(AgentStatus::Blocked)
            );
            let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
            event::handle(&mut runtime.app, Event::Key(enter));
            runtime.touch();
            until(
                &mut runtime,
                &mut terminal,
                "the row blocked",
                |runtime, _| {
                    runtime.app.agent_for("ENG-42").map(|a| a.status) == Some(AgentStatus::Blocked)
                },
            )
            .await;
        }

        /// The cost of one idle pass of the loop with a pane open on `cat`,
        /// which runs every 5 ms. Ignored by default, since a debug build's
        /// timings mean nothing. Run with `cargo test --release --features
        /// agent-terminal idle_pass -- --ignored --nocapture`.
        #[tokio::test]
        #[ignore = "timing run: cargo test --release --features agent-terminal idle_pass -- --ignored --nocapture"]
        async fn idle_pass_timings() {
            let (_running, mut runtime, mut terminal) = shown("rt-idle", "cat").await;
            open(&mut runtime, &mut terminal, "ENG-42").await;
            // Let the first screens land, so nothing arrives while timed.
            for _ in 0..20 {
                runtime.send_queued(Instant::now());
                runtime.settle(false, Instant::now());
                runtime.draw(&mut terminal).unwrap();
                tokio::time::sleep(ms(5)).await;
            }
            const PASSES: u32 = 2_000;
            let start = Instant::now();
            for _ in 0..PASSES {
                runtime.send_queued(Instant::now());
                runtime.settle(false, Instant::now());
                std::hint::black_box(runtime.will_draw());
            }
            let each = start.elapsed() / PASSES;
            println!("idle pass with a pane open on cat: {each:.1?}");
        }
    }
}
