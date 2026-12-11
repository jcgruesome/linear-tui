//! linear-tui's folders, for the move to Lineup: what is in them
//! ([`survey`]), and the copy `lineup migrate` plans ([`carry_out`]).
//! The rules are `usecase::settings::{must_migrate, migrate}`'s.
//!
//! linear-tui's folders are only ever read here, and never written.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use directories::ProjectDirs;

use crate::config::Config;
use crate::core::usecase::settings::{Plan, RECORD, Root, Running, Survey};
use crate::infra::disk::snapshot;
use crate::name;

/// How long an old instance's control port has to answer.
const ANSWER: Duration = Duration::from_millis(300);

/// The settings files whose presence means a config folder holds settings.
const SETTINGS: [&str; 2] = ["config.toml", "tokens.json"];

/// The commands a linear-tui config.toml sets, by linear-tui's key names
/// (its `handoff` is Lineup's `build_command`), which a migration names when
/// they still mention linear-tui.
const COMMANDS: [&str; 6] = [
    "handoff",
    "agents",
    "show",
    "setup",
    "worktree_command",
    "harness_command",
];

/// linear-tui's config and state folders, where its `ProjectDirs` put them.
pub fn old_folders() -> Result<(PathBuf, PathBuf)> {
    let dirs = ProjectDirs::from(name::QUALIFIER, name::ORGANIZATION, name::old::APPLICATION)
        .context("Failed to determine linear-tui's folders")?;
    let state = dirs
        .state_dir()
        .unwrap_or_else(|| dirs.data_local_dir())
        .to_path_buf();
    Ok((dirs.config_dir().to_path_buf(), state))
}

/// What is in linear-tui's folders and Lineup's. `full` adds what only a
/// migration needs: the remembered views, what still runs, and the
/// commands linear-tui's config.toml sets. The start check leaves it off.
pub fn survey(full: bool) -> Result<Survey> {
    let (old_config, old_state) = old_folders()?;
    let new_config = Config::config_dir()?;
    let new_state = snapshot::state_dir()?;
    let new_settled = SETTINGS
        .iter()
        .chain([&RECORD])
        .any(|file| new_config.join(file).exists());
    let mut survey = Survey {
        old_has_config: old_config.join("config.toml").is_file(),
        old_has_tokens: old_config.join("tokens.json").is_file(),
        new_settled,
        ..Survey::default()
    };
    if full {
        survey.views = views(&old_state);
        survey.new_has_views = has_entries(&new_state.join("workspaces"));
        survey.running = running(&old_state);
        survey.commands = commands(&old_config.join("config.toml"));
    }
    survey.old_config = old_config;
    survey.old_state = old_state;
    survey.new_config = new_config;
    survey.new_state = new_state;
    Ok(survey)
}

/// Whether `dir` is a folder with anything in it.
fn has_entries(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some())
}

/// The remembered views under `state`, relative to it, in name order.
fn views(state: &Path) -> Vec<PathBuf> {
    let mut views = Vec::new();
    for workspace in entries(&state.join("workspaces")) {
        for file in entries(&workspace) {
            if file.extension().is_some_and(|ext| ext == "json")
                && file.is_file()
                && let Ok(relative) = file.strip_prefix(state)
            {
                views.push(relative.to_path_buf());
            }
        }
    }
    views
}

/// The paths in `dir`, in name order; none when it cannot be read.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    paths.sort();
    paths
}

/// What of linear-tui still runs: an instance whose control file names a
/// live process listening on its port, and a host whose socket answers.
fn running(state: &Path) -> Vec<Running> {
    let mut found = Vec::new();
    for workspace in entries(&state.join("workspaces")) {
        for file in entries(&workspace) {
            if file.extension().is_none_or(|ext| ext != "control") {
                continue;
            }
            let Some(pid) = file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse::<u32>().ok())
            else {
                continue;
            };
            if snapshot::is_running(pid) && port_answers(&file) {
                found.push(Running::Instance(pid));
            }
        }
    }
    #[cfg(unix)]
    for socket in entries(&state.join("agents")) {
        if socket.extension().is_some_and(|ext| ext == "sock")
            && std::os::unix::net::UnixStream::connect(&socket).is_ok()
            && let Some(issue) = socket.file_stem().and_then(|stem| stem.to_str())
        {
            found.push(Running::Host(issue.to_string()));
        }
    }
    found
}

/// Whether the loopback port a control file names accepts a connection.
fn port_answers(control: &Path) -> bool {
    let port = fs::read_to_string(control)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|endpoint| endpoint.get("port")?.as_u64())
        .and_then(|port| u16::try_from(port).ok());
    port.is_some_and(|port| {
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        std::net::TcpStream::connect_timeout(&address, ANSWER).is_ok()
    })
}

