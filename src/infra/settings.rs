//! linear-tui's own settings in `config.toml`, read and changed one key at
//! a time, every other byte of the file kept.
//!
//! Credentials (`auth`) are neither read nor written here: `linear-tui auth`
//! writes them through `config::edit_file`.

use std::path::Path;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

use crate::config::{self, Config};
use crate::core::entity::{Key, Kind, Settings, Value, definition};
use crate::core::usecase::settings::Change;

/// The settings in the file at `path`; an absent file is no settings.
/// `revision` is a hash of the file's bytes (0 for an absent file).
///
/// Only keys linear-tui has a setting for are kept. A value whose TOML type
/// does not fit its setting is an error naming the key.
pub fn read(path: &Path) -> Result<Settings> {
    let Some(text) = config::read_file(path)? else {
        return Ok(Settings::default());
    };
    let table: toml::Table = toml::from_str(&text).context("Failed to parse config")?;
    let mut values = std::collections::BTreeMap::new();
    collect(&table, &mut Vec::new(), &mut values)?;
    Ok(Settings {
        values,
        revision: revision(&text),
    })
}

/// Carry out a change. Refused when the file no longer matches
/// `change.revision`. Returns the settings as they now are. Another write
/// under way, from this process or another, is waited for a short while
/// (`config::while_writing`).
///
/// Refused too, with the file untouched, for a key linear-tui has no
/// setting for (credentials among them), a value of the wrong kind, or a
/// file that would no longer parse. A change that leaves the text as it was
/// (unsetting a key the file does not hold) writes nothing, so an absent
/// file stays absent.
pub fn write(path: &Path, change: &Change) -> Result<Settings> {
    let definition =
        definition(&change.key).with_context(|| format!("{} is not a setting", change.key))?;
    config::while_writing(path, || {
        let text = config::read_file(path)?;
        let on_disk = text.as_deref().map_or(0, revision);
        if on_disk != change.revision {
            anyhow::bail!("config.toml changed on disk: reopen Settings");
        }
        let value = change
            .value
            .as_ref()
            .map(|value| to_toml(&change.key, definition.kind, value))
            .transpose()?;
        let original = text.as_deref().unwrap_or_default();
        let edited = config::edit(original, &change.key.0, value)?;
        if edited == original {
            return read(path);
        }
        Config::parse(&edited).context("The change would leave config.toml unreadable")?;
        crate::private_file::write(path, edited.as_bytes())?;
        read(path)
    })
}

/// Gather into `values` every setting under `table`, whose place in the
/// file is `at`.
fn collect(
    table: &toml::Table,
    at: &mut Vec<String>,
    values: &mut std::collections::BTreeMap<Key, Value>,
) -> Result<()> {
    for (name, item) in table {
        at.push(name.clone());
        let key = Key(at.clone());
        match (definition(&key), item) {
            (Some(definition), item) => {
                let value = from_toml(&key, definition.kind, item)?;
                values.insert(key, value);
            }
            (None, toml::Value::Table(inner)) => collect(inner, at, values)?,
            (None, _) => {}
        }
        at.pop();
    }
    Ok(())
}

/// The value `item` holds for the setting `key`, of kind `kind`.
fn from_toml(key: &Key, kind: Kind, item: &toml::Value) -> Result<Value> {
    match (kind, item) {
        (
            Kind::Text | Kind::Words | Kind::Choice(_) | Kind::KeyPress | Kind::Program,
            toml::Value::String(text),
        ) => Ok(Value::Text(text.clone())),
        (Kind::Number { .. }, toml::Value::Integer(number)) => Ok(Value::Number(*number)),
        (Kind::Switch, toml::Value::Boolean(on)) => Ok(Value::Switch(*on)),
        (Kind::Paths, toml::Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                toml::Value::String(path) => Ok(path.clone()),
                _ => anyhow::bail!("{key} in config.toml must be {}", expected(kind)),
            })
            .collect::<Result<_>>()
            .map(Value::List),
        (kind, _) => anyhow::bail!("{key} in config.toml must be {}", expected(kind)),
    }
}

/// How `value` is written for a setting of kind `kind`: a switch as a
/// boolean, a number as an integer, text and choices as strings, a list as
/// an array of strings.
fn to_toml(key: &Key, kind: Kind, value: &Value) -> Result<toml_edit::Value> {
    match (kind, value) {
        (
            Kind::Text | Kind::Words | Kind::Choice(_) | Kind::KeyPress | Kind::Program,
            Value::Text(text),
        ) => Ok(text.as_str().into()),
        (Kind::Number { .. }, Value::Number(number)) => Ok((*number).into()),
        (Kind::Switch, Value::Switch(on)) => Ok((*on).into()),
        (Kind::Paths, Value::List(items)) => Ok(toml_edit::Value::Array(
            items.iter().map(String::as_str).collect(),
        )),
        (kind, _) => anyhow::bail!("{key} must be {}", expected(kind)),
    }
}

