//! Handing an issue off to a coding agent: running the command the user
//! configured, which opens a terminal pane and starts the agent there.
//!
//! linear-tui knows nothing of terminals, checkouts, or agents. It writes
//! the agent's first message to a file only the user can read, and runs the
//! command with `sh -c` in the workspace, the issue's details in
//! `LINEAR_TUI_*` environment variables, never spliced into the command's
//! text. The command is expected to return once the pane is open.

#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::time::Duration;

use anyhow::Result;

use crate::core::entity::Launch;

/// How long the command gets to open its pane.
#[cfg(unix)]
pub const LIMIT: Duration = Duration::from_secs(30);

/// The most of the command's stderr line shown to the user, in characters.
#[cfg(unix)]
const SHOWN: usize = 200;

/// How long a prompt file is kept. The command may delete its own sooner.
#[cfg(unix)]
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// Run the hand-off command for `launch`. Returns once it has exited.
#[cfg(unix)]
pub async fn launch(launch: &Launch) -> Result<()> {
    use crate::infra::disk::snapshot;
    let state_dir = snapshot::state_dir()?;
    let workspace = snapshot::workspace_of(&std::env::current_dir()?);
    launch_in(launch, &state_dir, &workspace, LIMIT).await
}

/// Run the hand-off command for `launch`. Returns once it has exited.
#[cfg(not(unix))]
pub async fn launch(_launch: &Launch) -> Result<()> {
    anyhow::bail!("hand-off needs a Unix shell")
}

/// The same, with the directories and limit named, for tests.
#[cfg(unix)]
async fn launch_in(
    launch: &Launch,
    state_dir: &Path,
    workspace: &Path,
    limit: Duration,
) -> Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};

    let dir = state_dir.join("handoff");
    let millis = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let name = format!("{}-{millis}", launch.identifier);
    let prompt = dir.join(format!("{name}.md"));
    crate::private_file::write(&prompt, launch.prompt.as_bytes())?;
    clear_old(&dir);
    let envs: [(&str, &std::ffi::OsStr); 6] = [
        ("LINEAR_TUI_ISSUE", launch.identifier.as_ref()),
        ("LINEAR_TUI_TITLE", launch.title.as_ref()),
        ("LINEAR_TUI_URL", launch.url.as_ref()),
        ("LINEAR_TUI_BRANCH", launch.branch.as_ref()),
        ("LINEAR_TUI_PROMPT_FILE", prompt.as_ref()),
        ("LINEAR_TUI_WORKSPACE", workspace.as_ref()),
    ];
    run(&launch.command, &envs, &dir, &name, workspace, limit).await
}

/// Run the show command for `show`: it brings an agent beside linear-tui,
/// or sends it back. Returns once it has exited.
#[cfg(unix)]
pub async fn show(show: &crate::core::entity::Show) -> Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::infra::disk::snapshot;
    let dir = snapshot::state_dir()?.join("handoff");
    let workspace = snapshot::workspace_of(&std::env::current_dir()?);
    let millis = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let name = format!("{}-show-{millis}", show.identifier);
    let envs: [(&str, &std::ffi::OsStr); 3] = [
        ("LINEAR_TUI_ISSUE", show.identifier.as_ref()),
        ("LINEAR_TUI_PANE", show.pane.as_ref()),
        ("LINEAR_TUI_WORKSPACE", workspace.as_ref()),
    ];
    run(&show.command, &envs, &dir, &name, &workspace, LIMIT).await
}

/// Run the show command for `show`.
#[cfg(not(unix))]
pub async fn show(_show: &crate::core::entity::Show) -> Result<()> {
    anyhow::bail!("showing an agent needs a Unix shell")
}

