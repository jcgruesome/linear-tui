//! The launch file: what `linear-tui agent launch` is told about one
//! embedded hand-off, written by the hand-off and taken by the launcher.
//!
//! JSON, readable by its owner alone, since it holds the prompt. The
//! launcher deletes it as soon as it has read it. A file of another
//! `version` is refused, never guessed at: a binary replaced mid-session
//! may read a file an older one wrote.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::core::entity::{LaunchFailure, WorktreePlan, is_identifier};

/// The version of the launch file this build writes and reads.
pub const VERSION: u32 = 1;

/// One embedded hand-off, as the launcher reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaunchFile {
    /// Always [`VERSION`].
    pub version: u32,
    /// `ENG-42`.
    pub identifier: String,
    pub title: String,
    /// Linear's branch name, or empty when it gave none.
    pub branch: String,
    pub repository: PathBuf,
    pub worktree: WorktreePlanFile,
    /// The user's `setup`, shell text run in the worktree.
    pub setup: Option<String>,
    /// The variable that names the agent's profile folder, and the folder.
    pub profile: Option<(String, PathBuf)>,
    /// The agent's first message, given as its last argument.
    pub prompt: String,
}

/// A [`WorktreePlan`] as the launch file holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorktreePlanFile {
    Git {
        path: PathBuf,
        branch: String,
        remote: String,
        head: String,
    },
    Command {
        command: String,
    },
    None,
}

impl From<&WorktreePlan> for WorktreePlanFile {
    fn from(plan: &WorktreePlan) -> Self {
        match plan {
            WorktreePlan::Git {
                path,
                branch,
                remote,
                head,
            } => WorktreePlanFile::Git {
                path: path.clone(),
                branch: branch.clone(),
                remote: remote.clone(),
                head: head.clone(),
            },
            WorktreePlan::Command(command) => WorktreePlanFile::Command {
                command: command.clone(),
            },
            WorktreePlan::None => WorktreePlanFile::None,
        }
    }
}

impl From<WorktreePlanFile> for WorktreePlan {
    fn from(plan: WorktreePlanFile) -> Self {
        match plan {
            WorktreePlanFile::Git {
                path,
                branch,
                remote,
                head,
            } => WorktreePlan::Git {
                path,
                branch,
                remote,
                head,
            },
            WorktreePlanFile::Command { command } => WorktreePlan::Command(command),
            WorktreePlanFile::None => WorktreePlan::None,
        }
    }
}

/// The folder of the prompt and launch files, `<state_dir>/handoff/`,
/// made if missing. On Unix it is made readable by its owner alone (`0700`),
/// as the agents' folder is: it holds first messages. One an older
/// linear-tui left open to others is tightened to `0700`; one that is not
/// the user's own is refused.
pub fn handoff_dir(state_dir: &Path) -> Result<PathBuf> {
    let dir = state_dir.join("handoff");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("could not make {}", dir.display()))?;
        let metadata =
            fs::metadata(&dir).with_context(|| format!("could not read {}", dir.display()))?;
        let me = rustix::process::getuid().as_raw();
        if metadata.uid() != me {
            bail!(
                "{} belongs to user {}, not to you (user {me}): use a state directory of your own",
                dir.display(),
                metadata.uid()
            );
        }
        if metadata.mode() & 0o777 != 0o700 {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
                .with_context(|| format!("could not make {} private", dir.display()))?;
        }
    }
    #[cfg(not(unix))]
    fs::create_dir_all(&dir).with_context(|| format!("could not make {}", dir.display()))?;
    Ok(dir)
}

/// Write `file` to `<dir>/<identifier>-<milliseconds>.json`, owner-only,
/// and say where.
pub fn write(dir: &Path, file: &LaunchFile) -> Result<PathBuf> {
    if file.version != VERSION {
        bail!(
            "a launch file of version {} cannot be written; this linear-tui writes version {VERSION}",
            file.version
        );
    }
    let identifier = &file.identifier;
    if identifier.is_empty() || identifier.contains(['/', '\\']) || identifier.contains("..") {
        bail!("{identifier:?} cannot name a launch file");
    }
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("the clock is before 1970")?
        .as_millis();
    let path = dir.join(format!("{identifier}-{millis}.json"));
    let json = serde_json::to_vec_pretty(file).context("could not encode the launch file")?;
    crate::private_file::write(&path, &json)?;
    Ok(path)
}

