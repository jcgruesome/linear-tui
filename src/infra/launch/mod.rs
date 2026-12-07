//! linear-tui's own hand-off to a coding agent: looking at the repository
//! before anything changes ([`inspect`]), the private file a hand-off
//! hands its launcher ([`file`]), the launcher itself, which makes the
//! worktree, runs `setup` and becomes the agent ([`launcher`]), and
//! starting that launcher in a host of linear-tui's own ([`start`]).
//!
//! Every git call here is run as a program with its arguments, never
//! through a shell. Looking at a repository never fetches; the launcher
//! fetches the remote it makes a git worktree from.

pub mod file;
pub mod inspect;
pub mod launcher;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};

use crate::core::entity::{Embedded, HostStart, Launch, Starter};
use crate::infra::agent_host::{self, NO_TERMINAL, PANES};
use file::{LaunchFile, WorktreePlanFile};

/// Start an embedded launch: check the profile, write the launch file, and
/// start a host running `<this program> agent launch <file> -- <agent
/// words>` in the repository. Returns once the host has started.
pub async fn start(launch: &Launch) -> Result<()> {
    let state_dir = crate::infra::disk::snapshot::state_dir()?;
    start_in(launch, &state_dir).await
}

/// The same, with the state directory named, for tests. Without the
/// embedded terminal it fails with [`NO_TERMINAL`] before anything is
/// written; a host that does not start takes its launch file with it.
async fn start_in(launch: &Launch, state_dir: &Path) -> Result<()> {
    let Starter::Embedded(embedded) = &launch.starter else {
        bail!("a hand-off command is not run in linear-tui's own terminal");
    };
    if !PANES {
        return Err(anyhow!(NO_TERMINAL));
    }
    let path = write_file(launch, embedded, state_dir)?;
    let started = match std::env::current_exe().context("could not find linear-tui's own program") {
        Ok(exe) => agent_host::start(&host_start(launch, &exe, &path)).await,
        Err(error) => Err(error),
    };
    if started.is_err() {
        // Nobody will take it now, and it holds the prompt.
        let _ = std::fs::remove_file(&path);
    }
    started
}

/// Check the profile and write the launch file for `launch`'s checkout
/// under `<state>/handoff/`, clearing old ones away; where it was written.
/// An embedded and a cmux launch both hand their launcher one.
pub(crate) fn write_file(
    launch: &Launch,
    checkout: &Embedded,
    state_dir: &Path,
) -> Result<PathBuf> {
    let agent = launch
        .agent
        .as_ref()
        .expect("a launch of linear-tui's own launcher always names its agent");
    crate::infra::handoff::check_profile(agent)?;
    let dir = file::handoff_dir(state_dir)?;
    let written = LaunchFile {
        version: file::VERSION,
        identifier: launch.identifier.clone(),
        title: launch.title.clone(),
        branch: launch.branch.clone(),
        repository: checkout.repository.clone(),
        worktree: WorktreePlanFile::from(&checkout.worktree),
        setup: checkout.setup.clone(),
        profile: agent
            .profile
            .as_ref()
            .map(|(var, folder)| (var.to_string(), folder.path.clone())),
        prompt: launch.prompt.clone(),
    };
    let path = file::write(&dir, &written)?;
    crate::infra::handoff::clear_old(&dir);
    Ok(path)
}

/// The host an embedded launch starts: linear-tui's own program `exe`
/// running `agent launch <file> -- <agent words>` in the repository, under
/// the organisation the launch names.
pub fn host_start(launch: &Launch, exe: &Path, file: &Path) -> HostStart {
    let Starter::Embedded(embedded) = &launch.starter else {
        panic!("only an embedded launch starts a host");
    };
    let agent = launch
        .agent
        .as_ref()
        .expect("an embedded launch always names its agent");
    let mut command = vec![
        exe.to_string_lossy().into_owned(),
        "agent".to_string(),
        "launch".to_string(),
        file.to_string_lossy().into_owned(),
        "--".to_string(),
    ];
    command.extend(agent.command.iter().cloned());
    HostStart {
        identifier: launch.identifier.clone(),
        cwd: embedded.repository.clone(),
        command,
        organization: embedded.organization.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::core::entity::{AgentStart, Embedded, ProfileFolder, WorktreePlan};

    /// An embedded launch of ENG-42 starting Goose in `/r/acme-app` with no
    /// worktree, under the organisation `org-1`, with `profile` if given.
    fn embedded(profile: Option<PathBuf>) -> Launch {
        Launch {
            starter: Starter::Embedded(Box::new(Embedded {
                repository: PathBuf::from("/r/acme-app"),
                worktree: WorktreePlan::None,
                setup: None,
                organization: Some("org-1".into()),
            })),
            issue_id: "i42".into(),
            identifier: "ENG-42".into(),
            title: "t".into(),
            url: String::new(),
            branch: "me/eng-42-fix".into(),
            prompt: "Work on ENG-42".into(),
            notes: 0,
            agent: Some(AgentStart {
                name: "Goose".into(),
                command: ["goose", "run", "-s", "-t"].map(String::from).to_vec(),
                profile: profile.map(|path| {
                    let shown = path.display().to_string();
                    ("GOOSE_PATH_ROOT", ProfileFolder { path, shown })
                }),
            }),
        }
    }

    /// An empty state directory of the test's own.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("linear-tui-launch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Nothing was written under the state directory.
    fn nothing_written(state: &Path) {
        let handoff = state.join("handoff");
        assert!(
            !handoff.exists() || std::fs::read_dir(&handoff).unwrap().next().is_none(),
            "something was written"
        );
    }

    /// The host runs linear-tui's own launcher in the repository, the
    /// agent's words after `--`, under the launch's organisation.
    #[test]
    fn the_host_runs_linear_tuis_own_launcher() {
        let start = host_start(
            &embedded(None),
            Path::new("/x/linear-tui"),
            Path::new("/s/handoff/ENG-42-1.json"),
        );
        assert_eq!(
            start,
            HostStart {
                identifier: "ENG-42".into(),
                cwd: PathBuf::from("/r/acme-app"),
                command: [
                    "/x/linear-tui",
                    "agent",
                    "launch",
                    "/s/handoff/ENG-42-1.json",
                    "--",
                    "goose",
                    "run",
                    "-s",
                    "-t",
                ]
                .map(String::from)
                .to_vec(),
                organization: Some("org-1".into()),
            }
        );
    }

    /// Without the embedded terminal, an embedded launch says so, and
    /// writes nothing.
    #[cfg(not(all(unix, feature = "agent-terminal")))]
    #[tokio::test]
    async fn without_the_embedded_terminal_a_launch_says_no_terminal() {
        let state = scratch("no-terminal");
        let error = start_in(&embedded(None), &state).await.unwrap_err();
        assert_eq!(error.to_string(), NO_TERMINAL);
        nothing_written(&state);
        let _ = std::fs::remove_dir_all(&state);
    }

    /// A profile folder that does not exist stops the launch before the
    /// launch file is written.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[tokio::test]
    async fn a_missing_profile_folder_stops_an_embedded_launch() {
        let state = scratch("no-profile");
        let missing = state.join("nowhere");
        let error = start_in(&embedded(Some(missing.clone())), &state)
            .await
            .unwrap_err();
        let text = error.to_string();
        assert!(text.contains("does not exist"), "{text}");
        assert!(text.contains(&missing.display().to_string()), "{text}");
        nothing_written(&state);
        let _ = std::fs::remove_dir_all(&state);
    }
}
