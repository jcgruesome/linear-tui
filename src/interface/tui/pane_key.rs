//! A key press in the pane, as the plain value the pane's engine encodes.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::core::entity::{PaneKey, PaneKeyCode};

/// The key a press stands for, or `None` for a press no terminal sends bytes for.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the pane's key handling calls this, from a later change"
    )
)]
pub fn pane_key(key: &KeyEvent) -> Option<PaneKey> {
    let mut shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let (code, text) = match key.code {
        KeyCode::Char(c) => (
            PaneKeyCode::Char(c),
            (!c.is_control()).then(|| c.to_string()),
        ),
        KeyCode::Enter => (PaneKeyCode::Enter, None),
        KeyCode::Tab => (PaneKeyCode::Tab, None),
        KeyCode::BackTab => {
            shift = true;
            (PaneKeyCode::Tab, None)
        }
        KeyCode::Backspace => (PaneKeyCode::Backspace, None),
        KeyCode::Esc => (PaneKeyCode::Escape, None),
        KeyCode::Delete => (PaneKeyCode::Delete, None),
        KeyCode::Insert => (PaneKeyCode::Insert, None),
        KeyCode::Home => (PaneKeyCode::Home, None),
        KeyCode::End => (PaneKeyCode::End, None),
        KeyCode::PageUp => (PaneKeyCode::PageUp, None),
        KeyCode::PageDown => (PaneKeyCode::PageDown, None),
        KeyCode::Up => (PaneKeyCode::Up, None),
        KeyCode::Down => (PaneKeyCode::Down, None),
        KeyCode::Left => (PaneKeyCode::Left, None),
        KeyCode::Right => (PaneKeyCode::Right, None),
        KeyCode::F(n @ 1..=25) => (PaneKeyCode::F(n), None),
        _ => return None,
    };
    Some(PaneKey {
        code,
        ctrl: key.modifiers.contains(KeyModifiers::CONTROL),
        alt: key.modifiers.contains(KeyModifiers::ALT),
        shift,
        text,
    })
}

#[cfg(test)]
mod tests {
    use crossterm::event::{MediaKeyCode, ModifierKeyCode};

    use super::*;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    /// A letter is a character key whose text is the letter.
    #[test]
    fn a_letter_carries_its_text() {
        let key = pane_key(&press(KeyCode::Char('a'), KeyModifiers::NONE)).unwrap();
        assert_eq!(key.code, PaneKeyCode::Char('a'));
        assert_eq!(key.text.as_deref(), Some("a"));
        assert!(!key.ctrl && !key.alt && !key.shift);
    }

    /// Ctrl with a letter is the letter's key with Ctrl, its text kept.
    #[test]
    fn ctrl_c_is_a_key_like_any_other() {
        let key = pane_key(&press(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap();
        assert_eq!(key.code, PaneKeyCode::Char('c'));
        assert!(key.ctrl && !key.alt && !key.shift);
        assert_eq!(key.text.as_deref(), Some("c"));
    }

    /// Back-tab is Tab held with Shift.
    #[test]
    fn shift_tab_is_tab_with_shift() {
        let key = pane_key(&press(KeyCode::BackTab, KeyModifiers::SHIFT)).unwrap();
        assert_eq!(key.code, PaneKeyCode::Tab);
        assert!(key.shift && !key.ctrl && !key.alt);
        assert_eq!(key.text, None);
    }

    /// A terminal that cannot send Ctrl+\ sends Ctrl+4, which stays as reported.
    #[test]
    fn ctrl_backslash_reported_as_ctrl_4_is_kept_as_reported() {
        let key = pane_key(&press(KeyCode::Char('4'), KeyModifiers::CONTROL)).unwrap();
        assert_eq!(key.code, PaneKeyCode::Char('4'));
        assert!(key.ctrl);
    }

    /// A lock, a media key, or a lone modifier sends nothing, so it is no key.
    #[test]
    fn a_press_that_sends_no_bytes_is_no_key() {
        for code in [
            KeyCode::CapsLock,
            KeyCode::Media(MediaKeyCode::Play),
            KeyCode::Modifier(ModifierKeyCode::LeftShift),
        ] {
            assert_eq!(pane_key(&press(code, KeyModifiers::NONE)), None, "{code:?}");
        }
    }
}
