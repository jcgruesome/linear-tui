//! The host: one process per hosted agent. It runs the agent on a PTY of its
//! own, feeds everything the agent prints to a terminal emulator it owns,
//! and serves clients over a Unix socket.
//!
//! The emulator's handles are `!Send`, so one thread owns the terminal for
//! its whole life: a current-thread tokio runtime runs the loop in
//! [`Host::run`]. Plain threads read the PTY, write to it, and wait for the
//! agent to exit; each client connection is a task. They all reach the loop
//! through channels.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use ghostty_vt::style::RgbColor;
use ghostty_vt::terminal::{Event as TermEvent, Options};
use ghostty_vt::{Terminal, snapshot};
use portable_pty::{CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, getuid, kill_process_group};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};

use super::files::{Agents, Claim};
use super::protocol::{
    ClientHello, Frame, HostHello, MAX_FRAME, PROTOCOL, Purpose, Rgb, read_frame, write_frame,
};
use super::state::StateTracker;
use super::{EMULATOR, SCROLLBACK};
use crate::core::entity::{AgentStatus, HostStart};

/// The size a PTY starts at, before anyone attaches.
const START_COLS: u16 = 100;
const START_ROWS: u16 = 30;

/// How long a host keeps the last screen after its agent exits.
const LINGER: Duration = Duration::from_secs(10 * 60);
/// How long a stopped agent has between the hang-up and the kill.
const KILL_AFTER: Duration = Duration::from_secs(5);
/// How many frames a client may fall behind before it is dropped.
const CLIENT_QUEUE: usize = 1024;

/// The most the PTY is read at once; well under `MAX_FRAME`, so no `Output`
/// frame can exceed it.
const READ_CHUNK: usize = 64 * 1024;
/// Chunks the reader may get ahead of the loop before it waits for it.
const AGENT_BACKLOG: usize = 64;
/// Requests from clients the loop may have waiting.
const REQUEST_BACKLOG: usize = 256;
/// The unfinished escape sequence or character a snapshot can carry.
const CONTINUATION_MAX: usize = 64;
/// How long the listener pauses after a failed accept, so a persistent
/// failure (out of file descriptors) does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Held while a PTY is opened and its agent started.
static PTY_OPENING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Colours the host answers colour queries with until a client gives the
/// outer terminal's: light text on a dark ground.
const DEFAULT_FG: RgbColor = RgbColor {
    r: 220,
    g: 220,
    b: 220,
};
const DEFAULT_BG: RgbColor = RgbColor {
    r: 16,
    g: 16,
    b: 20,
};

