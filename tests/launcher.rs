//! The launcher, `linear-tui agent launch <launch file> -- <agent words>`,
//! end to end: the real binary makes a worktree in a scratch clone, runs
//! `setup`, and becomes a stub agent.
//!
//! Nothing real runs: `claude` and `mytool` are stubs in a scratch `bin/`,
//! first on a `PATH` that otherwise holds only the system directories and
//! git's, checked to hold no real agent. Every git repository is a scratch
//! clone of a local bare remote, read with no global or system config. The
//! launch file is written by hand, as JSON.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::RwLock;

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_linear-tui");
const AGENTS: [&str; 2] = ["claude", "mytool"];
/// Programs a launch could run that must never be the real ones.
const NEVER_REAL: [&str; 3] = ["claude", "mytool", "nosuch"];
/// A prompt of two lines with every character a shell would read.
const PROMPT: &str = "first 'line'\nsecond \"line\" $HOME * `x`";
const BRANCH: &str = "me/eng-42-fix";

/// Taken to write a stub, and shared to start a process. A process started
/// while a stub is open for writing holds it open too, and on Linux running
/// the stub then fails with "Text file busy".
static STUBS: RwLock<()> = RwLock::new(());

/// What one launch did.
struct Ran {
    output: Output,
    /// The launcher's process id.
    pid: u32,
}

impl Ran {
    fn stderr(&self) -> String {
        String::from_utf8(self.output.stderr.clone()).unwrap()
    }

    fn stdout(&self) -> String {
        String::from_utf8(self.output.stdout.clone()).unwrap()
    }

    fn assert_ok(&self) {
        assert!(
            self.output.status.success(),
            "status {:?}\nstdout: {}\nstderr: {}",
            self.output.status,
            self.stdout(),
            self.stderr()
        );
    }

    fn assert_failed(&self) {
        assert_eq!(
            self.output.status.code(),
            Some(1),
            "stdout: {}\nstderr: {}",
            self.stdout(),
            self.stderr()
        );
    }
}

/// A scratch directory: stubs in `bin/`, what they saw in `out/`, a home
/// and state directory, a bare remote `remote.git` (default branch `main`,
/// one commit) and a clone of it, `repo`.
struct Lab {
    dir: PathBuf,
    path: String,
}

impl Lab {
    fn new(name: &str) -> Self {
        Self::with_repo(name, "repo")
    }

