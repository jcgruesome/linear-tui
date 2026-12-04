//! The host against stub agents on real PTYs, and the attach invariant.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream as StdStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ghostty_vt::render::{CellIterator, RowIterator};
use ghostty_vt::{RenderState, Terminal, snapshot};
use proptest::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use super::pty::{leader_exited, signal_outcome};
use super::*;
use crate::core::entity::{AgentStatus, HostStart};
use crate::infra::agent_host::client::{self, Attached};
use crate::infra::agent_host::protocol::{
    ClientHello, Frame, HostHello, PROTOCOL, Purpose, read_frame, write_frame,
};
use crate::infra::agent_host::scratch::{Scratch, scratch};

/// How long any one wait in these tests may take before it fails.
const PATIENCE: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------- helpers

/// The terminal's viewport as text, one line per row, through the render
/// state, as a pane would read it.
pub(crate) fn screen(term: &Terminal) -> String {
    let mut state = RenderState::new().unwrap();
    let mut rows = RowIterator::new().unwrap();
    let mut cells = CellIterator::new().unwrap();
    let snapshot = state.update(term).unwrap();
    let mut lines = Vec::new();
    let mut row_iter = rows.update(&snapshot).unwrap();
    while let Some(row) = row_iter.next() {
        let mut line = String::new();
        let mut cell_iter = cells.update(row).unwrap();
        while let Some(cell) = cell_iter.next() {
            let before = line.len();
            cell.graphemes_utf8(&mut line).unwrap();
            if line.len() == before {
                line.push(' ');
            }
        }
        lines.push(line.trim_end().to_owned());
    }
    lines.join("\n")
}

/// Feed `bytes` to `term` and throw away what it would answer: only the
/// host answers the agent.
fn feed(term: &mut Terminal, bytes: &[u8]) {
    term.vt_write(bytes);
    term.events().for_each(drop);
}

/// A host running on a thread of its own. Dropping it stops the host and
/// its agent, whether the test passed or not.
struct Running {
    socket: PathBuf,
    thread: Option<JoinHandle<Result<()>>>,
    scratch: Scratch,
}

impl Running {
    /// Wait for `serve` to return, and give its result.
    fn finish(&mut self) -> Result<()> {
        let thread = self.thread.take().expect("the host is still running");
        let deadline = Instant::now() + PATIENCE;
        while !thread.is_finished() {
            assert!(
                Instant::now() < deadline,
                "the host did not return within {PATIENCE:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        thread.join().expect("the host thread panicked")
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        // Blocking on purpose: a drop cannot await. Ask the host to stop,
        // then wait for it to close the connection.
        if let Ok(mut stream) = StdStream::connect(&self.socket) {
            let hello = Frame::ClientHello(ClientHello {
                protocol: PROTOCOL,
                emulator: EMULATOR.into(),
                purpose: Purpose::Ask,
            });
            let mut bytes = hello.encode();
            bytes.extend(Frame::Stop.encode());
            if stream.write_all(&bytes).is_ok() {
                stream.set_read_timeout(Some(PATIENCE)).unwrap();
                let mut sink = Vec::new();
                let _ = stream.read_to_end(&mut sink);
            }
        }
        let deadline = Instant::now() + PATIENCE;
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !thread.is_finished() && !std::thread::panicking() {
            panic!("the host did not stop within {PATIENCE:?}");
        }
    }
}

fn config_for(scratch: &Path, script: &str) -> HostConfig {
    let start = HostStart {
        identifier: "ENG-42".into(),
        cwd: scratch.to_path_buf(),
        command: vec!["sh".into(), "-c".into(), script.into()],
        organization: Some("acme".into()),
    };
    let mut config = HostConfig::new(scratch.join("state"), start);
    config.linger = Duration::from_secs(30);
    config.kill_after = Duration::from_secs(2);
    // These hosts share the test process: it keeps its own signals.
    config.own_signals = false;
    config
}

/// Start a host on a `sh -c script` stub and wait until it is ready.
fn start(name: &str, script: &str) -> Running {
    start_with(name, script, |_| {})
}

fn start_with(name: &str, script: &str, tweak: impl FnOnce(&mut HostConfig)) -> Running {
    let scratch = scratch(name);
    let mut config = config_for(&scratch, script);
    tweak(&mut config);
    let socket = scratch.join("state/agents/ENG-42.sock");
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        serve(config, move |ready| {
            tx.send(ready).unwrap();
        })
    });
    let mut running = Running {
        socket,
        thread: Some(thread),
        scratch,
    };
    match rx.recv_timeout(PATIENCE) {
        Ok(Ok(())) => running,
        Ok(Err(reason)) => {
            let result = running.finish();
            panic!("the host did not start: {reason} ({result:?})")
        }
        Err(error) => panic!("the host did not say it was ready: {error}"),
    }
}

