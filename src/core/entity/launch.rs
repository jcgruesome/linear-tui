//! How a build starts its coding agent: in which terminal, and in what
//! checkout of the repository.
//!
//! Pure description: the choices the settings offer, as values the core can
//! judge. Reading them from config.toml belongs to the outer layers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{IssueId, ProfileFolder};

/// Where a build starts its agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Terminal {
    /// lineup's own terminal: a hosted agent, shown in its pane.
    Embedded,
    /// The user's `build` command, run as before.
    Command,
    /// A cmux workspace per agent, running lineup's launcher.
    Cmux,
}

/// The ids `agent.terminal` takes, in the order the settings offer them.
pub const TERMINALS: &[&str] = &["embedded", "command", "cmux"];

/// How the checkout an agent works in is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeKind {
    /// A git worktree and branch, made from the remote's default branch.
    Git,
    /// The user's `worktree_command`, which adds one worktree.
    Command,
    /// No worktree: the agent works in the repository itself.
    None,
}

/// The ids `agent.worktree` takes, in the order the settings offer them.
pub const WORKTREES: &[&str] = &["git", "command", "none"];

impl Terminal {
    /// The terminal `id` names, if it is one of [`TERMINALS`].
    pub fn from_id(id: &str) -> Option<Terminal> {
        match id {
            "embedded" => Some(Terminal::Embedded),
            "command" => Some(Terminal::Command),
            "cmux" => Some(Terminal::Cmux),
            _ => None,
        }
    }
}

impl WorktreeKind {
    /// The kind of worktree `id` names, if it is one of [`WORKTREES`].
    pub fn from_id(id: &str) -> Option<WorktreeKind> {
        match id {
            "git" => Some(WorktreeKind::Git),
            "command" => Some(WorktreeKind::Command),
            "none" => Some(WorktreeKind::None),
            _ => None,
        }
    }
}

/// The longest a worktree's folder name (the slug) may be, in characters.
pub const SLUG_LENGTH: usize = 48;

/// The default folder git worktrees are made in, relative to the
/// repository; `{repo}` is the repository's folder name.
pub const DEFAULT_WORKTREE_DIR: &str = "../{repo}-worktrees";

/// The build settings one entry of config.toml sets (`[agent]`, or a
/// repository's `[workspaces."<path>"]`): each `None` where the entry is
/// silent. Every path in here is canonical where it exists.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepoSettings {
    pub harness: Option<String>,
    /// The words of a `custom` agent.
    pub harness_command: Option<String>,
    /// The home directory expanded.
    pub harness_profile: Option<ProfileFolder>,
    pub worktree: Option<WorktreeKind>,
    /// `~/` expanded; a relative folder is kept relative (to the repository).
    pub worktree_dir: Option<PathBuf>,
    pub worktree_command: Option<String>,
    pub setup: Option<String>,
}

/// One repository's settings, each key from its own entry, else `[agent]`,
/// else the default.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub harness: Option<String>,
    pub harness_command: Option<String>,
    pub harness_profile: Option<ProfileFolder>,
    /// `Git` unless set.
    pub worktree: WorktreeKind,
    /// [`DEFAULT_WORKTREE_DIR`] unless set.
    pub worktree_dir: PathBuf,
    pub worktree_command: Option<String>,
    pub setup: Option<String>,
}

/// Everything a build judges, read from config.toml for the directory
/// lineup runs in. Every path in here is canonical where it exists, and
/// as written (the home directory expanded) where it does not.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildSettings {
    /// Where the build starts its agent, for the directory lineup
    /// runs in.
    pub terminal: Terminal,
    /// The build command for that directory, for `Terminal::Command`.
    pub build_command: Option<String>,
    /// The agent for that directory, as `terminal = "command"` reads it.
    pub here_harness: Option<String>,
    /// The profile folder for that directory, as `terminal = "command"`
    /// reads it.
    pub here_profile: Option<ProfileFolder>,
    /// The words of a `custom` agent for that directory, as `terminal =
    /// "command"` reads it.
    pub here_command: Option<String>,
    /// The cmux program (`agent.cmux`, `[agent]` only), for `terminal =
    /// "cmux"`: a name found on `PATH`, or a full path with `~/` expanded;
    /// `cmux` unless set.
    pub cmux: String,
    /// The repository lineup runs in.
    pub here: PathBuf,
    /// Each team's repositories, by the team's key, in the order written.
    pub teams: BTreeMap<String, Vec<PathBuf>>,
    /// What `[agent]` sets.
    pub general: RepoSettings,
    /// What the `[workspaces."<path>"]` entry that applies to the folder
    /// lineup runs in sets (the nearest one within its repository, as
    /// the Settings screen's "This directory" shows); empty with none.
    pub here_entry: RepoSettings,
    /// What each `[workspaces."<path>"]` entry sets, by its folder.
    pub repositories: Vec<(PathBuf, RepoSettings)>,
}

