//! The runtime's work against a test terminal: requests sent and held,
//! answers folded in, settings read back, the watches followed, and the
//! control channel and the agent's pane in modules of their own.

use crossterm::event::Event;
use ratatui::buffer::Buffer;

use super::control::{Reach, pane_has_the_keys};
use super::*;
use crate::core::entity::PaneCommand;
use crate::core::usecase::settings;
use crate::core::usecase::{Refusal, notes};
use crate::interface::control::{Command, notation};
use crate::interface::tui::app::Hands;
use crate::interface::tui::event;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

fn open_pane(identifier: &str) -> Request {
    Request::Agent(agent::Request::OpenPane {
        identifier: identifier.into(),
    })
}

fn key(c: char) -> crate::core::entity::PaneCommand {
    crate::core::entity::PaneCommand::Key(crate::core::entity::PaneKey {
        code: crate::core::entity::PaneKeyCode::Char(c),
        ctrl: false,
        alt: false,
        shift: false,
        text: Some(c.to_string()),
    })
}

/// An action that took a pane request out and put another in, as many
/// as there were, is caught and undone: the requests are put back as
/// they were, and a board request it added stays.
#[test]
fn undo_catches_a_pane_request_swapped_for_another() {
    let mut app = App::new(&Config::default());
    let board = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
    app.outbox.requests = [open_pane("ENG-1")].into();
    let before = Reach::of(&app);
    app.outbox.requests = [open_pane("ENG-2"), board.clone()].into();
    assert!(before.undo(&mut app));
    assert_eq!(app.outbox.requests, [open_pane("ENG-1"), board]);
}

/// An action that took a key queued for the pane out and put another
/// in is caught and undone: the queue is put back as it was.
#[test]
fn undo_catches_a_key_for_the_pane_swapped_for_another() {
    let mut app = App::new(&Config::default());
    app.outbox.pane = vec![key('a')];
    let before = Reach::of(&app);
    app.outbox.pane = vec![key('b')];
    assert!(before.undo(&mut app));
    assert_eq!(app.outbox.pane, [key('a')]);
}

/// An action that asked herdr to focus an agent's pane, queued the
/// `show` command, docked a cmux agent, or handed the notes to herdr, is
/// caught and undone,
/// though it forgot to ask `refuse_control`; a board request it added
/// stays.
#[test]
fn undo_catches_a_herdr_focus_a_show_command_or_notes_for_herdr() {
    let board = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
    let focus = Request::Agent(agent::Request::Focus {
        pane: "w1:p1".into(),
    });
    let show = Request::Agent(agent::Request::Show(crate::core::entity::Show {
        command: "dock".into(),
        identifier: "ENG-42".into(),
        pane: "w1:p1".into(),
    }));
    let deliver = Request::Notes(notes::Request::Deliver(
        crate::core::entity::Handoff::Focus {
            pane: "w1:p1".into(),
        },
    ));
    let dock = Request::Agent(agent::Request::Dock(crate::core::entity::Dock {
        cmux: crate::core::entity::Cmux {
            program: "cmux".into(),
            names: vec!["claude".into()],
        },
        identifier: "ENG-42".into(),
        surface: "surface:7".into(),
        window: None,
        docked: None,
    }));
    for shown in [focus, show, deliver, dock] {
        let mut app = App::new(&Config::default());
        let before = Reach::of(&app);
        app.outbox.requests = [shown.clone(), board.clone()].into();
        assert!(before.undo(&mut app), "{shown:?}");
        assert_eq!(
            app.outbox.requests,
            std::slice::from_ref(&board),
            "{shown:?}"
        );
    }
}

