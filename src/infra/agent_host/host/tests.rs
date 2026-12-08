//! The host against stub agents on real PTYs, and the attach invariant.

use std::path::Path;
use std::time::{Duration, Instant};

use ghostty_vt::{Terminal, snapshot};
use proptest::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use super::pty::{Inputs, leader_exited, others_in_group, signal_outcome};
use super::*;
use crate::core::entity::AgentStatus;
use crate::infra::agent_host::client::{self, Attached};
use crate::infra::agent_host::protocol::{
    ClientHello, Frame, PROTOCOL, Purpose, read_frame, write_frame,
};
use crate::infra::agent_host::support::{
    PATIENCE, Running, ask_until, config_for, feed, scratch, screen, start, start_with,
    stuck_watched,
};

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

/// An ending host waits for a client that stopped reading no longer than
/// `FLUSH_LIMIT`: the stop is done soon after, not when the client reads.
/// The agent prints 4 MB once the client is attached, far more than a
/// socket holds and far less than the backlog that would drop the client,
/// so the client's connection is stuck writing when the stop comes.
#[tokio::test(flavor = "current_thread")]
async fn an_ending_host_waits_for_a_client_that_stopped_reading_no_longer_than_the_flush_limit() {
    let host = start(
        "host-flush",
        "read x; head -c 4000000 /dev/zero | tr '\\0' x; : > printed; cat",
    );
    let mut stalled = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    host.until_clients(1).await;
    stalled.send(&Frame::Input(b"\n".to_vec())).await.unwrap();
    appears(&host.scratch, "printed").await;
    let started = Instant::now();
    client::stop(&host.socket, PATIENCE).await.unwrap();
    let took = started.elapsed();
    assert!(took >= FLUSH_LIMIT, "{took:?}");
    assert!(took < PATIENCE, "{took:?}");
    drop(stalled);
}

/// A client that stops reading is dropped, and the agent runs on. The agent
/// prints without end, so the host's queue for the client fills however
/// much a PTY read or a socket buffer holds on this machine, and no more
/// is printed than that takes.
#[tokio::test(flavor = "current_thread")]
async fn a_client_that_stops_reading_is_dropped_and_the_agent_runs_on() {
    let host = start_with("host-slow", "read x; yes", |config| {
        config.client_backlog = 64 * 1024;
    });
    let mut stalled = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    host.until_clients(1).await;
    stalled.send(&Frame::Input(b"\n".to_vec())).await.unwrap();
    // Read only until the agent's output has begun, then no more: the
    // host's queue for this client fills and it is dropped. Meanwhile the
    // host still answers.
    let deadline = Instant::now() + PATIENCE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(left, stalled.next())
            .await
            .unwrap_or_else(|_| panic!("the agent's output did not begin within {PATIENCE:?}"))
            .unwrap();
        if matches!(&frame, Frame::Output(bytes) if bytes.contains(&b'y')) {
            break;
        }
    }
    client::ask(&host.socket, PATIENCE).await.unwrap();
    host.until_clients(0).await;
    // The stalled client's stream ends once it reads what was already sent.
    let deadline = Instant::now() + PATIENCE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, stalled.next()).await {
            Ok(Ok(_)) => continue,
            Ok(Err(_)) => break,
            Err(_) => panic!("the stalled client's stream did not end within {PATIENCE:?}"),
        }
    }
    // And the agent runs on.
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_ne!(hello.status, AgentStatus::Done);
}

