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
use std::process::Command;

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
            let found = Command::new("sh")
                .args(["-c", &format!("command -v {name}")])
                .env_clear()
                .env("PATH", &self.path)
                .output()
                .unwrap();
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
        let status = self
            .command("git")
            .arg("-C")
            .arg(self.dir.join("ws"))
            .args(args)
            .status()
            .unwrap();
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
        let output = self
            .command("sh")
            .arg(recipe.script())
            .env("LINEAR_TUI_ISSUE", "ENG-42")
            .env("LINEAR_TUI_BRANCH", "feat/eng-42")
            .env("LINEAR_TUI_PROMPT_FILE", self.dir.join("prompt"))
            .env("LINEAR_TUI_WORKSPACE", self.dir.join("ws"))
            .envs(extra.iter().copied())
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        if output.status.success() && matches!(recipe, Recipe::Cmux) {
            // What a new terminal does: runs the line with nothing but PATH.
            let line = fs::read_to_string(self.out("cmux-command")).unwrap();
            let status = Command::new("sh")
                .args(["-c", &line])
                .env_clear()
                .env("PATH", &self.path)
                .env("TMPDIR", self.dir.join("tmp"))
                .current_dir(&self.dir)
                .status()
                .unwrap();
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
    assert!(!lab.worktree().exists(), "a worktree was left");
}