    /// A lab whose clone is named `repo`.
    fn with_repo(name: &str, repo: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("launcher-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["bin", "out", "home", "state", "tmp"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let dir = fs::canonicalize(&dir).unwrap();
        let path = Self::safe_path(&dir);
        let lab = Self { dir, path };
        lab.write_stubs();
        lab.assert_stubs_win();
        lab.git(&["init", "-q", "--bare", "-b", "main", "remote.git"]);
        lab.git(&["init", "-q", "-b", "main", "seed"]);
        lab.git(&["-C", "seed", "commit", "-q", "--allow-empty", "-m", "first"]);
        lab.git(&["-C", "seed", "push", "-q", "../remote.git", "main"]);
        lab.git(&["clone", "-q", "remote.git", repo]);
        lab
    }

    /// The scratch `bin/`, then `/usr/bin`, `/bin` and wherever `git` lives.
    fn safe_path(dir: &Path) -> String {
        let mut dirs: Vec<PathBuf> = vec![dir.join("bin"), "/usr/bin".into(), "/bin".into()];
        let host_path = std::env::var_os("PATH").expect("PATH is set");
        let git_dir = std::env::split_paths(&host_path)
            .find(|d| d.join("git").is_file())
            .expect("git is on PATH");
        if !dirs.contains(&git_dir) {
            dirs.push(git_dir);
        }
        for d in &dirs[1..] {
            for never in NEVER_REAL {
                assert!(
                    !d.join(never).exists(),
                    "{} holds a real {never}; this test would be unsafe",
                    d.display()
                );
            }
        }
        std::env::join_paths(dirs)
            .unwrap()
            .into_string()
            .expect("PATH is UTF-8")
    }

    /// Each agent stub writes its process id, its working directory, its
    /// name and arguments (each followed by a NUL) and its environment to
    /// `out/`, and adds `agent` to `out/order`.
    fn write_stubs(&self) {
        let _writing = STUBS.write().unwrap();
        let out = self.dir.join("out");
        let o = out.display();
        for agent in AGENTS {
            let file = self.dir.join("bin").join(agent);
            fs::write(
                &file,
                format!(
                    "#!/bin/sh\n\
                     echo $$ > '{o}/pid'\n\
                     pwd -P > '{o}/cwd'\n\
                     {{ printf '%s\\000' {agent}; for a in \"$@\"; do printf '%s\\000' \"$a\"; done; }} > '{o}/argv'\n\
                     env > '{o}/env'\n\
                     echo agent >> '{o}/order'\n"
                ),
            )
            .unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // The user's shell, as `--keep-open` starts it: says where it started.
        let shell = self.shell();
        fs::write(
            &shell,
            format!("#!/bin/sh\npwd -P > '{o}/shell-pwd'\nenv > '{o}/shell-env'\n"),
        )
        .unwrap();
        fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The stub `$SHELL`.
    fn shell(&self) -> PathBuf {
        self.dir.join("bin").join("shell")
    }

    /// Each agent resolves to its stub, and `nosuch` to nothing, on the
    /// lab's `PATH`, by the rule a program is started by (`posix_spawnp`):
    /// the first folder holding an executable regular file of that name.
    /// Resolved here rather than by a shell, so no second process can fail
    /// unseen; a failure says what each folder of `PATH` holds.
    fn assert_stubs_win(&self) {
        for name in AGENTS {
            let stub = self.dir.join("bin").join(name);
            let resolved = resolve_on_path(name, &self.path);
            assert!(
                resolved.as_deref() == Some(stub.as_path()),
                "{name} must resolve to the stub {}, but resolves to {:?}; on PATH: {}",
                stub.display(),
                resolved,
                path_report(name, &self.path)
            );
        }
        assert_eq!(
            resolve_on_path("nosuch", &self.path),
            None,
            "nosuch must not be found; on PATH: {}",
            path_report("nosuch", &self.path)
        );
    }

    /// A command with the scratch environment and nothing inherited.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", self.dir.join("home"))
            .env("XDG_CONFIG_HOME", self.dir.join("home").join(".config"))
            .env("LINEAR_TUI_STATE_DIR", self.dir.join("state"))
            .env("TMPDIR", self.dir.join("tmp"))
            .env("OUT", self.dir.join("out"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .current_dir(&self.dir);
        command
    }

    /// Start `command` once no stub is being written.
    fn spawn(command: &mut Command) -> Child {
        let _starting = STUBS.read().unwrap();
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Run git in the lab; it must succeed.
    fn git(&self, args: &[&str]) {
        let output = self.git_output(args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn git_output(&self, args: &[&str]) -> Output {
        Self::spawn(self.command("git").args(args))
            .wait_with_output()
            .unwrap()
    }

    fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }

    /// The git plan, the worktree beside the repository as the default
    /// `../{repo}-worktrees` puts it, `..` and all.
    fn git_plan(&self, repo: &Path) -> (PathBuf, Value) {
        let name = repo.file_name().unwrap().to_str().unwrap();
        let path = repo.join(format!("../{name}-worktrees")).join("eng-42-fix");
        let plan = json!({
            "kind": "git", "path": path, "branch": BRANCH,
            "remote": "origin", "head": "main",
        });
        (path, plan)
    }

    /// Write a launch file by hand, for `repository`.
    fn launch_file(
        &self,
        repository: &Path,
        worktree: Value,
        setup: Option<&str>,
        profile: Option<(&str, PathBuf)>,
    ) -> PathBuf {
        let dir = self.dir.join("state").join("handoff");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ENG-42-1.json");
        let json = json!({
            "version": 1,
            "identifier": "ENG-42",
            "title": "Fix the \"login\" page",
            "branch": BRANCH,
            "repository": repository,
            "worktree": worktree,
            "setup": setup,
            "profile": profile,
            "prompt": PROMPT,
        });
        fs::write(&file, json.to_string()).unwrap();
        // Readable by its owner alone, as linear-tui writes it.
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        file
    }

    /// `linear-tui agent launch <file> -- <words>`, with nothing inherited.
    fn launch(&self, file: &Path, words: &[&str]) -> Ran {
        let mut command = self.command(BIN);
        command
            .args(["agent", "launch"])
            .arg(file)
            .arg("--")
            .args(words);
        let child = Self::spawn(&mut command);
        let pid = child.id();
        Ran {
            output: child.wait_with_output().unwrap(),
            pid,
        }
    }

    /// `linear-tui agent launch --keep-open <file> -- <words>`, with
    /// `$SHELL` the stub when `shell` (else unset), `input` on stdin, in
    /// `cwd`.
    fn launch_keep_open(
        &self,
        file: &Path,
        words: &[&str],
        shell: bool,
        input: &str,
        cwd: &Path,
    ) -> Ran {
        let mut command = self.command(BIN);
        command
            .args(["agent", "launch", "--keep-open"])
            .arg(file)
            .arg("--")
            .args(words)
            .current_dir(cwd);
        if shell {
            command.env("SHELL", self.shell());
        }
        let mut child = {
            let _starting = STUBS.read().unwrap();
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        };
        let pid = child.id();
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().unwrap();
            // A launcher that never reads its input may have ended already.
            let _ = stdin.write_all(input.as_bytes());
        }
        Ran {
            output: child.wait_with_output().unwrap(),
            pid,
        }
    }

    /// Where the stub shell started, or `None` when it never ran.
    fn shell_pwd(&self) -> Option<PathBuf> {
        fs::read_to_string(self.out("shell-pwd"))
            .ok()
            .map(|p| PathBuf::from(p.trim_end()))
    }

    fn out(&self, file: &str) -> PathBuf {
        self.dir.join("out").join(file)
    }

    fn agent_ran(&self) -> bool {
        self.out("argv").exists()
    }

    /// The agent's name and arguments, as it saw them.
    fn argv(&self) -> Vec<String> {
        let bytes = fs::read(self.out("argv")).expect("the agent ran");
        let mut words: Vec<String> = bytes
            .split(|b| *b == 0)
            .map(|w| String::from_utf8(w.to_vec()).unwrap())
            .collect();
        assert_eq!(words.pop().as_deref(), Some(""), "words end with a NUL");
        words
    }

    fn agent_cwd(&self) -> PathBuf {
        PathBuf::from(
            fs::read_to_string(self.out("cwd"))
                .expect("the agent ran")
                .trim_end(),
        )
    }

    fn agent_env(&self) -> String {
        fs::read_to_string(self.out("env")).expect("the agent ran")
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.out(file)).unwrap()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The first file named `name` in a folder of `path` that is a regular
/// file someone may execute, as `posix_spawnp` finds a program.
fn resolve_on_path(name: &str, path: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|file| {
            fs::metadata(file)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// What each folder of `path` holds for `name`, for a failure to say.
fn path_report(name: &str, path: &str) -> String {
    std::env::split_paths(path)
        .map(|dir| {
            let file = dir.join(name);
            match fs::metadata(&file) {
                Ok(meta) => format!(
                    "{}: {}, mode {:o}, {} bytes",
                    file.display(),
                    if meta.is_file() { "file" } else { "not a file" },
                    meta.permissions().mode() & 0o777,
                    meta.len()
                ),
                Err(error) => format!("{}: {error}", file.display()),
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_agent_starts_in_a_new_worktree_on_the_issues_branch() {
    let lab = Lab::new("git-worktree");
    let (path, plan) = lab.git_plan(&lab.repo());
    let file = lab.launch_file(&lab.repo(), plan, None, None);
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_ok();
    assert_eq!(lab.agent_cwd(), canonical(&path));
    let branches = lab.git_output(&["-C", "repo", "branch", "--list", BRANCH]);
    assert!(
        String::from_utf8_lossy(&branches.stdout).contains(BRANCH),
        "the branch was not made"
    );
    let upstream = lab.git_output(&[
        "-C",
        "repo",
        "rev-parse",
        "--abbrev-ref",
        &format!("{BRANCH}@{{upstream}}"),
    ]);
    assert!(
        !upstream.status.success(),
        "the branch tracks {}",
        String::from_utf8_lossy(&upstream.stdout)
    );
    assert!(
        ran.stdout()
            .contains(&format!("Making the worktree {}", path.display())),
        "{}",
        ran.stdout()
    );
}

#[test]
fn the_prompt_arrives_whole_as_the_last_argument() {
    let lab = Lab::new("prompt");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    lab.launch(&file, &["claude", "--x"]).assert_ok();
    assert_eq!(lab.argv(), ["claude", "--x", PROMPT]);
}

#[test]
fn the_agent_replaces_the_launcher() {
    let lab = Lab::new("replaces");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_ok();
    assert_eq!(lab.read("pid").trim(), ran.pid.to_string());
}

#[test]
fn the_profile_reaches_the_agent() {
    let lab = Lab::new("profile");
    let folder = lab.dir.join("p");
    let file = lab.launch_file(
        &lab.repo(),
        json!({"kind": "none"}),
        Some("printf '%s' \"${CLAUDE_CONFIG_DIR-unset}\" > \"$OUT/setup-profile\""),
        Some(("CLAUDE_CONFIG_DIR", folder.clone())),
    );
    lab.launch(&file, &["claude"]).assert_ok();
    let env = lab.agent_env();
    let line = format!("CLAUDE_CONFIG_DIR={}", folder.display());
    assert!(env.lines().any(|l| l == line), "env was: {env}");
    assert!(
        !env.contains("LINEAR_TUI_SLUG="),
        "the agent was told the setup variables: {env}"
    );
    assert_eq!(lab.read("setup-profile"), "unset", "setup saw the profile");
}

#[test]
fn the_launch_file_is_deleted_once_read() {
    let lab = Lab::new("deleted");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    lab.launch(&file, &["claude"]).assert_ok();
    assert!(!file.exists(), "the launch file was left after a launch");

    fs::rename(lab.dir.join("remote.git"), lab.dir.join("moved.git")).unwrap();
    let (_, plan) = lab.git_plan(&lab.repo());
    let file = lab.launch_file(&lab.repo(), plan, None, None);
    lab.launch(&file, &["claude"]).assert_failed();
    assert!(!file.exists(), "the launch file was left after a failure");
}

#[test]
fn setup_runs_in_the_worktree_before_the_agent() {
    let lab = Lab::new("setup");
    let (path, plan) = lab.git_plan(&lab.repo());
    let setup = "pwd -P > \"$OUT/setup-pwd\"; printf '%s' \"$LINEAR_TUI_SLUG $LINEAR_TUI_ISSUE $LINEAR_TUI_BRANCH $LINEAR_TUI_TITLE\" > \"$OUT/setup-vars\"; echo setup >> \"$OUT/order\"";
    let file = lab.launch_file(&lab.repo(), plan, Some(setup), None);
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_ok();
    assert_eq!(
        PathBuf::from(lab.read("setup-pwd").trim_end()),
        canonical(&path)
    );
    assert_eq!(
        lab.read("setup-vars"),
        format!("eng-42-fix ENG-42 {BRANCH} Fix the \"login\" page")
    );
    assert_eq!(lab.read("order"), "setup\nagent\n");
    let stdout = ran.stdout();
    let setup_at = stdout.find(&format!("Running setup: {setup}"));
    let agent_at = stdout.find("Starting claude");
    assert!(
        setup_at.is_some() && agent_at.is_some() && setup_at < agent_at,
        "{stdout}"
    );
}

#[test]
fn a_failed_setup_names_the_step_and_leaves_the_worktree() {
    let lab = Lab::new("setup-fails");
    let (path, plan) = lab.git_plan(&lab.repo());
    let file = lab.launch_file(&lab.repo(), plan, Some("exit 3"), None);
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("linear-tui: running setup failed:"),
        "{stderr}"
    );
    assert!(stderr.contains("exit status 3"), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "The worktree {} was left in place.",
            path.display()
        )),
        "{stderr}"
    );
    assert!(path.is_dir(), "the worktree was removed");
    assert!(!lab.agent_ran(), "the agent ran after a failed setup");
}

#[test]
fn a_failed_fetch_names_the_worktree_step() {
    let lab = Lab::new("fetch-fails");
    fs::rename(lab.dir.join("remote.git"), lab.dir.join("moved.git")).unwrap();
    let (path, plan) = lab.git_plan(&lab.repo());
    let file = lab.launch_file(&lab.repo(), plan, None, None);
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("linear-tui: making the worktree failed:"),
        "{stderr}"
    );
    assert!(stderr.contains("git fetch origin"), "{stderr}");
    assert!(!stderr.contains("was left in place"), "{stderr}");
    assert!(!path.exists(), "a worktree was made");
    assert!(!lab.agent_ran());
}

#[test]
fn a_worktree_command_that_adds_one_worktree_is_used() {
    let lab = Lab::new("command-one");
    let command = "git worktree add -q -b \"$LINEAR_TUI_BRANCH\" \"../w/$LINEAR_TUI_SLUG\"";
    let file = lab.launch_file(
        &lab.repo(),
        json!({"kind": "command", "command": command}),
        None,
        None,
    );
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_ok();
    assert_eq!(lab.agent_cwd(), canonical(&lab.dir.join("w/eng-42-fix")));
}

#[test]
fn a_worktree_command_that_adds_none_fails() {
    let lab = Lab::new("command-none");
    let file = lab.launch_file(
        &lab.repo(),
        json!({"kind": "command", "command": "true"}),
        None,
        None,
    );
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("making the worktree failed") && stderr.contains("added none"),
        "{stderr}"
    );
    assert!(!lab.agent_ran());
}

#[test]
fn a_worktree_command_that_adds_two_fails() {
    let lab = Lab::new("command-two");
    let command = "git worktree add -q -b a ../w/a && git worktree add -q -b b ../w/b";
    let file = lab.launch_file(
        &lab.repo(),
        json!({"kind": "command", "command": command}),
        None,
        None,
    );
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("making the worktree failed") && stderr.contains("added 2"),
        "{stderr}"
    );
    assert!(!lab.agent_ran());
}

#[test]
fn with_no_worktree_the_agent_works_in_the_repository() {
    let lab = Lab::new("none");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    let ran = lab.launch(&file, &["mytool", "--chat"]);
    ran.assert_ok();
    assert_eq!(lab.agent_cwd(), canonical(&lab.repo()));
    assert_eq!(lab.argv(), ["mytool", "--chat", PROMPT]);
    let worktrees = lab.git_output(&["-C", "repo", "worktree", "list", "--porcelain"]);
    let listed = String::from_utf8_lossy(&worktrees.stdout);
    assert_eq!(listed.matches("worktree ").count(), 1, "{listed}");
}

#[test]
fn a_repository_with_a_space_in_its_path_gets_its_worktree() {
    let lab = Lab::with_repo("space", "acme app");
    let repo = lab.dir.join("acme app");
    let (path, plan) = lab.git_plan(&repo);
    let file = lab.launch_file(&repo, plan, Some("pwd -P > \"$OUT/setup-pwd\""), None);
    lab.launch(&file, &["claude"]).assert_ok();
    assert_eq!(lab.agent_cwd(), canonical(&path));
    assert!(path.starts_with(&lab.dir) && path.to_str().unwrap().contains("acme app-worktrees"));
}

#[test]
fn an_agent_that_is_not_there_fails_at_the_agent_step() {
    let lab = Lab::new("no-agent");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    let ran = lab.launch(&file, &["nosuch"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("linear-tui: starting the agent failed:") && stderr.contains("nosuch"),
        "{stderr}"
    );
    assert!(!stderr.contains("was left in place"), "{stderr}");
}

#[test]
fn a_launch_file_of_another_version_is_refused() {
    let lab = Lab::new("version");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    let mut json: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    json["version"] = 2.into();
    fs::write(&file, json.to_string()).unwrap();
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("linear-tui: reading the launch file failed:")
            && stderr.contains("version 2"),
        "{stderr}"
    );
    assert!(!file.exists(), "the launch file was left");
    assert!(!lab.agent_ran());
}

/// A path that is not a launch file linear-tui wrote (here a note outside
/// the state directory, as `linear-tui agent launch ~/notes.txt -- true`
/// would name) is refused without being read or deleted, and nothing runs.
#[test]
fn a_file_that_is_not_a_launch_file_is_refused_and_left() {
    let lab = Lab::new("not-launch");
    let notes = lab.dir.join("home").join("notes.txt");
    fs::write(&notes, "my notes").unwrap();
    let ran = lab.launch(&notes, &["claude"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("linear-tui: reading the launch file failed:")
            && stderr.contains("is not named as a launch file"),
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&notes).unwrap(), "my notes");
    assert!(!lab.agent_ran());

    // Named as one, but readable by others: refused and left too.
    let file = lab.launch_file(
        &lab.repo(),
        json!({"kind": "none"}),
        Some("touch \"$OUT/setup-ran\""),
        None,
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_failed();
    assert!(ran.stderr().contains("mode 644"), "{}", ran.stderr());
    assert!(file.exists());
    assert!(!lab.out("setup-ran").exists());
    assert!(!lab.agent_ran());
}

/// A launch that fails records the step and why beside the launch files,
/// for `agent list` and the issue's row; one that succeeds records nothing.
#[test]
fn a_failed_launch_records_its_step() {
    let lab = Lab::new("records");
    let record = lab.dir.join("state/handoff/ENG-42.failed");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    lab.launch(&file, &["claude"]).assert_ok();
    assert!(!record.exists(), "a launch that worked recorded a failure");

    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), Some("exit 1"), None);
    lab.launch(&file, &["claude"]).assert_failed();
    let recorded: Value = serde_json::from_str(&fs::read_to_string(&record).unwrap()).unwrap();
    assert_eq!(recorded["step"], "running setup");
    assert_eq!(recorded["reason"], "setup ended with exit status 1");
    let mode = fs::metadata(&record).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// A remote name that reads as an option reaches git as a name, never as an
/// option: `--upload-pack=…` runs nothing.
#[test]
fn a_remote_that_reads_as_an_option_is_only_a_name() {
    let lab = Lab::new("option-remote");
    let pwned = lab.out("pwned");
    let (_, mut plan) = lab.git_plan(&lab.repo());
    plan["remote"] = format!("--upload-pack=touch {}", pwned.display()).into();
    let file = lab.launch_file(&lab.repo(), plan, None, None);
    let ran = lab.launch(&file, &["claude"]);
    ran.assert_failed();
    assert!(
        ran.stderr().contains("making the worktree failed"),
        "{}",
        ran.stderr()
    );
    assert!(!pwned.exists(), "the remote's name ran as an option");
    assert!(!lab.agent_ran());
}

#[test]
fn a_missing_launch_file_is_refused() {
    let lab = Lab::new("missing");
    let ran = lab.launch(&lab.dir.join("state/handoff/nothing.json"), &["claude"]);
    ran.assert_failed();
    let stderr = ran.stderr();
    assert!(
        stderr.contains("linear-tui: reading the launch file failed:")
            && stderr.contains("nothing.json"),
        "{stderr}"
    );
    assert!(!lab.agent_ran());
}

/// With `--keep-open`, a failed setup is followed by the user's shell in the
/// worktree it left, so the message stays on screen; the agent never runs.
#[test]
fn with_keep_open_a_failed_setup_starts_the_shell_in_the_worktree_left() {
    let lab = Lab::new("keep-setup");
    let (path, plan) = lab.git_plan(&lab.repo());
    let file = lab.launch_file(&lab.repo(), plan, Some("exit 3"), None);
    let ran = lab.launch_keep_open(&file, &["claude"], true, "", &lab.dir);
    ran.assert_ok();
    let stderr = ran.stderr();
    assert!(stderr.contains("running setup failed"), "{stderr}");
    assert!(stderr.contains("was left in place"), "{stderr}");
    assert!(
        stderr.contains(&format!("Starting your shell in {}", path.display())),
        "{stderr}"
    );
    assert_eq!(lab.shell_pwd(), Some(canonical(&path)));
    assert!(!lab.agent_ran(), "the agent ran after a failed setup");
}

/// With `--keep-open`, a failure before any worktree was made starts the
/// shell in the repository.
#[test]
fn with_keep_open_a_failure_before_any_worktree_starts_the_shell_in_the_repository() {
    let lab = Lab::new("keep-none");
    let file = lab.launch_file(
        &lab.repo(),
        json!({"kind": "command", "command": "true"}),
        None,
        None,
    );
    let ran = lab.launch_keep_open(&file, &["claude"], true, "", &lab.dir);
    ran.assert_ok();
    assert!(ran.stderr().contains("added none"), "{}", ran.stderr());
    assert_eq!(lab.shell_pwd(), Some(canonical(&lab.repo())));
    assert!(!lab.agent_ran());
}

/// With `--keep-open`, a launch file that cannot be read starts the shell
/// where the launcher runs.
#[test]
fn with_keep_open_an_unreadable_launch_file_starts_the_shell_where_it_runs() {
    let lab = Lab::new("keep-missing");
    let cwd = lab.dir.join("home");
    let ran = lab.launch_keep_open(
        &lab.dir.join("state/handoff/ENG-42-1.json"),
        &["claude"],
        true,
        "",
        &cwd,
    );
    ran.assert_ok();
    assert!(
        ran.stderr().contains("reading the launch file failed"),
        "{}",
        ran.stderr()
    );
    assert_eq!(lab.shell_pwd(), Some(canonical(&cwd)));
}

/// With `--keep-open` and no `$SHELL`, the launcher says so and waits for
/// Enter before its terminal closes.
#[test]
fn with_keep_open_and_no_shell_it_waits_for_enter() {
    let lab = Lab::new("keep-no-shell");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), Some("exit 1"), None);
    let ran = lab.launch_keep_open(&file, &["claude"], false, "\n", &lab.dir);
    ran.assert_failed();
    let said = format!("{}{}", ran.stdout(), ran.stderr());
    assert!(said.contains("$SHELL is not set"), "{said}");
    assert!(said.contains("press Enter"), "{said}");
    assert_eq!(lab.shell_pwd(), None);
}

/// With `--keep-open`, a launch that works still becomes the agent.
#[test]
fn with_keep_open_a_good_launch_still_becomes_the_agent() {
    let lab = Lab::new("keep-good");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    let ran = lab.launch_keep_open(&file, &["claude"], true, "", &lab.dir);
    ran.assert_ok();
    assert_eq!(lab.read("pid").trim(), ran.pid.to_string());
    assert_eq!(lab.argv(), ["claude", PROMPT]);
    assert_eq!(lab.shell_pwd(), None);
}

/// `--keep-open` is only ever first: after the file it is a usage error,
/// and the file is left untouched.
#[test]
fn keep_open_after_the_file_is_a_usage_error() {
    let lab = Lab::new("keep-late");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), None, None);
    let before = fs::read_to_string(&file).unwrap();
    let mut command = lab.command(BIN);
    command
        .args(["agent", "launch"])
        .arg(&file)
        .args(["--keep-open", "--", "claude"])
        .env("SHELL", lab.shell());
    let ran = Lab::spawn(&mut command).wait_with_output().unwrap();
    assert_eq!(ran.status.code(), Some(1));
    let stderr = String::from_utf8(ran.stderr).unwrap();
    assert!(
        stderr.contains("reading the launch file failed: usage:"),
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert_eq!(lab.shell_pwd(), None);
    assert!(!lab.agent_ran());
}

/// A kept-open shell is the user's own: the agent's profile variable,
/// which reaches the agent alone, is not in it.
#[test]
fn with_keep_open_the_shell_does_not_see_the_profile() {
    let lab = Lab::new("keep-profile");
    let folder = lab.dir.join("p");
    let file = lab.launch_file(
        &lab.repo(),
        json!({"kind": "none"}),
        Some("exit 1"),
        Some(("CLAUDE_CONFIG_DIR", folder)),
    );
    lab.launch_keep_open(&file, &["claude"], true, "", &lab.dir)
        .assert_ok();
    let env = lab.read("shell-env");
    assert!(!env.contains("CLAUDE_CONFIG_DIR"), "env was: {env}");
}

/// With `--keep-open` a failed launch still records its step, for the
/// issue's row and `agent list`.
#[test]
fn with_keep_open_a_failed_launch_still_records_its_step() {
    let lab = Lab::new("keep-records");
    let file = lab.launch_file(&lab.repo(), json!({"kind": "none"}), Some("exit 1"), None);
    lab.launch_keep_open(&file, &["claude"], true, "", &lab.dir)
        .assert_ok();
    let record = lab.dir.join("state/handoff/ENG-42.failed");
    let recorded: Value = serde_json::from_str(&fs::read_to_string(&record).unwrap()).unwrap();
    assert_eq!(recorded["step"], "running setup");
}
