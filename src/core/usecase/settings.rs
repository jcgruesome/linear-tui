//! lineup's own settings: seeing them all, and changing one.
//!
//! [`list`] shows every setting with its value and where the value is from;
//! [`change`] judges one new value and answers the [`Change`] to write;
//! [`directory_entry`] says which directory's settings apply to a folder,
//! and [`named_entry`] which one a change naming a folder's path goes to.
//! Reading and writing config.toml is `infra::settings`'s.
//!
//! Lineup was linear-tui. [`must_migrate`] keeps it from starting beside
//! linear-tui's settings without a word, and [`migrate`] plans the one-time
//! copy of them, which `infra::migrate` surveys for and carries out.

use std::path::{Path, PathBuf};

use super::Refusal;
use crate::core::entity::settings::Origin;
use crate::core::entity::{
    DEFINITIONS, Definition, Key, Kind, PaneKey, Section, Settings, Value, definition,
    is_full_path, is_program, is_team_key, plain_words,
};
use crate::name::old::{COMMAND as OLD, ENV_PREFIX as OLD_ENV_PREFIX};

/// What the settings use cases ask of the disk.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Read the file as it is now: the settings screen asks on opening, so
    /// an edit made elsewhere is what the next change is judged against.
    Read,
    Write(Change),
}

/// One key, its new value (`None` removes it from the file), and the
/// reading of the file the change was judged against.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub key: Key,
    pub value: Option<Value>,
    pub revision: u64,
}

/// A setting as shown: its definition, its value, and where the value is from.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: Key,
    pub definition: &'static Definition,
    pub value: Option<Value>,
    pub origin: Origin,
    /// Why a value the file does not set is what it is, when a rule rather
    /// than a fixed default gives it (where agents start).
    pub because: Option<&'static str>,
}

/// **See every setting**, with its value and where that value is from.
///
/// Every setting is listed in the order the settings screen shows them:
/// General, Appearance, Agents. A setting the file sets shows that value,
/// from the file; one it does not set shows its default, or no value when
/// it has none. With a directory, that directory's own settings follow,
/// keyed by its path; without one they are left out. With teams, each
/// team's repositories follow the directory's rows, keyed by the team's key,
/// in the order the teams are given; without teams no team's row is listed.
/// Where agents start (`agent.terminal`), when the file does not set it,
/// follows a rule rather than a default, and the row says which: the
/// build command when one is set (under `[agent]`, or with a directory,
/// that directory's own), "because a build command is set"; else
/// lineup's own terminal, "because no build command is set". No
/// other row gives a reason. Credentials (`auth`) are never listed, even when the file holds some.
pub fn list(settings: &Settings, directory: Option<&str>, teams: &[&str]) -> Vec<Row> {
    DEFINITIONS
        .iter()
        .flat_map(|definition| {
            let places: Vec<&str> = match definition.section {
                Section::Directory => directory.into_iter().collect(),
                Section::Teams => teams.to_vec(),
                _ => vec![""],
            };
            places.into_iter().map(move |place| {
                let key = Key(definition
                    .path
                    .iter()
                    .map(|segment| match *segment {
                        "*" => place.to_string(),
                        segment => segment.to_string(),
                    })
                    .collect());
                let (value, origin, because) = match settings.values.get(&key) {
                    Some(value) => (Some(value.clone()), Origin::File, None),
                    None if definition.path == ["agent", "terminal"] => {
                        let (terminal, because) = unset_terminal(settings, directory);
                        (
                            Some(Value::Text(terminal.to_string())),
                            Origin::Default,
                            Some(because),
                        )
                    }
                    None => (default_value(definition), Origin::Default, None),
                };
                Row {
                    key,
                    definition,
                    value,
                    origin,
                    because,
                }
            })
        })
        .collect()
}

/// Where agents start when the file does not say, and why: the build
/// command when one is set under `[agent]` or for `directory`, else
/// lineup's own terminal. A blank command counts as none, as config
/// reads it.
fn unset_terminal(settings: &Settings, directory: Option<&str>) -> (&'static str, &'static str) {
    let set = |key: Key| matches!(settings.values.get(&key), Some(Value::Text(text)) if !text.trim().is_empty());
    let general = set(Key(vec!["agent".into(), "build_command".into()]));
    let here = directory.is_some_and(|directory| {
        set(Key(vec![
            "workspaces".into(),
            directory.to_string(),
            "build_command".into(),
        ]))
    });
    if general || here {
        ("command", "a build command is set")
    } else {
        ("embedded", "no build command is set")
    }
}

/// The definition's default as a value. Every default satisfies its own kind
/// (checked in `entity::settings`), so one that does not is a bug.
fn default_value(definition: &Definition) -> Option<Value> {
    let default = definition.default?;
    let name = definition.path.join(".");
    Some(match definition.kind {
        Kind::Text | Kind::Words | Kind::Choice(_) | Kind::KeyPress | Kind::Program => {
            Value::Text(default.to_string())
        }
        Kind::Paths => Value::List(default.split(',').map(|p| p.trim().to_string()).collect()),
        Kind::Number { .. } => Value::Number(
            default
                .parse()
                .unwrap_or_else(|_| panic!("the default of {name} is not a number")),
        ),
        Kind::Switch => Value::Switch(match default {
            "on" => true,
            "off" => false,
            _ => panic!("the default of {name} is not on or off"),
        }),
    })
}

