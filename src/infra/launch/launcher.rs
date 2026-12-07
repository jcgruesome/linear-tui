//! `linear-tui agent launch [--keep-open] <launch file> -- <agent words…>`:
//! run inside the agent's terminal, so everything slow or failing is seen
//! there.
//!
//! In order: take the launch file (deleted before anything else runs);
//! make the worktree (or use the repository, for none); run `setup` in it
//! with `sh -c`; then replace this process with the agent, the prompt its
//! last argument. `worktree_command` and `setup` are the user's own shell
//! text, told the issue in `LINEAR_TUI_ISSUE`, `LINEAR_TUI_BRANCH`,
//! `LINEAR_TUI_TITLE` and `LINEAR_TUI_SLUG`; nothing is ever spliced into
//! them. The agent's words come from the command line, after `--`, and the
//! profile variable reaches the agent alone.
//!
//! A step that fails stops the launch: nothing after it runs, and the
//! failure names the step and any worktree already made, which is left in
//! place. Before anything, the path given is checked to be a launch file
//! linear-tui wrote ([`file::check`]); one that is not is refused untouched.
//! Replacing the process needs a Unix system; elsewhere the launch is
//! refused before the file is read.
//!
//! With `--keep-open` (a cmux workspace's launcher, whose terminal would
//! close with it), a failure is followed by the user's `$SHELL`, started in
//! the worktree left behind (else the repository), so the message stays on
//! screen ([`keep_open`]). The embedded terminal never passes it: its host
//! keeps the last screen already.

use crate::name::{COMMAND, command};
use std::fmt;
use std::path::{Path, PathBuf};

use super::file;

/// A step of the launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "a launch stops before these on Windows")
)]
pub enum Step {
    Reading,
    Worktree,
    Setup,
    Agent,
}

impl Step {
    /// The step as the failure message words it.
    fn doing(self) -> &'static str {
        match self {
            Step::Reading => "reading the launch file",
            Step::Worktree => "making the worktree",
            Step::Setup => "running setup",
            Step::Agent => "starting the agent",
        }
    }
}

/// Why a launch stopped, and the worktree it left behind.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub step: Step,
    pub reason: String,
    /// A worktree made before the step failed, left in place.
    pub left: Option<PathBuf>,
    /// `--keep-open` was given.
    pub keep_open: bool,
    /// Where a kept-open shell starts: the worktree left, else the
    /// repository, when the file was read.
    pub shell_in: Option<PathBuf>,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{COMMAND}: {} failed: {}",
            self.step.doing(),
            self.reason
        )?;
        if let Some(left) = &self.left {
            write!(f, "\nThe worktree {} was left in place.", left.display())?;
        }
        Ok(())
    }
}

const USAGE: &str = concat!(
    "usage: ",
    command!(),
    " agent launch [--keep-open] <launch file> -- <agent words>"
);

/// `agent launch [--keep-open] <launch file> -- <agent words…>`, `args`
/// being what follows `agent launch`; the flag is only ever first. Returns
/// only on failure: on success the process has become the agent.
pub fn launch_from_args(args: &[String]) -> Failure {
    let (keep_open, args) = match args {
        [flag, rest @ ..] if flag == "--keep-open" => (true, rest),
        _ => (false, args),
    };
    let reading = |reason: String| Failure {
        keep_open,
        ..reading(reason)
    };
    let [file, dashes, words @ ..] = args else {
        return reading(USAGE.to_string());
    };
    if dashes != "--" || words.is_empty() {
        return reading(USAGE.to_string());
    }
    let path = Path::new(file);
    let handoff = match checked(path) {
        Ok(handoff) => handoff,
        Err(error) => return reading(format!("{error:#}")),
    };
    let launch = match file::take(path) {
        Ok(launch) => launch,
        Err(error) => return reading(format!("{error:#}")),
    };
    let mut failure = run(&launch, words);
    failure.keep_open = keep_open;
    failure.shell_in = Some(
        failure
            .left
            .clone()
            .unwrap_or_else(|| launch.repository.clone()),
    );
    // The person may not be watching the pane: `agent list` and the issue's
    // row read this record, so a failed launch is told apart from an agent
    // that finished.
    let recorded = crate::core::entity::LaunchFailure {
        step: failure.step.doing().to_string(),
        reason: failure.reason.clone(),
    };
    if let Err(error) = file::record_failure(&handoff, &launch.identifier, &recorded) {
        failure.reason = format!(
            "{} (and recording the failure failed: {error:#})",
            failure.reason
        );
    }
    failure
}

/// Refuse a path that is not a launch file linear-tui wrote, under the
/// state directory the app uses, before it is read or deleted; the
/// launch files' folder when it is one.
#[cfg(unix)]
fn checked(path: &Path) -> anyhow::Result<std::path::PathBuf> {
    let state_dir = crate::infra::disk::snapshot::state_dir()?;
    file::check(path, &state_dir)?;
    Ok(state_dir.join("handoff"))
}