/// What the Build dialog chose, each `None` left as the settings have it:
/// the agent (a `harness` value), where it starts, the repository, and the
/// first message.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BuildChoice {
    pub harness: Option<String>,
    pub terminal: Option<Terminal>,
    pub repository: Option<PathBuf>,
    pub prompt: Option<String>,
}

/// Where a build's repository came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoFrom {
    /// The team's own list of repositories.
    Team,
    /// The repository lineup runs in, the team having no entry.
    Here,
}

impl BuildSettings {
    /// The repository the team `team_key`'s issues are worked in: the one
    /// lineup runs in when it is one of the team's, else the team's
    /// first; the one lineup runs in for a team with no entry.
    pub fn repository_for(&self, team_key: &str) -> (PathBuf, RepoFrom) {
        match self.teams.get(team_key).filter(|list| !list.is_empty()) {
            None => (self.here.clone(), RepoFrom::Here),
            Some(list) if list.contains(&self.here) => (self.here.clone(), RepoFrom::Team),
            Some(list) => (list[0].clone(), RepoFrom::Team),
        }
    }

    /// Every `custom` agent's words that config.toml sets, under `[agent]`
    /// and for each directory, in that order, each once: the programs a
    /// listing of agents at work looks for besides the built-in ones.
    pub fn custom_commands(&self) -> Vec<&str> {
        let mut commands: Vec<&str> = Vec::new();
        let all = [&self.general, &self.here_entry]
            .into_iter()
            .chain(self.repositories.iter().map(|(_, settings)| settings))
            .filter_map(|settings| settings.harness_command.as_deref());
        for command in all {
            if !commands.contains(&command) {
                commands.push(command);
            }
        }
        commands
    }

    /// The settings of `repository`: each key from the repository's own
    /// entry, else from `[agent]`, else its default. The repository's own
    /// entry is, for the repository lineup runs in, the one that applies
    /// to the folder it runs in (so a subfolder's or a worktree's own entry
    /// counts, as in Settings); for any other, the entry of its root.
    /// These settings with `choice` made for an issue of the team
    /// `team_key`. Where it starts is `choice.terminal`. The repository is
    /// `choice.repository`, as if it were the team's only one. An agent
    /// other than the one the repository's settings give starts without
    /// their profile folder, which belongs to that other agent; the custom
    /// command stays, for a `custom` agent. The same agent keeps its folder.
    /// The prompt is not a setting: [`BuildChoice::prompt`] is the build's.
    pub fn with_choice(&self, team_key: &str, choice: &BuildChoice) -> BuildSettings {
        let mut settings = self.clone();
        if let Some(terminal) = choice.terminal {
            settings.terminal = terminal;
        }
        if let Some(repository) = &choice.repository {
            settings
                .teams
                .insert(team_key.to_string(), vec![repository.clone()]);
        }
        let Some(harness) = choice.harness.as_deref() else {
            return settings;
        };
        let (repository, _) = settings.repository_for(team_key);
        if settings.resolve(&repository).harness.as_deref() != Some(harness) {
            let own = if repository == settings.here {
                &mut settings.here_entry
            } else if let Some((_, own)) = settings
                .repositories
                .iter_mut()
                .find(|(path, _)| *path == repository)
            {
                own
            } else {
                settings
                    .repositories
                    .push((repository.clone(), RepoSettings::default()));
                &mut settings.repositories.last_mut().expect("just pushed").1
            };
            own.harness = Some(harness.to_string());
            // Set here, so `[agent]`'s folder is not taken up either.
            own.harness_profile = None;
            settings.general.harness_profile = None;
        }
        if settings.here_harness.as_deref() != Some(harness) {
            settings.here_harness = Some(harness.to_string());
            settings.here_profile = None;
        }
        settings
    }