/// Ask until `done` holds for the answer, or fail at the deadline.
async fn ask_until(socket: &Path, what: &str, done: impl Fn(&HostHello) -> bool) -> HostHello {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let hello = client::ask(socket, PATIENCE).await.unwrap();
        if done(&hello) {
            return hello;
        }
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within {PATIENCE:?}; the host says {hello:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// An attached client with its own terminal, kept as the host's mirror.
struct Mirror {
    attached: Attached,
    term: Terminal,
    sizes: Vec<(u16, u16)>,
    title: String,
    exited: bool,
}

impl Mirror {
    async fn attach(socket: &Path, cols: u16, rows: u16) -> Self {
        let attached = client::attach(socket, PATIENCE, cols, rows, None, None)
            .await
            .unwrap();
        Self::from(attached)
    }

    fn from(attached: Attached) -> Self {
        let term = snapshot::Decoder::from_slice(&attached.snapshot)
            .decode()
            .unwrap();
        Self {
            title: attached.hello.title.clone(),
            attached,
            term,
            sizes: Vec::new(),
            exited: false,
        }
    }

    fn screen(&self) -> String {
        screen(&self.term)
    }

    /// Apply frames until `done` holds for the screen, or fail at the deadline.
    async fn until(&mut self, what: &str, done: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !done(&self.screen()) {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = tokio::time::timeout(left, self.attached.next())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "{what} did not show within {PATIENCE:?}; the screen is:\n{}",
                        self.screen()
                    )
                })
                .unwrap();
            self.apply(frame);
        }
    }

    /// Apply frames until `Exited`, and give the screen as it was then.
    async fn until_exit(&mut self) -> String {
        let deadline = Instant::now() + PATIENCE;
        while !self.exited {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = tokio::time::timeout(left, self.attached.next())
                .await
                .expect("the exit did not come")
                .unwrap();
            self.apply(frame);
        }
        self.screen()
    }

    fn apply(&mut self, frame: Frame) {
        match frame {
            Frame::Output(bytes) => feed(&mut self.term, &bytes),
            Frame::Size { cols, rows } => {
                self.term.resize(cols, rows, 0, 0).unwrap();
                self.sizes.push((cols, rows));
            }
            Frame::Exited => self.exited = true,
            Frame::Title(title) => self.title = title,
            Frame::State(_) => {}
            other => panic!("a client was sent {other:?}"),
        }
    }
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

fn hello(protocol: u32, purpose: Purpose) -> Frame {
    Frame::ClientHello(ClientHello {
        protocol,
        emulator: EMULATOR.into(),
        purpose,
    })
}

// ------------------------------------------------------------------ tests

/// A start is ready once the command runs, and says what it runs.
#[tokio::test(flavor = "current_thread")]
async fn a_host_says_what_it_runs() {
    let host = start("host-says", "cat");
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_eq!(hello.command, ["sh", "-c", "cat"]);
    assert_eq!(hello.cwd, *host.scratch);
    assert_eq!(hello.organization.as_deref(), Some("acme"));
    assert_eq!((hello.cols, hello.rows), (100, 30));
    assert_eq!(hello.protocol, PROTOCOL);
    assert_eq!(hello.emulator, EMULATOR);
    assert_ne!(hello.status, AgentStatus::Done);
}

/// A command that cannot start fails the start, with the reason.
#[test]
fn a_command_that_cannot_start_fails_the_start() {
    let scratch = scratch("host-nostart");
    let mut config = config_for(&scratch, "");
    config.start.command = vec!["/no/such/agent".into()];
    let mut said = None;
    let result = serve(config, |ready| said = Some(ready));
    let reason = said.expect("ready was called").unwrap_err();
    assert!(reason.contains("/no/such/agent"), "{reason}");
    assert!(result.is_err());
    assert!(!scratch.join("state/agents/ENG-42.sock").exists());
    assert!(!scratch.join("state/agents/ENG-42.lock").exists());
}

/// A start in a directory that does not exist fails, rather than starting
/// the agent somewhere else.
#[test]
fn a_start_in_a_missing_directory_fails() {
    let scratch = scratch("host-nodir");
    let mut config = config_for(&scratch, "cat");
    config.start.cwd = scratch.join("gone");
    let mut said = None;
    let result = serve(config, |ready| said = Some(ready));
    let reason = said.expect("ready was called").unwrap_err();
    assert!(reason.contains("gone"), "{reason}");
    assert!(result.is_err());
}

/// A second host on the same issue is refused.
#[tokio::test(flavor = "current_thread")]
async fn a_second_host_on_an_issue_is_refused() {
    let host = start("host-second", "cat");
    let config = config_for(&host.scratch, "cat");
    // Its own thread: `serve` makes and drops a runtime, which this test's
    // runtime may not do.
    let (said, result) = std::thread::spawn(move || {
        let mut said = None;
        let result = serve(config, |ready| said = Some(ready));
        (said, result)
    })
    .join()
    .unwrap();
    let reason = said.expect("ready was called").unwrap_err();
    assert!(reason.contains("ENG-42 already has an agent"), "{reason}");
    assert!(result.is_err());
    // The first host runs on, socket and all.
    client::ask(&host.socket, PATIENCE).await.unwrap();
}