/// A client that keeps reading keeps up with an agent that prints as fast
/// as it can: the host is not so busy taking the agent's output that it
/// never writes it out, and drops the client for falling behind.
#[tokio::test(flavor = "current_thread")]
async fn a_client_that_keeps_reading_is_not_dropped_by_a_fast_agent() {
    let host = start("host-fast", "yes");
    let mut reading = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    let started = Instant::now();
    let mut frames = 0;
    while started.elapsed() < Duration::from_secs(1) {
        let read = tokio::time::timeout(PATIENCE, reading.next())
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "no frame of the agent's output came within {PATIENCE:?}, after {frames} frames"
                )
            });
        if let Err(error) = read {
            panic!(
                "the client was dropped after {frames} frames, at {:?}: {error:#}",
                started.elapsed()
            );
        }
        frames += 1;
    }
    client::ask(&host.socket, Duration::from_secs(2))
        .await
        .unwrap();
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
/// On Linux its state is read from `/proc`.
#[cfg(target_os = "linux")]
fn runs(pid: rustix::process::Pid) -> bool {
    let path = format!("/proc/{}/stat", pid.as_raw_nonzero());
    match std::fs::read(&path) {
        Ok(stat) => {
            let (state, _) = super::pty::state_and_group(&stat).expect("a process's stat");
            !matches!(state, b'Z' | b'X' | b'x')
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) if error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) => false,
        Err(error) => panic!("reading {path}: {error}"),
    }
}

