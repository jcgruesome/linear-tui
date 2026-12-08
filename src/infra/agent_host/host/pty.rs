//! The agent's side of the host: its PTY and the threads that read, write
//! and wait on it, the command it runs, the socket the host binds, and the
//! signals sent to the agent's process group.

use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::io::Errno;
#[cfg(not(target_os = "linux"))]
use rustix::process::test_kill_process_group;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, WaitIdStatus, kill_process_group, waitid,
};
use tokio::net::UnixListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};

use super::{FromAgent, START_COLS, START_ROWS};
use crate::core::entity::HostStart;

/// The most the PTY is read at once; well under `MAX_FRAME`, so no `Output`
/// frame can exceed it.
const READ_CHUNK: usize = 64 * 1024;

/// Held while a PTY is opened and its agent started.
static PTY_OPENING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Variables of the outer terminal that the agent must not see.
const HIDDEN_ENV: [&str; 4] = ["TMUX", "TMUX_PANE", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"];

/// The agent's PTY, from the loop's side.
pub(super) struct Pty {
    pub(super) master: Box<dyn MasterPty + Send>,
    /// To the writer thread; `None` once writing failed.
    pub(super) input: Option<std::sync::mpsc::Sender<Queued>>,
    /// The agent's process id, which names its process group: portable-pty
    /// makes the agent a session leader.
    pub(super) group: Pid,
    /// Dropping it lets the exit thread reap the agent. Until then an agent
    /// that exited stays a zombie, so `group` still names its group, never
    /// a stranger's, and a stop can end what the agent left running.
    _reap: std::sync::mpsc::Sender<()>,
}

/// The bound on input waiting for the agent, shared by every connection
/// and the host's own terminal. A client's frame waits for its turn, which
/// comes once the frame before it has been written whole: so one frame at
/// a time is on its way to the agent, and each reaches it whole, never
/// mixed with another's. A connection reads a frame whole (up to
/// `MAX_FRAME`, 16 MiB) before it waits, so the host holds at most the
/// frame on its way plus one frame per connection waiting for its turn,
/// plus the answers. The terminal's answers to the agent's queries
/// have a budget of their own, so a large paste a reading agent works
/// through never crowds them out; they queue behind the frame on its way.
#[derive(Clone)]
pub(super) struct Inputs {
    turn: Arc<Semaphore>,
    answers: Arc<Semaphore>,
    answer_budget: usize,
}

/// Bytes for the agent, holding their turn or their budget until the writer
/// thread has written them, or they are dropped.
#[derive(Debug)]
pub(super) struct Queued {
    pub(super) bytes: Vec<u8>,
    _held: OwnedSemaphorePermit,
}

impl Inputs {
    /// With `answer_budget` bytes of answers that may wait, at least 1.
    pub(super) fn new(answer_budget: usize) -> Result<Self> {
        if answer_budget == 0
            || answer_budget > Semaphore::MAX_PERMITS
            || u32::try_from(answer_budget).is_err()
        {
            bail!("a budget of {answer_budget} bytes for the terminal's answers cannot be kept");
        }
        Ok(Self {
            turn: Arc::new(Semaphore::new(1)),
            answers: Arc::new(Semaphore::new(answer_budget)),
            answer_budget,
        })
    }

    /// The bytes of answers that may wait.
    pub(super) fn answer_budget(&self) -> usize {
        self.answer_budget
    }

    /// Wait for the turn of a client's frame: until the frame before it,
    /// if any, has been written.
    pub(super) async fn frame(&self, bytes: Vec<u8>) -> Queued {
        let turn = Arc::clone(&self.turn)
            .acquire_owned()
            .await
            .expect("the input turn is never closed");
        Queued { bytes, _held: turn }
    }

    /// The terminal's answer with its room in the budget, or back when the
    /// budget has no room for it now.
    pub(super) fn answer(&self, bytes: Vec<u8>) -> std::result::Result<Queued, Vec<u8>> {
        let Ok(count) = u32::try_from(bytes.len()) else {
            return Err(bytes);
        };
        match Arc::clone(&self.answers).try_acquire_many_owned(count) {
            Ok(room) => Ok(Queued { bytes, _held: room }),
            Err(_) => Err(bytes),
        }
    }
}

/// What a signal to the agent's process group came to.
#[derive(Debug, PartialEq)]
pub(super) enum Signalled {
    Delivered,
    NothingLeft,
}

/// Signal the process group `group`, whose leader is the agent.
pub(super) fn signal_group(group: Pid, signal: Signal) -> std::io::Result<Signalled> {
    signal_outcome(kill_process_group(group, signal), || leader_exited(group))
}

/// Whether the process group `group` may still have a member the host may
/// signal. Meant for after the leader's exit, while the host keeps the
/// leader unreaped. Asked with signal 0: a group whose only member is the
/// unreaped leader answers EPERM on macOS (see `signal_outcome`).
#[cfg(not(target_os = "linux"))]
pub(super) fn group_may_have_members(group: Pid) -> std::io::Result<bool> {
    let outcome = signal_outcome(test_kill_process_group(group), || leader_exited(group))?;
    Ok(outcome == Signalled::Delivered)
}

/// Whether the process group `group` may still have a member the host may
/// signal. Meant for after the leader's exit, while the host keeps the
/// leader unreaped. On Linux signal 0 cannot say: the unreaped leader
/// counts as a member until the host reaps it, which it does only as it
/// ends, so a stop would always wait for its kill. The members are looked
/// up in `/proc` instead (see `others_in_group`).
#[cfg(target_os = "linux")]
pub(super) fn group_may_have_members(group: Pid) -> std::io::Result<bool> {
    others_in_group(Path::new("/proc"), group)
}

/// Whether `proc`, laid out as Linux's `/proc`, shows a process of the group
/// `group` other than its leader that has not exited (a zombie or a dying
/// process does not count). A process that ends while it is looked up is
/// gone. A process that forks and exits while `proc` is read may be missed,
/// so a stop that finds the group empty still kills it before it ends.
#[cfg(any(target_os = "linux", test))]
pub(super) fn others_in_group(proc: &Path, group: Pid) -> std::io::Result<bool> {
    for entry in fs::read_dir(proc)? {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
        else {
            continue; // not a process: `self`, `sys`, …
        };
        if pid == group.as_raw_nonzero().get() {
            continue;
        }
        let path = entry.path().join("stat");
        // Bytes: a process's name need not be UTF-8 (the kernel cuts it at
        // 15 bytes, inside a character as like as not).
        let stat = match fs::read(&path) {
            Ok(stat) => stat,
            // It ended between the listing and the read.
            Err(error)
                if error.kind() == ErrorKind::NotFound
                    || error.raw_os_error() == Some(Errno::SRCH.raw_os_error()) =>
            {
                continue;
            }
            // Another user's, with `/proc` mounted `hidepid`: the host could
            // not signal it anyway, so it is nothing a stop waits for.
            Err(error) if error.kind() == ErrorKind::PermissionDenied => continue,
            Err(error) => return Err(error),
        };
        let (state, member_of) = state_and_group(&stat).ok_or_else(|| {
            std::io::Error::new(
                ErrorKind::InvalidData,
                format!(
                    "{} does not read as a process's stat: {:?}",
                    path.display(),
                    String::from_utf8_lossy(&stat)
                ),
            )
        })?;
        if member_of == group.as_raw_nonzero().get() && !matches!(state, b'Z' | b'X' | b'x') {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A process's state and process group from its `/proc/<pid>/stat`:
/// `pid (comm) state ppid pgrp …`, where `comm` may hold spaces,
/// parentheses and bytes that are not UTF-8, so the fields are read after
/// its last `)`. They are ASCII.
#[cfg(any(target_os = "linux", test))]
pub(super) fn state_and_group(stat: &[u8]) -> Option<(u8, i32)> {
    let end = stat.iter().rposition(|byte| *byte == b')')?;
    let fields = std::str::from_utf8(&stat[end + 1..]).ok()?;
    let mut fields = fields.split_whitespace();
    let state = fields.next()?;
    let _ppid = fields.next()?;
    let group = fields.next()?.parse().ok()?;
    match state.as_bytes() {
        [state] => Some((*state, group)),
        _ => None,
    }
}

/// What a group signal that ended in `sent` came to. ESRCH: the group is
/// empty. EPERM once the leader has exited: the host keeps the leader
/// unreaped, and macOS refuses to signal a group whose only member is that
/// zombie, so nothing is left that the host may signal. EPERM while the
/// leader runs is a real refusal. `leader_exited` is asked only for EPERM.
pub(super) fn signal_outcome(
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
pub(super) fn leader_exited(agent: Pid) -> std::io::Result<bool> {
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

pub(super) fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

impl Pty {
    /// Start the agent on a new PTY, with threads that read its output,
    /// write its input, and wait for its exit.
    pub(super) fn spawn(
        start: &HostStart,
        env: &[(OsString, OsString)],
        events: mpsc::Sender<FromAgent>,
    ) -> Result<Self> {
        let command = agent_command(start, env)?;
        let program = start
            .command
            .first()
            .context("there is no command to start")?;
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
            // The reason first, and the program alone: the arguments can
            // hold a whole prompt, and a hand-off shows only the start of
            // the message.
            .map_err(|error| anyhow!("{error:#} (starting {program})"))?;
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
    ) -> Result<(std::sync::mpsc::Sender<Queued>, std::sync::mpsc::Sender<()>)> {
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
        // Unbounded as a channel, bounded by what each `Queued` holds (see
        // `Inputs`), which it gives back once written. Each is written whole.
        let (input, inputs) = std::sync::mpsc::channel::<Queued>();
        let failed = events.clone();
        std::thread::Builder::new()
            .name("agent-input".into())
            .spawn(move || {
                for queued in inputs {
                    let written = writer
                        .write_all(&queued.bytes)
                        .and_then(|()| writer.flush());
                    drop(queued);
                    if let Err(error) = written {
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
    for (key, value) in crate::name::twinned([(crate::name::env::ISSUE, &start.identifier)]) {
        command.env(key, value);
    }
    Ok(command)
}

/// Bind the socket, private to the user. Only the lock's holder gets here,
/// so a socket file already there was left by a host that died.
pub(super) fn bind(socket: &Path) -> Result<UnixListener> {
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