/// Run `command` with `sh -c` in `workspace`, `envs` set, and wait for it up
/// to `limit`. A failure carries the first line the command wrote to stderr.
#[cfg(unix)]
async fn run(
    command: &str,
    envs: &[(&str, &std::ffi::OsStr)],
    dir: &Path,
    name: &str,
    workspace: &Path,
    limit: Duration,
) -> Result<()> {
    use std::process::Stdio;

    use anyhow::{Context, bail};

    // What the command says on stderr goes to a file rather than a pipe: a
    // process the command leaves running in the background would hold a
    // pipe open, and a pane that opened would look like a command that hung.
    let stderr_path = dir.join(format!(".{name}.stderr"));
    let stderr = crate::private_file::open_append(&stderr_path)
        .with_context(|| format!("could not create {}", stderr_path.display()))?;
    let child = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(workspace)
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .kill_on_drop(true)
        .spawn();
    let outcome = match child {
        Ok(mut child) => tokio::time::timeout(limit, child.wait()).await,
        Err(error) => {
            let _ = std::fs::remove_file(&stderr_path);
            return Err(error).context("could not run sh");
        }
    };
    // Bytes, not text: a message that is not valid UTF-8 is still shown.
    let said = std::fs::read(&stderr_path).unwrap_or_default();
    let said = String::from_utf8_lossy(&said);
    let _ = std::fs::remove_file(&stderr_path);
    let Ok(status) = outcome else {
        bail!(
            "the command did not answer within {} seconds and was stopped; whether a pane \
             opened is unknown, so check for one before trying again",
            limit.as_secs_f32()
        );
    };
    let status = status.context("could not wait for the command")?;
    if status.success() {
        return Ok(());
    }
    if let Some(line) = said.lines().map(str::trim).find(|l| !l.is_empty()) {
        bail!("{}", capped(line));
    }
    match status.code() {
        Some(code) => bail!("the command exited with status {code}"),
        None => bail!("the command was stopped by a signal"),
    }
}

/// `line`, cut to its first [`SHOWN`] characters with a `…` when longer.
#[cfg(unix)]
fn capped(line: &str) -> String {
    match line.char_indices().nth(SHOWN) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_string(),
    }
}