/// An attacher gets what the agent already printed.
#[tokio::test(flavor = "current_thread")]
async fn an_attacher_sees_what_was_printed_before_it_came() {
    let host = start("host-before", "printf 'hello\\n'; cat");
    // The words may still be on their way to the host: wait for them in the
    // snapshot or the stream after it.
    let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
    mirror.until("hello", |s| s.contains("hello")).await;
}

/// Input reaches the agent, and its answer reaches the attacher.
#[tokio::test(flavor = "current_thread")]
async fn input_reaches_the_agent() {
    let host = start("host-input", "cat");
    let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
    mirror
        .attached
        .send(&Frame::Input(b"ping\n".to_vec()))
        .await
        .unwrap();
    // Once from the terminal's echo, once from `cat`.
    mirror.until("ping twice", |s| count(s, "ping") == 2).await;
}

/// The agent sees the attacher's size.
#[tokio::test(flavor = "current_thread")]
async fn the_agent_takes_the_attachers_size() {
    // The stub waits for a line, so it asks for its size only after the
    // attach, however slow the machine.
    let host = start("host-size", "read x; stty size; cat");
    let mut mirror = Mirror::attach(&host.socket, 80, 24).await;
    let hello = &mirror.attached.hello;
    assert_eq!((hello.cols, hello.rows), (80, 24));
    mirror
        .attached
        .send(&Frame::Input(b"\n".to_vec()))
        .await
        .unwrap();
    mirror.until("24 80", |s| s.contains("24 80")).await;
}

/// A second attacher sees the same output, and the first is told the new size.
#[tokio::test(flavor = "current_thread")]
async fn a_second_attacher_sees_the_same_output() {
    let host = start("host-two", "cat");
    let mut first = Mirror::attach(&host.socket, 80, 24).await;
    let mut second = Mirror::attach(&host.socket, 90, 20).await;
    second
        .attached
        .send(&Frame::Input(b"marker\n".to_vec()))
        .await
        .unwrap();
    first.until("marker", |s| count(s, "marker") == 2).await;
    second.until("marker", |s| count(s, "marker") == 2).await;
    assert_eq!(first.sizes, [(90, 20)]);
    assert!(second.sizes.is_empty(), "{:?}", second.sizes);
    assert_eq!(first.screen(), second.screen());
}

/// The agent's environment names the issue and hides the outer terminal.
#[tokio::test(flavor = "current_thread")]
async fn the_agent_is_told_its_issue_and_not_the_outer_terminal() {
    let host = start_with(
        "host-env",
        "echo \"$LINEAR_TUI_ISSUE|$TERM|$COLORTERM|${TMUX:-none}|${TERM_PROGRAM:-none}|$KEPT\"; cat",
        |config| {
            config.env.retain(|(key, _)| key != "TERM_PROGRAM");
            config
                .env
                .push(("TMUX".into(), "/tmp/tmux-1/default,1,0".into()));
            config.env.push(("TMUX_PANE".into(), "%1".into()));
            config.env.push(("TERM_PROGRAM".into(), "tmux".into()));
            config.env.push(("TERM".into(), "screen".into()));
            config.env.push(("KEPT".into(), "kept".into()));
        },
    );
    let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
    mirror
        .until("the environment", |s| {
            s.contains("ENG-42|xterm-256color|truecolor|none|none|kept")
        })
        .await;
}

/// A client that stops reading is dropped, and the agent runs on.
#[tokio::test(flavor = "current_thread")]
async fn a_client_that_stops_reading_is_dropped_and_the_agent_runs_on() {
    let host = start_with("host-slow", "yes", |config| config.client_queue = 4);
    let mut stalled = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    // Never read: the host's queue for this client fills and it is dropped.
    // Meanwhile the host still answers.
    client::ask(&host.socket, PATIENCE).await.unwrap();
    // The stalled client's stream ends once it reads what was already sent.
    let deadline = Instant::now() + PATIENCE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, stalled.next()).await {
            Ok(Ok(_)) => continue,
            Ok(Err(_)) => break,
            Err(_) => panic!("the stalled client was not dropped within {PATIENCE:?}"),
        }
    }
    // And the agent runs on.
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_ne!(hello.status, AgentStatus::Done);
}

/// Asking never resizes the agent.
#[tokio::test(flavor = "current_thread")]
async fn asking_does_not_resize() {
    let host = start("host-asksize", "cat");
    let mut mirror = Mirror::attach(&host.socket, 80, 24).await;
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_eq!((hello.cols, hello.rows), (80, 24));
    // Prove the stream is live past the ask, then that no size came.
    mirror
        .attached
        .send(&Frame::Input(b"after\n".to_vec()))
        .await
        .unwrap();
    mirror.until("after", |s| count(s, "after") == 2).await;
    assert!(mirror.sizes.is_empty(), "{:?}", mirror.sizes);
}

