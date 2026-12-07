//! Looking at a repository before an embedded or cmux hand-off: whether it
//! is git, its worktrees and remotes, whether the issue's branch is there,
//! and whether the agent's program (and, for cmux, the cmux program) can be
//! found. Nothing is changed, and nothing is fetched.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail};

use crate::core::entity::{Checkout, GitCheck, Inspect, Remote};

/// Look at what `inspect` names, the program looked up on the `PATH` of
/// linear-tui's own environment. Runs off the async threads.
pub async fn inspect(inspect: &Inspect) -> Result<Checkout> {
    let inspect = inspect.clone();
    let path = std::env::var_os("PATH").unwrap_or_default();
    tokio::task::spawn_blocking(move || inspect_with(&inspect, &path, &[]))
        .await
        .context("Looking at the repository stopped")?
}

/// Look at what `inspect` names, the program looked up on `path`.
///
/// A folder that is not in a git repository (or does not exist) is
/// `NotARepository`, and one inside a repository whose top is another folder
/// is `Inside` that one; either way nothing else is asked of git. `git` that cannot be
/// run at all is an error. `git_env` is set for every git call: nothing in
/// production, the person's own git configuration shut out in tests.
pub fn inspect_with(inspect: &Inspect, path: &OsStr, git_env: &[(&str, &str)]) -> Result<Checkout> {
    let git = |repository: &Path, args: &[&str]| git(repository, args, git_env);
    let program_found = on_path(&inspect.program, path);
    let cmux_found = inspect
        .cmux
        .as_deref()
        .is_some_and(|cmux| on_path(cmux, path));
    let repository = &inspect.repository;
    let mut checkout = Checkout {
        issue_id: inspect.issue_id.clone(),
        repository: repository.clone(),
        branch: inspect.branch.clone(),
        program: inspect.program.clone(),
        git: GitCheck::NotARepository,
        worktrees: Vec::new(),
        remotes: Vec::new(),
        branch_exists: false,
        program_found,
        cmux: inspect.cmux.clone(),
        cmux_found,
    };
    let top = git(repository, &["rev-parse", "--show-toplevel"])?;
    if !top.status.success() {
        checkout.git = if says_untrusted(&text(&top.stderr)) {
            GitCheck::Untrusted
        } else {
            let bare = git(repository, &["rev-parse", "--is-bare-repository"])?;
            match bare.status.success() && text(&bare.stdout).trim() == "true" {
                true => GitCheck::Bare,
                false => GitCheck::NotARepository,
            }
        };
        return Ok(checkout);
    }
    let own = resolve(PathBuf::from(text(&top.stdout).trim()));
    if own != resolve(repository.clone()) {
        checkout.git = GitCheck::Inside(own);
        return Ok(checkout);
    }
    checkout.git = GitCheck::Repository;

    let list = succeeded(
        repository,
        &["worktree", "list", "--porcelain"],
        git(repository, &["worktree", "list", "--porcelain"])?,
    )?;
    checkout.worktrees = text(&list)
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(|path| resolve(PathBuf::from(path)))
        .filter(|path| *path != own)
        .collect();

    let remotes = succeeded(repository, &["remote"], git(repository, &["remote"])?)?;
    for name in text(&remotes)
        .lines()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        let reference = format!("refs/remotes/{name}/HEAD");
        let head = git(
            repository,
            &["symbolic-ref", "--short", "--end-of-options", &reference],
        )?;
        let head = head
            .status
            .success()
            .then(|| text(&head.stdout).trim().to_string())
            .and_then(|short| short.strip_prefix(&format!("{name}/")).map(String::from))
            .filter(|branch| !branch.is_empty());
        checkout.remotes.push(Remote {
            name: name.to_string(),
            head,
        });
    }

    if !inspect.branch.is_empty() {
        let reference = format!("refs/heads/{}", inspect.branch);
        let found = git(
            repository,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                "--end-of-options",
                &reference,
            ],
        )?;
        checkout.branch_exists = found.status.success();
    }
    Ok(checkout)
}

/// Whether git refused a repository as owned by someone else.
fn says_untrusted(stderr: &str) -> bool {
    stderr.contains("dubious ownership")
}

