//! The two hand-off recipes that start a coding agent, `examples/handoff/cmux.sh`
//! and `examples/handoff/host.sh`, run for real under `sh` in a scratch
//! directory of each test's own.
//!
//! Nothing real runs: `claude`, `gemini`, `goose`, `pi`, `mytool`, `cmux` and
//! `linear-tui` are tiny stubs in a scratch `bin/`, which is first on `PATH`
//! followed only by the system directories `sh` and `git` need. No real git
//! config is read.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::RwLock;

const CMUX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/handoff/cmux.sh");
const HOST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/handoff/host.sh");
const AGENTS: [&str; 5] = ["claude", "gemini", "goose", "pi", "mytool"];
/// Programs a recipe could run that must never be the real ones.
const NEVER_REAL: [&str; 3] = ["claude", "cmux", "linear-tui"];
/// A prompt of two lines with every character a shell would read.
const PROMPT: &str = "first 'line'\nsecond \"line\" $HOME * `x`";

#[derive(Clone, Copy)]
enum Recipe {
    Cmux,
    Host,
}

impl Recipe {
    fn script(self) -> &'static str {
        match self {
            Recipe::Cmux => CMUX,
            Recipe::Host => HOST,
        }
    }
}

/// What one run of a recipe did.
struct Outcome {
    success: bool,
    stderr: String,
    /// The agent's name then its arguments, as the agent saw them (for
    /// `host.sh`, as `linear-tui agent start` was given them after `--`).
    argv: Vec<String>,
    /// The environment the agent ran in; empty for `host.sh`.
    env: String,
}

/// Held for writing while a stub executable is written and closed, and for
/// reading around every spawn. Tests run in parallel threads of one process:
/// a thread that forks while another still has a stub open for writing gives
/// the child a copy of that write descriptor until the child's exec, and an
/// exec of the stub meanwhile fails with ETXTBSY ("Text file busy"). The
/// recipes swallow such failures (`ps ... 2>/dev/null || continue`), so the
/// symptom was an empty result. `spawn` returns only after the child has
/// exec'd, so no child outlives its read guard holding a stub open.
static STUB_WRITES: RwLock<()> = RwLock::new(());

fn spawn(command: &mut Command) -> Child {
    let _fork_window = STUB_WRITES.read().unwrap();
    command.spawn().unwrap()
}

/// `Command::output`, with the spawn under the guard of `STUB_WRITES`.
fn output(command: &mut Command) -> Output {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    spawn(command).wait_with_output().unwrap()
}

/// `Command::status`, with the spawn under the guard of `STUB_WRITES`.
fn status(command: &mut Command) -> ExitStatus {
    spawn(command).wait().unwrap()
}

struct Lab {
    dir: PathBuf,
    path: String,
}