/// **Change a setting**: give one a new value, or unset it.
///
/// A key that does not parse or that lineup has no setting for is
/// refused, and so is a directory placeholder (`*`) used as if it were a
/// path. A key under `auth` is refused too: credentials are changed with
/// `lineup auth`. Text is kept as typed, trimmed, and text that is empty
/// after trimming is refused: unset it instead. A number must be a whole
/// number inside its range, and the refusal names the range. A custom
/// agent command (`Words`) is text too, but only plain words separated by
/// spaces: a quote, an escape, or any shell syntax is refused, and the
/// refusal points to a wrapper script. A switch takes
/// `on`, `off`, `true`, or `false`. A choice must be one of its choices, in
/// lower case, and the refusal lists them. A key takes a key with Ctrl or Alt,
/// or a function key, and is kept in one spelling (`Ctrl+]` is kept as
/// `ctrl+]`); a value that does not read as one is refused. A list of paths
/// (a team's repositories) is typed separated by commas: it is split on
/// them, each path trimmed, and kept in the order typed. A list with
/// nothing in it is refused (unset it instead), and so is an empty path
/// between two commas, or a path that is neither full nor from `~/`. A
/// team's key (the `ENG` of `teams.ENG.repositories`) is upper-case letters
/// and digits, as Linear's are; any other is refused, naming the key. A
/// program (the cmux program, `agent.cmux`) is a name found on `PATH` or a
/// full path: empty is refused (unset it instead); with no `/`, it must be
/// one plain word not starting with `-` (else "a program is a name found
/// on PATH, or a full path"); with a `/`, it must be a full path or start
/// with `~/`, and hold no control character. `agent.cmux` exists only
/// under `[agent]`: the cmux program belongs to the machine, not to a
/// repository. No value unsets the setting,
/// whatever its kind. Nothing is clamped or guessed: a value that does not fit
/// is refused as typed.
///
/// Only the setting's own line of config.toml changes, and no comment is
/// lost. Unsetting removes the line; a comment beside the value stays where
/// the line was, as a comment line of its own, and the comments above it and
/// everywhere else stay as written. A new value keeps the comment beside the
/// old one.
///
/// The change carries the reading of the file it was judged against, so a
/// file edited in the meantime is noticed when it is written. On the
/// Settings screen, a change asked for while another is being written waits
/// its turn, and is judged and written once that one is done; switching
/// workspace or quitting waits until every change asked for is written, so
/// none is dropped. Two programs changing config.toml at once (the screen
/// and `lineup config`, or two lineups) take turns, so neither loses
/// the other's change; a change that cannot take its turn within a couple
/// of seconds fails, saying so, and writes nothing.
pub fn change(settings: &Settings, key: &str, value: Option<&str>) -> Result<Change, Refusal> {
    let no_such = || Refusal::NoSuchSetting(key.to_string());
    let parsed = Key::parse(key).ok_or_else(no_such)?;
    if parsed.0.first().is_some_and(|segment| segment == "auth") {
        return Err(Refusal::NotASetting(key.to_string()));
    }
    if parsed.0.iter().any(|segment| segment == "*") {
        return Err(no_such());
    }
    let definition = definition(&parsed).ok_or_else(no_such)?;
    if definition.section == Section::Teams && !is_team_key(&parsed.0[1]) {
        return Err(Refusal::BadValue {
            key: parsed.to_string(),
            reason: "a team key is upper-case letters and digits, as in ENG".to_string(),
        });
    }
    let value = value
        .map(|text| {
            parse_value(definition.kind, text).map_err(|reason| Refusal::BadValue {
                key: parsed.to_string(),
                reason,
            })
        })
        .transpose()?;
    Ok(Change {
        key: parsed,
        value,
        revision: settings.revision,
    })
}

/// The value `text` stands for in `kind`, or why it does not.
fn parse_value(kind: Kind, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match kind {
        Kind::Text if text.is_empty() => Err("is empty: unset it instead".to_string()),
        Kind::Text => Ok(Value::Text(text.to_string())),
        Kind::Words if text.is_empty() => Err("is empty: unset it instead".to_string()),
        Kind::Words => match plain_words(text) {
            Ok(_) => Ok(Value::Text(text.to_string())),
            Err(_) => Err("may only hold plain words separated by spaces; put an argument with a space or a quote in a wrapper script; the command may not start with -".to_string()),
        },
        Kind::Number { min, max } => text
            .parse::<i64>()
            .ok()
            .filter(|number| (min..=max).contains(number))
            .map(Value::Number)
            .ok_or_else(|| format!("must be {min} to {max}")),
        Kind::Switch => match text {
            "on" | "true" => Ok(Value::Switch(true)),
            "off" | "false" => Ok(Value::Switch(false)),
            _ => Err("must be on, off, true or false".to_string()),
        },
        Kind::Choice(choices) if choices.contains(&text) => Ok(Value::Text(text.to_string())),
        Kind::Choice(choices) => Err(format!("must be one of {}", choices.join(", "))),
        Kind::KeyPress => PaneKey::leave_key(text).map(|key| Value::Text(key.spelling())),
        Kind::Program => is_program(text)
            .map(|()| Value::Text(text.to_string()))
            .map_err(str::to_string),
        Kind::Paths => {
            let paths: Vec<&str> = text.split(',').map(str::trim).collect();
            if paths.iter().all(|path| path.is_empty()) {
                return Err("is empty: unset it instead".to_string());
            }
            if paths.iter().any(|path| path.is_empty()) {
                return Err("has an empty path between two commas".to_string());
            }
            if !paths.iter().all(|path| is_full_path(path)) {
                return Err("each path must be a full path or start with ~/".to_string());
            }
            Ok(Value::List(paths.into_iter().map(str::to_string).collect()))
        }
    }
}

/// A `[workspaces."<path>"]` entry of config.toml: the path as the file
/// spells it, and the folder it names on disk, resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct DirectoryEntry<'a> {
    pub spelled: &'a str,
    pub folder: PathBuf,
}

/// **Find a folder's directory settings**: which `[workspaces."<path>"]`
/// entry applies to lineup run in `folder`, of the repository
/// `repository` (the folder itself outside git).
///
/// The folder's own entry wins. Else the entry of the nearest folder above
/// it applies, looking no higher than the repository's root: an entry for a
/// folder that holds the repository, such as `~/dev`, never applies inside
/// it. So from `~/dev/app/web/src`, `~/dev/app/web` wins over `~/dev/app`,
/// the root. The entry that applies applies whole, and alone: a setting it
/// leaves out is not taken from an entry further up, but from `[agent]` or
/// the default as for a folder with no entry. So from `~/dev/app/docs/x`,
/// with entries for `~/dev/app` (a team) and `~/dev/app/docs` (no team),
/// `~/dev/app/docs` applies and there is no team. A folder outside the
/// repository it is said to belong to (a subfolder of a git worktree kept
/// outside the main checkout) looks at its own entry, then the
/// repository's: an entry for the worktree's top folder does not apply in
/// its subfolders. With no entry that applies, the
/// answer is none, and a setting changed there is filed under a new entry
/// for the repository's root. The Settings screen, `lineup config`, and
/// the directory's commands all resolve a folder this way, so a subfolder
/// reaches the same entry from each. This is how a folder is read, and how
/// a change is filed when no path is named (the screen's "This directory",
/// `.` on the command line); a path named outright is [`named_entry`]'s.
pub fn directory_entry<'a>(
    entries: &[DirectoryEntry<'a>],
    repository: &Path,
    folder: &Path,
) -> Option<&'a str> {
    let entry = |at: &Path| {
        entries
            .iter()
            .find(|entry| entry.folder == at)
            .map(|entry| entry.spelled)
    };
    if !folder.starts_with(repository) {
        return entry(folder).or_else(|| entry(repository));
    }
    folder
        .ancestors()
        .take_while(|at| at.starts_with(repository))
        .find_map(entry)
}

