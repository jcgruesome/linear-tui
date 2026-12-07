//! What is in front: the one place that says what covers what, which a key
//! press, a paste, a click and the status bar all ask.

use super::{App, InputMode, Popup, Side};

/// What is in front, and so meets a key press first: the first of these
/// that is there, in this order.
///
/// An error is over everything, the help over every popup, a popup (the
/// palette or a picker) over any field, and a field over the agent's pane:
/// whatever is drawn over the pane takes the keys from it. Only with none
/// of those is the pane in front, and then only while its agent can still
/// be typed to and it holds the keys. A pane that covers the whole board
/// without the keys (its agent ended, or the board was given them) still
/// hides the board, which is never driven blind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Front {
    /// An error popup.
    Error,
    /// The help overlay.
    Help,
    /// The command palette.
    Palette,
    /// A pick-one popup: any popup but the palette.
    Picker,
    /// A field being typed in, or a form: any input mode but `Normal`.
    Input,
    /// The agent's pane, opening or open, holding the keys.
    Pane,
    /// The board, hidden by a pane drawn over all of it that does not take
    /// the keys.
    CoveredBoard,
    /// The board, beside a pane or with none.
    Board,
}

impl App {
    /// What is in front now (see [`Front`]). The pane covers the board as
    /// the last frame drew it (`pane_covers_board`).
    pub fn front(&self) -> Front {
        if self.view.error_popup.is_some() {
            Front::Error
        } else if self.view.show_help {
            Front::Help
        } else if self.view.popup == Popup::Palette {
            Front::Palette
        } else if self.view.popup != Popup::None {
            Front::Picker
        } else if self.view.input_mode != InputMode::Normal {
            Front::Input
        } else {
            match &self.pane {
                Some(pane) if !pane.has_ended() && pane.keys == Side::Pane => Front::Pane,
                Some(_) if self.pane_covers_board() => Front::CoveredBoard,
                _ => Front::Board,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::*;
    use crate::config::Config;
    use crate::core::entity::{AgentStatus, PaneScreen};
    use crate::interface::tui::app::{PanePhase, PaneView};

    /// The content area of a 200 by 40 frame.
    const CONTENT: Rect = Rect {
        x: 0,
        y: 1,
        width: 200,
        height: 38,
    };

    /// An app whose last frame drew a pane in `phase`, holding the keys or
    /// not, over the whole board when `covers`, beside it otherwise.
    fn with_pane(phase: PanePhase, keys: Side, covers: bool) -> App {
        let mut app = App::new(&Config::default());
        app.pane = Some(PaneView {
            identifier: "ENG-42".into(),
            title: String::new(),
            status: AgentStatus::Working,
            screen: PaneScreen::default(),
            phase,
            keys,
            size: (80, 24),
            fitted: None,
        });
        app.frame.content_area = CONTENT;
        app.frame.pane_area = if covers {
            CONTENT
        } else {
            Rect {
                x: 120,
                width: 80,
                ..CONTENT
            }
        };
        app
    }

    /// An open pane holding the keys, over the whole board.
    fn pane_with_the_keys() -> App {
        with_pane(PanePhase::Open, Side::Pane, true)
    }

    /// An error is in front of the help, a popup, a field and the pane.
    #[test]
    fn an_error_is_in_front_of_everything() {
        let mut app = pane_with_the_keys();
        app.view.show_help = true;
        app.view.popup = Popup::Palette;
        app.view.input_mode = InputMode::Search;
        app.view.error_popup = Some("boom".into());
        assert_eq!(app.front(), Front::Error);
    }

    /// The help is in front of a popup, a field and the pane.
    #[test]
    fn the_help_is_in_front_of_popups_fields_and_the_pane() {
        let mut app = pane_with_the_keys();
        app.view.popup = Popup::GroupBy;
        app.view.input_mode = InputMode::Search;
        app.view.show_help = true;
        assert_eq!(app.front(), Front::Help);
    }

    /// The palette is in front of a field and the pane.
    #[test]
    fn the_palette_is_in_front_of_a_field_and_the_pane() {
        let mut app = pane_with_the_keys();
        app.view.input_mode = InputMode::Search;
        app.view.popup = Popup::Palette;
        assert_eq!(app.front(), Front::Palette);
    }

    /// Any other popup is a picker, in front of a field and the pane.
    #[test]
    fn a_picker_is_in_front_of_a_field_and_the_pane() {
        let mut app = pane_with_the_keys();
        app.view.input_mode = InputMode::Search;
        app.view.popup = Popup::TeamSelect;
        assert_eq!(app.front(), Front::Picker);
    }

    /// A field being typed in is in front of the pane, even one holding the
    /// keys.
    #[test]
    fn a_field_is_in_front_of_the_pane() {
        let mut app = pane_with_the_keys();
        app.view.input_mode = InputMode::Note;
        assert_eq!(app.front(), Front::Input);
    }

    /// A pane opening or open, holding the keys, is in front, beside the
    /// board or over it.
    #[test]
    fn a_live_pane_holding_the_keys_is_in_front() {
        for phase in [PanePhase::Opening, PanePhase::Open] {
            for covers in [false, true] {
                let app = with_pane(phase.clone(), Side::Pane, covers);
                assert_eq!(app.front(), Front::Pane, "{phase:?}, covers: {covers}");
            }
        }
    }

    /// A pane whose agent has ended is never in front, whoever had the keys:
    /// over the whole board it hides it, beside it the board is in front.
    #[test]
    fn an_ended_pane_is_never_in_front() {
        for phase in [PanePhase::Exited, PanePhase::Lost("gone".into())] {
            for keys in [Side::Pane, Side::Board] {
                let over = with_pane(phase.clone(), keys, true);
                assert_eq!(over.front(), Front::CoveredBoard, "{phase:?}, {keys:?}");
                let beside = with_pane(phase.clone(), keys, false);
                assert_eq!(beside.front(), Front::Board, "{phase:?}, {keys:?}");
            }
        }
    }

    /// A live pane over the whole board without the keys hides the board.
    #[test]
    fn a_pane_over_the_board_without_the_keys_hides_it() {
        let app = with_pane(PanePhase::Open, Side::Board, true);
        assert_eq!(app.front(), Front::CoveredBoard);
    }

    /// Beside a pane that does not hold the keys, the board is in front.
    #[test]
    fn the_board_is_in_front_beside_a_pane_without_the_keys() {
        let app = with_pane(PanePhase::Open, Side::Board, false);
        assert_eq!(app.front(), Front::Board);
    }

    /// With no pane the board is in front, whatever the last frame drew.
    #[test]
    fn with_no_pane_the_board_is_in_front() {
        let mut app = with_pane(PanePhase::Open, Side::Pane, true);
        app.pane = None;
        assert_eq!(app.front(), Front::Board);
    }
}
