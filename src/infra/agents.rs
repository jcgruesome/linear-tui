//! Agents outside herdr: the user's own command lists them.
//!
//! lineup knows nothing of the terminal the agents run in. The `agents`
//! command prints them as JSON in the shape of the herdr plugin's
//! `agents.json`; it is run with `sh -c` in the workspace, off the UI
//! thread, every [`EVERY`] and whenever lineup has reason to think the
//! list changed.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::core::entity::{AgentLink, AgentSource};

/// How often the command is run when nothing asks for it sooner.
const EVERY: Duration = Duration::from_secs(10);

/// How long one run of the command gets.
const LIMIT: Duration = Duration::from_secs(5);

/// How long after being asked the command is run, so that what prompted the
/// asking (a pane opening, a pane moving) has settled.
const SETTLE: Duration = Duration::from_millis(750);

/// Runs the `agents` command in the background and holds its latest answer.
#[derive(Debug)]
pub struct CommandWatch {
    latest: Arc<Mutex<Option<Vec<AgentLink>>>>,
    ask: mpsc::Sender<()>,
}

impl CommandWatch {
    /// Start running `command` in `workspace`, telling it the agents'
    /// programs in `LINEUP_AGENT_COMMANDS`. It stops when this is dropped.
    pub fn start(command: String, workspace: PathBuf, commands: String) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let (ask, asked) = mpsc::channel();
        let shared = Arc::clone(&latest);
        std::thread::spawn(move || {
            let mut last: Option<Vec<AgentLink>> = None;
            loop {
                let agents = list(&command, &workspace, &commands, LIMIT);
                if last.as_ref() != Some(&agents) {
                    *shared.lock().expect("agents lock") = Some(agents.clone());
                    last = Some(agents);
                }
                match asked.recv_timeout(EVERY) {
                    Ok(()) => std::thread::sleep(SETTLE),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Self { latest, ask }
    }

    /// The agents, when the command's answer changed since the last look.
    pub fn poll(&mut self) -> Option<Vec<AgentLink>> {
        self.latest.lock().expect("agents lock").take()
    }

    /// Run the command again soon: an agent was started or moved.
    pub fn ask(&self) {
        let _ = self.ask.send(());
    }
}

/// One run of the command, with `commands` (the agents' programs, by spaces)
/// in `LINEUP_AGENT_COMMANDS`. Anything but a clean exit with agents that
/// parse counts as no agents, with a warning in the log.
fn list(command: &str, workspace: &Path, commands: &str, limit: Duration) -> Vec<AgentLink> {
    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(command)
        .current_dir(workspace)
        .envs(crate::name::twinned([(
            crate::name::env::AGENT_COMMANDS,
            commands,
        )]))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // A group of its own, so stopping the command stops what it started too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    let spawned = shell.spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            tracing::warn!(%error, "could not run the agents command");
            return Vec::new();
        }
    };
    // Read on another thread, so a command that fills the pipe cannot stall.
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                stop(&mut child);
                let _ = child.wait();
                break None;
            }
        }
    };
    // A stopped command's output is not read: something it started could
    // still hold the pipe open, and the reader ends when the pipe closes.
    let text = match status {
        Some(_) => reader.join().unwrap_or_default(),
        None => String::new(),
    };
    match status {
        Some(status) if status.success() => crate::infra::herdr::parse_agents(&text)
            .inspect_err(|error| tracing::warn!("unreadable agents command output: {error:#}"))
            .unwrap_or_default()
            .into_iter()
            .map(|agent| AgentLink {
                source: AgentSource::Command,
                ..agent
            })
            .collect(),
        Some(status) => {
            tracing::warn!(%status, "the agents command failed");
            Vec::new()
        }
        None => {
            tracing::warn!("the agents command did not answer in time and was stopped");
            Vec::new()
        }
    }
}

/// Kill the command and every process in its group.
#[cfg(unix)]
fn stop(child: &mut std::process::Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let group = Pid::from_child(child);
    if let Err(error) = kill_process_group(group, Signal::KILL) {
        tracing::warn!(%error, "could not stop the agents command");
    }
}

/// Kill the command. Windows has no process groups to kill with it.
#[cfg(not(unix))]
fn stop(child: &mut std::process::Child) {
    if let Err(error) = child.kill() {
        tracing::warn!(%error, "could not stop the agents command");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const ONE: &str = r#"{"version":1,"agents":[{"pane":"p1","agent":"claude","status":"working","issue":"ENG-42"}]}"#;

    /// What the tests tell the command its agents are.
    const COMMANDS: &str = "claude codex";

    fn here() -> PathBuf {
        std::env::temp_dir()
    }

    /// The command's JSON is read as the herdr plugin's file is.
    #[test]
    fn the_commands_output_lists_the_agents() {
        let agents = list(&format!("printf '%s' '{ONE}'"), &here(), COMMANDS, LIMIT);
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].issue.as_deref(), Some("ENG-42"));
        assert_eq!(agents[0].pane, "p1");
    }

    /// A command that fails counts as no agents.
    #[test]
    fn a_failing_command_lists_no_agents() {
        assert!(
            list(
                &format!("printf '%s' '{ONE}'; exit 3"),
                &here(),
                COMMANDS,
                LIMIT
            )
            .is_empty()
        );
    }

    /// Output that is not the expected JSON counts as no agents.
    #[test]
    fn unreadable_output_lists_no_agents() {
        assert!(list("echo nonsense", &here(), COMMANDS, LIMIT).is_empty());
    }

    /// A command that hangs is stopped at the limit and counts as no agents.
    #[test]
    fn a_hung_command_is_stopped() {
        let started = Instant::now();
        assert!(list("sleep 30", &here(), COMMANDS, Duration::from_millis(200)).is_empty());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// What a hung command started is stopped with it, not left running.
    #[test]
    fn a_hung_command_takes_what_it_started_with_it() {
        let noted =
            std::env::temp_dir().join(format!("lineup-agents-hung-{}.pid", std::process::id()));
        let command = format!("sleep 30 & echo $! > '{}'; wait", noted.display());
        assert!(list(&command, &here(), COMMANDS, Duration::from_millis(500)).is_empty());

        let pid: i32 = std::fs::read_to_string(&noted)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        std::fs::remove_file(&noted).unwrap();
        let pid = rustix::process::Pid::from_raw(pid).unwrap();
        // The kill is sent before `list` returns; the process ends just after.
        let started = Instant::now();
        while rustix::process::test_kill_process(pid).is_ok() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "the sleep outlived the command"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The watch hands over the first answer, then nothing until it changes.
    #[test]
    fn the_watch_reports_an_answer_once() {
        let mut watch =
            CommandWatch::start(format!("printf '%s' '{ONE}'"), here(), COMMANDS.into());
        let started = Instant::now();
        let first = loop {
            if let Some(agents) = watch.poll() {
                break agents;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(first.len(), 1);
        assert!(watch.poll().is_none());
    }

    /// The command learns which programs are agents from its environment.
    #[test]
    fn the_command_is_told_every_agents_command() {
        let command = r#"printf '{"version":1,"agents":[{"pane":"p","agent":"x","status":"idle","issue":"%s"}]}' "$LINEUP_AGENT_COMMANDS""#;
        let agents = list(command, &here(), "claude codex mytool", LIMIT);
        assert_eq!(agents.len(), 1, "{agents:?}");
        assert_eq!(agents[0].issue.as_deref(), Some("claude codex mytool"));
    }
}
