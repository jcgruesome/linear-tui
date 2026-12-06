//! A hosted agent's terminal as the rest of linear-tui sees it: a grid of
//! cells to draw, the keys a person presses in it, and what the pane's
//! engine and its owner say to each other. Drawing is `interface`'s job and
//! talking to the host is `infra`'s; these are only the values between them.

use super::AgentStatus;

/// A colour of a cell, as the terminal in the agent set it.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    expect(
        dead_code,
        reason = "only the agent-terminal engine reads colours from a terminal"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaneColor {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// `Wide` holds the text and fills this column and the next. `Spacer` is the
/// column a wide cell fills to its left: it has no text and is never painted.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    expect(
        dead_code,
        reason = "only the agent-terminal engine reads wide cells from a terminal"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaneWide {
    #[default]
    Narrow,
    Wide,
    Spacer,
}

/// One cell of a pane's screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneCell {
    /// Empty for a blank cell.
    pub text: String,
    pub fg: PaneColor,
    pub bg: PaneColor,
    pub wide: PaneWide,
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub inverse: bool,
    /// Text the agent concealed (SGR 8): painted as blank, never shown.
    pub concealed: bool,
}

/// The terminal modes of an agent that decide where a paste or the wheel goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaneModes {
    /// Mode 2004: the agent takes a paste between markers, whole.
    pub bracketed_paste: bool,
    /// Any of modes 9, 1000, 1002, 1003: the agent reads the mouse.
    pub mouse_tracking: bool,
    /// Mode 9 is the only tracking mode on: X10's, which reports presses of
    /// the three buttons and never the wheel.
    pub mouse_x10_only: bool,
    /// Mode 1016: the agent asks for the mouse's place in pixels.
    pub mouse_pixels: bool,
    /// The alternate screen is the active one: it has no scrollback.
    pub alternate_screen: bool,
}

/// What an agent's terminal shows at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneScreen {
    pub cols: u16,
    pub rows: u16,
    /// Row-major, always `cols * rows`.
    pub cells: Vec<PaneCell>,
    /// `(x, y)`; `None` when hidden or out of the viewport.
    pub cursor: Option<(u16, u16)>,
    /// The agent's modes as this screen was read.
    pub modes: PaneModes,
    /// How many rows the view is above the bottom of the scrollback; 0 when live.
    pub scrolled_back: usize,
}

impl PaneScreen {
    /// The cell at column `x` and row `y`, or `None` outside the screen.
    pub fn cell(&self, x: u16, y: u16) -> Option<&PaneCell> {
        if x >= self.cols || y >= self.rows {
            return None;
        }
        self.cells
            .get(usize::from(y) * usize::from(self.cols) + usize::from(x))
    }
}

/// What a key is, apart from the modifiers held with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneKeyCode {
    /// The character as the outer terminal reported it.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    F(u8),
}

/// A key press, or the leave key as config.toml names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneKey {
    pub code: PaneKeyCode,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// What the key typed, before Ctrl or Alt; `None` for a named key.
    pub text: Option<String>,
}

/// The key that gives the keyboard back to linear-tui.
pub const DEFAULT_LEAVE_KEY: &str = "ctrl+\\";

/// The named keys a leave key may be, as config.toml spells them, with how
/// the status bar shows them.
const NAMED: [(&str, &str, PaneKeyCode); 15] = [
    ("esc", "Esc", PaneKeyCode::Escape),
    ("enter", "Enter", PaneKeyCode::Enter),
    ("tab", "Tab", PaneKeyCode::Tab),
    ("space", "Space", PaneKeyCode::Char(' ')),
    ("backspace", "Backspace", PaneKeyCode::Backspace),
    ("delete", "Delete", PaneKeyCode::Delete),
    ("insert", "Insert", PaneKeyCode::Insert),
    ("home", "Home", PaneKeyCode::Home),
    ("end", "End", PaneKeyCode::End),
    ("pageup", "PageUp", PaneKeyCode::PageUp),
    ("pagedown", "PageDown", PaneKeyCode::PageDown),
    ("up", "Up", PaneKeyCode::Up),
    ("down", "Down", PaneKeyCode::Down),
    ("left", "Left", PaneKeyCode::Left),
    ("right", "Right", PaneKeyCode::Right),
];