/// Delete the prompt files in `dir` older than [`KEEP`]. A file that cannot
/// be read or deleted is left for next time, with a warning in the log.
#[cfg(unix)]
fn clear_old(dir: &Path) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            return tracing::warn!(%error, dir = %dir.display(), "could not list prompt files");
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > KEEP);
        if old && let Err(error) = std::fs::remove_file(&path) {
            tracing::warn!(%error, path = %path.display(), "could not delete an old prompt file");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{Instant, SystemTime};

    use crate::core::entity::Launch;

    /// An empty directory for one test, standing in for both the state
    /// directory and the workspace.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("linear-tui-handoff-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(&dir).unwrap()
    }

    /// A launch of ENG-42 with `command`.
    fn launch(command: &str) -> Launch {
        Launch {
            command: command.into(),
            issue_id: "i42".into(),
            identifier: "ENG-42".into(),
            title: "Checkout fails".into(),
            url: "https://linear.app/acme/issue/ENG-42".into(),
            branch: "me/eng-42-checkout".into(),
            prompt: "Work on ENG-42: Checkout fails\n".into(),
            notes: 0,
            agent: None,
        }
    }

    /// The environment the command saw, as `env` wrote it to `<dir>/env`.
    /// A line that does not start a `NAME=` carries on the value before it.
    fn environment(dir: &Path) -> HashMap<String, String> {
        let text = fs::read_to_string(dir.join("env")).unwrap();
        let mut vars = HashMap::new();
        let mut last = String::new();
        for line in text.lines() {
            let starts = line.split_once('=').filter(|(name, _)| {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            match starts {
                Some((name, value)) => {
                    vars.insert(name.to_string(), value.to_string());
                    last = name.to_string();
                }
                None => {
                    let value: &mut String = vars.get_mut(&last).unwrap();
                    value.push('\n');
                    value.push_str(line);
                }
            }
        }
        vars
    }

    const WRITE_ENV: &str = "env > \"$LINEAR_TUI_WORKSPACE/env\"";

    #[tokio::test]
    async fn the_command_gets_the_issue_in_its_environment() {
        let dir = scratch("environment");
        let launch = launch(WRITE_ENV);
        launch_in(&launch, &dir, &dir, LIMIT).await.unwrap();
        let env = environment(&dir);
        assert_eq!(env["LINEAR_TUI_ISSUE"], "ENG-42");
        assert_eq!(env["LINEAR_TUI_TITLE"], "Checkout fails");
        assert_eq!(env["LINEAR_TUI_URL"], launch.url);
        assert_eq!(env["LINEAR_TUI_BRANCH"], launch.branch);
        assert_eq!(env["LINEAR_TUI_WORKSPACE"], dir.display().to_string());
        let prompt = PathBuf::from(&env["LINEAR_TUI_PROMPT_FILE"]);
        assert!(prompt.starts_with(dir.join("handoff")), "{prompt:?}");
        assert_eq!(fs::read_to_string(&prompt).unwrap(), launch.prompt);
        let mode = fs::metadata(&prompt).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_title_never_reaches_the_command_line() {
        let dir = scratch("title");
        let title = "a\"; touch pwned; $(touch pwned2) `x` \n second line";
        let launch = Launch {
            title: title.into(),
            ..launch(WRITE_ENV)
        };
        launch_in(&launch, &dir, &dir, LIMIT).await.unwrap();
        let entries: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !entries.iter().any(|name| name.starts_with("pwned")),
            "{entries:?}"
        );
        assert_eq!(environment(&dir)["LINEAR_TUI_TITLE"], title);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_failing_command_reports_its_first_line_of_stderr() {
        let dir = scratch("stderr");
        let launch = launch("echo \"no pane\" >&2; echo more >&2; exit 3");
        let error = launch_in(&launch, &dir, &dir, LIMIT).await.unwrap_err();
        assert_eq!(error.to_string(), "no pane");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stderr_that_is_not_utf8_is_still_reported() {
        let dir = scratch("lossy");
        let launch = launch("printf 'no pane \\377 here\\n' >&2; exit 3");
        let error = launch_in(&launch, &dir, &dir, LIMIT).await.unwrap_err();
        assert_eq!(error.to_string(), "no pane \u{FFFD} here");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_long_stderr_line_is_cut_at_200_characters() {
        let dir = scratch("long");
        let launch = launch("printf 'é%.0s' $(seq 1 250) >&2; exit 3");
        let error = launch_in(&launch, &dir, &dir, LIMIT).await.unwrap_err();
        assert_eq!(error.to_string(), format!("{}…", "é".repeat(200)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_line_of_200_characters_or_fewer_is_shown_whole() {
        let line = "x".repeat(200);
        assert_eq!(capped(&line), line);
        assert_eq!(capped("short"), "short");
    }

    #[tokio::test]
    async fn a_silent_failure_reports_its_exit_status() {
        let dir = scratch("status");
        let error = launch_in(&launch("exit 3"), &dir, &dir, LIMIT)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("exited with status 3"),
            "{error}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_command_that_hangs_is_stopped() {
        let dir = scratch("hang");
        let started = Instant::now();
        let error = launch_in(&launch("sleep 60"), &dir, &dir, Duration::from_millis(200))
            .await
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(2));
        let text = error.to_string();
        assert!(text.contains("did not answer within"), "{text}");
        assert!(text.contains("whether a pane opened is unknown"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn old_prompt_files_are_cleared_away() {
        let dir = scratch("prune");
        let prompts = dir.join("handoff");
        fs::create_dir_all(&prompts).unwrap();
        let aged = |name: &str, hours: u64| {
            let path = prompts.join(name);
            let file = fs::File::create(&path).unwrap();
            let then = SystemTime::now() - Duration::from_secs(hours * 3600);
            file.set_modified(then).unwrap();
            path
        };
        let old = aged("ENG-1-1.md", 25);
        let recent = aged("ENG-2-2.md", 1);
        launch_in(&launch("true"), &dir, &dir, LIMIT).await.unwrap();
        assert!(!old.exists());
        assert!(recent.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
