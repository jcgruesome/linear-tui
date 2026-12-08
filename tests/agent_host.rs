//! The hosted agents, end to end: the real binary starts, lists, and stops
//! hosts in a scratch state directory of each test's own.
//!
//! No Linear is involved, so these run with every `cargo test --features
//! agent-terminal`. Every test stops what it started, pass or fail.
//!
//! No test runs `ps`, `pgrep` or `lsof`: a host's pid is read from its
//! socket and its working directory from the system, so the tests need no
//! program the machine may lack. Only the lab's last-resort sweep runs
//! `pkill`, and it does nothing when that is missing.
#![cfg(all(
    feature = "agent-terminal",
    any(target_os = "linux", target_os = "macos")
))]

use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_linear-tui");
/// `STATE_DIR_ENV` in `src/infra/disk/snapshot/files.rs`.
const STATE_DIR_ENV: &str = "LINEAR_TUI_STATE_DIR";
/// How long a test waits for a host to come to what it expects.
const PATIENCE: Duration = Duration::from_secs(10);

/// A scratch directory under `/tmp` (short, for the socket path limit),
/// which is each test's state directory, home (and so where the log goes),
/// and agents' directory.
/// Dropping it stops every host it holds and kills whatever is left.
struct Lab {
    dir: PathBuf,
}

impl Lab {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(format!("/tmp/lta-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn dir(&self) -> &str {
        self.dir.to_str().unwrap()
    }

    /// The binary, run in this lab.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(BIN);
        command
            .args(args)
            .env(STATE_DIR_ENV, &self.dir)
            .env("HOME", &self.dir)
            .env("XDG_CONFIG_HOME", self.dir.join(".config"))
            .current_dir(&self.dir);
        command
    }

    /// The binary, run in this lab from a shell that ignores the signals
    /// `ignored`, as a recipe's shell may (`trap '' INT TERM HUP`): ignored
    /// signals stay ignored across `exec`, so the binary starts with them
    /// ignored.
    fn command_ignoring(&self, ignored: &str, args: &[&str]) -> Command {
        let std = self.command(args);
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("trap '' {ignored}; exec \"$@\""))
            .arg("sh")
            .arg(BIN)
            .args(args);
        for (key, value) in std.get_envs() {
            command.env(key, value.unwrap());
        }
        command.current_dir(&self.dir);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// `agent start <issue> --cwd <lab> -- <agent…>`.
    fn start_command(&self, issue: &str, agent: &[&str]) -> Command {
        let mut args = vec!["agent", "start", issue, "--cwd", self.dir(), "--"];
        args.extend_from_slice(agent);
        self.command(&args)
    }

    fn start(&self, issue: &str, agent: &[&str]) -> Output {
        self.start_command(issue, agent).output().unwrap()
    }

    /// An agent that waits for input, its command line naming the lab so
    /// a sweep finds it. (`; :` keeps the shell from becoming `cat`.)
    fn cat(&self) -> [&str; 4] {
        ["sh", "-c", "cat; :", self.dir()]
    }

    /// An agent with a child of its own, whose pid it writes to `pidfile`
    /// in the lab. Both name the lab, so a sweep finds them.
    fn parent(&self) -> [&str; 4] {
        [
            "sh",
            "-c",
            "sh -c 'while :; do sleep 1; done' \"$0\" & echo $! > pidfile; wait",
            self.dir(),
        ]
    }

    /// The pid the `parent` agent wrote.
    fn child_pid(&self) -> u32 {
        let pidfile = self.dir.join("pidfile");
        let mut pid = None;
        eventually("the agent writes its child's pid", || {
            // Whole once it ends in a newline.
            pid = std::fs::read_to_string(&pidfile)
                .ok()
                .filter(|text| text.ends_with('\n'))
                .and_then(|text| text.trim().parse().ok());
            pid.is_some()
        });
        pid.unwrap()
    }

    /// Where the log of every command run in this lab is.
    fn log(&self) -> String {
        let found = find(&self.dir, "debug.log").expect("no debug.log in the lab");
        std::fs::read_to_string(found).unwrap()
    }

