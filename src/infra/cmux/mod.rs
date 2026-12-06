//! cmux, for `terminal = "cmux"`: a hand-off opens a cmux workspace named
//! after the issue, running linear-tui's launcher ([`start`]).
//!
//! cmux is always run as a program with an argument vector, `CMUX_QUIET=1`
//! in its environment (as `examples/handoff/cmux.sh` sets it), never
//! through a shell. The one argument cmux runs as shell text, the new
//! workspace's `--command`, is built by `entity::command_text` from
//! linear-tui's own program path, fixed words, the launch file's path and
//! the agent's plain words; no value from Linear is ever in it. The issue's
//! title, branch and prompt travel in the launch file alone.
//!
//! Every cmux call is in the table of `docs/superpowers/plans/
//! 2026-12-05-builtin-cmux.md`; `examples/handoff/cmux.sh` is their
//! reference. cmux needs a Unix system: elsewhere each entry point refuses,
//! saying so.

use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use anyhow::{Result, bail};

use crate::core::entity::{Launch, Opened};

pub mod agents;
pub mod dock;
#[cfg(all(test, unix))]
pub(crate) mod support;

/// How long one cmux, `ps`, `lsof` or `git` call may take before it is
/// stopped and counts as a failure.
#[cfg_attr(not(unix), allow(dead_code, reason = "cmux runs only on Unix"))]
pub const CALL_LIMIT: Duration = Duration::from_secs(5);

/// How long `new-workspace` may take: the hand-off command's limit.
#[cfg_attr(not(unix), allow(dead_code, reason = "cmux runs only on Unix"))]
pub const OPEN_LIMIT: Duration = crate::infra::handoff::LIMIT;

/// What a refused cmux hand-off, listing or dock says on a system without
/// Unix processes.
#[cfg_attr(unix, allow(dead_code, reason = "only a system without Unix says it"))]
pub const NEEDS_UNIX: &str = "cmux needs a Unix system";

/// Open the cmux workspace `launch` names, running linear-tui's launcher,
/// from linear-tui's own process: the new workspace's terminal when
/// linear-tui runs in cmux and found it, for a dock. Returns once cmux has
/// opened it. Runs off the async threads.
pub async fn start(launch: &Launch) -> Result<Option<Opened>> {
    let launch = launch.clone();
    let state_dir = crate::infra::disk::snapshot::state_dir()?;
    let exe = std::env::current_exe()
        .map_err(|error| anyhow::anyhow!("could not find linear-tui's own program: {error}"))?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let pid = std::process::id();
    tokio::task::spawn_blocking(move || {
        start_with(
            &launch,
            &state_dir,
            &exe,
            &path,
            pid,
            dock::LOOKS,
            dock::EVERY,
        )
    })
    .await
    .map_err(|error| anyhow::anyhow!("opening the cmux workspace stopped: {error}"))?
}

