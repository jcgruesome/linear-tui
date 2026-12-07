//! Docking a cmux agent beside linear-tui, or sending it back (`g w`, and
//! a person's hand-off): what `examples/handoff/cmux-show.sh` does, each
//! call run as a program. The rules are `usecase::agent::dock`'s; this reads
//! what they judge and carries out the moves they answer.

use std::ffi::OsStr;
use std::time::Duration;

use anyhow::Result;

use crate::core::entity::{Dock, Docked};

/// How many times a move is looked for, and how long apart, as
/// `cmux-show.sh` looks: cmux answers before its tree shows the move.
#[cfg_attr(not(unix), allow(dead_code, reason = "cmux runs only on Unix"))]
pub const LOOKS: u32 = 20;
#[cfg_attr(not(unix), allow(dead_code, reason = "cmux runs only on Unix"))]
pub const EVERY: Duration = Duration::from_millis(100);

/// Carry out `dock` from linear-tui's own process, on the `PATH` of its
/// environment. Runs off the async threads.
pub async fn dock(dock: &Dock) -> Result<Option<Docked>> {
    let dock = dock.clone();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let pid = std::process::id();
    tokio::task::spawn_blocking(move || dock_with(&dock, &path, pid, LOOKS, EVERY))
        .await
        .map_err(|error| anyhow::anyhow!("moving the agent stopped: {error}"))?
}

/// [`dock`], for the process `pid`, on `path`, a move looked for `looks`
/// times `every` apart: what linear-tui has docked beside itself after it
/// (this agent, or nothing once it was sent back).
///
/// In order: read the tree; linear-tui's tty (`ps -o tty= -p <pid>`); the
/// rules of `usecase::agent::dock`, given the agent linear-tui docked last
/// (`dock.docked`), a refusal failing in its words; then each move. A send-back's rename waits for the move to show, and
/// fails when it never does. The workspace the agent left is closed only
/// when a tree read after the move shows it still there and empty; a tree
/// that cannot be read then closes nothing. A split cmux refuses after the
/// join, which would leave the agent a tab over linear-tui, puts the agent
/// back in a workspace of its own, and the error says how that went.
#[cfg(unix)]
pub fn dock_with(
    dock: &Dock,
    path: &OsStr,
    pid: u32,
    looks: u32,
    every: Duration,
) -> Result<Option<Docked>> {
    use anyhow::{anyhow, bail};

    use super::{CALL_LIMIT, own_tty_with, run, tree_with};
    use crate::core::entity::CmuxStep;
    use crate::core::usecase::agent;

    let program = &dock.cmux.program;
    let tree = tree_with(program, path)?;
    let tty = own_tty_with(pid, path)?;
    let steps = agent::dock(
        &tree,
        &tty,
        &dock.surface,
        &dock.identifier,
        dock.window.as_deref(),
        dock.docked.as_ref(),
    )
    .map_err(|refusal| anyhow!("{refusal}"))?;
    // A dock that only sends this agent back ends with its rename.
    let docking = !matches!(
        steps.last(),
        Some(CmuxStep::RenameWhenMoved { surface, .. }) if *surface == dock.surface
    );
    for step in steps {
        let call = |moved_to: Option<&str>, failed: &str| {
            run(program, &step.args(moved_to), path, CALL_LIMIT)
                .map(|_| ())
                .map_err(|error| anyhow!("{failed}: {error:#}"))
        };
        match &step {
            CmuxStep::BreakPane { .. } => call(None, "cmux could not move the agent back")?,
            CmuxStep::RenameWhenMoved {
                surface,
                from,
                window,
                ..
            } => {
                let mut moved = None;
                for _ in 0..looks {
                    std::thread::sleep(every);
                    let now = tree_with(program, path)?;
                    if let Some(workspace) = now.workspace_of(window, surface)
                        && workspace != from
                    {
                        moved = Some(workspace.to_string());
                        break;
                    }
                }
                let Some(moved) = moved else {
                    bail!("cmux did not show the agent moved back");
                };
                call(Some(&moved), "cmux could not move the agent back")?;
            }
            CmuxStep::MoveSurface { .. } => call(None, "cmux could not bring the agent here")?,
            CmuxStep::SplitOff {
                surface,
                workspace,
                window,
            } => {
                if let Err(error) = run(program, &step.args(None), path, CALL_LIMIT) {
                    // Joined but not split off, the agent is a tab over
                    // linear-tui: put it back in a workspace of its own.
                    let back = CmuxStep::BreakPane {
                        surface: surface.clone(),
                        workspace: workspace.clone(),
                        window: window.clone(),
                    };
                    match run(program, &back.args(None), path, CALL_LIMIT) {
                        Ok(_) => bail!(
                            "cmux could not split the agent off: {error:#}; it was moved back \
                             to a workspace of its own"
                        ),
                        Err(again) => bail!(
                            "cmux could not split the agent off: {error:#}; moving it back \
                             failed too ({again:#}), so it may be a tab over linear-tui in its pane"
                        ),
                    }
                }
            }
            CmuxStep::CloseIfEmpty { workspace, window } => match tree_with(program, path) {
                Ok(now) if now.is_empty_workspace(window, workspace) => call(
                    None,
                    &format!("cmux could not close the empty workspace {workspace}"),
                )?,
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%workspace, "not closed, as the tree could not be read: {error:#}");
                }
            },
        }
    }
    Ok(docking.then(|| Docked {
        surface: dock.surface.clone(),
        identifier: dock.identifier.clone(),
    }))
}

