//! `lineup config list / get / set / unset`: lineup's own settings,
//! as the Settings screen (`g s`) shows and changes them. Credentials are
//! `lineup auth`'s and never appear here.

use anyhow::{Result, bail};
use serde_json::{Value as Json, json};

use super::Host;
use super::args::Args;
use super::issue::output;
use crate::core::entity::settings::Origin;
use crate::core::entity::{Key, Kind, Settings, Value};
use crate::core::usecase::settings::{self, Row};
use crate::name::command;

const USAGE: &str = concat!(
    command!(),
    " config <list [--directory <path>] | get <key> | set <key> <value> \
    | unset <key>> [--json]"
);

pub fn run(args: &[String], host: &impl Host) -> Result<String> {
    let Some((command, rest)) = args.split_first() else {
        bail!("Usage: {USAGE}");
    };
    match command.as_str() {
        "list" => list(rest, host),
        "get" => get(rest, host),
        "set" => set(rest, host),
        "unset" => unset(rest, host),
        _ => bail!("Usage: {USAGE}"),
    }
}

/// `config list`: every setting, its value, and whether the value is the
/// default or from config.toml. `--directory` adds that directory's own
/// settings, the entry that applies to it found as the Settings screen finds
/// it. Each team config.toml has an entry for adds its repositories.
///
/// Covers: settings::list, settings::directory_entry
fn list(args: &[String], host: &impl Host) -> Result<String> {
    let usage = concat!(command!(), " config list [--directory <path>] [--json]");
    let args = Args::parse(args, &["json"], &["directory"])?;
    args.positionals::<0>(usage)?;
    let directory = args
        .value("directory")
        .map(|directory| host.settings_directory(directory))
        .transpose()?;
    let settings = host.settings()?;
    let teams = teams_in(&settings);
    let rows = settings::list(&settings, directory.as_deref(), &teams);
    let mut out = String::from("| Key | Value | From |\n| --- | --- | --- |\n");
    for row in &rows {
        out.push_str(&format!(
            "| {} | {} | {} |\n",
            row.key,
            row.value.as_ref().map_or("-".to_string(), cell),
            match row.because {
                Some(because) => format!("{} ({because})", origin_name(row.origin)),
                None => origin_name(row.origin).to_string(),
            }
        ));
    }
    let json = json!({ "settings": rows.iter().map(row_json).collect::<Vec<_>>() });
    Ok(output(&args, out, json))
}

/// `config get`: the value alone, from config.toml or the default; nothing
/// when the setting has none.
///
/// Covers: settings::list
fn get(args: &[String], host: &impl Host) -> Result<String> {
    let args = Args::parse(args, &["json"], &[])?;
    let [key] = args.positionals::<1>(concat!(command!(), " config get <key> [--json]"))?;
    let settings = host.settings()?;
    // The use case judges the key, so a typo or an `auth` key is refused
    // here in the same words as in `set`.
    let key = settings::change(&settings, &filed(key, host, Filing::Read)?, None)?.key;
    let row = row_for(&settings, &key)?;
    let text = row.value.as_ref().map(ToString::to_string);
    let json = json!({ "key": key.to_string(), "value": row.value.as_ref().map(value_json) });
    Ok(output(&args, text.unwrap_or_default(), json))
}

/// `config set`: write one value to config.toml. A directory's key naming
/// a path sets exactly that folder's entry.
///
/// Covers: settings::change, settings::named_entry
fn set(args: &[String], host: &impl Host) -> Result<String> {
    let args = Args::parse(args, &["json"], &[])?;
    let [key, value] =
        args.positionals::<2>(concat!(command!(), " config set <key> <value> [--json]"))?;
    let change = settings::change(
        &host.settings()?,
        &filed(key, host, Filing::Write)?,
        Some(value),
    )?;
    host.write_setting(&change)?;
    let text = match &change.value {
        Some(value) => format!("{} = {value}", change.key),
        None => bail!("a value to set was judged to be none"),
    };
    let json =
        json!({ "key": change.key.to_string(), "value": change.value.as_ref().map(value_json) });
    Ok(output(&args, text, json))
}

