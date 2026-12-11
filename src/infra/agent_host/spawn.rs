//! Reaching hosts from outside: starting one as a detached process, asking
//! every host what it runs, and stopping one. Also the hidden
//! `lineup agent host …` that the started process runs.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::task::JoinSet;

use super::EMULATOR;
use super::client;
use super::files::Agents;
use super::host::{self, HostConfig};
use super::protocol::{HostHello, PROTOCOL};
use crate::core::entity::{AgentStatus, HostStart, Hosted, is_identifier};
use crate::infra::disk::snapshot::{STATE_DIR_ENV, state_dir};
use crate::name::command;

/// How long a host has to answer `list` before it is listed as unknown.
pub(super) const ASK_LIMIT: Duration = Duration::from_secs(2);
/// How long a stop may take: the host's own wait between the hang-up and
/// the kill, then 5 more.
const STOP_LIMIT: Duration = host::KILL_AFTER.saturating_add(Duration::from_secs(5));
/// How long an exited agent's host has to free the issue's lock once stopped.
const FREE_LIMIT: Duration = Duration::from_secs(5);
/// How often the lock is tried while waiting for it.
const FREE_POLL: Duration = Duration::from_millis(50);
/// How long a new host has to say it is ready, or why not.
const READY_LIMIT: Duration = Duration::from_secs(10);

/// What the host prints on its stdout once it serves.
const READY: &str = "ready";
/// What starts the line the host prints on its stdout when it cannot serve.
const ERROR_PREFIX: &str = "error: ";

const HOST_USAGE: &str = concat!(
    "Usage: ",
    command!(),
    " agent host <ISSUE> --cwd <dir> [--organization <id>] -- <command…>"
);

/// Every host that has a socket: what it says it runs, or `Unknown` when it
/// holds its lock but cannot be asked (it is slow, or it misbehaves), so one
/// such host never stops the commands that list first. A socket nobody
/// listens on is cleared when its lock is free, and skipped either way.
pub async fn list() -> Result<Vec<Hosted>> {
    list_in(&state_dir()?, ASK_LIMIT).await
}

/// [`list`], in the state directory `state_dir`, giving each host `limit`
/// to answer. Every host is asked at once, so the whole takes at most about
/// `limit`, however many hosts are slow; they are listed in order of
/// identifier.
pub(super) async fn list_in(state_dir: &Path, limit: Duration) -> Result<Vec<Hosted>> {
    let agents = Arc::new(Agents::open(state_dir)?);
    let mut identifiers = agents.sockets()?;
    identifiers.sort();
    // Dropped on an early return, which aborts the asks still running.
    let mut asks = JoinSet::new();
    for (index, identifier) in identifiers.into_iter().enumerate() {
        let agents = Arc::clone(&agents);
        asks.spawn(async move { (index, look(&agents, identifier, limit).await) });
    }
    let mut found = Vec::new();
    while let Some(joined) = asks.join_next().await {
        let (index, looked) = joined.context("asking a host")?;
        if let Some(hosted) = looked? {
            found.push((index, hosted));
        }
    }
    found.sort_by_key(|(index, _)| *index);
    // A host whose agent has exited may be a launcher that stopped before
    // the agent started: it recorded why beside the launch files.
    let handoff = state_dir.join("handoff");
    Ok(found
        .into_iter()
        .map(|(_, mut hosted)| {
            if hosted.status == AgentStatus::Done {
                hosted.launch_failed =
                    crate::infra::launch::file::recorded_failure(&handoff, &hosted.identifier);
            }
            hosted
        })
        .collect())
}

/// What the host of `identifier` says it runs, `Unknown` when it holds its
/// lock but cannot be asked, or `None` when nobody hosts it (a dead host's
/// socket is cleared).
async fn look(agents: &Agents, identifier: String, limit: Duration) -> Result<Option<Hosted>> {
    let socket = agents.socket(&identifier)?;
    let error = match client::ask(&socket, limit).await {
        Ok(hello) => return Ok(Some(hosted(identifier, hello))),
        Err(error) => error,
    };
    // A dead host's socket: cleared, as nobody holds its lock.
    if agents.clear_if_dead(&identifier)? {
        return Ok(None);
    }
    // A host is starting: its lock is taken, its socket not yet bound (or
    // still the dead one's).
    if refused(&error) {
        return Ok(None);
    }
    tracing::warn!("the host of {identifier} holds its lock but cannot be asked: {error:#}");
    Ok(Some(unknown(identifier)))
}

