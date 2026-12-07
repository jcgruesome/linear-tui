//! What the tests of `infra::cmux` share: a scratch directory with stub
//! programs, and a `PATH` that reaches no real cmux, agent or linear-tui.
//!
//! Nothing real runs. `cmux`, `linear-tui`, `ps` and `lsof` are stubs in a
//! scratch `bin/`, first on a `PATH` that otherwise holds only `/usr/bin`,
//! `/bin` and git's folder, each checked to hold no `cmux`, no agent and no
//! `linear-tui`. The `cmux` stub records each call and answers `tree` from
//! `tree.json`; `tree-after-tree-<k>.json` becomes `tree.json` once `tree`
//! has answered for the k-th time; `tree-after-<n>.json`, when there is one, becomes
//! `tree.json` after the stub's n-th call, so a move shows at once.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::RwLock;

/// Taken to write a stub, and shared to start a process. A process started
/// while a stub is open for writing holds it open too, and on Linux running
/// the stub then fails with "Text file busy".
pub static STUBS: RwLock<()> = RwLock::new(());

/// Programs that must never be the real ones on a test's `PATH`.
const NEVER_REAL: [&str; 6] = ["cmux", "linear-tui", "claude", "goose", "codex", "pi"];

/// The git environment of every scratch repository: no global or system
/// config, a fixed author.
pub const GIT_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_AUTHOR_NAME", "Test"),
    ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
    ("GIT_COMMITTER_NAME", "Test"),
    ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
];

/// A scratch directory: `bin/` (the stubs), `out/` (what they saw),
/// `state/`, and `repo/`, a folder standing in for the repository.
pub struct Lab {
    pub dir: PathBuf,
    /// The `PATH` every program of the test runs with.
    pub path: String,
}