/// `config unset`: remove one key from config.toml, so its default applies.
///
/// Covers: settings::change
fn unset(args: &[String], host: &impl Host) -> Result<String> {
    let args = Args::parse(args, &["json"], &[])?;
    let [key] = args.positionals::<1>(concat!(command!(), " config unset <key> [--json]"))?;
    let change = settings::change(&host.settings()?, &filed(key, host, Filing::Write)?, None)?;
    host.write_setting(&change)?;
    let json = json!({ "key": change.key.to_string(), "value": null });
    Ok(output(&args, format!("{} unset", change.key), json))
}

/// Whether a key is filed to be read or to be changed.
#[derive(Clone, Copy, PartialEq)]
enum Filing {
    Read,
    Write,
}

/// `key` as config.toml files it. The directory of a `workspaces.<path>.*`
/// key is resolved as the Settings screen resolves it
/// (`settings::directory_entry`) for a read and for `.`, so a directory
/// named by another spelling (`/Users/me/dev/app`, `.`) or a subfolder of a
/// configured one reads its entry. A change to a path named outright goes
/// to exactly that folder's entry (`settings::named_entry`), never to one
/// above it. Any other key, and one that does not parse, is left to the use
/// case to judge.
fn filed(key: &str, host: &impl Host, filing: Filing) -> Result<String> {
    match Key::parse(key) {
        Some(Key(mut segments))
            if segments.len() == 3 && segments[0] == "workspaces" && segments[1] != "*" =>
        {
            segments[1] = if filing == Filing::Write && segments[1] != "." {
                host.named_directory(&segments[1])?
            } else {
                host.settings_directory(&segments[1])?
            };
            Ok(Key(segments).to_string())
        }
        _ => Ok(key.to_string()),
    }
}

/// The key of each team config.toml has an entry for, once each, in order.
fn teams_in(settings: &Settings) -> Vec<&str> {
    let teams: std::collections::BTreeSet<&str> = settings
        .values
        .keys()
        .filter_map(|key| match key.0.as_slice() {
            [first, team, _] if first == "teams" => Some(team.as_str()),
            _ => None,
        })
        .collect();
    teams.into_iter().collect()
}

/// The row for `key`, a directory's key reading that directory's settings
/// and a team's key that team's.
fn row_for(settings: &Settings, key: &Key) -> Result<Row> {
    let (directory, team) = match key.0.as_slice() {
        [first, directory, _] if first == "workspaces" => (Some(directory.as_str()), None),
        [first, team, _] if first == "teams" => (None, Some(team.as_str())),
        _ => (None, None),
    };
    let teams: Vec<&str> = team.into_iter().collect();
    match settings::list(settings, directory, &teams)
        .into_iter()
        .find(|row| &row.key == key)
    {
        Some(row) => Ok(row),
        None => bail!("{key} is judged a setting but is not listed"),
    }
}

fn origin_name(origin: Origin) -> &'static str {
    match origin {
        Origin::File => "config.toml",
        Origin::Default => "default",
    }
}

/// A value in a table cell: a `|` in it must not end the cell.
fn cell(value: &Value) -> String {
    value.to_string().replace('|', "\\|")
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::Text(text) => json!(text),
        Value::Number(number) => json!(number),
        Value::Switch(on) => json!(on),
        Value::List(items) => json!(items),
    }
}