impl Lab {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("recipes-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["ws", "bin", "out", "home", "tmp"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let path = Self::safe_path(&dir);
        let lab = Self { dir, path };
        lab.write_stubs();
        lab.assert_stubs_win();
        fs::write(lab.dir.join("prompt"), PROMPT).unwrap();
        lab.git(&["init", "-q"]);
        lab.git(&["commit", "-q", "--allow-empty", "-m", "init"]);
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

    fn out(&self, file: &str) -> PathBuf {
        self.dir.join("out").join(file)
    }

    fn stub(&self, name: &str, body: &str) {
        let file = self.dir.join("bin").join(name);
        let _no_forks = STUB_WRITES.write().unwrap();
        fs::write(&file, format!("#!/bin/sh\n{body}")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn write_stubs(&self) {
        let out = self.out("argv");
        let env = self.out("env");
        for agent in AGENTS {
            self.stub(
                agent,
                &format!(
                    "{{ printf '%s\\000' {agent}; for a in \"$@\"; do printf '%s\\000' \"$a\"; done; }} > '{}'\nenv > '{}'\n",
                    out.display(),
                    env.display()
                ),
            );
        }
        self.stub(
            "linear-tui",
            &format!(
                "while [ $# -gt 0 ] && [ \"$1\" != -- ]; do shift; done\nshift\n\
                 for a in \"$@\"; do printf '%s\\000' \"$a\"; done > '{}'\n",
                out.display()
            ),
        );
        self.stub(
            "cmux",
            &format!(
                "while [ $# -gt 0 ]; do\n  if [ \"$1\" = --command ]; then printf '%s' \"$2\" > '{}'; fi\n  shift\ndone\n",
                self.out("cmux-command").display()
            ),
        );
    }

    fn assert_stubs_win(&self) {
        for name in ["claude", "cmux", "linear-tui"] {
            let found = output(
                Command::new("sh")
                    .args(["-c", &format!("command -v {name}")])
                    .env_clear()
                    .env("PATH", &self.path),
            );
            assert_eq!(
                String::from_utf8(found.stdout).unwrap().trim(),
                self.dir.join("bin").join(name).to_str().unwrap(),
                "{name} must resolve to the stub"
            );
        }
    }

    /// A command with the scratch environment and nothing inherited.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.dir)
            .env("TMPDIR", self.dir.join("tmp"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .current_dir(&self.dir);
        command
    }

    fn git(&self, args: &[&str]) {
        let status = status(
            self.command("git")
                .arg("-C")
                .arg(self.dir.join("ws"))
                .args(args),
        );
        assert!(status.success(), "git {args:?} failed");
    }

    fn worktree(&self) -> PathBuf {
        self.dir.join("ws-worktrees").join("eng-42")
    }

    fn read_nul(&self, file: &str) -> Vec<String> {
        let Ok(bytes) = fs::read(self.out(file)) else {
            return Vec::new();
        };
        let mut words: Vec<String> = bytes
            .split(|b| *b == 0)
            .map(|w| String::from_utf8(w.to_vec()).unwrap())
            .collect();
        assert_eq!(words.pop().as_deref(), Some(""), "words end with a NUL");
        words
    }

    /// Run a recipe with `extra` set on top of what linear-tui always sets.
    fn run(&self, recipe: Recipe, extra: &[(&str, &str)]) -> Outcome {
        let output = output(
            self.command("sh")
                .arg(recipe.script())
                .env("LINEAR_TUI_ISSUE", "ENG-42")
                .env("LINEAR_TUI_BRANCH", "feat/eng-42")
                .env("LINEAR_TUI_PROMPT_FILE", self.dir.join("prompt"))
                .env("LINEAR_TUI_WORKSPACE", self.dir.join("ws"))
                .envs(extra.iter().copied()),
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        if output.status.success() && matches!(recipe, Recipe::Cmux) {
            // What a new terminal does: runs the line with nothing but PATH.
            let line = fs::read_to_string(self.out("cmux-command")).unwrap();
            let status = status(
                Command::new("sh")
                    .args(["-c", &line])
                    .env_clear()
                    .env("PATH", &self.path)
                    .env("TMPDIR", self.dir.join("tmp"))
                    .current_dir(&self.dir),
            );
            assert!(status.success(), "the terminal's command failed: {line}");
        }
        Outcome {
            success: output.status.success(),
            stderr,
            argv: self.read_nul("argv"),
            env: fs::read_to_string(self.out("env")).unwrap_or_default(),
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Every test below runs once per recipe.
macro_rules! for_each_recipe {
    ($($name:ident),* $(,)?) => {
        mod cmux {
            use super::*;
            $(#[test] fn $name() { super::$name(Recipe::Cmux, concat!("cmux-", stringify!($name))); })*
        }
        mod host {
            use super::*;
            $(#[test] fn $name() { super::$name(Recipe::Host, concat!("host-", stringify!($name))); })*
        }
    };
}

for_each_recipe!(
    with_nothing_set_claude_is_run_with_the_prompt,
    an_exported_agent_is_run_when_no_command_is_given,
    the_command_given_is_run_with_the_prompt_last,
    the_command_wins_over_the_name,
    a_command_is_never_read_as_shell,
    a_missing_agent_is_named,
    an_agent_that_starts_with_a_dash_is_refused,
);

fn with_nothing_set_claude_is_run_with_the_prompt(recipe: Recipe, name: &str) {
    let lab = Lab::new(name);
    let ran = lab.run(recipe, &[]);
    assert!(ran.success, "{}", ran.stderr);
    assert_eq!(ran.argv, ["claude", PROMPT]);
}

fn an_exported_agent_is_run_when_no_command_is_given(recipe: Recipe, name: &str) {
    let lab = Lab::new(name);
    let ran = lab.run(recipe, &[("LINEAR_TUI_AGENT", "pi")]);
    assert!(ran.success, "{}", ran.stderr);
    assert_eq!(ran.argv, ["pi", PROMPT]);
}

fn the_command_given_is_run_with_the_prompt_last(recipe: Recipe, name: &str) {
    let lab = Lab::new(name);
    let ran = lab.run(recipe, &[("LINEAR_TUI_AGENT_COMMAND", "goose run -s -t")]);
    assert!(ran.success, "{}", ran.stderr);
    assert_eq!(ran.argv, ["goose", "run", "-s", "-t", PROMPT]);
}

fn the_command_wins_over_the_name(recipe: Recipe, name: &str) {
    let lab = Lab::new(name);
    let ran = lab.run(
        recipe,
        &[
            ("LINEAR_TUI_AGENT", "pi"),
            ("LINEAR_TUI_AGENT_COMMAND", "gemini -i"),
        ],
    );
    assert!(ran.success, "{}", ran.stderr);
    assert_eq!(ran.argv, ["gemini", "-i", PROMPT]);
}

fn a_command_is_never_read_as_shell(recipe: Recipe, name: &str) {
    let lab = Lab::new(name);
    let pwned = lab.dir.join("pwned");
    let command = format!("mytool * ;touch {}", pwned.display());
    let ran = lab.run(recipe, &[("LINEAR_TUI_AGENT_COMMAND", &command)]);
    assert!(ran.success, "{}", ran.stderr);
    assert_eq!(
        ran.argv,
        ["mytool", "*", ";touch", pwned.to_str().unwrap(), PROMPT]
    );
    assert!(!pwned.exists(), "the command was read as shell");
}

fn a_missing_agent_is_named(recipe: Recipe, name: &str) {
    let lab = Lab::new(name);
    let ran = lab.run(recipe, &[("LINEAR_TUI_AGENT_COMMAND", "nosuch -i")]);
    assert!(!ran.success);
    assert!(
        ran.stderr.contains("nosuch is not on PATH"),
        "{}",
        ran.stderr
    );
    assert!(!lab.worktree().exists(), "a worktree was left");
}

fn an_agent_that_starts_with_a_dash_is_refused(recipe: Recipe, name: &str) {
    // `command -v -v` succeeds, so the word must be refused before the PATH
    // check, whichever variable it comes from.
    for (i, extra) in [
        ("LINEAR_TUI_AGENT_COMMAND", "-v x"),
        ("LINEAR_TUI_AGENT", "-v"),
    ]
    .into_iter()
    .enumerate()
    {
        let lab = Lab::new(&format!("{name}-{i}"));
        let ran = lab.run(recipe, &[extra]);
        assert!(!ran.success, "{extra:?} was accepted");
        assert!(
            ran.stderr.contains("not an agent: -v"),
            "{extra:?}: {}",
            ran.stderr
        );
        assert!(!lab.worktree().exists(), "a worktree was left");
        assert!(ran.argv.is_empty(), "the agent ran: {:?}", ran.argv);
    }
}

#[test]
fn cmux_the_named_profile_variable_reaches_the_new_terminal() {
    let lab = Lab::new("cmux-named-profile");
    let ran = lab.run(
        Recipe::Cmux,
        &[
            ("LINEAR_TUI_AGENT_PROFILE_VAR", "CODEX_HOME"),
            ("CODEX_HOME", "/x y"),
        ],
    );
    assert!(ran.success, "{}", ran.stderr);
    assert!(
        ran.env.lines().any(|l| l == "CODEX_HOME=/x y"),
        "env was: {}",
        ran.env
    );
}

#[test]
fn cmux_claude_s_folder_still_crosses_with_no_name_given() {
    let lab = Lab::new("cmux-claude-folder");
    let ran = lab.run(Recipe::Cmux, &[("CLAUDE_CONFIG_DIR", "/p")]);
    assert!(ran.success, "{}", ran.stderr);
    assert!(
        ran.env.lines().any(|l| l == "CLAUDE_CONFIG_DIR=/p"),
        "env was: {}",
        ran.env
    );
}

#[test]
fn cmux_a_profile_variable_with_a_bad_name_is_refused() {
    let lab = Lab::new("cmux-bad-profile");
    let ran = lab.run(Recipe::Cmux, &[("LINEAR_TUI_AGENT_PROFILE_VAR", "X;rm")]);
    assert!(!ran.success);
    assert!(ran.stderr.contains("not a variable name"), "{}", ran.stderr);
    assert!(!lab.worktree().exists(), "a worktree was left");
}

const AGENTS_SH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/examples/handoff/cmux-agents.sh"
);
/// What linear-tui always gives `cmux-agents.sh`.
const ALL_COMMANDS: &str = "claude codex gemini pi opencode copilot goose qwen droid mytool";

/// `cmux-agents.sh` against a stub `cmux`, `ps` and `lsof` that answer from
/// tables in the scratch directory. Only the two forms of `ps` and the one form
/// of `lsof` the script uses are answered; anything else fails.
mod cmux_agents {
    use super::*;

    /// A terminal: the `ps -o args=` of its one process, and the branch of the
    /// git checkout that process runs in.
    struct Term(&'static str, &'static str);

    impl Lab {
        /// The real `jq`, linked into the scratch `bin/` so its own directory
        /// (which also holds the real `claude` and `cmux` here) stays off PATH.
        fn link_jq(&self) {
            let host_path = std::env::var_os("PATH").expect("PATH is set");
            let jq = std::env::split_paths(&host_path)
                .map(|d| d.join("jq"))
                .find(|p| p.is_file())
                .expect("jq must be installed and on PATH to run these tests");
            std::os::unix::fs::symlink(jq, self.dir.join("bin/jq")).unwrap();
        }

        /// Run the script with the terminals given; the agents it reports as
        /// (issue, agent), in the order of the terminals.
        fn agents(&self, terms: &[Term], env: &[(&str, &str)]) -> Vec<(String, String)> {
            self.link_jq();
            let table = self.dir.join("table");
            fs::create_dir_all(&table).unwrap();
            let mut surfaces = Vec::new();
            for (i, Term(args, branch)) in terms.iter().enumerate() {
                let tty = format!("ttys{i:03}");
                let repo = self.dir.join(format!("term-{i}"));
                fs::create_dir_all(&repo).unwrap();
                for git in [
                    vec!["init", "-q"],
                    vec!["commit", "-q", "--allow-empty", "-m", "init"],
                    vec!["checkout", "-q", "-b", branch],
                ] {
                    let status = status(self.command("git").arg("-C").arg(&repo).args(&git));
                    assert!(status.success(), "git {git:?} failed");
                }
                // One process per line of `args`, in that order.
                let mut pids = String::new();
                for (j, line) in args.lines().enumerate() {
                    let pid = 100 + i * 10 + j;
                    pids.push_str(&format!("  {pid}\n"));
                    fs::write(table.join(format!("args-{pid}")), format!("{line}\n")).unwrap();
                    fs::write(
                        table.join(format!("cwd-{pid}")),
                        format!("n{}\n", repo.display()),
                    )
                    .unwrap();
                }
                fs::write(table.join(format!("tty-{tty}")), pids).unwrap();
                surfaces.push(format!(
                    r#"{{"ref":"surface:{i}","type":"terminal","tty":"/dev/{tty}"}}"#
                ));
            }
            let tree = format!(
                r#"{{"windows":[{{"workspaces":[{{"ref":"workspace:1","title":"w","panes":[{{"surfaces":[{}]}}]}}]}}]}}"#,
                surfaces.join(",")
            );
            fs::write(self.dir.join("tree.json"), tree).unwrap();
            let t = table.display();
            self.stub(
                "cmux",
                &format!("cat '{}'\n", self.dir.join("tree.json").display()),
            );
            self.stub(
                "ps",
                &format!(
                    "[ $# -eq 4 ] && [ \"$3\" = -o ] || exit 2\n\
                     case \"$1 $4\" in\n\
                     '-t pid=') cat \"{t}/tty-${{2##*/}}\" ;;\n\
                     '-p args=') cat \"{t}/args-$2\" ;;\n\
                     *) exit 2 ;;\nesac\n"
                ),
            );
            self.stub(
                "lsof",
                &format!(
                    "[ $# -eq 6 ] && [ \"$*\" = \"-a -d cwd -p $5 -Fn\" ] || exit 2\ncat \"{t}/cwd-$5\"\n"
                ),
            );
            for name in ["ps", "lsof", "cmux", "jq"] {
                let found = output(
                    Command::new("sh")
                        .args(["-c", &format!("command -v {name}")])
                        .env_clear()
                        .env("PATH", &self.path),
                );
                assert_eq!(
                    String::from_utf8(found.stdout).unwrap().trim(),
                    self.dir.join("bin").join(name).to_str().unwrap(),
                    "{name} must resolve to the scratch bin"
                );
            }
            // The script discards the stderr of `ps` and `lsof` and skips a
            // failed one, so a stub that cannot be executed would only show as
            // an empty result. Run each once here, where it is named: status
            // 126 or 127 is the shell failing to exec it.
            for name in ["ps", "lsof", "cmux"] {
                let probe = output(&mut self.command(name));
                assert!(
                    !matches!(probe.status.code(), Some(126 | 127) | None),
                    "the stub {name} could not be executed: {}\nstderr: {}",
                    probe.status,
                    String::from_utf8_lossy(&probe.stderr)
                );
            }
            // The script runs where files are named like agents, so that
            // filename expansion of a name or an argument would be seen.
            let cwd = self.dir.join("cwd");
            fs::create_dir_all(&cwd).unwrap();
            for name in ["claude", "pi"] {
                fs::write(cwd.join(name), "").unwrap();
            }
            let output = output(
                self.command("sh")
                    .current_dir(&cwd)
                    .arg(AGENTS_SH)
                    .envs(env.iter().copied()),
            );
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(
                output.status.success(),
                "{AGENTS_SH} exited with {}\nstderr: {stderr}",
                output.status
            );
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            json["agents"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    (
                        a["issue"].as_str().unwrap().to_string(),
                        a["agent"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        }
    }

    fn found(issue: &str, agent: &str) -> (String, String) {
        (issue.to_string(), agent.to_string())
    }

    const ALL: &[(&str, &str)] = &[("LINEAR_TUI_AGENT_COMMANDS", ALL_COMMANDS)];

    #[test]
    fn a_native_agent_is_found() {
        let lab = Lab::new("agents-native");
        let got = lab.agents(&[Term("claude Work on ENG-1", "feat/eng-1-x")], ALL);
        assert_eq!(got, [found("ENG-1", "claude")]);
    }

    #[test]
    fn an_agent_run_by_node_is_found() {
        let lab = Lab::new("agents-node");
        let args = "node /opt/lib/node_modules/x/bin/gemini -i Work on ENG-2";
        let got = lab.agents(&[Term(args, "feat/eng-2-x")], ALL);
        assert_eq!(got, [found("ENG-2", "gemini")]);
    }

    #[test]
    fn a_prompt_that_names_an_agent_marks_nothing() {
        let lab = Lab::new("agents-prompt");
        let got = lab.agents(&[Term("vim notes.md codex pi claude", "feat/eng-3-x")], ALL);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn an_agent_whose_prompt_names_another_is_reported_as_itself() {
        let lab = Lab::new("agents-prompt-claude");
        let got = lab.agents(&[Term("claude try codex", "feat/eng-4-x")], ALL);
        assert_eq!(got, [found("ENG-4", "claude")]);
    }

    #[test]
    fn two_different_agents_are_both_found() {
        let lab = Lab::new("agents-two");
        let got = lab.agents(
            &[
                Term("claude Work on ENG-5", "feat/eng-5-x"),
                Term("pi Work on ENG-6", "feat/eng-6-x"),
            ],
            ALL,
        );
        assert_eq!(got, [found("ENG-5", "claude"), found("ENG-6", "pi")]);
    }

    #[test]
    fn an_agent_run_by_bun_is_found() {
        let lab = Lab::new("agents-bun");
        let got = lab.agents(&[Term("/usr/bin/bun /x/pi -p y", "feat/eng-16-x")], ALL);
        assert_eq!(got, [found("ENG-16", "pi")]);
    }

    #[test]
    fn a_file_named_like_an_agent_marks_nothing() {
        let lab = Lab::new("agents-file");
        let terms = [
            Term("vim pi", "feat/eng-17-x"),
            Term("less claude", "feat/eng-18-x"),
            Term("env claude x", "feat/eng-19-x"),
        ];
        let got = lab.agents(&terms, ALL);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn an_exported_agent_outside_the_list_is_found_with_the_built_ins() {
        // linear-tui always sets the list, so an agent only exported as
        // LINEAR_TUI_AGENT must be looked for as well.
        let lab = Lab::new("agents-exported");
        let terms = [
            Term("aider x", "feat/eng-26-x"),
            Term("claude y", "feat/eng-27-x"),
        ];
        let got = lab.agents(
            &terms,
            &[
                ("LINEAR_TUI_AGENT_COMMANDS", ALL_COMMANDS),
                ("LINEAR_TUI_AGENT", "aider"),
            ],
        );
        assert_eq!(got, [found("ENG-26", "aider"), found("ENG-27", "claude")]);
    }

    #[test]
    fn a_custom_agent_is_found() {
        let lab = Lab::new("agents-custom");
        let got = lab.agents(&[Term("mytool --chat x", "feat/eng-7-x")], ALL);
        assert_eq!(got, [found("ENG-7", "mytool")]);
    }

    #[test]
    fn without_the_list_it_looks_for_one_agent_as_before() {
        let lab = Lab::new("agents-unset");
        let terms = [
            Term("claude Work on ENG-8", "feat/eng-8-x"),
            Term("pi Work on ENG-9", "feat/eng-9-x"),
        ];
        let got = lab.agents(&terms, &[("LINEAR_TUI_AGENT", "pi")]);
        assert_eq!(got, [found("ENG-9", "pi")]);
    }

    #[test]
    fn an_empty_list_is_as_if_unset() {
        let lab = Lab::new("agents-empty");
        let terms = [
            Term("claude Work on ENG-8", "feat/eng-8-x"),
            Term("pi Work on ENG-9", "feat/eng-9-x"),
        ];
        let got = lab.agents(&terms, &[("LINEAR_TUI_AGENT_COMMANDS", "")]);
        assert_eq!(got, [found("ENG-8", "claude")]);
    }

    #[test]
    fn a_full_path_is_matched_by_its_base_name() {
        let lab = Lab::new("agents-path");
        let got = lab.agents(&[Term("/usr/local/bin/codex x", "feat/eng-10-x")], ALL);
        assert_eq!(got, [found("ENG-10", "codex")]);
    }

    #[test]
    fn a_name_is_matched_whole_and_a_wrapper_is_not() {
        let lab = Lab::new("agents-whole");
        let terms = [
            Term("claudex x", "feat/eng-11-x"),
            Term("env FOO=1 claude x", "feat/eng-12-x"),
            Term("node FOO=1 claude x", "feat/eng-15-x"),
            Term("python3 -m pi x", "feat/eng-13-x"),
        ];
        let got = lab.agents(&terms, ALL);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn a_name_that_starts_with_a_dash_breaks_nothing() {
        let lab = Lab::new("agents-dash");
        let got = lab.agents(
            &[Term("claude x", "feat/eng-14-x")],
            &[("LINEAR_TUI_AGENT_COMMANDS", "-x claude")],
        );
        assert_eq!(got, [found("ENG-14", "claude")]);
    }

    #[test]
    fn a_pattern_among_the_names_is_not_expanded() {
        // Expanded in the directory the script runs in, `*` would become
        // `claude pi` and mark the terminal.
        let lab = Lab::new("agents-glob-name");
        let got = lab.agents(
            &[Term("claude x", "feat/eng-20-x")],
            &[("LINEAR_TUI_AGENT_COMMANDS", "*")],
        );
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn a_pattern_among_the_arguments_is_not_expanded() {
        // Expanded, `node *` would become `node claude pi`.
        let lab = Lab::new("agents-glob-arg");
        let got = lab.agents(&[Term("node *", "feat/eng-21-x")], ALL);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn a_custom_agent_given_by_its_path_is_found() {
        let lab = Lab::new("agents-custom-path");
        let terms = [
            Term("/opt/bin/mytool --chat x", "feat/eng-22-x"),
            Term("mytool x", "feat/eng-23-x"),
        ];
        let got = lab.agents(
            &terms,
            &[("LINEAR_TUI_AGENT_COMMANDS", "claude /opt/bin/mytool")],
        );
        assert_eq!(got, [found("ENG-22", "mytool"), found("ENG-23", "mytool")]);
    }

    #[test]
    fn the_single_agent_given_by_its_path_is_found() {
        let lab = Lab::new("agents-single-path");
        let got = lab.agents(
            &[Term("pi x", "feat/eng-24-x")],
            &[("LINEAR_TUI_AGENT", "/usr/local/bin/pi")],
        );
        assert_eq!(got, [found("ENG-24", "pi")]);
    }

    #[test]
    fn an_agent_behind_a_login_shell_on_the_same_terminal_is_found() {
        let lab = Lab::new("agents-two-pids");
        let got = lab.agents(&[Term("-zsh\nclaude x", "feat/eng-25-x")], ALL);
        assert_eq!(got, [found("ENG-25", "claude")]);
    }
}
