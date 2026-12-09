//! The coding agents a hand-off can start.
//!
//! One table, in the order the settings screen offers them. The words are
//! what goes between the command and the prompt. None of them skips a trust
//! or permission prompt, and none may.

/// One coding agent lineup knows how to start.
#[derive(Debug, PartialEq, Eq)]
pub struct Harness {
    /// The value of the `harness` setting, such as `gemini`.
    pub id: &'static str,
    /// The name its makers write, such as `Gemini CLI`.
    pub name: &'static str,
    /// The program to run, such as `gemini`.
    pub command: &'static str,
    /// Words between the command and the prompt, such as `-i`.
    pub words: &'static [&'static str],
    /// The variable that names the agent's profile folder, if it has one.
    pub profile_var: Option<&'static str>,
}

/// The nine agents, in the order the setting lists them.
pub const HARNESSES: &[Harness] = &[
    Harness {
        id: "claude",
        name: "Claude Code",
        command: "claude",
        words: &[],
        profile_var: Some("CLAUDE_CONFIG_DIR"),
    },
    Harness {
        id: "codex",
        name: "Codex",
        command: "codex",
        words: &[],
        profile_var: Some("CODEX_HOME"),
    },
    Harness {
        id: "gemini",
        name: "Gemini CLI",
        command: "gemini",
        words: &["-i"],
        profile_var: Some("GEMINI_CLI_HOME"),
    },
    Harness {
        id: "pi",
        name: "pi",
        command: "pi",
        words: &[],
        profile_var: Some("PI_CODING_AGENT_DIR"),
    },
    Harness {
        id: "opencode",
        name: "OpenCode",
        command: "opencode",
        words: &["--prompt"],
        // OPENCODE_CONFIG_DIR moves its configuration but not its sign-ins:
        // run by hand, an empty one still listed every stored key. No
        // variable separates its accounts, so a profile folder is refused.
        profile_var: None,
    },
    Harness {
        id: "copilot",
        name: "GitHub Copilot CLI",
        command: "copilot",
        words: &["-i"],
        profile_var: Some("COPILOT_HOME"),
    },
    Harness {
        id: "goose",
        name: "Goose",
        command: "goose",
        words: &["run", "-s", "-t"],
        profile_var: Some("GOOSE_PATH_ROOT"),
    },
    Harness {
        id: "qwen",
        name: "Qwen Code",
        command: "qwen",
        words: &["-i"],
        profile_var: Some("QWEN_HOME"),
    },
    Harness {
        id: "droid",
        name: "Droid",
        command: "droid",
        words: &[],
        profile_var: None,
    },
];

/// The `harness` value that means "run the command in `harness_command`".
pub const CUSTOM: &str = "custom";

/// Every value `harness` accepts: the nine ids, then `custom`.
pub const HARNESS_CHOICES: &[&str] = &[
    "claude", "codex", "gemini", "pi", "opencode", "copilot", "goose", "qwen", "droid", CUSTOM,
];

/// The agent with this id. `custom` is not in the table, so it has none.
pub fn harness(id: &str) -> Option<&'static Harness> {
    HARNESSES.iter().find(|h| h.id == id)
}

/// The words of a custom command, or the first character that is not allowed.
///
/// Words are split on spaces. Quotes, escapes, shell operators, expansions,
/// globs, braces, `~`, `#`, `!`, and any whitespace but a space are refused,
/// so the text reaches the shell as exactly the words it shows. The first
/// word, the program, may not start with `-`: a recipe's `command -v` would
/// read it as an option.
pub fn plain_words(text: &str) -> Result<Vec<&str>, char> {
    const REFUSED: &str = "'\"\\;&|<>$`()*?[]{}~#!";
    if let Some(c) = text
        .chars()
        .find(|c| REFUSED.contains(*c) || (c.is_whitespace() && *c != ' '))
    {
        return Err(c);
    }
    let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
    if words.first().is_some_and(|w| w.starts_with('-')) {
        return Err('-');
    }
    Ok(words)
}

