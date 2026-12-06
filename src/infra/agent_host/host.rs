//! The host: one process per hosted agent. It runs the agent on a PTY of its
//! own, feeds everything the agent prints to a terminal emulator it owns,
//! and serves clients over a Unix socket.
//!
//! The emulator's handles are `!Send`, so one thread owns the terminal for
//! its whole life: a current-thread tokio runtime runs the loop in
//! [`Host::run`]. Plain threads read the PTY, write to it, and wait for the
//! agent to exit; each client connection is a task. They all reach the loop
//! through channels.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use ghostty_vt::style::RgbColor;
use ghostty_vt::terminal::{Event as TermEvent, Options};
use ghostty_vt::{Terminal, snapshot};
use rustix::process::Signal;
use tokio::signal::unix::{Signal as UnixSignal, SignalKind, signal as unix_signal};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};

use self::connection::{Answer, Request, accept};
use self::pty::{
    Inputs, Pty, Queued, Signalled, bind, group_may_have_members, pty_size, signal_group,
};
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
/// How often a stop looks whether the agent's group has emptied, once the
/// agent died on the hang-up.
const GROUP_POLL: Duration = Duration::from_millis(50);
/// How many bytes of the agent's output a client may fall behind before it
/// is dropped: about a second of an agent that prints as fast as it can, so
/// a client that reads, but was not given the processor for a moment, is
/// kept.
const CLIENT_BACKLOG: usize = 32 * 1024 * 1024;
/// How many frames a client's queue holds: enough that the backlog in
/// bytes decides when a client fell behind, not the count of frames (a PTY
/// read gives as little as 1 KB on macOS).
const CLIENT_QUEUE: usize = 64 * 1024;
/// How long a connection has to send its hello, and an asker, once
/// answered, to send its stop or leave. An attached client has no limit.
const HELLO_LIMIT: Duration = Duration::from_secs(5);
/// How many bytes of the terminal's answers to the agent's queries may
/// wait for it to read them (see `Inputs`).
const ANSWER_BUDGET: usize = 64 * 1024;

/// How long an ending host waits for its connections to write out their
/// last frames, the exit among them.
const FLUSH_LIMIT: Duration = Duration::from_secs(1);

/// Chunks the reader may get ahead of the loop before it waits for it.
const AGENT_BACKLOG: usize = 64;
/// Requests from clients the loop may have waiting.
const REQUEST_BACKLOG: usize = 256;
/// The longest unfinished escape sequence or character a snapshot can
/// carry. The emulator keeps at most this many bytes of the sequence in
/// progress, and its write speed does not change with it (measured: 64 B to
/// 1 MiB alike), so it costs at most 64 KiB per host and per snapshot. An
/// attach inside a longer sequence waits for it to end.
pub(super) const CONTINUATION_MAX: usize = 64 * 1024;
/// How long an attach may wait for a sequence too long to copy to end.
pub(super) const ATTACH_WAIT: Duration = Duration::from_secs(2);
/// How long after the agent's exit its output may still arrive, when a
/// child of its own holds the PTY open, before clients are told it exited.
const EXIT_DRAIN: Duration = Duration::from_millis(500);
/// The longest after the agent's exit that output still coming keeps
/// clients from being told of it: a child that holds the PTY open and
/// prints without pause cannot hold the exit back for ever.
const EXIT_DRAIN_MAX: Duration = Duration::from_secs(5);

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
pub(super) const MAX_COLS: u16 = 1000;
pub(super) const MAX_ROWS: u16 = 500;

/// Whether a client may ask for a terminal of `cols` by `rows`.
fn size_allowed(cols: u16, rows: u16) -> bool {
    (1..=MAX_COLS).contains(&cols) && (1..=MAX_ROWS).contains(&rows)
}