/// Another version can ask and stop, but not attach.
#[tokio::test(flavor = "current_thread")]
async fn another_version_can_ask_and_stop_but_not_attach() {
    let mut host = start("host-version", "cat");

    let mut stream = UnixStream::connect(&host.socket).await.unwrap();
    write_frame(&mut stream, &hello(999, Purpose::Ask))
        .await
        .unwrap();
    let Frame::HostHello(answer) = read_frame(&mut stream).await.unwrap() else {
        panic!("no host hello");
    };
    assert_eq!(answer.command, ["sh", "-c", "cat"]);

    let mut stream = UnixStream::connect(&host.socket).await.unwrap();
    let attach = Purpose::Attach {
        cols: 80,
        rows: 24,
        fg: None,
        bg: None,
    };
    write_frame(&mut stream, &hello(999, attach)).await.unwrap();
    assert!(matches!(
        read_frame(&mut stream).await.unwrap(),
        Frame::HostHello(_)
    ));
    assert_eq!(
        read_frame(&mut stream).await.unwrap(),
        Frame::Refused(
            "ENG-42's agent runs on, but was started by another version of linear-tui: \
             stop it and start it again to show it here"
                .into()
        )
    );
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).await.unwrap();
    assert!(rest.is_empty());

    // The refused attach did not resize the agent.
    let hello_now = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_eq!((hello_now.cols, hello_now.rows), (100, 30));

    let mut stream = UnixStream::connect(&host.socket).await.unwrap();
    write_frame(&mut stream, &hello(999, Purpose::Ask))
        .await
        .unwrap();
    assert!(matches!(
        read_frame(&mut stream).await.unwrap(),
        Frame::HostHello(_)
    ));
    write_frame(&mut stream, &Frame::Stop).await.unwrap();
    let mut rest = Vec::new();
    tokio::time::timeout(PATIENCE, stream.read_to_end(&mut rest))
        .await
        .expect("the host did not close the connection")
        .unwrap();
    assert!(rest.is_empty());
    host.finish().unwrap();
    assert!(!host.socket.exists());
}