fn row_json(row: &Row) -> Json {
    let (kind, choices) = match row.definition.kind {
        Kind::Text | Kind::Words => ("text", None),
        Kind::Number { .. } => ("number", None),
        Kind::Switch => ("switch", None),
        Kind::Choice(choices) => ("choice", Some(choices)),
        Kind::KeyPress => ("key", None),
        Kind::Paths => ("paths", None),
        Kind::Program => ("program", None),
    };
    json!({
        "key": row.key.to_string(),
        "value": row.value.as_ref().map(value_json),
        "origin": match row.origin {
            Origin::File => "file",
            Origin::Default => "default",
        },
        "because": row.because,
        "kind": kind,
        "choices": choices,
        "help": row.definition.help,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::core::entity::{AgentLink, Instance, Organization};
    use crate::core::message::Message;
    use crate::core::usecase::Request;
    use crate::core::usecase::settings::Change;
    use crate::interface::cli::Linear;

    struct NoLinear;

    impl Linear for NoLinear {
        async fn execute(&self, _: Request) -> Message {
            unreachable!("the config commands never reach Linear")
        }
    }

    /// A Host whose config.toml is a `Settings` in memory; it records writes.
    struct FakeHost {
        settings: RefCell<Settings>,
        writes: RefCell<Vec<Change>>,
        /// How each directory typed resolves to the key it is filed under;
        /// one not here is filed under the text as typed.
        directories: Vec<(&'static str, &'static str)>,
    }

    impl FakeHost {
        fn with(values: &[(&str, Value)]) -> Self {
            let values = values
                .iter()
                .map(|(key, value)| (Key::parse(key).unwrap(), value.clone()))
                .collect();
            Self {
                settings: RefCell::new(Settings {
                    values,
                    revision: 1,
                }),
                writes: RefCell::default(),
                directories: Vec::new(),
            }
        }
    }

    /// The home directory is `/home/me`, and `.` is `/home/me/dev/storefront`.
    fn storefront(values: &[(&str, Value)]) -> FakeHost {
        FakeHost {
            directories: vec![
                ("/home/me/dev/storefront", "~/dev/storefront"),
                (".", "~/dev/storefront"),
            ],
            ..FakeHost::with(values)
        }
    }

    fn web() -> (&'static str, Value) {
        (
            "workspaces.\"~/dev/storefront\".team",
            Value::Text("WEB".into()),
        )
    }

    impl Host for FakeHost {
        type Linear = NoLinear;

        fn survey(&self, _: bool) -> Result<crate::core::usecase::settings::Survey> {
            unreachable!("no migration here")
        }
        fn migrate(
            &self,
            _: &crate::core::usecase::settings::Survey,
            _: &crate::core::usecase::settings::Plan,
        ) -> Result<()> {
            unreachable!("no migration here")
        }
        fn migrated_from(&self) -> Option<String> {
            None
        }

        async fn linear(&self) -> Result<NoLinear> {
            unreachable!()
        }
        fn workspace_of(&self, _: &Path) -> PathBuf {
            unreachable!()
        }
        fn instances(&self, _: &Path) -> Result<Vec<Instance>> {
            unreachable!()
        }
        fn snapshot_file(&self, _: &Path, _: u32) -> Result<PathBuf> {
            unreachable!()
        }
        fn state_dir(&self) -> Result<PathBuf> {
            unreachable!()
        }
        fn acting_organization(&self) -> Option<Organization> {
            unreachable!()
        }
        fn now(&self) -> u64 {
            unreachable!()
        }
        fn build_settings(&self, _: &Path) -> Result<crate::core::entity::BuildSettings> {
            unreachable!("no build is run here")
        }
        fn panes(&self) -> bool {
            unreachable!("no build is run here")
        }
        async fn agents(&self) -> Result<Vec<AgentLink>> {
            unreachable!()
        }
        async fn hosted(&self) -> Result<Vec<crate::core::entity::Hosted>> {
            unreachable!()
        }
        fn is_dir(&self, _: &Path) -> bool {
            unreachable!()
        }
        async fn agent(
            &self,
            _: crate::core::usecase::agent::Request,
        ) -> Result<crate::core::message::Message> {
            unreachable!()
        }
        fn settings(&self) -> Result<Settings> {
            Ok(self.settings.borrow().clone())
        }
        fn write_setting(&self, change: &Change) -> Result<Settings> {
            self.writes.borrow_mut().push(change.clone());
            let mut settings = self.settings.borrow_mut();
            match &change.value {
                Some(value) => settings.values.insert(change.key.clone(), value.clone()),
                None => settings.values.remove(&change.key),
            };
            settings.revision += 1;
            Ok(settings.clone())
        }
        fn settings_directory(&self, directory: &str) -> Result<String> {
            let resolved = self
                .directories
                .iter()
                .find(|(typed, _)| *typed == directory);
            Ok(resolved.map_or(directory, |(_, key)| key).to_string())
        }
        fn named_directory(&self, directory: &str) -> Result<String> {
            // Named outright: the folder's own spelling, here the one typed
            // or, for an absolute path, the spelling from `~`.
            Ok(match directory {
                "/home/me/dev/storefront" => "~/dev/storefront".to_string(),
                typed => typed.to_string(),
            })
        }
    }

    /// A directory given as an absolute path finds the entry the file
    /// spells from `~`.
    #[test]
    fn list_with_an_absolute_directory_finds_its_entry_spelled_from_home() {
        let host = storefront(&[web()]);
        let out = run(
            &args(&["list", "--directory", "/home/me/dev/storefront"]),
            &host,
        )
        .unwrap();
        assert!(
            out.contains("| workspaces.\"~/dev/storefront\".team | WEB | config.toml |\n"),
            "{out}"
        );
    }

    /// Setting a directory's key by its absolute path changes the entry
    /// already there, says which key it used, and makes no second entry.
    #[test]
    fn set_with_an_absolute_directory_changes_the_existing_entry() {
        let host = storefront(&[web()]);
        let key = "workspaces.\"/home/me/dev/storefront\".team";
        let out = run(&args(&["set", key, "SHOP"]), &host).unwrap();
        assert_eq!(out, "workspaces.\"~/dev/storefront\".team = SHOP");
        let settings = host.settings.borrow();
        assert_eq!(settings.values.len(), 1, "{:?}", settings.values);
        assert_eq!(
            settings.values[&Key::parse(web().0).unwrap()],
            Value::Text("SHOP".into())
        );

        let out = run(&args(&["get", key]), &host).unwrap();
        assert_eq!(out, "SHOP");
        drop(settings);
        let out = run(&args(&["unset", key]), &host).unwrap();
        assert_eq!(out, "workspaces.\"~/dev/storefront\".team unset");
        assert!(host.settings.borrow().values.is_empty());
    }

    /// A key naming a folder's path outright is set and unset in exactly
    /// that folder's entry, never in the entry of a folder above it that
    /// `list` and `get` read from there.
    #[test]
    fn a_named_subfolder_is_written_in_its_own_entry() {
        let mut host = storefront(&[web()]);
        host.directories
            .push(("~/dev/storefront/web", "~/dev/storefront"));
        let key = "workspaces.\"~/dev/storefront/web\".team";
        let out = run(&args(&["get", key]), &host).unwrap();
        assert_eq!(out, "WEB", "a read finds the entry that applies");

        let out = run(&args(&["unset", key]), &host).unwrap();
        assert_eq!(out, "workspaces.\"~/dev/storefront/web\".team unset");
        assert_eq!(
            host.settings.borrow().values[&Key::parse(web().0).unwrap()],
            Value::Text("WEB".into()),
            "the repository's entry is left alone"
        );

        let out = run(&args(&["set", key, "DOCS"]), &host).unwrap();
        assert_eq!(out, "workspaces.\"~/dev/storefront/web\".team = DOCS");
        assert_eq!(host.settings.borrow().values.len(), 2);
    }

    /// `.` is the directory it stands for, never a key named ".".
    #[test]
    fn a_dot_is_the_current_directory() {
        let host = storefront(&[web()]);
        let out = run(&args(&["list", "--directory", "."]), &host).unwrap();
        assert!(
            out.contains("| workspaces.\"~/dev/storefront\".team | WEB | config.toml |\n"),
            "{out}"
        );
        let out = run(&args(&["set", "workspaces.\".\".team", "X"]), &host).unwrap();
        assert_eq!(out, "workspaces.\"~/dev/storefront\".team = X");
        assert!(!out.contains("\".\""));
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn theme(value: &str) -> (&'static str, Value) {
        ("ui.theme", Value::Text(value.into()))
    }

    #[test]
    fn list_prints_each_setting_with_where_its_value_is_from() {
        let host = FakeHost::with(&[theme("light")]);
        let out = run(&args(&["list"]), &host).unwrap();
        assert!(out.starts_with("| Key | Value | From |\n"), "{out}");
        assert!(
            out.contains("| ui.theme | light | config.toml |\n"),
            "{out}"
        );
        assert!(
            out.contains("| ui.items_per_page | 50 | default |\n"),
            "{out}"
        );
        assert!(
            out.contains("| agent.build_command | - | default |\n"),
            "{out}"
        );
        assert!(!out.contains("auth"), "{out}");
        assert!(!out.contains("workspaces"), "{out}");
    }

    #[test]
    fn list_with_a_directory_adds_that_directorys_settings() {
        let host = FakeHost::with(&[]);
        let out = run(&args(&["list", "--directory", "/r"]), &host).unwrap();
        assert!(
            out.contains("| workspaces.\"/r\".team | - | default |\n"),
            "{out}"
        );
    }

    #[test]
    fn get_prints_the_value_alone() {
        let host = FakeHost::with(&[theme("ocean")]);
        assert_eq!(run(&args(&["get", "ui.theme"]), &host).unwrap(), "ocean");
        // A default counts as the value.
        let out = run(&args(&["get", "ui.sidebar"]), &host).unwrap();
        assert_eq!(out, "on");
    }

    #[test]
    fn get_of_an_unset_setting_prints_nothing() {
        let host = FakeHost::with(&[]);
        assert_eq!(
            run(&args(&["get", "agent.build_command"]), &host).unwrap(),
            ""
        );
    }

    #[test]
    fn get_of_an_unknown_key_fails_with_the_refusal() {
        let host = FakeHost::with(&[]);
        let err = run(&args(&["get", "ui.theem"]), &host).unwrap_err();
        assert_eq!(
            err.to_string(),
            "No such setting: ui.theem (see `lineup config list`)"
        );
    }

    #[test]
    fn set_writes_the_change_and_says_so() {
        let host = FakeHost::with(&[]);
        let out = run(&args(&["set", "ui.theme", "light"]), &host).unwrap();
        assert_eq!(out, "ui.theme = light");
        let writes = host.writes.borrow();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].key.to_string(), "ui.theme");
        assert_eq!(writes[0].value, Some(Value::Text("light".into())));
        // Judged against the file as read.
        assert_eq!(writes[0].revision, 1);
    }

    #[test]
    fn set_with_a_bad_value_writes_nothing() {
        let host = FakeHost::with(&[]);
        let err = run(&args(&["set", "ui.theme", "neon"]), &host).unwrap_err();
        assert!(err.to_string().contains("must be one of"), "{err}");
        let err = run(&args(&["set", "ui.items_per_page", "999"]), &host).unwrap_err();
        assert!(err.to_string().contains("must be 1 to 250"), "{err}");
        assert!(host.writes.borrow().is_empty());
    }

    #[test]
    fn unset_removes_the_key() {
        let host = FakeHost::with(&[theme("light")]);
        let out = run(&args(&["unset", "ui.theme"]), &host).unwrap();
        assert_eq!(out, "ui.theme unset");
        let writes = host.writes.borrow();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].value, None);
        assert!(host.settings.borrow().values.is_empty());
    }

    #[test]
    fn an_auth_key_is_refused() {
        let host = FakeHost::with(&[]);
        for command in [
            &["get", "auth.api_key"][..],
            &["set", "auth.api_key", "lin_api_x"],
            &["unset", "auth.api_key"],
        ] {
            let err = run(&args(command), &host).unwrap_err();
            assert_eq!(
                err.to_string(),
                "auth.api_key is not changed here: use `lineup auth`"
            );
        }
        assert!(host.writes.borrow().is_empty());
        let out = run(&args(&["list", "--json"]), &host).unwrap();
        assert!(!out.contains("auth"), "{out}");
    }

    #[test]
    fn list_as_json_carries_the_choices() {
        let host = FakeHost::with(&[theme("light")]);
        let out = run(&args(&["list", "--json"]), &host).unwrap();
        let json: Json = serde_json::from_str(&out).unwrap();
        let rows = json["settings"].as_array().unwrap();
        let find = |key: &str| rows.iter().find(|row| row["key"] == key).unwrap();
        let theme = find("ui.theme");
        assert_eq!(theme["value"], "light");
        assert_eq!(theme["origin"], "file");
        assert_eq!(theme["kind"], "choice");
        assert_eq!(theme["choices"], json!(["default", "light", "ocean"]));
        assert!(theme["help"].as_str().unwrap().contains("colors"));
        assert_eq!(find("agent.build_command")["value"], Json::Null);
        assert_eq!(find("ui.sidebar")["value"], true);
        assert_eq!(find("ui.items_per_page")["value"], 50);
        assert_eq!(find("ui.items_per_page")["choices"], Json::Null);
    }

    /// `config list` says which rule gave an unset terminal its value.
    #[test]
    fn config_list_says_why_the_terminal_is_what_it_is() {
        let host = FakeHost::with(&[]);
        let out = run(&args(&["list"]), &host).unwrap();
        assert!(
            out.contains("| agent.terminal | embedded | default (no build command is set) |\n"),
            "{out}"
        );
        let out = run(&args(&["list", "--json"]), &host).unwrap();
        let json: Json = serde_json::from_str(&out).unwrap();
        let rows = json["settings"].as_array().unwrap();
        let find = |key: &str| rows.iter().find(|row| row["key"] == key).unwrap();
        assert_eq!(find("agent.terminal")["because"], "no build command is set");
        assert_eq!(find("agent.terminal")["origin"], "default");
        assert_eq!(find("ui.theme")["because"], Json::Null);
    }

    /// `config list` shows the repositories of each team config.toml has an
    /// entry for, the value a JSON array.
    #[test]
    fn config_list_shows_each_team_the_file_has() {
        let host = FakeHost::with(&[(
            "teams.ENG.repositories",
            Value::List(vec!["~/dev/acme-app".into(), "~/dev/acme-infra".into()]),
        )]);
        let out = run(&args(&["list"]), &host).unwrap();
        assert!(
            out.contains(
                "| teams.ENG.repositories | ~/dev/acme-app, ~/dev/acme-infra | config.toml |\n"
            ),
            "{out}"
        );
        assert!(!out.contains("teams.WEB"), "{out}");
        let out = run(&args(&["list", "--json"]), &host).unwrap();
        let json: Json = serde_json::from_str(&out).unwrap();
        let rows = json["settings"].as_array().unwrap();
        let row = rows
            .iter()
            .find(|row| row["key"] == "teams.ENG.repositories")
            .unwrap();
        assert_eq!(row["value"], json!(["~/dev/acme-app", "~/dev/acme-infra"]));
        assert_eq!(row["kind"], "paths");
        let out = run(&args(&["get", "teams.ENG.repositories"]), &host).unwrap();
        assert_eq!(out, "~/dev/acme-app, ~/dev/acme-infra");
    }

    /// `config list` shows the cmux program, its default `cmux`, as a
    /// program, in Markdown and in JSON.
    #[test]
    fn config_list_shows_the_cmux_program() {
        let host = FakeHost::with(&[]);
        let out = run(&args(&["list"]), &host).unwrap();
        assert!(out.contains("| agent.cmux | cmux | default |\n"), "{out}");
        let out = run(&args(&["list", "--json"]), &host).unwrap();
        let json: Json = serde_json::from_str(&out).unwrap();
        let rows = json["settings"].as_array().unwrap();
        let row = rows.iter().find(|row| row["key"] == "agent.cmux").unwrap();
        assert_eq!(row["value"], "cmux");
        assert_eq!(row["kind"], "program");
        assert_eq!(row["origin"], "default");
    }

    #[test]
    fn a_command_without_its_arguments_prints_its_usage() {
        let host = FakeHost::with(&[]);
        assert!(run(&args(&[]), &host).is_err());
        let err = run(&args(&["set", "ui.theme"]), &host).unwrap_err();
        assert!(err.to_string().starts_with("Usage: lineup config set"));
    }
}