/// What a host runs and how.
pub struct HostConfig {
    pub state_dir: PathBuf,
    pub start: HostStart,
    /// How long the last screen is kept after the agent exits.
    pub linger: Duration,
    /// How long a stopped agent has between the hang-up and the kill.
    pub kill_after: Duration,
    /// How many frames a client's queue holds.
    pub client_queue: usize,
    /// How many bytes of output a client may fall behind before it is
    /// dropped.
    pub client_backlog: usize,
    /// How long a connection has to send its hello, and an asker, once
    /// answered, to send its stop or leave, before it is dropped.
    pub hello_limit: Duration,
    /// The environment the agent starts from: the caller's.
    pub env: Vec<(OsString, OsString)>,
    /// Whether the host sets its own handling of SIGTERM, SIGINT, SIGHUP
    /// and SIGCHLD, whatever it inherited. A host process does; a test that
    /// runs hosts inside its own process does not, so Ctrl-C still ends it.
    pub own_signals: bool,
    /// What a test watches of the host.
    #[cfg(test)]
    pub seen: std::sync::Arc<Seen>,
}

/// What a test watches of a host.
#[cfg(test)]
#[derive(Debug, Default)]
pub struct Seen {
    /// How many attachers wait for a copyable screen, as of the end of the
    /// loop's last turn.
    pub waiting: std::sync::atomic::AtomicUsize,
    /// How many inputs the host has taken from its clients.
    pub inputs: std::sync::atomic::AtomicUsize,
    /// How many clients are registered, as of the end of the loop's last
    /// turn.
    pub clients: std::sync::atomic::AtomicUsize,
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
            client_backlog: CLIENT_BACKLOG,
            hello_limit: HELLO_LIMIT,
            env: std::env::vars_os().collect(),
            own_signals: true,
            #[cfg(test)]
            seen: std::sync::Arc::default(),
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
            // The host drops its claim before any connection closes (see
            // `Host::finish`; the runtime drops the rest after it): a client
            // that sees its connection close knows the socket and lock are
            // gone.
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
    Signal(HostSignal),
    Tick,
}

/// A signal sent to the host process itself.
#[derive(Clone, Copy)]
enum HostSignal {
    Terminate,
    Interrupt,
    HangUp,
    Child,
    /// The runtime stopped delivering signals, which it does only as it ends.
    Lost,
}

impl HostSignal {
    fn name(self) -> &'static str {
        match self {
            Self::Terminate => "SIGTERM",
            Self::Interrupt => "SIGINT",
            Self::HangUp => "SIGHUP",
            Self::Child => "SIGCHLD",
            Self::Lost => "no signal",
        }
    }
}

/// The host's own handling of the signals that would otherwise decide its
/// fate by how it was started. Listening replaces whatever disposition was
/// inherited, an ignored one included (tokio installs its handler with
/// `sigaction` whatever was there before), so:
/// - SIGTERM and SIGINT stop the agent as `agent stop` does;
/// - SIGHUP does nothing, so the host outlives its starter's terminal;
/// - SIGCHLD is never left ignored, which would have the system reap the
///   agent on its own and break waiting for it unreaped.
struct Signals {
    terminate: UnixSignal,
    interrupt: UnixSignal,
    hangup: UnixSignal,
    child: UnixSignal,
}

impl Signals {
    /// Set the host's handlers. Needs the host's runtime entered.
    fn listen() -> Result<Self> {
        let listen = |kind: SignalKind, name: &str| {
            unix_signal(kind).with_context(|| format!("listening for {name}"))
        };
        Ok(Self {
            terminate: listen(SignalKind::terminate(), "SIGTERM")?,
            interrupt: listen(SignalKind::interrupt(), "SIGINT")?,
            hangup: listen(SignalKind::hangup(), "SIGHUP")?,
            child: listen(SignalKind::child(), "SIGCHLD")?,
        })
    }

    /// The next signal. Cancel safe: so is each `recv`.
    async fn next(&mut self) -> HostSignal {
        tokio::select! {
            Some(()) = self.terminate.recv() => HostSignal::Terminate,
            Some(()) = self.interrupt.recv() => HostSignal::Interrupt,
            Some(()) = self.hangup.recv() => HostSignal::HangUp,
            Some(()) = self.child.recv() => HostSignal::Child,
            else => HostSignal::Lost,
        }
    }
}