/// [`start`], with the state directory, linear-tui's own program, the
/// `PATH` cmux is run with, linear-tui's process and how a new workspace
/// is looked for named.
///
/// In order: refuse without Unix; read the tree and linear-tui's tty
/// (`ps -o tty= -p <pid>`), cmux not answering failing the hand-off before
/// anything opens; check the profile and write the launch file; quote the
/// launcher's words (`<exe> agent launch --keep-open <file> -- <agent
/// words>`), a word holding `'`, `\` or a control character failing,
/// naming it; then `new-workspace --name <identifier> --cwd <repository>
/// --env LINEAR_TUI_STATE_DIR=<state dir> --command <text>`, within
/// [`OPEN_LIMIT`]. The state directory is always passed, as an argument:
/// the new terminal does not inherit linear-tui's environment, and its
/// launcher must find the launch file where it was written. Every failure
/// until then
/// removes the launch file, which holds the prompt.
///
/// Once `new-workspace` succeeded the hand-off has started, and nothing
/// after it fails it. When linear-tui's terminal is in the first tree, the
/// tree is read up to `looks` times, `every` apart, until a new workspace
/// named after the issue shows; its one terminal is returned. A new
/// workspace of any other name is never the hand-off's. Otherwise (not in
/// cmux, none shown, several, or one without exactly one terminal) `None`
/// is returned, and why is logged.
#[cfg(unix)]
pub fn start_with(
    launch: &Launch,
    state_dir: &Path,
    exe: &Path,
    path: &OsStr,
    pid: u32,
    looks: u32,
    every: Duration,
) -> Result<Option<Opened>> {
    use crate::core::entity::{Starter, command_text, is_identifier};

    let Starter::Cmux(cmux) = &launch.starter else {
        bail!("only a cmux launch opens a cmux workspace");
    };
    // The use case refused any other; it names the workspace.
    if !is_identifier(&launch.identifier) {
        bail!(
            "{:?} is not an issue identifier, so it cannot name a cmux workspace",
            launch.identifier
        );
    }
    let program = &cmux.cmux.program;
    let before = tree_with(program, path)?;
    let tty = own_tty_with(pid, path)?;
    let file = crate::infra::launch::write_file(launch, &cmux.checkout, state_dir)?;
    let opened = (|| {
        let agent = launch
            .agent
            .as_ref()
            .expect("a cmux launch always names its agent");
        let mut words = vec![
            utf8(exe)?,
            "agent".to_string(),
            "launch".to_string(),
            "--keep-open".to_string(),
            utf8(&file)?,
            "--".to_string(),
        ];
        words.extend(agent.command.iter().cloned());
        for word in &words {
            if let Err(c) = command_text(std::slice::from_ref(word)) {
                bail!("{word} cannot be given to cmux: it holds {c:?}");
            }
        }
        let text = command_text(&words).expect("each word was checked");
        let args = [
            "new-workspace".to_string(),
            "--name".to_string(),
            launch.identifier.clone(),
            "--cwd".to_string(),
            utf8(&cmux.checkout.repository)?,
            // The new terminal does not inherit linear-tui's environment:
            // its launcher must look for the launch file where it was
            // written, whatever set the state directory.
            "--env".to_string(),
            format!("LINEAR_TUI_STATE_DIR={}", utf8(state_dir)?),
            "--command".to_string(),
            text,
        ];
        run(program, &args, path, OPEN_LIMIT)
            .map_err(|error| anyhow::anyhow!("cmux could not open a workspace: {error:#}"))?;
        Ok(())
    })();
    if let Err(error) = opened {
        // Nobody will take it now, and it holds the prompt.
        let _ = std::fs::remove_file(&file);
        return Err(error);
    }
    let Some(place) = before.place_of_tty(&tty) else {
        tracing::info!(%tty, "linear-tui is not in a cmux terminal: the new workspace is not docked");
        return Ok(None);
    };
    // The new workspace opens in the caller's window, linear-tui's; it is
    // looked for there alone, and a dock names that window.
    let Some(window) = place.window else {
        tracing::warn!(
            "cmux did not say which window linear-tui is in: the new workspace is not docked"
        );
        return Ok(None);
    };
    for _ in 0..looks {
        std::thread::sleep(every);
        let now = match tree_with(program, path) {
            Ok(now) => now,
            Err(error) => {
                tracing::warn!("the new workspace is not docked: {error:#}");
                return Ok(None);
            }
        };
        // Only a new workspace named after the issue (`--name`) is the
        // hand-off's: one the user or another linear-tui opened meanwhile
        // never is.
        let named: Vec<&str> = now
            .new_workspaces(window, &before)
            .into_iter()
            .filter(|workspace| now.title_of(window, workspace) == Some(launch.identifier.as_str()))
            .collect();
        match named.as_slice() {
            [] => continue,
            [one] => {
                return Ok(match now.terminals_of(window, one).as_slice() {
                    [surface] => Some(Opened {
                        surface: surface.to_string(),
                        window: window.to_string(),
                    }),
                    others => {
                        tracing::warn!(
                            workspace = %one,
                            terminals = others.len(),
                            "the new workspace has not one terminal: it is not docked"
                        );
                        None
                    }
                });
            }
            several => {
                tracing::warn!(
                    ?several,
                    "several new workspaces are named after the issue: none is docked"
                );
                return Ok(None);
            }
        }
    }
    tracing::warn!("cmux did not show the new workspace: it is not docked");
    Ok(None)
}