/// **Name a folder's directory settings**: the entry a change goes to when
/// the key names the folder's path outright
/// (`lineup config set 'workspaces."~/dev/app/web".team' WEB`).
///
/// It is exactly that folder's own entry, whatever applies to the folder
/// when it is read: an entry of a folder above it is never set or unset in
/// its place. With no entry of its own, a value set there makes one, and
/// unsetting it changes nothing, as for any key the file does not hold.
pub fn named_entry<'a>(entries: &[DirectoryEntry<'a>], folder: &Path) -> Option<&'a str> {
    entries
        .iter()
        .find(|entry| entry.folder == folder)
        .map(|entry| entry.spelled)
}

/// What is on disk where linear-tui and Lineup keep their files, as the
/// start check and `lineup migrate` see it. The start check looks only at
/// the settings, so `views`, `running` and `commands` are left empty for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Survey {
    /// linear-tui's config folder.
    pub old_config: PathBuf,
    /// Whether it holds a `config.toml`.
    pub old_has_config: bool,
    /// Whether it holds a `tokens.json`, the browser sign-ins.
    pub old_has_tokens: bool,
    /// linear-tui's state folder.
    pub old_state: PathBuf,
    /// The remembered views under it, relative to it
    /// (`workspaces/<name>-<hash>/<pid>.json`).
    pub views: Vec<PathBuf>,
    /// Lineup's config folder.
    pub new_config: PathBuf,
    /// Lineup's state folder.
    pub new_state: PathBuf,
    /// Whether Lineup's config folder holds settings: a `config.toml`, a
    /// `tokens.json`, or the record of a migration. A folder holding only a
    /// log, which every start writes, holds none.
    pub new_settled: bool,
    /// Whether Lineup already remembers views of its own.
    pub new_has_views: bool,
    /// What of linear-tui still runs.
    pub running: Vec<Running>,
    /// The commands linear-tui's config.toml sets, by key
    /// (`agent.handoff`, `workspaces."~/app".setup`), with their values.
    pub commands: Vec<(String, String)>,
}

/// Something of linear-tui's that still runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Running {
    /// An instance, by its pid.
    Instance(u32),
    /// A host, by its issue.
    Host(String),
}

/// Which of Lineup's folders a copy goes into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    Config,
    State,
}

/// One file of linear-tui's, and where in Lineup's folders it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct FileCopy {
    pub from: PathBuf,
    pub root: Root,
    /// Relative to the root.
    pub to: PathBuf,
}

/// The migration to carry out: the copies, in order, then the record.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub copies: Vec<FileCopy>,
    /// What `migrated-from`, in Lineup's config folder, says; written last.
    pub record: String,
    /// The settings whose commands still name linear-tui or its variables.
    pub mentions: Vec<String>,
    /// Whether linear-tui's remembered views were left, Lineup having its own.
    pub views_kept: bool,
}

/// The name of the record a migration leaves in Lineup's config folder.
pub const RECORD: &str = "migrated-from";

/// **Start only once linear-tui's settings are dealt with.**
///
/// When linear-tui's config folder holds settings (a `config.toml` or a
/// `tokens.json`) and Lineup's holds none, Lineup refuses to start, naming
/// both folders and the two ways on: `lineup migrate` to copy them, or
/// `lineup migrate --fresh` to start without them. linear-tui's folders are
/// never read in their place. Once Lineup has settings of its own, or a
/// record of a migration, linear-tui's are not looked at. With nothing of
/// linear-tui's, Lineup starts as a fresh install.
pub fn must_migrate(survey: &Survey) -> Option<Refusal> {
    let old = survey.old_has_config || survey.old_has_tokens;
    (old && !survey.new_settled).then(|| Refusal::MigrateFirst {
        old: survey.old_config.display().to_string(),
        new: survey.new_config.display().to_string(),
    })
}

/// **Copy linear-tui's settings to Lineup** (`lineup migrate`).
///
/// Refused while a linear-tui instance or an agent it hosts still runs,
/// naming it: a copy taken under it could be half written, and its agents
/// would be out of Lineup's sight. Refused when Lineup already has settings:
/// nothing is merged or overwritten. Refused, unless `fresh`, when
/// linear-tui has no settings to copy. Otherwise the plan copies
/// `config.toml` and `tokens.json` byte for byte into Lineup's config
/// folder, and each remembered view into its state folder, unless Lineup
/// remembers views of its own, when linear-tui's are left. Logs, locks,
/// sockets, control files, build files and herdr's files are never
/// copied. `fresh` copies nothing. Either way the record says where the
/// settings came from and when. The settings whose commands name
/// `linear-tui` or a `LINEAR_TUI_` variable are listed, not rewritten:
/// those variables are set for one more release.
pub fn migrate(survey: &Survey, fresh: bool, now: u64) -> Result<Plan, Refusal> {
    match survey.running.first() {
        Some(Running::Instance(pid)) => return Err(Refusal::OldInstanceRunning(*pid)),
        Some(Running::Host(issue)) => return Err(Refusal::OldHostRunning(issue.clone())),
        None => {}
    }
    if survey.new_settled {
        return Err(Refusal::AlreadyMigrated(
            survey.new_config.display().to_string(),
        ));
    }
    let when = crate::core::entity::timestamp::format_timestamp(now);
    if fresh {
        return Ok(Plan {
            copies: Vec::new(),
            record: format!(
                "Started without {OLD}'s settings ({}), {when}.\n",
                survey.old_config.display()
            ),
            mentions: Vec::new(),
            views_kept: false,
        });
    }
    if !survey.old_has_config && !survey.old_has_tokens {
        return Err(Refusal::NothingToMigrate(
            survey.old_config.display().to_string(),
        ));
    }
    let mut copies = Vec::new();
    for (has, file) in [
        (survey.old_has_config, "config.toml"),
        (survey.old_has_tokens, "tokens.json"),
    ] {
        if has {
            copies.push(FileCopy {
                from: survey.old_config.join(file),
                root: Root::Config,
                to: PathBuf::from(file),
            });
        }
    }
    let views_kept = survey.new_has_views && !survey.views.is_empty();
    if !survey.new_has_views {
        copies.extend(survey.views.iter().map(|view| FileCopy {
            from: survey.old_state.join(view),
            root: Root::State,
            to: view.clone(),
        }));
    }
    let mentions = survey
        .commands
        .iter()
        .filter(|(_, value)| value.contains(OLD_ENV_PREFIX) || names_linear_tui(value))
        .map(|(key, _)| key.clone())
        .collect();
    Ok(Plan {
        copies,
        record: format!(
            "Copied from {OLD}, {when}:\nconfig  {}\nstate   {}\n",
            survey.old_config.display(),
            survey.old_state.display()
        ),
        mentions,
        views_kept,
    })
}

