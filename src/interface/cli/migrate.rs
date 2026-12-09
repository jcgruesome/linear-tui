//! `lineup migrate [--fresh]`: copy linear-tui's settings to Lineup, once.
//! The rules are `usecase::settings::migrate`'s; nothing of linear-tui's is
//! moved or deleted.

use anyhow::Result;

use super::Host;
use super::args::Args;
use crate::core::usecase::settings::{self, Root};
use crate::name::command;
use crate::name::old::COMMAND as OLD;

/// `migrate`: copy linear-tui's config.toml, sign-ins, and remembered views
/// into Lineup's folders, then say what was copied and which settings still
/// name linear-tui. `--fresh` copies nothing and lets Lineup start without
/// them. Every other command is refused until one of the two is done.
///
/// Covers: settings::migrate, settings::must_migrate
pub fn run(args: &[String], host: &impl Host) -> Result<String> {
    let args = Args::parse(args, &["fresh"], &[])?;
    args.positionals::<0>(concat!(command!(), " migrate [--fresh]"))?;
    let fresh = args.flag("fresh");
    let survey = host.survey(true)?;
    let plan = settings::migrate(&survey, fresh, host.now())?;
    host.migrate(&survey, &plan)?;
    let mut out = String::new();
    if fresh {
        out.push_str(&format!(
            "Lineup starts without {OLD}'s settings; they stay in {}.\n",
            survey.old_config.display()
        ));
        return Ok(out);
    }
    out.push_str(&format!("Copied {OLD}'s settings to Lineup:\n"));
    let views = plan
        .copies
        .iter()
        .filter(|copy| copy.root == Root::State)
        .count();
    for copy in plan.copies.iter().filter(|copy| copy.root == Root::Config) {
        out.push_str(&format!(
            "- {} to {}\n",
            copy.to.display(),
            survey.new_config.join(&copy.to).display()
        ));
    }
    if views > 0 {
        let noun = if views == 1 { "view" } else { "views" };
        out.push_str(&format!(
            "- {views} remembered {noun} to {}\n",
            survey.new_state.join("workspaces").display()
        ));
    }
    if plan.views_kept {
        out.push_str(&format!(
            "Lineup remembers views of its own, so {OLD}'s were left.\n"
        ));
    }
    if !plan.mentions.is_empty() {
        out.push_str(&format!(
            "\nThese settings still run {OLD} or read its LINEAR_TUI_ variables. They \
             work for this release, which sets both names; rename them to lineup and \
             LINEUP_ before the next one stops:\n"
        ));
        for key in &plan.mentions {
            out.push_str(&format!("- {key}\n"));
        }
    }
    // On macOS the config and state folders are one.
    if survey.old_config == survey.old_state {
        out.push_str(&format!(
            "\n{OLD}'s folder is untouched: {}.\n",
            survey.old_config.display()
        ));
    } else {
        out.push_str(&format!(
            "\n{OLD}'s folders are untouched: {} and {}.\n",
            survey.old_config.display(),
            survey.old_state.display()
        ));
    }
    Ok(out)
}