/// Start a host for `start` as a process of its own, and return once it
/// serves. An exited agent's host on the issue is stopped first; a running
/// one makes the new host fail, with words that say so.
pub async fn start(start: &HostStart) -> Result<()> {
    // Absolute, as the host runs in `/`.
    let state = std::path::absolute(state_dir()?).context("finding the state directory")?;
    let agents = Agents::open(&state)?;
    let identifier = &start.identifier;
    let socket = agents.socket(identifier)?;
    // A failure an earlier launcher recorded is not this host's.
    crate::infra::launch::file::clear_failure(&state.join("handoff"), identifier)?;
    if exited_host_answers(&socket).await {
        client::stop(&socket, STOP_LIMIT)
            .await
            .with_context(|| format!("stopping the exited agent on {identifier}"))?;
        wait_until_free(&agents, identifier).await?;
    }
    spawn_host(&agents, &state, start).await
}

/// Stop the host of the issue: it ends its agent and its process group.
pub async fn stop(identifier: &str) -> Result<()> {
    let agents = Agents::open(&state_dir()?)?;
    let socket = agents.socket(identifier)?;
    client::stop(&socket, STOP_LIMIT).await
}

/// `lineup agent host …`: become the host. Never returns while it serves.
///
/// Prints one line on stdout, `ready` or `error: <reason>`, and nothing
/// after it: the starter reads that line and leaves. From then on nobody
/// reads the host's stdout or stderr, so how it ends, in error or in a
/// panic, goes to the log. The caller holds the log's guard until this
/// returns or unwinds, which flushes it.
pub fn serve_from_args(args: &[String]) -> Result<()> {
    log_panics();
    let served = match host_config(args) {
        Ok(config) => host::serve(config, announce),
        Err(error) => {
            announce(Err(format!("{error:#}")));
            Err(error)
        }
    };
    if let Err(error) = &served {
        tracing::error!("the agent host ended in error: {error:#}");
    }
    served
}

/// Log a panic anywhere in the host, then report it as before.
fn log_panics() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("the agent host panicked: {info}");
        report(info);
    }));
}

/// What the host's arguments ask for, once it is detached from the
/// terminal it was started from.
fn host_config(args: &[String]) -> Result<HostConfig> {
    let start = parse_host_args(args)?;
    // The starter is the process group leader, never the host, so this
    // succeeds and leaves the host in a session of its own.
    rustix::process::setsid().context("leaving the starter's session")?;
    Ok(HostConfig::new(state_dir()?, start))
}

/// `<ISSUE> --cwd <dir> [--organization <id>] -- <command…>`.
fn parse_host_args(args: &[String]) -> Result<HostStart> {
    let dashes = args
        .iter()
        .position(|arg| arg == "--")
        .ok_or_else(|| anyhow!(HOST_USAGE))?;
    let (head, command) = (&args[..dashes], &args[dashes + 1..]);
    ensure!(!command.is_empty(), HOST_USAGE);
    let (identifier, cwd, organization) = match head {
        [identifier, cwd_flag, cwd] if cwd_flag == "--cwd" => (identifier, cwd, None),
        [identifier, cwd_flag, cwd, organization_flag, organization]
            if cwd_flag == "--cwd" && organization_flag == "--organization" =>
        {
            (identifier, cwd, Some(organization.clone()))
        }
        _ => bail!(HOST_USAGE),
    };
    ensure!(is_identifier(identifier), HOST_USAGE);
    Ok(HostStart {
        identifier: identifier.to_ascii_uppercase(),
        cwd: PathBuf::from(cwd),
        command: command.to_vec(),
        organization,
    })
}

