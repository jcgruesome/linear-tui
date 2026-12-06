# Lineup: the rename and the first release

Status: draft for review, 2026-12-06.
Issue: UPR-170, "Lineup: rename linear-tui and set up releases".
Related: the settings and built-in hand-off design
([2026-12-02-lineup-settings-design.md](2026-12-02-lineup-settings-design.md)),
which uses today's names and leaves the rename to this document, and the
embedded terminal design
([2026-11-30-embedded-agent-terminal-design.md](2026-11-30-embedded-agent-terminal-design.md)).

Lines marked **(my call)** were decided by the author, not by the owner. They
are listed again at the end. Decisions only the owner can make are under
"For the owner to decide", each with a recommendation; the rest of the design
works whichever way they go.

This document describes the code as it will be once the open pull requests
merge (the built-in hand-off, cmux support, the settings screen, the launch
file folder, release binaries with the embedded terminal). It was read from
the integration branch `docs/embedded-terminal-release`. The rename is done
after those merge.

## Intent

linear-tui is to be published as **Lineup**: the app is "Lineup", the command
is `lineup`, the crate is `lineup-tui`, the repository is `jcgruesome/lineup`.
The tagline says it is an unofficial client for Linear. These names are
agreed and not reopened here. On 2026-12-02, and again on 2026-12-06, the
crate name `lineup-tui` was free on crates.io.

What is left is everything a name touches at run time and at release time:
where settings and sign-ins live, the environment variables that scripts
read, the processes an older binary left running, the plugins, the release
pipeline (which fails on every push today), and how the original author
keeps their credit. This document designs each, and the order of pull
requests that gets there without breaking `main` or losing a user's data.

## Goals

- An existing linear-tui user upgrades to `lineup` and loses nothing: not
  their settings, not their sign-in, not their remembered views. They are
  told, once and plainly, what to do.
- Nothing is ever read silently from the old place, and nothing old is
  deleted by the app.
- Every runtime name (folders, variables, plugin ids, the hidden
  subcommands, the window title) changes in one release, by rules a user can
  read in the changelog.
- release-plz publishes `lineup-tui` to crates.io and attaches binaries to a
  GitHub release, from `jcgruesome/lineup`, with the owner pressing the
  button.
- The original author's MIT notice and credit are kept, visibly.
- The rename itself is reviewable: one scripted commit, then small hand
  edits.

## Non-goals

- New features. The rename changes names, adds a one-time migration, and
  fixes the release pipeline. Nothing else.
- Windows parity for the embedded terminal. Windows keeps its plain binary.
- A listing in Linear's Integration Directory (see Research: Linear accepts
  integrations "built by formal companies").
- Legal clearance of the name. This document reports a plain search and says
  what remains a legal question.

## Anti-goals

- Reading both the old and the new folders forever. That is the silent
  fallback the project forbids, and it makes "which file did it use" a
  support question.
- Deleting or moving the user's `linear-tui` folders. Copy, never move.
- Renaming history: old changelog entries, the design records under
  `docs/superpowers/`, and the upstream copyright stay as they were written.
- Publishing from an agent. Merging the release PR, adding secrets, and
  changing repository settings are the owner's actions.

## What a name touches today

Read from the integration branch.

| Thing | Today | Where |
|---|---|---|
| Package and binary | `linear-tui` (no `[[bin]]`, so the binary takes the package name) | `Cargo.toml` |
| Config folder | `ProjectDirs::from("", "", "linear-tui").config_dir()`: `~/.config/linear-tui` on Linux, `~/Library/Application Support/linear-tui` on macOS | `src/config.rs` `Config::config_dir` |
| `config.toml` and `config.toml.lock` | in the config folder; the lock is an advisory lock beside the file | `src/config.rs` |
| Sign-in | `tokens.json` in the config folder (OAuth tokens per workspace); an API key in `config.toml` `[auth] api_key`. No keychain | `src/infra/linear/auth/token.rs` |
| Log | `debug.log` in the config folder | `src/logging.rs` (its own `ProjectDirs` call) |
| State folder | `LINEAR_TUI_STATE_DIR`, else `ProjectDirs` `state_dir()` (`~/.local/state/linear-tui`), else `data_local_dir()` (on macOS the same folder as the config) | `src/infra/disk/snapshot/files.rs` `state_dir` |
| Remembered views | `$STATE/workspaces/<name>-<hash>/<pid>.json`; the format carries no app name | `docs/view-snapshot.md` |
| Control channel | a `<pid>.control` file beside the snapshot, naming a loopback port and token | `src/interface/control/mod.rs` |
| Hosted agents | `$STATE/agents/<ISSUE>.sock` and `<ISSUE>.lock` | `src/infra/agent_host/files.rs` |
| Hand-off files | `$STATE/handoff/` (first messages, kept a day; launch files, deleted once read) | `src/infra/launch/file.rs`, `src/infra/handoff.rs` |
| herdr files | `$STATE/herdr/outbox/`, `$STATE/herdr/agents.json` | `src/infra/herdr.rs` |
| herdr plugin id | `k1-c.linear-tui`; the binary invokes `k1-c.linear-tui.deliver` | `herdr-plugin/herdr-plugin.toml`, `src/infra/herdr.rs` `DELIVER` |
| Agent plugin | name `linear-tui` in both marketplaces, skill folder `agent-plugin/skills/linear-tui/`, hook runs `linear-tui context` | `agent-plugin/`, `.claude-plugin/`, `.agents/` |
| Hidden subcommands | `agent host` and `agent launch`, started as `std::env::current_exe()` | `src/infra/agent_host/spawn.rs`, `src/infra/launch/mod.rs` |
| Window title | `linear-tui` | `src/infra/terminal.rs` |
| Log filter | `RUST_LOG=linear_tui=trace` (the binary crate's name) | `docs/configuration.md` |
| OAuth application | bundled client id `10a4dc40…`, shown on Linear's consent screen as **k1-c/tui** and owned by the upstream author | `src/infra/linear/auth/oauth.rs`, `docs/authentication.md` |
| User agent | none is set; reqwest sends none by default | `src/infra/linear/client.rs` |
| Release archives | `linear-tui-<target>.tar.gz` / `.zip` | `.github/workflows/release-plz.yml` |
| Changelog links | `https://github.com/k1-c/linear-tui` | `cliff.toml` |

`ProjectDirs::from("", "", "lineup")` gives `~/.config/lineup` and
`~/.local/state/lineup` on Linux and `~/Library/Application Support/lineup`
on macOS (the `directories` crate drops empty parts and joins the rest).

## Approaches

### 1. A renamed fork or a new repository

GitHub facts that decide it:

- **Renaming** keeps everything (pull requests, Actions history, releases,
  stars) and redirects the old URLs, web and git, to the new name until a
  repository is created at the old name. Local remotes keep working.
- **A fork stays a fork** after a rename: it still says "forked from
  k1-c/linear-tui". The fork has issues turned off (checked: `has_issues`
  is false), is left out of GitHub's search ranking unless it has more stars
  than its parent, and new pull requests made in the web UI or by `gh pr
  create` are offered against the parent by default, which is an easy way to
  open a pull request on the upstream project by mistake.
