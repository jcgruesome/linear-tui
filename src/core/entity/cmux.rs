//! cmux as linear-tui reads and drives it (`terminal = "cmux"`): the shape
//! of `cmux tree --all --json`, the text a new workspace runs, and the moves
//! a dock makes. Running cmux is `crate::infra::cmux`'s job.
//!
//! The tree's shape is taken from `examples/handoff/cmux-agents.sh`,
//! `cmux-show.sh` and the stub in `tests/recipes.rs`, not from cmux's
//! documentation: `{"windows":[{"ref"?,"workspaces":[{"ref","title",
//! "panes":[{"ref"?,"surfaces":[{"ref","type","tty"?}]}]}]}]}`. Other
//! fields are ignored.
//!
//! cmux's help says every command that takes a workspace, pane or surface
//! also takes `--window`, "Window context for workspace/pane/surface refs
//! and indexes", so a ref may mean one thing in one window and another in
//! the next. Every lookup that feeds a move is therefore made within one
//! window, named by its ref, and every move names that window.

use serde::Deserialize;

use super::Embedded;

/// What `cmux tree --all --json` prints.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CmuxTree {
    pub windows: Vec<Window>,
}

/// A cmux window: `window:1`, when cmux gives its ref.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Window {
    #[serde(rename = "ref", default)]
    pub reference: Option<String>,
    pub workspaces: Vec<Workspace>,
}

/// A cmux workspace: `workspace:1`, and the name the sidebar shows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Workspace {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default)]
    pub title: String,
    pub panes: Vec<Pane>,
}

/// A pane of a workspace; the recipes' stub gives it no `ref`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Pane {
    #[serde(rename = "ref", default)]
    pub reference: Option<String>,
    pub surfaces: Vec<Surface>,
}

/// A surface of a pane: a terminal (with its tty) or a browser.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Surface {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub tty: Option<String>,
}

/// A terminal of the tree, with the workspace it is in.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeTerminal {
    /// `surface:7`.
    pub surface: String,
    /// The tty as cmux prints it: `ttys003` or `/dev/ttys003`.
    pub tty: String,
    /// `workspace:3`.
    pub workspace: String,
    /// The workspace's name.
    pub title: String,
    /// The window it is in, when cmux gives its ref.
    pub window: Option<String>,
}

impl CmuxTree {
    /// The tree cmux printed, or why it is not one.
    pub fn parse(json: &str) -> Result<CmuxTree, String> {
        serde_json::from_str(json)
            .map_err(|e| format!("cmux printed a tree linear-tui cannot read: {e}"))
    }

    /// The windows with a ref linear-tui may hand on, or none; a window
    /// whose ref is odd is left out.
    fn windows(&self) -> impl Iterator<Item = (&Window, Option<&str>)> {
        self.windows
            .iter()
            .filter_map(|w| match w.reference.as_deref() {
                None => Some((w, None)),
                Some(r) if is_ref("window", r) => Some((w, Some(r))),
                Some(_) => None,
            })
    }