impl PaneKey {
    /// Read a leave key as config.toml spells it, or say why it is not one.
    pub fn leave_key(text: &str) -> Result<PaneKey, String> {
        let folded = text.trim().to_lowercase();
        let mut parts: Vec<&str> = folded.split('+').collect();
        let name = parts.pop().unwrap_or_default();
        if name.is_empty() {
            return Err(format!("`{text}` names no key"));
        }
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        for modifier in parts {
            match modifier {
                "ctrl" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                other => return Err(format!("`{other}` is not a modifier (ctrl, alt, shift)")),
            }
        }
        let code = Self::named(name)
            .ok_or_else(|| format!("`{name}` is not a key (one character, or esc, enter, tab, space, backspace, delete, insert, home, end, pageup, pagedown, up, down, left, right, f1 to f12), and it must carry Ctrl or Alt unless it is a function key"))?;
        let key = PaneKey {
            code,
            ctrl,
            alt,
            shift,
            text: None,
        };
        if key.scrolls() {
            return Err(format!("`{text}` is kept for scrolling"));
        }
        if ctrl && code == PaneKeyCode::Char('c') {
            return Err(format!(
                "`{text}` quits linear-tui, so it would quit on the press meant to go back to the agent"
            ));
        }
        // Many terminals send Backspace as 0x08, which is `Ctrl+H`: the leave
        // key would take every Backspace (with Alt, every Alt+Backspace) meant
        // for the agent.
        if ctrl && code == PaneKeyCode::Char('h') {
            return Err(format!(
                "`{text}` is Backspace on many terminals, which send Backspace as Ctrl+H, so it would take every Backspace meant for the agent"
            ));
        }
        if key.is_lost_in_a_plain_terminal() {
            return Err(format!(
                "`{text}` cannot leave: a terminal without the Kitty keyboard protocol cannot send this key, so it could never leave the pane"
            ));
        }
        if !ctrl && !alt && !matches!(code, PaneKeyCode::F(_)) {
            return Err(format!(
                "`{text}` must carry Ctrl or Alt, or be a function key, such as ctrl+\\ or f12"
            ));
        }
        Ok(key)
    }

    /// Whether a terminal without the Kitty keyboard protocol cannot send this
    /// key as itself, so a leave key of it would never match.
    ///
    /// crossterm 0.29 reads one byte per key there: 0x00 is `Ctrl+Space`, 0x09
    /// `Tab`, 0x0D `Enter`, 0x1B `Esc`, 0x7F `Backspace`, 0x1C to 0x1F
    /// `Ctrl+4` to `Ctrl+7`, and the rest of 0x01 to 0x1A `Ctrl+A` to `Ctrl+Z`.
    /// So the keys that share a byte with another are the other key. With Alt
    /// the terminal sends ESC and then the byte, which crossterm reads as that
    /// key with Alt, except that ESC ESC is `Esc` without Alt and ESC `[`
    /// opens an escape sequence. Shift is not seen on these.
    fn is_lost_in_a_plain_terminal(&self) -> bool {
        let shares_a_byte = match self.code {
            PaneKeyCode::Enter
            | PaneKeyCode::Tab
            | PaneKeyCode::Escape
            | PaneKeyCode::Backspace => true,
            // m, i, [ are 0x0D, 0x09, 0x1B; 2 and @ are 0x00; 3 is 0x1B; 8
            // and ? are 0x7F; / is 0x1F, read as Ctrl+7, which only `ctrl+_`
            // is aliased to.
            PaneKeyCode::Char(c) => {
                matches!(c, 'm' | 'i' | '[' | '2' | '@' | '3' | '8' | '?' | '/')
            }
            _ => false,
        };
        (self.ctrl && shares_a_byte)
            || (self.alt && matches!(self.code, PaneKeyCode::Escape | PaneKeyCode::Char('[')))
    }