/// Without Unix there is no cmux to open a workspace in.
#[cfg(not(unix))]
pub fn start_with(
    _launch: &Launch,
    _state_dir: &Path,
    _exe: &Path,
    _path: &OsStr,
    _pid: u32,
    _looks: u32,
    _every: Duration,
) -> Result<Option<Opened>> {
    bail!(NEEDS_UNIX)
}

/// `path` as text, or an error naming it: cmux takes its arguments as text.
#[cfg(unix)]
fn utf8(path: &Path) -> Result<String> {
    match path.to_str() {
        Some(text) => Ok(text.to_string()),
        None => bail!(
            "{} cannot be given to cmux: it is not UTF-8",
            path.display()
        ),
    }
}

/// `tree --all --json`, read; within [`CALL_LIMIT`].
#[cfg(unix)]
pub(crate) fn tree_with(program: &str, path: &OsStr) -> Result<crate::core::entity::CmuxTree> {
    let json = run(
        program,
        &[
            "tree".to_string(),
            "--all".to_string(),
            "--json".to_string(),
        ],
        path,
        CALL_LIMIT,
    )
    .map_err(|error| anyhow::anyhow!("cmux did not answer: {error:#}"))?;
    let tree =
        crate::core::entity::CmuxTree::parse(&json).map_err(|error| anyhow::anyhow!(error))?;
    for odd in tree.odd_items() {
        tracing::warn!("cmux's tree holds {odd}, which linear-tui leaves out");
    }
    Ok(tree)
}

/// linear-tui's own tty: `ps -o tty= -p <pid>`, trimmed; within
/// [`CALL_LIMIT`].
#[cfg(unix)]
pub(crate) fn own_tty_with(pid: u32, path: &OsStr) -> Result<String> {
    let args = ["-o", "tty=", "-p", &pid.to_string()].map(String::from);
    let tty = run_program("ps", &args, path, &[], CALL_LIMIT)
        .map_err(|error| anyhow::anyhow!("could not tell linear-tui's terminal: {error:#}"))?;
    Ok(tty.trim().to_string())
}

/// Run cmux: `program args…` with `CMUX_QUIET=1` and `PATH` = `path`,
/// within `limit` ([`run_program`]).
#[cfg(unix)]
pub(crate) fn run(program: &str, args: &[String], path: &OsStr, limit: Duration) -> Result<String> {
    run_program(program, args, path, &[("CMUX_QUIET", "1")], limit)
}

