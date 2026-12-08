//! `lineup agent start / list / stop`: coding agents that lineup
//! runs in host processes of its own, which outlive it and the terminal.
//!
//! None of them asks Linear, so they work signed out and offline.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::Host;
use super::args::Args;
use super::issue::output;
use crate::core::entity::Hosted;
use crate::core::message::Message;
use crate::core::usecase;
use crate::name::{COMMAND, command};

const START_USAGE: &str = concat!(
    command!(),
    " agent start <ISSUE> [--cwd <dir>] -- <command…>"
);
const LIST_USAGE: &str = concat!(command!(), " agent list [--json]");
const STOP_USAGE: &str = concat!(command!(), " agent stop <ISSUE>");

/// What `agent list` says after the state of a host it cannot show.
const ANOTHER_VERSION: &str = " (started by another version: stop and start it to show it)";

pub async fn run(args: &[String], host: &impl Host) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        bail!("Usage: {COMMAND} agent <start|list|stop> …");
    };
    let out = match command.as_str() {
        "start" => start(rest, host).await?,
        "list" => list(rest, host).await?,
        "stop" => stop(rest, host).await?,
        other => bail!("unknown command: agent {other}"),
    };
    println!("{}", out.trim_end());
    Ok(())
}

/// `agent start`: run the command after `--` on the issue, in `--cwd` or
/// the current directory, in a host process that outlives lineup.
///
/// Covers: agent::start
async fn start(args: &[String], host: &impl Host) -> Result<String> {
    let usage = || anyhow::anyhow!("Usage: {START_USAGE}");
    let dashes = args.iter().position(|arg| arg == "--").ok_or_else(usage)?;
    let (head, command) = (&args[..dashes], &args[dashes + 1..]);
    if command.is_empty() {
        return Err(usage());
    }
    let args = Args::parse(head, &[], &["cwd"])?;
    let [key] = args.positionals::<1>(START_USAGE)?;
    let cwd = absolute(Path::new(args.value("cwd").unwrap_or(".")))?;
    let hosted = host.hosted().await?;
    let organization = host.acting_organization().map(|org| org.id.to_string());
    let request = usecase::agent::start(
        &hosted,
        key,
        &cwd,
        host.is_dir(&cwd),
        command,
        organization.as_deref(),
    )?;
    let Message::HostStarted(started) = host.agent(request).await? else {
        bail!("unexpected answer to starting an agent");
    };
    Ok(format!(
        "{}: agent started ({})",
        started.identifier,
        one_line(&started.command)
    ))
}

/// `agent list`: every hosted agent, running or exited, shown by the
/// agent's own words (not the launcher a hand-off ran); `--json` keeps the
/// host's command whole and names the agent in `agent`.
///
/// Covers: agent::list
async fn list(args: &[String], host: &impl Host) -> Result<String> {
    let args = Args::parse(args, &["json"], &[])?;
    args.positionals::<0>(LIST_USAGE)?;
    let hosted = host.hosted().await?;
    let listed = usecase::agent::list(&hosted);
    let mut value = serde_json::to_value(&listed).context("writing the hosted agents as JSON")?;
    let entries = value
        .as_array_mut()
        .expect("a list of hosted agents is a JSON array");
    for (entry, hosted) in entries.iter_mut().zip(&listed) {
        let agent = hosted.link().agent;
        entry
            .as_object_mut()
            .expect("a hosted agent is a JSON object")
            .insert("agent".into(), agent.into());
    }
    Ok(output(&args, table(&listed), value))
}

/// `agent stop`: end the issue's hosted agent and everything it started.
///
/// Covers: agent::stop
async fn stop(args: &[String], host: &impl Host) -> Result<String> {
    let args = Args::parse(args, &[], &[])?;
    let [key] = args.positionals::<1>(STOP_USAGE)?;
    let hosted = host.hosted().await?;
    let request = usecase::agent::stop(&hosted, key)?;
    let Message::HostStopped(identifier) = host.agent(request).await? else {
        bail!("unexpected answer to stopping an agent");
    };
    Ok(format!("{identifier}: agent stopped"))
}