/// The next signal to the host, or never when it does not listen.
async fn next_signal(signals: &mut Option<Signals>) -> HostSignal {
    match signals {
        Some(signals) => signals.next().await,
        None => std::future::pending().await,
    }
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

/// When clients may be told the agent exited: once its output has ended;
/// or, when a child of its own holds the PTY open, once nothing is queued
/// from the agent and `EXIT_DRAIN` has passed since the later of the exit
/// and the last output; and in any case `EXIT_DRAIN_MAX` after the exit.
/// So `Exited` does not overtake output queued behind it, however far
/// behind the loop is. Not guaranteed: a last chunk the output thread has
/// read but not yet sent, with the channel empty, for longer than
/// `EXIT_DRAIN`; that send blocks only on a full channel, which is queued.
#[derive(Default)]
struct ExitGate {
    /// When the agent exited (it stays unreaped while the host runs).
    exited_at: Option<Instant>,
    /// Whether the PTY reached end of file.
    output_ended: bool,
    /// When the loop last handled a chunk of output.
    last_output: Option<Instant>,
}

impl ExitGate {
    /// Whether clients may be told now; `queued` says whether anything from
    /// the agent waits to be handled.
    fn due(&self, now: Instant, queued: bool) -> bool {
        let Some(exited_at) = self.exited_at else {
            return false;
        };
        self.output_ended
            || now >= exited_at + EXIT_DRAIN_MAX
            || (!queued && now >= self.quiet_since(exited_at) + EXIT_DRAIN)
    }

    /// When `due` turns true by time alone, if it will.
    fn wake(&self) -> Option<Instant> {
        let exited_at = self.exited_at.filter(|_| !self.output_ended)?;
        Some((self.quiet_since(exited_at) + EXIT_DRAIN).min(exited_at + EXIT_DRAIN_MAX))
    }

    /// The later of the exit and the last output.
    fn quiet_since(&self, exited_at: Instant) -> Instant {
        self.last_output.map_or(exited_at, |at| at.max(exited_at))
    }
}

/// A client's queue, as the loop holds it.
struct Client {
    queue: mpsc::Sender<Frame>,
    /// Sending on it ends the client's connection task, even one stuck
    /// writing to a client that stopped reading. Dropping it does not, so a
    /// refusal queued last is still written.
    kill: oneshot::Sender<()>,
    /// The output bytes of each frame queued since registration that the
    /// connection may not have taken yet, oldest first.
    sizes: VecDeque<usize>,
    /// Their sum: how far behind the client is.
    behind: usize,
}

impl Client {
    fn new(queue: mpsc::Sender<Frame>, kill: oneshot::Sender<()>) -> Self {
        Self {
            queue,
            kill,
            sizes: VecDeque::new(),
            behind: 0,
        }
    }

    /// Forget the frames the connection has taken. The queue is first in,
    /// first out, so of the frames recorded only the newest, as many as the
    /// queue still holds, are not taken; any sent before registration are
    /// older still.
    fn forget_taken(&mut self) {
        let queued = self.queue.max_capacity() - self.queue.capacity();
        while self.sizes.len() > queued {
            let Some(taken) = self.sizes.pop_front() else {
                break;
            };
            self.behind -= taken;
        }
    }
}

/// The bytes of the agent's output a frame carries.
fn output_len(frame: &Frame) -> usize {
    match frame {
        Frame::Output(bytes) => bytes.len(),
        _ => 0,
    }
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

struct Host {
    start: HostStart,
    linger: Duration,
    kill_after: Duration,
    client_queue: usize,
    client_backlog: usize,
    term: Terminal,
    tracker: StateTracker,
    pty: Pty,
    /// The bound on input waiting for the agent, shared with the connections.
    inputs: Inputs,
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
    signals: Option<Signals>,
    #[cfg(test)]
    seen: std::sync::Arc<Seen>,
    /// It removes the socket and the lock. Let go of in `finish`, before
    /// the connections close, and otherwise last, as the host drops.
    claim: Option<Claim>,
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
            client_backlog,
            hello_limit,
            env,
            own_signals,
            #[cfg(test)]
            seen,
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
        // Before anything is claimed or started: from here on a signal
        // goes through the loop, and SIGCHLD is not ignored when the agent
        // starts.
        let signals = own_signals.then(Signals::listen).transpose()?;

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
        let inputs = Inputs::new(ANSWER_BUDGET)?;
        tokio::spawn(accept(listener, request_tx, hello_limit, inputs.clone()));

        let now = Instant::now();
        let tracker = StateTracker::new(now);
        let announced = tracker.status(now);
        let host = Self {
            start,
            linger,
            kill_after,
            client_queue,
            client_backlog,
            term,
            tracker,
            pty,
            inputs,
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
            signals,
            #[cfg(test)]
            seen,
            claim: Some(claim),
        };
        Ok((runtime, host))
    }

    async fn run(mut self) -> Result<()> {
        loop {
            let wake = self.next_wake(Instant::now());
            // The loop awaits in two places only: here, for the next event,
            // and at the `yield_now` below, once that event is handled.
            // Every handler between them is a plain function, so each event
            // is handled whole, with no await inside it: a chunk
            // of output reaches the terminal and every client's queue
            // together, and an attach, deferred or not, takes its snapshot
            // and registers its queue with no chunk falling between them.
            let event = tokio::select! {
                Some(event) = self.agent.recv() => Event::Agent(event),
                Some(request) = self.requests.recv() => Event::Request(request),
                signal = next_signal(&mut self.signals) => Event::Signal(signal),
                () = sleep_until(wake) => Event::Tick,
            };
            if self.handle(event, Instant::now())? == Flow::End {
                self.finish().await;
                return Ok(());
            }
            // One event per turn of the runtime. Left to tokio's budget, the
            // loop takes 128 events a turn, and an agent that prints as fast
            // as it can fills them all: 128 chunks queued to every client,
            // while each client's writer gets one turn, and one wake from the
            // socket, to send what an 8 KB socket buffer holds. Its queue
            // fills in a few turns and the client is dropped for falling
            // behind. Yielding here lets the writers and the I/O driver run
            // between chunks; the agent waits on the PTY meanwhile.
            tokio::task::yield_now().await;
        }
    }

    /// The host ends. Clients not yet told the agent exited are told now,
    /// whatever its output still owes (a stop can end the host before the
    /// PTY's end of file arrives, which on macOS comes late), so a pane ends
    /// as exited, not as lost. Then the socket and lock go, and each
    /// attached connection has up to `FLUSH_LIMIT` to write what is queued
    /// to it and close: a client that sees its connection close still knows
    /// the socket and lock are gone, and one that stopped reading does not
    /// hold the host.
    async fn finish(&mut self) {
        if self.exit.exited_at.is_some() && !self.exited {
            self.exited = true;
            self.tracker.exited();
            self.announce(Instant::now());
            self.broadcast(&Frame::Exited);
        }
        drop(self.claim.take());
        // Dropping a queue ends its connection once it has written the
        // queue out; its `kill` closes as the connection ends.
        let mut ends: Vec<oneshot::Sender<()>> = std::mem::take(&mut self.clients)
            .into_values()
            .map(|client| client.kill)
            .collect();
        let flushed = tokio::time::timeout(FLUSH_LIMIT, async {
            for end in &mut ends {
                end.closed().await;
            }
        })
        .await;
        if flushed.is_err() {
            tracing::info!(
                "the host of {} ended before every client had read its last frames",
                self.start.identifier
            );
        }
    }

    fn handle(&mut self, event: Event, now: Instant) -> Result<Flow> {
        let mut flow = match event {
            Event::Agent(event) => self.on_agent(event, now)?,
            Event::Request(request) => self.on_request(request, now)?,
            Event::Signal(signal) => self.on_signal(signal, now)?,
            Event::Tick => Flow::Serve,
        };
        if flow == Flow::Serve {
            flow = self.on_time(now)?;
        }
        if flow == Flow::Serve {
            self.declare_exit(now)?;
        }
        self.announce(now);
        #[cfg(test)]
        {
            use std::sync::atomic::Ordering::SeqCst;
            self.seen.waiting.store(self.pending.len(), SeqCst);
            self.seen.clients.store(self.clients.len(), SeqCst);
        }
        Ok(flow)
    }

    fn on_agent(&mut self, event: FromAgent, now: Instant) -> Result<Flow> {
        match event {
            FromAgent::Output(chunk) => {
                self.term.vt_write(&chunk);
                self.drain_terminal();
                self.tracker.output(now);
                self.exit.last_output = Some(now);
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
                    // It died on the hang-up: what is left of its group has
                    // until the kill to end (`on_time`, in this same turn).
                    Ending::Running | Ending::HungUp { .. } => Ok(Flow::Serve),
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
        if self.exited || !self.exit.due(now, !self.agent.is_empty()) {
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
            Request::Input(queued) => {
                #[cfg(test)]
                self.seen
                    .inputs
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.write_pty(queued);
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

    fn on_signal(&mut self, signal: HostSignal, now: Instant) -> Result<Flow> {
        match signal {
            HostSignal::Terminate | HostSignal::Interrupt => {
                tracing::info!(
                    "the host of {} was sent {}, so it stops its agent",
                    self.start.identifier,
                    signal.name()
                );
                self.stop(now)
            }
            HostSignal::HangUp => {
                tracing::debug!(
                    "the host of {} was sent SIGHUP, and serves on",
                    self.start.identifier
                );
                Ok(Flow::Serve)
            }
            // Only the agent is the host's child; its exit thread waits for it.
            HostSignal::Child => Ok(Flow::Serve),
            HostSignal::Lost => bail!(
                "the host of {} stopped receiving signals",
                self.start.identifier
            ),
        }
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
            client: Client::new(queue, kill),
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
        // A new queue has room for the screen, so only a closed one refuses
        // it: a waiting attacher that left, whose `Gone` is still on its way.
        // The agent stays at its size, as after any refusal from here on.
        if entry
            .queue
            .try_send(Frame::Snapshot(snapshot.to_vec()))
            .is_err()
        {
            return Ok(());
        }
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
        match self.ending {
            // A stop is under way: another changes nothing.
            Ending::HungUp { .. } | Ending::Killed { .. } => Ok(Flow::Serve),
            Ending::Running if self.exit.exited_at.is_some() => {
                // The agent exited on its own and is unreaped, so its id
                // still names its group: end whatever it left running.
                self.signal(Signal::KILL)?;
                Ok(Flow::End)
            }
            Ending::Running => {
                tracing::info!("stopping {}'s agent", self.start.identifier);
                self.signal(Signal::HUP)?;
                self.ending = Ending::HungUp {
                    kill_at: now + self.kill_after,
                };
                Ok(Flow::Serve)
            }
        }
    }

    /// Whether the agent's group may still have members the host may
    /// signal, once the agent has exited (see `group_may_have_members`).
    fn group_may_have_members(&self) -> Result<bool> {
        group_may_have_members(self.pty.group).with_context(|| {
            format!(
                "asking whether anything is left of {}'s agent",
                self.start.identifier
            )
        })
    }

    /// The linger's end, attachers that waited too long, and the steps of a
    /// stop that come with time.
    fn on_time(&mut self, now: Instant) -> Result<Flow> {
        if self.linger_until.is_some_and(|until| now >= until) {
            if matches!(self.ending, Ending::HungUp { .. }) {
                // A stop is under way: what is left does not outlive it.
                self.signal(Signal::KILL)?;
            }
            return Ok(Flow::End);
        }
        let reason = format!(
            "{}'s agent has been inside one escape sequence longer than {CONTINUATION_MAX} \
             bytes for {ATTACH_WAIT:?}, so its screen cannot be copied",
            self.start.identifier
        );
        self.refuse_pending(|pending| now >= pending.since + ATTACH_WAIT, &reason);
        match self.ending {
            Ending::HungUp { kill_at } => {
                // Once the agent died on the hang-up, the stop ends when
                // its group is empty or at the kill, whichever comes first.
                let exited = self.exit.exited_at.is_some();
                if exited
                    && stop_is_over(self.group_may_have_members(), || self.signal(Signal::KILL))?
                {
                    return Ok(Flow::End);
                }
                if now >= kill_at {
                    tracing::info!("killing {}'s agent", self.start.identifier);
                    self.signal(Signal::KILL)?;
                    if exited {
                        return Ok(Flow::End);
                    }
                    self.ending = Ending::Killed {
                        give_up_at: now + self.kill_after,
                    };
                }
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
            // Nothing says when the group empties: look again and again.
            Ending::HungUp { kill_at } if self.exit.exited_at.is_some() => {
                Some(kill_at.min(now + GROUP_POLL))
            }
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
            tracing::debug!(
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
                TermEvent::PtyWrite(bytes) => match self.inputs.answer(bytes) {
                    Ok(queued) => self.write_pty(queued),
                    // Never silently: the agent has left that many bytes of
                    // answers unread, so another would not be read either.
                    Err(bytes) => tracing::warn!(
                        "{} bytes the terminal answered {}'s agent with were dropped: \
                         {} bytes of its answers wait unread",
                        bytes.len(),
                        self.start.identifier,
                        self.inputs.answer_budget()
                    ),
                },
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

    fn write_pty(&mut self, queued: Queued) {
        let Some(input) = &self.pty.input else {
            tracing::warn!(
                "{} bytes for {}'s agent dropped: it takes no more input",
                queued.bytes.len(),
                self.start.identifier
            );
            return;
        };
        if input.send(queued).is_err() {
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
    /// that has fallen behind, by more than `client_backlog` bytes of output
    /// or a full queue, is dropped, which closes its connection; it can
    /// attach again for a fresh snapshot.
    fn broadcast(&mut self, frame: &Frame) {
        let size = output_len(frame);
        let mut dropped = Vec::new();
        for (client, entry) in &mut self.clients {
            entry.forget_taken();
            if entry.behind + size > self.client_backlog {
                tracing::info!(
                    "client {client} fell {} bytes behind and was dropped",
                    entry.behind
                );
                dropped.push(*client);
                continue;
            }
            match entry.queue.try_send(frame.clone()) {
                Ok(()) => {
                    entry.sizes.push_back(size);
                    entry.behind += size;
                }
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

/// Whether a stop whose agent died on the hang-up is over, given whether
/// its group may still have members (`checked`). An empty group is killed
/// all the same, for a member forked while it was looked over (see
/// `others_in_group`), and so is a group that could not be looked over,
/// before the error ends the host: nothing it started outlives the stop.
/// The leader is still unreaped, so the group is still the agent's own.
fn stop_is_over(checked: Result<bool>, kill: impl FnOnce() -> Result<()>) -> Result<bool> {
    match checked {
        Ok(true) => Ok(false),
        Ok(false) => kill().map(|()| true),
        Err(error) => match kill() {
            Ok(()) => Err(error.context("so the agent's group was killed")),
            Err(killing) => {
                Err(error.context(format!("and killing the agent's group failed: {killing:#}")))
            }
        },
    }
}

/// Queue a refusal as the client's last frame. Its connection writes it and
/// closes once the queue, dropped here, is drained.
fn refuse(client: Client, reason: String) {
    // A queue that cannot take it belongs to a client already gone.
    let _ = client.queue.try_send(Frame::Refused(reason));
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

mod connection;
mod pty;
#[cfg(test)]
mod tests;