    /// `agent list --json`.
    fn list(&self) -> Vec<Value> {
        let out = self.run(&["agent", "list", "--json"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        serde_json::from_slice::<Value>(&out.stdout)
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    }

    /// The pid of the host of `issue` started from this lab: the process at
    /// the other end of its socket.
    fn host_pid(&self, issue: &str) -> u32 {
        let socket = self.agents_dir().join(format!("{issue}.sock"));
        let stream = UnixStream::connect(&socket)
            .unwrap_or_else(|error| panic!("connecting to {}: {error}", socket.display()));
        peer_pid(&stream)
    }

    fn agents_dir(&self) -> PathBuf {
        self.dir.join("agents")
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        // Stop every host with a socket here; one that is gone fails, which
        // is fine.
        if let Ok(entries) = std::fs::read_dir(self.agents_dir()) {
            for path in entries.flatten().map(|entry| entry.path()) {
                if path.extension().is_some_and(|ext| ext == "sock") {
                    let issue = path.file_stem().unwrap().to_str().unwrap().to_owned();
                    let _ = self.run(&["agent", "stop", &issue]);
                }
            }
        }
        // Whatever is left: a host or agent whose command line names the lab.
        // Matching the lab by name, not a pid kept from earlier, is what
        // keeps a reused pid from killing someone else's process.
        let _ = Command::new("pkill")
            .args(["-9", "-f", self.dir()])
            .status();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Wait for `done`, or fail saying what did not happen.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "{what} within {PATIENCE:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn identifiers(list: &[Value]) -> Vec<&str> {
    list.iter()
        .map(|agent| agent["identifier"].as_str().unwrap())
        .collect()
}

fn pid(raw: u32) -> Pid {
    Pid::from_raw(i32::try_from(raw).unwrap()).unwrap()
}

/// Whether `raw` runs: it exists and is not a zombie, which a process
/// whose parent is gone may stay where nothing reaps orphans (a container
/// without an init). Its state is read from `/proc/<pid>/stat`, past the
/// command's name in parentheses, which need not be UTF-8.
#[cfg(target_os = "linux")]
fn alive(raw: u32) -> bool {
    let path = format!("/proc/{raw}/stat");
    match std::fs::read(&path) {
        Ok(stat) => {
            let end = stat
                .iter()
                .rposition(|byte| *byte == b')')
                .expect("a process's stat");
            let fields = std::str::from_utf8(&stat[end + 1..]).expect("a process's stat");
            let state = fields.split_whitespace().next().expect("a process's state");
            !matches!(state, "Z" | "X" | "x")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) if error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) => false,
        Err(error) => panic!("reading {path}: {error}"),
    }
}

/// Whether `raw` runs: it exists, asked with signal 0. On macOS launchd
/// reaps an orphan at once, so nothing stays a zombie for long.
#[cfg(not(target_os = "linux"))]
fn alive(raw: u32) -> bool {
    use rustix::io::Errno;
    match rustix::process::test_kill_process(pid(raw)) {
        Ok(()) | Err(Errno::PERM) => true,
        Err(Errno::SRCH) => false,
        Err(error) => panic!("asking whether {raw} runs: {error}"),
    }
}

/// Send `signal` to `raw`, a host this test started.
fn signal(signal: Signal, raw: u32) {
    rustix::process::kill_process(pid(raw), signal)
        .unwrap_or_else(|error| panic!("sending {signal:?} to {raw}: {error}"));
}

/// The first file called `name` under `dir`.
fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|file| file == name) {
            return Some(path);
        }
        if path.is_dir()
            && let Some(found) = find(&path, name)
        {
            return Some(found);
        }
    }
    None
}

/// A host sent `signal` from `lab` stops its agent and the agent's child,
/// removes its files, and exits.
fn a_signal_stops_the_host(lab: &Lab, sent: Signal) {
    let host = lab.host_pid("ENG-1");
    let child = lab.child_pid();
    assert!(alive(child));
    signal(sent, host);
    eventually("the host exits", || !alive(host));
    eventually("the agent's child ends", || !alive(child));
    assert!(!has_files(&lab.agents_dir()), "no .sock or .lock is left");
    assert!(lab.list().is_empty());
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some())
}

