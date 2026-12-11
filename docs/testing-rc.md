# Testing a release candidate

Lineup's release candidates (`v0.14.0-rc.1` and so on) are for a small group
of testers before anything is published. They are GitHub *pre-releases*: not
on crates.io, not marked "Latest", and not announced. `lineup --version`
prints the version they lead up to (`lineup 0.14.0`).

## Install

On a Mac with Apple Silicon (for an Intel Mac use `x86_64-apple-darwin`, on
Linux `x86_64-unknown-linux-gnu`):

```sh
gh release download v0.14.0-rc.1 -R jcgruesome/lineup -p 'lineup-aarch64-apple-darwin.tar.gz*'
shasum -a 256 -c lineup-aarch64-apple-darwin.tar.gz.sha256
tar xzf lineup-aarch64-apple-darwin.tar.gz
xattr -d com.apple.quarantine lineup 2>/dev/null   # the binary is not signed yet
mkdir -p ~/.local/bin && mv lineup ~/.local/bin/    # or anywhere on your PATH
lineup --version
```

Without the GitHub CLI, download the same two files from the release page.
The macOS and Linux builds include the embedded agent terminal; the Windows
one does not.

## Sign in

```sh
lineup auth login
```

Your browser opens Linear's consent page. It names the application
**k1-c/tui**: Lineup still signs in through the application of the project
it grew from, until it has its own. Check the workspace shown on that page
before you approve. `lineup auth token <key>` signs in with a personal API
key instead.

## What to try

Run `lineup` in a repository you work in. `?` lists every shortcut and
`Ctrl+K` finds any action by name.

1. **Getting around:** the sidebar, My Issues (`g` `m`), projects, cycles,
   and your saved views; an issue's page with its description and comments.
2. **Changing issues:** create (`c`), status (`s`), priority (`p`), assignee
   (`a`), comment (`m`); check the change shows in Linear.
3. **Notes for an agent:** `n` on an issue, then `Ctrl+S` sends them to the
   issue's agent (or copies them, with none open).
4. **Building with a coding agent** (`b`): the Build dialog offers the
   agent, where it starts, the repository, and the first message to send;
   `Enter` builds. To set a default agent, choose it in
   Settings (`g` `s`, Agents), or with
   `lineup config set agent.harness claude`. With `agent.terminal` left as
   it is, the agent starts in Lineup's own terminal: `g` `w` shows it beside
   the board, `Ctrl+\` moves the keys between it and Lineup.
5. **Picking up where you left off:** quit (`q` on the top page) and start
   Lineup again in the same repository.

Use a test issue, or one you would change anyway: everything you do happens
in your real Linear workspace.

## Reporting a problem

Say what you did, what you expected, and what happened. Include
`lineup --version`, your operating system, and, if you can, the end of the
log (`lineup paths` shows where `debug.log` is; it names issues and people in
your workspace, so look before you send it). Where to send it is in the
pre-release's notes.

## Further reading

The [README](../README.md) and [docs/](README.md): keybindings, configuration,
working with coding agents, and troubleshooting.
