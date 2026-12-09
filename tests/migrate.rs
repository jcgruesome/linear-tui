//! The move from linear-tui to Lineup, end to end: the real binary, in a
//! scratch home of each test's own, refuses to start beside linear-tui's
//! settings, copies them with `lineup migrate`, and leaves linear-tui's
//! folders as they were.
//!
//! No Linear is involved: every command run here works without signing in.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_lineup");

/// A scratch home, with the folders `directories` gives each app in it.
struct Home {
    dir: PathBuf,
}

impl Home {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("lineup-migrate-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // One spelling, so paths in the output compare.
        let dir = fs::canonicalize(&dir).unwrap();
        Self { dir }
    }

    /// `app`'s config folder.
    fn config(&self, app: &str) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.dir.join("Library/Application Support").join(app)
        } else {
            self.dir.join(".config").join(app)
        }
    }

    /// `app`'s state folder.
    fn state(&self, app: &str) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.config(app)
        } else {
            self.dir.join(".local/state").join(app)
        }
    }

    /// Run `lineup args` in this home, with neither app's variables set.
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(BIN);
        command
            .args(args)
            .current_dir(&self.dir)
            .env("HOME", &self.dir)
            .env("XDG_CONFIG_HOME", self.dir.join(".config"))
            .env("XDG_STATE_HOME", self.dir.join(".local/state"))
            .env("XDG_DATA_HOME", self.dir.join(".local/share"))
            .env_remove("LINEUP_STATE_DIR")
            .env_remove("LINEAR_TUI_STATE_DIR")
            .env_remove("LINEAR_API_KEY");
        command
    }

    /// linear-tui's settings: a config.toml, owner-only sign-ins, and one
    /// remembered view.
    fn with_linear_tui(&self, config: &str) {
        use std::os::unix::fs::PermissionsExt;

        let old = self.config("linear-tui");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.toml"), config).unwrap();
        fs::write(old.join("tokens.json"), "{\"accounts\":[]}").unwrap();
        fs::set_permissions(old.join("tokens.json"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(old.join("debug.log"), "old log\n").unwrap();
        let views = self.state("linear-tui").join("workspaces/app-1");
        fs::create_dir_all(&views).unwrap();
        fs::write(views.join("42.json"), "{\"version\":1}").unwrap();
    }

    /// Every file under linear-tui's folders, with its contents.
    fn linear_tuis_files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        for root in [self.config("linear-tui"), self.state("linear-tui")] {
            walk(&root, &mut files);
        }
        files.sort();
        files.dedup();
        files
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn walk(dir: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, files);
        } else {
            files.push((path.clone(), fs::read(&path).unwrap()));
        }
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// With nothing of linear-tui's, Lineup starts as a fresh install.
#[test]
fn a_fresh_install_starts() {
    let home = Home::new("fresh");
    let out = home.run(&["config", "get", "ui.theme"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
}

/// Beside linear-tui's settings, every command but the exempt ones is
/// refused, naming `lineup migrate`, even once a refused start has logged
/// into Lineup's folder.
#[test]
fn linear_tuis_settings_stop_the_start_until_migrated() {
    let home = Home::new("refused");
    home.with_linear_tui("[ui]\ntheme = \"light\"\n");
    for _ in 0..2 {
        let out = home.run(&["config", "get", "ui.theme"]);
        assert!(!out.status.success());
        let said = text(&out.stderr);
        assert!(said.contains("Found linear-tui's settings in"), "{said}");
        assert!(said.contains("lineup migrate --fresh"), "{said}");
    }
    for exempt in [&["paths"][..], &["--version"], &["help"]] {
        let out = home.run(exempt);
        assert!(out.status.success(), "{exempt:?}: {}", text(&out.stderr));
    }
    let paths = text(&home.run(&["paths"]).stdout);
    assert!(
        paths.contains(if cfg!(target_os = "macos") {
            "linear-tui's folder is still at"
        } else {
            "linear-tui's folders are still at"
        }),
        "{paths}"
    );
}

/// `lineup migrate` copies the settings, the sign-ins (still owner-only)
/// and the remembered views, leaves the log, records the move, and leaves
/// linear-tui's folders exactly as they were; then Lineup starts with
/// those settings, and a second migration is refused.
#[test]
fn a_migration_copies_and_leaves_linear_tui_untouched() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new("copy");
    home.with_linear_tui("[ui]\ntheme = \"light\"\n");
    let before = home.linear_tuis_files();
    let out = home.run(&["migrate"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let said = text(&out.stdout);
    assert!(
        said.starts_with("Copied linear-tui's settings to Lineup:\n"),
        "{said}"
    );
    assert!(said.contains("- 1 remembered view to "), "{said}");
    let untouched = if cfg!(target_os = "macos") {
        "\nlinear-tui's folder is untouched: "
    } else {
        "\nlinear-tui's folders are untouched: "
    };
    assert!(said.contains(untouched), "{said}");
    assert_eq!(home.linear_tuis_files(), before);

    let new = home.config("lineup");
    assert_eq!(
        fs::read_to_string(new.join("config.toml")).unwrap(),
        "[ui]\ntheme = \"light\"\n"
    );
    let mode = fs::metadata(new.join("tokens.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(
        home.state("lineup")
            .join("workspaces/app-1/42.json")
            .is_file()
    );
    let log = fs::read_to_string(new.join("debug.log")).unwrap_or_default();
    assert!(!log.contains("old log"));
    let record = fs::read_to_string(new.join("migrated-from")).unwrap();
    assert!(record.starts_with("Copied from linear-tui, "), "{record}");
    let siblings: Vec<_> = fs::read_dir(new.parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".migrating-"))
        .collect();
    assert!(siblings.is_empty(), "a staging folder was left");

    let out = home.run(&["config", "get", "ui.theme"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "light");

    let again = home.run(&["migrate"]);
    assert!(!again.status.success());
    assert!(
        text(&again.stderr).contains("Lineup already has settings in"),
        "{}",
        text(&again.stderr)
    );
}

/// `lineup migrate --fresh` copies nothing, and Lineup then starts with
/// its defaults.
#[test]
fn starting_fresh_copies_nothing() {
    let home = Home::new("fresh-start");
    home.with_linear_tui("[ui]\ntheme = \"light\"\n");
    let out = home.run(&["migrate", "--fresh"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(!home.config("lineup").join("config.toml").exists());
    let out = home.run(&["config", "get", "ui.theme"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "default");
}

/// The settings whose commands still name linear-tui are listed.
#[test]
fn commands_naming_linear_tui_are_listed() {
    let home = Home::new("mentions");
    home.with_linear_tui("[agent]\nhandoff = \"~/bin/cmux.sh \\\"$LINEAR_TUI_ISSUE\\\"\"\n");
    let out = home.run(&["migrate"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains("\n- agent.handoff\n"),
        "{}",
        text(&out.stdout)
    );
}

/// A linear-tui instance still listening holds the migration off, named
/// by its pid, and nothing is copied.
#[test]
fn a_running_linear_tui_holds_the_migration_off() {
    let home = Home::new("running");
    home.with_linear_tui("");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let pid = std::process::id();
    let views = home.state("linear-tui").join("workspaces/app-1");
    fs::write(
        views.join(format!("{pid}.control")),
        format!("{{\"port\":{port},\"token\":\"t\"}}"),
    )
    .unwrap();
    let out = home.run(&["migrate"]);
    assert!(!out.status.success());
    assert_eq!(
        text(&out.stderr).trim(),
        format!("Error: linear-tui is still running (pid {pid}); quit it first")
    );
    assert!(!home.config("lineup").join("config.toml").exists());
}

/// linear-tui's state variable set alone is refused before anything runs.
#[test]
fn the_old_state_variable_alone_is_refused() {
    let home = Home::new("variable");
    let out = home
        .command(&["config", "get", "ui.theme"])
        .env("LINEAR_TUI_STATE_DIR", home.dir.join("s"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        text(&out.stderr)
            .contains("LINEAR_TUI_STATE_DIR is set, but Lineup reads LINEUP_STATE_DIR"),
        "{}",
        text(&out.stderr)
    );
}

/// What the binary says of itself names Lineup: the only mention of
/// linear-tui in its help is the migration's own line, and `--version`
/// names the `lineup` command.
#[test]
fn the_binary_names_itself_lineup() {
    let home = Home::new("names");
    let help = text(&home.run(&["help"]).stdout);
    let old: Vec<&str> = help.lines().filter(|l| l.contains("linear-tui")).collect();
    assert_eq!(
        old,
        ["  lineup migrate [--fresh]   Copy linear-tui's settings to Lineup, once"],
        "{help}"
    );
    let version = text(&home.run(&["--version"]).stdout);
    assert!(version.starts_with("lineup "), "{version}");
    let paths = text(&home.run(&["paths"]).stdout);
    assert!(!paths.contains("linear-tui"), "{paths}");
}
