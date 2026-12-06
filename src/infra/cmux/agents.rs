//! The coding agents in cmux terminals, listed with no `jq`: what
//! `examples/handoff/cmux-agents.sh` does, each call run as a program.
//!
//! For each terminal of `cmux tree --all --json`, in tree order: its
//! processes (`ps -t <tty> -o pid=`), each one's arguments (`ps -p <pid> -o
//! args=`, a failure skipping it: it ended), and the first that is an agent
//! by `entity::agent_named`'s rule; that process's working directory (`lsof
//! -a -d cwd -p <pid> -Fn`), the branch checked out there (`git -C <dir>
//! branch --show-current`), and the issue the branch names. A terminal
//! where any of that is missing lists no agent. cmux reports no agent
//! state, so every agent is `unknown`.

use std::ffi::OsStr;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;

use crate::core::entity::{AgentLink, Cmux};
#[cfg(unix)]
use crate::core::entity::{AgentSource, AgentStatus, TreeTerminal, agent_named, issue_in_branch};

/// How often the agents are listed when nothing asks for it sooner.
const EVERY: Duration = Duration::from_secs(10);

/// How long after being asked they are listed, so that what prompted the
/// asking (a workspace opening, a terminal moving) has settled.
const SETTLE: Duration = Duration::from_millis(750);

/// The agent on one terminal, on the issue its checkout's branch names, or
/// `None`. `git_env` is set for the git call: nothing in production, the
/// person's own git configuration shut out in tests.
#[cfg(unix)]
pub(crate) fn agent_on(
    terminal: &TreeTerminal,
    names: &[String],
    path: &OsStr,
    git_env: &[(&str, &str)],
) -> Option<AgentLink> {
    use super::{CALL_LIMIT, run_program};

    let run = |program: &str, args: &[&str], envs: &[(&str, &str)]| {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        run_program(program, &args, path, envs, CALL_LIMIT).ok()
    };
    let pids = run("ps", &["-t", &terminal.tty, "-o", "pid="], &[])?;
    let (pid, agent) = pids.split_whitespace().find_map(|pid| {
        let args = run("ps", &["-p", pid, "-o", "args="], &[])?;
        agent_named(args.trim_end_matches('\n'), names).map(|agent| (pid.to_string(), agent))
    })?;
    let cwd = run("lsof", &["-a", "-d", "cwd", "-p", &pid, "-Fn"], &[])?
        .lines()
        .find_map(|line| line.strip_prefix('n').map(String::from))
        .filter(|cwd| !cwd.is_empty())?;
    let branch = run("git", &["-C", &cwd, "branch", "--show-current"], git_env)?;
    let issue = issue_in_branch(branch.trim())?;
    Some(AgentLink {
        pane: terminal.surface.clone(),
        workspace: Some(terminal.workspace.clone()),
        workspace_label: Some(terminal.title.clone()),
        agent,
        status: AgentStatus::Unknown,
        cwd: Some(cwd.into()),
        issue: Some(issue),
        source: AgentSource::Cmux,
        window: terminal.window.clone(),
    })
}

/// The agents in cmux terminals now: [`agent_on`] for each terminal of the
/// tree, in tree order, but for the terminal on `own_tty`, linear-tui's own
/// (an agent sharing it, as one suspended in linear-tui's shell, is never
/// listed). cmux failing to answer is an error.
#[cfg(unix)]
pub fn list_with(
    cmux: &Cmux,
    path: &OsStr,
    git_env: &[(&str, &str)],
    own_tty: &str,
) -> Result<Vec<AgentLink>> {
    let tree = super::tree_with(&cmux.program, path)?;
    Ok(tree
        .terminals()
        .iter()
        .filter(|terminal| !crate::core::entity::cmux::same_tty(&terminal.tty, own_tty))
        .filter_map(|terminal| agent_on(terminal, &cmux.names, path, git_env))
        .collect())
}

/// Without Unix there are no cmux terminals to look in.
#[cfg(not(unix))]
pub fn list_with(
    _cmux: &Cmux,
    _path: &OsStr,
    _git_env: &[(&str, &str)],
    _own_tty: &str,
) -> Result<Vec<AgentLink>> {
    anyhow::bail!(super::NEEDS_UNIX)
}

/// linear-tui's own tty, to leave out of the listing.
#[cfg(unix)]
fn own_tty(pid: u32, path: &OsStr) -> Result<String> {
    super::own_tty_with(pid, path)
}

/// Without Unix there is no tty to look up; the listing refuses anyway.
#[cfg(not(unix))]
fn own_tty(_pid: u32, _path: &OsStr) -> Result<String> {
    anyhow::bail!(super::NEEDS_UNIX)
}

/// Lists the agents in cmux in the background and holds the latest answer,
/// as `infra::agents::CommandWatch` does for an `agents` command.
#[derive(Debug)]
pub struct CmuxWatch {
    latest: Arc<Mutex<Option<CmuxAnswer>>>,
    ask: mpsc::Sender<()>,
}

