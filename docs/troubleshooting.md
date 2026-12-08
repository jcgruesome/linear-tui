# Troubleshooting

When something goes wrong, the log usually says why:
`~/.config/lineup/debug.log` (on macOS,
`~/Library/Application Support/lineup/debug.log`). Run with
`RUST_LOG=debug lineup` for more detail. The log names issues and people in
your workspace, so check it before you paste it anywhere.

## "Found linear-tui's settings"

Lineup was linear-tui, and does not start beside its settings without a word.
`lineup migrate` copies them (nothing of linear-tui's is moved or deleted);
`lineup migrate --fresh` starts without them. "linear-tui is still running"
means quit it first; an agent it hosts names the `linear-tui agent stop` to
run. `LINEAR_TUI_STATE_DIR is set, but Lineup reads LINEUP_STATE_DIR` means a
shell profile still exports the old name: rename it. See
[upgrading.md](upgrading.md).

## Signing in

**The browser opens, but Lineup does not hear back.** The callback goes to
`http://localhost:53681` (or 53682, 53683) on the machine Lineup runs on.
Over SSH, or in a container, the browser's `localhost` is a different machine.
Use a personal API key instead: `lineup auth token <key>`
([authentication.md](authentication.md#with-a-personal-api-key)).

**Your workspace does not allow the application.** Some workspaces require an
admin to approve third-party applications. Register your own and use it:
`lineup auth set-oauth <client-id>`
([authentication.md](authentication.md#using-your-own-linear-application)).

**Which credentials are in use?** `lineup auth status` shows the token or
key, how long the token has left, and who Linear says you are.

## Copying does nothing

`y`, `Y`, and `b` copy through the terminal (OSC 52), so they work over SSH if
the terminal allows it.

- **tmux:** `set -g set-clipboard on` in `~/.tmux.conf`.
- **GNU screen** does not pass OSC 52 through.
- Some terminals ask for permission, or have it off by default (for example
  iTerm2: *Settings → General → Selection → Applications in terminal may access
  clipboard*).

The same applies to `Ctrl+S` outside herdr, which copies your notes.

## A shortcut does nothing

**`Ctrl+.`, `Ctrl+Shift+,`, `Ctrl+Shift+.`, `Ctrl+M`.** Most terminals cannot
tell these apart from other keys. Use their aliases `y`, `Y`, `b`, `m`, or a
terminal with the kitty keyboard protocol (kitty, Ghostty, WezTerm, foot,
Alacritty), which Lineup enables automatically.

**Inside tmux or a multiplexer,** the multiplexer may take the key first. For
example, `Ctrl+b` is tmux's and herdr's prefix. The sidebar can also be
toggled from the command palette (`Ctrl+K`, *Toggle sidebar*).

**`Ctrl+S` freezes the terminal** in some setups with flow control on. Lineup
turns it off while it runs; if your terminal emulator intercepts `Ctrl+S`
itself, use the palette's *Send notes to your agent*.

## The sidebar is gone

It hides itself on terminals narrower than 100 columns, whatever the setting;
widen the window. On a wide terminal, `Ctrl+b` shows it again if it was hidden,
and `sidebar = false` in `config.toml` keeps it hidden at start
([configuration.md](configuration.md)).

## Lineup does not reopen where I left off

- The view is remembered per repository. Starting in another repository, or
  outside git in another directory, opens that one's view.
- A `[workspaces."<path>"]` entry in `config.toml` wins over the remembered
  view.
- `lineup open <ID>` opens that issue instead.
- A page that was deleted opens its parent; a project or cycle is looked for in
  the first page of its list only.

## An agent does not know about Lineup

- `lineup context` in that repository should print a view. If it says none
  is recorded, open Lineup there once.
- The agent plugin needs Lineup 0.7.0 or newer on the agent's `PATH`
  (`lineup --version`). Check it is enabled: `claude plugin list`.
- Codex asks you to trust the plugin's hook before running it.

See [agents.md](agents.md) and [agent-plugin.md](agent-plugin.md).

## `lineup tui` cannot reach Lineup

**"No Lineup is running for …"** `lineup tui …` works the Lineup
open for the repository it is run in: every worktree of one repository shares
it, but another repository, or another directory outside git, has its own.
Run it in the same repository, or pass `--workspace <path>`. Both must also
use the same state directory: if Lineup was started with
`LINEUP_STATE_DIR` set, set the same value for `lineup tui`. With no
Lineup open, start one — `lineup --headless` needs no terminal. With
several open in one repository, commands go to the one that moved last.

**"Lineup is not accepting commands here (… is missing)".** That instance
does not listen for agents: `[agent] control = false` in `config.toml`
([configuration.md](configuration.md#agent)), or its control channel could not
start — the log says why (`control channel disabled`).

**After a crash.** A Lineup that did not quit cleanly leaves its
`<pid>.control` file behind. It is ignored once the process is gone, so start
Lineup again. If another program has since been given the same process id,
commands fail with "did not answer on its control port"; starting a new
Lineup there fixes that too.

**The screen comes back still loading.** A command answers once Linear has
answered what it asked for, but waits no longer than 15 seconds; after that it
answers with the screen as it is. Run `lineup tui screen` again a moment
later. "did not answer in time" means Lineup gave no answer at all for a
minute.

**`--headless` exits at once** with "A headless Lineup needs its control
channel": it is only driven through `lineup tui …`, so it needs
`[agent] control = true` (the default). With it on, the log says why the
channel could not start. It also needs you signed in already
([authentication.md](authentication.md)).

## herdr

The plugin reports failures to herdr's plugin log:

```sh
herdr plugin log list --plugin jcgruesome.lineup
```

- **"Lineup is not installed":** herdr starts plugins with a short `PATH`.
  Set `LINEUP_BIN` in the plugin's `config.env`.
- **Notes were not sent:** no agent was in the workspace, or it did not take
  the prompt. The prompt is saved under `~/.local/state/lineup/herdr/outbox/undelivered/`.
- **Agent states do not show:** the plugin needs `jq`, and the agent's branch
  must name the issue (`me/eng-42-…`).

See [herdr.md](herdr.md).

## Still stuck

[Open an issue](https://github.com/jcgruesome/lineup/issues) with what you did,
what you expected, `lineup --version`, your terminal, and the relevant lines
of `debug.log`.