    /// The workspaces of the window `window`, by its ref; a workspace whose
    /// ref is odd is left out.
    fn workspaces_in(&self, window: &str) -> std::vec::IntoIter<&Workspace> {
        self.windows()
            .filter(|(_, r)| *r == Some(window))
            .flat_map(|(w, _)| w.workspaces.iter())
            .filter(|ws| is_ref("workspace", &ws.reference))
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// Every surface of type `terminal` with a tty, in tree order. A
    /// terminal whose ref or tty is odd (empty, or more than letters,
    /// digits and `/`), or in a workspace or window whose ref is odd, is
    /// left out: nothing from the tree reaches another program unchecked.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "read only by the cmux of a Unix system")
    )]
    pub fn terminals(&self) -> Vec<TreeTerminal> {
        self.windows()
            .flat_map(|(w, window)| {
                w.workspaces
                    .iter()
                    .filter(|ws| is_ref("workspace", &ws.reference))
                    .map(move |ws| (window, ws))
            })
            .flat_map(|(window, ws)| {
                ws.panes
                    .iter()
                    .flat_map(|p| p.surfaces.iter())
                    .filter(|s| s.kind == "terminal" && is_surface(&s.reference))
                    .filter_map(move |s| {
                        s.tty
                            .as_ref()
                            .filter(|tty| is_tty(tty))
                            .map(|tty| TreeTerminal {
                                surface: s.reference.clone(),
                                tty: tty.clone(),
                                workspace: ws.reference.clone(),
                                title: ws.title.clone(),
                                window: window.map(String::from),
                            })
                    })
            })
            .collect()
    }

    /// What the tree holds that linear-tui leaves out, each said in words
    /// for the log: refs and ttys that are not what cmux prints.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "read only by the cmux of a Unix system")
    )]
    pub fn odd_items(&self) -> Vec<String> {
        let mut odd = Vec::new();
        for w in &self.windows {
            if let Some(r) = w.reference.as_deref().filter(|r| !is_ref("window", r)) {
                odd.push(format!("a window ref {r:?}"));
            }
            for ws in &w.workspaces {
                if !is_ref("workspace", &ws.reference) {
                    odd.push(format!("a workspace ref {:?}", ws.reference));
                }
                for p in &ws.panes {
                    if let Some(r) = p.reference.as_deref().filter(|r| !is_ref("pane", r)) {
                        odd.push(format!("a pane ref {r:?}"));
                    }
                    for sf in &p.surfaces {
                        if !is_surface(&sf.reference) {
                            odd.push(format!("a surface ref {:?}", sf.reference));
                        }
                        if let Some(t) = sf.tty.as_deref().filter(|t| !is_tty(t)) {
                            odd.push(format!("a tty {t:?}"));
                        }
                    }
                }
            }
        }
        odd
    }

    /// The workspace of `window` that `surface` is in, or `None`.
    pub fn workspace_of(&self, window: &str, surface: &str) -> Option<&str> {
        self.workspaces_in(window)
            .find(|ws| {
                ws.panes
                    .iter()
                    .any(|p| p.surfaces.iter().any(|s| s.reference == surface))
            })
            .map(|ws| ws.reference.as_str())
    }

    /// Where the terminal on `tty` is: its surface, its pane (when it has a
    /// ref), its workspace, and its window (when it has a ref). An empty
    /// tty is no terminal's.
    pub fn place_of_tty(&self, tty: &str) -> Option<Place<'_>> {
        if !is_tty(tty) {
            return None;
        }
        self.windows().find_map(|(w, window)| {
            w.workspaces
                .iter()
                .filter(|ws| is_ref("workspace", &ws.reference))
                .find_map(|ws| {
                    ws.panes.iter().find_map(|p| {
                        p.surfaces
                            .iter()
                            .filter(|s| is_surface(&s.reference))
                            .find(|s| {
                                s.tty
                                    .as_deref()
                                    .is_some_and(|t| is_tty(t) && same_tty(t, tty))
                            })
                            .map(|s| Place {
                                surface: s.reference.as_str(),
                                pane: p.reference.as_deref().filter(|r| is_ref("pane", r)),
                                workspace: ws.reference.as_str(),
                                window,
                            })
                    })
                })
        })
    }

    /// The name of `workspace` in `window`, when the tree has it.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "read only by the cmux of a Unix system")
    )]
    pub fn title_of(&self, window: &str, workspace: &str) -> Option<&str> {
        self.workspaces_in(window)
            .find(|ws| ws.reference == workspace)
            .map(|ws| ws.title.as_str())
    }

    /// Whether `workspace` of `window` is in the tree and holds no surface
    /// of any kind: only then may linear-tui close it.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "read only by the cmux of a Unix system")
    )]
    pub fn is_empty_workspace(&self, window: &str, workspace: &str) -> bool {
        self.workspaces_in(window)
            .find(|ws| ws.reference == workspace)
            .is_some_and(|ws| ws.panes.iter().all(|p| p.surfaces.is_empty()))
    }

    /// Whether a workspace named `title`, in any window, is in `self` and
    /// not in `before`.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "read only by the cmux of a Unix system")
    )]
    pub fn has_new_named(&self, before: &CmuxTree, title: &str) -> bool {
        let named = |tree: &CmuxTree| -> Vec<(Option<String>, String)> {
            tree.windows
                .iter()
                .flat_map(|w| {
                    w.workspaces
                        .iter()
                        .filter(|ws| ws.title == title)
                        .map(move |ws| (w.reference.clone(), ws.reference.clone()))
                })
                .collect()
        };
        let old = named(before);
        named(self).iter().any(|ws| !old.contains(ws))
    }

    /// Workspaces of `window` in `self` that `before` does not have there,
    /// in tree order.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "read only by the cmux of a Unix system")
    )]
    pub fn new_workspaces(&self, window: &str, before: &CmuxTree) -> Vec<&str> {
        let old: Vec<&str> = before
            .workspaces_in(window)
            .map(|w| w.reference.as_str())
            .collect();
        self.workspaces_in(window)
            .map(|w| w.reference.as_str())
            .filter(|w| !old.contains(w))
            .collect()
    }

    /// The terminal surfaces of `workspace` in `window`, in tree order.
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "read only by the cmux of a Unix system")
    )]
    pub fn terminals_of(&self, window: &str, workspace: &str) -> Vec<&str> {
        self.workspaces_in(window)
            .filter(|ws| ws.reference == workspace)
            .flat_map(|ws| ws.panes.iter().flat_map(|p| p.surfaces.iter()))
            .filter(|s| s.kind == "terminal")
            .map(|s| s.reference.as_str())
            .collect()
    }
}

