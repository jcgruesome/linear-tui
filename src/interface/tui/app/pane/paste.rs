//! A paste: to the agent while its pane has the keys, otherwise to what is
//! in front, typed as a terminal would type it.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::super::{App, Popup};
use super::PanePhase;
use crate::core::entity::PaneCommand;
use crate::interface::tui::keys::{TextField, handle_key, text_field};

/// What a paste goes to when the pane does not have the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PasteFront {
    Nothing,
    Palette,
    Picker,
    Text(TextField),
}

/// `code` as a terminal sends it typed: an upper-case letter with Shift.
pub(super) fn typed(code: KeyCode) -> KeyEvent {
    let modifiers = match code {
        KeyCode::Char(c) if c.is_uppercase() => KeyModifiers::SHIFT,
        _ => KeyModifiers::NONE,
    };
    KeyEvent::new(code, modifiers)
}

impl App {
    /// Text the person pasted, which reaches one of four places: the agent,
    /// a text field of linear-tui, the filter of the palette or a picker, or
    /// nowhere. It only ever comes from the terminal, so the control channel
    /// is not asked about. A paste never submits, confirms, picks, or moves
    /// between fields.
    ///
    /// In the moments after the agent ends (the key guard), it is dropped:
    /// it was meant for the agent. While the pane has the keys, it is sent
    /// to the agent whole, as one paste, once the pane is open, and dropped
    /// while it is opening. Otherwise it goes to what is in front:
    ///
    /// - an error or the help: nothing, and neither is dismissed;
    /// - the palette or a picker: its printable characters go into the
    ///   filter, in order, as typing them would, so the list narrows; line
    ///   breaks and every control character are dropped;
    /// - a single-line text field (Enter submits it or moves on): its
    ///   printable characters, typed; a run of line breaks inside the paste
    ///   as one space, and line breaks at either end dropped;
    /// - a multi-line text field (Enter makes a new line): its printable
    ///   characters, typed, and each line break (`\r\n` counts as one) as
    ///   a new line;
    /// - anything else, such as the board or a form field that is not text:
    ///   nothing, as the board never runs a paste as bindings.
    ///
    /// Everywhere a tab and every other control character are dropped, so
    /// a paste never moves the focus between the fields of a form. A chord
    /// begun on the board (`g`) ends with any paste, wherever it goes: the
    /// key typed after it starts afresh.
    pub fn paste(&mut self, text: String) {
        self.end_chord();
        let guarded = self.pane_guard.is_some_and(|until| Instant::now() < until);
        if guarded {
            return;
        }
        if self.pane_has_keys() {
            if self
                .pane
                .as_ref()
                .is_some_and(|pane| pane.phase == PanePhase::Open)
            {
                self.reclaim_size();
                self.outbox.pane.push(PaneCommand::Paste(text));
            }
            return;
        }
        // Line breaks seen since the last character typed, `\r\n` as one.
        let mut breaks = 0;
        let mut typed_any = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' || c == '\n' {
                if c == '\r' {
                    chars.next_if_eq(&'\n');
                }
                breaks += 1;
                continue;
            }
            if c.is_control() {
                continue;
            }
            match self.paste_front() {
                PasteFront::Nothing => return,
                PasteFront::Palette => handle_key(self, typed(KeyCode::Char(c))),
                // The path a typed character takes once a query is begun:
                // before one, `q`, `j`, `k`, `g` and digits would act.
                PasteFront::Picker => self.popup_type(c),
                PasteFront::Text(TextField::SingleLine) => {
                    if breaks > 0 && typed_any {
                        handle_key(self, typed(KeyCode::Char(' ')));
                    }
                    handle_key(self, typed(KeyCode::Char(c)));
                }
                PasteFront::Text(TextField::MultiLine) => {
                    for _ in 0..breaks {
                        handle_key(self, typed(KeyCode::Enter));
                    }
                    handle_key(self, typed(KeyCode::Char(c)));
                }
            }
            breaks = 0;
            typed_any = true;
        }
        // Line breaks that end the paste: only a multi-line field keeps them.
        if breaks > 0 && self.paste_front() == PasteFront::Text(TextField::MultiLine) {
            for _ in 0..breaks {
                handle_key(self, typed(KeyCode::Enter));
            }
        }
    }

    /// What a paste would go to, the pane aside: in the order a key press
    /// meets them in `handle_key`, a text field as the key handler's own
    /// contexts tell it.
    pub(super) fn paste_front(&self) -> PasteFront {
        if self.view.error_popup.is_some() || self.view.show_help {
            PasteFront::Nothing
        } else if self.view.popup == Popup::Palette {
            PasteFront::Palette
        } else if self.view.popup != Popup::None {
            PasteFront::Picker
        } else {
            text_field(self).map_or(PasteFront::Nothing, PasteFront::Text)
        }
    }
}