    /// The key a name stands for: a listed name, `f1` to `f12`, or one
    /// character.
    fn named(name: &str) -> Option<PaneKeyCode> {
        if let Some((_, _, code)) = NAMED.iter().find(|(spelled, _, _)| *spelled == name) {
            return Some(*code);
        }
        if let Some(digits) = name.strip_prefix('f')
            && digits.chars().all(|c| c.is_ascii_digit())
            && !digits.starts_with('0')
            && let Ok(number) = digits.parse::<u8>()
            && number <= 12
        {
            return Some(PaneKeyCode::F(number));
        }
        let mut chars = name.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(PaneKeyCode::Char(c)),
            _ => None,
        }
    }

    /// The modifiers held, in the order ctrl, alt, shift.
    fn modifiers(&self) -> Vec<&'static str> {
        let mut held = Vec::new();
        if self.ctrl {
            held.push("ctrl");
        }
        if self.alt {
            held.push("alt");
        }
        if self.shift {
            held.push("shift");
        }
        held
    }

    /// `ctrl+\`, as config.toml holds it.
    pub fn spelling(&self) -> String {
        let key = match self.code {
            PaneKeyCode::Char(' ') => "space".to_string(),
            PaneKeyCode::Char(c) => c.to_lowercase().collect(),
            PaneKeyCode::F(n) => format!("f{n}"),
            code => self.named_label(code).to_lowercase(),
        };
        let mut parts: Vec<String> = self.modifiers().iter().map(|m| m.to_string()).collect();
        parts.push(key);
        parts.join("+")
    }

    /// `Ctrl+\`, as the status bar shows it.
    pub fn label(&self) -> String {
        let key = match self.code {
            PaneKeyCode::Char(' ') => "Space".to_string(),
            PaneKeyCode::Char(c) => c.to_string(),
            PaneKeyCode::F(n) => format!("F{n}"),
            code => self.named_label(code).to_string(),
        };
        let mut parts: Vec<String> = self
            .modifiers()
            .iter()
            .map(|m| {
                let mut chars = m.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            })
            .collect();
        parts.push(key);
        parts.join("+")
    }

    /// How the status bar names a key that is not a character or a function
    /// key.
    fn named_label(&self, code: PaneKeyCode) -> &'static str {
        NAMED
            .iter()
            .find(|(_, _, named)| *named == code)
            .map(|(_, label, _)| *label)
            .expect("every named key is in NAMED")
    }

    /// Whether `pressed` is this leave key.
    ///
    /// A terminal without the Kitty keyboard protocol reports `Ctrl+\`,
    /// `Ctrl+]`, `Ctrl+^` and `Ctrl+_` as `Ctrl+4`, `Ctrl+5`, `Ctrl+6` and
    /// `Ctrl+7`: they are the same bytes. So a leave key of one of the four
    /// punctuation keys is also pressed as its digit. The other way round
    /// does not hold: a leave key of `ctrl+4` is not pressed as `Ctrl+\`.
    pub fn is_pressed_as(&self, pressed: &PaneKey) -> bool {
        if self.ctrl != pressed.ctrl || self.alt != pressed.alt {
            return false;
        }
        match (self.code, pressed.code) {
            (PaneKeyCode::Char(own), PaneKeyCode::Char(other)) => {
                let own = own.to_lowercase().collect::<String>();
                let other = other.to_lowercase().collect::<String>();
                own == other || (self.ctrl && ctrl_alias(&own) == Some(other.as_str()))
            }
            (own, other) => own == other && self.shift == pressed.shift,
        }
    }

    /// `Shift+PageUp` or `Shift+PageDown`: kept by linear-tui for scrollback.
    pub fn scrolls(&self) -> bool {
        self.shift
            && !self.ctrl
            && !self.alt
            && matches!(self.code, PaneKeyCode::PageUp | PaneKeyCode::PageDown)
    }
}

/// The digit a terminal without the Kitty keyboard protocol reports in place
/// of a Ctrl and punctuation key.
fn ctrl_alias(key: &str) -> Option<&'static str> {
    match key {
        "\\" => Some("4"),
        "]" => Some("5"),
        "^" => Some("6"),
        "_" => Some("7"),
        _ => None,
    }
}

/// What the pane's owner says to its engine.
#[cfg_attr(
    not(all(unix, feature = "agent-terminal")),
    expect(dead_code, reason = "only the agent-terminal engine closes a pane")
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneCommand {
    Key(PaneKey),
    /// Text the person pasted, whole: the engine sends it as one paste.
    Paste(String),
    Resize {
        cols: u16,
        rows: u16,
    },
    /// `Shift+PageUp` (`up`) or `Shift+PageDown`.
    Page {
        up: bool,
    },
    /// A turn of the wheel over the agent's cell at `col`, `row` (of the
    /// screen, not the frame).
    Wheel {
        up: bool,
        col: u16,
        row: u16,
    },
    /// The notes' prompt, pasted only as one bracketed paste.
    Prompt(String),
    Close,
}