fn expected(kind: Kind) -> &'static str {
    match kind {
        Kind::Text | Kind::Words | Kind::Choice(_) | Kind::KeyPress | Kind::Program => "a string",
        Kind::Number { .. } => "a whole number",
        Kind::Switch => "true or false",
        Kind::Paths => "a list of paths",
    }
}

/// A hash of the file's bytes: the first eight bytes of its SHA-256.
fn revision(text: &str) -> u64 {
    let digest = Sha256::digest(text.as_bytes());
    u64::from_be_bytes(
        digest[..8]
            .try_into()
            .expect("a SHA-256 digest is 32 bytes"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::entity::DEFINITIONS;
    use std::fs;
    use std::path::PathBuf;

    /// A config file path inside a fresh temporary directory. The file itself
    /// does not exist yet.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("linear-tui-settings-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("config.toml")
    }

    fn key(text: &str) -> Key {
        Key::parse(text).unwrap()
    }

    fn change(key_text: &str, value: Option<Value>, revision: u64) -> Change {
        Change {
            key: key(key_text),
            value,
            revision,
        }
    }

    #[test]
    fn an_absent_file_reads_as_no_settings() {
        let settings = read(&scratch("absent")).unwrap();
        assert!(settings.values.is_empty());
        assert_eq!(settings.revision, 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_write_to_an_absent_file_creates_it_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let path = scratch("create");
        write(
            &path,
            &change("ui.theme", Some(Value::Text("light".into())), 0),
        )
        .unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[ui]\ntheme = \"light\"\n"
        );
    }

    #[test]
    fn a_write_is_refused_when_the_file_changed_since_it_was_read() {
        let path = scratch("stale");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[ui]\ntheme = \"ocean\"\n").unwrap();
        let settings = read(&path).unwrap();
        fs::write(&path, "[ui]\ntheme = \"default\"\n").unwrap();
        let error = write(
            &path,
            &change(
                "ui.theme",
                Some(Value::Text("light".into())),
                settings.revision,
            ),
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "config.toml changed on disk: reopen Settings"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[ui]\ntheme = \"default\"\n"
        );
    }

    #[test]
    fn a_write_returns_the_settings_as_they_now_are() {
        let path = scratch("returns");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[ui]\nsidebar_width = 30\n").unwrap();
        let before = read(&path).unwrap();
        let after = write(
            &path,
            &change("ui.sidebar", Some(Value::Switch(false)), before.revision),
        )
        .unwrap();
        assert_eq!(after.values[&key("ui.sidebar")], Value::Switch(false));
        assert_eq!(after.values[&key("ui.sidebar_width")], Value::Number(30));
        assert_ne!(after.revision, before.revision);
        assert_eq!(after, read(&path).unwrap());
    }

    #[test]
    fn auth_keys_are_not_read() {
        let path = scratch("auth");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "[auth]\napi_key = \"secret\"\n[ui]\ntheme = \"light\"\n",
        )
        .unwrap();
        let settings = read(&path).unwrap();
        assert!(settings.values.keys().all(|k| k.0[0] != "auth"));
        assert_eq!(settings.values.len(), 1);
    }

    /// A value whose TOML type does not fit its setting is an error naming
    /// the key, not a value quietly left out.
    #[test]
    fn a_value_of_the_wrong_type_is_an_error_naming_the_key() {
        let path = scratch("wrong-type");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[ui]\nsidebar = \"yes\"\n").unwrap();
        let error = read(&path).unwrap_err();
        assert_eq!(
            error.to_string(),
            "ui.sidebar in config.toml must be true or false"
        );
    }

    /// Unsetting a key removes it from the file and keeps the rest.
    #[test]
    fn unsetting_removes_the_key_and_keeps_the_rest() {
        let path = scratch("unset");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let before =
            "# mine\n[auth]\napi_key = \"k\"\n\n[ui]\ntheme = \"ocean\"\nsidebar_width = 30\n";
        fs::write(&path, before).unwrap();
        let revision = read(&path).unwrap().revision;
        write(&path, &change("ui.theme", None, revision)).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            before.replace("theme = \"ocean\"\n", "")
        );
    }

    /// Unsetting a key keeps the comment beside its value, as a line of its
    /// own where the key's line was (`usecase::settings::change`).
    #[test]
    fn unsetting_keeps_the_comment_beside_the_value() {
        let path = scratch("unset-beside");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[ui]\ntheme = \"ocean\" # calm\nsidebar = true\n").unwrap();
        let revision = read(&path).unwrap().revision;
        write(&path, &change("ui.theme", None, revision)).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[ui]\n# calm\nsidebar = true\n"
        );
    }

    /// Writes from two tasks of one process take turns: a write waits while
    /// another (here, `linear-tui auth`'s kind) holds config.toml, so the
    /// two never interleave their read, check, and write.
    #[test]
    fn a_write_waits_for_another_under_way() {
        let path = scratch("turns");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[ui]\ntheme = \"ocean\"\n").unwrap();
        let revision = read(&path).unwrap().revision;

        let other = {
            let path = path.clone();
            let (held, is_held) = std::sync::mpsc::channel();
            let (release, released) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                config::while_writing(&path, || {
                    held.send(()).unwrap();
                    let _ = released.recv();
                    Ok(())
                })
                .unwrap();
            });
            is_held.recv().unwrap();
            release
        };
        let writer = {
            let path = path.clone();
            std::thread::spawn(move || {
                write(
                    &path,
                    &change("ui.sidebar", Some(Value::Switch(false)), revision),
                )
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!writer.is_finished(), "the write did not wait its turn");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[ui]\ntheme = \"ocean\"\n"
        );
        drop(other);
        writer.join().unwrap().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[ui]\ntheme = \"ocean\"\nsidebar = false\n"
        );
    }

    /// A change that leaves the text as it was writes nothing: an absent
    /// file stays absent, and a file is not rewritten.
    #[cfg(unix)]
    #[test]
    fn a_change_that_changes_nothing_writes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let path = scratch("no-op");
        let settings = write(&path, &change("ui.theme", None, 0)).unwrap();
        assert!(!path.exists(), "an absent file stays absent");
        assert_eq!(settings, Settings::default());

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[ui]\nsidebar = true\n").unwrap();
        // A write would leave the file owner-only.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let revision = read(&path).unwrap().revision;
        let settings = write(&path, &change("ui.theme", None, revision)).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644, "the file was rewritten");
        assert_eq!(settings, read(&path).unwrap());
    }

    /// Credentials never go through here.
    #[test]
    fn a_write_to_an_auth_key_is_refused() {
        let path = scratch("auth-write");
        let error = write(
            &path,
            &change("auth.api_key", Some(Value::Text("k".into())), 0),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "auth.api_key is not a setting");
        assert!(!path.exists());
    }

    /// Every setting, written with a value of its kind, reads back as that
    /// value.
    #[test]
    fn every_definition_round_trips_through_write_and_read() {
        let path = scratch("round-trip");
        let mut revision = 0;
        for definition in DEFINITIONS {
            let key = Key(definition
                .path
                .iter()
                .map(|segment| match *segment {
                    "*" if definition.path[0] == "teams" => "ENG".to_string(),
                    "*" => "~/dev/my.app".to_string(),
                    segment => segment.to_string(),
                })
                .collect());
            let value = match definition.kind {
                Kind::Paths => Value::List(vec!["~/a".into(), "/b".into()]),
                Kind::Text | Kind::Words => Value::Text("some text".into()),
                Kind::Number { max, .. } => Value::Number(max),
                Kind::Switch => Value::Switch(false),
                Kind::Choice(choices) => Value::Text(choices[1].into()),
                Kind::KeyPress => Value::Text("ctrl+]".into()),
                Kind::Program => Value::Text("~/bin/cmux".into()),
            };
            let settings = write(
                &path,
                &Change {
                    key: key.clone(),
                    value: Some(value.clone()),
                    revision,
                },
            )
            .unwrap();
            assert_eq!(settings.values.get(&key), Some(&value), "{key}");
            revision = settings.revision;
        }
        assert_eq!(read(&path).unwrap().values.len(), DEFINITIONS.len());
    }

    /// A list is written as a TOML array of strings and reads back as the
    /// same list, in order.
    #[test]
    fn a_list_round_trips_as_a_toml_array() {
        let path = scratch("list");
        let key = Key::parse("teams.ENG.repositories").unwrap();
        let value = Value::List(vec!["~/dev/acme-app".into(), "/srv/x".into()]);
        let settings = write(
            &path,
            &Change {
                key: key.clone(),
                value: Some(value.clone()),
                revision: 0,
            },
        )
        .unwrap();
        assert_eq!(settings.values.get(&key), Some(&value));
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("repositories = [\"~/dev/acme-app\", \"/srv/x\"]"),
            "{text}"
        );
        assert_eq!(read(&path).unwrap().values.get(&key), Some(&value));
    }

    /// A string where a list belongs is an error naming the key.
    #[test]
    fn a_string_where_a_list_belongs_is_an_error_naming_the_key() {
        let path = scratch("list-wrong-type");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[teams.ENG]\nrepositories = \"~/dev/acme-app\"\n").unwrap();
        let error = read(&path).unwrap_err();
        assert_eq!(
            error.to_string(),
            "teams.ENG.repositories in config.toml must be a list of paths"
        );
    }

    /// A `Words` value is written as a TOML string and reads back as text.
    #[test]
    fn a_words_value_round_trips_as_a_toml_string() {
        let path = scratch("words");
        let key = Key::parse("agent.harness_command").unwrap();
        let value = Value::Text("my-agent --flag".into());
        let settings = write(
            &path,
            &Change {
                key: key.clone(),
                value: Some(value.clone()),
                revision: 0,
            },
        )
        .unwrap();
        assert_eq!(settings.values.get(&key), Some(&value));
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("harness_command = \"my-agent --flag\""),
            "{text}"
        );
    }
}