/// Refuse `path` unless it is a launch file as linear-tui writes one: a
/// regular file, not a link, directly inside `<state_dir>/handoff/`, the
/// user's own and readable by them alone (mode `0600`), named
/// `<ISSUE>-<milliseconds>.json`. Nothing is read, changed or deleted: the
/// launcher runs the file's `setup` and deletes the file once read, so a
/// path typed by hand must never reach that.
#[cfg(unix)]
pub fn check(path: &Path, state_dir: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;

    let shown = path.display();
    let named = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".json"))
        .and_then(|stem| stem.rsplit_once('-'))
        .is_some_and(|(identifier, millis)| {
            is_identifier(identifier)
                && !millis.is_empty()
                && millis.chars().all(|c| c.is_ascii_digit())
        });
    if !named {
        bail!("{shown} is not named as a launch file (<ISSUE>-<milliseconds>.json)");
    }
    let handoff = state_dir.join("handoff");
    let inside = match (
        path.parent().map(fs::canonicalize),
        fs::canonicalize(&handoff),
    ) {
        (Some(Ok(parent)), Ok(handoff)) => parent == handoff,
        _ => false,
    };
    if !inside {
        bail!("{shown} is not in {}", handoff.display());
    }
    let metadata = fs::symlink_metadata(path).with_context(|| format!("could not read {shown}"))?;
    if !metadata.file_type().is_file() {
        bail!("{shown} is not a regular file");
    }
    if metadata.uid() != rustix::process::getuid().as_raw() {
        bail!("{shown} is not yours");
    }
    let mode = metadata.mode() & 0o777;
    if mode != 0o600 {
        bail!("{shown} may be read or written by others (mode {mode:o}, not 600)");
    }
    Ok(())
}

/// Where the launcher of `identifier` records why it stopped:
/// `<dir>/<ISSUE>.failed`, beside the launch files. Never a launch file's
/// name, so [`check`] refuses it.
pub fn failure_path(dir: &Path, identifier: &str) -> Result<PathBuf> {
    if !is_identifier(identifier) {
        bail!("{identifier:?} cannot name a launch failure");
    }
    Ok(dir.join(format!("{identifier}.failed")))
}

/// Record, owner-only, that the launcher of `identifier` stopped at a step
/// before the agent started, for `agent list` and the issue's row to say.
pub fn record_failure(dir: &Path, identifier: &str, failure: &LaunchFailure) -> Result<()> {
    let path = failure_path(dir, identifier)?;
    let json = serde_json::to_vec(failure).context("could not encode the launch failure")?;
    crate::private_file::write(&path, &json)
}

/// What the launcher of `identifier` recorded, if it recorded a failure. A
/// record that cannot be read or does not parse still says the launch
/// failed, with why it could not be read.
// Read and cleared by the hosts' list and start, which only a build with
// the embedded terminal has.
#[cfg(any(test, all(unix, feature = "agent-terminal")))]
pub fn recorded_failure(dir: &Path, identifier: &str) -> Option<LaunchFailure> {
    let path = failure_path(dir, identifier).ok()?;
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            return Some(LaunchFailure {
                step: "an unknown step".into(),
                reason: format!("{} could not be read: {error}", path.display()),
            });
        }
    };
    Some(
        serde_json::from_slice(&bytes).unwrap_or_else(|error| LaunchFailure {
            step: "an unknown step".into(),
            reason: format!("{} is not a launch failure: {error}", path.display()),
        }),
    )
}