/// The pid a stub wrote to `pidfile` in its directory.
async fn written_pid(dir: &Path) -> rustix::process::Pid {
    let pidfile = dir.join("pidfile");
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(pid) = std::fs::read_to_string(&pidfile)
            .ok()
            .and_then(|text| text.trim().parse::<i32>().ok())
        {
            let pid = rustix::process::Pid::from_raw(pid).unwrap();
            assert!(rustix::process::test_kill_process(pid).is_ok());
            return pid;
        }
        assert!(Instant::now() < deadline, "the stub wrote no pid");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Whether `pid` runs: it exists and is not a zombie. A killed child of
/// the agent is a zombie until whoever adopts it reaps it, which in a
/// container without an init may be never; it runs no more for all that.
fn runs(pid: rustix::process::Pid) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.as_raw_nonzero().to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

/// Wait for `pid` to run no more, or fail with words.
async fn gone(pid: rustix::process::Pid) {
    let deadline = Instant::now() + PATIENCE;
    while runs(pid) {
        assert!(
            Instant::now() < deadline,
            "the agent's child outlived the stop by {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Wait for the file `name` in `dir`, or fail with words.
async fn appears(dir: &Path, name: &str) {
    let deadline = Instant::now() + PATIENCE;
    while !dir.join(name).exists() {
        assert!(
            Instant::now() < deadline,
            "{name} did not appear within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A group signal that the group is empty, or that macOS refuses once the
/// leader has exited, leaves nothing to signal; one refused while the
/// leader runs is an error.
#[test]
fn a_refused_signal_is_a_failure_only_while_the_agent_runs() {
    use rustix::io::Errno;
    let exited = || Ok(true);
    let running = || Ok(false);
    assert_eq!(
        signal_outcome(Ok(()), running).unwrap(),
        Signalled::Delivered
    );
    assert_eq!(
        signal_outcome(Err(Errno::SRCH), running).unwrap(),
        Signalled::NothingLeft
    );
    assert_eq!(
        signal_outcome(Err(Errno::PERM), exited).unwrap(),
        Signalled::NothingLeft
    );
    assert!(signal_outcome(Err(Errno::PERM), running).is_err());
    assert!(signal_outcome(Err(Errno::INVAL), exited).is_err());
}

/// Signalling the group of an agent that exited, left unreaped with nothing
/// else in its group, is not a failure (macOS answers EPERM there).
#[test]
fn signalling_the_group_of_an_exited_agent_is_not_a_failure() {
    use std::os::unix::process::CommandExt;
    let mut leader = std::process::Command::new("true")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = rustix::process::Pid::from_child(&leader);
    let deadline = Instant::now() + PATIENCE;
    while !leader_exited(pid).unwrap() {
        assert!(Instant::now() < deadline, "`true` did not exit");
        std::thread::sleep(Duration::from_millis(5));
    }
    let outcome = signal_group(pid, rustix::process::Signal::KILL);
    leader.wait().unwrap();
    outcome.unwrap();
}

/// Stopping ends the agent's children too.
#[tokio::test(flavor = "current_thread")]
async fn stopping_ends_the_agents_children_too() {
    let host = start("host-children", "sleep 300 & echo $! > pidfile; wait");
    let pid = written_pid(&host.scratch).await;
    client::stop(&host.socket, PATIENCE).await.unwrap();
    gone(pid).await;
}

/// A stop ends a child that ignores the hang-up, even when the agent
/// itself dies on it.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_ends_children_that_ignore_the_hang_up() {
    let host = start(
        "host-stubborn",
        "(trap '' HUP; sleep 300) & echo $! > pidfile; wait",
    );
    let pid = written_pid(&host.scratch).await;
    client::stop(&host.socket, PATIENCE).await.unwrap();
    gone(pid).await;
}

/// A stop after the agent exited ends what it left running.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_after_the_exit_ends_what_the_agent_left() {
    let host = start(
        "host-leftover",
        "(trap '' HUP; sleep 300) & echo $! > pidfile",
    );
    let pid = written_pid(&host.scratch).await;
    ask_until(&host.socket, "the exit", |h| h.status == AgentStatus::Done).await;
    assert!(runs(pid));
    client::stop(&host.socket, PATIENCE).await.unwrap();
    gone(pid).await;
}

/// An attach at a size beyond the largest is refused, and the host runs on
/// at its size.
#[tokio::test(flavor = "current_thread")]
async fn an_attach_beyond_the_largest_size_is_refused() {
    let host = start("host-huge", "cat");
    let refusal = client::attach(&host.socket, PATIENCE, 65535, 65535, None, None)
        .await
        .err()
        .expect("the attach was not refused");
    let refusal = format!("{refusal:#}");
    assert!(
        refusal.contains("cannot be shown at 65535 by 65535"),
        "{refusal}"
    );
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_eq!((hello.cols, hello.rows), (100, 30));
    assert_ne!(hello.status, AgentStatus::Done);
}

/// A resize beyond the largest size drops that client, and the host runs on.
#[tokio::test(flavor = "current_thread")]
async fn a_resize_beyond_the_largest_size_drops_the_client() {
    let host = start("host-hugeresize", "cat");
    let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
    mirror
        .attached
        .send(&Frame::Resize {
            cols: 2000,
            rows: 50,
        })
        .await
        .unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, mirror.attached.next()).await {
            Ok(Ok(frame)) => mirror.apply(frame),
            Ok(Err(_)) => break,
            Err(_) => panic!("the client was not dropped within {PATIENCE:?}"),
        }
    }
    assert!(mirror.sizes.is_empty(), "{:?}", mirror.sizes);
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_eq!((hello.cols, hello.rows), (100, 30));
    assert_ne!(hello.status, AgentStatus::Done);
}

/// After the hang-up, what is left of the agent's group has until the kill
/// to end, even once the agent itself died on it.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_gives_children_until_the_kill_to_end() {
    let host = start_with(
        "host-grace",
        "(trap 'sleep 0.3; : > cleaned; exit 0' HUP; : > trapped; \
         while :; do sleep 0.05; done) & wait",
        |config| config.kill_after = Duration::from_secs(5),
    );
    appears(&host.scratch, "trapped").await;
    client::stop(&host.socket, PATIENCE).await.unwrap();
    assert!(
        host.scratch.join("cleaned").exists(),
        "the child was killed before it finished"
    );
}

/// A stop of an agent that leaves nothing behind ends when the agent does,
/// without waiting for the kill. Only on macOS: on Linux the agent, kept
/// unreaped, still counts as a member of its group, so there the stop waits
/// for the kill (see `group_may_have_members`).
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "current_thread")]
async fn a_stop_of_an_agent_with_nothing_left_does_not_wait_for_the_kill() {
    let mut host = start_with("host-prompt", "cat", |config| {
        config.kill_after = Duration::from_secs(600);
    });
    client::stop(&host.socket, PATIENCE).await.unwrap();
    host.finish().unwrap();
}

/// An agent that ignores the hang-up is killed.
#[tokio::test(flavor = "current_thread")]
async fn an_agent_that_ignores_the_hang_up_is_killed() {
    let mut host = start_with(
        "host-ignores",
        "trap '' HUP; echo trapped; sleep 300",
        |config| {
            config.kill_after = Duration::from_millis(200);
        },
    );
    // Stop only once the trap is set, so the hang-up is really ignored.
    let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
    mirror.until("the trap", |s| s.contains("trapped")).await;
    let started = Instant::now();
    client::stop(&host.socket, PATIENCE).await.unwrap();
    // It had its time after the hang-up.
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "{:?}",
        started.elapsed()
    );
    host.finish().unwrap();
}

/// After the agent exits, its last screen is kept for the linger, then the host goes.
#[tokio::test(flavor = "current_thread")]
async fn the_last_screen_is_kept_for_the_linger() {
    let mut host = start_with("host-linger", "printf bye", |config| {
        config.linger = Duration::from_secs(3);
    });
    ask_until(&host.socket, "the exit", |h| h.status == AgentStatus::Done).await;
    let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
    mirror.until("bye", |s| s.contains("bye")).await;
    host.finish().unwrap();
    assert!(!host.socket.exists());
    assert!(!host.scratch.join("state/agents/ENG-42.lock").exists());
}

/// An agent that rings the bell is waiting for you.
#[tokio::test(flavor = "current_thread")]
async fn a_bell_makes_the_agent_wait_for_you() {
    let host = start("host-bell", "printf '\\a'; cat");
    ask_until(&host.socket, "the bell", |h| {
        h.status == AgentStatus::Blocked
    })
    .await;
}

