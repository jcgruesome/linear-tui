# Headless commands

`lineup context`, `lineup issue …`, and the commands for projects,
milestones, teams, cycles, views, and favorites run without the TUI. They are
how a coding agent reads what you are looking at in Lineup and does
whatever you can do in the TUI, on Linear itself, using the credentials `lineup auth` set up and the same request
code as the TUI, so there is no second client and no second sign-in. They act
in the workspace in use ([authentication.md](authentication.md#several-workspaces)).
`lineup tui …` goes further and works the running TUI itself, and
`lineup --headless` runs one for agents alone. `lineup agent …` runs
coding agents in host processes of Lineup's own.

This document defines the contract. Output is meant for agents first:

- **Markdown by default**: plain, stable, and short enough to paste into a
  prompt. Headings and the `- Name: value` lines below stay as documented.
- **`--json`** for scripts. Fields are only ever added.
- **Errors** go to stderr, prefixed `Error:`, with exit status 1. Nothing
  prompts: the commands do not wait for a person at the keyboard.

An `<ID>` is an identifier in any case (`ENG-123`, `eng-123`), an issue URL
(`https://linear.app/<org>/issue/ENG-123/…`), or an issue UUID. An argument
given as `-` is read from stdin, so a multi-line body needs no quoting; only
one argument of a command can be `-`.

## `lineup open <ID>`

Not headless: starts the TUI on that issue, over the team's issue list,
instead of reopening the remembered view. The herdr plugin's link handler uses
it.

## `lineup tui <command> [--json] [--workspace <path>]`

Works the Lineup running in this repository (or in `--workspace`) the way
a person does: read the screen, press keys, run a command. Each command waits
until Linear has answered what it asked for — up to 15 seconds, after which
the screen is reported still loading — and prints the screen it leads to.

| Command | Does |
| --- | --- |
| `tui screen` | Nothing; reports the screen |
| `tui press <keys>` | Presses keys: plain characters one by one (`gm` is `g`, `m`), named keys in brackets — `<Enter>` `<Esc>` `<Tab>` `<S-Tab>` `<C-k>` `<A-Enter>` `<F5>` `<Space>` `<Up>` … |
| `tui type <text>` | Types into the field that has focus (`-` reads stdin) |
| `tui run <title>` | Runs the command palette entry of that title, in any case, `…` optional; part of a title will do when it names one entry |
| `tui open <ID>` | Opens an issue over whatever is on screen |
| `tui quit` | Quits Lineup; prints `Lineup quit` |

````markdown
# lineup screen

- Showing: Engineering › Issues
- Focus: issue_list
- Issue: ENG-42 Checkout fails on empty cart

```text
<the frame, one line per row>
```

Keys here: `Enter` open · `^K` commands · `s/p/a` status/priority/assignee · …

## Commands here

- Change status… (`s`)
- Go to my issues (`g m`)
- …
````

- `- Focus:` is where keys go: a screen (`issue_list`, `issue_detail`,
  `project_list`, …, `settings`), the `sidebar`, a text field (`comment field`,
  `new issue: title`, `setting field`, …), `go_to` while a `g` chord waits
  for its key, or `agent_pane` while an agent's pane has the keys (no key is
  offered then).
- `- Open:` names what is open over the screen: a picker (`status picker`),
  the command palette, the help, or an error — which any key dismisses.
- `- Issue:` is the issue under the cursor, or open.
- `- Pane:` is the issue whose agent's pane is open, even while it opens or
  after its agent has ended. What the agent drew is never reported: in the
  frame, every reply shows the pane's area, title included, as one line,
  `ENG-42: an agent's terminal, shown only to the person at the keyboard`
  on its first row, and the rest blank. Anything Lineup draws over the
  pane (an error, the help, a picker) reads as drawn.
- `- Status:`, `- Error:`, `- Loading:`, and `- Notes:` appear when there is
  something to say. `- Held:` lists what a headless instance did not do at
  the desktop: a page it would have opened in a browser, text it would have
  copied, a build command it would have run.
- `## Commands here` lists the palette entries that apply, with the keys
  that run them too.

With `--json`: `{ showing, lines, width, height, focus, overlay, issue,
pane, status, error, loading, notes, keys: [{ keys, does }], commands: [{ title,
keys }], held }`; fields are only ever added. A command that cannot be carried
out — an unknown key, a title that names no single entry — fails on stderr
and leaves the screen as it was.

Only a person at the keyboard shows or reaches an agent's terminal. A command
that would open an agent's pane, close it, give it the keys, type into it
while it has the keys (`tui press` and `tui type` alike, `Ctrl+C` and the [leave key](keybindings.md#in-an-agents-pane)
included), or hand the notes to an agent (`Ctrl+S` or `Send notes to your
agent` inside herdr, or while a pane is open) fails with
`A person does this at the keyboard: the control channel does not show or
reach an agent's terminal`, exits non-zero, and leaves the pane and the notes
as they were. Outside herdr with no pane open, `Ctrl+S` only copies the
notes to the clipboard, which reaches no agent, and is carried out. Writing
and discarding notes are never refused, and neither is a build (`b`):
it starts a new agent with its notes, as `lineup issue build --note`
does.
`g` `w` and its palette entry (`Go to the agent working on this issue`) fail
the same way whatever they would do: they ask herdr to focus no agent's pane,
dock no cmux agent beside Lineup, and run no `show` command, and they are refused even where `g` `w` would only
have said why it could not reach an agent. A batch of keys stops at the first
such key, and the keys before it stay pressed (in `tui press "g w"`, the `g`).
Should anything else put a key in front of the agent, ask to open or close a
pane, ask herdr to focus an agent's pane, run the `show` command, dock a cmux
agent, hand the notes to herdr, or give the pane the keys, that is undone and refused the
same way.

A chord is never finished across you and the control channel. A command
that acts starts with no `g` pending, so a `g` you typed does not take its
keys, and once it ends, carried out or refused, your `g` is pending again as
it was. A batch may use a chord within itself (`tui press "g m"`), but a `g`
it leaves pending is dropped when it ends: `tui press g` followed by your `w`
runs your `w` alone, not `g w`.

This changes what shipped: until now `tui press "g w"` or `tui run "Go to the
agent working on this issue"` brought an agent forward through herdr or the
`show` command, and `tui press "<C-s>"` inside herdr handed the notes to an
agent; a script that did either is now refused. Ask the person to
press `g` `w`, or reach the agent through herdr or your terminal directly.

While the pane has the keys, a person is using the agent's terminal, and the
control channel changes nothing on screen: `tui press`, `tui type`, `tui run`,
`tui open` and `tui quit` all fail before they do anything, board commands
included, with `A person is using an agent's terminal in Lineup: the
control channel changes nothing on screen until they give the board the keys`,
and exit non-zero. That holds under the help or a picker over the pane too, as
closing it would hand the person's next keys to the agent. `tui screen` still
answers. Only a person gives the board the keys back.

While the board has the keys, the keys move into a pane only by a person's own
action. When a command makes the pane cover the board (`Ctrl+B` showing the
sidebar on a narrow terminal, say), the board keeps the keys, and the status
bar says the pane waits for the person; their next key press gives it the keys
and nothing else, and the [leave key](keybindings.md#in-an-agents-pane) closes
it. A refused command changes nothing, a view being reopened at launch
included. A workspace switch is not refused while the board has the keys, and
it closes the pane: the agent runs on.

The instance listens on a loopback port, and writes where with a token to
`<pid>.control` beside its view snapshot, readable only by you. Set
`[agent] control = false` ([configuration.md](configuration.md#agent)) to
turn it off.

## `lineup --headless [--size <W>x<H>]`

Runs Lineup with no terminal — for an agent, a script, or CI to drive
with `lineup tui` in the same repository. It draws a screen of the given
size (120×40 by default) that only `tui screen` shows, records its view as a
running instance does (so `lineup context` reads it), opens nothing in a
browser and copies nothing (see `- Held:`), and runs until `tui quit` or an
interrupt. It needs credentials already set up, and its control channel on.
It shows no agent: `g` `w` is refused like any other key that would show an
agent's terminal (a pane, herdr's focus, a cmux dock, the `show` command), before anything
is held.

## `lineup paths [--json]`

Where Lineup keeps its files: `config` (`config.toml`) and `state` (view
snapshots, and the herdr plugin's outbox). After them, the record `lineup
migrate` left, if any, and while linear-tui's folders still hold settings, a
line naming them (one folder on macOS) (Lineup does not read them). With `--json`:
`{ "config": "…", "state": "…", "migrated_from": "…" | null, "linear_tui":
{ "config": "…", "state": "…" } | null }`. Honors `LINEUP_STATE_DIR`. It runs
before a migration, as `help` and `--version` do.

## `lineup migrate [--fresh]`

Copies linear-tui's settings to Lineup, once: `config.toml` and `tokens.json`
into Lineup's config folder, and the remembered views into its state folder
(unless Lineup remembers views of its own). Nothing of linear-tui's is moved,
changed or deleted. `--fresh` copies nothing and lets Lineup start without
them. Either way it leaves a `migrated-from` record in Lineup's config folder.

Until one of the two is done, every other command (but `paths`, `help` and
`--version`) and the TUI exit 1 with `Found linear-tui's settings in …`, before
the terminal is taken. `migrate` exits 1, copying nothing, while a linear-tui
instance or an agent it hosts still runs (naming it), when Lineup already has
settings, and when there is nothing of linear-tui's to copy (without
`--fresh`). On success it prints what it copied, and the settings whose
commands still run `linear-tui` or read a `LINEAR_TUI_` variable. See
[upgrading.md](upgrading.md).

## `lineup config list [--directory <path>] [--json]`, `config get <key>`, `config set <key> <value>`, `config unset <key>`

Lineup's own settings, the ones the Settings screen (`g s`) shows, read and
changed in `config.toml` without opening the TUI. Credentials are never here:
`auth.*` keys are refused by every one of these ([authentication.md](authentication.md)).

`list` prints a table of key, value, and where the value is from, `default` or
`config.toml`; a setting with no value shows `-`. `--directory <path>` adds the
settings of that directory (`workspaces."<path>".team` and the like).

```markdown
| Key | Value | From |
| --- | --- | --- |
| ui.theme | light | config.toml |
| ui.items_per_page | 50 | default |
| agent.build_command | - | default |
| agent.terminal | embedded | default (no build command is set) |
| agent.cmux | cmux | default |
| agent.worktree | git | default |
| agent.worktree_dir | ../{repo}-worktrees | default |
| agent.setup | pnpm install | config.toml |
| teams.ENG.repositories | ~/dev/acme-app, ~/dev/acme-infra | config.toml |
```

`agent.terminal` with no value in the file says which rule gave it: `default
(a build command is set)` or `default (no build command is set)`. Each
team in the file has its `teams.<KEY>.repositories` row.

With `--json`, `value` is `null` when there is none, a string, a number, a
boolean (a switch), or an array of strings (a list of paths), `origin` is
`file` or `default`, `because` is the rule that gave a default its value
(`agent.terminal` only, else `null`), `kind` is `text`, `number`, `switch`,
`choice`, `key` (a key a person presses, such as `agent.leave_key`),
`program` (a program found on `PATH`, or a full path, such as `agent.cmux`:
`config set agent.cmux /Applications/cmux.app/Contents/Resources/bin/cmux`), or
`paths` (a list of full paths, set as paths separated by commas:
`config set teams.ENG.repositories "~/dev/acme-app, ~/dev/acme-infra"`), and
`choices` lists a choice's values (else `null`):

```json
{ "settings": [
  { "key": "ui.theme", "value": "light", "origin": "file", "kind": "choice",
    "choices": ["default", "light", "ocean"], "help": "The colors lineup draws with. …" }
] }
```

`get` prints the value alone on one line (the default if the file sets none),
and nothing, with exit status 0, when the setting has none. `set` prints
`<key> = <value>` and `unset` prints `<key> unset`; with `--json` they print
`{ "key": "…", "value": … }`. A key that is not a setting, or a value that does
not fit (a number out of range, a choice not among its choices), is an error
and changes nothing. A switch takes `on`, `off`, `true`, or `false`. A key takes
Ctrl or Alt and a key, or a function key (`ctrl+]`, `alt+x`, `f12`), kept in
lower case, and the refusal says what a key looks like ([configuration.md](configuration.md#agent)). A change
is refused if `config.toml` was edited since the command read it. Two
programs changing `config.toml` at once take turns, through a lock on
`config.toml.lock` beside it; a change that cannot take its turn within two
seconds fails, says so, and writes nothing. Only the
key's own line changes, and no comment is lost: `unset` removes the line, and a
comment beside the value stays where the line was, as a line of its own.

A directory, in `--directory <path>` or in a `workspaces."<path>".*` key, is
resolved first: `~` is the home directory and a relative path (`.`) is taken
from the current directory, and a path that exists is followed to the real
folder, so one directory never gets two entries.

- `list --directory`, `get`, and a change to `.` use the entry that applies to
  that directory, as the Settings screen does: its own, else the nearest folder
  above it up to its repository's root
  ([configuration.md](configuration.md#workspacespath)). With none, a change
  to `.` makes an entry for the repository's root.
- `set` and `unset` of any other path change exactly that folder's entry,
  never the entry of a folder above it. `set` makes the entry when there is
  none; `unset` of a folder with no entry of its own changes nothing.

The key is spelled as `config.toml` already spells that entry, else from `~`
when it is under the home directory, else as an absolute path. `set` and
`unset` print the key they used. With an entry for the repository
`~/dev/storefront`, `lineup config set 'workspaces.".".team' WEB` run in
`~/dev/storefront/web` prints
`workspaces."~/dev/storefront".team = WEB`, and
`lineup config set 'workspaces."~/dev/storefront/web".team' DOCS` prints
`workspaces."~/dev/storefront/web".team = DOCS`.

## `lineup context [--json] [--workspace <path>]`

What Lineup is showing in the repository of the current directory (or of
`--workspace`), read from its [view snapshot](view-snapshot.md): the page, the
issue open on it, and the list on screen with the row under the cursor. It
reads the snapshot of a running instance first, and says when the only one
left is from an instance that has quit.

Inside a linked worktree whose branch names an issue (`me/eng-42-…`, as Linear
suggests branch names), that issue is reported first because it is what the
worktree is for.

```markdown
# lineup context

This worktree is for **ENG-42** — `lineup issue show ENG-42` for the issue itself.

- Showing: Engineering › Issues › ENG-42
- Linear workspace: Shop (shop)
- Updated: 2 minutes ago (2026-09-25T06:01:02Z); lineup is open (pid 48213)

## Open issue

ENG-42 Checkout fails on empty cart — `lineup issue show ENG-42` for its description and comments.

## The list it was opened from (2)

Preset: Active · Priority: High

1. ENG-40 Retry payment webhooks — In Progress · me · High
2. ENG-42 Checkout fails on empty cart — Todo · High  ← cursor

Act on these with `lineup issue show|comment|status <ID>` and `lineup issue create --team <key> --title <text>`.
```

- `- Showing:` is the path back: destination › project or cycle › issue.
- `- Linear workspace:` is the workspace the view is of. When `lineup
  issue …` would act in another one (`lineup auth switch`), the output ends
  with a bold warning naming the `auth switch` that fixes it.
- `- Search results for:` appears when the list is a workspace search.
- A closed instance reads `lineup is **closed — this is the last view
  before it quit, and may be stale**`.
- The list heading is `## List (n)` or, under an open issue, `## The list it
  was opened from (n)`; `n` becomes `first 100 of n` for a longer list. Rows are
  numbered in display order, and `← cursor` marks the selected one.

With `--json`:

```json
{
  "workspace": "/home/me/dev/shop",
  "running": true,
  "worktree_issue": "ENG-42",
  "snapshot": { "version": 1, "…": "the view snapshot, as documented" }
}
```

`running` and `snapshot` are `null` when no view is recorded. With neither a
view nor a worktree issue, the command fails.

## `lineup issue list (source) [narrowing] [--limit <n>] [--json]`

One of the lists the TUI shows, read afresh. The source is one of:

| Source | Lists |
| --- | --- |
| `--team <key> [--preset active\|backlog\|all]` | a team's issues in one of Linear's slices (`active` by default) |
| `--mine` | the issues assigned to you, across every team |
| `--view <name>` | a saved issue view's issues, as Linear evaluates it |
| `--project <name>` | a project's issues |
| `--team <key> --cycle <name\|current>` | a cycle's issues |

`--status <name>`, `--priority <level>`, and `--query <text>` (in the title or
identifier, any case) narrow it, as the TUI's filter and search do; `--preset`
narrows the other sources too. `--limit` (50 by default) caps the rows; pages
are read until it is reached, ten at most.

```markdown
# Weather issues, Active (3)

- WX-12 Crash when the forecast is empty — In Progress · Urgent · me
- WX-9 Retry failed forecast fetches — In Progress · High
- WX-4 Hourly chart overlaps on narrow screens — Todo · High
```

`(n)` becomes `(first n)` when there is more. `--json` prints `{ "list",
"issues": [...], "more" }`, each issue as `issue show --json` prints it.

## `lineup issue search <text> [--team <key>] [--json]`

Linear's full-text search, done or not, in one team or the whole workspace.
Prints the results as `issue list` does; `--json` prints `{ "search",
"issues" }`.

## `lineup issue show <ID> [--json]`

```markdown
# ENG-42 Checkout fails on empty cart

- State: Todo
- Priority: High
- Assignee: me
- Creator: someone
- Labels: bug, checkout
- Project: Storefront
- Cycle: Cycle 12
- Parent: ENG-30 Payments rework
- Branch: me/eng-42-checkout-fails-on-empty-cart
- URL: https://linear.app/shop/issue/ENG-42/checkout-fails-on-empty-cart

## Description

…

## Sub-issues

- ENG-43 Guard the empty cart (Done)

## Comments (2)

### someone — 2026-09-24T10:00:00.000Z

- Id: 3f2c…

…

#### ↳ me — 2026-09-24T11:00:00.000Z

- Id: 9a41…

…
```

A field without a value is left out. Comments run oldest first, each reply
(`#### ↳`) right after the comment it answers. Each comment's `- Id:` is what
`issue comment --reply-to`, `comment edit`, and `comment delete` take.

`--json` gives `id`, `identifier`, `title`, `url`, `state` (`{ name, type }`,
`type` being Linear's category: `triage`, `backlog`, `unstarted`, `started`,
`completed`, `canceled`, `duplicate`), `priority` (label), `assignee`,
`creator`, `team_id`, `labels` (names), `project` and `cycle` (`{ id, name }`),
`parent` (`{ identifier, title }`), `children` (`{ identifier, title, state }`),
`estimate`, `due_date`, `branch_name`, `created_at`, `updated_at`,
`description`, and `comments` (`{ id, author, created_at, parent_id, body }`,
in the order above).

## `lineup issue create --team <key> --title <text> [fields] [--json]`

`--team` is a team key or name, in any case. The fields are those of
`issue update` below, without `--unlabel` and `none`: `--description`,
`--priority` (`none` by default), `--assignee`, `--estimate`, `--label`
(repeatable), `--project`, `--milestone` (of that project), `--cycle`,
`--parent`, each resolved in that team.
Prints `Created ENG-44 <title>` and the URL on the next line; `--json` prints
the new issue as `issue show --json` does.

## `lineup issue update <ID> [fields] [--json]`

Changes any of the issue's fields at once:

| Option | Value |
| --- | --- |
| `--title <text>` | the new title |
| `--description <text>` | the new description, Markdown; `-` reads the whole body from stdin |
| `--priority <level>` | `urgent`, `high`, `medium`, `low`, or `none` |
| `--assignee <who>` | `me`, a member of the team by name, display name, or email, or `none` |
| `--estimate <n>` | a whole number, or `none` |
| `--label <name>` | a label to add; repeatable |
| `--unlabel <name>` | a label to remove; repeatable |
| `--project <name>` | a project of the team, or `none` |
| `--milestone <name>` | a milestone of the project the issue is moved to, or else of its own; `none` takes it out of one. Moving the issue to another project takes it out of its milestone |
| `--cycle <name>` | a cycle of the team by name or number, `current` for the one under way, or `none` |
| `--parent <ID>` | the parent issue, or `none` |

At least one is required. Names resolve in the **issue's own team** (labels:
the team's and the workspace's), in any case. A name that matches nothing
fails and lists what is valid; one that matches more than one thing fails and
lists the candidates. An issue cannot be its own parent, nor a label both added
and removed.

Prints one line per field changed, in the order `issue show` lists them:

```text
ENG-42: priority High → Low
ENG-42: labels UI → UI, Bug
ENG-42: description rewritten
```

`--json` prints `{ "issue": "ENG-42", "changes": [{ "field": "priority",
"from": "High", "to": "Low" }, …] }`; `from` and `to` are names (labels: a
list of names), or `null` for none.

## `lineup issue comment <ID> <body> [--reply-to <comment-id>] [--json]`

Posts `<body>` (Markdown) as a comment, or with `--reply-to` as a reply in
that comment's thread; Linear's threads are one level deep, so a reply to a
reply goes to the thread's first comment. Prints `Commented on ENG-42 (comment
<id>)`, or `Replied on ENG-42 (comment <id>, in the thread of <id>)`; `--json`
prints `{ "issue": "ENG-42", "commented": true, "id", "url", "parent_id" }`.

## `lineup issue comment edit <ID> <comment-id> <body> [--json]`

Replaces the comment's body. Prints `Edited comment <id> on ENG-42`; `--json`
prints `{ "issue": "ENG-42", "comment": "<id>", "edited": true }`.

## `lineup issue comment delete <ID> <comment-id> [--json]`

Deletes the comment. Prints `Deleted comment <id> on ENG-42`; `--json` prints
`{ "issue": "ENG-42", "comment": "<id>", "deleted": true }`.

Linear lets only a comment's author edit or delete it, so someone else's fails
before anything is sent, naming who wrote it; so does a comment id that is not
on the issue.

## `lineup issue status <ID> <state> [--json]`

Moves the issue to the workflow state named `<state>`, in any case. The state
is looked up in the **issue's own team**: two teams can both have a "Done",
and only the issue's is valid for it. An unknown name fails and lists the
team's states. Prints `ENG-42: Todo → Done`; `--json` prints
`{ "issue": "ENG-42", "from": "Todo", "to": "Done" }`.

## `lineup issue build <ID> [--note <text>] [--json]`

Starts a coding agent on the issue, where `agent.terminal` for the current
directory says ([configuration.md](configuration.md#agent)). Three options
choose as the TUI's Build dialog does, in place of the settings, each
refused by name before Linear is asked when it is not one of its values:
`--agent <agent>` (a `harness` value: `claude`, `codex`, … or `custom`),
`--environment <embedded|command|cmux>`, and `--repository <path>` (`~`
and relative paths resolved). Another agent than the repository's starts
without the repository's profile folder.

- **`embedded`** (the default with no `build_command`): in Lineup's own
  terminal, with no script. It looks at the repository of the issue's team
  first, then starts a hosted agent that makes the worktree, runs `setup`, and
  becomes the agent chosen in the settings (`agent.harness`), as
  [configuration.md](configuration.md#building-in-lineups-own-terminal) describes. Nothing
  opens on screen, and the worktree and `setup` run after the command
  returns: `lineup agent list` shows whether the agent started or which
  step failed, and `g w` in Lineup opens its terminal.
- **`command`**: with the command set as `build_command`, as before. The command
  starts the agent chosen in the settings (`agent.harness`, with its custom
  command and profile folder).
- **`cmux`**: as `embedded`, but in a new cmux workspace named after the
  issue, running Lineup's launcher
  ([configuration.md](configuration.md#in-cmux)); it needs no embedded
  terminal, and the cmux program (`agent.cmux`) must be found. The command
  line never docks the workspace beside lineup.

It then picks the issue up: an issue with no assignee is assigned to you, and one in triage, the
backlog, or not yet started moves to its team's first started state. Someone
else's assignee and any other state stay. `--note` is a note about the issue
that goes into the agent's first message, as a note written in the TUI would;
`-` reads it from stdin. The
rules are judged against the issue as read just before the agent starts, and
the command line always holds that issue, so they apply every time. Prints
`ENG-42: building (assigned to me, Todo → In Progress)`, naming only what
changed, or `ENG-42: building` when nothing did. When the settings choose
the agent, the line names it and, when one is set, the profile folder it ran
under, the home directory written as `~`: `ENG-42: building with Claude Code
under ~/.claude-acme (assigned to me, Todo → In Progress)`. A built-in agent
is named as its makers write it, a custom one by the first word of
`harness_command`. With no agent chosen the recipe decides, and none is
named. In Lineup's own terminal a second line follows: ``The agent starts in
Lineup's own terminal. Its worktree and setup run after this command
returns: `lineup agent list` shows whether the agent started or which
step failed, and g w in Lineup opens its terminal.`` In cmux the second
line is `The agent runs in the cmux workspace ENG-42.` `--json` prints `{ "issue": "ENG-42", "assigned": true,
"from": "Todo", "to": "In Progress", "agent": "Claude Code", "profile":
"~/.claude-acme", "terminal": "embedded" }`, where `from` and `to` are the
same name when the state was kept, `agent` and `profile` are `null` when not
set, and `terminal` is `embedded`, `command` or `cmux`.

It fails, with nothing changed in Linear, when the build is refused (no
command set with `terminal = "command"`; a build without the embedded
terminal with `terminal = "embedded"`; the cmux program not found with
`terminal = "cmux"`; no coding agent set; or anything the
look at the repository refuses, each message naming what to change), when an
agent already works on the issue (one herdr
reports, or a running one Lineup hosts in this workspace; the hosted
agents must be readable), when the look at the repository or the agent's host
fails to start, or when the command fails, exits non-zero, or does not return
within 30 seconds; the
message is the first line the command wrote to stderr, or its exit status.
Once the agent has started, it is running whatever Linear says next: if
Linear refuses to assign or move the issue, every change is still tried, and
the command fails with a message that begins `ENG-42's build started and the
agent is running, but ` and names each change that did not land, with its
error. Do not build the issue again then; make the change yourself. A
step of the launcher that fails later (the worktree, `setup`) shows in the
agent's terminal, not here.

## `lineup agent start <ISSUE> [--cwd <dir>] -- <command…>`

Runs `<command…>` (everything after `--`, flags included) as a coding agent
on the issue, in `--cwd` or the current directory, inside a host process of
Lineup's own. The agent keeps running after the command returns, after
Lineup quits, and after the terminal closes; `agent stop` ends it, and
so does `SIGTERM` or `SIGINT` sent to the host, while `SIGHUP` is ignored.
The command returns once the host is listening and the agent has started.
Linear is not asked, so it works signed out and offline. Prints
`ENG-42: agent started (claude --verbose)`. The command is shown on one
line: whitespace in each argument (newlines included) becomes one space,
and the whole is cut to 60 columns, ending in `…` when cut, since a
build passes the whole prompt as an argument. The host runs it as
given.

`<ISSUE>` is an identifier in any case (`ENG-42`, `eng-42`); a URL is not
taken. It fails, with nothing left running, when the identifier does not
read as one, when there is no command after `--` (the message is the
usage), when the directory does not exist, when an agent already runs on
the issue (the message says so), or when the command cannot be
started (the message is the reason, then the program). It also fails when
the `agents` directory in the state directory is not yours or not `0700`.
A hosted agent on the issue that has exited is replaced.

## `lineup agent list [--json]`

Every hosted agent, running or exited, by identifier:

```markdown
| Issue | State | Command | Directory |
| --- | --- | --- | --- |
| ENG-42 | waiting for you | claude --verbose | /work/eng-42 |
| ENG-7 | done (started by another version: stop and start it to show it) | codex | /work/eng-7 |
```

The state is `working`, `waiting for you`, `idle`, `done`, `launch failed
(<step>)` for a build whose launcher stopped before the agent started
(`making the worktree`, `running setup`, `starting the agent`), or `unknown` for
a running host that did not answer within 2 seconds or could not be asked
(`agent stop` still reaches it). The command is shown on one line, cut to 60
columns, as `agent start` prints it. A host started by a Lineup
of another version runs on, but this one cannot show its terminal: stop it
and start it again. An agent a build started in Lineup's own terminal runs
under Lineup's launcher (`lineup agent launch <file> -- claude …`);
the table shows the agent's own words after `--`. With none it prints `No
hosted agents.` `--json` prints an array of `{ "identifier", "organization",
"command", "agent", "cwd", "status", "title", "showable", "launch_failed" }`, with `command`
whole, one string per argument (the launcher's too), `agent` the name of the
agent's program (`claude`), `launch_failed` `{ "step", "reason" }` for a
failed launch (its `status` is `done`) and `null` otherwise,
where `status` is `working`, `blocked`, `idle`, `done`, or `unknown`, and
`showable` is whether this Lineup can show it.

## `lineup agent stop <ISSUE>`

Ends the issue's hosted agent and everything it started: the agent's process
group is hung up, and killed 5 seconds later if anything in it still runs.
It returns as soon as everything in the group has ended, without waiting
out the 5 seconds. Prints
`ENG-42: agent stopped`. It fails, sending nothing, when no hosted agent
works on the issue (`No hosted agent is working on ENG-7`).

`lineup agent host` and `lineup agent launch` are hidden commands for
Lineup's own use: a hosted agent's host, and the launcher a built-in
build runs inside it. Neither is meant to be typed.

The `agent` commands need a build with the embedded terminal. Without it
each fails with: ``this copy of Lineup has no embedded terminal, which needs Linux or
macOS: install a Lineup release binary for Linux or macOS, or build with
`--features agent-terminal` ``. The Linux and macOS archives of a release are
built with it; the Windows one, and a plain `cargo install`, are not ([agents.md](agents.md#install-with-the-embedded-terminal)).

## `lineup project list (--team <key> | --view <name>) [--json]`

A team's projects, or a saved project view's:

```markdown
# Weather projects (2)

- Forecast v2 — In Progress · High · target 2026-12-01
- Radar — Planned
```

`--json` prints `{ "list", "projects": [...] }`, each as `project show --json`
prints it without its milestones.

A `<project>` below is a project's name, in any case, anywhere in the
workspace, or its id. Two projects of one name fail with both listed, ids
and teams included; name one by its id then.

## `lineup project show <project> [--json]`

```markdown
# Forecast v2

- Id: 3f2c…
- Status: In Progress
- Priority: High
- Lead: me
- Teams: WX
- Start: 2026-09-01
- Target: 2026-12-01
- Progress: 40%
- URL: https://linear.app/…

## Description

…

## Content

…

## Milestones (2)

- Beta — target 2026-11-01 (id 9a41…)
- Launch (id 77b0…)
```

A field without a value is left out. `--json` gives `id`, `name`, `url`,
`status` (`{ name, type }`), `priority`, `lead`, `teams` (keys),
`start_date`, `target_date`, `progress` (0 to 1), `description`, `content`,
and `milestones` (`{ id, name, target_date, description }`).

## `lineup project create --team <key>... --name <text> [fields] [--json]`

## `lineup project update <project> [--name <text>] [fields] [--json]`

| Option | Value |
| --- | --- |
| `--team <key>` | create only: a team it belongs to; repeatable, at least one |
| `--description <text>` | its summary, a line or two under its name; `-` reads stdin |
| `--content <markdown>` | its body, the document on its overview page; `-` reads stdin. `update` replaces it whole, and `""` empties it |
| `--lead <who>` | `me`, or a member of its (first) team by name, display name, or email; `none` on update |
| `--status <name>` | one of the workspace's project statuses (`Backlog`, `Planned`, `In Progress`, …) |
| `--priority <level>` | `urgent`, `high`, `medium`, `low`, or `none` |
| `--start <date>`, `--target <date>` | `YYYY-MM-DD`; `none` on update |

A target date before the start date is refused. `create` prints `Created
project <name> (id <id>)` and the URL; `--json` prints the project. `update`
prints one line per field changed (`Forecast v2: status Planned → In
Progress`, `Forecast v2: content rewritten`), and `--json` `{ "project", "id", "changes": [{ "field", "from",
"to" }] }`.

## `lineup project delete <project> [--json]`

Moves the project to Linear's trash; its issues stay, without a project.
Prints `Deleted project <name> (id <id>); it is in Linear's trash`.

## `lineup milestone list <project> [--json]`

The project's milestones, as `project show` lists them.

## `lineup milestone create <project> --name <text> [--description <text>] [--target <date>] [--json]`

## `lineup milestone update <project> <milestone> [--name <text>] [--description <text>] [--target <date|none>] [--json]`

## `lineup milestone delete <project> <milestone> [--json]`

A `<milestone>` is its name, in any case, or its id, within the project.
`create` prints `Created milestone Beta — target 2026-11-01 (id …) in
<project>`; `update` one line per change; `delete` `Deleted milestone <name>
of <project>`. A deleted milestone's issues stay in the project.

## `lineup team list [--json]`, `lineup team show <key> [--json]`

The teams you are in, sub-teams indented under their parent (in JSON, each
team names its `parent` by key, or `null`); and one team's workflow states
(in board order, with their category), members (with email), and labels (the
team's and the workspace's) — what `issue update` and `issue status` resolve names against.

## `lineup cycle list --team <key> [--json]`

A team's cycles with their dates and progress, `← current` on the one under
way.

## `lineup view list [--team <key>] [--json]`

The saved views on the workspace's Views page, or a team's: issue views and
project views, each marked shared or personal.

## `lineup favorite list [--json]`

Your Favorites in Linear's order, indented inside a folder, each with what
it leads to and the command that reads it:

```markdown
- Forecast v2 (project) — `lineup project show "Forecast v2"`
- Open bugs (view) — `lineup issue list --view "Open bugs"`
```