/// An action that reached nothing of the pane has nothing undone.
#[test]
fn undo_leaves_an_action_that_reached_nothing_of_the_pane() {
    let mut app = App::new(&Config::default());
    let board = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
    app.outbox.requests = [open_pane("ENG-1")].into();
    app.outbox.pane = vec![key('a')];
    let before = Reach::of(&app);
    app.outbox.requests.push_back(board.clone());
    assert!(!before.undo(&mut app));
    assert_eq!(app.outbox.requests, [open_pane("ENG-1"), board]);
    assert_eq!(app.outbox.pane, [key('a')]);
}

#[test]
fn a_frame_reads_as_text_with_wide_characters_whole() {
    let mut buffer = Buffer::empty(Rect::new(0, 0, 10, 2));
    buffer.set_string(0, 0, "天気 ok", ratatui::style::Style::default());
    buffer.set_string(0, 1, "row two", ratatui::style::Style::default());
    assert_eq!(text_of(&buffer, None), ["天気 ok", "row two"]);
}

#[test]
fn a_browser_or_herdr_hand_off_is_external() {
    let open = Request::Issue(issue::Request::OpenInBrowser("https://x".into()));
    assert_eq!(
        external(&open),
        Some((
            "would open https://x in a browser".into(),
            "Opened in browser"
        ))
    );
    let launch = Request::Agent(agent::Request::Launch(crate::core::entity::Launch {
        starter: crate::core::entity::Starter::Command("run".into()),
        issue_id: "i1".into(),
        identifier: "ENG-42".into(),
        title: "t".into(),
        url: String::new(),
        branch: String::new(),
        prompt: String::new(),
        notes: 0,
        agent: None,
    }));
    assert_eq!(
        external(&launch),
        Some((
            "would hand ENG-42 off with `run`".into(),
            "Hand-off held: nobody is at the desktop"
        ))
    );
    let status = Request::Issue(issue::Request::Detail {
        issue_id: "i".into(),
    });
    assert_eq!(external(&status), None);
}