/// A started agent outlives the command that started it.
#[test]
fn a_started_agent_outlives_its_starter() {
    let lab = Lab::new("outlives");
    let out = lab.start("ENG-1", &lab.cat());
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout).trim_end(),
        format!("ENG-1: agent started (sh -c cat; : {})", lab.dir())
    );
    let list = lab.list();
    assert_eq!(identifiers(&list), ["ENG-1"]);
    assert_ne!(list[0]["status"], "done");
    assert_eq!(list[0]["cwd"], lab.dir());
}

/// Starting twice on one issue is refused, and names `g w`.
#[test]
fn starting_twice_on_one_issue_is_refused() {
    let lab = Lab::new("twice");
    assert!(lab.start("ENG-1", &lab.cat()).status.success());
    let out = lab.start("ENG-1", &lab.cat());
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("already working on ENG-1"), "{stderr}");
    assert!(stderr.contains("`g w`"), "{stderr}");
}

/// Two starts at once: one wins.
#[test]
fn of_two_starts_at_once_one_wins() {
    let lab = Lab::new("race");
    let spawn = || {
        lab.start_command("ENG-1", &lab.cat())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let (first, second) = (spawn(), spawn());
    let outcomes = [
        first.wait_with_output().unwrap(),
        second.wait_with_output().unwrap(),
    ];
    let won = outcomes.iter().filter(|out| out.status.success()).count();
    assert_eq!(won, 1, "{outcomes:?}");
    assert_eq!(identifiers(&lab.list()), ["ENG-1"]);
}

/// A command that cannot start fails the start and leaves nothing behind.
#[test]
fn a_command_that_cannot_start_leaves_nothing_behind() {
    let lab = Lab::new("nostart");
    let out = lab.start("ENG-1", &["/no/such/agent"]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("/no/such/agent"), "{stderr}");
    assert!(lab.list().is_empty());
    assert!(!has_files(&lab.agents_dir()), "no .sock or .lock is left");
}

/// A command that cannot start says why in one short line that names the
/// program and none of its arguments, however long the prompt it was given.
#[test]
fn a_command_that_cannot_start_says_why_in_one_short_line() {
    let lab = Lab::new("whynot");
    let prompt: String = (1..=40)
        .map(|n| format!("prompt line {n} of the issue's notes\n"))
        .collect();
    let out = lab.start("ENG-1", &["/no/such/agent", &prompt]);
    assert!(!out.status.success());
    let stderr = text(&out.stderr);
    let message = stderr.trim_end();
    assert!(!message.contains('\n'), "{message}");
    assert!(message.len() <= 200, "{} bytes: {message}", message.len());
    assert!(message.contains("No such file or directory"), "{message}");
    assert!(message.contains("/no/such/agent"), "{message}");
    assert!(!message.contains("prompt line"), "{message}");
    // The reason comes before the program it is about.
    let reason = message.find("No such file or directory").unwrap();
    assert!(
        reason < message.rfind("/no/such/agent").unwrap(),
        "{message}"
    );
}

/// Stopping ends the agent and frees the issue.
#[test]
fn stopping_frees_the_issue() {
    let lab = Lab::new("stop");
    assert!(lab.start("ENG-1", &lab.cat()).status.success());
    let pid = lab.host_pid("ENG-1");
    let out = lab.run(&["agent", "stop", "eng-1"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim_end(), "ENG-1: agent stopped");
    assert!(lab.list().is_empty());
    eventually("the stopped host exits", || !alive(pid));
    let again = lab.start("ENG-1", &lab.cat());
    assert!(again.status.success(), "{}", text(&again.stderr));
}

/// A dead host's socket is cleared, and a new start succeeds.
#[test]
fn a_dead_hosts_socket_is_cleared_and_a_new_start_succeeds() {
    let lab = Lab::new("dead");
    assert!(lab.start("ENG-1", &lab.cat()).status.success());
    let pid = lab.host_pid("ENG-1");
    signal(Signal::KILL, pid);
    eventually("the killed host is gone", || !alive(pid));
    assert!(lab.list().is_empty());
    assert!(!lab.agents_dir().join("ENG-1.sock").exists());
    // The agent the host left behind ends when its terminal hangs up; the
    // lab's sweep kills it if not.
    let again = lab.start("ENG-1", &lab.cat());
    assert!(again.status.success(), "{}", text(&again.stderr));
}

/// An agent that exits at once is listed as done, and replaced by a new start.
#[test]
fn an_agent_that_exits_at_once_is_listed_as_done_and_replaced() {
    let lab = Lab::new("done");
    let out = lab.start("ENG-1", &["true"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    eventually("the agent is listed as done", || {
        lab.list()
            .first()
            .is_some_and(|agent| agent["status"] == "done")
    });
    let again = lab.start("ENG-1", &lab.cat());
    assert!(again.status.success(), "{}", text(&again.stderr));
    let list = lab.list();
    assert_eq!(identifiers(&list), ["ENG-1"]);
    assert_ne!(list[0]["status"], "done");
}

/// `SIGTERM` to the host stops its agent as `agent stop` does.
#[test]
fn a_terminated_host_stops_its_agent() {
    let lab = Lab::new("term");
    let out = lab.start("ENG-1", &lab.parent());
    assert!(out.status.success(), "{}", text(&out.stderr));
    a_signal_stops_the_host(&lab, Signal::TERM);
}

/// `SIGTERM` stops the agent even when the host was started from a shell
/// that ignores it, as the recipe's shell does.
#[test]
fn a_host_started_where_signals_are_ignored_still_stops_on_them() {
    let lab = Lab::new("trapped");
    let mut args = vec!["agent", "start", "ENG-1", "--cwd", lab.dir(), "--"];
    let agent = lab.parent();
    args.extend_from_slice(&agent);
    let out = lab
        .command_ignoring("INT TERM HUP", &args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    a_signal_stops_the_host(&lab, Signal::TERM);
}

/// `SIGINT` to the host stops its agent too.
#[test]
fn an_interrupted_host_stops_its_agent() {
    let lab = Lab::new("int");
    let out = lab.start("ENG-1", &lab.parent());
    assert!(out.status.success(), "{}", text(&out.stderr));
    a_signal_stops_the_host(&lab, Signal::INT);
}

/// `SIGHUP` to the host, as its starter's terminal closing sends, changes
/// nothing: it and its agent run on.
#[test]
fn a_host_outlives_a_hang_up() {
    let lab = Lab::new("hup");
    assert!(lab.start("ENG-1", &lab.cat()).status.success());
    let host = lab.host_pid("ENG-1");
    signal(Signal::HUP, host);
    // A hang-up that ended the host would have done so by now; one that
    // came late could only let this pass, never fail it.
    std::thread::sleep(Duration::from_millis(300));
    let list = lab.list();
    assert!(alive(host));
    assert_eq!(identifiers(&list), ["ENG-1"]);
    assert_ne!(list[0]["status"], "done");
}

/// A host started with `SIGCHLD` ignored still sees its agent exit, and
/// keeps its last screen, rather than the system reaping the agent under
/// it and the host ending.
#[test]
fn a_host_started_with_sigchld_ignored_sees_its_agent_exit() {
    let lab = Lab::new("chld");
    // By hand, so nothing between the shell and the host sets its own
    // SIGCHLD handling (the starter's runtime does, which an exec resets).
    let mut host: Child = lab
        .command_ignoring(
            "CHLD",
            &["agent", "host", "ENG-1", "--cwd", lab.dir(), "--", "true"],
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(host.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "ready\n");
    eventually("the agent is listed as done", || {
        lab.list()
            .first()
            .is_some_and(|agent| agent["status"] == "done")
    });
    let out = lab.run(&["agent", "stop", "ENG-1"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(host.wait().unwrap().success());
}

/// The agent starts in `--cwd`, while the host holds on to no directory:
/// it runs in `/`.
#[test]
fn the_agent_starts_in_its_directory_and_the_host_in_the_root() {
    let lab = Lab::new("cwd");
    let agent = ["sh", "-c", "pwd -P > where; cat; :", lab.dir()];
    assert!(lab.start("ENG-1", &agent).status.success());
    let place = lab.dir.join("where");
    let mut said = String::new();
    // Whole once it ends in a newline: the file exists before `pwd` writes.
    eventually("the agent says where it is", || {
        said = std::fs::read_to_string(&place).unwrap_or_default();
        said.ends_with('\n')
    });
    let wanted = std::fs::canonicalize(&lab.dir).unwrap();
    assert_eq!(said.trim_end(), wanted.to_str().unwrap());
    assert_eq!(working_directory(lab.host_pid("ENG-1")), Path::new("/"));
}

/// The working directory of `raw`, read from `/proc`.
#[cfg(target_os = "linux")]
fn working_directory(raw: u32) -> PathBuf {
    std::fs::read_link(format!("/proc/{raw}/cwd")).unwrap()
}

/// The working directory of `raw`, from `proc_pidinfo`: neither the
/// standard library nor rustix reaches it on macOS.
#[cfg(target_os = "macos")]
fn working_directory(raw: u32) -> PathBuf {
    use std::ffi::CStr;
    use std::os::raw::c_int;

    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = c_int::try_from(std::mem::size_of::<libc::proc_vnodepathinfo>()).unwrap();
    // SAFETY: `info` is writable for `size` bytes, the size of the struct
    // `PROC_PIDVNODEPATHINFO` fills.
    let wrote = unsafe {
        libc::proc_pidinfo(
            c_int::try_from(raw).unwrap(),
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    assert_eq!(
        wrote,
        size,
        "proc_pidinfo({raw}): {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: the call filled the whole struct, and it was zeroed before.
    let info = unsafe { info.assume_init() };
    let path = &info.pvi_cdir.vip_path;
    // SAFETY: `c_char` and `u8` have one layout; the kernel NUL-terminates
    // the path within the buffer, which was zeroed besides.
    let bytes = unsafe {
        std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), std::mem::size_of_val(path))
    };
    let path = CStr::from_bytes_until_nul(bytes).expect("the path ends in a NUL");
    PathBuf::from(path.to_str().unwrap())
}

/// The pid of the process at the other end of `stream`.
#[cfg(target_os = "linux")]
fn peer_pid(stream: &UnixStream) -> u32 {
    let peer = rustix::net::sockopt::socket_peercred(stream).unwrap();
    u32::try_from(peer.pid.as_raw_nonzero().get()).unwrap()
}

/// The pid of the process at the other end of `stream`, from
/// `LOCAL_PEERPID`, which rustix does not reach.
#[cfg(target_os = "macos")]
fn peer_pid(stream: &UnixStream) -> u32 {
    use std::os::fd::AsRawFd;

    let mut pid: libc::pid_t = 0;
    let mut len = libc::socklen_t::try_from(std::mem::size_of::<libc::pid_t>()).unwrap();
    // SAFETY: `pid` is writable for `len` bytes, the size `LOCAL_PEERPID`
    // answers in.
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &raw mut len,
        )
    };
    assert_eq!(
        status,
        0,
        "LOCAL_PEERPID: {}",
        std::io::Error::last_os_error()
    );
    u32::try_from(pid).unwrap()
}

/// The host is in a session of its own.
#[test]
fn the_host_is_in_a_session_of_its_own() {
    let lab = Lab::new("session");
    assert!(lab.start("ENG-1", &lab.cat()).status.success());
    let pid = lab.host_pid("ENG-1");
    let raw = i32::try_from(pid).unwrap();
    let host = rustix::process::Pid::from_raw(raw).unwrap();
    let session = rustix::process::getsid(Some(host)).unwrap();
    assert_eq!(session, host);
    assert_ne!(session, rustix::process::getsid(None).unwrap());
}

/// `agent host` typed by hand with arguments it does not take says how it
/// is used, and does not wait for anything.
#[test]
fn agent_host_by_hand_says_how_it_is_used() {
    let lab = Lab::new("byhand");
    let out = lab.run(&["agent", "host", "ENG-1"]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("Usage: linear-tui agent host <ISSUE> --cwd <dir>"),
        "{}",
        text(&out.stderr)
    );
    assert!(!has_files(&lab.agents_dir()));
}

/// A host that ends in error says why in the log, as nobody reads its
/// stderr once it has started.
#[test]
fn a_host_that_ends_in_error_says_why_in_the_log() {
    let lab = Lab::new("logged");
    let out = lab.run(&[
        "agent",
        "host",
        "ENG-1",
        "--cwd",
        lab.dir(),
        "--",
        "/no/such/agent",
    ]);
    assert!(!out.status.success());
    let log = lab.log();
    assert!(
        log.contains("ERROR") && log.contains("the agent host ended in error: "),
        "{log}"
    );
    assert!(log.contains("/no/such/agent"), "{log}");
}

/// Run git in `dir` with no config of the person's own; it must succeed.
fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
}

/// A hand-off's launcher, started in a host as an embedded hand-off starts
/// it, becomes the agent in the repository, and the agent is listed by its
/// own name, not the launcher's.
#[test]
fn a_launched_agent_runs_in_its_worktree_and_is_listed_by_name() {
    let lab = Lab::new("launched");
    git(
        &lab.dir,
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    git(&lab.dir, &["clone", "-q", "remote.git", "repo"]);
    let repo = std::fs::canonicalize(lab.dir.join("repo")).unwrap();
    // The stub is written by a child process, so no thread of this test
    // binary holds it open for writing when an agent runs it ("Text file
    // busy" on Linux). It says where it runs, then waits.
    let stub = lab.dir.join("mystub");
    let made = Command::new("sh")
        .args([
            "-c",
            "printf '#!/bin/sh\\npwd -P > \"$0.where\"\\ncat; :\\n' > \"$1\" && chmod 755 \"$1\"",
            "sh",
        ])
        .arg(&stub)
        .status()
        .unwrap();
    assert!(made.success());
    let handoff = lab.dir.join("handoff");
    std::fs::create_dir_all(&handoff).unwrap();
    let file = handoff.join("ENG-1-1.json");
    let launch = serde_json::json!({
        "version": 1,
        "identifier": "ENG-1",
        "title": "t",
        "branch": "",
        "repository": repo,
        "worktree": {"kind": "none"},
        "setup": null,
        "profile": null,
        "prompt": "Work on ENG-1",
    });
    std::fs::write(&file, launch.to_string()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let out = lab.run(&[
        "agent",
        "start",
        "ENG-1",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        BIN,
        "agent",
        "launch",
        file.to_str().unwrap(),
        "--",
        stub.to_str().unwrap(),
    ]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let place = lab.dir.join("mystub.where");
    let mut said = String::new();
    // Whole once it ends in a newline: the file exists before `pwd` writes.
    eventually("the agent says where it is", || {
        said = std::fs::read_to_string(&place).unwrap_or_default();
        said.ends_with('\n')
    });
    assert_eq!(said.trim_end(), repo.to_str().unwrap());
    assert!(!file.exists(), "the launcher took its launch file");
    let list = lab.list();
    assert_eq!(identifiers(&list), ["ENG-1"]);
    assert_eq!(list[0]["agent"], "mystub");
    assert_eq!(list[0]["command"][0], BIN);
}

/// A hand-off's launcher that fails before the agent starts (here its
/// `setup`) is listed as a failed launch with its step, not as an agent that
/// finished; a new start on the issue forgets it.
#[test]
fn a_failed_launch_is_listed_as_failed() {
    let lab = Lab::new("launchfail");
    git(
        &lab.dir,
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    git(&lab.dir, &["clone", "-q", "remote.git", "repo"]);
    let repo = std::fs::canonicalize(lab.dir.join("repo")).unwrap();
    let handoff = lab.dir.join("handoff");
    std::fs::create_dir_all(&handoff).unwrap();
    let file = handoff.join("ENG-1-1.json");
    let launch = serde_json::json!({
        "version": 1,
        "identifier": "ENG-1",
        "title": "t",
        "branch": "",
        "repository": repo,
        "worktree": {"kind": "none"},
        "setup": "exit 1",
        "profile": null,
        "prompt": "Work on ENG-1",
    });
    std::fs::write(&file, launch.to_string()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let out = lab.run(&[
        "agent",
        "start",
        "ENG-1",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        BIN,
        "agent",
        "launch",
        file.to_str().unwrap(),
        "--",
        "true",
    ]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    eventually("the launch is listed as failed", || {
        lab.list()
            .first()
            .is_some_and(|agent| agent["launch_failed"]["step"] == "running setup")
    });
    let table = text(&lab.run(&["agent", "list"]).stdout);
    assert!(table.contains("launch failed (running setup)"), "{table}");

    let again = lab.start("ENG-1", &lab.cat());
    assert!(again.status.success(), "{}", text(&again.stderr));
    let list = lab.list();
    assert_eq!(list[0]["launch_failed"], Value::Null);
}