/// `dir` made absolute against the current directory, so the host, which
/// runs elsewhere, starts the agent where it was asked.
fn absolute(dir: &Path) -> Result<PathBuf> {
    std::path::absolute(dir).with_context(|| format!("finding the directory {}", dir.display()))
}

/// The hosted agents as a Markdown table, or a line saying there are none.
fn table(listed: &[&Hosted]) -> String {
    if listed.is_empty() {
        return "No hosted agents.".to_string();
    }
    let mut out =
        String::from("| Issue | State | Command | Directory |\n| --- | --- | --- | --- |\n");
    for hosted in listed {
        let mut state = match &hosted.launch_failed {
            Some(failed) => format!("launch failed ({})", failed.step),
            None => hosted.status.label().to_string(),
        };
        if !hosted.showable && hosted.status != crate::core::entity::AgentStatus::Unknown {
            state.push_str(ANOTHER_VERSION);
        }
        out.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            cell(&hosted.identifier),
            cell(&state),
            cell(&one_line(hosted.agent_words())),
            cell(&hosted.cwd.display().to_string()),
        ));
    }
    out
}

/// The widest a command is shown, in terminal columns.
const COMMAND_WIDTH: usize = 60;

/// A command as a person reads it on one line: each argument's runs of
/// whitespace, newlines included, become one space, and the whole is cut to
/// `COMMAND_WIDTH` columns, ending in `…` when cut. A hand-off passes the
/// whole prompt as an argument; `--json` keeps it whole.
fn one_line(command: &[String]) -> String {
    let joined = command
        .iter()
        .map(|arg| arg.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" ");
    if joined.width() <= COMMAND_WIDTH {
        return joined;
    }
    let mut out = String::new();
    let mut used = 0;
    for c in joined.chars() {
        let width = c.width().unwrap_or(0);
        if used + width + 1 > COMMAND_WIDTH {
            break;
        }
        out.push(c);
        used += width;
    }
    out.push('\u{2026}');
    out
}