    pub fn resolve(&self, repository: &Path) -> Resolved {
        let empty = RepoSettings::default();
        let own = if repository == self.here {
            &self.here_entry
        } else {
            self.repositories
                .iter()
                .find(|(path, _)| path == repository)
                .map_or(&empty, |(_, settings)| settings)
        };
        let general = &self.general;
        Resolved {
            harness: own.harness.clone().or_else(|| general.harness.clone()),
            harness_command: own
                .harness_command
                .clone()
                .or_else(|| general.harness_command.clone()),
            harness_profile: own
                .harness_profile
                .clone()
                .or_else(|| general.harness_profile.clone()),
            worktree: own
                .worktree
                .or(general.worktree)
                .unwrap_or(WorktreeKind::Git),
            worktree_dir: own
                .worktree_dir
                .clone()
                .or_else(|| general.worktree_dir.clone())
                .unwrap_or_else(|| PathBuf::from(DEFAULT_WORKTREE_DIR)),
            worktree_command: own
                .worktree_command
                .clone()
                .or_else(|| general.worktree_command.clone()),
            setup: own.setup.clone().or_else(|| general.setup.clone()),
        }
    }
}

/// What to look at before an embedded or cmux build: the repository,
/// whether the issue's branch is already there, and whether the agent's
/// program (and, in cmux, the cmux program) can be found.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspect {
    pub issue_id: IssueId,
    pub repository: PathBuf,
    /// Linear's branch name for the issue; when empty, no branch is looked up.
    pub branch: String,
    /// The agent's program: its first word.
    pub program: String,
    /// The cmux program to look for, for a cmux build; `None` otherwise.
    pub cmux: Option<String>,
}

/// What was found when a repository was looked at, for the issue, the
/// repository, the branch and the program the [`Inspect`] named, which it
/// repeats so an answer to another question is told apart.
#[derive(Debug, Clone, PartialEq)]
pub struct Checkout {
    pub issue_id: IssueId,
    pub repository: PathBuf,
    /// The branch looked up, as the [`Inspect`] named it.
    pub branch: String,
    /// The program looked for, as the [`Inspect`] named it.
    pub program: String,
    /// Whether the folder is a git repository of its own.
    pub git: GitCheck,
    /// The repository's worktrees, its own left out, each resolved.
    pub worktrees: Vec<PathBuf>,
    pub remotes: Vec<Remote>,
    pub branch_exists: bool,
    pub program_found: bool,
    /// The cmux program looked for, as the [`Inspect`] named it.
    pub cmux: Option<String>,
    /// Whether it was found; `false` when none was asked for.
    pub cmux_found: bool,
}

/// Whether a folder looked at is a git repository of its own.
#[derive(Debug, Clone, PartialEq)]
pub enum GitCheck {
    /// The top of a git repository's work tree.
    Repository,
    /// Not in any git repository, or missing.
    NotARepository,
    /// A folder inside the git repository whose top is this one, not a
    /// repository of its own.
    Inside(PathBuf),
    /// A bare repository: it has no work tree to make a worktree from.
    Bare,
    /// A repository git will not work in, as someone else owns it
    /// (git's "dubious ownership").
    Untrusted,
}

/// A git remote, and its default branch as known locally.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    pub name: String,
    /// The default branch (`main`), from `refs/remotes/<name>/HEAD`; `None`
    /// when that is not set.
    pub head: Option<String>,
}

/// How an embedded build starts, beside the agent it starts
/// (`Launch::agent`): the repository, the checkout made in it, and the
/// command run there before the agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Embedded {
    pub repository: PathBuf,
    pub worktree: WorktreePlan,
    /// The user's `setup`, shell text run in the worktree before the agent.
    pub setup: Option<String>,
    /// The organisation the hosted agent is listed under.
    pub organization: Option<String>,
}

/// The checkout an embedded build makes before its agent starts.
#[derive(Debug, Clone, PartialEq)]
pub enum WorktreePlan {
    /// `git worktree add --no-track -b <branch> <path> <remote>/<head>`,
    /// after `git fetch <remote>`.
    Git {
        path: PathBuf,
        branch: String,
        remote: String,
        head: String,
    },
    /// `sh -c <command>` in the repository; it must add exactly one
    /// worktree.
    Command(String),
    /// No worktree: the agent works in the repository itself.
    None,
}