impl Lab {
    pub fn new(name: &str) -> Lab {
        let dir =
            std::env::temp_dir().join(format!("linear-tui-cmux-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["bin", "out", "state", "repo"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let dir = fs::canonicalize(&dir).unwrap();
        let path = safe_path(&dir);
        let lab = Lab { dir, path };
        lab.write_stub("cmux", &lab.cmux_stub());
        lab.write_stub("linear-tui", &lab.launcher_stub());
        lab.assert_stubs_win(&["cmux", "linear-tui"]);
        // `ps` and `lsof` are stubs from the start; no terminal yet, and
        // linear-tui on a tty no terminal has.
        lab.terminals(&[]);
        lab.own_tty("ttys999");
        lab
    }

    pub fn out(&self, file: &str) -> PathBuf {
        self.dir.join("out").join(file)
    }

    pub fn cmux(&self) -> PathBuf {
        self.dir.join("bin").join("cmux")
    }

    /// The stub standing in for linear-tui's own program.
    pub fn exe(&self) -> PathBuf {
        self.dir.join("bin").join("linear-tui")
    }

    /// A copy of the launcher stub in the folder `folder` of the lab.
    pub fn exe_in(&self, folder: &str) -> PathBuf {
        let dir = self.dir.join(folder);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("linear-tui");
        self.write_file_stub(&exe, &self.launcher_stub());
        exe
    }

    pub fn state(&self) -> PathBuf {
        self.dir.join("state")
    }

    pub fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }

    /// Write the stub `name` in `bin/`, `body` after its `#!/bin/sh` line.
    pub fn write_stub(&self, name: &str, body: &str) {
        self.write_file_stub(&self.dir.join("bin").join(name), body);
    }

    fn write_file_stub(&self, file: &Path, body: &str) {
        let _writing = STUBS.write().unwrap();
        fs::write(file, format!("#!/bin/sh\n{body}")).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Each call's words, each followed by a NUL, then a newline, appended
    /// to `out/calls`; `CMUX_QUIET` to `out/quiet`. `fail-<subcommand>`
    /// makes that call print the file to stderr and fail; `hang-<subcommand>`
    /// makes it hang.
    fn cmux_stub(&self) -> String {
        let d = self.dir.display();
        format!(
            "d='{d}'\n\
             n=$(( $(cat \"$d/out/count\" 2>/dev/null || echo 0) + 1 ))\n\
             echo \"$n\" > \"$d/out/count\"\n\
             k=$(( $(cat \"$d/out/count-$1\" 2>/dev/null || echo 0) + 1 ))\n\
             echo \"$k\" > \"$d/out/count-$1\"\n\
             {{ for a in \"$@\"; do printf '%s\\000' \"$a\"; done; printf '\\n'; }} >> \"$d/out/calls\"\n\
             printf '%s\\n' \"${{CMUX_QUIET-unset}}\" >> \"$d/out/quiet\"\n\
             if [ -f \"$d/fail-$1\" ]; then cat \"$d/fail-$1\" >&2; exit 1; fi\n\
             if [ -f \"$d/fail-on-$1-$k\" ]; then cat \"$d/fail-on-$1-$k\" >&2; exit 1; fi\n\
             if [ -f \"$d/tree-after-$n.json\" ]; then mv \"$d/tree-after-$n.json\" \"$d/tree.json\"; fi\n\
             if [ -f \"$d/hang-$1\" ]; then exec sleep 30; fi\n\
             if [ \"$1\" = tree ]; then cat \"$d/tree.json\"; fi\n\
             if [ \"$1\" = tree ] && [ -f \"$d/tree-after-tree-$k.json\" ]; then mv \"$d/tree-after-tree-$k.json\" \"$d/tree.json\"; fi\n\
             exit 0\n"
        )
    }

    /// Writes its arguments, each followed by a NUL, to `out/launcher-args`.
    fn launcher_stub(&self) -> String {
        format!(
            "for a in \"$@\"; do printf '%s\\000' \"$a\"; done > '{}'\n",
            self.out("launcher-args").display()
        )
    }

    /// Each name resolves to the stub in `bin/` on the lab's `PATH`, by the
    /// rule a program is started by (`posix_spawnp`, as linear-tui's own
    /// `Command::new` uses): the first folder holding an executable regular
    /// file of that name. Resolved here rather than by a shell, so no
    /// second process can fail unseen; a failure says what each folder of
    /// `PATH` holds for the name.
    pub fn assert_stubs_win(&self, names: &[&str]) {
        for name in names {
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
    }

    /// Make cmux's `subcommand` fail, printing `said` to stderr.
    pub fn fail(&self, subcommand: &str, said: &str) {
        fs::write(self.dir.join(format!("fail-{subcommand}")), said).unwrap();
    }

    /// Make the `k`-th call of cmux's `subcommand` (counting from 1) fail,
    /// printing `said`. Counted per subcommand, so a call stopped at its
    /// limit before the stub counted it (a hang killed under load) cannot
    /// shift which call fails.
    pub fn fail_on(&self, subcommand: &str, k: usize, said: &str) {
        fs::write(self.dir.join(format!("fail-on-{subcommand}-{k}")), said).unwrap();
    }

    /// What `cmux tree` prints from just after its `k`-th call on, counted
    /// as [`Lab::fail_on`] counts, for a change made by a call that may be
    /// killed (a hanging `new-workspace`).
    pub fn tree_after_tree_call(&self, k: usize, json: &str) {
        fs::write(self.dir.join(format!("tree-after-tree-{k}.json")), json).unwrap();
    }

    /// Make cmux's `subcommand` hang.
    pub fn hang(&self, subcommand: &str) {
        fs::write(self.dir.join(format!("hang-{subcommand}")), "").unwrap();
    }

    /// What `cmux tree` prints, now.
    pub fn tree(&self, json: &str) {
        fs::write(self.dir.join("tree.json"), json).unwrap();
    }

    /// What `cmux tree` prints after the stub's `n`-th call.
    pub fn tree_after(&self, n: usize, json: &str) {
        fs::write(self.dir.join(format!("tree-after-{n}.json")), json).unwrap();
    }

    /// Every cmux call so far, as its words.
    pub fn calls(&self) -> Vec<Vec<String>> {
        let Ok(bytes) = fs::read(self.out("calls")) else {
            return Vec::new();
        };
        let text = String::from_utf8(bytes).unwrap();
        text.split_terminator('\n')
            .map(|call| {
                call.split_terminator('\0')
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// `CMUX_QUIET` as each call saw it.
    pub fn quiet(&self) -> Vec<String> {
        fs::read_to_string(self.out("quiet"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    /// The arguments the launcher stub was given.
    pub fn launcher_args(&self) -> Vec<String> {
        let bytes = fs::read(self.out("launcher-args")).expect("the launcher ran");
        String::from_utf8(bytes)
            .unwrap()
            .split_terminator('\0')
            .map(String::from)
            .collect()
    }

    /// Run `text` with `shell -c`, as a new terminal would: nothing but the
    /// lab's `PATH`, in the lab.
    pub fn run_shell(&self, shell: &str, text: &str) {
        let status = {
            let _starting = STUBS.read().unwrap();
            Command::new(shell)
                .args(["-c", text])
                .env_clear()
                .env("PATH", &self.path)
                .current_dir(&self.dir)
                .status()
                .unwrap()
        };
        assert!(status.success(), "{shell} -c {text}");
    }

    /// No launch file is left under `state`.
    pub fn assert_no_launch_file(&self, state: &Path) {
        let handoff = state.join("handoff");
        let left: Vec<_> = fs::read_dir(&handoff)
            .map(|entries| entries.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "left behind: {left:?}");
    }
}

/// A terminal: the `ps -o args=` of its processes, one per line, and the
/// branch of the git checkout they run in.
pub struct Term {
    pub args: &'static str,
    pub branch: &'static str,
}

impl Term {
    pub fn new(args: &'static str, branch: &'static str) -> Term {
        Term { args, branch }
    }
}

impl Lab {
    /// Stub `ps` and `lsof` answering from tables, as `tests/recipes.rs`
    /// does: `ps -t <tty> -o pid=`, `ps -p <pid> -o args=`, `ps -o tty= -p
    /// <pid>` (from `own-tty`) and `lsof -a -d cwd -p <pid> -Fn`; anything
    /// else fails. Terminal `i` is `surface:<i>` on `/dev/ttys00<i>`, all in
    /// `workspace:1` (`w`), its processes numbered from `100 + 10 i`, each in
    /// a scratch checkout on its branch. The checkouts, in order.
    pub fn terminals(&self, terms: &[Term]) -> Vec<PathBuf> {
        let table = self.dir.join("table");
        fs::create_dir_all(&table).unwrap();
        let t = table.display();
        self.write_stub(
            "ps",
            &format!(
                "[ $# -eq 4 ] || exit 2
                 case \"$1 $3 $4\" in
                 '-t -o pid=') cat \"{t}/tty-${{2##*/}}\" ;;
                 '-p -o args=') cat \"{t}/args-$2\" ;;
                 '-o -p '*) [ \"$2\" = tty= ] || exit 2; cat \"{t}/own-tty\" ;;
                 *) exit 2 ;;
esac
"
            ),
        );
        self.write_stub(
            "lsof",
            &format!(
                "[ $# -eq 6 ] && [ \"$*\" = \"-a -d cwd -p $5 -Fn\" ] || exit 2
cat \"{t}/cwd-$5\"
"
            ),
        );
        self.assert_stubs_win(&["ps", "lsof"]);
        let mut surfaces = Vec::new();
        let mut checkouts = Vec::new();
        for (i, term) in terms.iter().enumerate() {
            let tty = format!("ttys{i:03}");
            let repo = self.dir.join(format!("term-{i}"));
            fs::create_dir_all(&repo).unwrap();
            for git in [
                vec!["init", "-q"],
                vec!["commit", "-q", "--allow-empty", "-m", "init"],
                vec!["checkout", "-q", "-b", term.branch],
            ] {
                let status = Command::new("git")
                    .arg("-C")
                    .arg(&repo)
                    .args(&git)
                    .envs(GIT_ENV.iter().copied())
                    .status()
                    .unwrap();
                assert!(status.success(), "git {git:?} failed");
            }
            let mut pids = String::new();
            for (j, line) in term.args.lines().enumerate() {
                let pid = 100 + i * 10 + j;
                pids.push_str(&format!("  {pid}\n"));
                fs::write(table.join(format!("args-{pid}")), format!("{line}\n")).unwrap();
                fs::write(
                    table.join(format!("cwd-{pid}")),
                    format!("p{pid}\nn{}\n", repo.display()),
                )
                .unwrap();
            }
            fs::write(table.join(format!("tty-{tty}")), pids).unwrap();
            surfaces.push(format!(
                r#"{{"ref":"surface:{i}","type":"terminal","tty":"/dev/{tty}"}}"#
            ));
            checkouts.push(repo);
        }
        self.tree(&format!(
            r#"{{"windows":[{{"ref":"window:1","workspaces":[{{"ref":"workspace:1","title":"w","panes":[{{"surfaces":[{}]}}]}}]}}]}}"#,
            surfaces.join(",")
        ));
        checkouts
    }

    /// The process `pid` has ended: `ps -p` fails for it.
    pub fn end_process(&self, pid: u32) {
        fs::remove_file(self.dir.join("table").join(format!("args-{pid}"))).unwrap();
    }

    /// The working directory of `pid` cannot be read.
    pub fn forget_cwd(&self, pid: u32) {
        fs::write(
            self.dir.join("table").join(format!("cwd-{pid}")),
            format!("p{pid}\n"),
        )
        .unwrap();
    }

    /// linear-tui's own tty, as `ps -o tty= -p <pid>` prints it.
    pub fn own_tty(&self, tty: &str) {
        let table = self.dir.join("table");
        fs::create_dir_all(&table).unwrap();
        fs::write(table.join("own-tty"), format!("{tty}\n")).unwrap();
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

/// What each folder of `path` holds for `name`: missing, or its kind,
/// mode and size, for a failure to say.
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

/// The scratch `bin/`, then `/usr/bin`, `/bin` and wherever `git` lives,
/// each checked to hold no real cmux, agent or linear-tui.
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
        assert!(
            !d.starts_with("/Applications/cmux.app"),
            "{} is cmux's own folder",
            d.display()
        );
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