/// Run `program args…` with `PATH` = `path` and `envs` set, within `limit`:
/// its stdout, or an error holding the first line it wrote (to stderr, else
/// stdout), else how it ended. Its output is read on threads so a full pipe
/// cannot stall it; at its limit it is killed, and that is a failure.
#[cfg(unix)]
pub(crate) fn run_program(
    program: &str,
    args: &[String],
    path: &OsStr,
    envs: &[(&str, &str)],
    limit: Duration,
) -> Result<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Instant;

    let deadline = Instant::now() + limit;
    let mut child = Command::new(program)
        .args(args)
        .envs(envs.iter().copied())
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| anyhow::anyhow!("could not run {program}: {error}"))?;
    let (sent, outputs) = mpsc::channel::<(bool, Vec<u8>)>();
    let readers: [(bool, Option<Box<dyn Read + Send>>); 2] = [
        (
            true,
            child
                .stdout
                .take()
                .map(|out| Box::new(out) as Box<dyn Read + Send>),
        ),
        (
            false,
            child
                .stderr
                .take()
                .map(|err| Box::new(err) as Box<dyn Read + Send>),
        ),
    ];
    for (is_stdout, reader) in readers {
        let sent = sent.clone();
        let mut reader = reader.expect("both pipes were asked for");
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            // A read error ends the output; what was read so far is kept.
            let _ = reader.read_to_end(&mut bytes);
            let _ = sent.send((is_stdout, bytes));
        });
    }
    drop(sent);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                bail!(
                    "{program} {} did not answer within {} seconds and was stopped",
                    args.first().map_or("", String::as_str),
                    limit.as_secs_f32()
                );
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => bail!("could not wait for {program}: {error}"),
        }
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    for _ in 0..2 {
        let left = deadline.saturating_duration_since(Instant::now());
        match outputs.recv_timeout(left.max(Duration::from_millis(100))) {
            Ok((true, bytes)) => stdout = bytes,
            Ok((false, bytes)) => stderr = bytes,
            Err(_) => bail!(
                "{program} {} ended, but something it started kept its output open",
                args.first().map_or("", String::as_str)
            ),
        }
    }
    let stdout = String::from_utf8_lossy(&stdout).into_owned();
    if status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&stderr);
    let first = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .find(|line| !line.is_empty());
    match (first, status.code()) {
        (Some(line), _) => bail!("{line}"),
        (None, Some(code)) => bail!("{program} exited with status {code}"),
        (None, None) => bail!("{program} was stopped by a signal"),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::support::{Lab, STUBS};
    use super::*;
    use crate::core::entity::{
        AgentStart, Cmux, CmuxLaunch, Embedded, ProfileFolder, Starter, WorktreePlan,
    };

    /// A cmux launch of ENG-42 starting Goose in the lab's repository, with
    /// no worktree, `title` and `branch` as given, and `profile` if any.
    fn launch(lab: &Lab, title: &str, branch: &str, profile: Option<PathBuf>) -> Launch {
        Launch {
            starter: Starter::Cmux(Box::new(CmuxLaunch {
                cmux: Cmux {
                    program: lab.cmux().display().to_string(),
                    names: vec!["goose".into()],
                },
                checkout: Embedded {
                    repository: lab.repo(),
                    worktree: WorktreePlan::None,
                    setup: None,
                    organization: None,
                },
                opened: None,
            })),
            issue_id: "i42".into(),
            identifier: "ENG-42".into(),
            title: title.into(),
            url: String::new(),
            branch: branch.into(),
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

    /// Start `launch` with the lab's state directory, `exe` and `PATH`.
    fn start(lab: &Lab, launch: &Launch, exe: &Path, state: &Path) -> Result<()> {
        start_looking(lab, launch, exe, state, 2).map(|_| ())
    }

    /// [`start`], looking `looks` times for the new workspace; its terminal.
    fn start_looking(
        lab: &Lab,
        launch: &Launch,
        exe: &Path,
        state: &Path,
        looks: u32,
    ) -> Result<Option<String>> {
        let _starting = STUBS.read().unwrap();
        let opened = start_with(
            launch,
            state,
            exe,
            OsStr::new(&lab.path),
            4242,
            looks,
            Duration::ZERO,
        );
        opened.map(|found| {
            found.map(|opened| {
                assert_eq!(opened.window, "window:1", "linear-tui's window");
                opened.surface
            })
        })
    }

    /// The `--command` text of the one `new-workspace` call, after the
    /// tree was read.
    fn command_of(lab: &Lab) -> String {
        let calls = lab.calls();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[0][0], "tree");
        calls[1].last().unwrap().clone()
    }

    /// A hand-off opens one workspace named after the issue, in the
    /// repository, telling its terminal the state directory the launch file
    /// is in (always, set or not), with cmux told to be quiet.
    #[test]
    fn a_hand_off_opens_a_workspace_named_after_the_issue() {
        let lab = Lab::new("cmux-open");
        start(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
        )
        .unwrap();
        let calls = lab.calls();
        let text = command_of(&lab);
        assert_eq!(
            calls[1..],
            [vec![
                "new-workspace".to_string(),
                "--name".into(),
                "ENG-42".into(),
                "--cwd".into(),
                lab.repo().display().to_string(),
                "--env".into(),
                format!("LINEAR_TUI_STATE_DIR={}", lab.state().display()),
                "--command".into(),
                text,
            ]]
        );
        assert_eq!(lab.quiet(), ["1", "1"]);
    }

    /// The workspace's command runs linear-tui's launcher with the launch
    /// file and the agent's words, the same in `sh`, `bash` and `zsh`; the
    /// file is owner-only, of version 1, and holds the prompt.
    #[test]
    fn the_workspaces_command_runs_the_launcher_with_its_launch_file() {
        use std::os::unix::fs::PermissionsExt;
        let lab = Lab::new("cmux-command");
        start(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
        )
        .unwrap();
        let text = command_of(&lab);
        for shell in ["/bin/sh", "/bin/bash", "/bin/zsh"] {
            if !Path::new(shell).exists() {
                continue;
            }
            let _ = fs::remove_file(lab.out("launcher-args"));
            lab.run_shell(shell, &text);
            let args = lab.launcher_args();
            assert_eq!(args.len(), 9, "{shell}: {args:?}");
            assert_eq!(args[..3], ["agent", "launch", "--keep-open"], "{shell}");
            assert_eq!(args[4..], ["--", "goose", "run", "-s", "-t"], "{shell}");
            let file = PathBuf::from(&args[3]);
            assert_eq!(file.parent().unwrap(), lab.state().join("handoff"));
            let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(json["version"], 1);
            assert_eq!(json["prompt"], "Work on ENG-42");
        }
    }

    /// No value from Linear reaches cmux's arguments or a shell: a hostile
    /// title and branch travel in the launch file alone, byte for byte.
    #[test]
    fn hostile_linear_values_never_reach_cmux_or_a_shell() {
        let lab = Lab::new("cmux-hostile");
        let title = "$(touch pwned)'; \"x\" `y`\nsecond line";
        let branch = "feat/eng-42-$(id)";
        start(
            &lab,
            &launch(&lab, title, branch, None),
            &lab.exe(),
            &lab.state(),
        )
        .unwrap();
        for call in lab.calls() {
            for word in call {
                assert!(!word.contains("touch pwned"), "{word}");
                assert!(!word.contains("$(id)"), "{word}");
            }
        }
        lab.run_shell("/bin/sh", &command_of(&lab));
        assert!(!lab.dir.join("pwned").exists(), "a shell read the title");
        let file = PathBuf::from(&lab.launcher_args()[3]);
        let json: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(json["title"], title);
        assert_eq!(json["branch"], branch);
    }

    /// linear-tui's own program in a folder with a space reaches the
    /// launcher whole.
    #[test]
    fn an_exe_path_with_a_space_reaches_the_launcher_whole() {
        let lab = Lab::new("cmux-space");
        let exe = lab.exe_in("my apps");
        start(&lab, &launch(&lab, "t", "b", None), &exe, &lab.state()).unwrap();
        let text = command_of(&lab);
        assert!(text.starts_with(&format!("'{}' ", exe.display())), "{text}");
        lab.run_shell("/bin/sh", &text);
        assert_eq!(lab.launcher_args()[..3], ["agent", "launch", "--keep-open"]);
    }

    /// A program or state folder whose path holds a quote is refused,
    /// naming it, before cmux runs, and no launch file is left.
    #[test]
    fn an_exe_or_state_path_with_a_quote_is_refused_before_cmux_runs() {
        let lab = Lab::new("cmux-quote");
        let exe = lab.exe_in("o'brien");
        let error = start(&lab, &launch(&lab, "t", "b", None), &exe, &lab.state()).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains(&exe.display().to_string()), "{text}");
        assert!(text.contains("'\\''"), "{text}");
        assert!(!new_workspace_called(&lab));
        lab.assert_no_launch_file(&lab.state());

        let state = lab.dir.join("st'ate");
        let error = start(&lab, &launch(&lab, "t", "b", None), &lab.exe(), &state).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("st'ate"), "{text}");
        assert!(!new_workspace_called(&lab));
        lab.assert_no_launch_file(&state);
    }

    /// cmux failing to open the workspace says what cmux said, and leaves
    /// no launch file.
    #[test]
    fn cmux_failing_says_so_and_leaves_no_launch_file() {
        let lab = Lab::new("cmux-fails");
        lab.fail("new-workspace", "boom");
        let error = start(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
        )
        .unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "cmux could not open a workspace: boom"
        );
        lab.assert_no_launch_file(&lab.state());
    }

    /// A profile folder that does not exist stops a cmux launch before cmux
    /// runs, and nothing is written.
    #[test]
    fn a_missing_profile_folder_stops_a_cmux_launch_before_cmux_runs() {
        let lab = Lab::new("cmux-profile");
        let missing = lab.dir.join("nowhere");
        let error = start(
            &lab,
            &launch(&lab, "t", "b", Some(missing.clone())),
            &lab.exe(),
            &lab.state(),
        )
        .unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("does not exist"), "{text}");
        assert!(!new_workspace_called(&lab));
        assert!(!lab.state().join("handoff").exists());
    }

    /// Whether cmux was asked to open a workspace.
    fn new_workspace_called(lab: &Lab) -> bool {
        lab.calls().iter().any(|call| call[0] == "new-workspace")
    }

    /// linear-tui (`surface:1` on `ttys001`) in `workspace:1`.
    const LINEAR_TUI_HERE: &str = r#"{"windows":[{"ref":"window:1","workspaces":[{"ref":"workspace:1","title":"linear","panes":[{"ref":"pane:1","surfaces":[{"ref":"surface:1","type":"terminal","tty":"/dev/ttys001"}]}]}]}]}"#;

    /// [`LINEAR_TUI_HERE`], and the new `workspace:9` holding `surface:9`.
    const WITH_THE_NEW_WORKSPACE: &str = r#"{"windows":[{"ref":"window:1","workspaces":[{"ref":"workspace:1","title":"linear","panes":[{"ref":"pane:1","surfaces":[{"ref":"surface:1","type":"terminal","tty":"/dev/ttys001"}]}]},{"ref":"workspace:9","title":"ENG-42","panes":[{"ref":"pane:9","surfaces":[{"ref":"surface:9","type":"terminal","tty":"/dev/ttys009"}]}]}]}]}"#;

    /// When linear-tui runs in cmux, the new workspace's terminal is found,
    /// to dock.
    #[test]
    fn a_new_workspace_is_found_to_dock_when_linear_tui_runs_in_cmux() {
        let lab = Lab::new("cmux-found");
        lab.tree(LINEAR_TUI_HERE);
        lab.own_tty("ttys001");
        lab.tree_after(2, WITH_THE_NEW_WORKSPACE);
        let found = start_looking(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
            3,
        );
        assert_eq!(found.unwrap().as_deref(), Some("surface:9"));
    }

    /// A workspace opened meanwhile under another name is never taken for
    /// the hand-off's: only the one named after the issue is docked.
    #[test]
    fn a_new_workspace_of_another_name_is_not_the_hand_offs() {
        let lab = Lab::new("cmux-other-name");
        lab.tree(LINEAR_TUI_HERE);
        lab.own_tty("ttys001");
        let both = WITH_THE_NEW_WORKSPACE.replace(
            r#"{"ref":"workspace:9""#,
            r#"{"ref":"workspace:8","title":"scratch","panes":[{"ref":"pane:8","surfaces":[{"ref":"surface:8","type":"terminal","tty":"/dev/ttys008"}]}]},{"ref":"workspace:9""#,
        );
        lab.tree_after(2, &both);
        let found = start_looking(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
            3,
        );
        assert_eq!(found.unwrap().as_deref(), Some("surface:9"));
    }

    /// A new workspace under another name alone leaves nothing to dock.
    #[test]
    fn only_another_new_workspace_leaves_nothing_to_dock() {
        let lab = Lab::new("cmux-only-other");
        lab.tree(LINEAR_TUI_HERE);
        lab.own_tty("ttys001");
        lab.tree_after(
            2,
            &WITH_THE_NEW_WORKSPACE.replace(r#""title":"ENG-42""#, r#""title":"scratch""#),
        );
        let found = start_looking(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
            2,
        );
        assert_eq!(found.unwrap(), None);
    }

    /// The issue's new workspace with more than one terminal is not docked.
    #[test]
    fn the_issues_workspace_with_two_terminals_is_not_docked() {
        let lab = Lab::new("cmux-two-terms");
        lab.tree(LINEAR_TUI_HERE);
        lab.own_tty("ttys001");
        lab.tree_after(
            2,
            &WITH_THE_NEW_WORKSPACE.replace(
                r#"{"ref":"surface:9","type":"terminal","tty":"/dev/ttys009"}"#,
                r#"{"ref":"surface:9","type":"terminal","tty":"/dev/ttys009"},{"ref":"surface:10","type":"terminal","tty":"/dev/ttys010"}"#,
            ),
        );
        let found = start_looking(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
            2,
        );
        assert_eq!(found.unwrap(), None);
    }

    /// Outside cmux the new workspace is not looked for: the tree is read
    /// once, before it opens.
    #[test]
    fn outside_cmux_nothing_is_looked_for() {
        let lab = Lab::new("cmux-outside");
        lab.tree(LINEAR_TUI_HERE);
        lab.own_tty("ttys004");
        let found = start_looking(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
            3,
        );
        assert_eq!(found.unwrap(), None);
        let asked: Vec<String> = lab.calls().into_iter().map(|c| c[0].clone()).collect();
        assert_eq!(asked, ["tree", "new-workspace"]);
    }

    /// A workspace cmux never shows leaves nothing to dock, and the hand-off
    /// stands: its launch file is left for the launcher.
    #[test]
    fn a_workspace_that_never_shows_leaves_nothing_to_dock() {
        let lab = Lab::new("cmux-never");
        lab.tree(LINEAR_TUI_HERE);
        lab.own_tty("ttys001");
        let found = start_looking(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
            2,
        );
        assert_eq!(found.unwrap(), None);
        let asked: Vec<String> = lab.calls().into_iter().map(|c| c[0].clone()).collect();
        assert_eq!(asked, ["tree", "new-workspace", "tree", "tree"]);
        let left = fs::read_dir(lab.state().join("handoff")).unwrap().count();
        assert_eq!(left, 1, "the launch file was removed");
    }

    /// cmux not answering before the workspace fails the hand-off: nothing
    /// opens and no launch file is written.
    #[test]
    fn cmux_not_answering_before_the_workspace_fails_the_hand_off() {
        let lab = Lab::new("cmux-silent");
        lab.fail("tree", "no socket");
        let error = start(
            &lab,
            &launch(&lab, "t", "b", None),
            &lab.exe(),
            &lab.state(),
        )
        .unwrap_err();
        assert_eq!(format!("{error:#}"), "cmux did not answer: no socket");
        assert!(!new_workspace_called(&lab));
        lab.assert_no_launch_file(&lab.state());
    }

    /// A call that outlives its limit is stopped, and fails saying so.
    #[test]
    fn a_call_that_hangs_is_stopped_at_its_limit() {
        let lab = Lab::new("cmux-hangs");
        lab.hang("tree");
        let started = std::time::Instant::now();
        let error = {
            let _starting = STUBS.read().unwrap();
            run(
                &lab.cmux().display().to_string(),
                &["tree".to_string()],
                OsStr::new(&lab.path),
                Duration::from_millis(200),
            )
            .unwrap_err()
        };
        assert!(error.to_string().contains("did not answer"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

/// Without Unix a cmux launch is refused, saying so, and nothing is written.
#[cfg(all(test, not(unix)))]
mod windows_tests {
    use super::*;

    #[test]
    fn without_unix_a_cmux_launch_is_refused() {
        let launch = Launch {
            starter: crate::core::entity::Starter::Command(String::new()),
            issue_id: "i42".into(),
            identifier: "ENG-42".into(),
            title: String::new(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
            agent: None,
        };
        let state = std::env::temp_dir().join("linear-tui-cmux-windows");
        let error = start_with(
            &launch,
            &state,
            Path::new("x"),
            OsStr::new(""),
            1,
            0,
            Duration::ZERO,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), NEEDS_UNIX);
        assert!(!state.join("handoff").exists());
    }
}
