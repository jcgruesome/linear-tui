# A setting for which coding agent a hand-off starts

Status: approved 2026-12-04, then amended after a review against the code.
The amendments are listed at the end and await confirmation. Issue: UPR-178
(under UPR-169).

## Intent

A hand-off (`g` `h`, or `linear-tui issue handoff`) starts a coding agent on an
issue. Today the recipe scripts decide which agent, from an environment
variable that defaults to `claude`. A person who uses another agent, or
switches between two, exports that variable in their shell or edits a shell
command in `config.toml`.

The agent should be a setting: one a person flips in the Settings screen or
with `linear-tui config set`, with the common terminal coding agents built in.
This is for everyone who installs linear-tui, not for one setup.

## Goals

- One setting names the agent. It can be set for all repositories and for one.
- The built-in agents each start the way their own documentation says, with
  the issue's prompt as the first message, in their normal interactive
  session.
- The three shipped recipes follow the setting with no edit by the person.
- An agent that is not built in can still be used.
- A repository can start its agent under its own profile folder, so a person
  with one account per client gets the right account from the repository they
  are in, with no wrapper script and no shell alias.
- A setup that sets nothing behaves exactly as it does today: Claude Code, or
  whatever `LINEAR_TUI_AGENT` the person already exports.

## Non-goals

- Choosing the agent at each hand-off. (Decided: a setting to flip.)
- linear-tui starting the agent itself, with no recipe. That is the built-in
  hand-off of UPR-169; this design gives it the table it will need.
- Named profiles (a list of accounts to pick from). A profile is a folder,
  chosen per repository.
- Creating a profile folder, or signing in to it.
- Installing an agent, or checking that a person is signed in to it.

## Anti-goals

- **Never add a flag that skips an agent's trust or permission prompts.** Each
  agent's own defaults stand. The docs say which agents stop to ask.
- No guessed command lines. An agent is built in only when its own
  documentation or source shows how to open an interactive session with a
  first message. The others are named in the docs with the reason.

## What the research found (2026-12-03)

From each tool's own docs or source. "One-shot" means the tool answers and
exits, which is the wrong mode for a hand-off.

| Agent | Command | Interactive with a first message | Confidence |
|---|---|---|---|
| Claude Code | `claude` | `claude "prompt"` | high |
| Codex | `codex` | `codex "prompt"` | high on the form, medium that it submits |
| Gemini CLI | `gemini` | `gemini -i "prompt"` | high |
| pi | `pi` | `pi "prompt"` | high |
| OpenCode | `opencode` | `opencode --prompt "prompt"` | medium (source and v1 docs; v2 docs omit it) |
| GitHub Copilot CLI | `copilot` | `copilot -i "prompt"` | high |
| Goose | `goose` | `goose run -s -t "prompt"` | high |
| Qwen Code | `qwen` | `qwen -i "prompt"` (a bare prompt is one-shot) | medium-high |
| Droid | `droid` | `droid "prompt"` | high |
| Amp | `amp` | only by piping the prompt to stdin | high, but see below |
| Aider | `aider` | none: `--message` exits | high |
| Crush | `crush` | none: `crush run` exits | medium |
| Cursor CLI | `agent` | official docs unreachable | low |

Not built in, with the reason given in the docs: Amp (stdin only, and what the
keyboard does after a pipe is not documented), Aider, Crush, Cursor CLI.

By npm downloads and GitHub stars in the week of the research, the most used
are Codex, Claude Code, OpenCode and pi.

## Approaches

1. **The table lives in the recipes.** The setting only passes a name; each
   shell script has a `case` that knows every agent's flags. Smallest change
   to linear-tui. But the knowledge is copied into three scripts, cannot be
   tested by the Rust tests, and is of no use to the built-in hand-off later.
2. **The table lives in linear-tui, and reaches the recipes as environment
   variables.** One table in the core, tested, shown in the Settings screen.
   The recipes get the command to run and append the prompt. Chosen.
3. **linear-tui starts the agent itself.** The right end state, and UPR-169.
   Too large for this change, and approach 2 is its first half.

**Chosen: 2.** The person asked for outcomes and left the how. One table, in
the layer the tests reach, serves the recipes now and the built-in hand-off
later.

## Design

### The setting