- **Detaching** a fork ("leave the fork network") is done by GitHub Support,
  on request, for a repository the requester owns. It keeps the repository,
  its history, pull requests and redirects; only the fork link goes.
- Stars do not move between repositories in any case. The fork has 0.

Options:

- **(a) Rename the fork to `lineup`, then ask GitHub Support to detach it.**
  Keeps the pull request numbers the changelog and specs link to (#10 to #15
  and the open ones), the Actions history, and redirects from
  `jcgruesome/linear-tui`. Costs a support request, answered in days.
- **(b) A new repository `jcgruesome/lineup` with the full history pushed to
  it.** Not a fork from day one, issues on, no support request. Loses the
  pull request pages (#10 to #15 would 404 from the new repository's links),
  the open pull requests have to be recreated, and the old repository needs
  archiving with a pointer.
- **(c) Rename and stay a fork.** Least work; keeps the search and default
  base problems for good.

**Recommendation: (a) (my call).** Rename first, because it is instant and
reversible and the redirects keep every remote working; request the detach
the same day. Turn issues on after the rename. Until the detach lands, pass
`--repo jcgruesome/lineup` to `gh pr create`.

### 2. Moving the folders

- **(a) An explicit `lineup migrate` command.** On first run with only the
  old folders, `lineup` refuses with one message naming the command. The
  copy is something the user ran, and the message is printed before the TUI
  takes the screen. One more step for the user.
- **(b) Automatic copy on first run, with a message.** No extra step. But the
  TUI clears the screen right after, so the message is easily missed; a
  headless agent command (`lineup context`, run by the session hook) would
  copy a user's credentials without them at the keyboard; and a copy that
  fails midway happens inside an unrelated command.
- **(c) Read the old folders when the new ones are missing.** Forbidden by
  the anti-goals.

**Recommendation: (a) (my call).** It is the fail-fast choice, and the
refusal costs one command that the message spells out.

### 3. The environment variables

- **(a) Hard cut.** The app sets and reads only `LINEUP_*`. Every user
  recipe that reads `$LINEAR_TUI_ISSUE` gets an empty string on upgrade,
  which a shell script turns into a wrong `git worktree add` path rather
  than an error. Too sharp.
- **(b) Set both, read only the new, for one minor release.** What the app
  hands to a command (`handoff`, `agents`, `show`, `setup`,
  `worktree_command`, a hosted agent's environment) carries every value
  under both names. What the app reads (`LINEUP_STATE_DIR`) is read only
  under the new name, and the old name set alone is refused, not ignored.
  Recipes keep working for a release while users rename at leisure.
- **(c) Read the old names with a warning.** A warning in a TUI is lost in
  the log; and reading the old name is the silent fallback again, only
  quieter.

**Recommendation: (b) (my call)**, detailed under Design.

## Design

### The credit and the licence

The MIT licence asks for one thing: "The above copyright notice and this
permission notice shall be included in all copies or substantial portions of
the Software." So:

- **`LICENSE`** keeps `Copyright (c) 2026 k1-c` and the permission text
  verbatim. A second line is added above or below it for the work since the
  fork: `Copyright (c) 2026 Lineup contributors` **(my call; the owner may
  put their own name)**. The upstream line is never edited or removed.
- **`README.md`** gets a short "Credits" section: Lineup began as a fork of
  [k1-c/linear-tui](https://github.com/k1-c/linear-tui) by k1-c, under the
  MIT licence; the upstream author is not responsible for Lineup. This is
  where a reader actually sees the credit.
- **`Cargo.toml` `authors`**: there is none today. crates.io no longer shows
  the field, so it is left out **(my call)**. The README section is the
  credit.
- **No `NOTICE` file.** It is an Apache-2.0 convention; MIT does not ask for
  one, and a second place for the same words drifts.
- **Git history** is kept whole, every upstream commit with its author. It is
  the most precise credit there is, and a squash of history would lose it.
- **Old changelog entries** keep their links to `k1-c/linear-tui` pull
  requests: they were released there.
- The plugin manifests' `author` and `homepage` fields name the new owner and
  repository; the README credit covers the origin.

### Config and state: `lineup migrate`

**When `lineup` starts** (every command except `migrate`, `paths`,
`--version`, `--help`, and the hidden `agent host` and `agent launch`, which
run inside a host and are told their state folder), it looks for its own
folders first:

| New config folder | New state folder | Old folders | What happens |
|---|---|---|---|
| exists | any | any | Runs. The old folders are never read. |
| missing | missing | none | A fresh install. Runs as today. |
| missing | missing | exist | Refuses, exit 1, before the terminal is taken: `Found linear-tui's settings in ~/.config/linear-tui. Run "lineup migrate" to copy them to ~/.config/lineup (nothing is moved or deleted), or "lineup migrate --fresh" to start without them.` |
| missing | exists | exist | Same refusal (a state folder alone holds no settings). |

"Old folders exist" means the old config folder exists and holds a
`config.toml` or `tokens.json`. An empty or log-only old folder does not
count, so a user who tried linear-tui once and never signed in is not
stopped.

`LINEUP_STATE_DIR` set means the state folder is the user's choice: only the
config folder is checked.

**`lineup migrate`** copies, never moves:

| Item | Copied | Why |
|---|---|---|
| `config.toml` | yes, byte for byte | Comments and key order are the user's. |
| `tokens.json` | yes, owner-only, unless the bundled OAuth client has changed (see Sign-in) | The sign-in. |
| `config.toml.lock` | no | An empty lock, made on demand. |
| `debug.log` | no | A log of the old program. |
| `workspaces/` (remembered views) | yes, the closed snapshots | So Lineup opens where linear-tui was left. |
| `<pid>.control` files | no | They belong to running processes. |
| `agents/` | no | Sockets and locks of live hosts. |
| `handoff/` | no | Transient: prompts kept a day, launch files read once. |
| `herdr/` | no | The plugin's mailbox; the renamed plugin starts it afresh. |

On macOS the config and state folders are one folder, so the table applies to
one copy.

Rules:

1. **Refuse while linear-tui is running.** If any old `<pid>.control` names a
   live process, or any old `agents/*.sock` answers, `migrate` stops and
   names them: `linear-tui is still running (pid 48213); quit it first` or
   `ENG-42 has an agent hosted by linear-tui; let it finish or run
   "linear-tui agent stop ENG-42"`. Copying under a live process copies a
   half-written snapshot, and leaves hosts the new binary cannot see.
2. **Refuse when the new config folder exists.** `Lineup already has
   settings in ~/.config/lineup; nothing was copied.` No merge, no
   overwrite. To redo it, the user moves that folder away themselves.
3. **All or nothing.** Everything is copied into a sibling temporary folder
   (`lineup.migrating-<pid>`), checked (the copied `config.toml` parses as a
   config), and renamed into place in one step. On any failure the temporary
   folder is removed and the error names the file. The old folders are
   untouched in every case.
4. **Say what was done and what still points at the old name.** It prints the
   files copied and, for each setting whose value mentions `LINEAR_TUI_` or
   runs `linear-tui` (the `handoff`, `agents`, `show`, `setup` and
   `worktree_command` strings, globally and per workspace), one line naming
   the key. It does not rewrite them: they keep working for one release (see
   the variables), and the user decides.
5. **Leave a record.** It writes `migrated-from` in the new config folder: the
   old paths and the date. `lineup paths` prints it, and prints
   `linear-tui's folders are still at …; Lineup does not read them` while the
   old folders exist, so a user knows where to clean up.

**`lineup migrate --fresh`** writes only the `migrated-from` record (saying
nothing was copied), so the start check passes and the user signs in anew.

**Use case and command line.** Migration is a use case of the `settings`
aggregate (its rules in the doc comment, a test per rule, as
`docs/development.md` asks), and `lineup migrate` is its command, named on
its `Covers:` line. The TUI never migrates.

### Sign-in

- There is no keychain entry to move. `tokens.json` and the API key in
  `config.toml` are files, and `migrate` copies them.
- Tokens are bound to the OAuth application that issued them: a refresh with
  another client id fails. `tokens.json` does not record which client issued
  each token. Two changes follow:
  - From the rename on, each account in `tokens.json` records its
    `client_id`. An account without one was issued by the upstream bundled
    client.
  - If the owner registers Lineup's own OAuth application (see "For the owner
    to decide"), `migrate` does not copy OAuth accounts issued by another
    client: it copies the API key and the rest, and says `Your browser
    sign-in was made through linear-tui's Linear application. Run "lineup
    auth login" to sign in through Lineup's.` If the bundled client stays the
    same, the tokens are copied and keep working.
- `LINEAR_CLIENT_ID` and `LINEAR_CLIENT_SECRET` keep their names: they name
  Linear's concept, not the app.

### Environment variables

Every `LINEAR_TUI_*` name in the integration branch:

| Old name | New name | Set by | Read by |
|---|---|---|---|
| `LINEAR_TUI_ISSUE` | `LINEUP_ISSUE` | the app, for `handoff`, `show`, the launcher's `setup` and `worktree_command`, and every hosted agent's environment (`host/pty.rs`) | user recipes, `examples/handoff/*.sh`, agents |
| `LINEAR_TUI_TITLE` | `LINEUP_TITLE` | the app (`handoff`, launcher) | recipes, `examples/handoff/README.md` |
| `LINEAR_TUI_URL` | `LINEUP_URL` | the app (`handoff`) | recipes |
| `LINEAR_TUI_BRANCH` | `LINEUP_BRANCH` | the app (`handoff`, launcher) | recipes, `cmux.sh`, `host.sh`, docs' worktree example |
| `LINEAR_TUI_SLUG` | `LINEUP_SLUG` | the launcher (`setup`, `worktree_command`) | user `setup` and `worktree_command` strings |
| `LINEAR_TUI_PROMPT_FILE` | `LINEUP_PROMPT_FILE` | the app (`handoff`) | recipes, `cmux.sh`, `host.sh` |
| `LINEAR_TUI_WORKSPACE` | `LINEUP_WORKSPACE` | the app (`handoff`, `show`) | recipes, `cmux.sh`, `host.sh` |
| `LINEAR_TUI_AGENT` | `LINEUP_AGENT` | the app (`handoff`, with an agent set); also set by users in their shell profile for the older recipes, which default it to `claude` | `host.sh`, `cmux-agents.sh` |
| `LINEAR_TUI_AGENT_COMMAND` | `LINEUP_AGENT_COMMAND` | the app (`handoff`) | `host.sh` |
| `LINEAR_TUI_AGENT_PROFILE_VAR` | `LINEUP_AGENT_PROFILE_VAR` | the app (`handoff`, with a profile) | `cmux.sh`, `host.sh` |
| `LINEAR_TUI_AGENT_COMMANDS` | `LINEUP_AGENT_COMMANDS` | the app (`agents` command, `src/infra/agents.rs`) | `cmux-agents.sh`, user `agents` commands |
| `LINEAR_TUI_PANE` | `LINEUP_PANE` | the app (`show`) | `cmux-show.sh`, user `show` commands |
| `LINEAR_TUI_STATE_DIR` | `LINEUP_STATE_DIR` | users and tests; the app on every host it spawns (`spawn.rs`); the app on a cmux workspace it opens (`--env`); `demo/record.sh` | **the app** (`state_dir`), the launcher |
| `LINEAR_TUI_DOCK_FOCUS` | `LINEUP_DOCK_FOCUS` | the user (shell profile) | `examples/handoff/cmux-show.sh` only |
| `LINEAR_TUI_BIN` | `LINEUP_BIN` | the user, in the herdr plugin's `config.env` | `herdr-plugin/lib.sh`, `open.sh`, the pane command |
| `LINEAR_TUI_OPEN` | `LINEUP_OPEN` | `herdr-plugin/open.sh` | the herdr pane command |

(`LINEAR_TUI_HERE` in `src/infra/cmux/mod.rs` is a test constant, not a
variable; it is renamed with the code.)

The rule, for the first Lineup release (my call):

1. **What the app hands out, it hands out under both names.** Every command
   the app runs, and every hosted agent, gets each value as `LINEUP_X` and as
   `LINEAR_TUI_X`, equal. One function builds the pairs, so the two can never
   differ; a test checks every `LINEUP_` variable the app sets has its twin.
2. **What the app reads, it reads only under the new name.** If
   `LINEAR_TUI_STATE_DIR` is set and `LINEUP_STATE_DIR` is not, `lineup`
   refuses: `LINEAR_TUI_STATE_DIR is set, but Lineup reads LINEUP_STATE_DIR;
   rename it.` If both are set and differ, it refuses too. Equal values pass.
   Nothing is guessed.
3. **The plugins and examples move to the new names at once.** They ship in
   the same commit as the binary that sets the new names. `herdr-plugin`
   refuses, in the same words, when `LINEAR_TUI_BIN` is set in its
   `config.env` and `LINEUP_BIN` is not.
4. **The next minor release stops setting the old names.** A follow-up issue
   tracks it; the changelog of the first release says when.

What breaks, said in the changelog:

- A shell profile exporting `LINEAR_TUI_STATE_DIR`: refused on first run,
  with the fix in the message.
- A shell profile exporting `LINEAR_TUI_AGENT` or `LINEAR_TUI_DOCK_FOCUS` for
  an old copy of an example recipe: still works for the recipes the user has
  (they read the old name), and the new examples read the new name.
- A user's recipe reading `$LINEAR_TUI_ISSUE`: works for one release, then
  gets nothing. `lineup migrate` and `lineup config list` name the settings
  that mention the old prefix, so they can be found before then.

### Other runtime names

**The binary.** `[[bin]] name = "lineup"` in a package named `lineup-tui`.
The binary crate is then `lineup`, so the log filter becomes
`RUST_LOG=lineup=trace`, the tests' `env!("CARGO_BIN_EXE_linear-tui")` becomes
`CARGO_BIN_EXE_lineup`, and `lineup --version` prints `lineup 0.14.0`.

**Hosts and launchers across an upgrade.** A host runs
`current_exe() agent host …`, and a built-in hand-off's host runs
`<exe> agent launch <file> -- …`, both with the state folder passed in
`LINEAR_TUI_STATE_DIR` and absolute. So a host started by linear-tui keeps
running the linear-tui program, in linear-tui's state folder, until its
agent exits, whatever is installed afterwards:

- On Unix, uninstalling or replacing the old binary does not stop it: the
  running process keeps its program open. The launcher runs once at start, so
  nothing re-invokes the old path later.
- `lineup` does not see it: it lists `~/.local/state/lineup/agents`, not the
  old folder. That is why `migrate` refuses while an old host answers (rule
  1), and why the refusal names `linear-tui agent stop`.
- An agent started by linear-tui was told to run `linear-tui issue show …` in
  its first message. If the old binary has been uninstalled, that command
  fails in the agent's terminal. The upgrade notes say: finish or stop
  running agents before uninstalling linear-tui.
- A host started by `lineup` is told `LINEUP_STATE_DIR` and runs the hidden
  commands under `lineup`. The hidden commands keep their spelling (`agent
  host`, `agent launch`); only the program name changes.

**Sockets, locks, control files.** Their names carry no app name (`<ISSUE>.sock`,
`<ISSUE>.lock`, `<pid>.control`, `config.toml.lock`); only the folder they sit
in changes. Socket paths get shorter by five bytes on macOS, which only helps
the 104-byte limit.

**Remembered views.** The format carries no app name and stays at `version: 1`.
A running linear-tui and a running Lineup in the same repository do not see
each other's snapshots; `lineup context` reports only Lineup.

**herdr plugin.** Id `jcgruesome.lineup` (herdr ids are owner-dot-name), name
and pane title `Lineup`, actions `jcgruesome.lineup.open`, `.deliver`,
`.open-link`; `DELIVER` in `src/infra/herdr.rs` changes in the same commit.
Installed with `herdr plugin install jcgruesome/lineup/herdr-plugin`. The
plugin's `version` goes to the next minor (0.5.0) so
herdr sees an upgrade. A user who keeps the old plugin with the new binary
gets the existing refusal (`the Lineup herdr plugin did not run: …`) when
notes are delivered; their herdr key binding naming `k1-c.linear-tui.open`
must be edited by hand, and `docs/herdr.md` says so in an "Upgrading from
linear-tui" note.

**Agent plugin.** Name `lineup` in both marketplaces
(`claude plugin marketplace add jcgruesome/lineup`, `claude plugin install
lineup@lineup`), the skill folder moves to `agent-plugin/skills/lineup/`, the
hook runs `command -v lineup` and `lineup context`. Both `plugin.json`
versions go to the next minor. The old plugin, if left installed, keeps
calling `linear-tui` and goes quiet once that is uninstalled (its hook
already exits silently without the binary), so nothing misleads the agent.

**Window title.** `Lineup`.

**User agent.** None is sent today. Sending `lineup/<version>` would let
Linear tell the client apart; it is a behaviour change, so it is a separate
small pull request after the rename, not part of it (my call).

**Keychain.** None is used; nothing to rename.

### Releasing through release-plz

**Why it fails today.** Every run since the fork ends in:

```
ERROR Failed to open PR
"message": "GitHub Actions is not permitted to create or approve pull requests."
HTTP status client error (403 Forbidden) for url (https://api.github.com/repos/jcgruesome/linear-tui/pulls)
```

The repository's workflow permissions are read-only by default with
"Allow GitHub Actions to create and approve pull requests" off
(`can_approve_pull_request_reviews: false`). release-plz pushes its
`release-plz-<timestamp>` branch first and then fails to open the pull
request, so each push to `main` leaves a branch behind: six so far. The
workflow's own `permissions:` block cannot override that repository setting.

Behind that first failure are three more, which would show once it is fixed:

1. **No `CARGO_REGISTRY_TOKEN` secret** (the repository has no secrets at
   all), so the `release` step could not publish.
2. **The crate name.** release-plz compares against crates.io's
   `linear-tui`, which is the upstream author's crate (0.13.1, 23 versions).
   A token from the owner cannot publish it, and should not.
3. **The repository URL.** `Cargo.toml` `repository` and `homepage`, and
   `cliff.toml`'s `remote_url`, point at `k1-c/linear-tui`.

**What it needs (owner's actions, in this order):**

- After the rename pull request merges and before the first release PR is
  merged: Settings, Actions, General, Workflow permissions, turn on "Allow
  GitHub Actions to create and approve pull requests".
- A crates.io API token scoped to `publish-new` and `publish-update` for the
  crate `lineup-tui`, saved as the repository secret `CARGO_REGISTRY_TOKEN`.
  After the first publish, crates.io trusted publishing (GitHub OIDC, which
  release-plz supports with `id-token: write`) can replace the token; trusted
  publishing is set up on an existing crate, so the first publish needs the
  token.
- Delete the leftover `release-plz-*` branches (all are from failed runs;
  none has a pull request).

**Stop the failing runs now.** A first small pull request makes the
release-plz job run only `if: github.repository == 'jcgruesome/lineup'`. It
skips on the fork as it is named today, and starts working the moment the
repository is renamed, with no further change (my call).

**The first release under the new name.**

- **Version: 0.14.0, continuing (my call).** The CHANGELOG, the docs, and an
  error message (`install a Linux or macOS release binary newer than 0.13.1`)
  already count from linear-tui's versions; a user moving over reads 0.14.0
  as "the next one". Restarting at 0.1.0 would make those references wrong
  and look like a step back; 1.0.0 promises a stability nobody has decided.
  The rename is a breaking change (`feat!`), which release-plz bumps as a
  minor while the crate is 0.x.
- **How the number gets there.** release-plz compares local packages with
  what crates.io holds; `lineup-tui` has nothing there, so its `release`
  step publishes the version in `Cargo.toml` as it stands. Whether
  `release-pr` bumps an unpublished package's version is not something its
  documentation states. The builder checks with `release-plz update` on the
  rename branch. If it would leave 0.13.1, the rename pull request sets
  `version = "0.14.0"` by hand in a commit of its own, with the reason in the
  message. AGENTS.md's "never edit the version by hand" exists so the hand
  bump never collides with release-plz's pull request; with no registry
  baseline there is none to collide with. This is the one exception.
- **Changelog.** History stays. The 0.14.0 entry opens with a "Renamed to
  Lineup" paragraph (what changed, `lineup migrate`, the variable rule, the
  plugin reinstall commands), written by hand into release-plz's pull request
  before merging, as release notes are. `cliff.toml`'s `remote_url` points at
  `jcgruesome/lineup` from then on.
- **Tags.** release-plz's default for a single package, `v0.14.0`. The fork
  has no tags yet (upstream's were never pushed to it), so there is nothing to
  clash with.
- **What it publishes, and the order.** Today: `release-plz release` creates
  the tag and GitHub release and publishes to crates.io; only then does the
  `build` job build and upload the binaries. A failed binary build leaves a
  crate on crates.io and a release with no binaries, and a crates.io version
  cannot be withdrawn, only yanked.

  Options: (i) keep the order and prove the builds before the merge; (ii)
  have release-plz create the tag and release only, build, then run
  `cargo publish` in a last job; (iii) move to cargo-dist, which orders
  this itself. (ii) fights release-plz's model and means maintaining the
  publish step ourselves; (iii) replaces a working pipeline.

  **Recommendation: (i) (my call).** The release PR already runs the
  end-to-end tests before it is merged. Add to `ci.yml`, run on every pull
  request including the release PR: the release build for all four release
  targets exactly as `release-plz.yml` builds them (today's `release-build`
  job covers Linux and macOS on their native architecture only; it gains
  `x86_64-apple-darwin` and `x86_64-pc-windows-msvc`), and `cargo publish
  --dry-run --locked`, which packages the crate and builds it from the
  package as crates.io will. Then the release PR is merged only when every
  build that publishing depends on has already passed, and a binary build
  failing after publishing needs a runner failure, which a re-run fixes.

### Binaries and install methods

The release binaries with the embedded terminal are designed and built on the
integration branch: `release-plz.yml` builds Linux and both macOS targets
with `--features agent-terminal` (Zig 0.17 on Linux, a prebuilt library on
macOS), Windows without it. The rename changes only the archive names:
`lineup-<target>.tar.gz` with a `lineup` binary inside, and
`lineup-x86_64-pc-windows-msvc.zip`, each with its `.sha256`.

Install methods, as the README will list them:

1. **`cargo install lineup-tui`** installs the `lineup` command, without the
   embedded terminal; `cargo install lineup-tui --features agent-terminal`
   with it (Rust 1.96, and Zig on Linux), as today.
2. **A download** from the GitHub release.
3. **Homebrew**, later (below).

**The Homebrew tap, designed.**

- Repository `jcgruesome/homebrew-tap`, so the command is `brew install
  jcgruesome/tap/lineup`. One tap for anything the owner ships later; a tap
  named `homebrew-lineup` would read `jcgruesome/lineup/lineup`.
- Formula `Formula/lineup.rb`: a binary formula, not a source build (a source
  build on Linux would need Zig for the embedded terminal). `on_macos` with
  `on_arm` and `on_intel` URLs to the two Apple archives, `on_linux` with
  `on_intel` to the Linux one; each with its sha256 from the release's
  `.sha256` file; `bin.install "lineup"`; `test do` runs `lineup --version`
  and checks the version. `license "MIT"`, `homepage` the repository.
- Updating it: a job after `build` in `release-plz.yml`, run only when a
  release was created. It reads the four `.sha256` files from the release,
  renders the formula from a template kept in this repository, and pushes a
  commit to the tap with a fine-grained token (`HOMEBREW_TAP_TOKEN`,
  contents write on the tap only). The tap's own CI runs `brew test` and
  `brew audit --strict` on the commit.
- A first version needs: the empty tap repository, the token secret, and one
  formula written by hand for the first Lineup release, to prove the template.
- Linux on ARM has no binary, so the formula has no `on_arm` under Linux and
  says so.

**Recommendation: the tap ships later, as its own issue (my call).** It
depends on a published release with binaries, and the first release is
where the pipeline is proven. It is worth doing soon: for a terminal app on
macOS it is the expected install, and it gives macOS users the embedded
terminal without Rust or a download.

### The rename as a change to the code

**What changes:**

- `Cargo.toml`: `name = "lineup-tui"`, `[[bin]] name = "lineup", path =
  "src/main.rs"`, `description` (the tagline), `repository` and `homepage`
  to `https://github.com/jcgruesome/lineup`, keywords kept. `Cargo.lock`
  regenerated by cargo, never by the script.
- Every `linear-tui`, `linear_tui`, `LINEAR_TUI_` in `src/`, `tests/`,
  `docs/` (outside `docs/superpowers/`), `examples/`, `herdr-plugin/`,
  `agent-plugin/`, `.claude-plugin/`, `.agents/`, `demo/`,
  `.github/workflows/`, `README.md`, `AGENTS.md`, `CLAUDE.md`, `cliff.toml`,
  and `.claude/skills/` (only `release` and `verify` could mention it).
- `git mv agent-plugin/skills/linear-tui agent-plugin/skills/lineup`.
- The state and config folder name, which comes from the `ProjectDirs`
  calls in `config.rs`, `logging.rs` and `snapshot/files.rs`. A first hand
  commit puts the app's runtime names in one module (`src/name.rs`: the
  folder name, the old folder name, the variable prefixes, the herdr id,
  the window title), so the three calls cannot drift and the migration has
  the old name in one place.

**What must not change:**

- `LICENSE`'s upstream copyright line; the README's credit to k1-c.
- `CHANGELOG.md` entries before 0.14.0, and their `k1-c/linear-tui` links.
- Everything under `docs/superpowers/`: records of their time. (This
  document included.)
- Linear the product: `Linear`, `linear.app`, `api.linear.app`,
  `LINEAR_CLIENT_ID`, `LINEAR_CLIENT_SECRET`, `LINEAR_E2E_*`, and words like
  "linear" in prose. The script's patterns only match the hyphenated,
  underscored, and prefixed forms, never `linear` alone.
- The migration's own references to the old names (the old folder, the old
  variables), which are added after the scripted commit.

**How, reviewably.** The rename pull request has these commits, in order:

1. `refactor: name the app's folders, variables and plugin id in one place`
   (by hand, no behaviour change). Could also be its own earlier pull
   request.
2. `refactor!: rename linear-tui to lineup` (scripted, nothing else). The
   commit message holds the script, so a reviewer can rerun it and diff:

   ```sh
   files=$(git ls-files | grep -v -e '^CHANGELOG.md$' -e '^LICENSE$' \
     -e '^docs/superpowers/' -e '^Cargo.lock$' -e '\.gif$' -e '\.png$')
   # Order matters: the specific forms before the general ones.
   perl -pi -e '
     s{cargo install linear-tui}{cargo install lineup-tui}g;
     s{crates\.io/crates/linear-tui}{crates.io/crates/lineup-tui}g;
     s{img\.shields\.io/crates/v/linear-tui}{img.shields.io/crates/v/lineup-tui}g;
     s{k1-c\.linear-tui}{jcgruesome.lineup}g;
     s{k1-c/linear-tui}{jcgruesome/lineup}g;
     s{LINEAR_TUI_}{LINEUP_}g;
     s{linear_tui}{lineup}g;
     s{linear-tui}{lineup}g;
   ' $files
   git mv agent-plugin/skills/linear-tui agent-plugin/skills/lineup
   ```

   followed by `cargo build` to refresh `Cargo.lock`.
3. Hand commits, each small: `Cargo.toml` package name back to `lineup-tui`
   and the `[[bin]]` table (the script makes the package `lineup`); the
   README's tagline, disclaimer and Credits, and its links back to upstream
   where they are credit; `LICENSE`'s added line; "Lineup" capitalised where
   prose names the app (code spans stay `lineup`); plugin `author` and
   version bumps; herdr `name` and titles.
4. `feat(settings): copy linear-tui's settings with "lineup migrate"`, with the
   start check, its use case, rules and tests.
5. `feat(agent): hand variables out under both names for one release`, with
   the `LINEUP_STATE_DIR` refusal.

Commits 2 to 5 land together in one pull request, so `main` never holds a
`lineup` that ignores an existing user's folders. The squash merge gives one
changelog entry; the pull request title is `feat!: rename to Lineup, with a
one-time migration from linear-tui`.

## Order of work

`main` builds and passes at every step; nothing is released until step 6.

1. **This design** (docs only).
2. **`ci: run release-plz only in the renamed repository`**, plus the
   four-target release build and `cargo publish --dry-run` in `ci.yml`. Can
   merge now: stops the failing runs and the branch litter.
3. **The waiting pull requests merge** (the integration branch's work).
4. **Owner: rename the repository** to `jcgruesome/lineup`, request the
   detach, turn on issues. Remotes keep working through the redirect.
5. **The rename pull request** (commits 1 to 5 above). Its CI proves the
   renamed binary, the migration, the archives, and the crate packaging.
6. **Owner: release.** Turn on "Allow GitHub Actions to create and approve
   pull requests", add `CARGO_REGISTRY_TOKEN`, delete the old
   `release-plz-*` branches. release-plz opens `chore: release v0.14.0`;
   the end-to-end tests and the builds run on it; the owner edits in the
   rename paragraph and merges. Then crates.io trusted publishing replaces
   the token.
7. **Follow-ups, each its own issue:** the Homebrew tap; stop setting the
   `LINEAR_TUI_*` twins in the next minor; send a user agent; register
   Lineup's own OAuth application if the owner chooses to.

## For the owner to decide

1. **The OAuth application.** Keep the bundled client (the consent screen
   says **k1-c/tui**, an application the upstream author owns and could
   change or delete) or register Lineup's own, named "Lineup" (Linear's
   naming rule forbids "Linear" in it). **Recommend: register Lineup's own
   before the first release.** It changes: `DEFAULT_CLIENT_ID`,
   `docs/authentication.md`, and existing browser sign-ins, which do not
   move and need one `lineup auth login` (the migration says so). Keeping
   the upstream client changes nothing now, and leaves Lineup's sign-in in
   someone else's hands.
2. **Rename the fork or start a new repository.** Recommend rename, then
   detach (Approaches, 1). A new repository changes: the open pull requests
   are recreated there, and old pull request links stop resolving.
3. **The copyright line for the fork's work.** "Lineup contributors" or the
   owner's name. Either satisfies the licence; the upstream line stays.
4. **Version 0.14.0 or a restart.** Recommend 0.14.0. A restart at 0.1.0
   changes the error message that names 0.13.1 and the docs that count from
   it.
5. **Migration by command or automatic.** Recommend `lineup migrate`.
   Automatic changes: no refusal on first run, a copy made by whatever
   command runs first (possibly an agent's), and a message the TUI may hide.
6. **How long the old variable names are set.** Recommend one minor release.
   Longer changes nothing in the design but the follow-up's date.
7. **The legal questions on the name** (see Research): whether to ask Linear
   for written confirmation, and whether to run a trademark search before
   publishing. Publishing on crates.io cannot be undone; a yank keeps the
   name taken.
8. **The tagline and disclaimer wording.** Proposed: tagline "Lineup: an
   unofficial terminal client for Linear", and in the README "Lineup is an
   independent project. It is not affiliated with or endorsed by Linear."
9. **The Homebrew tap in this issue or later.** Recommend later.

## Research before the first release

Checked 2026-12-06. **This is not legal advice.** It is a plain search of
public pages and registries.

**Linear's guidelines for third-party names.**

- Linear's developer documentation used to have a "Brand Guidelines" page
  (`developers.linear.app/docs/brand/brand-guidelines`). That address now
  redirects to `linear.app/developers`, which has no brand page. Its last
  archived text
  ([Wayback, 2025-04-22](http://web.archive.org/web/20250422084118/https://developers.linear.app/docs/brand/brand-guidelines))
  says, for "apps and integrations that work with Linear": "Use a unique
  name for your application or integration"; "Do not use "Linear" in the
  name of your application or integration"; "Clearly state that the
  integration is built by you — and not Linear"; "Do not use a name that is
  confusingly similar to Linear or infringes on any other trademarks". On
  the logo: "please refrain from using it as the main identifier for your
  app or integration". And: refrain from "official Linear integration" or
  "verified Linear app". (The em dash is Linear's, quoted as written.)
  Nothing replacing or withdrawing that page was found.
- [linear.app/brand](https://linear.app/brand): the graphics may not be
  displayed "in a way that implies a relationship, affiliation, or
  endorsement by Linear", nor used "as part of your own product, business,
  or service's name". "Linear" is one word with a capital L. Nothing on "for
  Linear" or "unofficial".
- [linear.app/terms](https://linear.app/terms): Linear owns its marks
  (section 1.3); "Linear may also suspend Customer's access to the API or
  cease providing the API at any time" (2.3); "Linear does not endorse such
  Third-Party Applications" (3). No clause on naming third-party products.
- [Integration Directory](https://linear.app/developers/integration-directory):
  "We generally do not accept scripts, low-effort/vibe coded or apps built
  by hobbyists."
- Linear also refuses "Linear" in an OAuth application's name, which is why
  the bundled application is called k1-c/tui (`docs/authentication.md`).
- Practice: some third-party clients put "linear" in the name
  (schpet/linear-cli, k1-c/linear-tui); others take a neutral name and say
  "for Linear" or "unofficial" (runpantheon/ltui, "A fast, beautiful TUI for
  Linear"; markmarkoh/lt, "An unofficial TUI application to view & interact
  with Linear.app issues"). No public record of enforcement either way was
  found, which proves nothing.

Reading (not legal advice): the old name broke the "no Linear in the name"
rule; "Lineup" does not. "for Linear" and "unofficial" in a tagline match
"clearly state that the integration is built by you". The open question is
"confusingly similar": "Lineup" shares "Line" with "Linear", though it is an
ordinary English word. Do not use Linear's logo or a look-alike in the icon,
README or screenshots' framing.

**Other uses of "Lineup".**

- crates.io: [`lineup`](https://crates.io/api/v1/crates/lineup) is taken (a
  string-formatting library, 2023), which is why the crate is `lineup-tui`;
  `lineup-tui` is free. Nothing else related.
- npm: [`lineup`](https://registry.npmjs.org/lineup) is a dormant CLI-helper
  package (2022). PyPI: `lineup` is a traceback formatter.
- Homebrew: no formula or cask named `lineup`
  ([formula](https://formulae.brew.sh/api/formula/lineup.json),
  [cask](https://formulae.brew.sh/api/cask/lineup.json) both 404).
- A `lineup` command already exists in one distribution: ALT Linux packages
  `lineup`, "a tool for running tasks on workers"
  ([Repology](https://repology.org/api/v1/project/lineup)). A distro package
  of Lineup would clash there.
- GitHub: about 4,500 repositories with "lineup" in the name; the best known
  is [lineupjs](https://github.com/lineupjs/lineupjs), a data-visualisation
  library. None is a Linear client or an issue tracker.
- Commercial: Lineup.ai (restaurant scheduling software,
  [G2](https://www.g2.com/products/lineup-ai/reviews)); "The Lineup", a
  timeline feature inside Basecamp (project management, the nearest field;
  its page did not load when checked); several to-do apps named LineUp in
  the App Store
  ([one](https://apps.apple.com/us/app/lineup-focus-timer-to-dos/id1667378088)).
- No trademark database was searched. A registered "LINEUP" mark in the
  software classes (9 and 42) is plausible given the products above. The
  owner can search [USPTO](https://tmsearch.uspto.gov),
  [TMview](https://www.tmdn.org/tmview/) (EU and national offices) and
  [WIPO's Brand Database](https://branddb.wipo.int).

**What remains for the owner.** Whether to ask Linear (the brand page names
hello@linear.app) to confirm "Lineup" with "an unofficial client for
Linear"; whether to run or commission a trademark search, above all against
Lineup.ai and Basecamp's feature; accepting the ALT Linux command clash.
These are decisions or legal questions, not engineering ones.

## Left to the builder

- Where in `main` the start check runs (before `TerminalGuard::enter`, after
  argument parsing), and the exact wording of the refusals, within the
  meaning above.
- How `migrate` finds a live old process (the pid in the control file, then a
  connection to the port) and a live old host (a connection to the socket,
  with a short limit).
- Whether `src/name.rs` lands as its own pull request before step 3 or as
  commit 1 of the rename.
- Confirming with `release-plz update` what version release-plz proposes for
  the unpublished crate, and only then deciding whether the hand bump is
  needed.
- The formula template's format, when the tap is built.
- Whether the Windows build in `ci.yml` reuses the release job's steps by a
  reusable workflow or by copying; copying matches the file today.

## Risks, gaps, elevation

**Risks**

- **A missed name.** A `linear-tui` left in a message or help text is
  cosmetic; one left in a path or variable is a bug. The scripted commit
  plus a test that greps the built binary's help and `paths` output for
  `linear-tui` (outside the migration's messages) catches both.
- **The script over-reaches.** `linear-tui` inside an upstream credit or an
  old changelog link would be rewritten. The exclusions cover `CHANGELOG.md`,
  `LICENSE` and `docs/superpowers/`; the README credit is written after the
  script, by hand.
- **A half migration.** A crash between copying and renaming leaves
  `lineup.migrating-<pid>`, which the next `migrate` removes before starting.
  The old folders are untouched either way.
- **Tokens that stop refreshing** if the OAuth client changes and the record
  of which client issued a token is wrong. Recording `client_id` from the
  rename on, and refusing to copy accounts from another client, keeps that
  from failing silently.
- **Publishing the wrong thing.** A crates.io publish cannot be undone. The
  dry-run in CI and the release PR's end-to-end tests are the guard; the
  owner merges.
- **The redirect is lost** if anyone ever creates `jcgruesome/linear-tui`
  again. Nobody should.

**Gaps**

- Windows users have no `migrate` test on a real Windows folder layout
  (`directories` puts it under `%APPDATA%`); the logic is the same, the
  paths are not exercised in CI beyond the build.
- No Linux ARM binary, so no Homebrew on Linux ARM and no download there.
- macOS binaries are not signed or notarised; a browser download is
  quarantined by Gatekeeper. Homebrew formulas are not, which is another
  reason for the tap.
- A user's own scripts outside `config.toml` that read `LINEAR_TUI_*` cannot
  be found by `migrate`; only the changelog and one release of twins protect
  them.
- Users of the upstream `linear-tui` crate are not told Lineup exists; that
  is the upstream author's channel, not this project's.

**Elevation**

- `lineup doctor`: one command that checks the binary, the folders, the
  sign-in, the plugins and the variables, and prints what an upgrade left
  behind. Most of it falls out of `migrate` and `paths`.
- A courtesy note to the upstream author before the first release, with a
  link to the credit.
- Offer `lineup migrate` from the TUI's sign-in screen when old folders exist,
  so a person who never reads stderr still gets it (the refusal stays for
  every other command).
- cargo-binstall metadata in `Cargo.toml` (`[package.metadata.binstall]`
  pointing at the release archives), so `cargo binstall lineup-tui` fetches
  the binary with the embedded terminal instead of compiling.
- Sign the macOS binaries once an Apple developer account exists.

## Calls the author made

1. Rename the fork and ask for it to be detached, rather than a new
   repository.
2. The added copyright line reads "Lineup contributors".
3. No `authors` in `Cargo.toml`, no `NOTICE` file; the README carries the
   credit.
4. Migration by an explicit `lineup migrate`, with a refusal on first run;
   `--fresh` to start without the old settings.
5. `migrate` copies config, tokens and remembered views; never logs, locks,
   sockets, hand-off files or herdr files; refuses while linear-tui runs or
   when Lineup already has settings.
6. Variables: set under both names for one minor release, read only under the
   new name, the old name alone refused.
7. Accounts in `tokens.json` record their `client_id` from the rename on.
8. herdr plugin id `jcgruesome.lineup`; agent plugin name `lineup`.
9. The user agent is a separate pull request.
10. Gate release-plz on the repository name now, so the fork stops failing.
11. Version 0.14.0, continuing linear-tui's numbering.
12. Keep release-plz's publish-then-build order, and prove all four builds
    and the package on every pull request instead.
13. The Homebrew tap is `jcgruesome/homebrew-tap`, a binary formula, updated
    by the release workflow, shipped as a later issue.
14. One rename pull request holding the scripted commit, the hand edits, the
    migration and the variable rule, so `main` never ignores an existing
    user's folders.