/// What the pane's engine says to its owner.
#[cfg_attr(
    all(not(test), not(all(unix, feature = "agent-terminal"))),
    expect(
        dead_code,
        reason = "only the agent-terminal engine says what a pane did"
    )
)]
#[derive(Debug, Clone, PartialEq)]
pub enum PaneEvent {
    /// The attach succeeded, at this size.
    Opened {
        cols: u16,
        rows: u16,
    },
    /// The agent's terminal took this size: the one this pane asked for, or
    /// another attacher's (a second linear-tui on the same agent).
    Resized {
        cols: u16,
        rows: u16,
    },
    Screen(PaneScreen),
    Title(String),
    Status(AgentStatus),
    Exited,
    /// An attach refused or failed, or a connection dropped: the reason.
    Lost(String),
    /// The engine pasted the oldest `Prompt` not yet answered, whole.
    PromptPasted,
    /// The oldest `Prompt` not yet answered was not pasted whole: its text,
    /// given back. Told by the engine, or by the pane itself when the engine
    /// ended, or the pane closed, before it answered.
    PromptNotPasted(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctrl(c: char) -> PaneKey {
        PaneKey {
            code: PaneKeyCode::Char(c),
            ctrl: true,
            alt: false,
            shift: false,
            text: None,
        }
    }

    /// The default leave key is Ctrl+\, spelled and labelled as such.
    #[test]
    fn the_default_leave_key_reads() {
        let key = PaneKey::leave_key(DEFAULT_LEAVE_KEY).unwrap();
        assert_eq!(
            (key.code, key.ctrl, key.alt, key.shift),
            (PaneKeyCode::Char('\\'), true, false, false)
        );
        assert_eq!(key.spelling(), "ctrl+\\");
        assert_eq!(key.label(), "Ctrl+\\");
    }

    /// A terminal without the Kitty protocol reports Ctrl+\ as Ctrl+4.
    #[test]
    fn ctrl_4_is_read_as_ctrl_backslash() {
        let leave = PaneKey::leave_key(DEFAULT_LEAVE_KEY).unwrap();
        assert!(leave.is_pressed_as(&ctrl('4')));
        assert!(leave.is_pressed_as(&ctrl('\\')));
        assert!(!leave.is_pressed_as(&ctrl('5')));
    }

    /// The `]`, `^` and `_` leave keys are pressed as Ctrl+5, Ctrl+6 and Ctrl+7.
    #[test]
    fn the_other_punctuation_leave_keys_are_pressed_as_their_digits() {
        for (leave, digit) in [("ctrl+]", '5'), ("ctrl+^", '6'), ("ctrl+_", '7')] {
            let leave = PaneKey::leave_key(leave).unwrap();
            assert!(leave.is_pressed_as(&ctrl(digit)), "{}", leave.label());
        }
    }

    /// A key with neither Ctrl nor Alt would be typed into the agent.
    #[test]
    fn a_plain_letter_is_no_leave_key() {
        let refusal = PaneKey::leave_key("x").unwrap_err();
        assert!(refusal.contains("Ctrl or Alt"), "{refusal}");
    }

    /// A function key needs no modifier.
    #[test]
    fn a_function_key_needs_no_modifier() {
        let key = PaneKey::leave_key("F12").unwrap();
        assert_eq!(key.code, PaneKeyCode::F(12));
        assert_eq!(key.label(), "F12");
    }

    /// Shift+PageUp and Shift+PageDown scroll, so they cannot leave.
    #[test]
    fn the_scroll_keys_cannot_leave() {
        for text in ["shift+pageup", "shift+pagedown"] {
            let refusal = PaneKey::leave_key(text).unwrap_err();
            assert!(refusal.contains("scrolling"), "{refusal}");
        }
    }

    /// Ctrl+C quits linear-tui from the board, so as a leave key it would
    /// quit on the press meant to go back to the agent.
    #[test]
    fn ctrl_c_cannot_leave_because_it_quits() {
        for text in ["ctrl+c", "Ctrl+C", "ctrl+alt+c", "ctrl+shift+c"] {
            let refusal = PaneKey::leave_key(text).unwrap_err();
            assert!(refusal.contains("quits linear-tui"), "{text}: {refusal}");
        }
        assert!(PaneKey::leave_key("alt+c").is_ok());
    }

    /// A terminal without the Kitty keyboard protocol sends one byte for these
    /// keys, and crossterm reports it as another key (`Ctrl+M` is 0x0D, which is
    /// `Enter`), so the leave key would never match. Alt adds an ESC before the
    /// byte, which crossterm folds into the same other key with Alt.
    #[test]
    fn a_key_a_plain_terminal_cannot_send_cannot_leave() {
        for text in [
            "ctrl+m",
            "ctrl+i",
            "ctrl+[",
            "ctrl+enter",
            "ctrl+tab",
            "ctrl+esc",
            "ctrl+backspace",
            "ctrl+2",
            "ctrl+@",
            "ctrl+3",
            "ctrl+8",
            "ctrl+?",
            "ctrl+/",
            "Ctrl+M",
            "ctrl+alt+m",
            "ctrl+shift+i",
            "ctrl+alt+[",
            "ctrl+alt+enter",
            "ctrl+alt+2",
            "alt+esc",
            "alt+[",
        ] {
            let refusal = PaneKey::leave_key(text).unwrap_err();
            assert!(
                refusal.contains("Kitty keyboard protocol"),
                "{text}: {refusal}"
            );
        }
    }

    /// These reach linear-tui as themselves from a terminal without the Kitty
    /// protocol: 0x1C to 0x1F as Ctrl+4 to Ctrl+7 (and Ctrl+\, Ctrl+], read as
    /// them), 0x00 as Ctrl+Space, 0x0A as Ctrl+J, and ESC with a byte as Alt.
    #[test]
    fn a_key_a_plain_terminal_can_send_still_leaves() {
        for text in [
            "ctrl+\\",
            "ctrl+]",
            "ctrl+^",
            "ctrl+_",
            "ctrl+4",
            "ctrl+7",
            "alt+x",
            "f12",
            "ctrl+space",
            "ctrl+j",
            "alt+m",
            "alt+i",
            "alt+enter",
            "alt+tab",
            "alt+backspace",
            "alt+h",
        ] {
            assert!(PaneKey::leave_key(text).is_ok(), "{text}");
        }
    }

    /// Many terminals send Backspace as 0x08, which is `Ctrl+H`, so a leave
    /// key of `ctrl+h` would take every Backspace meant for the agent; with
    /// Alt, every Alt+Backspace.
    #[test]
    fn ctrl_h_cannot_leave_because_it_is_backspace() {
        for text in ["ctrl+h", "Ctrl+H", "ctrl+alt+h", "ctrl+shift+h"] {
            let refusal = PaneKey::leave_key(text).unwrap_err();
            assert!(refusal.contains("Backspace"), "{text}: {refusal}");
        }
    }

    /// A name that is no key, or no name at all, is refused.
    #[test]
    fn an_unknown_name_is_refused() {
        for text in ["ctrl+banana", "", "ctrl+", "ctrl+f13", "ctrl+f0", "hyper+x"] {
            assert!(PaneKey::leave_key(text).is_err(), "{text:?}");
        }
    }

    /// What `spelling` gives, `leave_key` reads back.
    #[test]
    fn a_spelling_reads_back() {
        for text in ["alt+x", "ctrl+shift+up", "f5", "ctrl+space", "alt+pagedown"] {
            let key = PaneKey::leave_key(text).unwrap();
            assert_eq!(PaneKey::leave_key(&key.spelling()), Ok(key), "{text}");
        }
    }

    /// A cell is found by column and row, and none lies outside the screen.
    #[test]
    fn a_screen_finds_a_cell_by_column_and_row() {
        let screen = PaneScreen {
            cols: 2,
            rows: 2,
            cells: (0..4)
                .map(|n| PaneCell {
                    text: n.to_string(),
                    ..PaneCell::default()
                })
                .collect(),
            cursor: None,
            ..PaneScreen::default()
        };
        assert_eq!(screen.cell(1, 1), Some(&screen.cells[3]));
        assert_eq!(screen.cell(2, 0), None);
        assert_eq!(screen.cell(0, 2), None);
    }

    /// A screen is live, at the bottom of its scrollback, and in no mode
    /// unless the engine says otherwise.
    #[test]
    fn a_screen_is_live_by_default() {
        let screen = PaneScreen::default();
        assert_eq!(screen.scrolled_back, 0);
        assert_eq!(screen.modes, PaneModes::default());
    }
}
