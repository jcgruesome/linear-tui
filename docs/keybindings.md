# Keybindings

Shortcuts follow [Linear's own keyboard shortcuts](https://linear.app/docs)
wherever a terminal allows it, so muscle memory carries over from the web app.
`?` shows every shortcut inside Lineup, and `Ctrl+K` lists what can be done
where you are, with its key. The status bar at the bottom hints at the keys that
matter on the current screen.

## Command palette

`Ctrl+K` opens the command palette, as in Linear. It lists what can be done
where you are, with the key that does the same next to each entry, so it
also teaches the shortcuts. Type to narrow it down: letters match in order,
`cs` finds **C**hange **s**tatus, then `Enter` to run, or `Esc` to close.
`↑` / `↓` (or `Ctrl+p` / `Ctrl+n`) move; recently used commands come first.

The palette also goes places. Type an issue ID or part of a title, or the name
of a team page, saved view, favorite, project, or cycle, and `Enter` opens it.
Issues already loaded match at once. Linear is searched after you pause typing,
so an issue that is not in a list on screen can turn up too. Start the query
with `>` to see commands only.

A command that needs a value, such as *Change status…*, *Assign to…*,
*Group by…*, *Switch team…*, *Switch workspace…*, or *Filter…*, turns the
palette into a list of choices; `Esc` (or `Backspace` on an empty query) steps
back to the commands.

The same pickers open directly with `s`, `p`, `a`, `t` and `f`, and narrow as you
type there too. Until you type, they keep their single keys: `j` / `k` to move,
`1`-`9` to pick, `q` to close; an upper-case letter starts a query.

## Navigation

| Key | Action |
| --- | --- |
| `j` / `k`, `↓` / `↑` | Move cursor down / up |
| `g` `g` / `G` | Jump to first / last item |
| `Enter`, `Space` | Open (Linear: peek) |
| `Esc` | Back / close |
| `J` / `K` | Next / previous issue, in the detail view |
| `Tab` | Move focus between the sidebar and the content |
| `Ctrl+b` | Show / hide the sidebar |
| `h` / `l` | Fold / unfold a Favorites folder (while the sidebar has focus) |
| `g` `a` / `g` `b` / `g` `e` | Active / Backlog / All issues of the current team |
| `g` `m` / `g` `v` / `g` `p` / `g` `c` | Go to My Issues / Views / Projects / Cycles |
| `g` `s` | Go to Settings ([configuration.md](configuration.md#settings-screen)) |
| `1`-`5` | Team issues / My Issues / Projects / Cycles / Views |
| `Ctrl+d` / `Ctrl+u` | Half page down / up |
| `PgDn` / `PgUp` | Full page down / up |

## List display

| Key | Action |
| --- | --- |
| `Shift+Tab` | Next preset: Active → Backlog → All issues (on a Views page: Issues ⇄ Projects tab) |
| `D` | Group by status → assignee → priority → project → none |
| `z` / `Z` | Fold the group under the cursor / fold or unfold every group |

## Issue actions

| Key | Action |
| --- | --- |
| `c` | Create a new issue (`Ctrl+Enter` to save) |
| `s` | Change status |
| `p` | Change priority |
| `Shift+1` … `Shift+4`, `Shift+0` | Set priority directly (Urgent → Low, None) |
| `a` | Assign to someone |
| `i` | Assign to me |
| `r` | Rename the issue (`Enter` to save) |
| `e` | Edit the description in `$VISUAL` / `$EDITOR` (`vi` when neither is set) |
| `m` | Add a comment (`Ctrl+Enter` to send) |
| `Ctrl+K` → *Reply to comment…* | Reply in a comment's thread, on the issue page |
| `Ctrl+K` → *Edit comment…* / *Delete comment…* | Change or remove one of your comments, on the issue page |

`e` lends the terminal to your editor and saves what you write when it exits;
quitting with an error (Vim's `:cq`) leaves the description as it was. A
headless instance (`lineup --headless`) has no terminal to lend, so `e`
opens a field of its own there (`Ctrl+Enter` to save).

## Copy and open

| Key | Action |
| --- | --- |
| `Ctrl+.` or `y` | Copy the issue ID |
| `Ctrl+Shift+,` or `Y` | Copy the issue URL |
| `Ctrl+Shift+.` | Copy the suggested git branch name (in other terminals, from `Ctrl+K`) |
| `o` | Open the issue (or project) on linear.app |

Copying uses the OSC 52 terminal escape, so it works over SSH. If nothing lands
on your clipboard, see [troubleshooting.md](troubleshooting.md#copying-does-nothing).

## Search and filtering

| Key | Action |
| --- | --- |
| `/` | Filter the visible list as you type |
| `Ctrl+G` | Search all of Linear for the current query (while filtering) |
| `f` / `Shift+F` | Filter by status & priority / clear filters |

## Notes for your agent

Linear has no agent beside it, so these are Lineup's own. Jot remarks while
you read, then send them all as one prompt: to the agent in a pane open beside
the board, else inside [herdr](herdr.md) to the agent in the same workspace,
anywhere else to the clipboard. See [agents.md](agents.md).

| Key | Action |
| --- | --- |
| `n` | Note on the issue under the cursor (`Ctrl+Enter` to add) |
| `Shift+N` | Note on the whole view |
| `Ctrl+S` | Send the notes to your agent. With an agent's pane open and the board focused, the notes are pasted into that agent, not submitted, and the pane takes the keys: read them, then Enter. The status says so once the agent has taken them whole; if it could not (its connection went, or the pane closed before the paste began), they are on the clipboard and kept as notes. An agent that does not take a paste whole (bracketed paste) is not sent them, since each line would be submitted on its own; they are kept. While the pane opens they wait; once its agent has exited they go where they go with no pane. With the pane focused, `Ctrl+S` is the agent's |
| `g` `w` | Go to the agent working on the issue. On an issue with an agent Lineup hosts, its terminal opens in a pane beside the board ([below](#in-an-agents-pane)); `g` `w` again closes the pane, and the agent keeps running. Otherwise, inside herdr its pane comes to the front; with `terminal = "cmux"` a cmux agent is docked beside Lineup, or sent back ([configuration.md](configuration.md#in-cmux)); elsewhere the command set as `show` brings it beside Lineup, or sends it back ([agents.md](agents.md#12-agents-beside-lineup-outside-herdr)) |
| `b` | Build, as in Linear: opens the Build dialog on the issue (the agent, where it starts, the repository, and what to build), then starts a coding agent on it ([agents.md](agents.md#8-building-an-issue)) |
| `Ctrl+K` → *Build now* | Build straight away, with the repository's settings, as Linear's Build button does |

Inside herdr, an issue row also shows the state of the agent working on it:
`▲` waiting for you, `●` working, `○` idle, `✓` done. An agent Lineup hosts
marks its row the same way in any terminal, and so does a cmux agent with
`terminal = "cmux"`; every mark is in
[agents.md](agents.md#10-rows-and-their-marks).

## In an agent's pane

`g` `w` on an issue with a hosted agent opens its terminal in a pane on the
right half of the content area, the part right of the sidebar. The pane has the
keys at once. While it has them, none of Lineup's own bindings run, and
every key goes to the agent.

| Key | Action |
| --- | --- |
| `Ctrl+\`, the leave key | Move the keys between the pane and Lineup (`leave_key` under `[agent]` changes it, see [configuration.md](configuration.md#agent)). When the pane covers the board, it closes the pane instead |
| every other key | Goes to the agent, `Ctrl+C` included |
| `Shift+PageUp`, `Shift+PageDown` | Scroll the pane's scrollback up or down by a page. Lineup keeps them: they never reach the agent. On an agent's full-screen (alternate) screen, which has no scrollback, they do nothing |
| wheel | Over the pane: scrolls its scrollback by 3 rows, or goes to the agent when the agent tracks the mouse in a mode that reports the wheel (not X10's mode 9 alone, which reports only button presses), unless it asks for the mouse in pixels (mode 1016): Lineup does not know your terminal's pixels, so the wheel scrolls the scrollback instead. On an agent's full-screen (alternate) screen it does nothing unless the agent tracks the mouse. It still reads back over an exited pane while its last screen is kept, and it never moves the keys |
| paste | Goes to the agent as one paste |
| click | In the pane: gives it the keys, while its agent runs. Anywhere else: gives them to the board |

- Scrolling is the pane's own: the agent, and any other Lineup showing
  it, are not scrolled. While the view is back from the bottom, the pane's
  title says how far (`· 120 lines back`). Anything typed or pasted to the
  agent, or a wheel turn sent to it, returns the view to the bottom first.
- The status bar says who has the keys, with your leave key in place of
  `Ctrl+\`: `agent has the keys · Ctrl+\ back to Lineup` beside the
  board, `agent has the keys · Ctrl+\ closes the pane` when the pane covers
  it. While the pane opens it reads `opening the agent's terminal` in their
  place. When the board has the keys beside a live pane, its hints end with
  the leave key and `agent`.
- Under 120 columns of content area (the width right of the sidebar), the pane
  covers the board. The board never has the keys then: a live pane has them,
  and the leave key closes it. An ended pane gives no key to any binding: the
  leave key closes it, `Ctrl+C` still quits, and any other key only shows a
  status.
- While the pane is opening, keys are dropped, not run as bindings, but the
  leave key works. An error, the help, or a picker open over the pane takes the
  keys until it closes.
- When the agent exits, or the connection to it is lost, the board gets the
  keys back. If the pane had them, key presses and pastes are dropped for the
  next 750 ms, so what was being typed to the agent does not run as
  bindings.
- The pane stays open with the agent's last screen. Its title says `exited`,
  or `gone` when only the connection went and the agent may still run. Over
  the board, the status bar says `agent has exited` or `agent is gone`, and
  the leave key closes the pane, `Ctrl+C` still quits, and any other key
  only shows a status; an error, the help or a picker open over it takes the
  keys first. Beside the board, `g` `w` on its issue closes it.
- An agent Lineup hosts marks its issue's row with its state, as herdr's
  agents do, and once it has exited with `✓` for as long as its host keeps its
  last screen (10 minutes). An exited agent does not count as working on the
  issue: it can be built again.
- `g` `w` on another issue with a hosted agent swaps the pane to that agent. If
  the terminal is too small to show it, the pane open stays as it was, and the
  status says why.
- The agent draws for the size of the last pane that asked. With a second
  Lineup showing the same agent at another size, the agent takes that
  size and this pane shows its screen at it, cut or with room to spare, until
  you act on this pane: a key or a paste sent to it, or the pane taking the
  keys, gives the agent this pane's size again first, and so does this pane
  changing size (the terminal resized, or the board beside it shown or
  hidden). A size the other Lineup gives is never answered with a resize,
  so the two never take turns.
- An agent that asks for the terminal's colours (OSC 10 and 11, as agents do to
  tell a light theme from a dark one) hears your terminal's foreground and
  background, which Lineup asks your terminal for once at launch (keys
  typed in the moment it waits for the answer, at most a second, are lost).
  It does not ask again, so a theme you switch to while Lineup runs is
  heard by agents only after you restart lineup. A
  terminal that does not answer within a second leaves the agent hearing light
  text on a dark ground. Its answer may still come later (over a slow link,
  or through a multiplexer): for 5 seconds after launch Lineup then drops
  such an answer rather than read it as key presses, and holds an `Alt+]` you
  type until the next key shows it is not one. Palette queries (OSC 4) are answered with the
  emulator's standard palette, not yours: Lineup does not pass the palette
  to the agent's host.
- A terminal without the [kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/)
  sends `Ctrl+\` as `Ctrl+4`, so when the leave key is `Ctrl+\`, Lineup
  also reads `Ctrl+4` as it. Likewise `Ctrl+5`, `Ctrl+6` and `Ctrl+7` for a
  leave key of `Ctrl+]`, `Ctrl+^` and `Ctrl+_`. It works one way only: a leave
  key of `Ctrl+4` is not read from `Ctrl+\`.
- Only a person at the keyboard reaches the pane. `lineup tui` neither
  opens it, closes it, nor types into it ([cli.md](cli.md#lineup-tui-command---json---workspace-path)).

## Settings screen

On the settings screen (`g` `s`) the keys act on the setting under the cursor.
`?` and `Ctrl+K` open the help and the palette there too; the palette offers
these as *Change setting*, *Unset setting*, *Next settings section*,
*Previous settings section*, and *Leave settings*. See
[configuration.md](configuration.md#settings-screen).

| Key | Action |
| --- | --- |
| `j` / `k`, `↓` / `↑` | Move between settings |
| `Enter`, `Space` | Change: flip a switch, pick from a list, or type a value |
| `x`, `Backspace` | Unset, back to the default |
| `Tab` / `Shift+Tab` | Next / previous section |
| `Esc`, `q` | Back to where you were |

## Other

| Key | Action |
| --- | --- |
| `t` | Switch team (or Enter / click on the team row in the sidebar) |
| `Ctrl+K` → *Switch workspace…* | Switch to another signed-in Linear workspace ([authentication.md](authentication.md#several-workspaces)) |
| `Ctrl+r`, `F5` | Refresh the current view |
| `?` | Show all shortcuts |
| `q` | Quit (on a nested page: go back) |
| `Ctrl+c` | Quit from anywhere, except in an agent's pane, where it goes to the agent |

## Mouse

| Action | Effect |
| --- | --- |
| Click a row | Select it; click it again to open it |
| Click a sidebar entry | Go there; a folder folds, the team row opens the team switcher |
| Click a preset chip, tab, or group header | Switch preset or tab / fold the group |
| Click a popup or palette entry | Choose it; click outside to close |
| Click in an agent's pane | Give it the keys, while its agent runs; a click anywhere else gives them to the board ([above](#in-an-agents-pane)) |
| Click a link in an issue | Follow it: a link to another Linear issue opens that issue here, any other opens in the browser. Links are underlined; a URL written out is one too |
| Wheel | Scroll whatever is under the pointer |

## Text fields

Search, comments, notes, renaming, and the new-issue form accept readline-style editing:
`Ctrl+w` (delete a word), `Ctrl+u` / `Ctrl+k` (delete to the start / end),
`Ctrl+a` / `Ctrl+e` (jump to the start / end), and the arrow keys. In multi-line
fields `Enter` breaks the line and `Ctrl+Enter` (or `Alt+Enter`) submits; `Esc`
cancels.

A paste goes to the text field or filter in front, and to nothing when there
is none: the board never runs a paste as bindings. It never submits a field,
confirms anything, or moves between the fields of a form. In a single-line
field, line breaks inside the text become one space; in a multi-line field they
stay line breaks. Tabs and other control characters are dropped. In the
palette or a picker, a paste goes into the filter and never picks. With an
error or the help in front, a paste does nothing, and they stay open. While an
agent's pane has the keys, a paste goes to the agent instead. A paste also
ends a key sequence begun before it (such as `g`), so the key typed next starts
afresh.


### In the Build dialog

| Key | |
| --- | --- |
| `Tab` / `Shift+Tab` | Next or previous part: Agent, Environment, Repository, What to build |
| `←` / `→`, `j` / `k` | Change the choice on Agent, Environment or Repository |
| `Enter` | Build, on a choice (in *What to build* it breaks the line) |
| `Ctrl+Enter` | Build, anywhere in the dialog |
| `Esc` | Close the dialog, building nothing |

## Differences from Linear

A terminal cannot deliver every shortcut the web app uses, and a few of Linear's
actions have no meaning here. Where they differ:

| Linear | Lineup | Why |
| --- | --- | --- |
| `Ctrl+.`, `Ctrl+Shift+,`, `Ctrl+M` | also `y`, `Y`, `m` | Legacy terminals cannot distinguish `Ctrl`+punctuation, and `Ctrl+M` *is* `Enter`. The originals work in terminals supporting the [kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) (kitty, Ghostty, WezTerm, foot, Alacritty), which is enabled automatically when available. |
| `Cmd+K` (command menu) | `Ctrl+K` | A terminal never receives `Cmd`. `Ctrl+K` is what Linear uses outside macOS; inside a text field it keeps its readline meaning (delete to the end). |
| — | `e` | Linear edits a description in place, with no key to reach it; a terminal hands it to your editor. |
| `j` / `k` (next / previous issue in the issue view) | `J` / `K` | In the detail view `j`/`k` scroll the text, which a terminal cannot do with a trackpad. |
| Display options menu (grouping, collapsing) | `D`, `z`, `Z`, `Shift+Tab` | Linear keeps these behind a menu with no shortcut; the keys are ones Linear leaves free. |
| Double-click to open | click the selected row again | Terminals do not report double-clicks. |
| `Ctrl+d` (set due date) | half page down | The scrolling convention wins in a terminal. |
| — | `o`, `t`, `q`, `Tab`, `Ctrl+b`, `1`-`5` | Open in browser, switch team, quit, and sidebar focus have no web-app equivalent. |
| `Ctrl+Shift+.` (copy branch name) | `Ctrl+Shift+.` only, or the palette | Its plain-key alias was `b`, which is Build in Linear; legacy terminals reach it from `Ctrl+K`. |
| — | `n`, `Shift+N`, `Ctrl+S`, `g` `w` | Notes for a coding agent, and jumping to one; Linear has no agent beside it. |
| Build prompt: environment, **model**, project, description | Build dialog: agent, environment, repository, description | The agents Lineup starts each take a model their own way; the agent's own default is used. |
| Build button (no key) | *Build now* in the palette (no key) | Same: straight away, with the settings. |