/// Tell the starter, on stdout, whether the host serves.
fn announce(outcome: Result<(), String>) {
    let line = match outcome {
        Ok(()) => READY.to_owned(),
        Err(reason) => format!("{ERROR_PREFIX}{}", reason.replace('\n', " ")),
    };
    // A starter that is gone cannot be told; the host serves on regardless.
    if let Err(error) = writeln!(std::io::stdout(), "{line}") {
        tracing::warn!("telling the starter {line:?}: {error}");
    }
}

/// The program, its arguments and its pipes for a host of `start`, in the
/// state directory `state`. The host runs in `/`, so it holds on to no
/// directory of the starter's: `state` and the agent's directory must be
/// absolute.
fn host_command(start: &HostStart, state: &Path) -> Result<tokio::process::Command> {
    ensure!(
        start.cwd.is_absolute(),
        "the agent's directory {} is not absolute",
        start.cwd.display()
    );
    ensure!(
        state.is_absolute(),
        "the state directory {} is not absolute",
        state.display()
    );
    let program = std::env::current_exe().context("finding Lineup's own program")?;
    let mut command = tokio::process::Command::new(program);
    command
        .args(["agent", "host", &start.identifier, "--cwd"])
        .arg(&start.cwd);
    if let Some(organization) = &start.organization {
        command.args(["--organization", organization]);
    }
    command
        .arg("--")
        .args(&start.command)
        .current_dir("/")
        .envs(crate::name::twinned([(STATE_DIR_ENV, state)]))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(command)
}

/// Run the host and read its one line. The child is not waited for: once it
/// is dropped tokio reaps it whenever it exits. A host that says nothing in
/// time is killed, and its files cleared.
async fn spawn_host(agents: &Agents, state: &Path, start: &HostStart) -> Result<()> {
    let identifier = &start.identifier;
    let mut child = host_command(start, state)?
        .spawn()
        .with_context(|| format!("starting the host for {identifier}"))?;
    let stdout = child
        .stdout
        .take()
        .context("the host's stdout was not piped")?;
    let mut line = String::new();
    let read = tokio::time::timeout(READY_LIMIT, BufReader::new(stdout).read_line(&mut line)).await;
    let Ok(read) = read else {
        let error = anyhow!("the host for {identifier} did not start within {READY_LIMIT:?}");
        if let Err(kill) = child.kill().await {
            return Err(error.context(format!("and ending it failed: {kill}")));
        }
        if let Err(clear) = agents.clear_if_dead(identifier) {
            return Err(error.context(format!("and clearing its files failed: {clear:#}")));
        }
        return Err(error);
    };
    read.with_context(|| format!("reading what the host for {identifier} said"))?;
    let line = line.trim_end_matches('\n');
    if line == READY {
        return Ok(());
    }
    match line.strip_prefix(ERROR_PREFIX) {
        Some(reason) => bail!("{reason}"),
        None if line.is_empty() => bail!("the host for {identifier} exited without saying why"),
        None => bail!("the host for {identifier} said {line:?} instead of {READY:?}"),
    }
}

/// Whether a host answers on `socket` and says its agent has exited. Any
/// other answer, or none, leaves the decision to the new host's claim on
/// the issue's lock.
async fn exited_host_answers(socket: &Path) -> bool {
    matches!(
        client::ask(socket, ASK_LIMIT).await,
        Ok(HostHello {
            status: AgentStatus::Done,
            ..
        })
    )
}

/// Wait for a stopped host to free the issue's lock.
async fn wait_until_free(agents: &Agents, identifier: &str) -> Result<()> {
    let deadline = Instant::now() + FREE_LIMIT;
    while !agents.clear_if_dead(identifier)? {
        if Instant::now() >= deadline {
            bail!("the stopped host of {identifier} still held its lock after {FREE_LIMIT:?}");
        }
        tokio::time::sleep(FREE_POLL).await;
    }
    Ok(())
}

