//! What linear-tui tells the terminal it runs in, beyond drawing: that a
//! hand-off is under way, and how it ended.
//!
//! These are escape sequences a terminal that does not know them ignores.
//! The progress report is ConEmu's `OSC 9 ; 4`, which some terminals would
//! show as a notification reading "4;3", so it is sent only to terminals
//! known to understand it. The notification is `OSC 777 ; notify`.

/// Something to tell the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// Work of unknown length is under way: the terminal shows it in its tab
    /// or title bar.
    Busy,
    /// The work is over.
    Idle,
    /// A desktop notification. Terminals show it when linear-tui is not the
    /// pane in front.
    Notify { title: String, body: String },
}

/// What to tell the terminal as a hand-off starts or ends. `before` and
/// `after` say whether one was under way before and after this pass, and
/// `status` is the status line, which says how it ended.
pub fn hand_off_signals(before: bool, after: bool, status: Option<&str>) -> Vec<Signal> {
    match (before, after) {
        (false, true) => vec![Signal::Busy],
        (true, false) => vec![
            Signal::Idle,
            Signal::Notify {
                title: "linear-tui".into(),
                body: status.unwrap_or("The hand-off ended").into(),
            },
        ],
        _ => Vec::new(),
    }
}

/// Whether the terminal named by `TERM_PROGRAM` and `TERM` shows `OSC 9 ; 4`
/// as progress rather than as a notification.
pub fn shows_progress(term_program: Option<&str>, term: Option<&str>) -> bool {
    let named = |name: Option<&str>, what: &str| {
        name.is_some_and(|n| n.to_ascii_lowercase().contains(what))
    };
    named(term_program, "ghostty") || named(term, "ghostty") || named(term_program, "wezterm")
}

/// The bytes for `signal`, or nothing when this terminal should not get it.
pub fn encode(signal: &Signal, progress: bool) -> String {
    match signal {
        Signal::Busy if progress => "\x1b]9;4;3\x07".into(),
        Signal::Idle if progress => "\x1b]9;4;0\x07".into(),
        Signal::Busy | Signal::Idle => String::new(),
        Signal::Notify { title, body } => {
            format!("\x1b]777;notify;{};{}\x07", plain(title), plain(body))
        }
    }
}

/// `text` with nothing that could end the sequence early or split its
/// fields: no control characters, and no `;`.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() || c == ';' { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand-off that starts marks the terminal busy.
    #[test]
    fn a_hand_off_starting_marks_the_terminal_busy() {
        assert_eq!(hand_off_signals(false, true, None), [Signal::Busy]);
    }

    /// A hand-off that ends clears the mark and notifies with the status.
    #[test]
    fn a_hand_off_ending_notifies_with_how_it_went() {
        assert_eq!(
            hand_off_signals(true, false, Some("ENG-42: handed off")),
            [
                Signal::Idle,
                Signal::Notify {
                    title: "linear-tui".into(),
                    body: "ENG-42: handed off".into()
                }
            ]
        );
    }

    /// Nothing is said while nothing changes.
    #[test]
    fn nothing_is_said_while_nothing_changes() {
        assert!(hand_off_signals(false, false, Some("x")).is_empty());
        assert!(hand_off_signals(true, true, Some("x")).is_empty());
    }

    /// Progress goes only to terminals known to show it as progress.
    #[test]
    fn progress_goes_only_to_terminals_that_show_it() {
        assert!(shows_progress(Some("ghostty"), None));
        assert!(shows_progress(None, Some("xterm-ghostty")));
        assert!(!shows_progress(Some("iTerm.app"), Some("xterm-256color")));
        assert_eq!(encode(&Signal::Busy, false), "");
        assert_eq!(encode(&Signal::Busy, true), "\x1b]9;4;3\x07");
        assert_eq!(encode(&Signal::Idle, true), "\x1b]9;4;0\x07");
    }

    /// A status cannot end the sequence early or add a field.
    #[test]
    fn a_notification_cannot_break_out_of_its_sequence() {
        let signal = Signal::Notify {
            title: "linear-tui".into(),
            body: "a;b\x07c\x1bd".into(),
        };
        assert_eq!(
            encode(&signal, false),
            "\x1b]777;notify;linear-tui;a b c d\x07"
        );
    }
}
