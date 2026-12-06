//! A key press as the bytes an agent's terminal expects, from the key
//! encoder of the emulator, which follows the modes the program has set.

use anyhow::{Context, Result, anyhow};
use ghostty_vt::Terminal;
use ghostty_vt::key::{Action, Encoder, Event, Key, Mods, OptionAsAlt};

use crate::core::entity::{PaneKey, PaneKeyCode};

/// Turns a [`PaneKey`] into bytes. Lives on the engine's thread: the
/// emulator's handles are `!Send`.
pub struct KeyEncoder {
    encoder: Encoder,
}

impl KeyEncoder {
    pub fn new() -> Result<Self> {
        Ok(Self {
            encoder: Encoder::new().context("creating the key encoder")?,
        })
    }

    /// The bytes `key` sends to a program in `term`'s modes. Empty when it sends none.
    pub fn encode(&mut self, term: &Terminal, key: &PaneKey) -> Result<Vec<u8>> {
        self.encoder.set_options_from_terminal(term);
        // The call above resets this, and an Alt that reached crossterm is a real Alt.
        self.encoder.set_macos_option_as_alt(OptionAsAlt::True);

        let (physical_key, unshifted) = physical(key.code)?;
        let shifted_character = match (&key.text, unshifted) {
            (Some(text), Some(unshifted)) => *text != unshifted.to_string(),
            _ => false,
        };
        let mut mods = Mods::empty();
        mods.set(Mods::CTRL, key.ctrl);
        mods.set(Mods::ALT, key.alt);
        mods.set(Mods::SHIFT, key.shift || shifted_character);

        // A fresh event for every key: the binding cannot clear a field, so
        // a reused one would carry the last key's unshifted codepoint over.
        let mut event = Event::new().context("creating a key event")?;
        event
            .set_action(Action::Press)
            .set_key(physical_key)
            .set_mods(mods)
            .set_consumed_mods(if shifted_character {
                Mods::SHIFT
            } else {
                Mods::empty()
            })
            .set_composing(false)
            .set_utf8(key.text.clone());
        if let Some(unshifted) = unshifted {
            event.set_unshifted_codepoint(unshifted);
        }

        let mut bytes = Vec::new();
        self.encoder
            .encode_to_vec(&event, &mut bytes)
            .context("encoding a key press")?;
        Ok(bytes)
    }
}

/// The key a code is on a US layout, and the character it types unshifted.
fn physical(code: PaneKeyCode) -> Result<(Key, Option<char>)> {
    Ok(match code {
        PaneKeyCode::Char(c) => character(c),
        PaneKeyCode::Enter => (Key::Enter, None),
        PaneKeyCode::Tab => (Key::Tab, None),
        PaneKeyCode::Backspace => (Key::Backspace, None),
        PaneKeyCode::Escape => (Key::Escape, None),
        PaneKeyCode::Delete => (Key::Delete, None),
        PaneKeyCode::Insert => (Key::Insert, None),
        PaneKeyCode::Home => (Key::Home, None),
        PaneKeyCode::End => (Key::End, None),
        PaneKeyCode::PageUp => (Key::PageUp, None),
        PaneKeyCode::PageDown => (Key::PageDown, None),
        PaneKeyCode::Up => (Key::ArrowUp, None),
        PaneKeyCode::Down => (Key::ArrowDown, None),
        PaneKeyCode::Left => (Key::ArrowLeft, None),
        PaneKeyCode::Right => (Key::ArrowRight, None),
        PaneKeyCode::F(n) => (function(n)?, None),
    })
}

const FUNCTION: [Key; 25] = [
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
    Key::F10,
    Key::F11,
    Key::F12,
    Key::F13,
    Key::F14,
    Key::F15,
    Key::F16,
    Key::F17,
    Key::F18,
    Key::F19,
    Key::F20,
    Key::F21,
    Key::F22,
    Key::F23,
    Key::F24,
    Key::F25,
];