/// Variables of the outer terminal that the agent must not see.
const HIDDEN_ENV: [&str; 4] = ["TMUX", "TMUX_PANE", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"];

/// What a host runs and how.
pub struct HostConfig {
    pub state_dir: PathBuf,
    pub start: HostStart,
    /// How long the last screen is kept after the agent exits.
    pub linger: Duration,
    /// How long a stopped agent has between the hang-up and the kill.
    pub kill_after: Duration,
    /// How many frames a client may fall behind before it is dropped.
    pub client_queue: usize,
    /// The environment the agent starts from: the caller's.
    pub env: Vec<(OsString, OsString)>,
}

impl HostConfig {
    /// The spec's values, and the caller's environment.
    pub fn new(state_dir: PathBuf, start: HostStart) -> Self {
        Self {
            state_dir,
            start,
            linger: LINGER,
            kill_after: KILL_AFTER,
            client_queue: CLIENT_QUEUE,
            env: std::env::vars_os().collect(),
        }
    }
}

/// Claim the issue, start the command on a PTY, bind the socket, call
/// `ready(Ok(()))`, then serve until stopped or the linger ends. A claim
/// or a command that fails calls `ready(Err(reason))` and returns the error.
pub fn serve(config: HostConfig, ready: impl FnOnce(Result<(), String>)) -> Result<()> {
    match Host::start(config) {
        Ok((runtime, host)) => {
            ready(Ok(()));
            // The host returns, and drops its claim, before the runtime
            // drops the connections: a client that sees its connection
            // close knows the socket and lock are gone.
            runtime.block_on(host.run())
        }
        Err(error) => {
            ready(Err(format!("{error:#}")));
            Err(error)
        }
    }
}

/// The terminal the host keeps, as every host makes it.
fn new_terminal() -> Result<Terminal> {
    let mut term = Terminal::new(Options {
        cols: START_COLS,
        rows: START_ROWS,
        max_scrollback: SCROLLBACK,
    })
    .context("creating the agent's terminal")?;
    // So a snapshot taken inside an escape sequence or a character is whole.
    term.set_continuation_max_bytes(CONTINUATION_MAX)?;
    // Colour queries are answered only once default colours are set.
    term.set_default_fg_color(Some(DEFAULT_FG))?;
    term.set_default_bg_color(Some(DEFAULT_BG))?;
    // Size queries are answered only after the first resize.
    term.resize(START_COLS, START_ROWS, 0, 0)?;
    Ok(term)
}

/// What the PTY threads tell the loop.
enum FromAgent {
    Output(Vec<u8>),
    Exited(std::io::Result<ExitStatus>),
    WriteFailed(std::io::Error),
}

/// What client connections ask of the loop.
enum Request {
    Hello {
        hello: ClientHello,
        answer: oneshot::Sender<Answer>,
    },
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    Stop,
    Gone(u64),
}

/// The loop's answer to a hello.
enum Answer {
    Asked(HostHello),
    Refused(HostHello, String),
    Attached {
        hello: HostHello,
        client: u64,
        frames: mpsc::Receiver<Frame>,
        killed: oneshot::Receiver<()>,
    },
}

/// One turn of the loop's input.
enum Event {
    Agent(FromAgent),
    Request(Request),
    Tick,
}

/// Whether the loop goes on.
#[derive(PartialEq)]
enum Flow {
    Serve,
    End,
}

/// Where a stop has got to.
#[derive(Clone, Copy)]
enum Ending {
    Running,
    HungUp { kill_at: Instant },
    Killed { give_up_at: Instant },
}

/// An attached client, as the loop holds it.
struct Client {
    queue: mpsc::Sender<Frame>,
    /// Dropping it ends the client's connection task, even one stuck writing
    /// to a client that stopped reading.
    _kill: oneshot::Sender<()>,
}

/// The agent's PTY, from the loop's side.
struct Pty {
    master: Box<dyn MasterPty + Send>,
    /// To the writer thread; `None` once writing failed.
    input: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    /// The agent's process id, which names its process group: portable-pty
    /// makes the agent a session leader.
    group: Pid,
}

struct Host {
    start: HostStart,
    linger: Duration,
    kill_after: Duration,
    client_queue: usize,
    term: Terminal,
    tracker: StateTracker,
    pty: Pty,
    clients: BTreeMap<u64, Client>,
    next_client: u64,
    title: String,
    cols: u16,
    rows: u16,
    announced: AgentStatus,
    exited: bool,
    linger_until: Option<Instant>,
    ending: Ending,
    agent: mpsc::Receiver<FromAgent>,
    requests: mpsc::Receiver<Request>,
    /// Last, so it drops last: it removes the socket and the lock.
    _claim: Claim,
}

impl Host {
    /// Everything up to serving: the claim, the terminal, the socket, the
    /// agent. Nothing is started that a later failure here would leave behind.
    fn start(config: HostConfig) -> Result<(tokio::runtime::Runtime, Self)> {
        let HostConfig {
            state_dir,
            start,
            linger,
            kill_after,
            client_queue,
            env,
        } = config;
        ensure!(
            client_queue >= 2,
            "a client queue must hold at least the screen and the exit, not {client_queue}"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("starting the host's runtime")?;
        let _entered = runtime.enter();

        let agents = Agents::open(&state_dir)?;
        let identifier = &start.identifier;
        let claim = agents
            .claim(identifier)?
            .ok_or_else(|| anyhow!("{identifier} already has an agent running"))?;
        let term = new_terminal()?;
        // Bound before the agent starts, so a socket that cannot be bound
        // leaves no agent behind; a start that fails after it drops the
        // claim, which removes the socket.
        let listener = bind(&agents.socket(identifier)?)?;
        let (agent_tx, agent) = mpsc::channel(AGENT_BACKLOG);
        let pty = Pty::spawn(&start, &env, agent_tx)?;
        let (request_tx, requests) = mpsc::channel(REQUEST_BACKLOG);
        tokio::spawn(accept(listener, request_tx));

        let now = Instant::now();
        let tracker = StateTracker::new(now);
        let announced = tracker.status(now);
        let host = Self {
            start,
            linger,
            kill_after,
            client_queue,
            term,
            tracker,
            pty,
            clients: BTreeMap::new(),
            next_client: 0,
            title: String::new(),
            cols: START_COLS,
            rows: START_ROWS,
            announced,
            exited: false,
            linger_until: None,
            ending: Ending::Running,
            agent,
            requests,
            _claim: claim,
        };
        Ok((runtime, host))
    }

    async fn run(mut self) -> Result<()> {
        loop {
            let wake = self.next_wake(Instant::now());
            // The only await in the loop. Every handler below is a plain
            // function, so each event is handled whole in one turn: a chunk
            // of output reaches the terminal and every client's queue
            // together, and an attach takes its snapshot and registers its
            // queue with no chunk falling between them.
            let event = tokio::select! {
                Some(event) = self.agent.recv() => Event::Agent(event),
                Some(request) = self.requests.recv() => Event::Request(request),
                () = sleep_until(wake) => Event::Tick,
            };
            if self.handle(event, Instant::now())? == Flow::End {
                return Ok(());
            }
        }
    }

    fn handle(&mut self, event: Event, now: Instant) -> Result<Flow> {
        let mut flow = match event {
            Event::Agent(event) => self.on_agent(event, now)?,
            Event::Request(request) => self.on_request(request, now)?,
            Event::Tick => Flow::Serve,
        };
        if flow == Flow::Serve {
            flow = self.on_time(now)?;
        }
        self.announce(now);
        Ok(flow)
    }

    fn on_agent(&mut self, event: FromAgent, now: Instant) -> Result<Flow> {
        match event {
            FromAgent::Output(chunk) => {
                self.term.vt_write(&chunk);
                self.drain_terminal();
                self.tracker.output(now);
                self.broadcast(&Frame::Output(chunk));
                Ok(Flow::Serve)
            }
            FromAgent::Exited(status) => {
                let status = status.context("waiting for the agent")?;
                tracing::info!("{}'s agent exited: {status}", self.start.identifier);
                self.exited = true;
                self.tracker.exited();
                self.broadcast(&Frame::Exited);
                if matches!(self.ending, Ending::Running) {
                    self.linger_until = Some(now + self.linger);
                    Ok(Flow::Serve)
                } else {
                    Ok(Flow::End)
                }
            }
            FromAgent::WriteFailed(error) => {
                tracing::warn!(
                    "writing to {}'s agent failed, so it gets no more input: {error}",
                    self.start.identifier
                );
                self.pty.input = None;
                Ok(Flow::Serve)
            }
        }
    }

    fn on_request(&mut self, request: Request, now: Instant) -> Result<Flow> {
        match request {
            Request::Hello { hello, answer } => {
                let reply = self.greet(hello, now)?;
                // A client that left before its answer leaves no queue behind.
                if let Err(Answer::Attached { client, .. }) = answer.send(reply) {
                    self.clients.remove(&client);
                }
            }
            Request::Input(bytes) => {
                self.write_pty(bytes);
                self.tracker.input();
            }
            Request::Resize { cols, rows } => self.resize(cols, rows, now)?,
            Request::Stop => return self.stop(now),
            Request::Gone(client) => {
                self.clients.remove(&client);
            }
        }
        Ok(Flow::Serve)
    }

    fn greet(&mut self, hello: ClientHello, now: Instant) -> Result<Answer> {
        let Purpose::Attach { cols, rows, fg, bg } = hello.purpose else {
            return Ok(Answer::Asked(self.hello(now)));
        };
        if hello.protocol != PROTOCOL || hello.emulator != EMULATOR {
            let reason = format!(
                "{}'s agent runs on, but was started by another version of linear-tui: \
                 stop it and start it again to show it here",
                self.start.identifier
            );
            return Ok(Answer::Refused(self.hello(now), reason));
        }
        if cols == 0 || rows == 0 {
            let reason = format!("the agent cannot be shown at {cols} by {rows}");
            return Ok(Answer::Refused(self.hello(now), reason));
        }
        self.attach(cols, rows, fg, bg, now)
    }

    /// Take the attacher's size and colours, then its snapshot, then
    /// register its queue. All in one turn of the loop, with no await
    /// between snapshot and registration: the client's stream begins exactly
    /// where its snapshot ends.
    fn attach(
        &mut self,
        cols: u16,
        rows: u16,
        fg: Option<Rgb>,
        bg: Option<Rgb>,
        now: Instant,
    ) -> Result<Answer> {
        self.resize(cols, rows, now)?;
        if let Some(fg) = fg {
            self.term.set_default_fg_color(Some(rgb(fg)))?;
        }
        if let Some(bg) = bg {
            self.term.set_default_bg_color(Some(rgb(bg)))?;
        }
        let snapshot = match snapshot::encode(&self.term) {
            Ok(snapshot) => snapshot,
            // Inside a sequence longer than the continuation kept, the
            // parser's state cannot be copied until the sequence ends.
            Err(_) if !self.term.is_vt_ground()? => {
                let reason = format!(
                    "the agent is in the middle of an escape sequence longer than \
                     {CONTINUATION_MAX} bytes, which cannot be copied: attach again"
                );
                return Ok(Answer::Refused(self.hello(now), reason));
            }
            // The attach fails; the agent runs on.
            Err(error) => {
                let reason = format!("the agent's screen could not be copied: {error}");
                return Ok(Answer::Refused(self.hello(now), reason));
            }
        };
        // The frame is the tag plus the snapshot.
        if snapshot.len() + 1 > MAX_FRAME {
            let reason = format!(
                "the agent's screen is too large to send ({} bytes, the limit is {MAX_FRAME})",
                snapshot.len()
            );
            return Ok(Answer::Refused(self.hello(now), reason));
        }
        let (queue, frames) = mpsc::channel(self.client_queue);
        queue
            .try_send(Frame::Snapshot(snapshot.to_vec()))
            .expect("a new queue has room for the screen");
        if self.exited {
            queue
                .try_send(Frame::Exited)
                .expect("a new queue has room for the exit");
        }
        let (kill, killed) = oneshot::channel();
        let client = self.next_client;
        self.next_client += 1;
        self.clients.insert(client, Client { queue, _kill: kill });
        Ok(Answer::Attached {
            hello: self.hello(now),
            client,
            frames,
            killed,
        })
    }

    /// Resize PTY and terminal, and tell every attached client.
    fn resize(&mut self, cols: u16, rows: u16, now: Instant) -> Result<()> {
        if (cols, rows) == (self.cols, self.rows) {
            return Ok(());
        }
        self.pty
            .master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("resizing the agent's PTY")?;
        self.term
            .resize(cols, rows, 0, 0)
            .context("resizing the agent's terminal")?;
        (self.cols, self.rows) = (cols, rows);
        self.tracker.resized(now);
        // An in-band size report (mode 2048) goes back to the agent.
        self.drain_terminal();
        self.broadcast(&Frame::Size { cols, rows });
        Ok(())
    }

    /// Hang up the agent's process group; the kill follows in `on_time`.
    fn stop(&mut self, now: Instant) -> Result<Flow> {
        if self.exited {
            // Its process id may already name another process: signal nothing.
            return Ok(Flow::End);
        }
        if matches!(self.ending, Ending::Running) {
            tracing::info!("stopping {}'s agent", self.start.identifier);
            self.signal(Signal::HUP)?;
            self.ending = Ending::HungUp {
                kill_at: now + self.kill_after,
            };
        }
        Ok(Flow::Serve)
    }

    /// The linger's end, and the steps of a stop that come with time.
    fn on_time(&mut self, now: Instant) -> Result<Flow> {
        if self.linger_until.is_some_and(|until| now >= until) {
            return Ok(Flow::End);
        }
        match self.ending {
            Ending::HungUp { kill_at } if now >= kill_at => {
                tracing::info!("killing {}'s agent", self.start.identifier);
                self.signal(Signal::KILL)?;
                self.ending = Ending::Killed {
                    give_up_at: now + self.kill_after,
                };
            }
            Ending::Killed { give_up_at } if now >= give_up_at => {
                bail!(
                    "{}'s agent did not end within {:?} of being killed",
                    self.start.identifier,
                    self.kill_after
                );
            }
            _ => {}
        }
        Ok(Flow::Serve)
    }

    /// The next instant something changes by time alone.
    fn next_wake(&self, now: Instant) -> Option<Instant> {
        let ending = match self.ending {
            Ending::Running => None,
            Ending::HungUp { kill_at } => Some(kill_at),
            Ending::Killed { give_up_at } => Some(give_up_at),
        };
        [self.tracker.next_change(now), self.linger_until, ending]
            .into_iter()
            .flatten()
            .min()
    }

    fn signal(&self, signal: Signal) -> Result<()> {
        match kill_process_group(self.pty.group, signal) {
            // The group is gone already; its exit is on its way to the loop.
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(error) => Err(error).with_context(|| {
                format!("sending {signal:?} to {}'s agent", self.start.identifier)
            }),
        }
    }

    /// Act on what the terminal produced while it was fed or resized.
    fn drain_terminal(&mut self) {
        let events: Vec<TermEvent> = self.term.events().collect();
        for event in events {
            match event {
                TermEvent::PtyWrite(bytes) => self.write_pty(bytes),
                TermEvent::Bell | TermEvent::DesktopNotification { .. } => {
                    self.tracker.asked_for_user();
                }
                TermEvent::TitleChanged(title) => {
                    self.title.clone_from(&title);
                    self.broadcast(&Frame::Title(title));
                }
                // Nothing a client is told about.
                TermEvent::PwdChanged(_)
                | TermEvent::ClipboardWrite(_)
                | TermEvent::ProgressReport { .. }
                | TermEvent::RenderHold(_) => {}
            }
        }
    }

    fn write_pty(&mut self, bytes: Vec<u8>) {
        let Some(input) = &self.pty.input else {
            tracing::warn!(
                "{} bytes for {}'s agent dropped: it takes no more input",
                bytes.len(),
                self.start.identifier
            );
            return;
        };
        if input.send(bytes).is_err() {
            // The writer thread ended; it says why with `WriteFailed`.
            self.pty.input = None;
        }
    }

    /// Send the status to every client when it changed.
    fn announce(&mut self, now: Instant) {
        let status = self.tracker.status(now);
        if status != self.announced {
            self.announced = status;
            self.broadcast(&Frame::State(status));
        }
    }

    /// Queue `frame` to every attached client without waiting. A client
    /// whose queue is full has fallen behind and is dropped, which closes
    /// its connection; it can attach again for a fresh snapshot.
    fn broadcast(&mut self, frame: &Frame) {
        self.clients
            .retain(|client, entry| match entry.queue.try_send(frame.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    tracing::info!("client {client} fell behind and was dropped");
                    false
                }
                Err(TrySendError::Closed(_)) => false,
            });
    }

    fn hello(&self, now: Instant) -> HostHello {
        HostHello {
            protocol: PROTOCOL,
            emulator: EMULATOR.to_owned(),
            organization: self.start.organization.clone(),
            status: self.tracker.status(now),
            title: self.title.clone(),
            command: self.start.command.clone(),
            cwd: self.start.cwd.clone(),
            cols: self.cols,
            rows: self.rows,
        }
    }
}

fn rgb(Rgb(r, g, b): Rgb) -> RgbColor {
    RgbColor { r, g, b }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

impl Pty {
    /// Start the agent on a new PTY, with threads that read its output,
    /// write its input, and wait for its exit.
    fn spawn(
        start: &HostStart,
        env: &[(OsString, OsString)],
        events: mpsc::Sender<FromAgent>,
    ) -> Result<Self> {
        let command = agent_command(start, env)?;
        // `openpty` fails now and then when two threads of one process call
        // it at once (seen on macOS), and another agent's fork before this
        // PTY's descriptors are close-on-exec would leak them into that
        // agent. One host runs one agent, but tests run many hosts at once.
        let opening = PTY_OPENING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: START_ROWS,
                cols: START_COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("opening a PTY for the agent")?;
        let mut child = pair
            .slave
            .spawn_command(command)
            .with_context(|| format!("starting {}", start.command.join(" ")))?;
        // Only the agent holds the PTY's other side, so its output ends
        // when it and its children are gone.
        drop(pair.slave);
        drop(opening);
        let Some(group) = child
            .process_id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw)
        else {
            child
                .kill()
                .context("killing an agent with no process id")?;
            bail!("the agent started, but without a process id");
        };
        let pty = Self {
            master: pair.master,
            input: None,
            group,
        };
        let started = pty.start_threads(child, events);
        match started {
            Ok(input) => Ok(Self {
                input: Some(input),
                ..pty
            }),
            Err(error) => {
                if let Err(kill) = kill_process_group(group, Signal::KILL) {
                    tracing::warn!("killing an agent that could not be served: {kill}");
                }
                Err(error)
            }
        }
    }

    fn start_threads(
        &self,
        mut child: Box<dyn portable_pty::Child + Send + Sync>,
        events: mpsc::Sender<FromAgent>,
    ) -> Result<std::sync::mpsc::Sender<Vec<u8>>> {
        let mut reader = self
            .master
            .try_clone_reader()
            .context("reading the agent's PTY")?;
        let output = events.clone();
        std::thread::Builder::new()
            .name("agent-output".into())
            .spawn(move || {
                let mut buf = vec![0u8; READ_CHUNK];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(read) => {
                            if output
                                .blocking_send(FromAgent::Output(buf[..read].to_vec()))
                                .is_err()
                            {
                                break; // the loop has ended
                            }
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => {}
                        // A PTY whose other side has closed reports EIO.
                        Err(error) => {
                            tracing::debug!("the agent's output ended: {error}");
                            break;
                        }
                    }
                }
            })
            .context("starting the agent's output thread")?;

        let mut writer = self
            .master
            .take_writer()
            .context("writing the agent's PTY")?;
        let (input, inputs) = std::sync::mpsc::channel::<Vec<u8>>();
        let failed = events.clone();
        std::thread::Builder::new()
            .name("agent-input".into())
            .spawn(move || {
                for bytes in inputs {
                    if let Err(error) = writer.write_all(&bytes).and_then(|()| writer.flush()) {
                        // Nobody to tell once the loop has ended.
                        let _ = failed.blocking_send(FromAgent::WriteFailed(error));
                        return;
                    }
                }
            })
            .context("starting the agent's input thread")?;

        std::thread::Builder::new()
            .name("agent-exit".into())
            .spawn(move || {
                let status = child.wait();
                // Nobody to tell once the loop has ended.
                let _ = events.blocking_send(FromAgent::Exited(status));
            })
            .context("starting the agent's exit thread")?;
        Ok(input)
    }
}