/// A host's answer, as lineup lists it.
fn hosted(identifier: String, hello: HostHello) -> Hosted {
    Hosted {
        showable: hello.protocol == PROTOCOL && hello.emulator == EMULATOR,
        identifier,
        organization: hello.organization,
        command: hello.command,
        cwd: hello.cwd,
        status: hello.status,
        title: hello.title,
        launch_failed: None,
    }
}

/// A host that holds its lock but cannot be asked: listed, never cleared.
fn unknown(identifier: String) -> Hosted {
    Hosted {
        identifier,
        organization: None,
        command: Vec::new(),
        cwd: PathBuf::new(),
        status: AgentStatus::Unknown,
        title: String::new(),
        showable: false,
        launch_failed: None,
    }
}

/// Whether connecting failed because nobody listens on the socket.
fn refused(error: &anyhow::Error) -> bool {
    error.downcast_ref::<std::io::Error>().is_some_and(|io| {
        matches!(
            io.kind(),
            ErrorKind::ConnectionRefused | ErrorKind::NotFound
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::agent_host::scratch::scratch;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    /// The host's arguments carry the issue, the directory, the organisation
    /// and the command after `--`, flags and all.
    #[test]
    fn the_host_reads_its_arguments() {
        let start = parse_host_args(&args(&[
            "ENG-1",
            "--cwd",
            "/w",
            "--organization",
            "org-1",
            "--",
            "claude",
            "--cwd",
            "x",
        ]))
        .unwrap();
        assert_eq!(
            start,
            HostStart {
                identifier: "ENG-1".into(),
                cwd: PathBuf::from("/w"),
                command: args(&["claude", "--cwd", "x"]),
                organization: Some("org-1".into()),
            }
        );
        let start = parse_host_args(&args(&["ENG-1", "--cwd", "/w", "--", "true"])).unwrap();
        assert_eq!(start.organization, None);
    }

    /// `agent host` typed by hand with arguments it does not take fails with
    /// its usage, before it detaches or claims anything.
    #[test]
    fn bad_host_arguments_say_how_it_is_used() {
        for bad in [
            &[][..],
            &["ENG-1"],
            &["ENG-1", "--cwd", "/w"],
            &["ENG-1", "--cwd", "/w", "--"],
            &["ENG-1", "--", "true"],
            &["ENG-1", "--dir", "/w", "--", "true"],
            &["ENG-1", "--cwd", "/w", "--team", "x", "--", "true"],
        ] {
            let error = parse_host_args(&args(bad)).unwrap_err();
            assert_eq!(error.to_string(), HOST_USAGE, "{bad:?}");
        }
    }

    /// The host's issue is an identifier in any case, folded to upper case,
    /// as its files are named.
    #[test]
    fn the_hosts_issue_is_folded_to_upper_case() {
        let start = parse_host_args(&args(&["eng-7", "--cwd", "/w", "--", "true"])).unwrap();
        assert_eq!(start.identifier, "ENG-7");
    }

    /// `agent host` by hand with an issue that is not an identifier fails
    /// with its usage.
    #[test]
    fn a_host_for_what_is_not_an_identifier_says_how_it_is_used() {
        for bad in [
            "https://linear.app/acme/issue/ENG-7",
            "../x",
            "ENG",
            "7-ENG",
        ] {
            let error = parse_host_args(&args(&[bad, "--cwd", "/w", "--", "true"])).unwrap_err();
            assert_eq!(error.to_string(), HOST_USAGE, "{bad:?}");
        }
    }

    /// A host is started only for an absolute directory and state
    /// directory, as it runs in `/`.
    #[test]
    fn a_host_is_started_only_with_absolute_directories() {
        let start = |cwd: &str| HostStart {
            identifier: "ENG-1".into(),
            cwd: PathBuf::from(cwd),
            command: args(&["true"]),
            organization: None,
        };
        let state = Path::new("/state");
        let command = host_command(&start("/w"), state).unwrap();
        assert_eq!(command.as_std().get_current_dir(), Some(Path::new("/")));
        let error = host_command(&start("w"), state).unwrap_err();
        assert!(error.to_string().contains("is not absolute"), "{error:#}");
        let error = host_command(&start("/w"), Path::new("state")).unwrap_err();
        assert!(error.to_string().contains("is not absolute"), "{error:#}");
    }

    /// A host this copy of Lineup can show is one of the same protocol and emulator.
    #[test]
    fn a_host_of_another_version_is_not_showable() {
        let hello = HostHello {
            protocol: PROTOCOL,
            emulator: EMULATOR.to_owned(),
            organization: Some("org-1".into()),
            status: AgentStatus::Idle,
            title: "t".into(),
            command: args(&["claude"]),
            cwd: PathBuf::from("/w"),
            cols: 100,
            rows: 30,
        };
        assert!(hosted("ENG-1".into(), hello.clone()).showable);
        let newer = HostHello {
            protocol: PROTOCOL + 1,
            ..hello.clone()
        };
        assert!(!hosted("ENG-1".into(), newer).showable);
        let other = HostHello {
            emulator: "0.0.1".into(),
            ..hello
        };
        assert!(!hosted("ENG-1".into(), other).showable);
    }

    /// A connection nobody listens for counts as refused.
    #[tokio::test(flavor = "current_thread")]
    async fn a_socket_nobody_listens_on_is_refused() {
        let missing = Path::new("/tmp/lt-no-such-host.sock");
        let error = client::ask(missing, ASK_LIMIT).await.unwrap_err();
        assert!(refused(&error), "{error:#}");
    }

    /// A host that holds its lock and accepts but never answers is slow,
    /// not stale: it is listed as unknown, and its socket stays.
    #[tokio::test(flavor = "current_thread")]
    async fn a_slow_host_is_listed_and_not_cleared() {
        let state = scratch("list-slow");
        let agents = Agents::open(&state).unwrap();
        let _claim = agents.claim("ENG-1").unwrap().unwrap();
        let socket = agents.socket("ENG-1").unwrap();
        // Bound, never accepted: the client connects and waits.
        let _listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let listed = list_in(&state, Duration::from_millis(100)).await.unwrap();
        assert_eq!(listed, [unknown("ENG-1".into())]);
        assert!(socket.exists());
    }

    /// Hosts are asked all at once: five that never answer take one wait
    /// together, not five in turn, and are listed in order of identifier.
    #[tokio::test(flavor = "current_thread")]
    async fn hosts_are_asked_at_once_and_listed_in_order() {
        let state = scratch("list-together");
        let agents = Agents::open(&state).unwrap();
        let mut held = Vec::new();
        for identifier in ["ENG-5", "ENG-1", "ABC-3", "ENG-10", "ENG-2"] {
            let claim = agents.claim(identifier).unwrap().unwrap();
            let socket = agents.socket(identifier).unwrap();
            // Bound, never accepted: each ask waits out its limit.
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            held.push((claim, listener));
        }
        let limit = Duration::from_secs(1);
        let started = Instant::now();
        let listed = list_in(&state, limit).await.unwrap();
        let took = started.elapsed();
        // Asked in turn they take 5 s; at once, about one limit.
        assert!(took < limit * 5 / 2, "five slow hosts took {took:?}");
        let identifiers: Vec<&str> = listed.iter().map(|h| h.identifier.as_str()).collect();
        assert_eq!(identifiers, ["ABC-3", "ENG-1", "ENG-10", "ENG-2", "ENG-5"]);
    }

    /// A host that holds its lock but closes the connection without
    /// answering is listed as unknown, so it can still be stopped, and the
    /// rest are listed.
    #[tokio::test(flavor = "current_thread")]
    async fn a_host_that_cannot_be_asked_is_listed_as_unknown() {
        let state = scratch("list-rude");
        let agents = Agents::open(&state).unwrap();
        let _claim = agents.claim("ENG-1").unwrap().unwrap();
        let socket = agents.socket("ENG-1").unwrap();
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let rude = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                drop(stream);
            }
        });
        let listed = list_in(&state, Duration::from_secs(2)).await.unwrap();
        assert_eq!(listed, [unknown("ENG-1".into())]);
        assert!(socket.exists());
        rude.abort();
    }
}
