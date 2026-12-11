//! End-to-end: the real lineup, headless, against two real Linear test
//! workspaces, worked through `lineup tui …` as an agent works it.
//!
//! Each run empties workspace A and fills it with known data (`linear.rs`),
//! then every scenario launches its own instance and checks both what it
//! shows and what Linear ends up holding. Workspace B is there for the
//! scenarios about more than one workspace. Setup, and the secrets CI needs,
//! are in `docs/development.md` ("End-to-end tests").
//!
//! The scenarios are `#[ignore]`d so a plain `cargo test` never touches
//! Linear; run them with
//!
//! ```sh
//! cargo test --test e2e -- --ignored --test-threads=1
//! ```
//!
//! Every use case in `src/core/usecase/` is covered by at least one scenario,
//! named on its `Covers:` line; `tests/usecase_spec.rs` checks that. These
//! are not, for the reason given:
//!
//! Not end to end:
//! - `agent::agent_for`, `agent::jump` — need herdr and its agents
//! - `agent::covering_pane_takes_the_keys`, `agent::drive`: need an agent's pane
//!   open in the TUI, which only a person at the keyboard opens
//! - `agent::start`, `agent::stop`, `agent::list`, `agent::hosted_rows`: no Linear involved; `tests/agent_host.rs` runs them
//! - `agent::prepare_build`: the TUI's Build dialog, which needs a person
//!   choosing in it; `issue build`'s scenarios build with the same rules
//! - `agent::dock`: needs cmux on a desktop
//! - `agent::scroll`: no Linear involved, and a pane of the TUI; the pane's engine and `src/runtime.rs` test it
//! - `notes::salvage` — needs herdr to refuse a build
//! - `notes::not_taken`: needs an agent's pane, which the headless TUI does not show
//! - `settings::list`, `settings::change`, `settings::directory_entry`,
//!   `settings::named_entry`: read and change the config file of the person
//!   running the tests
//! - `settings::must_migrate`, `settings::migrate`: no Linear involved;
//!   `tests/migrate.rs` runs them on the real binary in a scratch home
//! - `issue::follow_link` — needs a pointer, and opens a browser
//! - `issue::change_refused` — needs Linear to refuse a change lineup allows
//! - `team::context_failed` — needs Linear to fail a request
//! - `team::nest` — needs sub-teams, which the test workspaces do not have
//! - `project::next_page`, `cycle::next_page` — need more than 100 projects or cycles
//! - `workspace::signed_in`, `workspace::open_switcher`, `workspace::pick`,
//!   `workspace::leave`, `workspace::view_on_return` — the switcher offers
//!   OAuth sign-ins, which need a browser; an API key is one workspace

mod agents;
mod browse;
mod change;
mod cli;
mod find;
mod linear;
mod session;
mod tui;
mod workspaces;

use std::sync::OnceLock;

use linear::{Account, Linear, Seeded};

/// Workspace A, emptied and seeded once per run.
pub fn a() -> (Account, &'static Seeded) {
    static SEEDED: OnceLock<Result<Seeded, String>> = OnceLock::new();
    let account = account("A");
    let seeded = SEEDED
        .get_or_init(|| linear::seed_a(&Linear::new(&account), &account))
        .as_ref()
        .unwrap_or_else(|e| panic!("seeding workspace A: {e}"));
    (account, seeded)
}

/// Workspace B, emptied and seeded once per run.
pub fn b() -> (Account, &'static Seeded) {
    static SEEDED: OnceLock<Result<Seeded, String>> = OnceLock::new();
    let account = account("B");
    let seeded = SEEDED
        .get_or_init(|| linear::seed_b(&Linear::new(&account), &account))
        .as_ref()
        .unwrap_or_else(|e| panic!("seeding workspace B: {e}"));
    (account, seeded)
}

fn account(name: &'static str) -> Account {
    linear::stop_if_rate_limited();
    Account::from_env(name).unwrap_or_else(|| {
        panic!("set LINEAR_E2E_API_KEY_{name} and LINEAR_E2E_WORKSPACE_{name} to run the end-to-end tests")
    })
}
