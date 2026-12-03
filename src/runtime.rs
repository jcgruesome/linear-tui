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
use ratatui::buffer::Buffer;
use ratatui::{Terminal, backend::Backend};
use tokio::sync::{mpsc, oneshot};
use unicode_width::UnicodeWidthStr;

use crate::config::Config;
use crate::core::entity::{Hosted, Origin};
use crate::core::message::Message;
use crate::core::usecase::{Request, agent, favorite, issue, notes, project};
#[cfg(all(unix, feature = "agent-terminal"))]
use crate::infra::agent_host::HostWatch;
use crate::infra::agents::CommandWatch;
use crate::infra::disk::snapshot::{Recorder, timestamp_now};
use crate::infra::dispatch;
use crate::infra::herdr::AgentWatch;
use crate::infra::linear::client::LinearClient;
use crate::interface::control::{Asked, Command, Reply};
use crate::interface::control::{notation, screen};
use crate::interface::tui::app::App;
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
    /// The hosts linear-tui started, listed in the background; only once
    /// `watch_hosts` is called.
    #[cfg(all(unix, feature = "agent-terminal"))]
    hosts: Option<HostWatch>,
    /// The hosts the watcher last listed. It speaks only when its answer
    /// changes, so a new session is given them from here.
    hosted: Vec<Hosted>,
    last_tick: Instant,
    /// Whether the next [`Runtime::draw`] has anything new to show.
    dirty: bool,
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
            #[cfg(all(unix, feature = "agent-terminal"))]
            hosts: None,
            hosted: Vec::new(),
            last_tick: Instant::now(),
            dirty: true,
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
    /// workspace.
    pub fn restart(&mut self, mut app: App, client: LinearClient) {
        let (tx, rx) = mpsc::unbounded_channel();
        self.listed = command_watch(&app, &self.origin);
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
        self.hosts = Some(HostWatch::start(state_dir));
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
    /// tokio runtime, so the UI never blocks on the network.
    pub fn send_queued(&mut self, now: Instant) {
        if self.app.flush_palette_search(now) {
            self.dirty = true;
        }
        while let Some(req) = self.app.outbox.requests.pop_front() {
            self.app.outbox.inflight += 1;
            self.dirty = true;
            if self.hold_external
                && let Some((what, done)) = external(&req)
            {
                self.held.push(what);
                // Held, so nothing is under way: no `HandedOff` will answer.
                if matches!(req, Request::Agent(agent::Request::Launch(_))) {
                    self.app.handing_off = None;
                }
                let _ = self.tx.send(Message::Mutated(done));
                continue;
            }
            let client = Arc::clone(&self.client);
            let config_path = Arc::clone(&self.config_path);
            let tx = self.tx.clone();
            let per_page = self.app.items_per_page;
            tokio::spawn(async move {
                let msg = dispatch::execute_request(&client, req, per_page, &config_path).await;
                let _ = tx.send(msg);
            });
        }
    }

    /// Whether the next [`Runtime::draw`] will draw a frame.
    pub fn will_draw(&self) -> bool {
        self.dirty
    }

    /// Draw a frame if anything changed since the last one.
    pub fn draw<B>(&mut self, terminal: &mut Terminal<B>) -> Result<()>
    where
        B: Backend,
        B::Error: Send + Sync + 'static,
    {
        if !self.dirty {
            return Ok(());
        }
        let completed = terminal.draw(|f| ui::draw(f, &mut self.app, &mut self.cache))?;
        if self.control.is_some() {
            self.frame = text_of(completed.buffer);
            self.size = (completed.area.width, completed.area.height);
        }
        self.dirty = false;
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
        let agents_command = self.app.agents_command.clone();
        self.app.apply_config(&config);
        if self.app.agents_command != agents_command {
            self.listed = command_watch(&self.app, &self.origin);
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
    fn carry_out(&mut self, command: Command) -> Result<(), Reply> {
        match command {
            Command::Screen => {}
            Command::Press { keys } => {
                let keys = notation::parse(&keys).map_err(|e| Reply::error(e.to_string()))?;
                for key in keys {
                    event::handle(&mut self.app, Event::Key(key));
                }
            }
            Command::Type { text } => {
                for c in text.chars() {
                    event::handle(&mut self.app, Event::Key(notation::char_key(c)));
                }
            }
            Command::Run { title } => {
                self.app.cancel_restore();
                palette::run_command(&mut self.app, &title).map_err(Reply::error)?;
            }
            Command::Open { issue } => {
                let key = crate::interface::cli::issue_key(&issue)
                    .map_err(|e| Reply::error(e.to_string()))?;
                self.app.cancel_restore();
                self.app.open_issue_by_identifier(&key);
            }
            Command::Quit => {
                self.app.quit();
                return Err(Reply::done());
            }
        }
        Ok(())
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
    /// agents, and advance the spinner. `moved` says whether input or an
    /// answer was handled in this pass.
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

/// The watch on the user's own `agents` command, which lists the agents
/// outside herdr; none inside herdr, or with no command set.
fn command_watch(app: &App, origin: &Origin) -> Option<CommandWatch> {
    (!app.herdr)
        .then(|| app.agents_command.clone())
        .flatten()
        .map(|command| CommandWatch::start(command, origin.workspace.clone()))
}

/// For a request that acts outside linear-tui rather than on Linear: what
/// it would do, and the status line it ends with.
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
        Request::Notes(notes::Request::Deliver(handoff)) => {
            Some(("would hand the notes to herdr".into(), handoff.done()))
        }
        Request::Agent(agent::Request::Focus { pane }) => Some((
            format!("would bring herdr pane {pane} to the front"),
            "Switched to the agent",
        )),
        Request::Agent(agent::Request::Show(show)) => Some((
            format!(
                "would show the agent on {} with `{}`",
                show.identifier, show.command
            ),
            "Agent not moved: nobody is at the desktop",
        )),
        Request::Agent(agent::Request::Launch(launch)) => Some((
            format!(
                "would hand {} off with `{}`",
                launch.identifier, launch.command
            ),
            "Hand-off held: nobody is at the desktop",
        )),
        _ => None,
    }
}

/// A frame as text, one line per row, trailing blanks trimmed. A wide
/// character is one `char`, though it fills two cells.
fn text_of(buffer: &Buffer) -> Vec<String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::usecase::settings;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    #[test]
    fn a_frame_reads_as_text_with_wide_characters_whole() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 10, 2));
        buffer.set_string(0, 0, "天気 ok", ratatui::style::Style::default());
        buffer.set_string(0, 1, "row two", ratatui::style::Style::default());
        assert_eq!(text_of(&buffer), ["天気 ok", "row two"]);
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
            command: "run".into(),
            issue_id: "i1".into(),
            identifier: "ENG-42".into(),
            title: "t".into(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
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
        app.handing_off = Some("i1".into());
        app.request(Request::Agent(agent::Request::Launch(
            crate::core::entity::Launch {
                command: "run".into(),
                issue_id: "i1".into(),
                identifier: "ENG-42".into(),
                title: "t".into(),
                url: String::new(),
                branch: String::new(),
                prompt: String::new(),
                notes: 0,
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
}