/// Every built-in agent's command, then the first word of each `custom`
/// command, by spaces. A first word already in the list is not repeated.
pub fn commands<'a>(custom: impl IntoIterator<Item = &'a str>) -> String {
    let mut words: Vec<&str> = HARNESSES.iter().map(|h| h.command).collect();
    for text in custom {
        if let Some(first) = text.split(' ').find(|w| !w.is_empty())
            && !words.contains(&first)
        {
            words.push(first);
        }
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices_are_the_table_then_custom() {
        let mut want: Vec<&str> = HARNESSES.iter().map(|h| h.id).collect();
        want.push("custom");
        assert_eq!(HARNESS_CHOICES, want.as_slice());
    }

    #[test]
    fn every_entry_is_plain_words() {
        for h in HARNESSES {
            let mut want = vec![h.command];
            want.extend_from_slice(h.words);
            let text = want.join(" ");
            assert_eq!(plain_words(&text), Ok(want), "{}", h.id);
        }
    }

    #[test]
    fn the_table_is_the_specs() {
        let rows: Vec<(&str, &str, &[&str], Option<&str>)> = HARNESSES
            .iter()
            .map(|h| (h.id, h.command, h.words, h.profile_var))
            .collect();
        let want: Vec<(&str, &str, &[&str], Option<&str>)> = vec![
            ("claude", "claude", &[], Some("CLAUDE_CONFIG_DIR")),
            ("codex", "codex", &[], Some("CODEX_HOME")),
            ("gemini", "gemini", &["-i"], Some("GEMINI_CLI_HOME")),
            ("pi", "pi", &[], Some("PI_CODING_AGENT_DIR")),
            ("opencode", "opencode", &["--prompt"], None),
            ("copilot", "copilot", &["-i"], Some("COPILOT_HOME")),
            (
                "goose",
                "goose",
                &["run", "-s", "-t"],
                Some("GOOSE_PATH_ROOT"),
            ),
            ("qwen", "qwen", &["-i"], Some("QWEN_HOME")),
            ("droid", "droid", &[], None),
        ];
        assert_eq!(rows, want);
        let names: Vec<&str> = HARNESSES.iter().map(|h| h.name).collect();
        assert_eq!(
            names,
            [
                "Claude Code",
                "Codex",
                "Gemini CLI",
                "pi",
                "OpenCode",
                "GitHub Copilot CLI",
                "Goose",
                "Qwen Code",
                "Droid"
            ]
        );
    }

    #[test]
    fn harness_finds_an_entry_by_id() {
        assert_eq!(harness("gemini").map(|h| h.name), Some("Gemini CLI"));
        assert!(harness("custom").is_none());
        assert!(harness("nope").is_none());
    }

    #[test]
    fn no_entry_skips_a_prompt() {
        for h in HARNESSES {
            for word in h.words {
                for banned in ["skip", "yolo", "dangerous", "approve", "allow"] {
                    assert!(!word.contains(banned), "{}: {word}", h.id);
                }
            }
        }
    }

    #[test]
    fn plain_words_splits_on_spaces() {
        assert_eq!(plain_words("mytool  --chat"), Ok(vec!["mytool", "--chat"]));
    }

    #[test]
    fn plain_words_refuses_each_character() {
        for c in "'\"\\;&|<>$`()*?[]{}~#!\t\n\r".chars() {
            let text = format!("mytool a{c}b");
            assert_eq!(plain_words(&text), Err(c), "{c:?}");
        }
    }

    #[test]
    fn plain_words_refuses_a_first_word_that_starts_with_a_dash() {
        assert_eq!(plain_words("-v x"), Err('-'));
        assert_eq!(plain_words("  --version"), Err('-'));
        assert_eq!(plain_words("-"), Err('-'));
    }

    #[test]
    fn plain_words_allows_a_dash_after_the_first_word() {
        assert_eq!(plain_words("mytool --chat"), Ok(vec!["mytool", "--chat"]));
        assert_eq!(plain_words("my-tool -x"), Ok(vec!["my-tool", "-x"]));
    }

    #[test]
    fn an_empty_command_has_no_words() {
        assert_eq!(plain_words("  "), Ok(vec![]));
    }

    #[test]
    fn the_commands_are_every_agents_and_the_custom_one() {
        let all = "claude codex gemini pi opencode copilot goose qwen droid";
        assert_eq!(commands(None), all);
        assert_eq!(commands(Some("mytool --chat")), format!("{all} mytool"));
        assert_eq!(commands(Some("goose run")), all);
        assert_eq!(commands(Some("  ")), all);
    }
}
