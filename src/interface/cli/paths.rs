//! `lineup paths`: where lineup keeps its files, for scripts such
//! as the herdr plugin that read them, the record of a migration from
//! linear-tui, and linear-tui's folders while they are still there.

use anyhow::Result;
use serde_json::json;

use super::Host;
use super::args::Args;
use crate::config::Config;
use crate::name::command;
use crate::name::old::COMMAND as OLD;

pub fn run(args: &[String], host: &impl Host) -> Result<()> {
    let args = Args::parse(args, &["json"], &[])?;
    args.positionals::<0>(concat!(command!(), " paths [--json]"))?;
    let config = Config::config_dir()?;
    let state = host.state_dir()?;
    let record = host.migrated_from();
    // linear-tui's folders, while they hold settings Lineup does not read.
    let survey = host.survey(false)?;
    let old = (survey.old_has_config || survey.old_has_tokens)
        .then_some((survey.old_config, survey.old_state));
    if args.flag("json") {
        let value = json!({
            "config": config,
            "state": state,
            "migrated_from": record,
            "linear_tui": old.as_ref().map(|(config, state)| json!({
                "config": config,
                "state": state,
            })),
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        println!("config  {}", config.display());
        println!("state   {}", state.display());
        if let Some(record) = &record {
            println!("\n{}", record.trim_end());
        }
        if let Some((config, state)) = &old {
            // On macOS the config and state folders are one.
            let folders = if config == state {
                format!(
                    "folder is still at {}; Lineup does not read it",
                    config.display()
                )
            } else {
                format!(
                    "folders are still at {} and {}; Lineup does not read them",
                    config.display(),
                    state.display()
                )
            };
            println!("\n{OLD}'s {folders}.");
        }
    }
    Ok(())
}