/// Without Unix there is no cmux to dock in.
#[cfg(not(unix))]
pub fn dock_with(
    _dock: &Dock,
    _path: &OsStr,
    _pid: u32,
    _looks: u32,
    _every: Duration,
) -> Result<Option<Docked>> {
    anyhow::bail!(super::NEEDS_UNIX)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::support::{Lab, STUBS, Term};
    use super::*;
    use crate::core::entity::Cmux;

    /// linear-tui (`surface:1`, `ttys000`) in `pane:1` of `workspace:1`;
    /// with `docked`, the agent on ENG-5 (`surface:5`, `ttys001`) beside it;
    /// the agent on ENG-7 (`surface:7`, `ttys002`) alone in `workspace:3`.
    fn tree(docked: bool) -> String {
        let beside = if docked {
            r#",{"ref":"pane:2","surfaces":[{"ref":"surface:5","type":"terminal","tty":"/dev/ttys001"}]}"#
        } else {
            ""
        };
        let away = if docked {
            ""
        } else {
            r#",{"ref":"workspace:5","title":"ENG-5","panes":[{"ref":"pane:5","surfaces":[{"ref":"surface:5","type":"terminal","tty":"/dev/ttys001"}]}]}"#
        };
        format!(
            r#"{{"windows":[{{"ref":"window:1","workspaces":[
                {{"ref":"workspace:1","title":"linear","panes":[{{"ref":"pane:1","surfaces":[{{"ref":"surface:1","type":"terminal","tty":"/dev/ttys000"}}]}}{beside}]}},
                {{"ref":"workspace:3","title":"ENG-7","panes":[{{"ref":"pane:3","surfaces":[{{"ref":"surface:7","type":"terminal","tty":"/dev/ttys002"}}]}}]}}{away}
            ]}}]}}"#
        )
    }

    /// The tree once the agent on ENG-5 was sent back to `workspace:9`.
    fn moved_back() -> String {
        tree(false).replace("workspace:5", "workspace:9")
    }

    /// A lab whose terminals are linear-tui's and the two agents', with
    /// linear-tui on `ttys000`; the tree as [`tree`] gives it.
    fn lab(name: &str, docked: bool) -> Lab {
        let lab = Lab::new(name);
        lab.terminals(&[
            Term::new("linear-tui", "main"),
            Term::new("claude x", "feat/eng-5-x"),
            Term::new("claude y", "feat/eng-7-y"),
        ]);
        lab.tree(&tree(docked));
        lab.own_tty("ttys000");
        lab
    }

    /// Dock the agent on `surface` for `identifier`, looking `looks` times.
    fn docking(lab: &Lab, surface: &str, identifier: &str, looks: u32) -> Result<Option<Docked>> {
        docking_after(lab, surface, identifier, looks, None)
    }

    /// [`docking`], linear-tui having docked `docked` last.
    fn docking_after(
        lab: &Lab,
        surface: &str,
        identifier: &str,
        looks: u32,
        docked: Option<Docked>,
    ) -> Result<Option<Docked>> {
        let dock = Dock {
            cmux: Cmux {
                program: lab.cmux().display().to_string(),
                names: vec!["claude".into()],
            },
            identifier: identifier.into(),
            surface: surface.into(),
            window: Some("window:1".into()),
            docked,
        };
        let _starting = STUBS.read().unwrap();
        dock_with(&dock, OsStr::new(&lab.path), 4242, looks, Duration::ZERO)
    }

    /// linear-tui docked the agent on ENG-5 last.
    fn docked_5() -> Option<Docked> {
        Some(Docked {
            surface: "surface:5".into(),
            identifier: "ENG-5".into(),
        })
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|w| w.to_string()).collect()
    }

    const TREE: &[&str] = &["tree", "--all", "--json"];
    const MOVE: &[&str] = &[
        "move-surface",
        "--pane",
        "pane:1",
        "--surface",
        "surface:7",
        "--workspace",
        "workspace:1",
        "--window",
        "window:1",
        "--focus",
        "false",
    ];
    const SPLIT: &[&str] = &[
        "split-off",
        "--surface",
        "surface:7",
        "right",
        "--workspace",
        "workspace:1",
        "--window",
        "window:1",
        "--focus",
        "false",
    ];
    const CLOSE: &[&str] = &[
        "close-workspace",
        "--workspace",
        "workspace:3",
        "--window",
        "window:1",
    ];
    const BREAK_5: &[&str] = &[
        "break-pane",
        "--surface",
        "surface:5",
        "--workspace",
        "workspace:1",
        "--window",
        "window:1",
        "--no-focus",
    ];
    const RENAME_5: &[&str] = &[
        "rename-workspace",
        "--workspace",
        "workspace:9",
        "--window",
        "window:1",
        "--",
        "ENG-5",
    ];

    /// The tree once the agent on ENG-7 has left `workspace:3`, which is
    /// then empty.
    fn agent_7_left() -> String {
        tree(false).replace(
            r#"{"ref":"pane:3","surfaces":[{"ref":"surface:7","type":"terminal","tty":"/dev/ttys002"}]}"#,
            "",
        )
    }

    /// Docking makes `cmux-show.sh`'s calls, in its order, and closes the
    /// workspace the agent left once a fresh tree shows it empty.
    #[test]
    fn docking_makes_cmux_show_shs_calls_in_order() {
        let lab = lab("dock-calls", false);
        lab.tree_after(2, &agent_7_left());
        docking(&lab, "surface:7", "ENG-7", 3).unwrap();
        assert_eq!(
            lab.calls(),
            [
                words(TREE),
                words(MOVE),
                words(SPLIT),
                words(TREE),
                words(CLOSE)
            ]
        );
    }

    /// A terminal beside linear-tui that linear-tui did not dock (a split
    /// the user placed there) is never sent back.
    #[test]
    fn a_split_linear_tui_did_not_dock_stays_where_it_is() {
        let lab = lab("dock-user-split", true);
        docking(&lab, "surface:7", "ENG-7", 3).unwrap();
        assert_eq!(
            lab.calls(),
            [words(TREE), words(MOVE), words(SPLIT), words(TREE)]
        );
    }

    /// linear-tui's own terminal is refused, and nothing is moved.
    #[test]
    fn linear_tuis_own_terminal_is_never_docked() {
        let lab = lab("dock-own", false);
        let error = docking(&lab, "surface:1", "ENG-1", 3).unwrap_err();
        assert_eq!(
            error.to_string(),
            "`surface:1` is linear-tui's own terminal: it is not docked"
        );
        assert_eq!(lab.calls(), [words(TREE)]);
    }

    /// A workspace that still holds anything once the agent left (the
    /// user's own split, another agent) is never closed.
    #[test]
    fn a_workspace_that_still_holds_anything_is_never_closed() {
        let lab = lab("dock-keep", false);
        docking(&lab, "surface:7", "ENG-7", 3).unwrap();
        assert_eq!(
            lab.calls(),
            [words(TREE), words(MOVE), words(SPLIT), words(TREE)]
        );
    }

    /// A tree that cannot be read after the move closes nothing.
    #[test]
    fn a_tree_that_cannot_be_read_after_the_move_closes_nothing() {
        let lab = lab("dock-blind", false);
        lab.fail_on("tree", 2, "no socket");
        docking(&lab, "surface:7", "ENG-7", 3).unwrap();
        let asked: Vec<String> = lab.calls().into_iter().map(|c| c[0].clone()).collect();
        assert_eq!(asked, ["tree", "move-surface", "split-off", "tree"]);
    }

    /// An agent already beside linear-tui is sent back, and its new
    /// workspace named after its issue once the move shows.
    #[test]
    fn sending_back_names_the_new_workspace_after_the_issue() {
        let lab = lab("dock-back", true);
        lab.tree_after(2, &moved_back());
        let now = docking(&lab, "surface:5", "ENG-5", 3).unwrap();
        assert_eq!(now, None, "nothing is docked once it went back");
        assert_eq!(
            lab.calls(),
            [words(TREE), words(BREAK_5), words(TREE), words(RENAME_5)]
        );
    }

    /// The agent docked before goes back first, then the new one docks.
    #[test]
    fn the_agent_docked_before_goes_back_first() {
        let lab = lab("dock-swap", true);
        lab.tree_after(2, &moved_back());
        let now = docking_after(&lab, "surface:7", "ENG-7", 3, docked_5()).unwrap();
        assert_eq!(now.map(|d| d.surface).as_deref(), Some("surface:7"));
        assert_eq!(
            lab.calls(),
            [
                words(TREE),
                words(BREAK_5),
                words(TREE),
                words(RENAME_5),
                words(MOVE),
                words(SPLIT),
                words(TREE)
            ]
        );
    }

    /// cmux failing to close an empty workspace says so.
    #[test]
    fn a_failed_close_of_an_empty_workspace_says_so() {
        let lab = lab("dock-close", false);
        lab.tree_after(2, &agent_7_left());
        lab.fail("close-workspace", "busy");
        let error = docking(&lab, "surface:7", "ENG-7", 3).unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "cmux could not close the empty workspace workspace:3: busy"
        );
    }

    /// A join cmux refuses fails in `cmux-show.sh`'s words, with what cmux
    /// said, and nothing after it runs.
    #[test]
    fn a_failed_join_says_what_cmux_said() {
        let lab = lab("dock-join", false);
        lab.fail("move-surface", "no such pane");
        let error = docking(&lab, "surface:7", "ENG-7", 3).unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "cmux could not bring the agent here: no such pane"
        );
        assert_eq!(lab.calls(), [words(TREE), words(MOVE)]);
    }

    /// A split cmux refuses after the join puts the agent back in a
    /// workspace of its own, and says both.
    #[test]
    fn a_failed_split_puts_the_agent_back_and_says_so() {
        let lab = lab("dock-split", false);
        lab.fail("split-off", "no room");
        let error = docking(&lab, "surface:7", "ENG-7", 3).unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "cmux could not split the agent off: no room; it was moved back to a workspace of its own"
        );
        let asked: Vec<String> = lab.calls().into_iter().map(|c| c[0].clone()).collect();
        assert_eq!(asked, ["tree", "move-surface", "split-off", "break-pane"]);
        assert_eq!(
            lab.calls()[3],
            words(&[
                "break-pane",
                "--surface",
                "surface:7",
                "--workspace",
                "workspace:1",
                "--window",
                "window:1",
                "--no-focus"
            ])
        );
    }

    /// When putting the agent back fails too, the error says it may cover
    /// linear-tui.
    #[test]
    fn a_failed_split_that_cannot_be_undone_says_linear_tui_may_be_hidden() {
        let lab = lab("dock-split-stuck", false);
        lab.fail("split-off", "no room");
        lab.fail("break-pane", "stuck");
        let error = docking(&lab, "surface:7", "ENG-7", 3).unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "cmux could not split the agent off: no room; moving it back failed too (stuck), \
             so it may be a tab over linear-tui in its pane"
        );
    }

    /// Outside a cmux terminal nothing is moved: only the tree is read.
    #[test]
    fn outside_a_cmux_terminal_nothing_is_moved() {
        let lab = lab("dock-outside", false);
        lab.own_tty("ttys009");
        let error = docking(&lab, "surface:7", "ENG-7", 3).unwrap_err();
        assert_eq!(
            error.to_string(),
            "linear-tui is not running in a cmux terminal"
        );
        assert_eq!(lab.calls(), [words(TREE)]);
    }

    /// A move cmux never shows fails after its looks, and nothing is
    /// renamed.
    #[test]
    fn a_move_cmux_never_shows_fails_after_its_looks() {
        let lab = lab("dock-never", true);
        let error = docking(&lab, "surface:5", "ENG-5", 3).unwrap_err();
        assert_eq!(error.to_string(), "cmux did not show the agent moved back");
        assert_eq!(
            lab.calls(),
            [
                words(TREE),
                words(BREAK_5),
                words(TREE),
                words(TREE),
                words(TREE)
            ]
        );
    }
}
