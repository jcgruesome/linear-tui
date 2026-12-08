# An agent's terminal inside linear-tui

Status: approved 2026-12-01, after a second review. Issue: UPR-168.
First plan: [the host and its commands](../plans/2026-12-01-agent-host.md).

## Intent

After handing an issue off, the user wants the agent beside the board in
any terminal, not only in cmux or herdr. The agent's terminal is drawn
inside linear-tui's own frame by libghostty-vt, the terminal emulation
library of Ghostty. The agent keeps running when linear-tui quits.

This is approach A's renderer and approach B's host from
[the dock design](2026-11-30-agent-dock-design.md), which left a terminal
in linear-tui's frame as "possible later".

## What exists

- `g h` runs the user's `handoff` command, which starts an agent in a
  terminal pane of the user's terminal (`infra/handoff.rs`).
- Inside herdr, rows mark agents and `g w` jumps to one. Outside herdr the
  user's `agents` and `show` commands do the same for cmux
  (`infra/agents.rs`, `usecase::agent::jump`).
- In any other terminal there is no way to see or reach an agent.

## What the spike showed (2026-11-30, thrown away)

Built with the `ghostty-vt` crate 0.9.0, which links libghostty-vt 1.0.1.
It was one process: a child on a PTY, an emulator, a ratatui pane.

- macOS arm64: the build script downloads the official prebuilt library
  and checks its sha256. No Zig. A clean build took 10 seconds.
- Linux arm64 (container): built from the release source with Zig 0.17.1
  in about 2 minutes. The result links only libc.
- A real Claude Code session ran inside a ratatui pane on a PTY: colours,
  wide characters, title, resize, exit, synchronized output (mode 2026).
- The emulator answers device, cursor, keyboard and mode queries itself.
- `snapshot::encode` then `Decoder::decode`, taken while the parser was
  at rest, gives a second terminal with the same screen, cursor, alt
  screen, Kitty keyboard flags, mouse and paste modes, and scrollback. A
  full scrollback was 1.6 MB and encoded in under 1 ms.
- It parses about 690 MB/s of output.
- Handles are `!Send`: one thread drives a terminal.
- Colour queries (OSC 10, 11) are answered only once default colours are
  set. Size queries (CSI 18 t) are answered after the first `resize`.