/// Whether a command runs `linear-tui`: the word alone, not inside a path
/// such as `~/linear-tui-recipes`.
fn names_linear_tui(command: &str) -> bool {
    command
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '"' | '\''))
        .any(|word| word == OLD || word.strip_suffix(OLD).is_some_and(|dir| dir.ends_with('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// linear-tui's settings, Lineup's folders empty.
    fn upgrading() -> Survey {
        Survey {
            old_config: PathBuf::from("/c/linear-tui"),
            old_has_config: true,
            old_has_tokens: true,
            old_state: PathBuf::from("/s/linear-tui"),
            views: vec![PathBuf::from("workspaces/app-1/42.json")],
            new_config: PathBuf::from("/c/lineup"),
            new_state: PathBuf::from("/s/lineup"),
            ..Survey::default()
        }
    }

    /// linear-tui's settings with none of Lineup's stop the start, naming
    /// both folders and both ways on.
    #[test]
    fn linear_tuis_settings_alone_stop_the_start() {
        let refusal = must_migrate(&upgrading()).unwrap().to_string();
        assert_eq!(
            refusal,
            "Found linear-tui's settings in /c/linear-tui. Run \"lineup migrate\" to copy \
             them to /c/lineup (nothing is moved or deleted), or \"lineup migrate --fresh\" \
             to start without them."
        );
        let tokens_only = Survey {
            old_has_config: false,
            ..upgrading()
        };
        assert!(must_migrate(&tokens_only).is_some());
    }

    /// Once Lineup has settings, or a record of a migration, linear-tui's
    /// are not looked at; with none of linear-tui's, Lineup starts fresh.
    #[test]
    fn lineups_own_settings_or_none_of_linear_tuis_let_it_start() {
        let settled = Survey {
            new_settled: true,
            ..upgrading()
        };
        assert_eq!(must_migrate(&settled), None);
        let fresh = Survey {
            old_has_config: false,
            old_has_tokens: false,
            ..upgrading()
        };
        assert_eq!(must_migrate(&fresh), None);
    }

    /// A migration is refused while a linear-tui instance or a host of its
    /// own runs, naming it.
    #[test]
    fn a_migration_waits_for_linear_tui_to_stop() {
        let open = Survey {
            running: vec![Running::Instance(48213)],
            ..upgrading()
        };
        assert_eq!(
            migrate(&open, false, 0).unwrap_err().to_string(),
            "linear-tui is still running (pid 48213); quit it first"
        );
        let hosting = Survey {
            running: vec![Running::Host("ENG-42".into())],
            ..upgrading()
        };
        assert_eq!(
            migrate(&hosting, true, 0).unwrap_err().to_string(),
            "ENG-42 has an agent hosted by linear-tui; let it finish or run \
             \"linear-tui agent stop ENG-42\""
        );
    }

    /// A migration never overwrites settings Lineup has.
    #[test]
    fn a_migration_never_overwrites_lineups_settings() {
        let settled = Survey {
            new_settled: true,
            ..upgrading()
        };
        assert_eq!(
            migrate(&settled, false, 0).unwrap_err().to_string(),
            "Lineup already has settings in /c/lineup; nothing was copied."
        );
        assert!(migrate(&settled, true, 0).is_err());
    }

    /// With nothing of linear-tui's, a copy is refused, but starting
    /// fresh is not.
    #[test]
    fn nothing_to_copy_is_refused_unless_starting_fresh() {
        let nothing = Survey {
            old_has_config: false,
            old_has_tokens: false,
            ..upgrading()
        };
        assert!(matches!(
            migrate(&nothing, false, 0),
            Err(Refusal::NothingToMigrate(_))
        ));
        assert!(migrate(&nothing, true, 0).is_ok());
    }

    /// The settings, the sign-ins and the remembered views are copied, in
    /// that order, and the record says where from and when.
    #[test]
    fn a_migration_copies_settings_sign_ins_and_views() {
        let plan = migrate(&upgrading(), false, 1_796_774_400).unwrap();
        let copies: Vec<_> = plan
            .copies
            .iter()
            .map(|c| (c.from.clone(), c.root, c.to.clone()))
            .collect();
        assert_eq!(
            copies,
            [
                (
                    PathBuf::from("/c/linear-tui/config.toml"),
                    Root::Config,
                    PathBuf::from("config.toml")
                ),
                (
                    PathBuf::from("/c/linear-tui/tokens.json"),
                    Root::Config,
                    PathBuf::from("tokens.json")
                ),
                (
                    PathBuf::from("/s/linear-tui/workspaces/app-1/42.json"),
                    Root::State,
                    PathBuf::from("workspaces/app-1/42.json")
                ),
            ]
        );
        assert_eq!(
            plan.record,
            "Copied from linear-tui, 2026-12-09T00:00:00Z:\nconfig  /c/linear-tui\n\
             state   /s/linear-tui\n"
        );
        assert!(!plan.views_kept);
    }

    /// Views Lineup remembers already are kept, and linear-tui's left.
    #[test]
    fn lineups_own_views_are_kept() {
        let plan = migrate(
            &Survey {
                new_has_views: true,
                ..upgrading()
            },
            false,
            0,
        )
        .unwrap();
        assert!(plan.copies.iter().all(|c| c.root == Root::Config));
        assert!(plan.views_kept);
    }

    /// Starting fresh copies nothing and records that.
    #[test]
    fn starting_fresh_copies_nothing() {
        let plan = migrate(&upgrading(), true, 1_796_774_400).unwrap();
        assert!(plan.copies.is_empty());
        assert_eq!(
            plan.record,
            "Started without linear-tui's settings (/c/linear-tui), 2026-12-09T00:00:00Z.\n"
        );
    }

    /// The commands that run linear-tui or read its variables are named,
    /// not rewritten; a path that merely contains the name is not.
    #[test]
    fn commands_naming_linear_tui_are_listed() {
        let survey = Survey {
            commands: vec![
                (
                    "agent.handoff".into(),
                    "~/bin/cmux.sh \"$LINEAR_TUI_ISSUE\"".into(),
                ),
                ("agent.show".into(), "linear-tui tui open x".into()),
                (
                    "agent.agents".into(),
                    "/usr/local/bin/linear-tui context".into(),
                ),
                ("agent.setup".into(), "~/linear-tui-recipes/setup.sh".into()),
                ("workspaces.\"~/app\".setup".into(), "make".into()),
            ],
            ..upgrading()
        };
        let plan = migrate(&survey, false, 0).unwrap();
        assert_eq!(
            plan.mentions,
            ["agent.handoff", "agent.show", "agent.agents"]
        );
    }

    fn key(text: &str) -> Key {
        Key::parse(text).unwrap()
    }

    /// Settings as a file holding `values` would read.
    fn file_with(values: &[(&str, Value)]) -> Settings {
        Settings {
            values: values.iter().map(|(k, v)| (key(k), v.clone())).collect(),
            revision: 1,
        }
    }

    /// Every setting is listed in the order the screen shows them.
    #[test]
    fn every_setting_is_listed_in_screen_order() {
        let rows = list(&Settings::default(), None, &[]);
        let paths: Vec<_> = rows.iter().map(|r| r.key.to_string()).collect();
        let wanted: Vec<_> = DEFINITIONS
            .iter()
            .filter(|d| !matches!(d.section, Section::Directory | Section::Teams))
            .map(|d| d.path.join("."))
            .collect();
        assert_eq!(paths, wanted);
        let sections: Vec<_> = rows.iter().map(|r| r.definition.section).collect();
        assert_eq!(sections.first(), Some(&Section::General));
        assert_eq!(sections.last(), Some(&Section::Agents));
    }

    /// A setting the file sets shows that value, from the file.
    #[test]
    fn a_setting_the_file_sets_shows_its_value_from_the_file() {
        let settings = file_with(&[("ui.theme", Value::Text("ocean".into()))]);
        let rows = list(&settings, None, &[]);
        let row = rows.iter().find(|r| r.key == key("ui.theme")).unwrap();
        assert_eq!(row.value, Some(Value::Text("ocean".into())));
        assert_eq!(row.origin, Origin::File);
    }

    /// A setting the file does not set shows its default, or no value when
    /// it has none.
    #[test]
    fn a_setting_the_file_leaves_out_shows_its_default() {
        let rows = list(&Settings::default(), None, &[]);
        let width = rows
            .iter()
            .find(|r| r.key == key("ui.sidebar_width"))
            .unwrap();
        assert_eq!(width.value, Some(Value::Number(26)));
        assert_eq!(width.origin, Origin::Default);
        let sidebar = rows.iter().find(|r| r.key == key("ui.sidebar")).unwrap();
        assert_eq!(sidebar.value, Some(Value::Switch(true)));
        let team = rows
            .iter()
            .find(|r| r.key == key("ui.default_team"))
            .unwrap();
        assert_eq!(team.value, None);
        assert_eq!(team.origin, Origin::Default);
    }

    /// With a directory, its twelve settings follow, keyed by its path.
    #[test]
    fn a_directorys_settings_follow_when_one_is_given() {
        let settings = file_with(&[(r#"workspaces."/r".team"#, Value::Text("ENG".into()))]);
        let rows = list(&settings, Some("/r"), &[]);
        let general = list(&settings, None, &[]).len();
        assert_eq!(rows.len(), general + 12);
        let keys: Vec<_> = rows[general..].iter().map(|r| r.key.to_string()).collect();
        assert_eq!(
            keys,
            [
                r#"workspaces."/r".team"#,
                r#"workspaces."/r".build_command"#,
                r#"workspaces."/r".agents"#,
                r#"workspaces."/r".show"#,
                r#"workspaces."/r".harness"#,
                r#"workspaces."/r".harness_command"#,
                r#"workspaces."/r".harness_profile"#,
                r#"workspaces."/r".terminal"#,
                r#"workspaces."/r".worktree"#,
                r#"workspaces."/r".worktree_dir"#,
                r#"workspaces."/r".worktree_command"#,
                r#"workspaces."/r".setup"#,
            ]
        );
        assert_eq!(rows[general].value, Some(Value::Text("ENG".into())));
        assert_eq!(rows[general].origin, Origin::File);
        assert_eq!(rows[general + 1].origin, Origin::Default);
    }

    /// Without a directory, the directory settings are left out.
    #[test]
    fn without_a_directory_its_settings_are_left_out() {
        let rows = list(&Settings::default(), None, &[]);
        assert!(
            rows.iter()
                .all(|r| r.definition.section != Section::Directory)
        );
        assert_eq!(rows.len(), 20);
    }

    /// Credentials are never listed, even when the file holds some.
    #[test]
    fn credentials_are_never_listed() {
        let settings = file_with(&[("auth.api_key", Value::Text("secret".into()))]);
        let rows = list(&settings, Some("/r"), &[]);
        assert!(rows.iter().all(|r| r.key.0[0] != "auth"));
        assert_eq!(
            rows.len(),
            list(&Settings::default(), Some("/r"), &[]).len()
        );
    }

    /// A custom command may hold only plain words: a quote is refused, and the
    /// refusal points to a wrapper script.
    #[test]
    fn a_custom_command_with_a_quote_is_refused() {
        let refusal = change(
            &Settings::default(),
            "agent.harness_command",
            Some(r#"a "b""#),
        )
        .unwrap_err();
        assert!(refusal.to_string().contains("wrapper script"), "{refusal}");
    }

    /// Plain words are kept as typed, trimmed.
    #[test]
    fn a_custom_command_of_plain_words_is_kept() {
        let change = change(
            &Settings::default(),
            "agent.harness_command",
            Some("  my-agent --flag  "),
        )
        .unwrap();
        assert_eq!(change.value, Some(Value::Text("my-agent --flag".into())));
    }

    /// A command that starts with a dash would be read as an option by the
    /// recipes' `command -v`, so it is refused.
    #[test]
    fn a_custom_command_that_starts_with_a_dash_is_refused() {
        let refusal =
            change(&Settings::default(), "agent.harness_command", Some("-v x")).unwrap_err();
        assert!(
            refusal.to_string().contains("may not start with -"),
            "{refusal}"
        );
    }

    /// An agent off the list is refused, and the refusal names the ten choices.
    #[test]
    fn an_agent_off_the_list_is_refused() {
        let refusal = change(&Settings::default(), "agent.harness", Some("aider")).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "agent.harness: must be one of claude, codex, gemini, pi, opencode, copilot, goose, qwen, droid, custom"
        );
    }

    /// A key that does not parse or has no setting is refused.
    #[test]
    fn an_unknown_key_is_refused() {
        for text in ["ui.theem", "ui.", "nonsense", "ui.theme.extra"] {
            let refusal = change(&Settings::default(), text, Some("x")).unwrap_err();
            assert_eq!(
                refusal.to_string(),
                format!("No such setting: {text} (see `lineup config list`)"),
            );
        }
    }

    /// The directory placeholder is not a path: a key naming it is refused.
    #[test]
    fn the_directory_placeholder_is_not_a_directory() {
        let refusal = change(&Settings::default(), "workspaces.*.team", Some("ENG")).unwrap_err();
        assert_eq!(
            refusal,
            Refusal::NoSuchSetting("workspaces.*.team".to_string())
        );
    }

    /// A key under auth is refused, and points to the auth command.
    #[test]
    fn a_credential_is_changed_with_auth_not_here() {
        let refusal = change(&Settings::default(), "auth.api_key", Some("x")).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "auth.api_key is not changed here: use `lineup auth`"
        );
    }

    /// Text is kept as typed, trimmed.
    #[test]
    fn text_is_kept_as_typed_but_trimmed() {
        let change = change(
            &Settings::default(),
            "agent.build_command",
            Some("  Run Me  "),
        )
        .unwrap();
        assert_eq!(change.value, Some(Value::Text("Run Me".into())));
    }

    /// Text that is empty after trimming is refused.
    #[test]
    fn empty_text_is_refused() {
        let refusal = change(&Settings::default(), "agent.build_command", Some("   ")).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "agent.build_command: is empty: unset it instead"
        );
    }

    /// A number outside its range is refused, and the reason names the range.
    #[test]
    fn a_number_outside_its_range_is_refused_with_the_range() {
        let refusal = change(&Settings::default(), "ui.sidebar_width", Some("3")).unwrap_err();
        assert_eq!(refusal.to_string(), "ui.sidebar_width: must be 18 to 48");
    }

    /// A page of no issues is refused: the page size runs from 1 to
    /// Linear's largest page.
    #[test]
    fn a_page_of_no_issues_is_refused() {
        let refusal = change(&Settings::default(), "ui.items_per_page", Some("0")).unwrap_err();
        assert_eq!(refusal.to_string(), "ui.items_per_page: must be 1 to 250");
    }

    /// A number must parse; one that does not is refused with the range.
    #[test]
    fn a_number_that_does_not_parse_is_refused() {
        let refusal = change(&Settings::default(), "ui.sidebar_width", Some("wide")).unwrap_err();
        assert_eq!(refusal.to_string(), "ui.sidebar_width: must be 18 to 48");
        let ok = change(&Settings::default(), "ui.sidebar_width", Some(" 30 ")).unwrap();
        assert_eq!(ok.value, Some(Value::Number(30)));
    }

    /// A switch takes on, off, true, and false, and nothing else.
    #[test]
    fn a_switch_takes_on_off_true_and_false() {
        for (text, wanted) in [
            ("on", true),
            ("true", true),
            ("off", false),
            ("false", false),
        ] {
            let change = change(&Settings::default(), "ui.sidebar", Some(text)).unwrap();
            assert_eq!(change.value, Some(Value::Switch(wanted)), "{text}");
        }
        let refusal = change(&Settings::default(), "ui.sidebar", Some("yes")).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "ui.sidebar: must be on, off, true or false"
        );
    }

    /// A choice must be one of its choices, in lower case, and the reason
    /// lists them.
    #[test]
    fn a_choice_must_be_one_of_its_choices() {
        let ok = change(&Settings::default(), "ui.theme", Some("ocean")).unwrap();
        assert_eq!(ok.value, Some(Value::Text("ocean".into())));
        for text in ["Ocean", "neon"] {
            let refusal = change(&Settings::default(), "ui.theme", Some(text)).unwrap_err();
            assert_eq!(
                refusal.to_string(),
                "ui.theme: must be one of default, light, ocean",
                "{text}"
            );
        }
    }

    /// No value unsets the setting, whatever its kind.
    #[test]
    fn no_value_unsets_whatever_the_kind() {
        for text in [
            "agent.build_command",
            "ui.sidebar_width",
            "ui.sidebar",
            "ui.theme",
        ] {
            let change = change(&Settings::default(), text, None).unwrap();
            assert_eq!(change.value, None, "{text}");
        }
    }

    /// Nothing is clamped: an out-of-range number is refused, not pulled in.
    #[test]
    fn nothing_is_clamped_or_guessed() {
        for text in ["17", "49", "-1", "26.5"] {
            assert!(
                change(&Settings::default(), "ui.sidebar_width", Some(text)).is_err(),
                "{text}"
            );
        }
        assert!(change(&Settings::default(), "ui.theme", Some("lite")).is_err());
    }

    /// A change carries the reading of the file it was judged against.
    #[test]
    fn a_change_carries_the_reading_it_was_judged_against() {
        let settings = Settings {
            revision: 7,
            ..Settings::default()
        };
        let change = change(&settings, "ui.theme", Some("light")).unwrap();
        assert_eq!(
            change,
            Change {
                key: Key::parse("ui.theme").unwrap(),
                value: Some(Value::Text("light".into())),
                revision: 7
            }
        );
    }

    /// Entries for `/r` (a repository's root), `/r/web` (a folder inside
    /// it), and `/dev` (a folder that holds it), spelled as written.
    fn entries() -> Vec<DirectoryEntry<'static>> {
        [("~/r", "/r"), ("/r/web", "/r/web"), ("~/dev", "/dev")]
            .into_iter()
            .map(|(spelled, folder)| DirectoryEntry {
                spelled,
                folder: PathBuf::from(folder),
            })
            .collect()
    }

    /// A folder's own entry wins over the repository's.
    #[test]
    fn a_folders_own_entry_wins() {
        let found = directory_entry(&entries(), Path::new("/r"), Path::new("/r/web"));
        assert_eq!(found, Some("/r/web"));
        let found = directory_entry(&entries(), Path::new("/r"), Path::new("/r"));
        assert_eq!(found, Some("~/r"));
    }

    /// Else the nearest folder above it with an entry applies.
    #[test]
    fn the_nearest_folder_above_with_an_entry_applies() {
        let found = directory_entry(&entries(), Path::new("/r"), Path::new("/r/web/src/app"));
        assert_eq!(found, Some("/r/web"));
        let found = directory_entry(&entries(), Path::new("/r"), Path::new("/r/docs"));
        assert_eq!(found, Some("~/r"), "the root is the nearest above /r/docs");
    }

    /// Nothing above the repository's root applies inside it.
    #[test]
    fn an_entry_above_the_repository_never_applies_inside_it() {
        let found = directory_entry(&entries(), Path::new("/dev/app"), Path::new("/dev/app/x"));
        assert_eq!(found, None);
    }

    /// A folder outside its repository looks at its own entry, then the
    /// repository's.
    #[test]
    fn a_folder_outside_its_repository_looks_at_its_own_then_the_repositorys() {
        let found = directory_entry(&entries(), Path::new("/r"), Path::new("/elsewhere"));
        assert_eq!(found, Some("~/r"));
        let found = directory_entry(&entries(), Path::new("/x"), Path::new("/r/web"));
        assert_eq!(found, Some("/r/web"));
    }

    /// With no entry that applies, the answer is none.
    #[test]
    fn no_entry_applies_to_a_folder_nobody_configured() {
        let found = directory_entry(&entries(), Path::new("/q"), Path::new("/q/s"));
        assert_eq!(found, None);
        assert_eq!(directory_entry(&[], Path::new("/r"), Path::new("/r")), None);
    }

    /// A path named outright is that folder's own entry, never the entry
    /// of a folder above it.
    #[test]
    fn a_named_folder_is_its_own_entry_and_no_other() {
        assert_eq!(named_entry(&entries(), Path::new("/r/web")), Some("/r/web"));
        assert_eq!(named_entry(&entries(), Path::new("/r")), Some("~/r"));
        assert_eq!(named_entry(&entries(), Path::new("/r/web/src")), None);
        assert_eq!(named_entry(&entries(), Path::new("/r/docs")), None);
    }

    /// The row of `key` in `rows`.
    fn row<'a>(rows: &'a [Row], key_text: &str) -> &'a Row {
        rows.iter().find(|r| r.key == key(key_text)).unwrap()
    }

    /// Unset, where agents start is lineup's own terminal when no
    /// build command is set, and the row says why.
    #[test]
    fn an_unset_terminal_is_embedded_with_no_build_command() {
        let rows = list(&Settings::default(), None, &[]);
        let terminal = row(&rows, "agent.terminal");
        assert_eq!(terminal.value, Some(Value::Text("embedded".into())));
        assert_eq!(terminal.origin, Origin::Default);
        assert_eq!(terminal.because, Some("no build command is set"));
    }

    /// Unset, where agents start is the build command when one is set,
    /// and the row says why.
    #[test]
    fn an_unset_terminal_is_command_when_a_build_command_is_set() {
        let settings = file_with(&[("agent.build_command", Value::Text("run".into()))]);
        let rows = list(&settings, None, &[]);
        let terminal = row(&rows, "agent.terminal");
        assert_eq!(terminal.value, Some(Value::Text("command".into())));
        assert_eq!(terminal.origin, Origin::Default);
        assert_eq!(terminal.because, Some("a build command is set"));
        assert!(
            rows.iter()
                .filter(|r| r.key != key("agent.terminal"))
                .all(|r| r.because.is_none())
        );
    }

    /// The directory's own build command counts for the terminal too.
    #[test]
    fn a_directorys_build_command_counts_for_the_terminal() {
        let settings = file_with(&[(
            r#"workspaces."/r".build_command"#,
            Value::Text("run".into()),
        )]);
        let rows = list(&settings, Some("/r"), &[]);
        let terminal = row(&rows, "agent.terminal");
        assert_eq!(terminal.value, Some(Value::Text("command".into())));
        assert_eq!(terminal.because, Some("a build command is set"));
        let rows = list(&settings, None, &[]);
        let terminal = row(&rows, "agent.terminal");
        assert_eq!(terminal.value, Some(Value::Text("embedded".into())));
    }

    /// A terminal the file sets is shown from the file, with no reason.
    #[test]
    fn a_terminal_the_file_sets_has_no_because() {
        let settings = file_with(&[
            ("agent.terminal", Value::Text("embedded".into())),
            ("agent.build_command", Value::Text("run".into())),
        ]);
        let rows = list(&settings, None, &[]);
        let terminal = row(&rows, "agent.terminal");
        assert_eq!(terminal.value, Some(Value::Text("embedded".into())));
        assert_eq!(terminal.origin, Origin::File);
        assert_eq!(terminal.because, None);
    }

    /// cmux is a terminal: it is kept as typed.
    #[test]
    fn cmux_is_a_terminal() {
        let change = change(&Settings::default(), "agent.terminal", Some("cmux")).unwrap();
        assert_eq!(change.value, Some(Value::Text("cmux".into())));
    }

    /// A terminal off the list is refused, naming the three there are.
    #[test]
    fn an_unknown_terminal_is_refused_naming_the_three() {
        let refusal = change(&Settings::default(), "agent.terminal", Some("tmux")).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "agent.terminal: must be one of embedded, command, cmux"
        );
    }

    /// A list of repositories is split on commas, each path trimmed, and
    /// kept in the order typed.
    #[test]
    fn repositories_are_kept_in_order_and_trimmed() {
        let change = change(
            &Settings::default(),
            "teams.ENG.repositories",
            Some(" ~/dev/acme-app , /srv/acme-infra"),
        )
        .unwrap();
        assert_eq!(
            change.value,
            Some(Value::List(vec![
                "~/dev/acme-app".into(),
                "/srv/acme-infra".into()
            ]))
        );
    }

    /// A repository that is neither a full path nor from `~/` is refused.
    #[test]
    fn a_relative_repository_is_refused() {
        let refusal = change(
            &Settings::default(),
            "teams.ENG.repositories",
            Some("~/dev/acme-app, dev/acme-infra"),
        )
        .unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "teams.ENG.repositories: each path must be a full path or start with ~/"
        );
    }

    /// A list with nothing in it is refused: unset it instead.
    #[test]
    fn an_empty_repository_list_is_refused() {
        let refusal =
            change(&Settings::default(), "teams.ENG.repositories", Some(" , ")).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            "teams.ENG.repositories: is empty: unset it instead"
        );
        let refusal = change(
            &Settings::default(),
            "teams.ENG.repositories",
            Some("~/a,,~/b"),
        )
        .unwrap_err();
        assert!(refusal.to_string().contains("an empty path"), "{refusal}");
    }

    /// A team key is upper-case letters and digits, as Linear's are: any
    /// other is refused, naming the key.
    #[test]
    fn a_team_key_in_lower_case_is_refused() {
        let refusal = change(
            &Settings::default(),
            "teams.eng.repositories",
            Some("~/dev/acme-app"),
        )
        .unwrap_err();
        assert_eq!(
            refusal,
            Refusal::BadValue {
                key: "teams.eng.repositories".into(),
                reason: "a team key is upper-case letters and digits, as in ENG".into(),
            }
        );
    }

    /// With teams, each team's repositories follow the directory's rows, in
    /// the order the teams are given.
    #[test]
    fn each_teams_repositories_follow_when_teams_are_given() {
        let rows = list(&Settings::default(), None, &["ENG", "WEB"]);
        let general = list(&Settings::default(), None, &[]).len();
        assert_eq!(rows.len(), general + 2);
        let keys: Vec<_> = rows[general..].iter().map(|r| r.key.to_string()).collect();
        assert_eq!(keys, ["teams.ENG.repositories", "teams.WEB.repositories"]);
        for row in &rows[general..] {
            assert_eq!(row.origin, Origin::Default);
            assert_eq!(row.value, None);
            assert_eq!(row.definition.section, Section::Teams);
        }
    }

    /// Without teams, no team's row is listed.
    #[test]
    fn without_teams_no_team_row_is_listed() {
        let rows = list(&Settings::default(), Some("/r"), &[]);
        assert!(rows.iter().all(|r| r.definition.section != Section::Teams));
    }

    /// The cmux program is kept by name, or by a full path or one from `~/`,
    /// a space and all.
    #[test]
    fn a_cmux_program_by_name_or_full_path_is_kept() {
        for text in [
            "cmux",
            "/Applications/cmux.app/Contents/Resources/bin/cmux",
            "~/bin/cmux",
            "/opt/my apps/cmux",
        ] {
            let change = change(&Settings::default(), "agent.cmux", Some(text)).unwrap();
            assert_eq!(change.value, Some(Value::Text(text.into())), "{text}");
        }
    }

    /// A relative path, an empty value, an option, several words, a control
    /// character or a quote is refused as a cmux program.
    #[test]
    fn a_relative_or_odd_cmux_program_is_refused() {
        for (text, reason) in [
            ("bin/cmux", "a path must be a full path or start with ~/"),
            ("", "is empty: unset it instead"),
            ("-x", "a program is a name found on PATH, or a full path"),
            (
                "cmux --x",
                "a program is a name found on PATH, or a full path",
            ),
            ("a\nb", "a program is a name found on PATH, or a full path"),
            ("cm'ux", "a program is a name found on PATH, or a full path"),
            (
                "/opt/a\tb",
                "a program's path may not hold a control character",
            ),
        ] {
            let refusal = change(&Settings::default(), "agent.cmux", Some(text)).unwrap_err();
            assert_eq!(
                refusal,
                Refusal::BadValue {
                    key: "agent.cmux".into(),
                    reason: reason.into()
                },
                "{text:?}"
            );
        }
        let directory = change(
            &Settings::default(),
            r#"workspaces."/r".cmux"#,
            Some("cmux"),
        );
        assert!(
            matches!(directory, Err(Refusal::NoSuchSetting(_))),
            "{directory:?}"
        );
    }

    /// The cmux program shows its default, `cmux`, when the file leaves it
    /// out.
    #[test]
    fn the_cmux_program_shows_its_default() {
        let rows = list(&Settings::default(), None, &[]);
        let cmux = row(&rows, "agent.cmux");
        assert_eq!(cmux.value, Some(Value::Text("cmux".into())));
        assert_eq!(cmux.origin, Origin::Default);
    }

    /// A key setting takes a key with Ctrl or Alt, or a function key, and keeps it in one spelling.
    #[test]
    fn a_key_setting_is_kept_in_one_spelling() {
        let change = change(&Settings::default(), "agent.leave_key", Some("Ctrl+]")).unwrap();
        assert_eq!(change.value, Some(Value::Text("ctrl+]".into())));
    }

    /// A value that does not read as a key is refused as typed, and says what a key looks like.
    #[test]
    fn a_value_that_is_not_a_key_is_refused() {
        let refusal = change(&Settings::default(), "agent.leave_key", Some("banana")).unwrap_err();
        match refusal {
            Refusal::BadValue { key, reason } => {
                assert_eq!(key, "agent.leave_key");
                assert!(reason.contains("Ctrl or Alt"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
    }
}