/// What the watch has to say: the agents, and, once when the listing starts
/// failing and once when it works again, a line for the status bar.
#[derive(Debug, Clone, PartialEq)]
pub struct CmuxAnswer {
    pub agents: Vec<AgentLink>,
    /// `Err` the moment the listing starts failing (why), `Ok` the moment
    /// it works again; `None` otherwise.
    pub note: Option<Result<String, String>>,
}

impl CmuxWatch {
    /// Start listing the agents of `cmux`, every [`EVERY`] and [`SETTLE`]
    /// after being asked, on the `PATH` of linear-tui's own environment,
    /// leaving out linear-tui's own terminal. It stops when this is
    /// dropped. A listing that fails counts as no agents and is logged;
    /// the answer says so once when it starts failing and once when it
    /// works again, never on every look.
    #[cfg_attr(
        test,
        allow(dead_code, reason = "a test's runtime never watches the real cmux")
    )]
    pub fn start(cmux: Cmux) -> Self {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let pid = std::process::id();
        Self::from_lister(move || list_with(&cmux, &path, &[], &own_tty(pid, &path)?))
    }

    /// [`CmuxWatch::start`], each listing made by `list`.
    pub(crate) fn from_lister(list: impl Fn() -> Result<Vec<AgentLink>> + Send + 'static) -> Self {
        let latest: Arc<Mutex<Option<CmuxAnswer>>> = Arc::new(Mutex::new(None));
        let (ask, asked) = mpsc::channel();
        let shared = Arc::clone(&latest);
        std::thread::spawn(move || {
            let mut last: Option<Vec<AgentLink>> = None;
            let mut failing = false;
            loop {
                let (agents, note) = match list() {
                    Ok(agents) => {
                        let note =
                            failing.then(|| Ok("The agents in cmux are listed again".to_string()));
                        failing = false;
                        (agents, note)
                    }
                    Err(error) => {
                        tracing::warn!("could not list the agents in cmux: {error:#}");
                        let note = (!failing).then(|| {
                            Err(format!("The agents in cmux could not be listed: {error:#}"))
                        });
                        failing = true;
                        (Vec::new(), note)
                    }
                };
                if last.as_ref() != Some(&agents) || note.is_some() {
                    let mut latest = shared.lock().expect("cmux agents lock");
                    // A note not yet taken is kept until it is.
                    let note = note.or_else(|| latest.take().and_then(|old| old.note));
                    *latest = Some(CmuxAnswer {
                        agents: agents.clone(),
                        note,
                    });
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

    /// The answer, when it changed since the last look.
    pub fn poll(&mut self) -> Option<CmuxAnswer> {
        self.latest.lock().expect("cmux agents lock").take()
    }

    /// List them again soon: an agent was started or moved.
    pub fn ask(&self) {
        let _ = self.ask.send(());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Instant;

    use super::super::support::{GIT_ENV, Lab, STUBS, Term};
    use super::*;

    /// The agents the tests look for.
    fn cmux(lab: &Lab) -> Cmux {
        Cmux {
            program: lab.cmux().display().to_string(),
            names: ["claude", "codex", "pi", "goose"]
                .map(String::from)
                .to_vec(),
        }
    }

    /// The agents listed with the lab's stubs.
    fn listed(lab: &Lab) -> Result<Vec<AgentLink>> {
        let _starting = STUBS.read().unwrap();
        list_with(&cmux(lab), OsStr::new(&lab.path), GIT_ENV, "ttys999")
    }

    /// An agent in a checkout whose branch names an issue is listed, every
    /// field as `cmux-agents.sh` prints it.
    #[test]
    fn an_agent_in_an_issue_checkout_is_listed() {
        let lab = Lab::new("agents-one");
        let cwds = lab.terminals(&[Term::new("claude Work on ENG-1", "feat/eng-1-x")]);
        assert_eq!(
            listed(&lab).unwrap(),
            [AgentLink {
                pane: "surface:0".into(),
                workspace: Some("workspace:1".into()),
                workspace_label: Some("w".into()),
                agent: "claude".into(),
                status: AgentStatus::Unknown,
                cwd: Some(cwds[0].clone()),
                issue: Some("ENG-1".into()),
                source: AgentSource::Cmux,
                window: Some("window:1".into()),
            }]
        );
    }

    /// The terminal on linear-tui's own tty is never listed, though an
    /// agent shares it.
    #[test]
    fn linear_tuis_own_terminal_is_never_listed() {
        let lab = Lab::new("agents-own");
        lab.terminals(&[
            Term::new("claude x", "feat/eng-1-x"),
            Term::new("claude y", "feat/eng-2-y"),
        ]);
        let agents = {
            let _starting = STUBS.read().unwrap();
            list_with(&cmux(&lab), OsStr::new(&lab.path), GIT_ENV, "ttys000").unwrap()
        };
        let issues: Vec<_> = agents.iter().filter_map(|a| a.issue.clone()).collect();
        assert_eq!(issues, ["ENG-2"]);
    }

    /// A terminal with no agent, or an agent on a branch that names no
    /// issue, lists nothing.
    #[test]
    fn a_terminal_with_no_agent_or_no_issue_branch_is_not_listed() {
        let lab = Lab::new("agents-none");
        lab.terminals(&[
            Term::new("vim x", "feat/eng-2-x"),
            Term::new("claude x", "main"),
        ]);
        assert!(listed(&lab).unwrap().is_empty());
    }

    /// An agent behind a login shell, a later process of its terminal, is
    /// found.
    #[test]
    fn an_agent_behind_a_login_shell_is_found() {
        let lab = Lab::new("agents-shell");
        lab.terminals(&[Term::new("-zsh\nclaude x", "feat/eng-3-x")]);
        let agents = listed(&lab).unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].agent, "claude");
    }

    /// A process that ended between the two looks is skipped, and the next
    /// one looked at.
    #[test]
    fn a_process_that_ended_between_two_looks_is_skipped() {
        let lab = Lab::new("agents-ended");
        lab.terminals(&[Term::new("claude x\npi y", "feat/eng-4-x")]);
        lab.end_process(100);
        let agents = listed(&lab).unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].agent, "pi");
    }

    /// An agent whose working directory cannot be read lists nothing.
    #[test]
    fn a_process_with_no_working_directory_is_skipped() {
        let lab = Lab::new("agents-no-cwd");
        lab.terminals(&[Term::new("claude x", "feat/eng-5-x")]);
        lab.forget_cwd(100);
        assert!(listed(&lab).unwrap().is_empty());
    }

    /// Browsers and terminals with no tty are not looked in.
    #[test]
    fn browsers_and_terminals_without_a_tty_are_skipped() {
        let lab = Lab::new("agents-browser");
        lab.terminals(&[Term::new("claude x", "feat/eng-6-x")]);
        lab.tree(
            r#"{"windows":[{"workspaces":[{"ref":"workspace:1","title":"w","panes":[{"surfaces":[
                {"ref":"surface:0","type":"browser","tty":"/dev/ttys000"},
                {"ref":"surface:1","type":"terminal","tty":null}
            ]}]}]}]}"#,
        );
        assert!(listed(&lab).unwrap().is_empty());
        let asked: Vec<String> = lab.calls().into_iter().map(|c| c[0].clone()).collect();
        assert_eq!(asked, ["tree"], "only the tree was asked of cmux");
    }

    /// cmux failing is an error that says cmux did not answer, with what it
    /// said.
    #[test]
    fn cmux_failing_is_an_error_naming_it() {
        let lab = Lab::new("agents-fail");
        lab.fail("tree", "no socket");
        let error = listed(&lab).unwrap_err();
        assert_eq!(format!("{error:#}"), "cmux did not answer: no socket");
    }

    /// The tree is asked for every window, as JSON, with cmux told to be
    /// quiet.
    #[test]
    fn the_tree_is_asked_with_cmux_quiet() {
        let lab = Lab::new("agents-quiet");
        lab.terminals(&[]);
        listed(&lab).unwrap();
        assert_eq!(lab.calls(), [["tree", "--all", "--json"]]);
        assert_eq!(lab.quiet(), ["1"]);
    }

    /// The watch hands over the first answer, then nothing until it changes.
    #[test]
    fn the_watch_hands_over_an_answer_once() {
        let lab = Lab::new("agents-watch");
        lab.terminals(&[Term::new("claude x", "feat/eng-7-x")]);
        let (cmux, path) = (cmux(&lab), lab.path.clone());
        // Each listing starts the stubs once no stub is being written.
        let mut watch = CmuxWatch::from_lister(move || {
            let _starting = STUBS.read().unwrap();
            list_with(&cmux, OsStr::new(&path), GIT_ENV, "ttys999")
        });
        let started = Instant::now();
        let first = loop {
            if let Some(answer) = watch.poll() {
                break answer;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no answer");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(first.agents.len(), 1);
        assert_eq!(first.note, None);
        assert!(watch.poll().is_none());
    }

    /// Wait for the watch's next answer.
    fn next_answer(watch: &mut CmuxWatch) -> CmuxAnswer {
        let started = Instant::now();
        loop {
            if let Some(answer) = watch.poll() {
                return answer;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A listing that starts failing is said once, and once when it works
    /// again; a failure that goes on says nothing more.
    #[test]
    fn a_failing_listing_is_said_once_and_its_recovery_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let looks = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&looks);
        // Fails on the second and third looks, works on the others.
        let mut watch =
            CmuxWatch::from_lister(move || match counted.fetch_add(1, Ordering::SeqCst) {
                1 | 2 => anyhow::bail!("cmux did not answer: no socket"),
                _ => Ok(Vec::new()),
            });
        assert_eq!(next_answer(&mut watch).note, None);
        watch.ask();
        assert_eq!(
            next_answer(&mut watch).note,
            Some(Err(
                "The agents in cmux could not be listed: cmux did not answer: no socket".into()
            ))
        );
        watch.ask();
        while looks.load(Ordering::SeqCst) < 3 {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            watch.poll().is_none(),
            "a failure that goes on says nothing more"
        );
        watch.ask();
        assert_eq!(
            next_answer(&mut watch).note,
            Some(Ok("The agents in cmux are listed again".into()))
        );
    }
}