/// A client that sends garbage is dropped, and the host runs on.
#[tokio::test(flavor = "current_thread")]
async fn a_client_that_sends_garbage_is_dropped() {
    let host = start("host-garbage", "cat");
    let mut stream = UnixStream::connect(&host.socket).await.unwrap();
    stream.write_all(b"\xff\xff\xff\xff").await.unwrap();
    let mut rest = Vec::new();
    tokio::time::timeout(PATIENCE, stream.read_to_end(&mut rest))
        .await
        .expect("the host kept a client that sent garbage")
        .unwrap();
    assert!(rest.is_empty());
    client::ask(&host.socket, PATIENCE).await.unwrap();
}

/// The socket is private to the user.
#[tokio::test(flavor = "current_thread")]
async fn the_socket_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let host = start("host-private", "cat");
    let mode = std::fs::metadata(&host.socket)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

// -------------------------------------------------------------- invariant

/// Feed `bytes` to a host terminal that keeps `continuation` bytes of an
/// unfinished sequence, in chunks of the sizes in `cuts` (cycled). A client
/// attaches from a snapshot at the first chunk boundary at or after `join`
/// where the host's screen can be copied, as a deferred attach does; from
/// then on both are fed. Gives the host's terminal and the client's, if it
/// ever attached.
pub(crate) fn mirror(
    bytes: &[u8],
    join: usize,
    cuts: &[usize],
    continuation: usize,
) -> (Terminal, Option<Terminal>) {
    let mut sizes = cuts.iter().copied().cycle();
    let mut chunks = |data: &[u8]| -> Vec<std::ops::Range<usize>> {
        let mut ranges = Vec::new();
        let mut at = 0;
        while at < data.len() {
            let end = (at + sizes.next().unwrap()).min(data.len());
            ranges.push(at..end);
            at = end;
        }
        ranges
    };
    let attach = |host: &Terminal| {
        copyable(host).then(|| {
            let snapshot = snapshot::encode(host).unwrap();
            snapshot::Decoder::from_slice(&snapshot).decode().unwrap()
        })
    };
    let mut host = new_terminal(continuation).unwrap();
    let (before, after) = bytes.split_at(join);
    for range in chunks(before) {
        feed(&mut host, &before[range]);
    }
    let mut client = attach(&host);
    for range in chunks(after) {
        feed(&mut host, &after[range.clone()]);
        match client.as_mut() {
            Some(client) => feed(client, &after[range]),
            // The snapshot taken now holds this chunk.
            None => client = attach(&host),
        }
    }
    (host, client)
}

/// The continuation the property gives its host terminal, so far below the
/// host's own that generated sequences pass it.
const TEST_CONTINUATION: usize = 64;

fn piece() -> impl Strategy<Value = Vec<u8>> {
    let text = prop_oneof![
        "[a-z ]{1,12}".prop_map(String::into_bytes),
        Just("日本語".as_bytes().to_vec()),
        Just("😀👍🏽".as_bytes().to_vec()),
        Just("e\u{301}".as_bytes().to_vec()),
        Just(b"\r\n".to_vec()),
        Just(b"\t".to_vec()),
    ];
    let sgr = prop_oneof![
        Just(b"\x1b[0m".to_vec()),
        Just(b"\x1b[1;31m".to_vec()),
        (0u8..=255).prop_map(|n| format!("\x1b[38;5;{n}m").into_bytes()),
        (any::<u8>(), any::<u8>(), any::<u8>())
            .prop_map(|(r, g, b)| format!("\x1b[48;2;{r};{g};{b}m").into_bytes()),
    ];
    let cursor = prop_oneof![
        (1u8..40, 1u8..120).prop_map(|(r, c)| format!("\x1b[{r};{c}H").into_bytes()),
        (1u8..10).prop_map(|n| format!("\x1b[{n}A").into_bytes()),
        (1u8..10).prop_map(|n| format!("\x1b[{n}C").into_bytes()),
        Just(b"\x1bD".to_vec()),
        Just(b"\x1bM".to_vec()),
        Just(b"\x1b7".to_vec()),
        Just(b"\x1b8".to_vec()),
    ];
    let erase = prop_oneof![
        Just(b"\x1b[2J".to_vec()),
        Just(b"\x1b[K".to_vec()),
        Just(b"\x1b[1J".to_vec()),
    ];
    let modes = prop_oneof![
        Just(b"\x1b[?1049h".to_vec()),
        Just(b"\x1b[?1049l".to_vec()),
        Just(b"\x1b[?2026h".to_vec()),
        Just(b"\x1b[?2026l".to_vec()),
        (1u8..15, 15u8..30).prop_map(|(t, b)| format!("\x1b[{t};{b}r").into_bytes()),
        Just(b"\x1b[r".to_vec()),
    ];
    let osc = prop_oneof![
        "[a-z ]{0,20}".prop_map(|t| format!("\x1b]2;{t}\x07").into_bytes()),
        "[a-z ]{0,20}".prop_map(|t| format!("\x1b]0;{t}\x1b\\").into_bytes()),
        "[a-z/]{0,40}".prop_map(|u| {
            format!("\x1b]8;;https://x.y/{u}\x1b\\link\x1b]8;;\x1b\\").into_bytes()
        }),
        // Longer than `TEST_CONTINUATION`: an attach inside waits for the end.
        "[a-z]{60,200}".prop_map(|t| format!("\x1b]2;{t}\x07").into_bytes()),
        "[a-z/]{60,200}".prop_map(|u| {
            format!("\x1b]8;;https://x.y/{u}\x1b\\link\x1b]8;;\x1b\\").into_bytes()
        }),
    ];
    prop_oneof![4 => text, 2 => sgr, 2 => cursor, 1 => erase, 1 => modes, 1 => osc]
}

