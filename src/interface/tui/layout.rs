//! How the content area is shared between the board and an agent's pane.

use ratatui::layout::Rect;

/// Below this many columns of content area the pane covers the board.
pub const PANE_COVERS_UNDER: u16 = 120;

/// The board's and the pane's share of the content area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    pub board: Rect,
    pub pane: Rect,
}

/// The board's and the pane's share of the content area. With no pane the
/// board has all of it. With one, the pane is the right half (an odd column
/// goes to the board), or all of it under `PANE_COVERS_UNDER` columns.
pub fn split(content: Rect, pane_open: bool) -> Split {
    if !pane_open {
        return Split {
            board: content,
            pane: Rect::ZERO,
        };
    }
    if content.width < PANE_COVERS_UNDER {
        return Split {
            board: Rect {
                width: 0,
                ..content
            },
            pane: content,
        };
    }
    let pane_width = content.width / 2;
    let board_width = content.width - pane_width;
    Split {
        board: Rect {
            width: board_width,
            ..content
        },
        pane: Rect {
            x: content.x + board_width,
            width: pane_width,
            ..content
        },
    }
}

/// Where the agent's cells go in a pane drawn at `pane`: all but its title
/// row, and its left border when it is beside the board.
pub fn inner(pane: Rect, beside_board: bool) -> Rect {
    let left = u16::from(beside_board).min(pane.width);
    let top = 1.min(pane.height);
    Rect {
        x: pane.x + left,
        y: pane.y + top,
        width: pane.width - left,
        height: pane.height - top,
    }
}

/// The first row of a screen of `screen_rows` shown in `area_rows`: its
/// bottom rows when taller, its top when shorter.
pub fn first_row(screen_rows: u16, area_rows: u16) -> u16 {
    screen_rows.saturating_sub(area_rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With room for both, the pane takes the right half of the content area.
    #[test]
    fn the_pane_takes_the_right_half_of_the_content_area() {
        assert_eq!(
            split(Rect::new(26, 0, 160, 39), true),
            Split {
                board: Rect::new(26, 0, 80, 39),
                pane: Rect::new(106, 0, 80, 39)
            }
        );
    }

    /// An odd column goes to the board.
    #[test]
    fn an_odd_column_goes_to_the_board() {
        let s = split(Rect::new(0, 0, 121, 10), true);
        assert_eq!((s.board.width, s.pane.width), (61, 60));
        assert_eq!(s.pane.x, 61);
    }

    /// At exactly 120 columns the board still shows.
    #[test]
    fn at_120_columns_the_board_still_shows() {
        let s = split(Rect::new(0, 0, 120, 10), true);
        assert_eq!((s.board.width, s.pane.width), (60, 60));
    }

    /// Under 120 columns the pane covers the board.
    #[test]
    fn under_120_columns_the_pane_takes_all_of_it() {
        let content = Rect::new(26, 0, 119, 10);
        let s = split(content, true);
        assert_eq!(s.pane, content);
        assert_eq!(s.board.width, 0);
    }

    /// With no pane the board keeps the whole content area.
    #[test]
    fn with_no_pane_the_board_keeps_the_content_area() {
        let content = Rect::new(26, 0, 160, 39);
        assert_eq!(
            split(content, false),
            Split {
                board: content,
                pane: Rect::ZERO
            }
        );
    }

    /// The agent gets all but the title row and the border beside the board.
    #[test]
    fn the_agent_gets_all_but_the_title_row_and_the_border() {
        assert_eq!(
            inner(Rect::new(106, 0, 80, 39), true),
            Rect::new(107, 1, 79, 38)
        );
        assert_eq!(
            inner(Rect::new(26, 0, 119, 39), false),
            Rect::new(26, 1, 119, 38)
        );
    }

    /// A screen taller than the area shows its bottom rows; a shorter one
    /// starts at its top.
    #[test]
    fn the_first_row_shows_the_bottom_of_a_taller_screen() {
        assert_eq!(first_row(48, 38), 10);
        assert_eq!(first_row(20, 38), 0);
    }
}