/// Forget a recorded failure of `identifier`, as a new host for the issue
/// starts. None recorded is fine.
// Read and cleared by the hosts' list and start, which only a build with
// the embedded terminal has.
#[cfg(any(test, all(unix, feature = "agent-terminal")))]
pub fn clear_failure(dir: &Path, identifier: &str) -> Result<()> {
    let path = failure_path(dir, identifier)?;
    match fs::remove_file(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("could not delete {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Read the launch file at `path` and delete it, before anything else is
/// done with it. A file of another version is refused, deleted all the
/// same.
pub fn take(path: &Path) -> Result<LaunchFile> {
    let bytes = fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
    fs::remove_file(path).with_context(|| format!("could not delete {}", path.display()))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is not a launch file", path.display()))?;
    match value.get("version").and_then(serde_json::Value::as_u64) {
        Some(version) if version == u64::from(VERSION) => {}
        Some(version) => bail!(
            "{} is a launch file of version {version}; this linear-tui reads version {VERSION}",
            path.display()
        ),
        None => bail!("{} holds no launch file version", path.display()),
    }
    serde_json::from_value(value)
        .with_context(|| format!("{} is not a launch file", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "linear-tui-launch-file-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample() -> LaunchFile {
        LaunchFile {
            version: VERSION,
            identifier: "ENG-42".into(),
            title: "Fix the \"login\" page".into(),
            branch: "me/eng-42-fix".into(),
            repository: PathBuf::from("/dev/acme app"),
            worktree: WorktreePlanFile::Git {
                path: PathBuf::from("/dev/acme app/../acme app-worktrees/eng-42-fix"),
                branch: "me/eng-42-fix".into(),
                remote: "origin".into(),
                head: "main".into(),
            },
            setup: Some("pnpm install".into()),
            profile: Some(("CLAUDE_CONFIG_DIR".into(), PathBuf::from("/h/.claude-acme"))),
            prompt: "first 'line'\nsecond \"line\" $HOME * `x`".into(),
        }
    }

    /// What is written is what the launcher reads back, every plan alike,
    /// and the file is gone once read.
    #[test]
    fn a_launch_file_round_trips() {
        let dir = scratch("round-trip");
        for worktree in [
            sample().worktree,
            WorktreePlanFile::Command {
                command: "git worktree add \"../w/$LINEAR_TUI_SLUG\"".into(),
            },
            WorktreePlanFile::None,
        ] {
            let file = LaunchFile {
                worktree,
                ..sample()
            };
            let path = write(&dir, &file).unwrap();
            assert_eq!(path.parent(), Some(dir.as_path()));
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(
                name.starts_with("ENG-42-") && name.ends_with(".json"),
                "{name}"
            );
            assert_eq!(take(&path).unwrap(), file);
            assert!(!path.exists(), "the launch file was left");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The plan a hand-off makes survives the file unchanged.
    #[test]
    fn a_plan_round_trips_through_its_file_form() {
        for plan in [
            WorktreePlan::Git {
                path: PathBuf::from("/w/eng-42"),
                branch: "me/eng-42".into(),
                remote: "origin".into(),
                head: "main".into(),
            },
            WorktreePlan::Command("make-worktree".into()),
            WorktreePlan::None,
        ] {
            assert_eq!(WorktreePlan::from(WorktreePlanFile::from(&plan)), plan);
        }
    }

    /// The file holds the prompt, so only its owner may read it.
    #[cfg(unix)]
    #[test]
    fn a_launch_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("owner-only");
        let path = write(&dir, &sample()).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A file of another version is refused, naming both versions, and
    /// deleted all the same.
    #[test]
    fn a_launch_file_of_another_version_is_refused_and_deleted() {
        let dir = scratch("version");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ENG-42-1.json");
        let mut json = serde_json::to_value(sample()).unwrap();
        json["version"] = 2.into();
        fs::write(&path, json.to_string()).unwrap();
        let error = format!("{:#}", take(&path).unwrap_err());
        assert!(
            error.contains("version 2") && error.contains("version 1"),
            "{error}"
        );
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A state directory with a launch file written as the app writes it,
    /// and the file's path.
    #[cfg(unix)]
    fn written(name: &str) -> (PathBuf, PathBuf) {
        let state = scratch(name);
        let path = write(&state.join("handoff"), &sample()).unwrap();
        (state, path)
    }

    /// A launch file the app wrote passes the check.
    #[cfg(unix)]
    #[test]
    fn a_launch_file_the_app_wrote_passes() {
        let (state, path) = written("check-ok");
        check(&path, &state).unwrap();
        let _ = fs::remove_dir_all(&state);
    }

    /// Asserts `path` is refused with words holding `why`, and left alone.
    #[cfg(unix)]
    fn refused(path: &Path, state: &Path, why: &str) {
        let before = fs::symlink_metadata(path).ok().map(|m| m.len());
        let error = format!("{:#}", check(path, state).unwrap_err());
        assert!(error.contains(why), "{error}");
        assert_eq!(fs::symlink_metadata(path).ok().map(|m| m.len()), before);
        assert!(path.exists() || fs::symlink_metadata(path).is_ok());
    }

    /// A file outside the state directory's `handoff/` is refused, and left.
    #[cfg(unix)]
    #[test]
    fn a_file_elsewhere_is_refused_and_left() {
        let (state, path) = written("check-elsewhere");
        let notes = state.join("ENG-42-1.json");
        fs::copy(&path, &notes).unwrap();
        refused(&notes, &state, "is not in");
        let other = scratch("check-elsewhere-other");
        refused(&path, &other, "is not in");
        let _ = fs::remove_dir_all(&state);
        let _ = fs::remove_dir_all(&other);
    }

    /// A file not named as the app names launch files is refused, and left.
    #[cfg(unix)]
    #[test]
    fn a_file_named_otherwise_is_refused_and_left() {
        let (state, path) = written("check-name");
        for name in ["notes.txt", "ENG-42.json", "x-1.json", "ENG-42-1a.json"] {
            let other = path.with_file_name(name);
            fs::copy(&path, &other).unwrap();
            refused(&other, &state, "is not named as a launch file");
        }
        let _ = fs::remove_dir_all(&state);
    }

    /// A link, even to a launch file, is refused, and left.
    #[cfg(unix)]
    #[test]
    fn a_link_is_refused_and_left() {
        let (state, path) = written("check-link");
        let link = path.with_file_name("ENG-7-2.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        refused(&link, &state, "is not a regular file");
        let folder = path.with_file_name("ENG-7-3.json");
        fs::create_dir(&folder).unwrap();
        refused(&folder, &state, "is not a regular file");
        let _ = fs::remove_dir_all(&state);
    }

    /// A file others may read or write is refused, and left.
    #[cfg(unix)]
    #[test]
    fn a_file_others_may_read_is_refused_and_left() {
        use std::os::unix::fs::PermissionsExt;
        let (state, path) = written("check-mode");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        refused(&path, &state, "mode 644");
        let _ = fs::remove_dir_all(&state);
    }

    /// The folder is made readable by its owner alone, and one an older
    /// linear-tui left open to others is made so.
    #[cfg(unix)]
    #[test]
    fn the_handoff_folder_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let state = scratch("handoff-dir");
        let dir = handoff_dir(&state).unwrap();
        assert_eq!(dir, state.join("handoff"));
        let mode = |dir: &Path| fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        handoff_dir(&state).unwrap();
        assert_eq!(mode(&dir), 0o700);
        let _ = fs::remove_dir_all(&state);
    }

    /// A recorded failure reads back until it is cleared; none recorded
    /// reads as none, and clearing none is fine.
    #[test]
    fn a_recorded_failure_reads_back_until_cleared() {
        let dir = scratch("failure");
        assert_eq!(recorded_failure(&dir, "ENG-42"), None);
        let failure = LaunchFailure {
            step: "running setup".into(),
            reason: "setup ended with exit status 1".into(),
        };
        record_failure(&dir, "ENG-42", &failure).unwrap();
        assert_eq!(recorded_failure(&dir, "ENG-42"), Some(failure));
        clear_failure(&dir, "ENG-42").unwrap();
        assert_eq!(recorded_failure(&dir, "ENG-42"), None);
        clear_failure(&dir, "ENG-42").unwrap();
        assert!(record_failure(&dir, "../x", &failure_of()).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    fn failure_of() -> LaunchFailure {
        LaunchFailure {
            step: "s".into(),
            reason: "r".into(),
        }
    }

    /// A name that would put the file elsewhere is refused before anything
    /// is written.
    #[test]
    fn an_identifier_that_is_not_a_file_name_is_refused() {
        let dir = scratch("bad-name");
        for identifier in ["", "../x", "a/b"] {
            let file = LaunchFile {
                identifier: identifier.into(),
                ..sample()
            };
            assert!(write(&dir, &file).is_err(), "{identifier:?}");
        }
        assert!(!dir.exists(), "something was written");
    }
}