/// A snapshot cannot be taken inside an escape sequence longer than the
/// continuation the host keeps; once the sequence ends, it can.
#[test]
fn a_snapshot_inside_a_sequence_longer_than_the_continuation_fails() {
    let mut term = new_terminal(CONTINUATION_MAX).unwrap();
    feed(&mut term, b"\x1b]2;");
    feed(&mut term, &vec![b'a'; CONTINUATION_MAX]);
    assert!(!copyable(&term));
    assert!(snapshot::encode(&term).is_err());
    feed(&mut term, b"\x07");
    assert!(copyable(&term));
    snapshot::encode(&term).unwrap();
}

/// The length of the unfinished clipboard write the mid-sequence stubs print.
const LONG: usize = CONTINUATION_MAX + 4096;

/// A host whose agent prints the start of a clipboard write (OSC 52) longer
/// than the continuation, then waits for a file named `go` before ending it
/// and setting the title to `done`, then prints `ended`. Gives the host
/// and a client that has seen the whole unfinished sequence, so the host is
/// inside it.
async fn inside_a_long_sequence(name: &str) -> (Running, Mirror) {
    let script = format!(
        "read x; printf '\\033]52;c;'; head -c {LONG} /dev/zero | tr '\\0' q; \
         while [ ! -e go ]; do sleep 0.05; done; printf '\\007\\033]2;done\\007ended'; cat"
    );
    let host = start(name, &script);
    let mut first = Mirror::attach(&host.socket, 100, 30).await;
    first
        .attached
        .send(&Frame::Input(b"\n".to_vec()))
        .await
        .unwrap();
    let deadline = Instant::now() + PATIENCE;
    let mut seen = 0;
    while seen < LONG {
        let left = deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(left, first.attached.next())
            .await
            .expect("the long sequence did not arrive")
            .unwrap();
        if let Frame::Output(bytes) = &frame {
            seen += bytes.iter().filter(|b| **b == b'q').count();
        }
        first.apply(frame);
    }
    (host, first)
}

/// An attach while the agent is inside an escape sequence too long to copy
/// waits for its end, then sees what the others see.
#[tokio::test(flavor = "current_thread")]
async fn an_attach_inside_a_long_escape_sequence_waits_for_its_end() {
    let (host, mut first) = inside_a_long_sequence("host-longwait").await;
    let attaching = client::attach(&host.socket, PATIENCE, 90, 20, None, None);
    tokio::pin!(attaching);
    let early = tokio::time::timeout(Duration::from_millis(300), &mut attaching).await;
    assert!(early.is_err(), "the attach did not wait for the sequence");
    // A waiting attacher's size waits too.
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_eq!((hello.cols, hello.rows), (100, 30));
    std::fs::write(host.scratch.join("go"), b"").unwrap();
    let mut second = Mirror::from(attaching.await.unwrap());
    first
        .attached
        .send(&Frame::Input(b"same\n".to_vec()))
        .await
        .unwrap();
    first.until("same", |s| count(s, "same") == 2).await;
    second.until("same", |s| count(s, "same") == 2).await;
    // The chunk that let the waiter in is in its snapshot, and not sent again.
    assert_eq!(count(&second.screen(), "ended"), 1);
    assert_eq!(first.sizes, [(90, 20)]);
    assert_eq!(first.screen(), second.screen());
    // The title changed in the chunk that let the waiter in, and a snapshot
    // does not carry the title: the waiter is told it.
    assert_eq!(first.title, "done");
    assert_eq!(second.title, "done");
}

/// An attach still waiting after 2 seconds is refused, with words that say
/// why, and the agent runs on.
#[tokio::test(flavor = "current_thread")]
async fn an_attach_that_waits_too_long_is_refused() {
    let (host, _first) = inside_a_long_sequence("host-longrefuse").await;
    let started = Instant::now();
    let refusal = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .err()
        .expect("the attach was not refused");
    assert!(started.elapsed() >= Duration::from_millis(1900));
    let refusal = format!("{refusal:#}");
    assert!(refusal.contains("inside one escape sequence"), "{refusal}");
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_ne!(hello.status, AgentStatus::Done);
}

