# Changelog

All notable changes to this project will be documented in this file.

## [0.14.0] - 2026-12-11

### Bug Fixes

- **api**: Accept "canceled" variant from Linear API
- **ci**: Unify release workflow to fix tag creation and binary builds
- **app**: Keep lists and issue detail in sync after a mutation
- **api**: Tolerate unknown workflow state categories
- **keys**: Open the highlighted issue on project and cycle pages
- **api**: Report refused issue mutations as failures
- **app**: Drop stale responses and keep the cursor on its issue
- **auth**: Write credentials and the log owner-only
- **auth**: Make the OAuth callback server robust to stray requests
- **api**: Time out stalled requests and keep bodies out of error logs
- **auth**: Refresh an expired OAuth token during a session
- **app**: Keep search and filters per issue list
- **grouping**: Key assignee groups by user and group in linear time
- **ui**: Measure avatars, icons and indents in cells, and theme project states
- **ui**: Correct the help overlay's sidebar and refresh entries
- **ui**: Stop the renderer panicking in a very small terminal
- **config**: Report unknown keys and out-of-range values
- **deps**: Update rustls, rustls-webpki, h2 and time past advisories
- **snapshot**: Spell a workspace one way on every platform
- **keys**: Keep binding checks independent of whether herdr is running
- **agent**: Keep the hand-off prompt's last line to one sentence ([#2](https://github.com/jcgruesome/lineup/pull/2))
- **tui**: End a status at the next key press ([#8](https://github.com/jcgruesome/lineup/pull/8))
- **agent**: Stop a hung agents command with what it started ([#11](https://github.com/jcgruesome/lineup/pull/11))
- **agent**: Tell an agent's exit only after its last output ([#13](https://github.com/jcgruesome/lineup/pull/13))
- **settings**: Close the settings screen's first-version leftovers ([#19](https://github.com/jcgruesome/lineup/pull/19))
- **agent**: Stop dropping a reading client, and make the pane's tests sturdy ([#21](https://github.com/jcgruesome/lineup/pull/21))
- **agent**: Close the agent host's first-version leftovers ([#20](https://github.com/jcgruesome/lineup/pull/20))
- **agent**: Close the agent pane's first-version behaviour gaps ([#23](https://github.com/jcgruesome/lineup/pull/23))
- **agent**: The control channel cannot move the keys into a pane indirectly ([#26](https://github.com/jcgruesome/lineup/pull/26))
- **agent**: Only a person shows an agent's terminal or sends it the notes ([#27](https://github.com/jcgruesome/lineup/pull/27))
- **agent**: Dock cmux surfaces into the board workspace ([#36](https://github.com/jcgruesome/lineup/pull/36))
- **agent**: Give OpenCode no profile folder, and name one macOS folder once ([#44](https://github.com/jcgruesome/lineup/pull/44))
- **settings**: Name linear-tui's one macOS folder once after migrating ([#45](https://github.com/jcgruesome/lineup/pull/45))

### Documentation

- Add conventional-commit skill rule to CLAUDE.md
- Modernize README with badges and improved layout
- **api**: Add API type definition guide
- Document the reworked keybindings and features
- Record the architecture, keybinding policy and release flow
- **readme**: Document signing in without an application
- Describe the sidebar, favorites, list display, and mouse
- **readme**: Show a demo recording
- **api**: Bring the type guide in line with the code
- **agents**: Describe the store, use case and app layers
- **demo**: Record the palette, resuming, and agents as their own GIFs
- Split the README into a landing page and docs/
- **demo**: Record resuming and working beside an agent
- **readme**: Plainer wording, no em-dash punctuation
- Plainer wording, no em-dash punctuation, across docs/
- Describe the layers and how to write the use case layer
- **e2e**: Run the end-to-end tests locally from mise.local.toml
- Cover working the TUI in the indexes, plugin, and troubleshooting ([#89](https://github.com/jcgruesome/lineup/pull/89))
- **release**: Design the rename to Lineup and the first release ([#30](https://github.com/jcgruesome/lineup/pull/30))
- **agent**: User docs and release builds for the embedded terminal ([#29](https://github.com/jcgruesome/lineup/pull/29))
- Say what Lineup adds to linear-tui, and how to install it before 0.14.0 ([#47](https://github.com/jcgruesome/lineup/pull/47))

### Features

- Add crates.io publishing infrastructure, CI/CD, and documentation
- **auth**: Add set-oauth command and fix API key auth header
- **logging**: Add tracing-based structured logging
- **api**: Add issue urls, branch names, search and issue creation
- **ui**: Add an issue creation form and richer issue detail
- **keys**: Align keybindings with linear's shortcuts
- **auth**: Sign in without registering an application
- **ui**: Rebuild navigation around a sidebar, favorites, and views
- **views**: Support project views and team views
- **fuzzy**: Add an in-order, word-start-aware matcher
- **keys**: Declare command palette entries on BINDINGS rows
- **palette**: Open a command palette with Ctrl+K
- **palette**: Make the pickers palette pages that narrow as you type
- **palette**: Jump to issues, projects, cycles, views and teams
- **snapshot**: Remember the view per repository and reopen it
- **cli**: Add context and issue subcommands for agents
- **herdr**: Add a herdr plugin that opens linear-tui in a pane
- **herdr**: Send notes on the view to the agent, open links, restore panes
- **herdr**: Show agent state on issues and jump to the agent
- **agent-plugin**: Tell Claude Code and Codex about linear-tui through a hook
- **herdr**: Size a split pane, and split the pane the action came from
- **issue**: Edit issues and address comments from the CLI and the TUI ([#98](https://github.com/jcgruesome/lineup/pull/98))
- **cli**: Do every use case from the command line, projects and milestones included ([#100](https://github.com/jcgruesome/lineup/pull/100))
- **project**: Write a project's content from the CLI ([#102](https://github.com/jcgruesome/lineup/pull/102))
- **agent**: Hand an issue off to a coding agent ([#1](https://github.com/jcgruesome/lineup/pull/1))
- **team**: List sub-teams under their parent ([#3](https://github.com/jcgruesome/lineup/pull/3))
- **agent**: See and reach agents outside herdr ([#4](https://github.com/jcgruesome/lineup/pull/4))
- **tui**: Draw each frame as one synchronized update ([#6](https://github.com/jcgruesome/lineup/pull/6))
- **tui**: Tell the terminal when a hand-off starts and ends ([#5](https://github.com/jcgruesome/lineup/pull/5))
- **issue**: Follow a link in an issue with a click ([#7](https://github.com/jcgruesome/lineup/pull/7))
- **settings**: A settings screen and config commands ([#9](https://github.com/jcgruesome/lineup/pull/9))
- **agent**: Host coding agents in processes of linear-tui's own ([#10](https://github.com/jcgruesome/lineup/pull/10))
- **agent**: An agent's terminal in a pane beside the board ([#14](https://github.com/jcgruesome/lineup/pull/14))
- **agent**: A setting for which coding agent a hand-off starts ([#15](https://github.com/jcgruesome/lineup/pull/15))
- **agent**: Name the agent and profile folder a hand-off used ([#18](https://github.com/jcgruesome/lineup/pull/18))
- **agent**: Scrollback, the wheel and notes in the agent pane ([#25](https://github.com/jcgruesome/lineup/pull/25))
- **agent**: A built-in hand-off with a launcher, worktrees and team repositories ([#24](https://github.com/jcgruesome/lineup/pull/24))
- **agent**: Cmux as a built-in place for agents ([#28](https://github.com/jcgruesome/lineup/pull/28))
- Rename to Lineup, with a one-time migration from linear-tui ([#40](https://github.com/jcgruesome/lineup/pull/40))
- **agent**: Let a repository set its own custom agent command ([#41](https://github.com/jcgruesome/lineup/pull/41))
- Rename hand-off to Build, as in Linear, on b ([#49](https://github.com/jcgruesome/lineup/pull/49))
- **agent**: A Build dialog on b, as Linear's Build prompt ([#50](https://github.com/jcgruesome/lineup/pull/50))

### Miscellaneous

- Release v0.1.1
- **verify**: Add cargo test step to verify skill
- **skills**: Add commit splitting logic to conventional-commit
- Release v0.1.2
- Release v0.1.3
- Release v0.2.0
- Release v0.2.1
- **assets**: Add the k1-c/tui application icon
- Release v0.3.0
- **dev**: Pin the toolchain and tasks with mise
- Release v0.4.0
- Release v0.5.0
- **demo**: Add scripts to seed a workspace and record the demo
- Release v0.5.1
- Test on every release platform, check the MSRV, and audit
- Release v0.5.2
- Let the audit job write its check run
- Pin GitHub Actions to commit SHAs
- Release v0.5.3
- Release v0.6.0
- Release v0.7.0
- Release v0.8.0
- Release v0.8.1
- Ignore Claude Code worktrees
- **e2e**: Run the end-to-end tests on demand, not on every pull request ([#94](https://github.com/jcgruesome/lineup/pull/94))
- **release**: Serialize release-plz runs and squash-merge every PR ([#95](https://github.com/jcgruesome/lineup/pull/95))
- Release v0.10.0 ([#93](https://github.com/jcgruesome/lineup/pull/93))
- Release v0.11.0 ([#99](https://github.com/jcgruesome/lineup/pull/99))
- Release v0.12.0 ([#101](https://github.com/jcgruesome/lineup/pull/101))
- Release v0.13.0 ([#103](https://github.com/jcgruesome/lineup/pull/103))
- Bump dtolnay/rust-toolchain from 02cb101ec7c40f2c49e1d9714d64511d8e1b74de to 7e38f4b43b4db5c8dd498af069a4f6196df1d067 in the github-actions group ([#104](https://github.com/jcgruesome/lineup/pull/104))
- Release v0.13.1 ([#105](https://github.com/jcgruesome/lineup/pull/105))
- **deps**: Update crates with security advisories ([#12](https://github.com/jcgruesome/lineup/pull/12))
- **deps**: Update serde_json for two advisories ([#32](https://github.com/jcgruesome/lineup/pull/32))
- **deps**: Clear the two remaining audit warnings ([#16](https://github.com/jcgruesome/lineup/pull/16))
- Scope pr-title permissions to the job ([#17](https://github.com/jcgruesome/lineup/pull/17))
- Validate PR titles on the read-only pull request event ([#35](https://github.com/jcgruesome/lineup/pull/35))
- Prove a release on every pull request and stop Release-plz failing on the fork ([#33](https://github.com/jcgruesome/lineup/pull/33))
- Open the release PR with a token whose PRs run checks ([#43](https://github.com/jcgruesome/lineup/pull/43))
- Build release candidates for testers onto a GitHub pre-release ([#46](https://github.com/jcgruesome/lineup/pull/46))
- Let a pre-release be built from a short commit ID ([#48](https://github.com/jcgruesome/lineup/pull/48))

### Refactoring

- Run every api call off the ui thread
- **api**: Type ids and errors, and give the client a test seam
- **app**: Split app.rs into submodules
- Move request dispatch and CLI subcommands out of main.rs
- **app**: Let the popup carry what it acts on
- **keys**: Change app state only through App methods
- **app**: Gather renderer-recorded state into FrameState
- **store**: Move what Linear told us out of App into Store
- **usecase**: Run issue changes through one use case each
- **app**: Split App into navigation, view and outbox state
- **app**: Open the selected row through one intent
- Layer the crate into entities, use cases, and adapters
- Group src into one directory per layer
- Group the layers into core, interface, and infra
- **usecase**: Move workspace switching into the use case layer ([#91](https://github.com/jcgruesome/lineup/pull/91))
- **cli**: Run the subcommands against a Host port ([#92](https://github.com/jcgruesome/lineup/pull/92))
- **agent**: Split the pane's large files and name what is in front once ([#31](https://github.com/jcgruesome/lineup/pull/31))
- Name the app in one module ([#34](https://github.com/jcgruesome/lineup/pull/34))

### Styling

- Format the merged imports

### Testing

- **api**: Add deserialization tests with JSON fixtures
- Cover whole-frame rendering and the keybindings
- **usecase**: Check that the use case layer reads as the specification
- **e2e**: Read an empty team variable as no choice
- **core**: Cover the rules the core left untested ([#90](https://github.com/jcgruesome/lineup/pull/90))
- **e2e**: Stop the run with its reason when Linear rate limits ([#96](https://github.com/jcgruesome/lineup/pull/96))
- Stop two test races and a panic in the test host ([#22](https://github.com/jcgruesome/lineup/pull/22))
- **agent**: Check PTY ordering without assuming bulk throughput ([#37](https://github.com/jcgruesome/lineup/pull/37))
- **agent**: Find a host's pid and directory without pgrep or lsof ([#39](https://github.com/jcgruesome/lineup/pull/39))

### Build

- **deps**: Use rustls instead of system OpenSSL
- Keep the demo GIF and scripts out of the crate
- Raise rust-version to 1.88, the oldest toolchain that builds
- Add a coverage task with cargo-llvm-cov
- Include store and entity in the coverage summary



## [0.13.1] - 2026-10-13

### Miscellaneous

- Bump dtolnay/rust-toolchain from 02cb101ec7c40f2c49e1d9714d64511d8e1b74de to 7e38f4b43b4db5c8dd498af069a4f6196df1d067 in the github-actions group ([#104](https://github.com/k1-c/linear-tui/pull/104))



## [0.13.0] - 2026-09-27

### Features

- **project**: Write a project's content from the CLI ([#102](https://github.com/k1-c/linear-tui/pull/102))



## [0.12.0] - 2026-09-26

### Features

- **cli**: Do every use case from the command line, projects and milestones included ([#100](https://github.com/k1-c/linear-tui/pull/100))



## [0.11.0] - 2026-09-26

### Features

- **issue**: Edit issues and address comments from the CLI and the TUI ([#98](https://github.com/k1-c/linear-tui/pull/98))



## [0.10.0] - 2026-09-26

### Bug Fixes

- **palette**: Show both keys of a g chord
- **headless**: Say a copy was held in the answer to the key that copied

### Documentation

- Describe the layers and how to write the use case layer
- **e2e**: Run the end-to-end tests locally from mise.local.toml
- Cover working the TUI in the indexes, plugin, and troubleshooting ([#89](https://github.com/k1-c/linear-tui/pull/89))

### Features

- Let agents work a running linear-tui, and run it headless
- **agent-plugin**: Teach agents to work the running TUI

### Miscellaneous

- Run the end-to-end tests on pull requests and daily
- Ignore Claude Code worktrees
- **e2e**: Run the end-to-end tests on demand, not on every pull request ([#94](https://github.com/k1-c/linear-tui/pull/94))
- **release**: Serialize release-plz runs and squash-merge every PR ([#95](https://github.com/k1-c/linear-tui/pull/95))

### Refactoring

- Layer the crate into entities, use cases, and adapters
- Group src into one directory per layer
- Group the layers into core, interface, and infra
- **usecase**: Move workspace switching into the use case layer ([#91](https://github.com/k1-c/linear-tui/pull/91))
- **cli**: Run the subcommands against a Host port ([#92](https://github.com/k1-c/linear-tui/pull/92))

### Styling

- Format the merged imports

### Testing

- **e2e**: Run linear-tui against two real Linear workspaces
- **e2e**: Let the seed make the second team and turn cycles on
- **e2e**: Fix what the first run against real Linear showed
- **usecase**: Check that the use case layer reads as the specification
- **e2e**: Read an empty team variable as no choice
- **core**: Cover the rules the core left untested ([#90](https://github.com/k1-c/linear-tui/pull/90))
- **e2e**: Stop the run with its reason when Linear rate limits ([#96](https://github.com/k1-c/linear-tui/pull/96))

### Build

- Add a coverage task with cargo-llvm-cov
- Include store and entity in the coverage summary



## [0.9.0] - 2026-09-25

### Documentation

- **readme**: Plainer wording, no em-dash punctuation
- Plainer wording, no em-dash punctuation, across docs/

### Features

- **auth**: Let the login pick its workspace
- **auth**: Keep one account per Linear workspace
- **tui**: Switch workspace from the command palette



## [0.8.1] - 2026-09-25

### Documentation

- **demo**: Record the palette, resuming, and agents as their own GIFs
- Split the README into a landing page and docs/
- **demo**: Record resuming and working beside an agent



## [0.8.0] - 2026-09-25

### Features

- **agent-plugin**: Tell Claude Code and Codex about linear-tui through a hook
- **herdr**: Size a split pane, and split the pane the action came from



## [0.7.0] - 2026-09-25

### Bug Fixes

- **snapshot**: Spell a workspace one way on every platform
- **keys**: Keep binding checks independent of whether herdr is running

### Features

- **snapshot**: Remember the view per repository and reopen it
- **cli**: Add context and issue subcommands for agents
- **herdr**: Add a herdr plugin that opens linear-tui in a pane
- **herdr**: Send notes on the view to the agent, open links, restore panes
- **herdr**: Show agent state on issues and jump to the agent



## [0.6.0] - 2026-09-24

### Documentation

- **agents**: Describe the store, use case and app layers

### Features

- **fuzzy**: Add an in-order, word-start-aware matcher
- **keys**: Declare command palette entries on BINDINGS rows
- **palette**: Open a command palette with Ctrl+K
- **palette**: Make the pickers palette pages that narrow as you type
- **palette**: Jump to issues, projects, cycles, views and teams

### Refactoring

- **app**: Gather renderer-recorded state into FrameState
- **store**: Move what Linear told us out of App into Store
- **usecase**: Run issue changes through one use case each
- **app**: Split App into navigation, view and outbox state
- **app**: Open the selected row through one intent



## [0.5.3] - 2026-09-24

### Bug Fixes

- **deps**: Upgrade ratatui to 0.30 and crossterm to 0.29
- **app**: Offer an issue's own team states and members in popups

### Miscellaneous

- Let the audit job write its check run
- Pin GitHub Actions to commit SHAs

### Performance

- **list**: Group the issue list once per frame
- **detail**: Reuse rendered markdown between frames

### Refactoring

- **keys**: Drive dispatch, hints, and help from one binding table



## [0.5.2] - 2026-09-24

### Bug Fixes

- **api**: Report refused issue mutations as failures
- **app**: Drop stale responses and keep the cursor on its issue
- **auth**: Write credentials and the log owner-only
- **auth**: Make the OAuth callback server robust to stray requests
- **api**: Time out stalled requests and keep bodies out of error logs
- **auth**: Refresh an expired OAuth token during a session
- **app**: Keep search and filters per issue list
- **grouping**: Key assignee groups by user and group in linear time
- **ui**: Measure avatars, icons and indents in cells, and theme project states
- **ui**: Correct the help overlay's sidebar and refresh entries
- **ui**: Stop the renderer panicking in a very small terminal
- **config**: Report unknown keys and out-of-range values
- **deps**: Update rustls, rustls-webpki, h2 and time past advisories

### Documentation

- **api**: Bring the type guide in line with the code

### Miscellaneous

- Test on every release platform, check the MSRV, and audit

### Refactoring

- **api**: Type ids and errors, and give the client a test seam
- **app**: Split app.rs into submodules
- Move request dispatch and CLI subcommands out of main.rs
- **app**: Let the popup carry what it acts on
- **keys**: Change app state only through App methods

### Testing

- Cover whole-frame rendering and the keybindings

### Build

- Raise rust-version to 1.88, the oldest toolchain that builds



## [0.5.1] - 2026-09-24

### Documentation

- **readme**: Show a demo recording

### Miscellaneous

- **demo**: Add scripts to seed a workspace and record the demo

### Build

- Keep the demo GIF and scripts out of the crate



## [0.5.0] - 2026-09-24

### Bug Fixes

- **keys**: Open the highlighted issue on project and cycle pages

### Features

- **views**: Support project views and team views



## [0.4.0] - 2026-09-23

### Documentation

- Describe the sidebar, favorites, list display, and mouse

### Features

- **ui**: Rebuild navigation around a sidebar, favorites, and views



## [0.3.1] - 2026-09-23

### Bug Fixes

- **api**: Tolerate unknown workflow state categories

### Miscellaneous

- **dev**: Pin the toolchain and tasks with mise

### Build

- **deps**: Use rustls instead of system OpenSSL



## [0.3.0] - 2026-09-23

### Documentation

- **readme**: Document signing in without an application

### Features

- **auth**: Sign in without registering an application

### Miscellaneous

- **assets**: Add the k1-c/tui application icon



## [0.2.1] - 2026-09-23

### Documentation

- Record the architecture, keybinding policy and release flow



## [0.2.0] - 2026-09-23

### Bug Fixes

- **app**: Keep lists and issue detail in sync after a mutation

### Documentation

- Document the reworked keybindings and features

### Features

- **api**: Add issue urls, branch names, search and issue creation
- **ui**: Add an issue creation form and richer issue detail
- **keys**: Align keybindings with linear's shortcuts

### Refactoring

- Run every api call off the ui thread



## [0.1.3] - 2026-03-05

### Miscellaneous

- Release v0.1.2



## [0.1.2] - 2026-03-04

### Bug Fixes

- **api**: Accept "canceled" variant from Linear API

### Documentation

- **api**: Add API type definition guide

### Features

- **logging**: Add tracing-based structured logging

### Miscellaneous

- Release v0.1.1
- **verify**: Add cargo test step to verify skill
- **skills**: Add commit splitting logic to conventional-commit

### Testing

- **api**: Add deserialization tests with JSON fixtures



## [0.1.1] - 2026-03-04

### Features

- **auth**: Add set-oauth command and fix API key auth header



## [0.1.0] - 2026-03-05

### Features

- OAuth2 + PKCE authentication with browser-based login
- Personal API key fallback authentication
- Issue list with pagination (cursor-based infinite scroll)
- Issue detail view with description and comments
- My Issues view (assigned to current user)
- Project list and project detail with associated issues
- Cycle list and cycle detail with associated issues
- Tab-based navigation (Issues / My Issues / Projects / Cycles)
- Issue mutations: status, priority, assignee changes
- Comment creation on issues
- Team selection and switching
- Issue filtering by status and priority
- Issue search by title and identifier
- Vim-style keybindings (j/k, g/G, /, ?)
- Help overlay with all keybindings
- Error popup overlay for user-visible errors
- Loading spinner animation
- Theme support: Default (dark), Light, Ocean
- Configuration via `~/.config/linear-tui/config.toml`
