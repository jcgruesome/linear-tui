//! What linear-tui tells the terminal it runs in, beyond drawing: that a
//! hand-off is under way, and how it ended; and what it asks of it: its
//! colours, for an agent's pane.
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

/// The outer terminal's default colours, as it answered OSC 10 and 11;
/// `None` for one it did not give.
#[cfg(all(unix, feature = "agent-terminal"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OuterColours {
    pub fg: Option<(u8, u8, u8)>,
    pub bg: Option<(u8, u8, u8)>,
}

/// Asks for the default foreground (OSC 10) and background (OSC 11), then
/// for the primary device attributes (DA1). Every terminal answers DA1, and
/// answers in order, so once its answer is in, so is any colour.
#[cfg(all(unix, feature = "agent-terminal"))]
const COLOUR_QUERY: &[u8] = b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c";

/// Ask the terminal linear-tui runs in for its default colours, so an
/// agent's pane can answer the agent's colour queries with them. Call with
/// raw mode on and before anything else reads the terminal's input: its
/// answers are read straight from `/dev/tty`. A terminal that has not
/// answered DA1 within `limit` gives no colours; an answer that comes later
/// reaches linear-tui as key presses, as it would for any program.
#[cfg(all(unix, feature = "agent-terminal"))]
pub fn ask_outer_colours(limit: std::time::Duration) -> std::io::Result<OuterColours> {
    use std::io::Write as _;
    use std::time::Instant;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")?;
    tty.write_all(COLOUR_QUERY)?;
    tty.flush()?;
    let deadline = Instant::now() + limit;
    let mut answers = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        if let Some(colours) = read_colour_answers(&answers) {
            return Ok(colours);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            tracing::info!(
                "the terminal did not answer for its colours within {limit:?}, so an agent's pane answers with its own"
            );
            return Ok(OuterColours::default());
        }
        let timeout = Timespec::try_from(left).map_err(std::io::Error::other)?;
        let mut fds = [PollFd::new(&tty, PollFlags::IN)];
        if poll(&mut fds, Some(&timeout))? == 0 {
            continue;
        }
        let read = rustix::io::read(&tty, &mut buf)?;
        if read == 0 {
            return Ok(OuterColours::default());
        }
        answers.extend_from_slice(&buf[..read]);
    }
}

/// The colours in `answers`, once DA1's answer (`ESC [ ?` … `c`) is among
/// them; `None` while it is not, as more may come.
#[cfg(all(unix, feature = "agent-terminal"))]
fn read_colour_answers(answers: &[u8]) -> Option<OuterColours> {
    let da1 = find(answers, b"\x1b[?")?;
    answers[da1..].iter().position(|&b| b == b'c')?;
    let mut colours = OuterColours::default();
    let mut rest = &answers[..da1];
    while let Some(start) = find(rest, b"\x1b]") {
        rest = &rest[start + 2..];
        // The answer ends at BEL or ST (`ESC \`).
        let end = rest
            .iter()
            .position(|&b| b == 0x07 || b == 0x1b)
            .unwrap_or(rest.len());
        let answer = String::from_utf8_lossy(&rest[..end]);
        if let Some((which, spec)) = answer.split_once(';') {
            match which {
                "10" => colours.fg = rgb_spec(spec),
                "11" => colours.bg = rgb_spec(spec),
                _ => {}
            }
        }
        rest = &rest[end..];
    }
    Some(colours)
}

/// An X11 colour of the form `rgb:R/G/B`, each one to four hex digits,
/// scaled to eight bits.
#[cfg(all(unix, feature = "agent-terminal"))]
fn rgb_spec(spec: &str) -> Option<(u8, u8, u8)> {
    let mut parts = spec.strip_prefix("rgb:")?.split('/');
    let mut component = || -> Option<u8> {
        let digits = parts.next()?;
        if digits.is_empty() || digits.len() > 4 {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        let max = (1u32 << (4 * digits.len())) - 1;
        u8::try_from((value * 255 + max / 2) / max).ok()
    };
    let rgb = (component()?, component()?, component()?);
    parts.next().is_none().then_some(rgb)
}

/// Where `needle` first starts in `haystack`.
#[cfg(all(unix, feature = "agent-terminal"))]
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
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

    /// The outer terminal's answers to OSC 10 and 11 give its foreground and
    /// background, read once its answer to DA1 shows every answer is in.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[test]
    fn the_outer_colours_are_read_from_the_terminals_answers() {
        let answers = b"\x1b]10;rgb:dcdc/dcdc/dcdc\x1b\\\x1b]11;rgb:10/20/ff\x07\x1b[?62;22c";
        assert_eq!(
            read_colour_answers(answers),
            Some(OuterColours {
                fg: Some((220, 220, 220)),
                bg: Some((16, 32, 255)),
            })
        );
    }

    /// Until DA1's answer is in, more may come: nothing is read yet.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[test]
    fn the_answers_are_not_read_before_da1s() {
        assert_eq!(read_colour_answers(b"\x1b]10;rgb:ff/ff/ff\x07"), None);
        assert_eq!(
            read_colour_answers(b"\x1b]10;rgb:ff/ff/ff\x07\x1b[?6"),
            None
        );
    }

    /// A terminal that answers only DA1 knows no colours to give.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[test]
    fn a_terminal_that_answers_only_da1_gives_no_colours() {
        assert_eq!(
            read_colour_answers(b"\x1b[?1;2c"),
            Some(OuterColours::default())
        );
    }

    /// One to four hex digits a component scale to eight bits, and an
    /// answer that does not read as `rgb:` gives no colour.
    #[cfg(all(unix, feature = "agent-terminal"))]
    #[test]
    fn components_of_one_to_four_digits_scale_to_eight_bits() {
        assert_eq!(rgb_spec("rgb:f/0/8"), Some((255, 0, 136)));
        assert_eq!(rgb_spec("rgb:fff/000/800"), Some((255, 0, 128)));
        assert_eq!(rgb_spec("rgb:ffff/0000/8080"), Some((255, 0, 128)));
        for bad in [
            "rgb:ff/ff",
            "rgb:/ff/ff",
            "rgb:fffff/0/0",
            "#ffffff",
            "rgb:gg/0/0",
        ] {
            assert_eq!(rgb_spec(bad), None, "{bad}");
        }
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