/// Where a terminal is in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place<'a> {
    pub surface: &'a str,
    /// `None` when cmux gives the pane no ref.
    pub pane: Option<&'a str>,
    pub workspace: &'a str,
    /// `None` when cmux gives the window no ref.
    pub window: Option<&'a str>,
}

/// Whether two ttys are one: equal once a leading `/dev/` is dropped from
/// each, since the sources disagree on which cmux prints.
pub fn same_tty(a: &str, b: &str) -> bool {
    let bare = |t: &str| t.strip_prefix("/dev/").unwrap_or(t).to_string();
    bare(a) == bare(b)
}

/// The issue a branch names: the first `[A-Za-z][A-Za-z0-9]*-[0-9]+`, upper
/// case, as `cmux-agents.sh` reads it. A character outside ASCII ends a run.
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "read only by the cmux of a Unix system")
)]
pub fn issue_in_branch(branch: &str) -> Option<String> {
    let bytes = branch.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if bytes[start].is_ascii_alphabetic() {
            let mut end = start + 1;
            while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'-' {
                let mut digits = end + 1;
                while digits < bytes.len() && bytes[digits].is_ascii_digit() {
                    digits += 1;
                }
                if digits > end + 1 {
                    // Every byte in start..digits is ASCII, so this is a
                    // character boundary.
                    return Some(branch[start..digits].to_ascii_uppercase());
                }
            }
        }
        start += 1;
    }
    None
}

/// `surface:` followed by one or more ASCII digits.
pub fn is_surface(text: &str) -> bool {
    is_ref("surface", text)
}

/// `<kind>:` followed by one or more ASCII digits, as cmux prints a ref.
fn is_ref(kind: &str, text: &str) -> bool {
    text.strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A tty as cmux and `ps` print one: ASCII letters, digits and `/`, not
/// empty.
fn is_tty(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/')
}

/// The text `new-workspace --command` runs: each word in single quotes,
/// joined by spaces, so `sh`, `bash`, `zsh` and `fish` all read back the
/// same words. `Err(c)` for the first `'`, `\` or control character, which
/// no quoting reads the same in all four.
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "read only by the cmux of a Unix system")
)]
pub fn command_text(words: &[String]) -> Result<String, char> {
    let mut quoted = Vec::with_capacity(words.len());
    for word in words {
        if let Some(c) = word
            .chars()
            .find(|c| *c == '\'' || *c == '\\' || c.is_control())
        {
            return Err(c);
        }
        quoted.push(format!("'{word}'"));
    }
    Ok(quoted.join(" "))
}

/// The cmux program, and the agent commands a process is looked for by
/// (`commands()` split on spaces).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmux {
    pub program: String,
    pub names: Vec<String>,
}