/// `F1..=F25`; any other number is an error.
fn function(n: u8) -> Result<Key> {
    usize::from(n)
        .checked_sub(1)
        .and_then(|index| FUNCTION.get(index))
        .copied()
        .ok_or_else(|| anyhow!("no terminal has a key F{n}"))
}

const LETTERS: [Key; 26] = [
    Key::A,
    Key::B,
    Key::C,
    Key::D,
    Key::E,
    Key::F,
    Key::G,
    Key::H,
    Key::I,
    Key::J,
    Key::K,
    Key::L,
    Key::M,
    Key::N,
    Key::O,
    Key::P,
    Key::Q,
    Key::R,
    Key::S,
    Key::T,
    Key::U,
    Key::V,
    Key::W,
    Key::X,
    Key::Y,
    Key::Z,
];

/// Index 0 is `0`, then `1..=9`.
const DIGITS: [Key; 10] = [
    Key::Digit0,
    Key::Digit1,
    Key::Digit2,
    Key::Digit3,
    Key::Digit4,
    Key::Digit5,
    Key::Digit6,
    Key::Digit7,
    Key::Digit8,
    Key::Digit9,
];

/// The key and unshifted character of one printable character, on a US
/// layout. A character with no key there is its own unshifted character
/// (its lowercase, for a capital), as the Kitty keyboard protocol has it, so
/// the key code a program is sent with a modifier is the character's.
fn character(c: char) -> (Key, Option<char>) {
    match c {
        'a'..='z' => (LETTERS[usize::from(c as u8 - b'a')], Some(c)),
        'A'..='Z' => (
            LETTERS[usize::from(c as u8 - b'A')],
            Some(c.to_ascii_lowercase()),
        ),
        '0'..='9' => (DIGITS[usize::from(c as u8 - b'0')], Some(c)),
        '!' => (Key::Digit1, Some('1')),
        '@' => (Key::Digit2, Some('2')),
        '#' => (Key::Digit3, Some('3')),
        '$' => (Key::Digit4, Some('4')),
        '%' => (Key::Digit5, Some('5')),
        '^' => (Key::Digit6, Some('6')),
        '&' => (Key::Digit7, Some('7')),
        '*' => (Key::Digit8, Some('8')),
        '(' => (Key::Digit9, Some('9')),
        ')' => (Key::Digit0, Some('0')),
        '`' | '~' => (Key::Backquote, Some('`')),
        '-' | '_' => (Key::Minus, Some('-')),
        '=' | '+' => (Key::Equal, Some('=')),
        '[' | '{' => (Key::BracketLeft, Some('[')),
        ']' | '}' => (Key::BracketRight, Some(']')),
        '\\' | '|' => (Key::Backslash, Some('\\')),
        ';' | ':' => (Key::Semicolon, Some(';')),
        '\'' | '"' => (Key::Quote, Some('\'')),
        ',' | '<' => (Key::Comma, Some(',')),
        '.' | '>' => (Key::Period, Some('.')),
        '/' | '?' => (Key::Slash, Some('/')),
        ' ' => (Key::Space, Some(' ')),
        _ => (Key::Unidentified, Some(lowercase(c))),
    }
}