#[tokio::test]
async fn a_held_hand_off_is_no_longer_under_way() {
    let mut app = App::new(&crate::config::Config::default());
    app.outbox.requests.clear();
    app.handing_off = Some(("i1".into(), Hands::Keyboard));
    app.request(Request::Agent(agent::Request::Launch(
        crate::core::entity::Launch {
            starter: crate::core::entity::Starter::Command("run".into()),
            issue_id: "i1".into(),
            identifier: "ENG-42".into(),
            title: "t".into(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
            agent: None,
        },
    )));
    let origin = Origin {
        workspace: "/repo".into(),
        cwd: "/repo".into(),
        pid: 1,
        herdr_pane: None,
    };
    let client = LinearClient::with_header("unused".into());
    let mut runtime = Runtime::new(app, client, "/nonexistent/config.toml".into(), origin, None);
    runtime.hold_external();
    runtime.send_queued(Instant::now());
    assert!(runtime.app.handing_off.is_none());
    assert_eq!(runtime.held, ["would hand ENG-42 off with `run`"]);
}

/// A headless instance holds a hand-off in linear-tui's own terminal as
/// it holds a command's: nothing starts, the hand-off is no longer under
/// way, and the answer says nobody is at the desktop.
#[tokio::test]
async fn a_headless_instance_holds_an_embedded_hand_off() {
    let mut app = App::new(&crate::config::Config::default());
    app.outbox.requests.clear();
    app.handing_off = Some(("i1".into(), Hands::Keyboard));
    app.request(Request::Agent(agent::Request::Launch(
        crate::core::entity::Launch {
            starter: Starter::Embedded(Box::new(crate::core::entity::Embedded {
                repository: "/r/acme-app".into(),
                worktree: crate::core::entity::WorktreePlan::None,
                setup: None,
                organization: None,
            })),
            issue_id: "i1".into(),
            identifier: "ENG-42".into(),
            title: "t".into(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
            agent: None,
        },
    )));
    let mut runtime = runtime_on(app);
    runtime.hold_external();
    runtime.send_queued(Instant::now());
    assert!(runtime.app.handing_off.is_none());
    assert_eq!(
        runtime.held,
        ["would start the agent on ENG-42 in linear-tui's own terminal"]
    );
    assert!(runtime.receive());
    assert_eq!(
        runtime.app.view.status_message.as_deref(),
        Some("Hand-off held: nobody is at the desktop")
    );
}

/// A headless instance holds a cmux hand-off as it holds an embedded
/// one: no workspace opens, and the answer says nobody is at the
/// desktop.
#[tokio::test]
async fn a_headless_instance_holds_a_cmux_hand_off() {
    let mut app = App::new(&crate::config::Config::default());
    app.outbox.requests.clear();
    app.handing_off = Some(("i1".into(), Hands::Keyboard));
    app.request(Request::Agent(agent::Request::Launch(
        crate::core::entity::Launch {
            starter: Starter::Cmux(Box::new(crate::core::entity::CmuxLaunch {
                cmux: crate::core::entity::Cmux {
                    program: "cmux".into(),
                    names: vec!["claude".into()],
                },
                checkout: crate::core::entity::Embedded {
                    repository: "/r/acme-app".into(),
                    worktree: crate::core::entity::WorktreePlan::None,
                    setup: None,
                    organization: None,
                },
                opened: None,
            })),
            issue_id: "i1".into(),
            identifier: "ENG-42".into(),
            title: "t".into(),
            url: String::new(),
            branch: String::new(),
            prompt: String::new(),
            notes: 0,
            agent: None,
        },
    )));
    let mut runtime = runtime_on(app);
    runtime.hold_external();
    runtime.send_queued(Instant::now());
    assert!(runtime.app.handing_off.is_none());
    assert_eq!(runtime.held, ["would open a cmux workspace for ENG-42"]);
    assert!(runtime.receive());
    assert_eq!(
        runtime.app.view.status_message.as_deref(),
        Some("Hand-off held: nobody is at the desktop")
    );
}

/// Once a setting is saved, the main loop reads config.toml back and
/// the app takes it on: the change shows without a restart.
#[tokio::test]
async fn a_saved_setting_is_read_back_and_applied() {
    let dir = std::env::temp_dir().join(format!("linear-tui-runtime-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, "[ui]\ntheme = \"ocean\"\nsidebar_width = 40\n").unwrap();

    let mut app = App::new(&Config::default());
    app.outbox.requests.clear();
    let origin = Origin {
        workspace: "/repo".into(),
        cwd: "/repo".into(),
        pid: 1,
        herdr_pane: None,
    };
    let client = LinearClient::with_header("unused".into());
    let mut runtime = Runtime::new(app, client, path, origin, None);
    runtime
        .tx
        .send(Message::SettingsChanged(Default::default()))
        .unwrap();
    assert!(runtime.receive());

    let ocean = crate::config::Theme::from_name(crate::config::ThemeName::Ocean);
    assert_eq!(runtime.app.theme, ocean);
    assert_eq!(runtime.app.view.sidebar.width, 40);
    assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
}

/// A runtime in a scratch directory whose config.toml says `text`, its
/// watch on cmux started by a stub that lists `agents` and counts its
/// starts (and which cmux each was for).
fn runtime_watching_cmux(
    name: &str,
    text: &str,
    agents: Vec<crate::core::entity::AgentLink>,
) -> (
    Runtime,
    PathBuf,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    let dir = std::env::temp_dir().join(format!(
        "linear-tui-runtime-cmux-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    let mut app = App::new(&Config::default());
    app.outbox.requests.clear();
    app.directory = Some(crate::interface::tui::app::Directory {
        workspace: dir.clone(),
        cwd: dir.clone(),
    });
    let origin = Origin {
        workspace: dir.clone(),
        cwd: dir.clone(),
        pid: 1,
        herdr_pane: None,
    };
    let client = LinearClient::with_header("unused".into());
    let mut runtime = Runtime::new(app, client, path.clone(), origin, None);
    let started = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&started);
    runtime.start_cmux = Box::new(move |cmux| {
        seen.lock().unwrap().push(cmux.program.clone());
        let agents = agents.clone();
        CmuxWatch::from_lister(move || Ok(agents.clone()))
    });
    (runtime, path, started)
}

/// The config read back.
fn read_back(runtime: &mut Runtime) {
    runtime
        .tx
        .send(Message::SettingsChanged(Default::default()))
        .unwrap();
    assert!(runtime.receive());
}

/// Settle until `cond` holds of the app, or fail after a while.
fn settle_for(runtime: &mut Runtime, what: &str, cond: impl Fn(&App) -> bool) {
    let started = Instant::now();
    while !cond(&runtime.app) {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        runtime.settle(false, Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The watch on cmux starts once the terminal becomes cmux, starts again
/// when the cmux program changes, and its answers mark the rows; once
/// the terminal leaves cmux, it stops and its agents are cleared.
#[tokio::test]
async fn the_cmux_watch_follows_the_settings() {
    let agent = crate::core::entity::AgentLink {
        pane: "surface:7".into(),
        workspace: None,
        workspace_label: None,
        agent: "claude".into(),
        status: crate::core::entity::AgentStatus::Unknown,
        cwd: None,
        issue: Some("ENG-42".into()),
        source: crate::core::entity::AgentSource::Cmux,
        window: Some("window:1".into()),
    };
    let (mut runtime, path, started) = runtime_watching_cmux("follows", "", vec![agent]);
    assert!(runtime.cmux.is_none());
    std::fs::write(
        &path,
        "[agent]\nterminal = \"cmux\"\ncmux = \"/nowhere/cmux\"\n",
    )
    .unwrap();
    read_back(&mut runtime);
    assert_eq!(*started.lock().unwrap(), ["/nowhere/cmux"]);
    settle_for(&mut runtime, "the cmux agent marking its row", |app| {
        app.agent_for("ENG-42").is_some()
    });
    std::fs::write(
        &path,
        "[agent]\nterminal = \"cmux\"\ncmux = \"/elsewhere/cmux\"\n",
    )
    .unwrap();
    read_back(&mut runtime);
    assert_eq!(
        *started.lock().unwrap(),
        ["/nowhere/cmux", "/elsewhere/cmux"]
    );
    read_back(&mut runtime);
    assert_eq!(
        started.lock().unwrap().len(),
        2,
        "unchanged settings keep the watch"
    );
    std::fs::write(&path, "[agent]\nterminal = \"embedded\"\n").unwrap();
    read_back(&mut runtime);
    assert!(runtime.cmux.is_none());
    assert!(runtime.app.agent_for("ENG-42").is_none());
}

/// A listing that starts failing says so once in the status bar.
#[tokio::test]
async fn a_failing_cmux_listing_shows_once() {
    let (mut runtime, path, _) = runtime_watching_cmux("failing", "", Vec::new());
    runtime.start_cmux =
        Box::new(|_| CmuxWatch::from_lister(|| anyhow::bail!("cmux did not answer: no socket")));
    std::fs::write(&path, "[agent]\nterminal = \"cmux\"\n").unwrap();
    read_back(&mut runtime);
    settle_for(&mut runtime, "the failure said", |app| {
        app.view.status_message.as_deref()
            == Some("The agents in cmux could not be listed: cmux did not answer: no socket")
    });
}

/// A new session lists the agents with its own command.
#[tokio::test]
async fn a_new_session_lists_the_agents_with_its_own_command() {
    let origin = Origin {
        workspace: std::env::temp_dir(),
        cwd: std::env::temp_dir(),
        pid: 1,
        herdr_pane: None,
    };
    let client = || LinearClient::with_header("unused".into());
    let mut runtime = Runtime::new(
        App::new(&Config::default()),
        client(),
        "/nonexistent/config.toml".into(),
        origin,
        None,
    );
    assert!(runtime.listed.is_none());

    let mut app = App::new(&Config::default());
    app.agents_command = Some("echo []".into());
    runtime.restart(app, client());
    assert!(runtime.listed.is_some());
}

/// The watch on the agents command starts again when the custom agent's
/// command changes, since the command it runs is told that command's
/// program. The agents command here names the last program it is told.
#[cfg(unix)]
#[tokio::test]
async fn a_changed_custom_agent_command_restarts_the_agents_watch() {
    let path = std::env::temp_dir().join(format!(
        "linear-tui-runtime-custom-{}.toml",
        std::process::id()
    ));
    let agents = "agents = \"printf '{\\\"version\\\":1,\\\"agents\\\":[{\\\"pane\\\":\\\"p\\\",\\\"agent\\\":\\\"%s\\\",\\\"status\\\":\\\"working\\\"}]}' \\\"${LINEAR_TUI_AGENT_COMMANDS##* }\\\"\"\n";
    std::fs::write(&path, format!("[agent]\n{agents}")).unwrap();
    let origin = Origin {
        workspace: std::env::temp_dir(),
        cwd: std::env::temp_dir(),
        pid: 1,
        herdr_pane: None,
    };
    let mut app = App::new(&Config::default());
    // The custom agent's words are read for the directory linear-tui
    // runs in, as every hand-off setting is.
    app.directory = Some(crate::interface::tui::app::Directory {
        workspace: origin.workspace.clone(),
        cwd: origin.cwd.clone(),
    });
    app.agents_command = Some(Config::load_from(&path).unwrap().agent.agents.unwrap());
    let client = LinearClient::with_header("unused".into());
    let mut runtime = Runtime::new(app, client, path.clone(), origin, None);
    assert!(runtime.listed.is_some());

    std::fs::write(
        &path,
        format!("[agent]\n{agents}harness = \"custom\"\nharness_command = \"mine -x\"\n"),
    )
    .unwrap();
    runtime.apply_read_config(true);
    assert_eq!(runtime.app.harness_command(), Some("mine -x"));

    let mut seen = Vec::new();
    for _ in 0..300 {
        if let Some(watch) = &mut runtime.listed
            && let Some(agents) = watch.poll()
        {
            seen = agents.into_iter().map(|a| a.agent).collect();
            if seen == ["mine"] {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let _ = std::fs::remove_file(&path);
    assert_eq!(seen, ["mine"], "the watch was not restarted");
}

/// An app in the organisation `acme`, which the stub hosts run for.
#[cfg(all(unix, feature = "agent-terminal"))]
fn app_in_acme() -> App {
    let mut app = App::new(&Config::default());
    app.store.organization =
        Some(serde_json::from_str(r#"{"id":"acme","name":"Acme","urlKey":"acme"}"#).unwrap());
    app
}

/// A runtime for the tests of the host watcher.
#[cfg(all(unix, feature = "agent-terminal"))]
fn watching_runtime() -> Runtime {
    let origin = Origin {
        workspace: std::env::temp_dir(),
        cwd: std::env::temp_dir(),
        pid: 1,
        herdr_pane: None,
    };
    Runtime::new(
        app_in_acme(),
        LinearClient::with_header("unused".into()),
        "/nonexistent/config.toml".into(),
        origin,
        None,
    )
}

/// Settle until `done` holds of the app, or fail at the deadline.
#[cfg(all(unix, feature = "agent-terminal"))]
async fn settle_until(runtime: &mut Runtime, what: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + crate::infra::agent_host::support::PATIENCE;
    while !done(&runtime.app) {
        assert!(Instant::now() < deadline, "{what} did not happen");
        runtime.settle(false, Instant::now());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The runtime feeds the watcher's hosts to the app.
#[cfg(all(unix, feature = "agent-terminal"))]
#[tokio::test]
async fn hosted_agents_reach_the_rows() {
    let running = crate::infra::agent_host::support::start("rows", "cat");
    let mut runtime = watching_runtime();
    runtime.watch_hosts(running.state_dir());
    settle_until(&mut runtime, "the host reaching the app", |app| {
        app.hosted_on("ENG-42").is_some()
    })
    .await;
}

/// A workspace switch keeps the hosted agents.
#[cfg(all(unix, feature = "agent-terminal"))]
#[tokio::test]
async fn a_workspace_switch_keeps_the_hosted_agents() {
    let running = crate::infra::agent_host::support::start("keeps", "cat");
    let mut runtime = watching_runtime();
    runtime.watch_hosts(running.state_dir());
    settle_until(&mut runtime, "the host reaching the app", |app| {
        app.hosted_on("ENG-42").is_some()
    })
    .await;
    runtime.restart(app_in_acme(), LinearClient::with_header("unused".into()));
    assert!(runtime.app.hosted_on("ENG-42").is_some());
}

/// Wait for the runtime to receive an answer to what it sent.
async fn answered(runtime: &mut Runtime) {
    for _ in 0..200 {
        if runtime.receive() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no answer came");
}

/// A file changed by hand is read again on request: the change shows,
/// and the next change saved is judged against the new reading.
#[tokio::test]
async fn a_file_changed_by_hand_is_read_again_and_written_against() {
    let dir = std::env::temp_dir().join(format!("linear-tui-runtime-read-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, "[ui]\ntheme = \"ocean\"\n").unwrap();

    let mut app = App::new(&Config::load_from(&path).unwrap());
    app.settings = crate::infra::settings::read(&path).unwrap();
    app.outbox.requests.clear();
    let origin = Origin {
        workspace: "/repo".into(),
        cwd: "/repo".into(),
        pid: 1,
        herdr_pane: None,
    };
    let client = LinearClient::with_header("unused".into());
    let mut runtime = Runtime::new(app, client, path.clone(), origin, None);

    std::fs::write(&path, "[ui]\ntheme = \"ocean\"\nsidebar_width = 40\n").unwrap();
    runtime.app.request(settings::Request::Read);
    runtime.send_queued(Instant::now());
    answered(&mut runtime).await;
    assert_eq!(
        runtime.app.settings,
        crate::infra::settings::read(&path).unwrap()
    );
    assert_eq!(runtime.app.view.sidebar.width, 40);

    let change = settings::change(&runtime.app.settings, "ui.theme", Some("light")).unwrap();
    runtime.app.request(settings::Request::Write(change));
    runtime.send_queued(Instant::now());
    answered(&mut runtime).await;
    assert_eq!(runtime.app.view.error_popup, None);
    assert_eq!(runtime.app.view.status_message.as_deref(), Some("Saved"));
    let light = crate::config::Theme::from_name(crate::config::ThemeName::Light);
    assert_eq!(runtime.app.theme, light);
}

/// A runtime working on the config file at `path`, its settings as read
/// from it (or none, when `read` is false).
fn on_config(path: &std::path::Path, read: bool) -> Runtime {
    let mut app = App::new(&Config::load_from(path).unwrap());
    if read {
        app.settings = crate::infra::settings::read(path).unwrap();
    }
    app.outbox.requests.clear();
    let origin = Origin {
        workspace: "/repo".into(),
        cwd: "/repo".into(),
        pid: 1,
        herdr_pane: None,
    };
    let client = LinearClient::with_header("unused".into());
    Runtime::new(app, client, path.to_path_buf(), origin, None)
}

/// Send what the app queued and take the answers, until nothing is left
/// to send or to wait for.
async fn settle(runtime: &mut Runtime) {
    for _ in 0..200 {
        runtime.send_queued(Instant::now());
        if runtime.app.outbox.inflight == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        runtime.receive();
    }
    panic!("the settings never settled");
}

fn scratch_config(name: &str, text: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("linear-tui-runtime-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    path
}

/// Two changes asked for before the first is answered both land: the
/// second waits for the first and is judged against what it left.
#[tokio::test]
async fn two_changes_asked_back_to_back_both_land() {
    let path = scratch_config("back-to-back", "[ui]\ntheme = \"ocean\"\nsidebar = true\n");
    let mut runtime = on_config(&path, true);
    runtime.app.nav.screen = crate::interface::tui::app::Screen::Settings;
    // Appearance: theme, sidebar, sidebar width.
    runtime.app.view.settings_section = 1;
    runtime.app.view.settings_row = 1;
    runtime.app.change_setting_under_cursor();
    runtime.app.view.settings_row = 0;
    runtime.app.unset_setting_under_cursor();
    settle(&mut runtime).await;

    assert_eq!(runtime.app.view.error_popup, None);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[ui]\nsidebar = false\n"
    );
    assert_eq!(
        runtime.app.settings,
        crate::infra::settings::read(&path).unwrap()
    );
}

/// Opening the settings and changing a row in one go: the change waits
/// for the file to be read, and the screen ends with the new value.
#[tokio::test]
async fn opening_the_settings_and_changing_a_row_at_once_shows_the_change() {
    let path = scratch_config("open-and-change", "[ui]\ntheme = \"ocean\"\n");
    let mut runtime = on_config(&path, false);
    runtime.app.open_settings();
    runtime.app.view.settings_section = 1;
    runtime.app.view.settings_row = 1;
    runtime.app.change_setting_under_cursor();
    settle(&mut runtime).await;

    assert_eq!(runtime.app.view.error_popup, None);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[ui]\ntheme = \"ocean\"\nsidebar = false\n"
    );
    let row = runtime.app.setting_under_cursor().unwrap();
    assert_eq!(row.value, Some(crate::core::entity::Value::Switch(false)));
}

/// A settings task that panics, or is cancelled, still answers: with
/// the settings refused and why, so nothing waits on it for ever.
#[tokio::test]
async fn a_settings_task_that_dies_answers_refused() {
    let died = tokio::spawn(async { panic!("boom") }).await;
    match settings_answer(died) {
        Message::SettingsRefused(reason) => {
            assert!(reason.contains("settings"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    let pending = tokio::spawn(std::future::pending::<Message>());
    pending.abort();
    match settings_answer(pending.await) {
        Message::SettingsRefused(reason) => assert!(reason.contains("cancelled"), "{reason}"),
        other => panic!("{other:?}"),
    }
    let fine = tokio::spawn(async { Message::SettingsRead(Default::default()) }).await;
    assert!(matches!(settings_answer(fine), Message::SettingsRead(_)));
}

/// A test terminal the runtime can draw on.
fn terminal() -> Terminal<TestBackend> {
    Terminal::new(TestBackend::new(80, 20)).unwrap()
}

#[tokio::test]
async fn an_agents_keys_are_answered_with_the_screen_they_lead_to() {
    let mut app = App::new(&crate::config::Config::default());
    app.outbox.requests.clear();
    app.store.teams =
        vec![serde_json::from_str(r#"{"id":"t","name":"Engineering","key":"ENG"}"#).unwrap()];
    let client = LinearClient::with_header("unused".into());
    let origin = Origin {
        workspace: "/repo".into(),
        cwd: "/repo".into(),
        pid: 1,
        herdr_pane: None,
    };
    let mut runtime = Runtime::new(app, client, "/nonexistent/config.toml".into(), origin, None);
    let (tx, rx) = mpsc::unbounded_channel();
    runtime.accept_control(rx);
    let mut terminal = terminal();

    let (answer, answered) = oneshot::channel();
    tx.send((Command::Press { keys: "?".into() }, answer))
        .unwrap();
    assert!(runtime.serve_control());
    runtime.draw(&mut terminal).unwrap();
    runtime.answer_waiting(Instant::now());
    let reply = answered.await.unwrap();
    let screen = reply.screen.unwrap();
    assert!(screen["overlay"].as_str().unwrap().starts_with("help"));
    assert!(
        screen["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("Help"))
    );

    let (answer, answered) = oneshot::channel();
    tx.send((
        Command::Press {
            keys: "<Nope>".into(),
        },
        answer,
    ))
    .unwrap();
    runtime.serve_control();
    assert!(
        answered
            .await
            .unwrap()
            .error
            .unwrap()
            .contains("unknown key")
    );
}

/// `ENG-42` and `ENG-51` in the team's list, `ENG-42` under the cursor,
/// in the organisation `acme`, in an app that shows panes.
fn app_with_issues() -> App {
    let mut app = App::new(&Config::default());
    app.store.organization =
        Some(serde_json::from_str(r#"{"id":"acme","name":"Acme","urlKey":"acme"}"#).unwrap());
    app.store.teams =
        vec![serde_json::from_str(r#"{"id":"t","name":"Engineering","key":"ENG"}"#).unwrap()];
    app.store.issues[crate::interface::tui::app::IssueSource::Team].items = vec![
        serde_json::from_str(r#"{"id":"i1","identifier":"ENG-42","title":"a","priority":0}"#)
            .unwrap(),
        serde_json::from_str(r#"{"id":"i2","identifier":"ENG-51","title":"b","priority":0}"#)
            .unwrap(),
    ];
    app.panes = true;
    app.outbox.requests.clear();
    app
}

/// A runtime on `app`, with no Linear behind it.
fn runtime_on(app: App) -> Runtime {
    let origin = Origin {
        workspace: std::env::temp_dir(),
        cwd: std::env::temp_dir(),
        pid: 1,
        herdr_pane: None,
    };
    Runtime::new(
        app,
        LinearClient::with_header("unused".into()),
        "/nonexistent/config.toml".into(),
        origin,
        None,
    )
}

/// Press `keys`, one character each, as the terminal would deliver them.
fn press(runtime: &mut Runtime, keys: &str) {
    for c in keys.chars() {
        event::handle(&mut runtime.app, Event::Key(notation::char_key(c)));
    }
    runtime.touch();
}

/// A headless instance has nobody at the desktop to show a pane to: the
/// pane is held, and the status says so.
#[tokio::test]
async fn a_headless_instance_holds_the_pane() {
    let mut runtime = runtime_on(app_with_issues());
    runtime.hold_external();
    runtime.app.set_hosted(vec![Hosted {
        identifier: "ENG-42".into(),
        organization: Some("acme".into()),
        command: vec!["claude".into()],
        cwd: "/work".into(),
        status: crate::core::entity::AgentStatus::Working,
        title: String::new(),
        showable: true,
        launch_failed: None,
    }]);
    press(&mut runtime, "gw");
    runtime.send_queued(Instant::now());
    assert_eq!(runtime.held, ["would open the agent on ENG-42 in a pane"]);
    assert!(runtime.receive());
    assert_eq!(
        runtime.app.view.status_message.as_deref(),
        Some("Pane not opened: nobody is at the desktop")
    );
    assert!(runtime.app.pane.is_none());
}

/// The control channel: only a person at the keyboard reaches an agent's
/// terminal. The pane is set through the app, so no host is needed.
mod control;

/// `g w` in a build without the embedded terminal says what the host
/// commands say there.
#[test]
fn the_refusal_is_worded_as_the_host_commands_word_it() {
    assert_eq!(
        crate::core::usecase::Refusal::NoEmbeddedTerminal.to_string(),
        crate::infra::agent_host::NO_TERMINAL
    );
}

/// Against stub agents on real PTYs: `g w` through the runtime to the
/// agent's terminal on screen, and back.
#[cfg(all(unix, feature = "agent-terminal"))]
mod panes;
