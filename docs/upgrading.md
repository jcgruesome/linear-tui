# Upgrading from linear-tui

Lineup was called linear-tui until 0.14.0. The command is now `lineup`, the
crate is `lineup-tui`, and Lineup keeps its files in folders of its own. Nothing
of linear-tui's is read in their place, and nothing of linear-tui's is moved or
deleted.

## 1. Let linear-tui finish

Quit every linear-tui, and let the agents it hosts finish (`linear-tui agent
list`; `linear-tui agent stop <ISSUE>` stops one). An agent started by
linear-tui runs on the linear-tui program until it exits, in linear-tui's
folders, out of Lineup's sight. `lineup migrate` waits for both and names
what still runs.

## 2. Install Lineup

```sh
cargo install lineup-tui
```

(Until 0.14.0 is on crates.io: `cargo install --locked --git
https://github.com/jcgruesome/lineup`, or a release candidate,
[testing-rc.md](testing-rc.md).)

or a release binary ([README](../README.md#install)).

## 3. Copy your settings

Until you do, every command but `migrate`, `paths`, `help` and `--version`
stops with:

```text
Found linear-tui's settings in ~/.config/linear-tui. Run "lineup migrate" to copy them to ~/.config/lineup (nothing is moved or deleted), or "lineup migrate --fresh" to start without them.
```

```sh
lineup migrate
```

It copies `config.toml` byte for byte, your sign-ins (`tokens.json`, still
readable by you alone), and your remembered views, so Lineup opens where
linear-tui was left. It copies no log, lock, socket, build file or herdr
file. It refuses when Lineup already has settings; to do it again, move
Lineup's config folder away first. `lineup migrate --fresh` copies nothing,
and you sign in anew.

Either way, Lineup's config folder gets a `migrated-from` file saying where
the settings came from and when. `lineup paths` prints it, and tells you while
linear-tui's folders are still there, so you know what to delete once you are
happy.

## 4. Rename the variables in your recipes

Every variable Lineup sets is now `LINEUP_…` (`LINEUP_ISSUE`, `LINEUP_BRANCH`,
`LINEUP_PROMPT_FILE`, and the rest). For 0.14 it sets each one under its old
`LINEAR_TUI_…` name too, with the same value, so a `build_command`, `agents`, `show`,
`setup` or `worktree_command` written for linear-tui keeps working. The next
minor release stops setting the old names. `lineup migrate` lists the settings
whose commands still run `linear-tui` or read a `LINEAR_TUI_` variable.

Lineup reads one variable, `LINEUP_STATE_DIR`. If your shell profile exports
`LINEAR_TUI_STATE_DIR`, Lineup refuses to start until you rename it, rather
than use another folder without a word. Scripts of your own outside
`config.toml` that read `LINEAR_TUI_…` cannot be found by `migrate`; rename
those too.

## 5. Reinstall the plugins

The plugins are renamed with the app, so the old ones are not upgraded in
place.

- **herdr:** `herdr plugin install jcgruesome/lineup/herdr-plugin`, then
  edit the key binding in herdr's `config.toml`: the action is now
  `jcgruesome.lineup.open` (it was `k1-c.linear-tui.open`). If the plugin's
  `config.env` sets `LINEAR_TUI_BIN`, rename it `LINEUP_BIN`; the plugin
  refuses to run until you do. Remove the old plugin. See [herdr.md](herdr.md).
- **The agent plugin:** `claude plugin marketplace add jcgruesome/lineup`
  and `claude plugin install lineup@lineup` (or Codex's equivalents,
  [agent-plugin.md](agent-plugin.md)). Uninstall the old one; once
  `linear-tui` is gone it falls silent on its own.

## 6. Uninstall linear-tui

`cargo uninstall linear-tui`, once no agent it started is still running. Its
folders stay until you delete them (`lineup paths` names them).

## Logs

The log filter is now `RUST_LOG=lineup=trace`.