/// Whether `pid` runs: it exists, asked with signal 0. On macOS launchd
/// reaps an orphan at once, so a killed child of the agent does not stay
/// a zombie.
#[cfg(not(target_os = "linux"))]
fn runs(pid: rustix::process::Pid) -> bool {
    use rustix::io::Errno;
    match rustix::process::test_kill_process(pid) {
        Ok(()) | Err(Errno::PERM) => true,
        Err(Errno::SRCH) => false,
        Err(error) => panic!("asking whether {pid:?} runs: {error}"),
    }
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

/// Write a process's `stat`, as Linux shows it under `/proc`, into `proc`.
fn fake_stat(proc: &Path, pid: i32, state: char, group: i32) {
    let dir = proc.join(pid.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    // A name with a space and a parenthesis, as a command may have.
    let stat = format!("{pid} (odd ) name) {state} 1 {group} {group} 0 -1 4194560 0 0");
    std::fs::write(dir.join("stat"), stat).unwrap();
}

/// What is left of a group, read from `/proc`: neither its exited leader
/// nor a zombie counts, nor a process of another group; a live member does.
#[test]
fn a_group_is_left_with_its_live_members_only() {
    let proc = scratch("proc-group");
    let group = rustix::process::Pid::from_raw(700).unwrap();
    // The leader, exited and unreaped, a zombie member, and strangers.
    fake_stat(&proc, 700, 'Z', 700);
    fake_stat(&proc, 701, 'Z', 700);
    fake_stat(&proc, 702, 'S', 900);
    fake_stat(&proc, 900, 'R', 900);
    std::fs::create_dir_all(proc.join("self")).unwrap();
    std::fs::create_dir_all(proc.join("703")).unwrap(); // gone mid-read
    assert!(!others_in_group(&proc, group).unwrap());
    fake_stat(&proc, 704, 'S', 700);
    assert!(others_in_group(&proc, group).unwrap());
}

/// A process whose name is not UTF-8 (a name cut at 15 bytes, inside a
/// character) is read like any other: it neither fails the look nor hides
/// a member.
#[test]
fn a_process_named_in_bytes_that_are_not_utf8_is_read() {
    let proc = scratch("proc-bytes");
    let group = rustix::process::Pid::from_raw(700).unwrap();
    let stranger = proc.join("702");
    std::fs::create_dir_all(&stranger).unwrap();
    std::fs::write(stranger.join("stat"), b"702 (caf\xc3) S 1 900 900 0 -1 0").unwrap();
    assert!(!others_in_group(&proc, group).unwrap());
    let member = proc.join("703");
    std::fs::create_dir_all(&member).unwrap();
    std::fs::write(member.join("stat"), b"703 (\xff\xfe) S 1 700 700 0 -1 0").unwrap();
    assert!(others_in_group(&proc, group).unwrap());
}

/// A process whose `stat` may not be read (another user's, with `/proc`
/// mounted `hidepid`) is skipped: the host could not signal it anyway.
#[test]
fn a_process_whose_stat_may_not_be_read_is_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let proc = scratch("proc-hidden");
    let group = rustix::process::Pid::from_raw(700).unwrap();
    // Of another group, so that it reads the same where it can be read
    // after all (a test run as root).
    fake_stat(&proc, 702, 'S', 900);
    let stat = proc.join("702/stat");
    std::fs::set_permissions(&stat, std::fs::Permissions::from_mode(0o000)).unwrap();
    let looked = others_in_group(&proc, group);
    std::fs::set_permissions(&stat, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!looked.unwrap());
}

/// A stop whose group is empty kills it all the same and is over; one
/// whose group still has members waits; and one whose group could not be
/// looked over kills it before it gives up with the error.
#[test]
fn a_stop_kills_the_group_before_it_ends_however_it_ends() {
    use std::cell::Cell;
    let kills = Cell::new(0);
    let kill = || {
        kills.set(kills.get() + 1);
        Ok(())
    };
    assert!(!stop_is_over(Ok(true), kill).unwrap());
    assert_eq!(kills.get(), 0);
    assert!(stop_is_over(Ok(false), kill).unwrap());
    assert_eq!(kills.get(), 1);
    let error = stop_is_over(Err(anyhow!("no /proc")), kill).unwrap_err();
    assert_eq!(kills.get(), 2);
    assert!(format!("{error:#}").contains("no /proc"), "{error:#}");
    let error = stop_is_over(Err(anyhow!("no /proc")), || Err(anyhow!("EPERM"))).unwrap_err();
    let error = format!("{error:#}");
    assert!(
        error.contains("no /proc") && error.contains("EPERM"),
        "{error}"
    );
}

/// A `stat` that does not read as one is an error, not an empty group.
#[test]
fn an_unreadable_stat_is_an_error() {
    let proc = scratch("proc-garbled");
    let group = rustix::process::Pid::from_raw(700).unwrap();
    std::fs::create_dir_all(proc.join("701")).unwrap();
    std::fs::write(proc.join("701/stat"), "701 (sh) S").unwrap();
    assert!(others_in_group(&proc, group).is_err());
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
        // HUP is ignored before the fork, so the child holds it from its
        // first instant; the agent takes the default back after it, and
        // still dies on the hang-up.
        "trap '' HUP; sleep 300 & trap - HUP; echo $! > pidfile; wait",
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
        // HUP is ignored before the fork, so the child holds it from its
        // first instant: the agent's exit hangs up its group at once.
        "trap '' HUP; sleep 300 & echo $! > pidfile",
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
/// without waiting for the kill, on Linux as on macOS (see
/// `group_may_have_members`).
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

/// Wait for the host to close `stream`, and say how long it took.
async fn closed_within(stream: &mut UnixStream, what: &str) -> Duration {
    let started = Instant::now();
    let mut rest = Vec::new();
    tokio::time::timeout(PATIENCE, stream.read_to_end(&mut rest))
        .await
        .unwrap_or_else(|_| panic!("the host kept {what} for {PATIENCE:?}"))
        .unwrap();
    started.elapsed()
}

/// A connection that never says hello is dropped once its time is up, and
/// the host runs on.
#[tokio::test(flavor = "current_thread")]
async fn a_client_that_never_says_hello_is_dropped() {
    let limit = Duration::from_millis(300);
    let host = start_with("host-silent", "cat", |config| config.hello_limit = limit);
    let mut stream = UnixStream::connect(&host.socket).await.unwrap();
    // Half a frame: the length of a hello that never comes whole.
    stream.write_all(&[0, 0, 0, 64, 1]).await.unwrap();
    let took = closed_within(&mut stream, "a client that never said hello").await;
    assert!(took >= limit / 2, "dropped after {took:?}");
    client::ask(&host.socket, PATIENCE).await.unwrap();
}

/// An asker that neither stops the host nor leaves after its answer is
/// dropped once its time is up.
#[tokio::test(flavor = "current_thread")]
async fn an_asker_that_lingers_is_dropped() {
    let limit = Duration::from_millis(300);
    let host = start_with("host-lingers", "cat", |config| config.hello_limit = limit);
    let mut stream = UnixStream::connect(&host.socket).await.unwrap();
    write_frame(&mut stream, &hello(PROTOCOL, Purpose::Ask))
        .await
        .unwrap();
    assert!(matches!(
        read_frame(&mut stream).await.unwrap(),
        Frame::HostHello(_)
    ));
    closed_within(&mut stream, "an asker that lingered").await;
    client::ask(&host.socket, PATIENCE).await.unwrap();
}

/// An attached client that sends nothing for longer than a hello may take
/// is kept: only the hello has a deadline.
#[tokio::test(flavor = "current_thread")]
async fn an_idle_attached_client_is_kept() {
    let limit = Duration::from_millis(200);
    let host = start_with("host-idle", "cat", |config| config.hello_limit = limit);
    let mut mirror = Mirror::attach(&host.socket, 100, 30).await;
    tokio::time::sleep(limit * 3).await;
    mirror
        .attached
        .send(&Frame::Input(b"ping\n".to_vec()))
        .await
        .unwrap();
    mirror.until("ping twice", |s| count(s, "ping") == 2).await;
}

/// `len` bytes of input, letters only, so a raw terminal passes them as is.
fn letters(len: usize) -> Vec<u8> {
    (b'a'..=b'z').cycle().take(len).collect()
}

/// Input for an agent that reads none holds its sender back once a frame
/// waits for the agent, rather than piling up in the host, and the host
/// still answers everyone else.
#[tokio::test(flavor = "current_thread")]
async fn input_an_agent_does_not_read_holds_its_sender_back() {
    let host = start("host-backlog", "stty raw -echo; : > raw; sleep 300");
    appears(&host.scratch, "raw").await;
    let mut attached = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    let chunk = letters(64 * 1024);
    let sent = tokio::time::timeout(Duration::from_secs(2), async {
        // 16 MiB: far more than a frame, the PTY and the socket hold.
        for _ in 0..256 {
            attached.send(&Frame::Input(chunk.clone())).await.unwrap();
        }
    })
    .await;
    assert!(sent.is_err(), "16 MiB of input nobody read went through");
    let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
    assert_ne!(hello.status, AgentStatus::Done);
}

/// One frame at a time has the turn, and the next waits for it to be
/// written; answers have a budget of their own, which turns away what it
/// has no room for now instead of waiting, and gives room back as they are
/// written.
#[tokio::test(flavor = "current_thread")]
async fn one_frame_at_a_time_and_answers_within_their_budget() {
    assert!(Inputs::new(0).is_err());
    let inputs = Inputs::new(10).unwrap();
    let first = inputs.frame(vec![b'a'; 1 << 20]).await;
    let waiting = tokio::time::timeout(Duration::from_millis(50), inputs.frame(vec![b'b']));
    assert!(
        waiting.await.is_err(),
        "a second frame did not wait its turn"
    );
    // Answers do not wait for the frame.
    let answer = inputs.answer(vec![b'c'; 6]).unwrap();
    assert_eq!(inputs.answer(vec![b'd'; 5]).unwrap_err().len(), 5);
    drop(first);
    inputs.frame(vec![b'e']).await;
    drop(answer);
    inputs.answer(vec![b'f'; 10]).unwrap();
}

/// Input held back reaches the agent whole and in order once it reads.
#[tokio::test(flavor = "current_thread")]
async fn input_held_back_reaches_the_agent_whole() {
    const LEN: usize = 300_000;
    let script = format!("stty raw -echo; : > raw; sleep 1; head -c {LEN} > got; cat");
    let host = start("host-heldback", &script);
    appears(&host.scratch, "raw").await;
    let mut attached = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    let input = letters(LEN);
    tokio::time::timeout(PATIENCE, async {
        for piece in input.chunks(50_000) {
            attached.send(&Frame::Input(piece.to_vec())).await.unwrap();
        }
    })
    .await
    .expect("the input did not go through once the agent read it");
    let got = host.scratch.join("got");
    let deadline = Instant::now() + PATIENCE;
    while std::fs::metadata(&got).map_or(0, |m| m.len()) < LEN as u64 {
        assert!(Instant::now() < deadline, "the agent did not get it all");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        std::fs::read(&got).unwrap() == input,
        "the input came out changed"
    );
}

/// Wait until `name` in `dir` holds `len` bytes, and give them.
async fn file_of(dir: &Path, name: &str, len: usize) -> Vec<u8> {
    let path = dir.join(name);
    // These tests check ordering, not PTY throughput. Concurrent macOS PTYs
    // can take over 30 seconds to drain 6 MiB even when no bytes are lost.
    let start = Instant::now();
    let mut last_progress = start;
    let mut high_water = 0;
    loop {
        let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
        let now = Instant::now();
        assert!(
            now - start < Duration::from_secs(60),
            "{name}: 60s limit, {bytes}/{len} bytes"
        );
        if bytes >= len as u64 {
            break;
        }
        if bytes > high_water {
            high_water = bytes;
            last_progress = now;
        } else {
            assert!(
                now - last_progress < PATIENCE,
                "{name}: no progress for {PATIENCE:?}, {bytes}/{len} bytes"
            );
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    std::fs::read(&path).unwrap()
}

/// The terminal's answer to a query the agent makes while a large paste
/// waits for it is neither dropped nor put inside the paste: it comes
/// after it.
#[tokio::test(flavor = "current_thread")]
async fn an_answer_waits_behind_a_paste_whole() {
    const LEN: usize = 3 * 1024 * 1024;
    // The cursor stays home, so the answer is `ESC [ 1 ; 1 R`.
    let answer = b"\x1b[1;1R";
    // Query only once the first frame is admitted. Drain the PTY in bulk;
    // the assertion below checks both the byte count and the reply position.
    let host = start(
        "host-answer",
        "stty raw -echo; : > raw; while [ ! -e go ]; do sleep 0.02; done; printf '\\033[6n'; cat > got",
    );
    appears(&host.scratch, "raw").await;
    let mut attached = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    let paste = letters(LEN);
    attached.send(&Frame::Input(paste.clone())).await.unwrap();
    host.until_inputs(1).await;
    host.release();
    let got = file_of(&host.scratch, "got", LEN + answer.len()).await;
    assert!(
        got[..LEN] == paste[..],
        "the paste did not come whole first"
    );
    assert_eq!(&got[LEN..], answer);
}

/// Two clients' frames reach the agent each whole, one after the other,
/// however large they are and however they race.
#[tokio::test(flavor = "current_thread")]
async fn each_clients_frame_reaches_the_agent_whole() {
    const LEN: usize = 3 * 1024 * 1024;
    let host = start("host-frames", "stty raw -echo; : > raw; cat > got");
    appears(&host.scratch, "raw").await;
    let mut first = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    let mut second = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    let (a, b) = (Frame::Input(vec![b'a'; LEN]), Frame::Input(vec![b'b'; LEN]));
    let (sent_a, sent_b) = tokio::join!(first.send(&a), second.send(&b));
    sent_a.unwrap();
    sent_b.unwrap();
    let got = file_of(&host.scratch, "got", 2 * LEN).await;
    assert_eq!(got.len(), 2 * LEN);
    let (first, second) = got.split_at(LEN);
    assert!(matches!((first[0], second[0]), (b'a', b'b') | (b'b', b'a')));
    assert!(
        first.iter().all(|&b| b == first[0]) && second.iter().all(|&b| b == second[0]),
        "the frames were mixed"
    );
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

/// A host whose agent is inside an escape sequence too long to copy
/// (`stuck_watched`), and a client that has seen all of it.
async fn inside_a_long_sequence(name: &str) -> (Running, Mirror) {
    let (host, attached, frames) = stuck_watched(name).await;
    let mut first = Mirror::from(attached);
    for frame in frames {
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
    host.release();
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

/// An attacher that waited and then left is not registered when the screen
/// turns copyable before the loop has heard it left: its connection has
/// dropped its queue (and sends `Gone` after), so the queue takes nothing,
/// and the host serves on. Built by hand, as the gap between the two is too
/// short to hit from outside.
#[test]
fn a_waiting_attacher_that_left_is_not_registered() {
    let scratch = scratch("host-leftwaiting");
    let (_runtime, mut host) = Host::start(config_for(&scratch, "cat")).unwrap();
    let (queue, frames) = mpsc::channel(host.client_queue);
    drop(frames);
    let (kill, _killed) = oneshot::channel();
    let now = Instant::now();
    let waiting = Pending {
        client: Client::new(queue, kill),
        cols: 100,
        rows: 30,
        fg: None,
        bg: None,
        since: now,
    };
    host.pending.insert(7, waiting);
    assert!(copyable(&host.term));
    host.register_pending(now).unwrap();
    assert!(host.pending.is_empty());
    assert!(host.clients.is_empty());
}

/// A client is dropped for how far behind it is in bytes of output, not in
/// frames: thousands of small frames it has not taken keep it, as does
/// output up to the backlog; what it takes makes room again; and the frame
/// that would put it past the backlog drops it. A PTY read gives as little
/// as 1 KB, so a bound in frames dropped a client that reads, only not as
/// fast as the agent prints for a moment, after a fraction of a second.
#[test]
fn a_client_is_dropped_for_the_bytes_it_is_behind_not_the_frames() {
    let scratch = scratch("host-behind");
    let mut config = config_for(&scratch, "cat");
    config.client_backlog = 10_000;
    let (_runtime, mut host) = Host::start(config).unwrap();
    let (queue, mut frames) = mpsc::channel(host.client_queue);
    let (kill, _killed) = oneshot::channel();
    host.clients.insert(7, Client::new(queue, kill));
    for _ in 0..5000 {
        host.broadcast(&Frame::Output(vec![b'x']));
    }
    host.broadcast(&Frame::State(AgentStatus::Working));
    host.broadcast(&Frame::Output(vec![b'y'; 5000]));
    assert!(host.clients.contains_key(&7), "dropped at the backlog");
    for _ in 0..100 {
        frames.try_recv().unwrap();
    }
    host.broadcast(&Frame::Output(vec![b'z'; 100]));
    assert!(host.clients.contains_key(&7), "what it took made no room");
    host.broadcast(&Frame::Output(vec![b'z']));
    assert!(!host.clients.contains_key(&7), "kept past the backlog");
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

/// The loop tells the exit only once output has stopped for the drain,
/// counted from the later of the exit and the last output, and so never
/// before output that comes after the exit. Driven through the loop's own
/// handler, with the events and the times given: with a real PTY no output
/// comes after the exit, since the agent, its session's leader, hangs up
/// (Linux) or revokes (macOS) the terminal as it exits, and the output
/// ends with it. Counted from the exit alone, the drain would tell the exit
/// at 500 ms, before the output at 600 ms.
#[test]
fn the_exit_is_told_after_output_that_follows_it() {
    let scratch = scratch("host-drainloop");
    let (_runtime, mut host) = Host::start(config_for(&scratch, "cat")).unwrap();
    let (queue, mut frames) = mpsc::channel(host.client_queue);
    let (kill, _killed) = oneshot::channel();
    host.clients.insert(7, Client::new(queue, kill));
    let exit = Instant::now();
    let ms = |n: u64| exit + Duration::from_millis(n);
    let mut told = Vec::new();
    let mut take = |frames: &mut mpsc::Receiver<Frame>| {
        while let Ok(frame) = frames.try_recv() {
            match frame {
                Frame::Output(bytes) => told.push(String::from_utf8(bytes).unwrap()),
                Frame::Exited => told.push("exited".to_owned()),
                _ => {}
            }
        }
        told.clone()
    };
    let exited = Event::Agent(FromAgent::Exited(Ok("exit status: 0".into())));
    host.handle(exited, exit).unwrap();
    host.handle(Event::Agent(FromAgent::Output(b"late".to_vec())), ms(300))
        .unwrap();
    host.handle(Event::Tick, ms(500)).unwrap();
    host.handle(Event::Agent(FromAgent::Output(b"last".to_vec())), ms(600))
        .unwrap();
    host.handle(Event::Tick, ms(1099)).unwrap();
    assert_eq!(take(&mut frames), ["late", "last"]);
    host.handle(Event::Tick, ms(1100)).unwrap();
    assert_eq!(take(&mut frames), ["late", "last", "exited"]);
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