/// How a cmux hand-off starts: the checkout to make, as an embedded one
/// (its `organization` is `None`), in a workspace of the cmux program.
#[derive(Debug, Clone, PartialEq)]
pub struct CmuxLaunch {
    pub cmux: Cmux,
    pub checkout: Embedded,
    /// Filled in once the workspace opened: its terminal and window, when
    /// linear-tui runs in cmux and found it there, else why it is not
    /// docked. `None` until then.
    pub opened: Option<Result<Opened, String>>,
}

/// The terminal of a hand-off's new workspace, in linear-tui's window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub surface: String,
    pub window: String,
}

/// A dock asked for: the cmux it is made in, the issue, the agent's
/// terminal, and the agent linear-tui itself docked last in this run, if
/// any, which is the only one it ever sends back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dock {
    pub cmux: Cmux,
    /// `ENG-42`: the name its workspace takes when it is sent back.
    pub identifier: String,
    /// `surface:7`.
    pub surface: String,
    /// The window the agent's terminal is in, as the tree gave it; `None`
    /// when cmux gave none, which no dock accepts.
    pub window: Option<String>,
    /// What linear-tui docked last in this run; `None` after a restart,
    /// and once that agent was sent back.
    pub docked: Option<Docked>,
}

/// An agent linear-tui docked beside itself: its terminal, and its issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Docked {
    pub surface: String,
    pub identifier: String,
}

/// One move of a dock or a send-back.
#[derive(Debug, Clone, PartialEq, Eq)]
/// Every move names the window it is made in (`--window`), linear-tui's.
pub enum CmuxStep {
    BreakPane {
        surface: String,
        workspace: String,
        window: String,
    },
    /// After `surface` shows outside `from` in a fresh tree of `window`,
    /// name its workspace `title`.
    RenameWhenMoved {
        surface: String,
        from: String,
        title: String,
        window: String,
    },
    MoveSurface {
        target_pane: String,
        surface: String,
        workspace: String,
        window: String,
    },
    SplitOff {
        surface: String,
        workspace: String,
        window: String,
    },
    /// Close the workspace the agent left, but only when a fresh tree,
    /// read after the move, shows it still there and holding no surface of
    /// any kind; a tree that cannot be read closes nothing.
    CloseIfEmpty { workspace: String, window: String },
}

