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
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::io::Errno;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, WaitIdStatus, kill_process_group, waitid,
};
use tokio::net::UnixListener;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};

use self::connection::{Answer, Request, accept};
use super::files::{Agents, Claim};
use super::protocol::{ClientHello, Frame, HostHello, MAX_FRAME, PROTOCOL, Purpose, Rgb};
use super::state::StateTracker;
use super::{EMULATOR, SCROLLBACK};
use crate::core::entity::{AgentStatus, HostStart};

/// The size a PTY starts at, before anyone attaches.
const START_COLS: u16 = 100;
const START_ROWS: u16 = 30;

/// How long a host keeps the last screen after its agent exits.
const LINGER: Duration = Duration::from_secs(10 * 60);
/// How long a stopped agent has between the hang-up and the kill.
pub(super) const KILL_AFTER: Duration = Duration::from_secs(5);
/// How many frames a client may fall behind before it is dropped.
const CLIENT_QUEUE: usize = 1024;

/// The most the PTY is read at once; well under `MAX_FRAME`, so no `Output`
/// frame can exceed it.
const READ_CHUNK: usize = 64 * 1024;
/// Chunks the reader may get ahead of the loop before it waits for it.
const AGENT_BACKLOG: usize = 64;
/// Requests from clients the loop may have waiting.
const REQUEST_BACKLOG: usize = 256;
/// The longest unfinished escape sequence or character a snapshot can
/// carry. The emulator keeps at most this many bytes of the sequence in
/// progress, and its write speed does not change with it (measured: 64 B to
/// 1 MiB alike), so it costs at most 64 KiB per host and per snapshot. An
/// attach inside a longer sequence waits for it to end.
const CONTINUATION_MAX: usize = 64 * 1024;
/// How long an attach may wait for a sequence too long to copy to end.
const ATTACH_WAIT: Duration = Duration::from_secs(2);
/// How long after the agent's exit its output may still arrive, when a
/// child of its own holds the PTY open, before clients are told it exited.
const EXIT_DRAIN: Duration = Duration::from_millis(500);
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

/// The largest terminal a client may ask for. Beyond it a client is in
/// error: its attach is refused, or it is dropped.
const MAX_COLS: u16 = 1000;
const MAX_ROWS: u16 = 500;

/// Whether a client may ask for a terminal of `cols` by `rows`.
fn size_allowed(cols: u16, rows: u16) -> bool {
    (1..=MAX_COLS).contains(&cols) && (1..=MAX_ROWS).contains(&rows)
}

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

/// The terminal the host keeps, as every host makes it, keeping
/// `continuation` bytes of an unfinished sequence (the host passes
/// `CONTINUATION_MAX`; tests pass less, to reach the limit cheaply).
fn new_terminal(continuation: usize) -> Result<Terminal> {
    let mut term = Terminal::new(Options {
        cols: START_COLS,
        rows: START_ROWS,
        max_scrollback: SCROLLBACK,
    })
    .context("creating the agent's terminal")?;
    // So a snapshot taken inside an escape sequence or a character is whole.
    term.set_continuation_max_bytes(continuation)?;
    // Colour queries are answered only once default colours are set.
    term.set_default_fg_color(Some(DEFAULT_FG))?;
    term.set_default_bg_color(Some(DEFAULT_BG))?;
    // Size queries are answered only after the first resize.
    term.resize(START_COLS, START_ROWS, 0, 0)?;
    Ok(term)
}

/// Whether a snapshot of `term` can carry its parser's state: not inside a
/// sequence longer than the continuation it keeps.
fn copyable(term: &Terminal) -> bool {
    term.continuation().is_ok()
}

/// What the PTY threads tell the loop.
enum FromAgent {
    Output(Vec<u8>),
    /// The PTY reached end of file: no output follows.
    OutputEnded,
    /// The agent exited; the words say how. It is not reaped yet.
    Exited(std::io::Result<String>),
    WriteFailed(std::io::Error),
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

/// When clients may be told the agent exited: once its output has ended,
/// or `EXIT_DRAIN` after its exit when a child of its own holds the PTY
/// open. So `Exited` never overtakes the agent's last output.
#[derive(Default)]
struct ExitGate {
    /// When the agent exited (it stays unreaped while the host runs).
    exited_at: Option<Instant>,
    /// Whether the PTY reached end of file.
    output_ended: bool,
}

impl ExitGate {
    fn due(&self, now: Instant) -> bool {
        self.exited_at
            .is_some_and(|at| self.output_ended || now >= at + EXIT_DRAIN)
    }