/// Clients are told of the exit once the output has ended, and not before.
#[test]
fn the_exit_waits_for_the_output_to_end() {
    let t = Instant::now();
    let gate = ExitGate {
        output_ended: true,
        ..ExitGate::default()
    };
    assert!(!gate.due(t, false), "an output that ended is not an exit");
    let mut gate = ExitGate {
        exited_at: Some(t),
        ..ExitGate::default()
    };
    assert!(!gate.due(t, false));
    gate.output_ended = true;
    assert!(gate.due(t, false));
    assert!(gate.due(t, true), "an output that ended has nothing queued");
    assert_eq!(gate.wake(), None);
}

/// When a child of the agent holds its PTY open, the exit is told
/// `EXIT_DRAIN` after the agent exits.
#[test]
fn an_exit_whose_output_never_ends_is_told_after_the_drain() {
    let t = Instant::now();
    let gate = ExitGate {
        exited_at: Some(t),
        output_ended: false,
        last_output: None,
    };
    assert_eq!(gate.wake(), Some(t + EXIT_DRAIN));
    assert!(!gate.due(t + EXIT_DRAIN - Duration::from_millis(1), false));
    assert!(gate.due(t + EXIT_DRAIN, false));
}

/// Output handled after the exit restarts the drain: the exit is told
/// `EXIT_DRAIN` after the last output, not after the exit.
#[test]
fn output_after_the_exit_restarts_the_drain() {
    let exit = Instant::now();
    let last_output = exit + Duration::from_millis(300);
    let gate = ExitGate {
        exited_at: Some(exit),
        output_ended: false,
        // Output handled before the exit does not count.
        last_output: Some(last_output),
    };
    assert!(!gate.due(exit + EXIT_DRAIN, false));
    assert!(!gate.due(last_output + EXIT_DRAIN - Duration::from_millis(1), false));
    assert!(gate.due(last_output + EXIT_DRAIN, false));
    assert_eq!(gate.wake(), Some(last_output + EXIT_DRAIN));
    let before = ExitGate {
        last_output: Some(exit - Duration::from_millis(300)),
        ..gate
    };
    assert!(before.due(exit + EXIT_DRAIN, false));
    assert_eq!(before.wake(), Some(exit + EXIT_DRAIN));
}

/// While anything from the agent is queued, the drain does not tell the
/// exit: a loop that fell behind handles what is queued first.
#[test]
fn the_drain_waits_for_what_is_queued() {
    let exit = Instant::now();
    let gate = ExitGate {
        exited_at: Some(exit),
        ..ExitGate::default()
    };
    assert!(!gate.due(exit + EXIT_DRAIN, true));
    assert!(gate.due(exit + EXIT_DRAIN, false));
}

/// However long output goes on after the exit, queued or not, the exit is
/// told `EXIT_DRAIN_MAX` after it.
#[test]
fn an_exit_is_declared_at_the_cap_however_long_output_goes_on() {
    let exit = Instant::now();
    let cap = exit + EXIT_DRAIN_MAX;
    let gate = ExitGate {
        exited_at: Some(exit),
        output_ended: false,
        last_output: Some(cap - Duration::from_millis(1)),
    };
    assert!(!gate.due(cap - Duration::from_millis(1), true));
    assert!(gate.due(cap, true));
    assert_eq!(gate.wake(), Some(cap));
}

/// The exit never overtakes the agent's last output.
#[tokio::test(flavor = "current_thread")]
async fn the_exit_comes_after_the_last_output() {
    for round in 0..50 {
        // Much output first, so some is still in the PTY when the stub exits.
        let host = start(
            "host-lastline",
            "read x; head -c 200000 /dev/zero | tr '\\0' x; echo; echo last-line",
        );
        let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
        mirror
            .attached
            .send(&Frame::Input(b"\n".to_vec()))
            .await
            .unwrap();
        let screen = mirror.until_exit().await;
        assert!(
            screen.contains("last-line"),
            "round {round}: the exit came before the last line:\n{screen}"
        );
        drop(host);
    }
}

proptest! {
    /// Whatever the agent prints and wherever an attacher joins, even inside
    /// an escape sequence or a character, the attacher's screen equals the
    /// host's: at once, or once a sequence too long to copy has ended.
    #[test]
    fn an_attacher_ends_with_the_hosts_screen(
        pieces in prop::collection::vec(piece(), 1..200),
        cuts in prop::collection::vec(1usize..64, 1..50),
        join in any::<prop::sample::Index>(),
        continuation in prop_oneof![Just(TEST_CONTINUATION), Just(CONTINUATION_MAX)],
    ) {
        let bytes = pieces.concat();
        let join = join.index(bytes.len() + 1);
        let (host, client) = mirror(&bytes, join, &cuts, continuation);
        let Some(client) = client else {
            // It never attached: the stream ended inside a long sequence,
            // where the host refuses an attach once the agent exits.
            prop_assert!(!copyable(&host));
            return Ok(());
        };
        prop_assert_eq!(screen(&host), screen(&client));
        prop_assert_eq!(
            (host.cursor_x().unwrap(), host.cursor_y().unwrap()),
            (client.cursor_x().unwrap(), client.cursor_y().unwrap())
        );
        prop_assert_eq!(host.active_screen().unwrap(), client.active_screen().unwrap());
    }
}