impl CmuxStep {
    #[cfg_attr(not(unix), allow(dead_code, reason = "cmux runs only on Unix"))]
    /// cmux's arguments, as `cmux-show.sh` gives them; for
    /// `RenameWhenMoved`, `moved_to` is the workspace found, which it must
    /// be given (the one name never given is linear-tui's own workspace).
    pub fn args(&self, moved_to: Option<&str>) -> Vec<String> {
        let words: Vec<&str> = match self {
            Self::BreakPane {
                surface,
                workspace,
                window,
            } => vec![
                "break-pane",
                "--surface",
                surface,
                "--workspace",
                workspace,
                "--window",
                window,
                "--no-focus",
            ],
            Self::RenameWhenMoved { title, window, .. } => vec![
                "rename-workspace",
                "--workspace",
                moved_to.expect("a rename is given the workspace the agent moved to"),
                "--window",
                window,
                "--",
                title,
            ],
            Self::MoveSurface {
                target_pane,
                surface,
                workspace,
                window,
            } => vec![
                "move-surface",
                "--pane",
                target_pane,
                "--surface",
                surface,
                "--workspace",
                workspace,
                "--window",
                window,
                "--focus",
                "false",
            ],
            Self::SplitOff {
                surface,
                workspace,
                window,
            } => vec![
                "split-off",
                "--surface",
                surface,
                "right",
                "--workspace",
                workspace,
                "--window",
                window,
                "--focus",
                "false",
            ],
            Self::CloseIfEmpty { workspace, window } => {
                vec![
                    "close-workspace",
                    "--workspace",
                    workspace,
                    "--window",
                    window,
                ]
            }
        };
        words.into_iter().map(String::from).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree the recipes' stub prints: one terminal, no pane ref.
    const RECIPES_TREE: &str = r#"{"windows":[{"workspaces":[{"ref":"workspace:1","title":"w","panes":[{"surfaces":[{"ref":"surface:0","type":"terminal","tty":"/dev/ttys000"}]}]}]}]}"#;

    /// A tree of two workspaces: linear-tui on `ttys001` in `pane:2` of
    /// `workspace:1`, an agent on `ttys003` in `workspace:3`.
    fn two_workspaces() -> CmuxTree {
        CmuxTree::parse(
            r#"{"windows":[{"ref":"window:1","workspaces":[
                {"ref":"workspace:1","title":"linear","panes":[{"ref":"pane:2","surfaces":[{"ref":"surface:1","type":"terminal","tty":"ttys001"}]}]},
                {"ref":"workspace:3","title":"ENG-7","panes":[{"ref":"pane:4","surfaces":[{"ref":"surface:7","type":"terminal","tty":"ttys003"}]}]}
            ]}]}"#,
        )
        .unwrap()
    }

    /// The tree is read in the shape the recipes' stub prints, where a pane
    /// has no ref.
    #[test]
    fn the_tree_is_read_in_the_shape_the_recipes_use() {
        let tree = CmuxTree::parse(RECIPES_TREE).unwrap();
        assert_eq!(
            tree.terminals(),
            [TreeTerminal {
                surface: "surface:0".into(),
                tty: "/dev/ttys000".into(),
                workspace: "workspace:1".into(),
                title: "w".into(),
                window: None,
            }]
        );
    }

    /// Fields linear-tui does not read are ignored.
    #[test]
    fn unknown_fields_are_ignored() {
        let tree = CmuxTree::parse(
            r#"{"id":1,"windows":[{"id":"w","selected":true,"workspaces":[{"ref":"workspace:1","id":"x","selected":true,"title":"w","panes":[{"ref":"pane:1","id":"p","surfaces":[{"ref":"surface:0","id":"s","selected":true,"type":"terminal","tty":"ttys000"}]}]}]}]}"#,
        )
        .unwrap();
        assert_eq!(tree.terminals().len(), 1);
    }

    /// Browsers, and terminals with no tty, are not terminals to look at.
    #[test]
    fn terminals_skip_browsers_and_surfaces_without_a_tty() {
        let tree = CmuxTree::parse(
            r#"{"windows":[{"workspaces":[{"ref":"workspace:1","panes":[{"surfaces":[
                {"ref":"surface:1","type":"browser","tty":"ttys001"},
                {"ref":"surface:2","type":"terminal","tty":null},
                {"ref":"surface:3","type":"terminal"},
                {"ref":"surface:4","type":"terminal","tty":"ttys004"}
            ]}]}]}]}"#,
        )
        .unwrap();
        let surfaces: Vec<String> = tree.terminals().into_iter().map(|t| t.surface).collect();
        assert_eq!(surfaces, ["surface:4"]);
        assert_eq!(tree.terminals()[0].title, "");
    }

    /// A tree with no windows has no terminals.
    #[test]
    fn an_empty_tree_has_no_terminals() {
        let tree = CmuxTree::parse(r#"{"windows":[]}"#).unwrap();
        assert!(tree.terminals().is_empty());
        assert_eq!(tree.place_of_tty("ttys001"), None);
    }

    /// What is not a tree is an error, not an empty tree.
    #[test]
    fn a_tree_that_is_not_json_is_an_error() {
        assert!(CmuxTree::parse("not json").is_err());
        assert!(CmuxTree::parse("{}").is_err());
    }

    /// What is not a ref or a tty is never handed on: a terminal with an
    /// empty or odd tty, or an odd ref, is skipped, and said to be.
    #[test]
    fn odd_refs_and_ttys_are_skipped_and_named() {
        let tree = CmuxTree::parse(
            r#"{"windows":[{"ref":"window:1","workspaces":[
                {"ref":"workspace:1","panes":[{"ref":"pane:1","surfaces":[
                    {"ref":"surface:1","type":"terminal","tty":""},
                    {"ref":"surface:2","type":"terminal","tty":"tty s; x"},
                    {"ref":"--surface","type":"terminal","tty":"ttys003"},
                    {"ref":"surface:4","type":"terminal","tty":"/dev/ttys004"}]}]},
                {"ref":"-x","panes":[{"ref":"pane:5","surfaces":[{"ref":"surface:5","type":"terminal","tty":"ttys005"}]}]},
                {"ref":"workspace:6","panes":[{"ref":"pane 6","surfaces":[{"ref":"surface:6","type":"terminal","tty":"ttys006"}]}]}
            ]},{"ref":"window;2","workspaces":[
                {"ref":"workspace:7","panes":[{"ref":"pane:7","surfaces":[{"ref":"surface:7","type":"terminal","tty":"ttys007"}]}]}
            ]}]}"#,
        )
        .unwrap();
        let surfaces: Vec<String> = tree.terminals().into_iter().map(|t| t.surface).collect();
        assert_eq!(surfaces, ["surface:4", "surface:6"]);
        assert_eq!(tree.place_of_tty("ttys005"), None);
        assert_eq!(tree.place_of_tty("ttys007"), None);
        assert_eq!(
            tree.place_of_tty("ttys006").map(|p| p.pane),
            Some(None),
            "an odd pane ref is no ref"
        );
        assert_eq!(tree.workspace_of("window:1", "surface:5"), None);
        let odd = tree.odd_items();
        for item in ["\"\"", "tty s; x", "--surface", "-x", "pane 6", "window;2"] {
            assert!(odd.iter().any(|o| o.contains(item)), "{item}: {odd:?}");
        }
    }

    /// A tty matches with or without `/dev/`, either way round.
    #[test]
    fn a_tty_matches_with_or_without_dev() {
        assert!(same_tty("ttys003", "/dev/ttys003"));
        assert!(same_tty("/dev/ttys003", "ttys003"));
        assert!(same_tty("ttys003", "ttys003"));
        assert!(!same_tty("ttys003", "ttys004"));
    }

    /// linear-tui's pane and workspace are found by the tty it runs on.
    #[test]
    fn linear_tuis_place_is_found_by_its_tty() {
        let tree = two_workspaces();
        assert_eq!(
            tree.place_of_tty("/dev/ttys001"),
            Some(Place {
                surface: "surface:1",
                pane: Some("pane:2"),
                workspace: "workspace:1",
                window: Some("window:1"),
            })
        );
        assert_eq!(tree.place_of_tty(""), None);
        assert_eq!(tree.place_of_tty("ttys009"), None);
        assert_eq!(
            tree.workspace_of("window:1", "surface:7"),
            Some("workspace:3")
        );
        assert_eq!(tree.workspace_of("window:1", "surface:99"), None);
        assert_eq!(tree.workspace_of("window:2", "surface:7"), None);
        assert_eq!(tree.terminals_of("window:1", "workspace:3"), ["surface:7"]);
        assert_eq!(tree.title_of("window:1", "workspace:3"), Some("ENG-7"));
    }

    /// A workspace is empty only when the tree has it and it holds no
    /// surface of any kind.
    #[test]
    fn a_workspace_is_empty_only_with_no_surface_at_all() {
        let tree = CmuxTree::parse(
            r#"{"windows":[{"ref":"window:1","workspaces":[
                {"ref":"workspace:1","panes":[]},
                {"ref":"workspace:2","panes":[{"ref":"pane:2","surfaces":[]}]},
                {"ref":"workspace:3","panes":[{"surfaces":[{"ref":"surface:3","type":"browser"}]}]},
                {"ref":"workspace:4","panes":[{"surfaces":[{"ref":"surface:4","type":"terminal","tty":null}]}]}
            ]}]}"#,
        )
        .unwrap();
        assert!(tree.is_empty_workspace("window:1", "workspace:1"));
        assert!(tree.is_empty_workspace("window:1", "workspace:2"));
        assert!(!tree.is_empty_workspace("window:1", "workspace:3"));
        assert!(!tree.is_empty_workspace("window:1", "workspace:4"));
        assert!(!tree.is_empty_workspace("window:1", "workspace:9"));
        assert!(!tree.is_empty_workspace("window:2", "workspace:1"));
    }

    /// A new workspace is one the tree before lacked.
    #[test]
    fn a_new_workspace_is_one_the_old_tree_lacks() {
        let before = CmuxTree::parse(
            &RECIPES_TREE.replace(r#"{"workspaces""#, r#"{"ref":"window:1","workspaces""#),
        )
        .unwrap();
        let after = two_workspaces();
        assert_eq!(after.new_workspaces("window:1", &before), ["workspace:3"]);
        assert!(before.new_workspaces("window:1", &after).is_empty());
        assert!(after.new_workspaces("window:2", &before).is_empty());
    }

    /// The issue is the first identifier in the branch, upper case.
    #[test]
    fn the_issue_is_the_first_identifier_in_the_branch() {
        assert_eq!(
            issue_in_branch("feat/eng-42-fix").as_deref(),
            Some("ENG-42")
        );
        assert_eq!(
            issue_in_branch("x/eng-42-eng-43").as_deref(),
            Some("ENG-42")
        );
        assert_eq!(issue_in_branch("1abc-2").as_deref(), Some("ABC-2"));
        for none in ["main", "release-", "-42", "é-1", ""] {
            assert_eq!(issue_in_branch(none), None, "{none}");
        }
    }

    /// A surface is `surface:` and digits, nothing else.
    #[test]
    fn a_surface_is_surface_and_digits() {
        assert!(is_surface("surface:12"));
        for not in ["surface:", "surface:1a", "workspace:1", "-x", " surface:1"] {
            assert!(!is_surface(not), "{not}");
        }
    }

    /// Each word of the workspace's command is single-quoted, a space kept
    /// inside its word.
    #[test]
    fn each_word_is_quoted() {
        let words: Vec<String> = [
            "/Users/a b/linear-tui",
            "agent",
            "launch",
            "--keep-open",
            "/s/h/ENG-42-1.json",
            "--",
            "goose",
            "run",
            "-s",
            "-t",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            command_text(&words).unwrap(),
            "'/Users/a b/linear-tui' 'agent' 'launch' '--keep-open' '/s/h/ENG-42-1.json' '--' 'goose' 'run' '-s' '-t'"
        );
    }

    /// A quote, a backslash or a control character is refused; what single
    /// quotes keep literal is kept.
    #[test]
    fn a_quote_backslash_or_control_character_is_refused() {
        for bad in ['\'', '\\', '\n', '\t', '\u{7}'] {
            assert_eq!(command_text(&[format!("a{bad}b")]), Err(bad), "{bad:?}");
        }
        assert_eq!(
            command_text(&[
                "$x".into(),
                "`y`".into(),
                "*".into(),
                ";".into(),
                "a b".into()
            ])
            .unwrap(),
            "'$x' '`y`' '*' ';' 'a b'"
        );
    }

    /// Each step gives cmux the arguments `cmux-show.sh` gives it.
    #[test]
    fn each_step_has_cmux_show_shs_arguments() {
        let s = |v: &[&str]| v.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let w = || "window:1".to_string();
        assert_eq!(
            CmuxStep::BreakPane {
                surface: "surface:5".into(),
                workspace: "workspace:1".into(),
                window: w(),
            }
            .args(None),
            s(&[
                "break-pane",
                "--surface",
                "surface:5",
                "--workspace",
                "workspace:1",
                "--window",
                "window:1",
                "--no-focus"
            ])
        );
        assert_eq!(
            CmuxStep::RenameWhenMoved {
                surface: "surface:5".into(),
                from: "workspace:1".into(),
                title: "ENG-7".into(),
                window: w(),
            }
            .args(Some("workspace:9")),
            s(&[
                "rename-workspace",
                "--workspace",
                "workspace:9",
                "--window",
                "window:1",
                "--",
                "ENG-7"
            ])
        );
        assert_eq!(
            CmuxStep::MoveSurface {
                target_pane: "pane:1".into(),
                surface: "surface:7".into(),
                workspace: "workspace:1".into(),
                window: w(),
            }
            .args(None),
            s(&[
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
                "false"
            ])
        );
        assert_eq!(
            CmuxStep::SplitOff {
                surface: "surface:7".into(),
                workspace: "workspace:1".into(),
                window: w(),
            }
            .args(None),
            s(&[
                "split-off",
                "--surface",
                "surface:7",
                "right",
                "--workspace",
                "workspace:1",
                "--window",
                "window:1",
                "--focus",
                "false"
            ])
        );
        assert_eq!(
            CmuxStep::CloseIfEmpty {
                workspace: "workspace:3".into(),
                window: w(),
            }
            .args(None),
            s(&[
                "close-workspace",
                "--workspace",
                "workspace:3",
                "--window",
                "window:1"
            ])
        );
    }
}