/// Without a Unix system the launcher cannot become the agent, so it
/// touches nothing, the launch file included.
#[cfg(not(unix))]
fn checked(_path: &Path) -> anyhow::Result<std::path::PathBuf> {
    anyhow::bail!("the launcher needs a Unix system")
}

fn reading(reason: String) -> Failure {
    Failure {
        step: Step::Reading,
        reason,
        left: None,
        keep_open: false,
        shell_in: None,
    }
}

/// After a failure with `keep_open`: replace this process with `$SHELL` in
/// `shell_in` (else the current directory); with no `$SHELL`, or one that
/// cannot start, say so and wait for a line on stdin. Returns the exit
/// status for `main` only in that last case (1).
#[cfg(unix)]
pub fn keep_open(failure: &Failure) -> i32 {
    use std::os::unix::process::CommandExt;

    let dir = match &failure.shell_in {
        Some(dir) => dir.clone(),
        None => match std::env::current_dir() {
            Ok(dir) => dir,
            Err(error) => {
                return wait_for_enter(&format!(
                    "linear-tui could not tell where it runs ({error})"
                ));
            }
        },
    };
    let shell = match std::env::var_os("SHELL") {
        Some(shell) if !shell.is_empty() => shell,
        _ => return wait_for_enter("$SHELL is not set"),
    };
    eprintln!(
        "Starting your shell in {}; exit it to close this terminal.",
        dir.display()
    );
    let error = std::process::Command::new(&shell).current_dir(&dir).exec();
    wait_for_enter(&format!(
        "could not start {} in {}: {error}",
        Path::new(&shell).display(),
        dir.display()
    ))
}

/// Say why no shell starts, and wait for a line (or the end of input)
/// before the terminal closes.
#[cfg(unix)]
fn wait_for_enter(why: &str) -> i32 {
    eprintln!("{why}: press Enter to close this terminal.");
    let mut line = String::new();
    if let Err(error) = std::io::stdin().read_line(&mut line) {
        eprintln!("{COMMAND}: reading a line failed: {error}");
    }
    1
}

/// Without a Unix system there is no shell to keep open: the failure's text,
/// already printed, is all there is.
#[cfg(not(unix))]
pub fn keep_open(_failure: &Failure) -> i32 {
    1
}

/// Never reached without a Unix system: [`checked`] refuses first.
#[cfg(not(unix))]
fn run(_launch: &file::LaunchFile, _words: &[String]) -> Failure {
    unreachable!("the launcher refuses before reading without a Unix system")
}

#[cfg(unix)]
fn run(launch: &file::LaunchFile, words: &[String]) -> Failure {
    unix::run(launch, words)
}