/// The agent's command: in its directory, with the caller's environment
/// minus the outer terminal's variables, plus its own.
fn agent_command(start: &HostStart, env: &[(OsString, OsString)]) -> Result<CommandBuilder> {
    // portable-pty would start the agent in the home directory instead.
    if !start.cwd.is_dir() {
        bail!("{} is not a directory", start.cwd.display());
    }
    let (program, args) = start
        .command
        .split_first()
        .context("there is no command to start")?;
    let mut command = CommandBuilder::new(program);
    command.args(args);
    command.cwd(&start.cwd);
    command.env_clear();
    for (key, value) in env {
        if !HIDDEN_ENV.iter().any(|hidden| key.as_os_str() == *hidden) {
            command.env(key, value);
        }
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("LINEAR_TUI_ISSUE", &start.identifier);
    Ok(command)
}

/// Bind the socket, private to the user. Only the lock's holder gets here,
/// so a socket file already there was left by a host that died.
fn bind(socket: &Path) -> Result<UnixListener> {
    match fs::remove_file(socket) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("removing {}", socket.display()));
        }
    }
    let listener =
        UnixListener::bind(socket).with_context(|| format!("binding {}", socket.display()))?;
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("making {} private", socket.display()))?;
    Ok(listener)
}

/// Accept connections from this user, each served by a task of its own.
async fn accept(listener: UnixListener, requests: mpsc::Sender<Request>) {
    let me = getuid().as_raw();
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                tracing::warn!("accepting a client failed: {error}");
                tokio::time::sleep(ACCEPT_PAUSE).await;
                continue;
            }
        };
        match stream.peer_cred() {
            Ok(peer) if peer.uid() == me => {
                let requests = requests.clone();
                tokio::spawn(async move {
                    if let Err(error) = serve_client(stream, requests).await {
                        tracing::debug!("a client was dropped: {error:#}");
                    }
                });
            }
            Ok(peer) => tracing::warn!("refused a connection from user {}", peer.uid()),
            Err(error) => tracing::warn!("refused a connection of unknown user: {error}"),
        }
    }
}

