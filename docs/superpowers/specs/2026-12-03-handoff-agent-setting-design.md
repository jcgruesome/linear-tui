# A setting for which coding agent a hand-off starts

Status: draft, awaiting approval. Issue: UPR-178 (under UPR-169).

## Intent

A hand-off (`g` `h`, or `linear-tui issue handoff`) starts a coding agent on an
issue. Today the recipe scripts decide which agent, from an environment
variable that defaults to `claude`. A person who uses another agent, or
switches between two, edits a shell command in `config.toml`.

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
- A setup that sets nothing behaves exactly as it does today (Claude Code).

## Non-goals

- Choosing the agent at each hand-off. (Decided: a setting to flip.)
- linear-tui starting the agent itself, with no recipe. That is the built-in
  hand-off of UPR-169; this design gives it the table it will need.
- Per-agent profile directories (`CLAUDE_CONFIG_DIR` and its like). The
  variables are listed in the docs; the recipes keep what they do today.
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

Values: `claude` (default), `codex`, `gemini`, `pi`, `opencode`, `copilot`,
`goose`, `qwen`, `droid`, `custom`.

`[workspaces."<path>"] harness` sets it for one repository and wins there, as
`handoff` does.

`[agent] harness_command`, text, used only when `harness = "custom"`: the
command that starts the agent, such as `mytool --chat`. The prompt is added as
its last argument. With `harness = "custom"` and no `harness_command`, a
hand-off is refused and says which setting is missing. A value of `harness`
that is not on the list fails the load of `config.toml`, naming the key, as
every other choice does.

(The name `harness` is my call: `agent` is already the section, and "agent"
alone could mean the running process. Say if you prefer another.)

### The table

In the core, one entry per built-in agent: its id, its name as its maker
writes it, the command on PATH, and the words that go between the command and
the prompt.

| id | name | command | words before the prompt |
|---|---|---|---|
| `claude` | Claude Code | `claude` | |
| `codex` | Codex | `codex` | |
| `gemini` | Gemini CLI | `gemini` | `-i` |
| `pi` | pi | `pi` | |
| `opencode` | OpenCode | `opencode` | `--prompt` |
| `copilot` | GitHub Copilot CLI | `copilot` | `-i` |
| `goose` | Goose | `goose` | `run -s -t` |
| `qwen` | Qwen Code | `qwen` | `-i` |
| `droid` | Droid | `droid` | |

### What a recipe is given

The hand-off command gains two environment variables:

- `LINEAR_TUI_AGENT`: the command on PATH, such as `gemini`. The recipes
  already read this name, so an old recipe keeps working for the agents whose
  prompt is a bare argument.
- `LINEAR_TUI_AGENT_COMMAND`: the command and the words before the prompt,
  such as `gemini -i` or `goose run -s -t`. A recipe runs it with the prompt
  as one more argument.

A `LINEAR_TUI_AGENT=...` written into a person's own `handoff` line still
wins, as a shell assignment does today.

### The recipes

`cmux.sh` and `host.sh` run `LINEAR_TUI_AGENT_COMMAND` followed by the prompt,
and keep their check that the command is on PATH. With neither variable set
(an older linear-tui) they do what they do today.

`cmux-agents.sh` marks rows by finding the agent's process. Several of these
tools run under `node`, so a match on the process name alone misses them. It
matches the agent's command in the process's arguments instead.

Agents hosted by linear-tui itself (`host.sh`) need none of that: the host
knows what it started, so rows are marked for every agent.

### Docs

`docs/configuration.md`: the two settings, the two variables, and one table of
the built-in agents with, for each, whether it stops to ask for trust in a new
directory and the variable that points it at another profile. A short list of
the agents that are not built in and why. `examples/handoff/README.md`: how to
use an agent that is not built in.

## Testing

- One test per rule of the changed use case (hand an issue off): the default,
  a workspace's own value, `custom` with and without its command.
- The table: every id on the setting's list has an entry and the reverse;
  every entry's words are plain words with no quoting needed.
- The environment a hand-off is given, for an agent with words before the
  prompt and for one without.
- The recipes, with a stub agent that records its arguments: the prompt
  arrives as one argument after the right words, for `claude`, `gemini` and
  `goose`.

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

## Left to the builder

- Where the table sits among the core's modules, and its type.
- How `cmux-agents.sh` reads a process's arguments on macOS and Linux.
- The wording of the refusal and of the Settings screen's help.