/// Text that stays inside one cell of a Markdown table.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;
    use crate::core::entity::{
        AgentLink, AgentStatus, HostStart, Instance, Organization, OrganizationId,
    };
    use crate::core::usecase::Request;
    use crate::interface::cli::Linear;

    /// Linear, which the agent commands never ask.
    struct NoLinear;

    impl Linear for NoLinear {
        async fn execute(&self, request: Request) -> Message {
            panic!("the agent commands asked Linear for {request:?}")
        }
    }

    /// The world as a test sets it up: the hosted agents, whether every
    /// directory exists, and the requests the commands made.
    struct FakeHost {
        hosted: Vec<Hosted>,
        dirs_exist: bool,
        sent: RefCell<Vec<usecase::agent::Request>>,
    }

    impl FakeHost {
        fn new(hosted: Vec<Hosted>) -> Self {
            Self {
                hosted,
                dirs_exist: true,
                sent: RefCell::new(Vec::new()),
            }
        }
    }

    impl Host for FakeHost {
        type Linear = NoLinear;

        fn survey(&self, _: bool) -> Result<crate::core::usecase::settings::Survey> {
            unreachable!("no migration here")
        }
        fn migrate(
            &self,
            _: &crate::core::usecase::settings::Survey,
            _: &crate::core::usecase::settings::Plan,
        ) -> Result<()> {
            unreachable!("no migration here")
        }
        fn migrated_from(&self) -> Option<String> {
            None
        }

        async fn linear(&self) -> Result<NoLinear> {
            panic!("the agent commands asked to sign in")
        }
        fn workspace_of(&self, _cwd: &Path) -> PathBuf {
            unreachable!("the agent commands have no workspace")
        }
        fn instances(&self, _workspace: &Path) -> Result<Vec<Instance>> {
            unreachable!("the agent commands read no instances")
        }
        fn snapshot_file(&self, _workspace: &Path, _pid: u32) -> Result<PathBuf> {
            unreachable!("the agent commands read no snapshots")
        }
        fn state_dir(&self) -> Result<PathBuf> {
            unreachable!("the agent commands go through the host for state")
        }
        fn acting_organization(&self) -> Option<Organization> {
            Some(Organization {
                id: OrganizationId::new("org-1"),
                name: "Org".into(),
                url_key: "org".into(),
            })
        }
        fn now(&self) -> u64 {
            0
        }
        fn handoff_settings(&self, _: &Path) -> Result<crate::core::entity::HandoffSettings> {
            unreachable!("no hand-off is run here")
        }
        fn panes(&self) -> bool {
            unreachable!("no hand-off is run here")
        }
        async fn agents(&self) -> Result<Vec<AgentLink>> {
            unreachable!("the agent commands read hosted agents alone")
        }
        async fn hosted(&self) -> Result<Vec<Hosted>> {
            Ok(self.hosted.clone())
        }
        fn is_dir(&self, _dir: &Path) -> bool {
            self.dirs_exist
        }
        async fn agent(&self, request: usecase::agent::Request) -> Result<Message> {
            self.sent.borrow_mut().push(request.clone());
            Ok(match request {
                usecase::agent::Request::StartHost(start) => Message::HostStarted(Box::new(start)),
                usecase::agent::Request::StopHost { identifier } => {
                    Message::HostStopped(identifier)
                }
                other => panic!("the agent commands asked for {other:?}"),
            })
        }
        fn settings(&self) -> Result<crate::core::entity::Settings> {
            unreachable!("the agent commands read no settings")
        }
        fn write_setting(
            &self,
            _change: &crate::core::usecase::settings::Change,
        ) -> Result<crate::core::entity::Settings> {
            unreachable!("the agent commands write no settings")
        }
        fn settings_directory(&self, _directory: &str) -> Result<String> {
            unreachable!("the agent commands file no settings")
        }
        fn named_directory(&self, _directory: &str) -> Result<String> {
            unreachable!("the agent commands file no settings")
        }
    }

    /// A directory at the root, spelled as an absolute path where the tests
    /// run: Windows wants a drive before the root.
    fn at_root(name: &str) -> String {
        if cfg!(windows) {
            format!("C:\\{name}")
        } else {
            format!("/{name}")
        }
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_string()).collect()
    }

    fn hosted(identifier: &str, status: AgentStatus, showable: bool) -> Hosted {
        Hosted {
            identifier: identifier.into(),
            organization: Some("org-1".into()),
            command: args(&["claude", "--verbose"]),
            cwd: PathBuf::from(format!("/w/{identifier}")),
            status,
            title: "t".into(),
            showable,
            launch_failed: None,
        }
    }

    /// `agent start` asks for a host with the command after `--`.
    #[tokio::test]
    async fn start_asks_for_a_host_with_the_command_after_the_dashes() {
        let host = FakeHost::new(Vec::new());
        let dir = at_root("w");
        let out = start(
            &args(&["eng-42", "--cwd", &dir, "--", "claude", "--verbose"]),
            &host,
        )
        .await
        .unwrap();
        assert_eq!(out, "ENG-42: agent started (claude --verbose)");
        assert_eq!(
            host.sent.borrow().as_slice(),
            [usecase::agent::Request::StartHost(HostStart {
                identifier: "ENG-42".into(),
                cwd: PathBuf::from(&dir),
                command: args(&["claude", "--verbose"]),
                organization: Some("org-1".into()),
            })]
        );
    }

    /// `agent start` without `--cwd` starts in the current directory.
    #[tokio::test]
    async fn start_defaults_to_the_current_directory() {
        let host = FakeHost::new(Vec::new());
        start(&args(&["ENG-42", "--", "claude"]), &host)
            .await
            .unwrap();
        let sent = host.sent.borrow();
        let [usecase::agent::Request::StartHost(started)] = sent.as_slice() else {
            panic!("sent {sent:?}");
        };
        assert_eq!(started.cwd, std::env::current_dir().unwrap());
    }

    /// `agent start` with no command says how it is used.
    #[tokio::test]
    async fn start_without_a_command_says_how_it_is_used() {
        let host = FakeHost::new(Vec::new());
        for bare in [
            &["ENG-42"][..],
            &["ENG-42", "--"],
            &["ENG-42", "--cwd", "/w"],
        ] {
            let err = start(&args(bare), &host).await.unwrap_err();
            assert_eq!(
                err.to_string(),
                "Usage: lineup agent start <ISSUE> [--cwd <dir>] -- <command…>",
                "{bare:?}"
            );
        }
        assert!(host.sent.borrow().is_empty());
    }

    /// `agent start` in a directory that does not exist is refused, and
    /// starts nothing.
    #[tokio::test]
    async fn start_in_a_missing_directory_is_refused() {
        let host = FakeHost {
            dirs_exist: false,
            ..FakeHost::new(Vec::new())
        };
        let dir = at_root("nope");
        let err = start(&args(&["ENG-42", "--cwd", &dir, "--", "claude"]), &host)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), format!("No such directory: {dir}"));
        assert!(host.sent.borrow().is_empty());
    }

    /// `agent list` is a table of issue, state, command, and directory.
    #[tokio::test]
    async fn list_is_a_table() {
        let host = FakeHost::new(vec![
            hosted("ENG-7", AgentStatus::Done, false),
            hosted("ENG-42", AgentStatus::Blocked, true),
        ]);
        let out = list(&[], &host).await.unwrap();
        assert_eq!(
            out,
            "| Issue | State | Command | Directory |\n\
             | --- | --- | --- | --- |\n\
             | ENG-42 | waiting for you | claude --verbose | /w/ENG-42 |\n\
             | ENG-7 | done (started by another version: stop and start it to show it) \
             | claude --verbose | /w/ENG-7 |\n"
        );
    }

    /// `agent list` with nothing hosted says so.
    #[tokio::test]
    async fn list_with_nothing_says_so() {
        let host = FakeHost::new(Vec::new());
        assert_eq!(list(&[], &host).await.unwrap(), "No hosted agents.");
    }

    /// `agent list --json` is an array of what a host says.
    #[tokio::test]
    async fn list_json_is_an_array() {
        let host = FakeHost::new(vec![hosted("ENG-42", AgentStatus::Working, true)]);
        let out = list(&args(&["--json"]), &host).await.unwrap();
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            value,
            json!([{
                "identifier": "ENG-42",
                "organization": "org-1",
                "command": ["claude", "--verbose"],
                "agent": "claude",
                "cwd": "/w/ENG-42",
                "status": "working",
                "title": "t",
                "showable": true,
                "launch_failed": null
            }])
        );
    }

    /// An agent lineup's launcher became is listed by the agent's own
    /// words and named after it; `--json` keeps the host's command whole.
    #[tokio::test]
    async fn agent_list_names_a_launchers_agent() {
        let launched = Hosted {
            command: args(&[
                "/x/lineup",
                "agent",
                "launch",
                "/s/f.json",
                "--",
                "claude",
                "--x",
            ]),
            ..hosted("ENG-42", AgentStatus::Working, true)
        };
        let host = FakeHost::new(vec![launched]);
        let table = list(&[], &host).await.unwrap();
        assert!(
            table.contains("| ENG-42 | working | claude --x | /w/ENG-42 |"),
            "{table}"
        );
        let json: serde_json::Value =
            serde_json::from_str(&list(&args(&["--json"]), &host).await.unwrap()).unwrap();
        assert_eq!(json[0]["agent"], "claude");
        assert_eq!(json[0]["command"].as_array().unwrap().len(), 7);
    }

    /// An agent whose launch failed is listed as a failed launch with its
    /// step, not as done, and `--json` carries the step and the reason.
    #[tokio::test]
    async fn agent_list_says_a_launch_failed() {
        let failed = Hosted {
            launch_failed: Some(crate::core::entity::LaunchFailure {
                step: "running setup".into(),
                reason: "setup ended with exit status 1".into(),
            }),
            ..hosted("ENG-42", AgentStatus::Done, true)
        };
        let host = FakeHost::new(vec![failed]);
        let table = list(&[], &host).await.unwrap();
        assert!(
            table.contains("| ENG-42 | launch failed (running setup) |"),
            "{table}"
        );
        let json: serde_json::Value =
            serde_json::from_str(&list(&args(&["--json"]), &host).await.unwrap()).unwrap();
        assert_eq!(json[0]["launch_failed"]["step"], "running setup");
        assert_eq!(
            json[0]["launch_failed"]["reason"],
            "setup ended with exit status 1"
        );
        assert_eq!(json[0]["status"], "done");
    }

    /// A prompt of 500 characters on many lines, as a hand-off passes.
    fn long_prompt() -> String {
        (0..10)
            .map(|i| format!("line {i}: {}", "word ".repeat(9)))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// A long, multi-line command reads as one line, cut to 60 columns.
    #[test]
    fn a_long_command_reads_as_one_line() {
        let line = one_line(&args(&["claude", "a\n  b\tc", "short"]));
        assert_eq!(line, "claude a b c short");
        let prompt = long_prompt();
        assert!(prompt.chars().count() >= 500);
        let line = one_line(&["claude".to_string(), prompt]);
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(line.width(), COMMAND_WIDTH);
        assert!(line.starts_with("claude line 0: word word"), "{line}");
        assert!(line.ends_with('\u{2026}'), "{line}");
        // Wide characters count two columns each.
        let wide = one_line(&args(&[&"\u{65e5}".repeat(40)]));
        assert!(wide.width() <= COMMAND_WIDTH, "{wide}");
    }

    /// A hand-off's long prompt makes one table row and a one-line start
    /// message, and `--json` keeps it whole.
    #[tokio::test]
    async fn a_long_prompt_is_one_line_but_whole_in_json() {
        let prompt = long_prompt();
        let host = FakeHost::new(Vec::new());
        let out = start(
            &args(&["ENG-42", "--cwd", "/w", "--", "claude", &prompt]),
            &host,
        )
        .await
        .unwrap();
        assert_eq!(out.lines().count(), 1, "{out}");
        let long = Hosted {
            command: vec!["claude".to_string(), prompt.clone()],
            ..hosted("ENG-42", AgentStatus::Working, true)
        };
        let host = FakeHost::new(vec![long]);
        let table = list(&[], &host).await.unwrap();
        assert_eq!(table.lines().count(), 3, "{table}");
        let json: serde_json::Value =
            serde_json::from_str(&list(&args(&["--json"]), &host).await.unwrap()).unwrap();
        assert_eq!(json[0]["command"][1], prompt.as_str());
    }

    /// `agent stop` says which agent it stopped.
    #[tokio::test]
    async fn stop_says_what_it_stopped() {
        let host = FakeHost::new(vec![hosted("ENG-42", AgentStatus::Working, true)]);
        let out = stop(&args(&["eng-42"]), &host).await.unwrap();
        assert_eq!(out, "ENG-42: agent stopped");
        assert_eq!(
            host.sent.borrow().as_slice(),
            [usecase::agent::Request::StopHost {
                identifier: "ENG-42".into()
            }]
        );
    }

    /// `agent stop` on an issue nobody hosts fails and asks nothing.
    #[tokio::test]
    async fn stop_on_an_issue_nobody_hosts_fails() {
        let host = FakeHost::new(vec![hosted("ENG-42", AgentStatus::Working, true)]);
        let err = stop(&args(&["ENG-7"]), &host).await.unwrap_err();
        assert_eq!(err.to_string(), "No hosted agent is working on ENG-7");
        assert!(host.sent.borrow().is_empty());
    }
}