`[agent] harness`, a choice. Label in the Settings screen: "Coding agent".

Values: `claude`, `codex`, `gemini`, `pi`, `opencode`, `copilot`, `goose`,
`qwen`, `droid`, `custom`.

**It has no default.** Unset, linear-tui passes nothing new and the recipes do
what they do today. This is deliberate: linear-tui's variables override the
ones a person exports, so a default of `claude` would silently switch a person
who exports `LINEAR_TUI_AGENT=pi` back to Claude Code. The Settings screen
shows the unset state as "not set (the recipe decides, Claude Code unless you
changed it)".

**Once set, the setting wins** over an exported `LINEAR_TUI_AGENT` and over
one written into the `handoff` line. One rule, no mixing. To go back to the
variable, unset the setting.

`[workspaces."<path>"] harness` sets it for one repository and wins there, as
`handoff` does.

`[agent] harness_command`, text, used only when `harness = "custom"`: the
command that starts the agent, such as `mytool --chat`. The prompt is added as
its last argument.

- It is **words separated by spaces, with no quoting.** A value holding a
  quote, a backslash, or any of `` ; & | < > $ ` ( ) * ? [ ] { } ~ # ! `` is
  refused when it is set and when `config.toml` is loaded, with a message
  that says an argument with a space in it needs a wrapper script. So is a
  command whose first word starts with `-`, which a recipe's `command -v`
  would read as an option; both recipes refuse such an agent word as well. Both
  recipes can then run it the same way, and nothing in it is ever read as
  shell.
- With `harness = "custom"` and no `harness_command`, a hand-off is refused
  and says which setting is missing.
- With `harness_command` set and another `harness`, it is ignored. The
  Settings screen's help for the row says so. (The settings machinery has no
  way to hide a row by another row's value.)
- It is set for all repositories only. A repository can choose `custom`, but
  there is one custom command. (My call: one fewer setting until someone
  needs two.)

A value of `harness` that is not on the list fails the load of `config.toml`,
the way every other choice does today.

(The name `harness` is my call: `agent` is already the section, and "agent"
alone could mean the running process. Say if you prefer another.)

### The profile folder

Some people keep one agent account per client, each in its own folder, and
start the agent through an alias such as
`CLAUDE_CONFIG_DIR=~/.claude-acme claude`. An alias cannot be a
`harness_command`: it exists only in an interactive shell. And the agent is
still Claude Code; only the folder differs. So the folder is its own setting.

`harness_profile`, text, a folder. Label: "Profile folder". It may start with
`~/`. It can be set under `[agent]` for all repositories and under
`[workspaces."<path>"]` for one, which wins there. The usual use is one line
per client repository.

linear-tui gives the folder to the chosen agent in that agent's own variable
(the table below). Rules:

- **It needs `harness` to be set.** Unset, the recipe chooses the agent and
  linear-tui cannot know which variable to use. A hand-off is refused and
  names the setting.
- **The folder must be a full path or start with `~/`.** A relative one is
  refused, naming it, because the recipe runs in the checkout and not where
  linear-tui does, so it could name another folder there.
- **The folder must exist.** If it does not, a hand-off is refused, naming
  the path. A misspelt path would otherwise start the agent in a new, empty
  profile, signed in to nothing, which looks like a broken agent.
- **An agent with no profile variable refuses.** Droid has none that the
  research found, and a custom command's is unknown. A hand-off with a
  profile set for one of those is refused and says so. (For a custom command
  the way through is a wrapper script that sets the variable itself.)
- **Once set, it wins** over the same variable exported in the shell. Unset,
  an exported variable reaches the agent as it does today.
- The value is passed as written, after `~/` is expanded. What the agent
  puts in the folder is the agent's business: Gemini CLI, for one, makes a
  `.gemini` folder inside it. The docs say so per agent.

### The table

In the core, one entry per built-in agent: its id, its name as its maker
writes it, the command on PATH, the words that go between the command and the
prompt, and the variable that names its profile folder.

| id | name | command | words before the prompt | profile variable |
|---|---|---|---|---|
| `claude` | Claude Code | `claude` | | `CLAUDE_CONFIG_DIR` |
| `codex` | Codex | `codex` | | `CODEX_HOME` (medium: used in the docs, not defined there) |
| `gemini` | Gemini CLI | `gemini` | `-i` | `GEMINI_CLI_HOME` |
| `pi` | pi | `pi` | | `PI_CODING_AGENT_DIR` |
| `opencode` | OpenCode | `opencode` | `--prompt` | `OPENCODE_CONFIG_DIR` (medium: v1 docs only) |
| `copilot` | GitHub Copilot CLI | `copilot` | `-i` | `COPILOT_HOME` |
| `goose` | Goose | `goose` | `run -s -t` | `GOOSE_PATH_ROOT` |
| `qwen` | Qwen Code | `qwen` | `-i` | `QWEN_HOME` (medium: source only) |
| `droid` | Droid | `droid` | | none found |

### What a recipe is given

When `harness` is set, the hand-off command gains two environment variables.
When it is unset, it gains none.

- `LINEAR_TUI_AGENT_COMMAND`: the command and the words before the prompt,
  such as `gemini -i` or `goose run -s -t`; for `custom`, the
  `harness_command`. A recipe runs it with the prompt as one more argument.
- `LINEAR_TUI_AGENT`: the first word of the above, such as `gemini`. The
  recipes already read this name.

When `harness_profile` applies, two more:

- the agent's own variable, such as `CLAUDE_CONFIG_DIR`, holding the folder's
  full path;
- `LINEAR_TUI_AGENT_PROFILE_VAR`: that variable's name. A recipe that opens a
  new terminal needs it, because a new terminal does not inherit the
  hand-off's environment and the recipe must carry the variable across.

A recipe uses `LINEAR_TUI_AGENT_COMMAND` when it is present and ignores
`LINEAR_TUI_AGENT` then. Without it, the recipe does what it does today.

**An older copy of a recipe** (people copy them; they are not built in) reads
only `LINEAR_TUI_AGENT` and passes the prompt bare. That is right for
`claude`, `codex`, `pi` and `droid`. For `gemini`, `opencode`, `copilot`,
`goose`, `qwen` and most custom commands it starts the agent the wrong way,
and linear-tui cannot detect it. The docs say: take the new recipes before
choosing one of those.

The `agents` command (the one that lists running agents for the row marks)
gains one variable, always, whatever the setting:

- `LINEAR_TUI_AGENT_COMMANDS`: the command of every built-in agent, and the
  first word of `harness_command` when one is set, separated by spaces.

### The recipes

`cmux.sh` and `host.sh` run `LINEAR_TUI_AGENT_COMMAND` followed by the prompt.
Both split it on spaces with filename expansion off; `cmux.sh`, which builds a
line of shell for the new terminal, quotes each word as it quotes the prompt.
Their check that the command is on PATH tests the first word.

`cmux.sh` today carries `CLAUDE_CONFIG_DIR` into the new terminal when it is
set. It now carries the variable named by `LINEAR_TUI_AGENT_PROFILE_VAR`
instead, and still carries `CLAUDE_CONFIG_DIR` when that name is absent.
`host.sh` needs no change for this: the host and the agent inherit the
hand-off's environment. With the
variable absent (the setting unset, or an older linear-tui) they do what they
do today.

`cmux-agents.sh` marks rows by finding an agent's process. It changes in two
ways:

- **It looks for every agent, not one.** It matches any command in
  `LINEAR_TUI_AGENT_COMMANDS`. Otherwise flipping the setting would drop the
  marks of agents already running, and with them the "this issue already has
  an agent" check and the jump to an agent's terminal; and two repositories
  set to different agents could never both be marked. Without the variable
  (an older linear-tui) it looks for `LINEAR_TUI_AGENT` or `claude`, as today.
- **It matches the program, never the arguments at large.** The base name of
  the process's first word must be an agent's command exactly; or, when the
  first word is `node`, `bun` or `deno`, the base name of the second. It
  never searches the whole argument list: the prompt is in it, so an issue
  titled "try codex" would mark a Claude Code row, and `pi` is inside half
  the words in English. A second word under any other program does not
  count, or `vim pi` in an issue's checkout would be marked as an agent.

Agents hosted by linear-tui itself (`host.sh`) need none of that: the host
knows what it started, so rows are marked for every agent.

### Docs

`docs/configuration.md`: the two settings, the two variables, and one table of
the built-in agents with, for each, whether it stops to ask for trust in a new
directory and the variable that points it at another profile. A short list of
the agents that are not built in and why. `examples/handoff/README.md`: how to
use an agent that is not built in.

## Testing

- One test per rule of the changed use case (hand an issue off): unset, set, a
  workspace's own value, `custom` with and without its command.
- The profile folder, one test per rule: the variable and its name are given
  for an agent that has one; a repository's folder wins; refused with no
  `harness`, with a folder that does not exist, with Droid, with `custom`;
  `~/` is expanded.
- `cmux.sh` with a stub agent that records its environment: the named
  variable reaches the agent in the new terminal, for `claude` and `codex`.
- `harness_command`: each refused character is refused, at set and at load.
- The table: every id on the setting's list has an entry and the reverse;
  every entry's words are plain words with no quoting needed.
- The environment a hand-off is given, for an agent with words before the
  prompt and for one without.
- The environment the `agents` command is given, with and without a custom
  command.
- The recipes, with a stub agent that records its arguments: the prompt
  arrives as one argument after the right words, for `claude`, `gemini`,
  `goose` and a custom command; with no variable set and
  `LINEAR_TUI_AGENT=pi` exported, `pi` is run (today's behaviour); with both,
  the setting's command is run. The row script also looks for an exported
  `LINEAR_TUI_AGENT` beside the list, since the list is always set and an
  agent outside the nine would otherwise lose its mark.
- `cmux-agents.sh`'s matching, against recorded process listings: a native
  agent, one under `node`, a prompt that names another agent (no match), and
  two different agents at once.

**Not tested by anything automated: the nine real agents.** The command forms
come from documentation. Before release, each built-in agent should be handed
one issue by a person who has it installed. Codex and OpenCode first: their
rows above are the least certain.

## Risks

- **These tools change their flags.** Three of the thirteen had moved their
  repository or renamed their package within the year. A wrong entry starts
  the agent one-shot, or with an error. The `custom` value is the way out
  until a release fixes the table.
- **An agent that stops to ask for trust** waits unseen when it is hosted with
  no pane open. The pane (UPR-173) is what makes that workable.
- **A wrong profile variable** starts the agent under the person's default
  account, in a client's repository, with nothing on screen to say so. That
  is the costly mistake here. Codex, OpenCode and Qwen Code are the uncertain
  rows; each needs a person to check it before release, and the docs mark
  them until then.
- **An older copy of `cmux.sh`** carries only `CLAUDE_CONFIG_DIR`, so a
  profile for any other agent is dropped silently in a cmux terminal.
- **An older recipe with a newer setting** starts five of the nine agents the
  wrong way, with no warning (see "What a recipe is given").
- **Taking an agent off the list later** fails the load of `config.toml` for
  whoever chose it. An entry, once shipped, is removed only with a release
  note.
- **An agent started through a wrapper** (for example `env claude`), or by an
  interpreter other than `node`, `bun` or `deno`, is not matched by
  `cmux-agents.sh`. Hosted agents are not affected.

## Left to the builder

- Where the table sits among the core's modules, and its type.
- How `cmux-agents.sh` reads a process's arguments on macOS and Linux.
- The wording of the refusal and of the Settings screen's help.

## Amended after review (2026-12-04)

A review against the code found four defects in the approved draft. What
changed:

1. **No default, and the setting wins once set.** The draft defaulted to
   `claude` and said a variable in the `handoff` line "still wins". Both were
   wrong: linear-tui's variables override an exported one, so the default
   would have switched people who export `LINEAR_TUI_AGENT`; and a recipe
   running the new variable would have ignored the old one.
2. **The row script looks for every agent.** The draft passed the setting to
   the hand-off only. The `agents` command never saw it.
3. **Rows match the first or second argument, not the whole list.** The
   prompt is in the argument list.
4. **`harness_command` is plain words.** The two recipes start a command in
   different ways, and a quoted argument would have behaved differently in
   each.

Also stated: older recipe copies, `harness_command` with another `harness`,
one custom command for all repositories.

## Added 2026-12-04: the profile folder

The person keeps one Claude Code folder per client, each started by its own
shell alias, and needs a hand-off to use the right one. Added
`harness_profile`, per repository, mapped to each agent's own variable. The
draft had this as a non-goal.