/// One connection: its hello, then asking, a refusal, or the attached stream.
async fn serve_client(mut stream: UnixStream, requests: mpsc::Sender<Request>) -> Result<()> {
    let hello = match read_frame(&mut stream).await? {
        Frame::ClientHello(hello) => hello,
        other => bail!("a client began with {}", other.name()),
    };
    let (answer, answered) = oneshot::channel();
    requests
        .send(Request::Hello { hello, answer })
        .await
        .context("the host is ending")?;
    match answered.await.context("the host is ending")? {
        Answer::Asked(hello) => {
            write_frame(&mut stream, &Frame::HostHello(hello)).await?;
            // An asker may follow its hello with a stop. Anything else ends
            // the connection, and so does the asker closing it.
            match read_frame(&mut stream).await {
                Ok(Frame::Stop) => {
                    requests
                        .send(Request::Stop)
                        .await
                        .context("the host is ending")?;
                    // Held open until the host exits: the close tells the
                    // asker that the stop is done.
                    std::future::pending::<()>().await;
                    Ok(())
                }
                Ok(other) => bail!("an asker sent {}", other.name()),
                Err(_closed) => Ok(()),
            }
        }
        Answer::Refused(hello, reason) => {
            write_frame(&mut stream, &Frame::HostHello(hello)).await?;
            write_frame(&mut stream, &Frame::Refused(reason)).await
        }
        Answer::Attached {
            hello,
            client,
            frames,
            killed,
        } => {
            let (reader, writer) = stream.into_split();
            // Whichever ends first ends the connection; dropping the halves
            // closes it.
            let outcome = tokio::select! {
                outcome = read_client(reader, &requests) => outcome,
                outcome = write_client(writer, hello, frames) => outcome,
                _ = killed => Err(anyhow!("it fell behind")),
            };
            // Nobody to tell once the host is ending.
            let _ = requests.send(Request::Gone(client)).await;
            outcome
        }
    }
}

/// An attached client's frames, as requests to the loop.
async fn read_client(mut reader: OwnedReadHalf, requests: &mpsc::Sender<Request>) -> Result<()> {
    loop {
        let request = match read_frame(&mut reader).await? {
            Frame::Input(bytes) => Request::Input(bytes),
            Frame::Resize { cols, rows } => {
                ensure!(
                    cols > 0 && rows > 0,
                    "a client asked for a terminal of {cols} by {rows}"
                );
                Request::Resize { cols, rows }
            }
            Frame::Stop => Request::Stop,
            other => bail!("an attached client sent {}", other.name()),
        };
        requests.send(request).await.context("the host is ending")?;
    }
}

/// The hello, then the client's queue, as it fills.
async fn write_client(
    mut writer: OwnedWriteHalf,
    hello: HostHello,
    mut frames: mpsc::Receiver<Frame>,
) -> Result<()> {
    write_frame(&mut writer, &Frame::HostHello(hello)).await?;
    while let Some(frame) = frames.recv().await {
        write_frame(&mut writer, &frame).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