/// Whether git can make a branch called `name`: the rules of `git
/// check-ref-format --branch` that a branch name from Linear could break.
/// Not empty, not `@`; no `..`, `//` or `@{`; no ASCII control character,
/// space, or any of `~ ^ : ? * [ \`; not starting with `-`; not ending with
/// `/` or `.`; and no part between slashes starting with `.` or ending with
/// `.lock`. So the worktree's folder, the part after the last `/`, is never
/// empty, `.` or `..`.
pub fn is_branch_name(name: &str) -> bool {
    let bad_char = |c: char| {
        c.is_ascii_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    !name.is_empty()
        && name != "@"
        && !name.starts_with('-')
        && !name.ends_with('/')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && !name.chars().any(bad_char)
        && name
            .split('/')
            .all(|part| !part.starts_with('.') && !part.ends_with(".lock"))
}

/// Linear's branch name after its last `/`, cut to [`SLUG_LENGTH`]
/// characters (never inside a character).
pub fn slug(branch: &str) -> String {
    let name = branch.rsplit('/').next().unwrap_or_default();
    name.chars().take(SLUG_LENGTH).collect()
}

/// Where the worktree named `slug` is made: `worktree_dir` with `{repo}`
/// replaced by the repository's folder name, taken from `repository` when
/// it is relative, then `slug`.
///
/// Each `..` that leads a relative `worktree_dir` steps out of
/// `repository` in the path itself, so `../{repo}-worktrees` beside
/// `/r/acme-app` is `/r/acme-app-worktrees/<slug>`. That is only right
/// because `repository` is canonical (the settings resolve it), so none of
/// its folders is a link; a `..` later in `worktree_dir`, after a folder of
/// the user's that may be a link, is kept as written.
pub fn worktree_path(repository: &Path, worktree_dir: &Path, slug: &str) -> PathBuf {
    use std::path::Component;
    let name = repository
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = PathBuf::from(worktree_dir.to_string_lossy().replace("{repo}", &name));
    if dir.is_absolute() {
        return dir.join(slug);
    }
    let mut base = repository.to_path_buf();
    let mut rest = dir.components().peekable();
    while rest.peek() == Some(&Component::ParentDir) && base.parent().is_some() {
        base.pop();
        rest.next();
    }
    base.join(rest.collect::<PathBuf>()).join(slug)
}

/// Whether `path` is a worktree of the issue `identifier`: whether it
/// matches `[-/]<identifier>(-|$)`, in any case. A separator at the end
/// of `path` is not counted.
pub fn is_issue_worktree(path: &Path, identifier: &str) -> bool {
    let text = path.to_string_lossy().to_lowercase();
    let text = text.trim_end_matches(['/', '\\']);
    let identifier = identifier.to_lowercase();
    if identifier.is_empty() {
        return false;
    }
    text.match_indices(&identifier).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + identifier.len()..].chars().next();
        matches!(before, Some('-' | '/' | '\\')) && matches!(after, None | Some('-'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings with `here` as the repository lineup runs in, the team
    /// `ENG` working in `eng`, and nothing else set.
    fn settings(here: &str, eng: &[&str]) -> BuildSettings {
        BuildSettings {
            terminal: Terminal::Embedded,
            build_command: None,
            here_harness: None,
            here_profile: None,
            here_command: None,
            cmux: "cmux".into(),
            here: PathBuf::from(here),
            teams: [("ENG".to_string(), eng.iter().map(PathBuf::from).collect())]
                .into_iter()
                .collect(),
            general: RepoSettings::default(),
            here_entry: RepoSettings::default(),
            repositories: Vec::new(),
        }
    }

    /// The repository lineup runs in takes the entry that applies to the
    /// folder it runs in; another repository takes the entry of its root.
    #[test]
    fn here_takes_the_entry_of_the_folder_lineup_runs_in() {
        let mut settings = settings("/r/here", &[]);
        settings.here_entry = RepoSettings {
            harness: Some("codex".into()),
            ..RepoSettings::default()
        };
        settings.repositories = vec![
            (
                PathBuf::from("/r/here"),
                RepoSettings {
                    harness: Some("pi".into()),
                    ..RepoSettings::default()
                },
            ),
            (
                PathBuf::from("/r/a"),
                RepoSettings {
                    harness: Some("goose".into()),
                    ..RepoSettings::default()
                },
            ),
        ];
        assert_eq!(
            settings.resolve(Path::new("/r/here")).harness.as_deref(),
            Some("codex")
        );
        assert_eq!(
            settings.resolve(Path::new("/r/a")).harness.as_deref(),
            Some("goose")
        );
    }

    #[test]
    fn a_team_with_no_entry_uses_here() {
        let settings = settings("/r/here", &["/r/a"]);
        assert_eq!(
            settings.repository_for("WEB"),
            (PathBuf::from("/r/here"), RepoFrom::Here)
        );
    }

    #[test]
    fn here_is_used_when_it_is_one_of_the_teams() {
        let settings = settings("/r/here", &["/r/a", "/r/here"]);
        assert_eq!(
            settings.repository_for("ENG"),
            (PathBuf::from("/r/here"), RepoFrom::Team)
        );
    }

    #[test]
    fn otherwise_the_teams_first_repository_is_used() {
        let settings = settings("/r/here", &["/r/a", "/r/b"]);
        assert_eq!(
            settings.repository_for("ENG"),
            (PathBuf::from("/r/a"), RepoFrom::Team)
        );
    }

    #[test]
    fn a_repository_s_own_entry_wins_key_by_key() {
        let mut settings = settings("/r/here", &[]);
        settings.general = RepoSettings {
            worktree_dir: Some(PathBuf::from("/w")),
            setup: Some("make".into()),
            ..RepoSettings::default()
        };
        settings.repositories = vec![(
            PathBuf::from("/r/a"),
            RepoSettings {
                setup: Some("pnpm install".into()),
                ..RepoSettings::default()
            },
        )];
        let resolved = settings.resolve(Path::new("/r/a"));
        assert_eq!(resolved.setup.as_deref(), Some("pnpm install"));
        assert_eq!(resolved.worktree_dir, PathBuf::from("/w"));
        assert_eq!(resolved.worktree, WorktreeKind::Git);
        let elsewhere = settings.resolve(Path::new("/r/b"));
        assert_eq!(elsewhere.setup.as_deref(), Some("make"));
    }

    /// A repository's own custom command wins over `[agent]`'s; one with
    /// none takes `[agent]`'s.
    #[test]
    fn a_repositorys_own_custom_command_resolves() {
        let mut settings = settings("/r/here", &[]);
        settings.general.harness_command = Some("pi-uprys".into());
        settings.repositories = vec![(
            PathBuf::from("/r/client"),
            RepoSettings {
                harness_command: Some("pi-client".into()),
                ..RepoSettings::default()
            },
        )];
        let own = settings.resolve(Path::new("/r/client"));
        assert_eq!(own.harness_command.as_deref(), Some("pi-client"));
        let other = settings.resolve(Path::new("/r/here"));
        assert_eq!(other.harness_command.as_deref(), Some("pi-uprys"));
    }

    /// Every custom command set is listed once, `[agent]`'s first.
    #[test]
    fn every_custom_command_is_listed_once() {
        let mut settings = settings("/r/here", &[]);
        settings.general.harness_command = Some("pi-uprys".into());
        settings.here_entry.harness_command = Some("pi-uprys".into());
        settings.repositories = vec![(
            PathBuf::from("/r/client"),
            RepoSettings {
                harness_command: Some("pi-client".into()),
                ..RepoSettings::default()
            },
        )];
        assert_eq!(settings.custom_commands(), ["pi-uprys", "pi-client"]);
    }

    #[test]
    fn with_nothing_set_the_defaults_resolve() {
        let resolved = settings("/r/here", &[]).resolve(Path::new("/r/here"));
        assert_eq!(
            resolved,
            Resolved {
                harness: None,
                harness_command: None,
                harness_profile: None,
                worktree: WorktreeKind::Git,
                worktree_dir: PathBuf::from("../{repo}-worktrees"),
                worktree_command: None,
                setup: None,
            }
        );
    }

    /// A branch name git can make passes; one breaking any of the rules
    /// that matter does not.
    #[test]
    fn a_branch_name_follows_gits_rules() {
        for good in ["me/eng-42-fix", "eng-42", "a/b/c", "fix-é", "v1.2"] {
            assert!(is_branch_name(good), "{good}");
        }
        for bad in [
            "",
            "@",
            "-x",
            "me/",
            "me/.",
            "me/..",
            "a..b",
            "a//b",
            "a@{b",
            "a b",
            "a~b",
            "a^b",
            "a:b",
            "a?b",
            "a*b",
            "a[b",
            "a\\b",
            "a\tb",
            "a\u{7f}b",
            "x.lock",
            "me/x.lock/y",
            "me/.hidden",
            "end.",
        ] {
            assert!(!is_branch_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_slug_is_the_branch_after_its_last_slash() {
        assert_eq!(slug("me/eng-42-fix"), "eng-42-fix");
        assert_eq!(slug("a/b/eng-42-fix"), "eng-42-fix");
        assert_eq!(slug("eng-42-fix"), "eng-42-fix");
    }

    #[test]
    fn a_slug_is_cut_on_a_character_boundary() {
        let long: String = std::iter::repeat_n('é', 60).collect();
        let cut = slug(&format!("me/{long}"));
        assert_eq!(cut.chars().count(), 48);
        assert!(cut.chars().all(|c| c == 'é'));
        let ascii = "x".repeat(48);
        assert_eq!(slug(&format!("me/{ascii}")), ascii);
        assert_eq!(slug(&"y".repeat(60)), "y".repeat(48));
        assert!(!slug("me/a/b").contains('/'));
        assert_eq!(slug(""), "");
        assert_eq!(slug("me/"), "");
    }

    #[test]
    fn the_worktree_folder_is_beside_the_repository_by_default() {
        let path = worktree_path(
            Path::new("/r/acme-app"),
            Path::new("../{repo}-worktrees"),
            "eng-42-fix",
        );
        assert_eq!(
            path,
            Path::new("/r")
                .join("acme-app-worktrees")
                .join("eng-42-fix")
        );
    }

    /// Only the `..` that lead the folder step out of the repository; one
    /// after a folder of the user's is kept, as that folder may be a link.
    #[test]
    fn only_a_leading_dot_dot_steps_out_of_the_repository() {
        let path = worktree_path(Path::new("/r/acme-app"), Path::new("../../w/x/../y"), "s");
        assert_eq!(path, Path::new("/w/x/../y/s"));
        let inside = worktree_path(Path::new("/r/acme-app"), Path::new(".worktrees"), "s");
        assert_eq!(inside, Path::new("/r/acme-app/.worktrees/s"));
        // Past the root nothing is taken away: `/..` is `/` to the system.
        let past_the_root = worktree_path(Path::new("/r"), Path::new("../../w"), "s");
        assert_eq!(past_the_root, Path::new("/").join("../w").join("s"));
    }

    #[test]
    fn an_absolute_worktree_folder_is_kept() {
        let root = std::env::temp_dir().join("lanes");
        let path = worktree_path(Path::new("/r/acme-app"), &root.join("{repo}"), "eng-42");
        assert_eq!(path, root.join("acme-app").join("eng-42"));
    }

    #[test]
    fn a_worktree_is_the_issues_by_its_identifier() {
        for yes in ["/w/eng-42", "/w/x-ENG-42-fix", "/w/eng-42/"] {
            assert!(is_issue_worktree(Path::new(yes), "ENG-42"), "{yes}");
        }
        for no in ["/w/eng-420", "/w/beng-42", "/w/eng-4", "eng-42"] {
            assert!(!is_issue_worktree(Path::new(no), "ENG-42"), "{no}");
        }
    }

    #[test]
    fn the_ids_read_back() {
        assert_eq!(
            TERMINALS
                .iter()
                .map(|id| Terminal::from_id(id))
                .collect::<Vec<_>>(),
            [
                Some(Terminal::Embedded),
                Some(Terminal::Command),
                Some(Terminal::Cmux)
            ]
        );
        assert_eq!(
            WORKTREES
                .iter()
                .map(|id| WorktreeKind::from_id(id))
                .collect::<Vec<_>>(),
            [
                Some(WorktreeKind::Git),
                Some(WorktreeKind::Command),
                Some(WorktreeKind::None)
            ]
        );
        assert_eq!(Terminal::from_id("tmux"), None);
        assert_eq!(WorktreeKind::from_id("cmux"), None);
    }
}