/// The commands `config` sets, under `[agent]` and each directory's entry,
/// by key. A file that cannot be read or parsed sets none here; the copy
/// is checked to load before it is put in place.
fn commands(config: &Path) -> Vec<(String, String)> {
    let Some(table) = fs::read_to_string(config)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
    else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut take = |prefix: String, section: &toml::Table| {
        for key in COMMANDS {
            if let Some(value) = section.get(key).and_then(toml::Value::as_str) {
                found.push((format!("{prefix}.{key}"), value.to_string()));
            }
        }
    };
    if let Some(agent) = table.get("agent").and_then(toml::Value::as_table) {
        take("agent".to_string(), agent);
    }
    if let Some(workspaces) = table.get("workspaces").and_then(toml::Value::as_table) {
        for (path, entry) in workspaces {
            if let Some(entry) = entry.as_table() {
                take(format!("workspaces.\"{path}\""), entry);
            }
        }
    }
    found
}

/// Lineup's record of a migration, if one was made.
pub fn record() -> Option<String> {
    fs::read_to_string(Config::config_dir().ok()?.join(RECORD)).ok()
}

/// Carry out `plan` from `survey`: every copy into a sibling folder first,
/// the copied config.toml checked to load, then each put in place and the
/// record written last. A failure before the copies are in place removes
/// the sibling folder and leaves Lineup's folders as they were.
/// linear-tui's folders are only read.
pub fn carry_out(survey: &Survey, plan: &Plan) -> Result<()> {
    let roots = [
        (Root::Config, survey.new_config.as_path()),
        (Root::State, survey.new_state.as_path()),
    ];
    let staging: Vec<(Root, PathBuf, &Path)> = roots
        .iter()
        .map(|(root, dir)| (*root, staging_for(dir), *dir))
        .collect();
    for (_, _, dir) in &staging {
        clear_leftovers(dir)?;
    }
    let staged = stage(plan, &staging);
    if let Err(error) = staged {
        for (_, stage, _) in &staging {
            let _ = fs::remove_dir_all(stage);
        }
        return Err(error);
    }
    for (root, stage, dir) in &staging {
        for copy in plan.copies.iter().filter(|copy| copy.root == *root) {
            let to = dir.join(&copy.to);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            fs::rename(stage.join(&copy.to), &to)
                .with_context(|| format!("putting {} in place", to.display()))?;
        }
    }
    fs::create_dir_all(&survey.new_config)
        .with_context(|| format!("creating {}", survey.new_config.display()))?;
    let record = survey.new_config.join(RECORD);
    fs::write(&record, &plan.record).with_context(|| format!("writing {}", record.display()))?;
    for (_, stage, _) in &staging {
        let _ = fs::remove_dir_all(stage);
    }
    Ok(())
}

/// Copy every file of `plan` into its root's staging folder, and check
/// the copied config.toml loads.
fn stage(plan: &Plan, staging: &[(Root, PathBuf, &Path)]) -> Result<()> {
    for copy in &plan.copies {
        let (_, stage, _) = staging
            .iter()
            .find(|(root, _, _)| *root == copy.root)
            .expect("a staging folder for every root");
        let to = stage.join(&copy.to);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        // `fs::copy` keeps the permissions, so the sign-ins stay owner-only.
        fs::copy(&copy.from, &to).with_context(|| format!("copying {}", copy.from.display()))?;
        if copy.to == Path::new("config.toml") {
            Config::load_from(&to).with_context(|| {
                format!(
                    "{} does not load, so nothing was copied",
                    copy.from.display()
                )
            })?;
        }
    }
    Ok(())
}

/// The folder a migration into `dir` is assembled in: its sibling
/// `<name>.migrating-<pid>`, on the same file system, so each copy is put
/// in place by a rename.
fn staging_for(dir: &Path) -> PathBuf {
    let name = dir
        .file_name()
        .map_or_else(|| name::APPLICATION.into(), |n| n.to_string_lossy());
    dir.with_file_name(format!("{name}.migrating-{}", std::process::id()))
}

/// Remove what a migration into `dir` that stopped half way left beside it.
fn clear_leftovers(dir: &Path) -> Result<()> {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Ok(());
    };
    let prefix = format!("{}.migrating-", name.to_string_lossy());
    for path in entries(parent) {
        let leftover = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(&prefix));
        if leftover {
            fs::remove_dir_all(&path).with_context(|| format!("removing {}", path.display()))?;
        }
    }
    Ok(())
}