- A terminal without the Kitty keyboard protocol reports `Ctrl+\` as
  `Ctrl+4` to crossterm.
- The agent inherits the environment: Claude Code saw a stray `TMUX`.

Not tested by the spike, so the host tests must prove them: a separate
host process, the socket, detaching, the stream after a snapshot, a
second client, a snapshot taken mid-sequence, indexed and default
colours (the spike painted resolved RGB), and the wheel going to the
agent.

## Goals

- `linear-tui agent start` runs an agent that outlives linear-tui.
- Issue rows mark issues that have such an agent, with its state.
- `g w` on such an issue opens the agent's terminal in a pane beside the
  board; `g w` again closes the pane. The agent keeps running.
- With the pane focused, keys, paste and the wheel go to the agent.
- The user can read back what the agent printed (scrollback).
- `Ctrl+S` gives the notes to the agent in the pane.
- Works in any terminal on macOS and Linux.

## Non-goals (first version)

- Windows. The commands exist and say the build has no embedded terminal.
- Selecting and copying text in the pane, clicking links in it, images.
- `linear-tui agent attach` (a full-screen attach without the TUI).
- Reopening the pane when linear-tui is launched again.
- More than one pane at a time.
- Replacing the cmux and herdr docks. They stay as they are.

## Anti-goals

- Opening, closing, or quitting must never restart or kill the agent.
- A plain `cargo install linear-tui` must keep needing only the Rust
  toolchain, and the MSRV of that build stays 1.88.
- An agent working the TUI through the control channel must not be able
  to type into another agent's terminal.
- herdr and cmux users who start no hosted agent must see no change.

## Approaches considered

- **A. tmux holds the agents, linear-tui attaches to tmux.** Least code,
  but tmux becomes a requirement and output is emulated twice.
- **B. linear-tui's own host process per agent (chosen by the user).** No
  outside dependency and one emulation. We own replay, resize, and
  cleanup.
- **C. linear-tui owns the PTY.** Simplest, but the agent dies with
  linear-tui, which is an anti-goal.

Inside B, the host could keep a byte log and replay it on attach, or run
the emulator itself. A trimmed log loses mode changes and nothing answers
the agent's queries while no pane is open, so **the host runs the
emulator** and sends a snapshot on attach. The spike proved the snapshot
at rest; the host tests prove the rest.

## Design

### Build (my call)

- A cargo feature `agent-terminal`, off by default. Its dependencies are
  declared under `cfg(unix)`: `ghostty-vt` (pinned `=0.9.0`, default
  features off, so no Kitty graphics) and a PTY crate (`portable-pty`,
  as in the spike).
- Use cases, CLI parsing, and key bindings are always compiled. Only the
  infra that hosts and attaches, and the painting of the pane, are behind
  the feature. Without it they answer: "this build has no embedded
  terminal (install a release binary, or build with
  `--features agent-terminal`)".
- A build with the feature needs Rust 1.96 or newer, network on the
  first build (macOS), or Zig 0.17 (Linux).
- `Cargo.lock` gains the optional tree. It is never compiled by the
  default build, so the MSRV job still passes, but the `audit` job scans
  it. It includes an `openssl-sys` entry through the binding's build
  script on macOS and Windows, where it is not built against OpenSSL.
- Release binaries for macOS and Linux turn the feature on. The Linux
  release job installs Zig 0.17. Windows builds without it.
- CI gains one job per OS (macOS, Linux) that runs fmt, clippy, and tests
  with the feature, and builds it for every release target that carries
  it (both macOS architectures, x86_64 Linux). The spike covered arm64
  only, so this job is what proves the others. The existing jobs stay
  without the feature. `mise run verify` gains a variant with the
  feature, since the default one never compiles it.
- A release target that cannot build the feature fails the release job.
  It does not ship without the feature. (My call: fail fast.)
- `tests/architecture.rs` adds `ghostty_vt` and `portable_pty` to the
  crates the core may not name.
- The new use cases are listed under "Not end to end" in
  `tests/e2e/main.rs`: they involve no Linear, and the host tests cover
  them. The e2e workflow stays without the feature.
- AGENTS.md's "nothing outside the toolchain" stays true for the default
  build and gains a note on the feature.

### The host

`linear-tui agent start <ISSUE> --cwd <dir> -- <command…>` starts a
background process (a hidden `linear-tui agent host` invocation). It
returns once the host is listening and the agent's command has started.
A command that cannot be started fails the start, with the reason, so a
hand-off that cannot start an agent changes nothing in Linear.

- The host detaches into its own session with null stdio, so it survives
  the `handoff` command, the terminal, and linear-tui.
- **One host per issue, by a lock.** The host holds an exclusive lock on
  `<state>/agents/<ISSUE>.lock` for its whole life. Only the lock's
  holder binds or removes `<ISSUE>.sock`. A start that cannot take the
  lock is refused. A socket is stale when its lock can be taken, never
  merely because nobody answered in time.
- It opens a PTY, starts the command in `<dir>`, and feeds the output to
  a libghostty-vt terminal that it owns. It writes the emulator's replies
  back to the PTY.
- It turns on continuation tracking (`set_continuation_max_bytes`) when
  it creates the terminal, so a snapshot taken in the middle of an escape
  sequence or a character is whole.
- Environment of the agent: the caller's, with `TERM=xterm-256color`,
  `COLORTERM=truecolor`, `LINEAR_TUI_ISSUE` set, and `TMUX`, `TMUX_PANE`,
  `TERM_PROGRAM`, `TERM_PROGRAM_VERSION` removed. (My call.)
- The directory `<state>/agents/` is `0700` and the socket `0600`. The
  host also checks that a connecting peer is the same user. The path
  must fit a Unix socket's limit (104 bytes on macOS); a start whose
  path would not fit is refused with words that say so.
- **Colours.** Before any pane has attached, the host answers colour
  queries with a dark default (light text on a dark ground). An
  attaching client sends the outer terminal's foreground and background
  when it knows them, and the host answers with those from then on.
  linear-tui learns them once at launch, in raw mode and before its own
  input reader starts, by asking OSC 10 and 11 followed by DA1 and reading
  the terminal's input until DA1's answer (at most a second). Asked once:
  a theme switched during the session is not picked up. The palette (OSC 4) is
  not passed: the hello's shape is frozen, so palette queries get the
  emulator's standard palette.
- **Size.** The PTY starts at 100 by 30 and takes the size of the latest
  attacher. Several attachers may be connected; all see the output. The
  host tells every client the new size, and each resizes its own
  terminal to match. linear-tui learns a size another attacher gave and
  does not resize the agent back on its own (two would take turns for
  ever); a key or paste sent to its pane, the pane taking the keys, or
  its own inner size changing (an outer resize, the layout changing) asks
  for its own size again. A pane smaller than that size shows the part of the
  grid around the cursor, bottom left first, since agents keep their
  input at the bottom.
- **A slow client never stalls the agent.** Each client has a bounded
  queue that the host fills without blocking. A client that falls behind
  the bound is dropped; it attaches again and gets a fresh snapshot.
  (linear-tui stops reading while `$EDITOR` runs, so this happens.)
- **A silent client never holds a connection.** A connection has 5
  seconds to send its whole hello, and an asker, once answered, 5 seconds
  to send its stop or leave; past that the host drops it. An attached
  client may stay idle for as long as it likes.
- **Input waiting for the agent is bounded.** A client's input comes in
  frames of up to 16 MiB, each read whole before anything is done with
  it. One frame at a time is on its way to the agent; a connection whose
  next frame finds one on its way holds that frame and reads nothing more
  until its turn, so its client waits on its socket and no input is
  dropped. So the host holds at most the frame on its way plus one frame
  per attached connection, and each frame reaches the agent whole, never
  mixed with another's. The host's own answers to the agent's terminal
  queries have a budget of their own, 64 KiB, and queue behind the frame
  on its way; past the budget they are dropped, with a warning in the
  log: an agent that has left that much unread would not read them
  either.
- **Exit.** When the agent exits the host keeps the last screen for 10
  minutes, then removes its socket and lock and exits. (My call.) An
  exited agent does not count as working on the issue: it does not stop
  a hand-off, and a new start takes its place.
- **Stop.** On `agent stop` the host hangs up the agent's process group,
  kills the group after 5 seconds if it still runs, then tells every
  client the agent exited, removes its socket and lock, gives each
  connection up to a second to write that out, and exits. So a pane ends
  as exited, on every platform.
- **Organisation.** A host records the Linear organisation its start
  command was signed in to. Rows show an agent only in that
  organisation. The socket is still named by the issue identifier alone,
  so a second organisation's `ENG-42` cannot be started while the first
  runs. (My call for the first version; see Risks.)

### The protocol

Length-prefixed frames over the socket. The first frame each way is a
hello.

- The client's hello says its protocol version, its emulator version,
  and why it connects: to **attach** (with its size and, when known, the
  outer colours) or to **ask** (state only). Asking never resizes.
- The host's hello says its protocol version, its emulator version, the
  organisation, the state, title, command, directory, and size.
- **Three frames never change shape across versions:** the hellos, the
  state answer, and stop. So any linear-tui can list and stop any host.
- An attach is refused when the protocol or emulator versions differ,
  since the snapshot is the emulator's own format. The refusal says the
  agent runs on, and that it must be stopped and started again to be
  shown by this linear-tui. `agent list` marks such hosts.
- Client to host after hello: input bytes, resize, stop.
- Host to client after hello: snapshot, output bytes, size change, state
  change, title change, exited.

On attach the host sends a snapshot, then every output chunk in order.
The client decodes the snapshot into its own terminal and feeds it the
same chunks, so both hold the same state. The client throws away its own
emulator's replies; only the host answers the agent.

### State of an agent (my call)

The host reports one of the existing `AgentStatus` values:

- `Blocked`: the agent rang the bell or asked for a notification (OSC 9,
  OSC 777). It stays `Blocked` until the user's next input, whatever the
  agent prints meanwhile.
- `Working`: not blocked, and output in the last 3 seconds. Output in
  the second after a resize does not count: it is the agent repainting.
- `Idle`: neither.
- `Done`: the agent has exited.

### Use cases (`core/usecase/agent.rs`, one test per rule)

`AgentLink` gains where the agent comes from (herdr, the `agents`
command, or a host), so the rules below can tell them apart.

- **Start a hosted agent.** One per issue: refused when one is running
  for that issue, naming `g w`; one that has exited is replaced. The
  identifier must read as an issue identifier; the directory must exist;
  the command must not be empty.
- **Stop a hosted agent.** Refused when none works on the issue.
- **List hosted agents.** Issue, command, directory, state, and whether
  this linear-tui can show it.
- **See which agent works on an issue** changes: hosted agents count,
  beside those herdr or the `agents` command report, inside herdr too.
  A running hosted agent on an issue is the one shown, before any other,
  so the row and `g w` always mean the same agent. (My call.)
- **Hand an issue off** changes: a hosted agent that has exited does not
  stop a hand-off.
- **Jump to the agent** (`g w`) changes. When a hosted agent runs on the
  issue, or has exited and its last screen is still kept: open its pane,
  or close the pane when it already shows that agent, or swap when it
  shows another. Otherwise as today: herdr inside herdr, the `show`
  command elsewhere, and the refusal now names both ways. A `--headless`
  instance holds it, as it holds `show`.
- **Send the notes** (`Ctrl+S`) changes. When the pane is open and the
  agent takes bracketed paste, the prompt is pasted into that agent and
  not submitted, so the user reads it and presses Enter. When the agent
  does not take bracketed paste the notes are not sent and the user is
  told why: the prompt's lines would be submitted one by one. With no
  pane open, as today.

The core stays free of I/O: the use cases ask through new
`usecase::agent::Request` variants, carried out in `infra/`.

### Commands (`docs/cli.md`, each with its `Covers:` line)

- `linear-tui agent start <ISSUE> --cwd <dir> -- <command…>`
- `linear-tui agent list [--json]`
- `linear-tui agent stop <ISSUE>`

`agent::jump` stays under "Not from the command line".

### The pane

```
┌ sidebar ┬ Engineering › Issues ─────────┬ ENG-42 · ✳ Claude Code ───────┐
│ Inbox   │ ▲ ENG-42 Checkout fails on…   │ ● I'll start by reproducing   │
│ My Iss… │   ENG-51 Coupon rounding      │   the empty-cart failure…     │
│ Views   │ ● ENG-63 Export times out     │ > _                           │
├─────────┴───────────────────────────────┴───────────────────────────────┤
│ agent has the keys · Ctrl+\ back to linear-tui                          │
└─────────────────────────────────────────────────────────────────────────┘
```

- **Layout.** The pane takes the right half of the content area. When
  the content area is under 120 columns it takes all of it while open.
- **Focus.** Opening the pane gives it the keys. `Ctrl+\` (also read as
  `Ctrl+4`) moves the keys between pane and board; `[agent] leave_key`
  changes it. A click focuses whichever side it lands on. The focused
  side's border and the status bar say who has the keys. When the pane
  covers the board, the leave key closes the pane, since there is no
  board to move to and `g w` would act on a row the user cannot see.
- **Keys.** With the pane focused, three keys stay with linear-tui: the
  leave key, `Shift+PageUp`, and `Shift+PageDown`. Every other key press
  is encoded by libghostty-vt's key encoder from the terminal's modes
  and sent to the host. No other linear-tui binding answers.
- **Paste.** linear-tui turns on bracketed paste in the outer terminal,
  and turns it off and on again around `$EDITOR`, as it does the mouse.
  With the pane focused a paste goes to the agent through libghostty-vt's
  paste encoder. With the board focused a paste is typed into the text
  field in front, as it is today, and does nothing when there is none.
- **Wheel.** Over the pane it scrolls the scrollback, or goes to the
  agent when the agent tracks the mouse. On the agent's alternate
  screen, which has no scrollback, it does nothing unless the agent
  tracks the mouse. Any key returns to the bottom. `Shift+PageUp` and
  `Shift+PageDown` scroll by a page.
- **Painting.** Cells are painted from the render state into the frame's
  buffer: text, wide cells with their spacers skipped, bold, italic,
  faint, underline, strikethrough, inverse; concealed text (SGR 8) as
  blanks in its colours, so it never shows. Palette colours go out as
  indexed colours and unset ones as the terminal's default, so the pane
  follows the user's theme; RGB goes out as RGB.
- **Cursor.** Shown at the agent's position when the pane is focused and
  the agent shows it.
- **Synchronized output.** While the agent holds a frame (mode 2026) the
  pane keeps its last picture, for at most 150 ms.
- **Latency.** Within 16 ms of the host broadcasting the output containing
  a key's echo, linear-tui finishes writing the first frame containing that
  echo to the outer terminal, including the end of the synchronized update.
  Measure visible-pixel latency separately: completing the write does not
  mean the terminal or display has presented the frame.
- **Title.** The pane's title is the issue and the agent's title.
- **Exit.** When the agent exits the title says so and the keys go back
  to the board. The pane keeps the last screen until closed.
- **Clipboard writes and notifications from the agent** are not passed
  to the outer terminal in the first version.

### Pane latency measurements

On macOS arm64 with cmux 0.65.2, a release-mode probe at `54f5e20` alternated
an echo marker through a real PTY and the pane. A separate baseline wrote the
same marker directly to cmux, bypassing linear-tui. In each run all 110
changes matched; the figures below exclude the first 10 warm-up samples.

| Interval | Median | p95 | Worst | Over 16 ms |
|---|---:|---:|---:|---:|
| Host broadcast → terminal write complete (acceptance) | 5.77 ms | 6.47 ms | 8.97 ms | 0/100 |
| Host broadcast → first captured cmux frame showing the change | 26.59 ms | 35.54 ms | 36.44 ms | 94/100 |
| Direct write start → first captured cmux frame showing the change | 19.69 ms | 28.03 ms | 29.81 ms | 71/100 |

The write target passed in this run. ScreenCaptureKit measures changed window
pixels, not physical display scanout. The direct baseline shows why 16 ms is
not a visible-pixel guarantee; the two runs are not paired measurements.

### The control channel

Only a person at the keyboard reaches an agent's terminal. (My call.)
The rule is enforced where the action is taken, for every key or command
that came through the control channel, one at a time. It is not enforced
on the batch, since one `press` carries several keys and `run` reaches
the same actions through the palette.

- `linear-tui tui screen` shows the pane's area as one line naming the
  issue, not its contents.
- Opening, closing, or focusing the pane is refused. So is any key or
  text while the pane has the keys.
- Showing an agent's terminal any other way is refused too: `g w` from the
  control channel is refused before it does anything, whatever it would do
  (`usecase::agent::jump`, its `control` argument), so herdr is asked to
  focus no agent's pane and no `show` command runs.
- Handing the notes to an agent is refused (`usecase::notes::send`, its
  `control` argument): inside herdr, where the plugin prompts the agent
  with them, and while a pane is open, where they would be pasted into the
  agent. The notes are kept. Outside herdr with no pane, copying them to
  the clipboard reaches no agent and is allowed; writing notes is never
  refused; a hand-off still starts a new agent with its notes, as
  `linear-tui issue handoff --note` does.
- A chord never spans the person and the control channel
  (`usecase::agent::drive`, its `Turn`): a command that acts runs with no
  chord pending and puts the person's back when it ends, however it ends,
  so a chord it began is dropped and one the person began is theirs.
- Each refusal says that a person does this at the keyboard, and that
  the control channel does not show or reach an agent's terminal
  (`Refusal::KeyboardOnly`).
- **While a pane has the keys, the control channel changes nothing on
  screen.** `press`, `type`, `run`, `open` and `quit` are refused before
  they do anything, a board command too, with one refusal that says a
  person is using an agent's terminal (`usecase::agent::drive`). The pane
  has the keys under an overlay too: the help or a picker over it would
  otherwise be closed, or opened, by the control channel, and the person's
  next keys would go where they did not mean them. `screen` still answers.
- **The keys move into a pane only by a person's own action.** A command
  that makes the pane cover the board (the sidebar shown, its width
  changed) does not give the pane the keys, however many frames follow:
  every command that acts marks the control channel as having acted last,
  and only the person's own input (a key, a click, the wheel, a paste, a
  resize of their terminal) clears that mark. While it is set, `fit_pane`
  leaves the keys with the board (`usecase::agent::covering_pane_takes_the_keys`),
  the status bar says the pane waits, and the person's next key press gives
  it the keys and does nothing else; the leave key closes it.
- A refused command changes nothing, a launch restore included: an action
  runs with a restore still on its way set aside, and the restore ends only
  once the action is carried out.

Note (2026-12-05, UPR-175): the list of refusals above did not cover two
indirect routes. A layout change from the control channel (`Ctrl+B` on a
terminal near 120 columns of content) brought the pane over the board, and
`fit_pane`, which runs after the frame and outside `Runtime::guarded`, gave
it the keys, so the person's next board keys went to the agent. And `run`
of a command that opens a picker or a text field, while the pane had the
keys, put it over the pane, so the person's next keys for the agent went to
it. The stricter rule closes both: refuse every acting command while the
pane has the keys, and never let the control channel's layout give a pane
the keys. Of the two ways to close the layout route (refuse a command that
would make the pane cover the board, or leave the keys where they are), the
second was taken: it does not depend on predicting the layout, so it also
holds for a change that lands later (a saved sidebar width read back after
the command), and no sequence of control commands, followed by any number
of frames, ends with the keys in a pane that did not have them. The cost,
accepted: an agent cannot drive the board while a person types in a pane.

Note (2026-12-06, UPR-191): the refusal of `g w` covered only the embedded
pane. The two older routes still ran from the control channel: inside herdr,
`g w` asked herdr's plugin to focus the agent's pane, and with `[agent] show`
set it ran that command, which brings the agent's terminal beside
linear-tui. No byte reached the agent, but its terminal moved in front of the
person, so their next keys could land in it. The rule now covers every way
of showing an agent's terminal: `g w` from the control channel is refused in
the use case, before any other answer (even "No agent is working on ENG-42"
or a missing setting), with the one refusal the pane already used, its words
widened to "does not show or reach an agent's terminal". The runtime's
backstop (`Reach`) undoes a herdr `Focus` or a `Show` that slips past it as
it undoes a pane request. This changes shipped behaviour: a script that
brought an agent forward with `linear-tui tui press "g w"` or `tui run` is
now refused. `g w` from the person's keyboard is unchanged on every route.
The other ways linear-tui shows an agent were checked: a click acts only on
the pane and reaches the app only from the terminal; nothing follows a
hand-off or a launch restore by showing an agent. Two things were left
open, and are closed in the same change. A `g` sent alone by the control
channel left the chord waiting, so the person's next `w` ran their own
`g w` (and a `g` the person had typed would take the control channel's next
key): a chord now never spans the two. And `Ctrl+S` inside herdr with no
pane open handed the notes to an agent from the control channel, through
the plugin's `herdr agent prompt`: it is now refused there too, so nothing
from the control channel reaches an agent. The routes text takes to an agent
were checked: keys and pastes into a pane (refused, and a paste only ever
comes from the terminal), the notes through herdr (now refused), the notes
on the clipboard outside herdr (allowed: no agent until the person pastes),
and a hand-off's prompt file (allowed: it starts a new agent, as the command
line does). The plugin's own introduction to a new agent (`event.sh`) is
herdr's doing, not linear-tui's. The headless instance's held entries for
herdr's focus, the `show` command and the notes for herdr were removed, as
nothing can ask for them any more.

### Rows

A background watcher, like the one for the `agents` command, asks each
host for its state when linear-tui starts, every 10 seconds, and after a
start, a stop, or `g w`. It runs inside herdr too. The UI thread never
waits on a host. Rows show only hosts of the organisation on screen.
A row shows its host's state; an exited agent (`Done`) marks it done
while the host keeps its last screen, without counting as working.

### The recipe (`examples/handoff/host.sh`)

Like `cmux.sh`, but in place of opening a cmux workspace it runs
`linear-tui agent start "$LINEAR_TUI_ISSUE" --cwd "$path" -- "$agent" …`.
linear-tui still learns nothing about worktrees.

## Testing

- One test per rule of each new or changed use case; `usecase_spec` and
  `architecture` pass with and without the feature.
- Host tests against a stub agent (a script) on a real PTY: start, a
  command that cannot start, attach, input reaches the agent, resize, a
  second attacher, a client that stops reading is dropped and the agent
  runs on, stop ends the agent's children too, exit and the linger (with
  a short limit), two starts at once (one wins), a host that is slow to
  answer is not taken for stale, a version mismatch can still be listed
  and stopped.
- **The protocol's one invariant, as a property test:** a random stream
  of terminal output, cut into random chunks, with an attach at a random
  point, including inside an escape sequence and inside a character. The
  client's screen equals the host's.
- Render tests: a terminal fed known bytes, painted into a test backend,
  with indexed, default, and RGB colours.
- TUI tests: `g w` opens, swaps, closes; focus and the leave key; the
  leave key closes a pane that covers the board; keys do not reach
  bindings while the pane has them; `Ctrl+S` pastes, and is refused
  without bracketed paste; every control channel refusal, through
  `press`, `type`, and `run`.
- By hand: Claude Code and Codex in Apple Terminal, Ghostty, and tmux;
  quit linear-tui and confirm the agent lives; reattach; the wheel in an
  agent that tracks the mouse.

## Risks

- **A third-party binding.** `ghostty-vt` is maintained for another
  project and calls macOS its only supported runtime. It is pinned, its
  downloads are checksummed against the official release, and the probe
  ran on Linux. If it goes stale we take over its sys crate.
- **Two builds.** `cargo install` users lack the feature unless they ask
  for it. The docs say so wherever the feature is described.
- **An upgrade can hide a running agent.** A linear-tui with a newer
  emulator cannot show an agent started by an older one. The agent runs
  on and can be stopped, but the user must restart it to see it.
- **State guesses.** Working, blocked, and idle are read from bells and
  quiet time, so an agent that never rings is never `Blocked`.
- **Keys from a plain terminal.** Without the Kitty keyboard protocol
  outside, `Shift+Enter` and `Ctrl`+punctuation reach the agent as their
  legacy forms. Troubleshooting names the terminals that have it.
- **Width disagreements.** libghostty-vt and the outer terminal may
  differ on an emoji's width; such a row can be off by a cell.
- **Hosts left behind.** A host whose agent never exits lives until
  stopped. `agent list` shows them; `agent stop` ends them.
- **Hosts killed with the terminal.** On Linux, systemd may kill every
  process of a terminal's scope or of a session at logout, a detached
  host included. Troubleshooting says how to tell and what to set.
- **One name per issue identifier.** Two organisations with the same
  team key cannot both run an agent on `ENG-42`. Fixing it later moves
  the socket, which running hosts would not follow.
- **Releases publish before they build.** release-plz publishes the
  crate before the binaries are built, so a feature build that fails
  there leaves a release without binaries. The CI job above is the guard.
- **First FFI dependency.** No `unsafe` of our own is needed; the binding
  holds it.

## Left to the builder

- The frame encoding of the protocol and the module layout under
  `infra/` and `interface/tui/`.
- How the host detaches and locks (safe wrappers, no `unsafe` of our
  own).
- How the main loop meets the latency rule.
- The split into pull requests. One logical change each; a likely order
  is host and commands, then the pane, then scrollback, paste, notes and
  state, then release CI and docs.

## Later

`agent attach`, a peek at the agent's last lines on the issue page,
selection and links, notifications when an agent needs the user, the
pane as its own crate, a Homebrew tap with the feature on.