/// Whether `program` is an executable file: as given when it holds a path
/// separator, else in one of `path`'s folders.
pub fn on_path(program: &str, path: &OsStr) -> bool {
    if program.is_empty() {
        return false;
    }
    let given = Path::new(program);
    if given.components().count() > 1 || program.contains('/') {
        return is_executable(given);
    }
    std::env::split_paths(path).any(|dir| is_executable(&dir.join(program)))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// `git -C <repository> <args>`, `env` set, its output captured. Failing to
/// run git at all is an error; git answering with a failure is not.
fn git(repository: &Path, args: &[&str], env: &[(&str, &str)]) -> Result<Output> {
    Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .context("Failed to run git")
}

/// The output of a git call that must succeed in a git repository, or an
/// error naming the call and what git said.
fn succeeded(repository: &Path, args: &[&str], output: Output) -> Result<Vec<u8>> {
    if !output.status.success() {
        bail!(
            "git {} failed in {}: {}",
            args.join(" "),
            repository.display(),
            text(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `path` resolved to the real folder when it exists, else as given.
fn resolve(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::core::entity::IssueId;
    use std::fs;

    /// Every git call of a test, the lab's and `inspect_with`'s alike, shuts
    /// out the person's own git configuration.
    const GIT_ENV: &[(&str, &str)] = &[
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "Test"),
        ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
        ("GIT_COMMITTER_NAME", "Test"),
        ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
    ];

    /// A scratch folder for one test, with a bare remote `remote.git` (its
    /// default branch `main`, one commit) and a clone of it, `repo`.
    struct Lab {
        dir: PathBuf,
    }

    impl Lab {
        fn new(name: &str) -> Lab {
            let dir = std::env::temp_dir()
                .join(format!("linear-tui-inspect-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let lab = Lab {
                dir: fs::canonicalize(&dir).unwrap(),
            };
            lab.git(&["init", "--bare", "-b", "main", "remote.git"]);
            lab.git(&["init", "-b", "main", "seed"]);
            lab.git(&["-C", "seed", "commit", "--allow-empty", "-m", "first"]);
            lab.git(&["-C", "seed", "push", "../remote.git", "main"]);
            lab.git(&["clone", "remote.git", "repo"]);
            lab
        }

        fn repo(&self) -> PathBuf {
            self.dir.join("repo")
        }

        /// Run git in the lab with no global or system config.
        fn git(&self, args: &[&str]) {
            let output = Command::new("git")
                .args(args)
                .current_dir(&self.dir)
                .envs(GIT_ENV.iter().copied())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        fn look(&self, repository: &Path, branch: &str) -> Checkout {
            self.look_for_cmux(repository, branch, None)
        }

        /// [`Lab::look`], asking for the cmux program `cmux` too.
        fn look_for_cmux(&self, repository: &Path, branch: &str, cmux: Option<&str>) -> Checkout {
            let inspect = Inspect {
                issue_id: IssueId::from("i"),
                repository: repository.to_path_buf(),
                branch: branch.to_string(),
                program: "claude".to_string(),
                cmux: cmux.map(String::from),
            };
            inspect_with(&inspect, OsStr::new(&self.dir.join("bin")), GIT_ENV).unwrap()
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_folder_that_is_not_git_says_so() {
        let lab = Lab::new("not-git");
        let plain = lab.dir.join("plain");
        fs::create_dir_all(&plain).unwrap();
        let checkout = lab.look(&plain, "me/eng-42-fix");
        assert_eq!(checkout.git, GitCheck::NotARepository);
        assert!(checkout.remotes.is_empty() && checkout.worktrees.is_empty());
        assert!(!checkout.branch_exists);
        assert_eq!(checkout.repository, plain);
        let missing = lab.look(&lab.dir.join("missing"), "");
        assert_eq!(missing.git, GitCheck::NotARepository);
    }

    /// A bare repository is said to be one.
    #[test]
    fn a_bare_repository_says_so() {
        let lab = Lab::new("bare");
        assert_eq!(
            lab.look(&lab.dir.join("remote.git"), "").git,
            GitCheck::Bare
        );
    }

    /// git's refusal of a repository someone else owns is told apart.
    #[test]
    fn git_refusing_a_repository_of_another_owner_is_told_apart() {
        assert!(says_untrusted(
            "fatal: detected dubious ownership in repository at '/r'\n"
        ));
        assert!(!says_untrusted("fatal: not a git repository"));
    }

    /// A folder inside a repository is not one of its own: the look says
    /// which repository it is in, and asks git nothing more.
    #[test]
    fn a_folder_inside_a_repository_is_not_one_of_its_own() {
        let lab = Lab::new("inside");
        let sub = lab.repo().join("sub");
        fs::create_dir_all(&sub).unwrap();
        let checkout = lab.look(&sub, "");
        assert_eq!(checkout.git, GitCheck::Inside(lab.repo()));
        assert!(checkout.remotes.is_empty());
    }

    #[test]
    fn a_clone_has_its_remote_and_default_branch() {
        let lab = Lab::new("clone");
        let checkout = lab.look(&lab.repo(), "");
        assert_eq!(checkout.git, GitCheck::Repository);
        assert_eq!(
            checkout.remotes,
            [Remote {
                name: "origin".into(),
                head: Some("main".into())
            }]
        );
        assert!(checkout.worktrees.is_empty());
    }

    #[test]
    fn a_remote_added_by_hand_has_no_default_branch() {
        let lab = Lab::new("by-hand");
        lab.git(&["-C", "repo", "remote", "add", "other", "../remote.git"]);
        // Git 2.48 and later set the remote's HEAD on a fetch unless told
        // not to; older ones never do, and ignore the setting.
        lab.git(&[
            "-C",
            "repo",
            "-c",
            "remote.other.followRemoteHEAD=never",
            "fetch",
            "other",
        ]);
        let checkout = lab.look(&lab.repo(), "");
        let other = checkout.remotes.iter().find(|r| r.name == "other").unwrap();
        assert_eq!(other.head, None);
    }

    #[test]
    fn the_repositorys_own_worktree_is_left_out() {
        let lab = Lab::new("worktrees");
        lab.git(&["-C", "repo", "worktree", "add", "../w/eng-42-x"]);
        let checkout = lab.look(&lab.repo(), "");
        assert_eq!(checkout.worktrees, [lab.dir.join("w").join("eng-42-x")]);
    }

    #[test]
    fn an_existing_branch_is_found() {
        let lab = Lab::new("branch");
        lab.git(&["-C", "repo", "branch", "me/eng-42-fix"]);
        assert!(lab.look(&lab.repo(), "me/eng-42-fix").branch_exists);
        assert!(!lab.look(&lab.repo(), "me/eng-43-other").branch_exists);
    }

    #[test]
    fn an_empty_branch_is_not_looked_up() {
        let lab = Lab::new("no-branch");
        assert!(!lab.look(&lab.repo(), "").branch_exists);
    }

    #[test]
    fn a_program_is_found_on_the_path_given() {
        use std::os::unix::fs::PermissionsExt;
        let lab = Lab::new("program");
        let bin = lab.dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let stub = bin.join("stub");
        fs::write(&stub, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        let plain = bin.join("plain");
        fs::write(&plain, "not a program").unwrap();
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o644)).unwrap();
        let path = bin.as_os_str();
        assert!(on_path("stub", path));
        assert!(!on_path("other", path));
        assert!(!on_path("plain", path));
        assert!(on_path(stub.to_str().unwrap(), OsStr::new("")));
        assert!(!on_path("", path));
        let mut found = lab.look(&lab.repo(), "");
        assert!(!found.program_found, "claude is not in the scratch bin");
        fs::copy(&stub, bin.join("claude")).unwrap();
        found = lab.look(&lab.repo(), "");
        assert!(found.program_found);
    }

    /// The cmux program is looked for when asked, on the same `PATH` as the
    /// agent's; not asked, it counts as not found.
    #[test]
    fn the_cmux_program_is_looked_for_when_asked() {
        use std::os::unix::fs::PermissionsExt;
        let lab = Lab::new("cmux");
        let bin = lab.dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let stub = bin.join("cmux");
        fs::write(&stub, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        let found = lab.look_for_cmux(&lab.repo(), "", Some("cmux"));
        assert!(found.cmux_found);
        assert_eq!(found.cmux.as_deref(), Some("cmux"));
        assert!(
            lab.look_for_cmux(&lab.repo(), "", Some(stub.to_str().unwrap()))
                .cmux_found
        );
        assert!(
            !lab.look_for_cmux(&lab.repo(), "", Some("othercmux"))
                .cmux_found
        );
        let none = lab.look(&lab.repo(), "");
        assert!(!none.cmux_found);
        assert_eq!(none.cmux, None);
    }
}