/// `c`'s lowercase, when that is one character; else `c`.
fn lowercase(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(lower), None) => lower,
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use ghostty_vt::terminal::Options;

    use super::*;
    use crate::infra::agent_host::SCROLLBACK;

    fn terminal() -> Terminal {
        Terminal::new(Options {
            cols: 80,
            rows: 24,
            max_scrollback: SCROLLBACK,
        })
        .unwrap()
    }

    fn named(code: PaneKeyCode) -> PaneKey {
        PaneKey {
            code,
            ctrl: false,
            alt: false,
            shift: false,
            text: None,
        }
    }

    fn with(mut key: PaneKey, ctrl: bool, alt: bool, shift: bool) -> PaneKey {
        key.ctrl = ctrl;
        key.alt = alt;
        key.shift = shift;
        key
    }

    /// A terminal that has read `bytes`, as if a program had written them.
    fn fed(bytes: &[u8]) -> Terminal {
        let mut term = terminal();
        term.vt_write(bytes);
        term
    }

    fn encode(term: &Terminal, key: &PaneKey) -> Vec<u8> {
        KeyEncoder::new().unwrap().encode(term, key).unwrap()
    }

    fn typed(c: char) -> PaneKey {
        PaneKey {
            code: PaneKeyCode::Char(c),
            ctrl: false,
            alt: false,
            shift: false,
            text: Some(c.to_string()),
        }
    }

    #[test]
    fn a_character_with_no_key_of_its_own_is_sent_as_its_text() {
        let term = terminal();
        let mut keys = KeyEncoder::new().unwrap();
        assert_eq!(keys.encode(&term, &typed('é')).unwrap(), "é".as_bytes());
        assert_eq!(keys.encode(&term, &typed('中')).unwrap(), "中".as_bytes());
    }

    /// A terminal whose program has asked for nothing gets the legacy forms.
    #[test]
    fn a_plain_terminal_gets_the_legacy_bytes() {
        let term = terminal();
        let cases: Vec<(PaneKey, &[u8])> = vec![
            (typed('a'), b"a"),
            (with(typed('A'), false, false, true), b"A"),
            (typed('?'), b"?"),
            (named(PaneKeyCode::Enter), b"\r"),
            (named(PaneKeyCode::Tab), b"\t"),
            (with(named(PaneKeyCode::Tab), false, false, true), b"\x1b[Z"),
            (named(PaneKeyCode::Backspace), b"\x7f"),
            (named(PaneKeyCode::Escape), b"\x1b"),
            (named(PaneKeyCode::Delete), b"\x1b[3~"),
            (named(PaneKeyCode::Up), b"\x1b[A"),
            (named(PaneKeyCode::Home), b"\x1b[H"),
            (named(PaneKeyCode::PageUp), b"\x1b[5~"),
            (named(PaneKeyCode::F(1)), b"\x1bOP"),
            (named(PaneKeyCode::F(5)), b"\x1b[15~"),
            (with(typed('c'), true, false, false), b"\x03"),
            (with(typed('\\'), true, false, false), b"\x1c"),
            (with(typed('b'), false, true, false), b"\x1bb"),
        ];
        for (key, bytes) in cases {
            assert_eq!(encode(&term, &key), bytes, "{key:?}");
        }
    }

    /// A program that asked for application cursor keys gets `ESC O` arrows.
    #[test]
    fn application_cursor_keys_change_the_arrows() {
        let term = fed(b"\x1b[?1h");
        assert_eq!(encode(&term, &named(PaneKeyCode::Up)), b"\x1bOA");
    }

    /// A program that turned the Kitty keyboard protocol on gets its forms.
    #[test]
    fn the_kitty_protocol_is_used_once_the_program_asks_for_it() {
        let term = fed(b"\x1b[>1u");
        let cases: Vec<(PaneKey, &[u8])> = vec![
            (named(PaneKeyCode::Escape), b"\x1b[27u"),
            (with(typed('c'), true, false, false), b"\x1b[99;5u"),
            (
                with(named(PaneKeyCode::Enter), false, false, true),
                b"\x1b[13;2u",
            ),
            (typed('a'), b"a"),
        ];
        for (key, bytes) in cases {
            assert_eq!(encode(&term, &key), bytes, "{key:?}");
        }
    }

    /// One encoder, one terminal: a mode set between two keys shows in the second.
    #[test]
    fn the_modes_are_read_again_for_every_key() {
        let mut term = terminal();
        let mut keys = KeyEncoder::new().unwrap();
        let up = named(PaneKeyCode::Up);
        assert_eq!(keys.encode(&term, &up).unwrap(), b"\x1b[A");
        term.vt_write(b"\x1b[?1h");
        assert_eq!(keys.encode(&term, &up).unwrap(), b"\x1bOA");
    }

    /// A key no terminal has is refused, not sent as some other key.
    #[test]
    fn a_function_key_no_terminal_has_is_an_error() {
        let term = terminal();
        let mut keys = KeyEncoder::new().unwrap();
        for n in [0, 26] {
            let error = keys.encode(&term, &named(PaneKeyCode::F(n))).unwrap_err();
            assert_eq!(error.to_string(), format!("no terminal has a key F{n}"));
        }
    }

    /// Nothing of one key press, such as its unshifted character, reaches the next.
    #[test]
    fn one_key_leaves_nothing_behind_for_the_next() {
        // Kitty flags 1, 4 and 8: disambiguate, report alternate keys, and
        // report every key as an escape code.
        let term = fed(b"\x1b[>13u");
        let mut keys = KeyEncoder::new().unwrap();
        for key in [
            typed('a'),
            named(PaneKeyCode::Enter),
            typed('\u{e9}'),
            named(PaneKeyCode::F(1)),
            with(typed('A'), false, false, true),
            typed('\u{4e2d}'),
        ] {
            assert_eq!(
                keys.encode(&term, &key).unwrap(),
                encode(&term, &key),
                "{key:?}"
            );
        }
    }

    /// Alt with a character that has no key of its own on a US layout keeps
    /// the Alt: an ESC before the text in the legacy forms, and the
    /// character's own codepoint as the key under the Kitty protocol, as
    /// Alt with a letter is sent.
    #[test]
    fn alt_with_a_character_that_has_no_key_of_its_own_keeps_the_alt() {
        let legacy = terminal();
        let kitty = fed(b"\x1b[>1u");
        let cases: Vec<(&Terminal, PaneKey, &[u8])> = vec![
            (
                &legacy,
                with(typed('\u{e9}'), false, true, false),
                b"\x1b\xc3\xa9",
            ),
            (
                &legacy,
                with(typed('\u{4e2d}'), false, true, false),
                "\x1b\u{4e2d}".as_bytes(),
            ),
            (&kitty, with(typed('a'), false, true, false), b"\x1b[97;3u"),
            (
                &kitty,
                with(typed('\u{e9}'), false, true, false),
                b"\x1b[233;3u",
            ),
            (
                &kitty,
                with(typed('\u{4e2d}'), false, true, false),
                b"\x1b[20013;3u",
            ),
            // A capital is its lowercase's key, with Shift.
            (
                &kitty,
                with(typed('\u{c9}'), false, true, false),
                b"\x1b[233;4u",
            ),
            // Unmodified, it is still its text.
            (&kitty, typed('\u{e9}'), "\u{e9}".as_bytes()),
            (&kitty, typed('\u{c9}'), "\u{c9}".as_bytes()),
        ];
        for (term, key, bytes) in cases {
            assert_eq!(encode(term, &key), bytes, "{key:?}");
        }
    }

    /// Ctrl with a symbol typed with Shift sends that symbol's control byte,
    /// whether or not the outer terminal reported the Shift; under the Kitty
    /// protocol, the unshifted key with Ctrl and Shift.
    #[test]
    fn ctrl_with_a_shifted_symbol_sends_its_control_byte() {
        let legacy = terminal();
        let kitty = fed(b"\x1b[>1u");
        let cases: Vec<(&Terminal, char, &[u8], &[u8])> = vec![
            (&legacy, '_', b"\x1f", b"\x1f"),
            (&legacy, '^', b"\x1e", b"\x1e"),
            (&legacy, '?', b"\x7f", b"\x7f"),
            (&kitty, '_', b"\x1b[45;6u", b"\x1b[45;6u"),
            (&kitty, '^', b"\x1b[54;6u", b"\x1b[54;6u"),
            (&kitty, '?', b"\x1b[47;6u", b"\x1b[47;6u"),
        ];
        for (term, c, without_shift, with_shift) in cases {
            let key = with(typed(c), true, false, false);
            assert_eq!(encode(term, &key), without_shift, "{key:?}");
            let key = with(typed(c), true, false, true);
            assert_eq!(encode(term, &key), with_shift, "{key:?}");
        }
    }

    /// Ctrl+@ is NUL in the legacy forms, as Ctrl+Space and Ctrl+2 are.
    #[test]
    #[ignore = "upstream by design: libghostty-vt 1.0.1 (ghostty-vt 0.9.0) keeps Shift on @ \
                in ctrlSeq for the fixterms awkward case (src/input/key_encode.zig:760-763), \
                so Ctrl+Shift+2 falls through to CSI u and goes out as ESC [64;5u even in the \
                legacy forms, as its own test asserts (key_encode.zig:2440-2449); no safe \
                rewrite here, as the terminal does not expose modifyOtherKeys state 2, under \
                which Ctrl+@ is ESC [27;6;64~"]
    fn ctrl_at_is_nul() {
        let term = terminal();
        assert_eq!(encode(&term, &with(typed(' '), true, false, false)), b"\0");
        assert_eq!(encode(&term, &with(typed('2'), true, false, false)), b"\0");
        assert_eq!(encode(&term, &with(typed('@'), true, false, true)), b"\0");
    }

    /// F13 to F25 are keys of their own: in the legacy forms each its own
    /// sequence, none another F key's; under the Kitty protocol, its code
    /// from 57376 (F13) up.
    #[test]
    fn f13_to_f25_are_keys_of_their_own() {
        let legacy = terminal();
        let kitty = fed(b"\x1b[>1u");
        let sent: Vec<Vec<u8>> = (1..=25)
            .map(|n| encode(&legacy, &named(PaneKeyCode::F(n))))
            .collect();
        for (index, bytes) in sent.iter().enumerate() {
            assert!(!bytes.is_empty(), "F{}", index + 1);
            assert_eq!(
                sent.iter().filter(|other| *other == bytes).count(),
                1,
                "F{} is sent as another F key: {}",
                index + 1,
                bytes.escape_ascii()
            );
        }
        assert_eq!(sent[12], b"\x1b[25~");
        assert_eq!(sent[24], b"\x1b[46~");
        for n in 13..=25u8 {
            let expected = format!("\x1b[{}u", 57376 + u32::from(n) - 13);
            assert_eq!(
                encode(&kitty, &named(PaneKeyCode::F(n))),
                expected.as_bytes(),
                "F{n}"
            );
        }
    }

    /// Backspace sends DEL, and keeps its modifiers: BS with Ctrl, ESC DEL
    /// with Alt, and its own code under the Kitty protocol. Delete keeps
    /// them too.
    #[test]
    fn del_and_delete_keep_their_modifiers() {
        let legacy = terminal();
        let kitty = fed(b"\x1b[>1u");
        let backspace = named(PaneKeyCode::Backspace);
        let delete = named(PaneKeyCode::Delete);
        let cases: Vec<(&Terminal, PaneKey, &[u8])> = vec![
            (&legacy, backspace.clone(), b"\x7f"),
            (
                &legacy,
                with(backspace.clone(), true, false, false),
                b"\x08",
            ),
            (
                &legacy,
                with(backspace.clone(), false, true, false),
                b"\x1b\x7f",
            ),
            (&kitty, backspace.clone(), b"\x7f"),
            (
                &kitty,
                with(backspace.clone(), true, false, false),
                b"\x1b[127;5u",
            ),
            (&kitty, with(backspace, false, true, false), b"\x1b[127;3u"),
            (
                &legacy,
                with(delete.clone(), true, false, false),
                b"\x1b[3;5~",
            ),
            (
                &legacy,
                with(delete.clone(), false, false, true),
                b"\x1b[3;2~",
            ),
            (&kitty, with(delete, true, false, false), b"\x1b[3;5~"),
        ];
        for (term, key, bytes) in cases {
            assert_eq!(encode(term, &key), bytes, "{key:?}");
        }
    }
}
