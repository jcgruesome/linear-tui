//! Agents outside herdr: the user's own command lists them.
//!
//! linear-tui knows nothing of the terminal the agents run in. The `agents`
//! command prints them as JSON in the shape of the herdr plugin's
//! `agents.json`; it is run with `sh -c` in the workspace, off the UI
//! thread, every [`EVERY`] and whenever linear-tui has reason to think the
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
    /// Start running `command` in `workspace`. It stops when this is dropped.
    pub fn start(command: String, workspace: PathBuf) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let (ask, asked) = mpsc::channel();
        let shared = Arc::clone(&latest);
        std::thread::spawn(move || {
            let mut last: Option<Vec<AgentLink>> = None;
            loop {
                let agents = list(&command, &workspace, LIMIT);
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

/// One run of the command. Anything but a clean exit with agents that parse
/// counts as no agents, with a warning in the log.
fn list(command: &str, workspace: &Path, limit: Duration) -> Vec<AgentLink> {
    let spawned = Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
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
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = reader.join().unwrap_or_default();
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const ONE: &str = r#"{"version":1,"agents":[{"pane":"p1","agent":"claude","status":"working","issue":"ENG-42"}]}"#;

    fn here() -> PathBuf {
        std::env::temp_dir()
    }

    /// The command's JSON is read as the herdr plugin's file is.
    #[test]
    fn the_commands_output_lists_the_agents() {
        let agents = list(&format!("printf '%s' '{ONE}'"), &here(), LIMIT);
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].issue.as_deref(), Some("ENG-42"));
        assert_eq!(agents[0].pane, "p1");
    }

    /// A command that fails counts as no agents.
    #[test]
    fn a_failing_command_lists_no_agents() {
        assert!(list(&format!("printf '%s' '{ONE}'; exit 3"), &here(), LIMIT).is_empty());
    }

    /// Output that is not the expected JSON counts as no agents.
    #[test]
    fn unreadable_output_lists_no_agents() {
        assert!(list("echo nonsense", &here(), LIMIT).is_empty());
    }

    /// A command that hangs is stopped at the limit and counts as no agents.
    #[test]
    fn a_hung_command_is_stopped() {
        let started = Instant::now();
        assert!(list("sleep 30", &here(), Duration::from_millis(200)).is_empty());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// The watch hands over the first answer, then nothing until it changes.
    #[test]
    fn the_watch_reports_an_answer_once() {
        let mut watch = CommandWatch::start(format!("printf '%s' '{ONE}'"), here());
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
}