#[cfg(unix)]
mod unix {
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus, Stdio};

    use super::{Failure, Step};
    use crate::core::entity::{WorktreePlan, slug};
    use crate::infra::launch::file::LaunchFile;

    /// The variables `worktree_command` and `setup` are told the issue in.
    type IssueVars = [(&'static str, String); 4];

    pub(super) fn run(launch: &LaunchFile, words: &[String]) -> Failure {
        let vars: IssueVars = [
            (crate::name::env::ISSUE, launch.identifier.clone()),
            (crate::name::env::BRANCH, launch.branch.clone()),
            (crate::name::env::TITLE, launch.title.clone()),
            (crate::name::env::SLUG, slug(&launch.branch)),
        ];
        let plan = WorktreePlan::from(launch.worktree.clone());
        let (worktree, made) = match make_worktree(&launch.repository, &plan, &vars) {
            Ok(found) => found,
            Err(failure) => return failure,
        };
        let left = made.then(|| worktree.clone());
        if let Some(setup) = &launch.setup {
            println!("Running setup: {setup}");
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg(setup)
                .current_dir(&worktree)
                .envs(vars.iter().map(|(k, v)| (k, v)));
            if let Err(reason) = run_inherited(&mut command, "setup") {
                return Failure {
                    step: Step::Setup,
                    reason,
                    left,
                    keep_open: false,
                    shell_in: None,
                };
            }
        }
        let reason = become_agent(words, &launch.prompt, &worktree, launch.profile.as_ref());
        Failure {
            step: Step::Agent,
            reason,
            left,
            keep_open: false,
            shell_in: None,
        }
    }

    /// Make the worktree `plan` says, in `repository`: where the agent will
    /// work, and whether a worktree was made there.
    fn make_worktree(
        repository: &Path,
        plan: &WorktreePlan,
        vars: &IssueVars,
    ) -> Result<(PathBuf, bool), Failure> {
        let failed = |reason: String, left: Option<PathBuf>| Failure {
            step: Step::Worktree,
            reason,
            left,
            keep_open: false,
            shell_in: None,
        };
        match plan {
            WorktreePlan::None => Ok((repository.to_path_buf(), false)),
            WorktreePlan::Git {
                path,
                branch,
                remote,
                head,
            } => {
                println!("Making the worktree {}", path.display());
                run_inherited(
                    // A name from the launch file is never read as an option.
                    git(repository).args(["fetch", "--end-of-options", remote]),
                    &format!("`git fetch {remote}`"),
                )
                .map_err(|reason| failed(reason, None))?;
                let start = format!("{remote}/{head}");
                run_inherited(
                    git(repository)
                        .args(["worktree", "add", "--no-track", "-b", branch])
                        .arg("--end-of-options")
                        .arg(path)
                        .arg(&start),
                    &format!("`git worktree add --no-track -b {branch} … {start}`"),
                )
                .map_err(|reason| failed(reason, None))?;
                Ok((path.clone(), true))
            }
            WorktreePlan::Command(command) => {
                println!("Making the worktree: {command}");
                let before = worktrees(repository).map_err(|reason| failed(reason, None))?;
                let mut shell = Command::new("sh");
                shell
                    .arg("-c")
                    .arg(command)
                    .current_dir(repository)
                    .envs(vars.iter().map(|(k, v)| (k, v)));
                let ran = run_inherited(&mut shell, "the worktree command");
                let after = worktrees(repository).map_err(|reason| failed(reason, None))?;
                let added: Vec<PathBuf> =
                    after.into_iter().filter(|w| !before.contains(w)).collect();
                if let Err(reason) = ran {
                    let left = match added.as_slice() {
                        [one] => Some(one.clone()),
                        _ => None,
                    };
                    return Err(failed(reason, left));
                }
                match added.as_slice() {
                    [one] => Ok((one.clone(), true)),
                    [] => Err(failed(
                        "the worktree command must add exactly one worktree, and it added none"
                            .to_string(),
                        None,
                    )),
                    several => Err(failed(
                        format!(
                            "the worktree command must add exactly one worktree, and it added {}: {}",
                            several.len(),
                            several
                                .iter()
                                .map(|w| w.display().to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        None,
                    )),
                }
            }
        }
    }

    /// The repository's worktrees, its own among them, each resolved.
    fn worktrees(repository: &Path) -> Result<Vec<PathBuf>, String> {
        let output = git(repository)
            .args(["worktree", "list", "--porcelain"])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("could not run git: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "`git worktree list` failed in {}: {}",
                repository.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .map(|path| {
                let path = PathBuf::from(path);
                std::fs::canonicalize(&path).unwrap_or(path)
            })
            .collect())
    }

    fn git(repository: &Path) -> Command {
        let mut command = Command::new("git");
        command.arg("-C").arg(repository);
        command
    }

    /// Run `command` in the terminal, its input and output the launcher's,
    /// and say how it failed when it did.
    fn run_inherited(command: &mut Command, what: &str) -> Result<(), String> {
        let status = command
            .status()
            .map_err(|error| format!("could not run {what}: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{what} ended with {}", ended(status)))
        }
    }

    fn ended(status: ExitStatus) -> String {
        match status.code() {
            Some(code) => format!("exit status {code}"),
            None => status.to_string(),
        }
    }

    /// Replace this process with the agent: `words`, then `prompt` as its
    /// last argument, in `worktree`, with the profile variable when given.
    /// Returns only why that failed.
    fn become_agent(
        words: &[String],
        prompt: &str,
        worktree: &Path,
        profile: Option<&(String, PathBuf)>,
    ) -> String {
        let (program, rest) = words
            .split_first()
            .expect("the arguments were checked to hold the agent's words");
        println!("Starting {program}");
        let mut command = Command::new(program);
        command.args(rest).arg(prompt).current_dir(worktree);
        if let Some((variable, folder)) = profile {
            command.env(variable, folder);
        }
        let error = command.exec();
        format!(
            "could not start {program} in {}: {error}",
            worktree.display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The failure names its step, and a worktree left behind on a line of
    /// its own.
    #[test]
    fn a_failure_names_its_step_and_what_it_left() {
        let failure = Failure {
            step: Step::Setup,
            reason: "setup ended with exit status 3".into(),
            left: Some(PathBuf::from("/w/eng-42")),
            keep_open: false,
            shell_in: None,
        };
        assert_eq!(
            failure.to_string(),
            "linear-tui: running setup failed: setup ended with exit status 3\n\
             The worktree /w/eng-42 was left in place."
        );
        let reading = super::reading("x".into());
        assert_eq!(
            reading.to_string(),
            "linear-tui: reading the launch file failed: x"
        );
    }

    /// Without the file, the `--` and the agent's words, nothing is read.
    #[test]
    fn arguments_without_the_agents_words_are_refused() {
        for args in [
            &[][..],
            &["/f.json".to_string()][..],
            &["/f.json".to_string(), "--".to_string()][..],
            &["/f.json".to_string(), "claude".to_string()][..],
        ] {
            let failure = launch_from_args(args);
            assert_eq!(failure.step, Step::Reading, "{args:?}");
            assert_eq!(failure.reason, USAGE);
        }
    }
}
