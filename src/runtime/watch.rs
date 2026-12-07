//! The watches on the agents outside linear-tui: the user's own `agents`
//! command's, and cmux's.

use crate::core::entity::Origin;
use crate::infra::agents::CommandWatch;
use crate::infra::cmux::agents::CmuxWatch;
use crate::interface::tui::app::App;

/// The watch on the user's own `agents` command, which lists the agents
/// outside herdr; none inside herdr, or with no command set.
pub(super) fn command_watch(app: &App, origin: &Origin) -> Option<CommandWatch> {
    (!app.herdr)
        .then(|| app.agents_command.clone())
        .flatten()
        .map(|command| {
            let commands = crate::core::entity::commands(app.harness_command());
            CommandWatch::start(command, origin.workspace.clone(), commands)
        })
}

/// How the runtime starts a watch on cmux.
pub(super) type StartCmux = Box<dyn Fn(crate::core::entity::Cmux) -> CmuxWatch>;

/// The watch on the agents in cmux, while the terminal of the directory
/// linear-tui runs in is cmux; none otherwise.
pub(super) fn cmux_watch(
    app: &App,
    start: &StartCmux,
) -> Option<(crate::core::entity::Cmux, CmuxWatch)> {
    app.cmux_place().map(|cmux| (cmux.clone(), start(cmux)))
}

/// The real watch.
#[cfg(not(test))]
pub(super) fn default_start_cmux() -> StartCmux {
    Box::new(CmuxWatch::start)
}

/// Tests never run the real cmux: a runtime of theirs that would watch it
/// stops the test. Each that wants a watch gives it a stub's
/// (`Runtime::start_cmux`).
#[cfg(test)]
pub(super) fn default_start_cmux() -> StartCmux {
    Box::new(|cmux| {
        panic!(
            "a test would watch the real cmux ({}): give the runtime a stub watch",
            cmux.program
        )
    })
}