    /// When `due` turns true by time alone, if it will.
    fn wake(&self) -> Option<Instant> {
        self.exited_at
            .filter(|_| !self.output_ended)
            .map(|at| at + EXIT_DRAIN)
    }
}

/// A client's queue, as the loop holds it.
struct Client {
    queue: mpsc::Sender<Frame>,
    /// Sending on it ends the client's connection task, even one stuck
    /// writing to a client that stopped reading. Dropping it does not, so a
    /// refusal queued last is still written.
    kill: oneshot::Sender<()>,
}

/// An attacher that has had its hello and waits for a copyable screen. It
/// is sent nothing, and its size and colours wait too.
struct Pending {
    client: Client,
    cols: u16,
    rows: u16,
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    since: Instant,
}

/// The agent's PTY, from the loop's side.
struct Pty {
    master: Box<dyn MasterPty + Send>,
    /// To the writer thread; `None` once writing failed.
    input: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    /// The agent's process id, which names its process group: portable-pty
    /// makes the agent a session leader.
    group: Pid,
    /// Dropping it lets the exit thread reap the agent. Until then an agent
    /// that exited stays a zombie, so `group` still names its group, never
    /// a stranger's, and a stop can end what the agent left running.
    _reap: std::sync::mpsc::Sender<()>,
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
    pending: BTreeMap<u64, Pending>,
    next_client: u64,
    title: String,
    cols: u16,
    rows: u16,
    announced: AgentStatus,
    exit: ExitGate,
    /// Whether clients have been told of the exit; then the status is done.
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
            client_queue >= 3,
            "a client queue must hold at least the screen, the title and the state, \
             not {client_queue}"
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
        let term = new_terminal(CONTINUATION_MAX)?;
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
            pending: BTreeMap::new(),
            next_client: 0,
            title: String::new(),
            cols: START_COLS,
            rows: START_ROWS,
            announced,
            exit: ExitGate::default(),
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
            // together, and an attach, deferred or not, takes its snapshot
            // and registers its queue with no chunk falling between them.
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
        if flow == Flow::Serve {
            self.declare_exit(now)?;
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
                // After the broadcast: a snapshot taken now holds this chunk,
                // so an attacher registered now must not be sent it.
                self.register_pending(now)?;
                Ok(Flow::Serve)
            }
            FromAgent::OutputEnded => {
                self.exit.output_ended = true;
                Ok(Flow::Serve)
            }
            FromAgent::Exited(status) => {
                let status = status.context("waiting for the agent")?;
                tracing::info!("{}'s agent exited: {status}", self.start.identifier);
                self.exit.exited_at = Some(now);
                match self.ending {
                    Ending::Running => Ok(Flow::Serve),
                    // It died on the hang-up. A child that ignores the
                    // hang-up must not outlive the stop.
                    Ending::HungUp { .. } => {
                        self.signal(Signal::KILL)?;
                        Ok(Flow::End)
                    }
                    // The whole group was killed already.
                    Ending::Killed { .. } => Ok(Flow::End),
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

    /// Tell clients the agent exited, when its `ExitGate` says so.
    fn declare_exit(&mut self, now: Instant) -> Result<()> {
        if self.exited || !self.exit.due(now) {
            return Ok(());
        }
        self.exited = true;
        self.tracker.exited();
        self.broadcast(&Frame::Exited);
        let reason = format!(
            "{}'s agent exited in the middle of an escape sequence longer than \
             {CONTINUATION_MAX} bytes, so its screen cannot be copied",
            self.start.identifier
        );
        self.refuse_pending(|_| true, &reason);
        self.linger_until = Some(now + self.linger);
        Ok(())
    }

    fn on_request(&mut self, request: Request, now: Instant) -> Result<Flow> {
        match request {
            Request::Hello { hello, answer } => {
                let reply = self.greet(hello, now)?;
                // A client that left before its answer leaves no queue behind.
                if let Err(Answer::Attached { client, .. }) = answer.send(reply) {
                    self.clients.remove(&client);
                    self.pending.remove(&client);
                }
            }
            Request::Input(bytes) => {
                self.write_pty(bytes);
                self.tracker.input();
            }
            Request::Resize { client, cols, rows } => {
                if let Err(error) = self.resize(cols, rows, now)? {
                    tracing::warn!("client {client} was dropped: {error:#}");
                    self.drop_client(client);
                }
            }
            Request::Stop => return self.stop(now),
            Request::Gone(client) => {
                self.clients.remove(&client);
                self.pending.remove(&client);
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
        if !size_allowed(cols, rows) {
            let reason = format!(
                "the agent cannot be shown at {cols} by {rows}: \
                 from 1 by 1 to {MAX_COLS} by {MAX_ROWS}"
            );
            return Ok(Answer::Refused(self.hello(now), reason));
        }
        let (queue, frames) = mpsc::channel(self.client_queue);
        let (kill, killed) = oneshot::channel();
        let client = self.next_client;
        self.next_client += 1;
        let pending = Pending {
            client: Client { queue, kill },
            cols,
            rows,
            fg,
            bg,
            since: now,
        };
        if copyable(&self.term) {
            self.register(client, pending, false, now)?;
        } else if self.exited {
            let reason = format!(
                "{}'s agent exited in the middle of an escape sequence longer than \
                 {CONTINUATION_MAX} bytes, so its screen cannot be copied",
                self.start.identifier
            );
            return Ok(Answer::Refused(self.hello(now), reason));
        } else {
            // Inside a sequence too long to copy: wait for a later chunk to
            // end it (`register_pending`).
            self.pending.insert(client, pending);
        }
        Ok(Answer::Attached {
            hello: self.hello(now),
            client,
            frames,
            killed,
        })
    }

    /// Register every waiting attacher, if the screen can be copied now.
    fn register_pending(&mut self, now: Instant) -> Result<()> {
        if self.pending.is_empty() || !copyable(&self.term) {
            return Ok(());
        }
        for (client, pending) in std::mem::take(&mut self.pending) {
            self.register(client, pending, true, now)?;
        }
        Ok(())
    }

    /// Take the attacher's size and colours, then its snapshot, then
    /// register its queue. All in one turn of the loop, with no await
    /// between snapshot and registration: the client's stream begins exactly
    /// where its snapshot ends.
    fn register(
        &mut self,
        client: u64,
        pending: Pending,
        deferred: bool,
        now: Instant,
    ) -> Result<()> {
        let Pending {
            client: entry,
            cols,
            rows,
            fg,
            bg,
            ..
        } = pending;
        // Checked first: a refusal here has changed nothing. A refusal
        // after it (the snapshot) leaves the agent at this size.
        if let Err(error) = self.resize(cols, rows, now)? {
            refuse(
                entry,
                format!("the agent cannot be shown at {cols} by {rows}: {error:#}"),
            );
            return Ok(());
        }
        if let Some(fg) = fg {
            self.term.set_default_fg_color(Some(rgb(fg)))?;
        }
        if let Some(bg) = bg {
            self.term.set_default_bg_color(Some(rgb(bg)))?;
        }
        let snapshot = match snapshot::encode(&self.term) {
            Ok(snapshot) => snapshot,
            // The attach fails; the agent runs on.
            Err(error) => {
                refuse(
                    entry,
                    format!("the agent's screen could not be copied: {error}"),
                );
                return Ok(());
            }
        };
        // The frame is the tag plus the snapshot.
        if snapshot.len() + 1 > MAX_FRAME {
            let reason = format!(
                "the agent's screen is too large to send ({} bytes, the limit is {MAX_FRAME})",
                snapshot.len()
            );
            refuse(entry, reason);
            return Ok(());
        }
        entry
            .queue
            .try_send(Frame::Snapshot(snapshot.to_vec()))
            .expect("a new queue has room for the screen");
        if deferred {
            // Its hello went out while it waited, and a snapshot does not
            // carry the title.
            for frame in [
                Frame::Title(self.title.clone()),
                Frame::State(self.tracker.status(now)),
            ] {
                entry
                    .queue
                    .try_send(frame)
                    .expect("a new queue has room for the title and state");
            }
        }
        if self.exited {
            entry
                .queue
                .try_send(Frame::Exited)
                .expect("a new queue has room for the exit");
        }
        self.clients.insert(client, entry);
        Ok(())
    }

    /// Refuse the waiting attachers `which` picks, with `reason`.
    fn refuse_pending(&mut self, which: impl Fn(&Pending) -> bool, reason: &str) {
        let (refused, waiting) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|(_, pending)| which(pending));
        self.pending = waiting;
        for (_, pending) in refused {
            refuse(pending.client, reason.to_owned());
        }
    }

    /// Resize PTY and terminal together, and tell every registered client.
    /// The inner error is the request's: PTY and terminal are both left at
    /// their old size. The outer one is the host's: the PTY could not be put
    /// back to agree with the terminal.
    fn resize(&mut self, cols: u16, rows: u16, now: Instant) -> Result<Result<()>> {
        if (cols, rows) == (self.cols, self.rows) {
            return Ok(Ok(()));
        }
        if let Err(error) = self.pty.master.resize(pty_size(cols, rows)) {
            return Ok(Err(error.context("resizing the agent's PTY")));
        }
        if let Err(error) = self.term.resize(cols, rows, 0, 0) {
            // The one deliberate case where a client's request ends the host:
            // if the PTY cannot be put back, PTY and terminal can no longer
            // be made to agree, and the agent would draw for a size nobody
            // shows.
            self.pty
                .master
                .resize(pty_size(self.cols, self.rows))
                .context("putting the agent's PTY back after its terminal refused a size")?;
            return Ok(Err(
                anyhow::Error::new(error).context("resizing the agent's terminal")
            ));
        }
        (self.cols, self.rows) = (cols, rows);
        self.tracker.resized(now);
        // An in-band size report (mode 2048) goes back to the agent.
        self.drain_terminal();
        self.broadcast(&Frame::Size { cols, rows });
        Ok(Ok(()))
    }

    /// Drop a client and close its connection.
    fn drop_client(&mut self, client: u64) {
        if let Some(entry) = self.clients.remove(&client) {
            // A connection that already ended cannot be told.
            let _ = entry.kill.send(());
        }
        self.pending.remove(&client);
    }

    /// Hang up the agent's process group; the kill follows in `on_time`.
    fn stop(&mut self, now: Instant) -> Result<Flow> {
        if self.exit.exited_at.is_some() {
            // The agent is gone but unreaped, so its id still names its
            // group: end whatever it left running.
            self.signal(Signal::KILL)?;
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

    /// The linger's end, attachers that waited too long, and the steps of a
    /// stop that come with time.
    fn on_time(&mut self, now: Instant) -> Result<Flow> {
        if self.linger_until.is_some_and(|until| now >= until) {
            return Ok(Flow::End);
        }
        let reason = format!(
            "{}'s agent has been inside one escape sequence longer than {CONTINUATION_MAX} \
             bytes for {ATTACH_WAIT:?}, so its screen cannot be copied",
            self.start.identifier
        );
        self.refuse_pending(|pending| now >= pending.since + ATTACH_WAIT, &reason);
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
        let exit = self.exit.wake().filter(|_| !self.exited);
        let waited = self
            .pending
            .values()
            .map(|pending| pending.since + ATTACH_WAIT)
            .min();
        [
            self.tracker.next_change(now),
            self.linger_until,
            ending,
            exit,
            waited,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Signal the agent's process group. A group with nothing left in it
    /// that the host may signal is not a failure (see `signal_outcome`).
    fn signal(&self, signal: Signal) -> Result<()> {
        let outcome = signal_group(self.pty.group, signal)
            .with_context(|| format!("sending {signal:?} to {}'s agent", self.start.identifier))?;
        if outcome == Signalled::NothingLeft {
            tracing::warn!(
                "nothing left in {}'s group that the host may signal ({signal:?})",
                self.start.identifier
            );
        }
        Ok(())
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

    /// Queue `frame` to every registered client without waiting. A client
    /// whose queue is full has fallen behind and is dropped, which closes
    /// its connection; it can attach again for a fresh snapshot.
    fn broadcast(&mut self, frame: &Frame) {
        let mut dropped = Vec::new();
        for (client, entry) in &self.clients {
            match entry.queue.try_send(frame.clone()) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    tracing::info!("client {client} fell behind and was dropped");
                    dropped.push(*client);
                }
                Err(TrySendError::Closed(_)) => dropped.push(*client),
            }
        }
        for client in dropped {
            self.drop_client(client);
        }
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

/// Queue a refusal as the client's last frame. Its connection writes it and
/// closes once the queue, dropped here, is drained.
fn refuse(client: Client, reason: String) {
    // A queue that cannot take it belongs to a client already gone.
    let _ = client.queue.try_send(Frame::Refused(reason));
}

/// What a signal to the agent's process group came to.
#[derive(Debug, PartialEq)]
enum Signalled {
    Delivered,
    NothingLeft,
}

/// Signal the process group `group`, whose leader is the agent.
fn signal_group(group: Pid, signal: Signal) -> std::io::Result<Signalled> {
    signal_outcome(kill_process_group(group, signal), || leader_exited(group))
}

/// What a group signal that ended in `sent` came to. ESRCH: the group is
/// empty. EPERM once the leader has exited: the host keeps the leader
/// unreaped, and macOS refuses to signal a group whose only member is that
/// zombie, so nothing is left that the host may signal. EPERM while the
/// leader runs is a real refusal. `leader_exited` is asked only for EPERM.
fn signal_outcome(
    sent: rustix::io::Result<()>,
    leader_exited: impl FnOnce() -> std::io::Result<bool>,
) -> std::io::Result<Signalled> {
    match sent {
        Ok(()) => Ok(Signalled::Delivered),
        Err(Errno::SRCH) => Ok(Signalled::NothingLeft),
        Err(Errno::PERM) if leader_exited()? => Ok(Signalled::NothingLeft),
        Err(error) => Err(error.into()),
    }
}

/// Whether the agent has exited, without waiting and without reaping it.
fn leader_exited(agent: Pid) -> std::io::Result<bool> {
    loop {
        match waitid(
            WaitId::Pid(agent),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG,
        ) {
            Ok(status) => return Ok(status.is_some()),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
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
        match Self::start_threads(&*pair.master, group, child, events) {
            Ok((input, reap)) => Ok(Self {
                master: pair.master,
                input: Some(input),
                group,
                _reap: reap,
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
        master: &dyn MasterPty,
        group: Pid,
        mut child: Box<dyn portable_pty::Child + Send + Sync>,
        events: mpsc::Sender<FromAgent>,
    ) -> Result<(
        std::sync::mpsc::Sender<Vec<u8>>,
        std::sync::mpsc::Sender<()>,
    )> {
        let mut reader = master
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
                // Nobody to tell once the loop has ended.
                let _ = output.blocking_send(FromAgent::OutputEnded);
            })
            .context("starting the agent's output thread")?;

        let mut writer = master.take_writer().context("writing the agent's PTY")?;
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

        let (reap, reaping) = std::sync::mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("agent-exit".into())
            .spawn(move || {
                let status = wait_unreaped(group);
                // Nobody to tell once the loop has ended.
                let _ = events.blocking_send(FromAgent::Exited(status));
                // Reaped only once the host lets go (its `Pty` drops): see
                // `Pty::_reap`. Nothing is ever sent; the end of the channel
                // is the signal.
                let _ = reaping.recv();
                if let Err(error) = child.wait() {
                    tracing::warn!("reaping the agent failed: {error}");
                }
            })
            .context("starting the agent's exit thread")?;
        Ok((input, reap))
    }
}

/// Wait for the agent to exit, leaving it unreaped (`WNOWAIT`), and say how
/// it ended.
fn wait_unreaped(agent: Pid) -> std::io::Result<String> {
    loop {
        match waitid(
            WaitId::Pid(agent),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        ) {
            Ok(Some(status)) => return Ok(describe(&status)),
            Ok(None) => {
                return Err(std::io::Error::other(
                    "waitid returned no status without WNOHANG",
                ));
            }
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

fn describe(status: &WaitIdStatus) -> String {
    if let Some(code) = status.exit_status() {
        format!("exit status {code}")
    } else if let Some(signal) = status.terminating_signal() {
        format!("signal {signal}")
    } else {
        "an unknown way".to_owned()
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

mod connection;
#[cfg(test)]
mod tests;
