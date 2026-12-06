//! An agent's terminal, painted into the frame.

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders},
};

use crate::core::entity::{PaneCell, PaneColor, PaneScreen, PaneWide};
use crate::interface::tui::app::{App, PanePhase, PaneView, Side};
use crate::interface::tui::layout;

/// Draws the open pane at `area`: its title on a border in the accent colour
/// while it has the keys, the agent's screen under it, and the cursor.
pub fn draw(f: &mut Frame, app: &mut App, area: Rect, beside_board: bool) {
    let Some(pane) = app.pane.as_ref() else {
        return;
    };
    let colour = match pane.keys {
        Side::Pane => app.theme.accent,
        Side::Board => app.theme.border,
    };
    let borders = if beside_board {
        Borders::TOP | Borders::LEFT
    } else {
        Borders::TOP
    };
    let style = Style::default().fg(colour);
    let block = Block::default()
        .borders(borders)
        .border_style(style)
        .title(title(pane))
        .title_style(style);
    f.render_widget(block, area);

    let inner = layout::inner(area, beside_board);
    // While opening there is no screen yet, so nothing goes under the title.
    if pane.phase != PanePhase::Opening {
        paint(&pane.screen, inner, f.buffer_mut());
    }
    let cursor = cursor_at(pane, app.pane_has_keys(), inner);
    app.frame.pane_area = area;
    app.frame.pane_inner = inner;
    if let Some(position) = cursor {
        f.set_cursor_position(position);
    }
}

fn colour(c: PaneColor) -> Color {
    match c {
        PaneColor::Default => Color::Reset,
        PaneColor::Indexed(n) => Color::Indexed(n),
        PaneColor::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

fn style_of(cell: &PaneCell) -> Style {
    let mut modifier = Modifier::empty();
    for (on, flag) in [
        (cell.bold, Modifier::BOLD),
        (cell.italic, Modifier::ITALIC),
        (cell.faint, Modifier::DIM),
        (cell.underline, Modifier::UNDERLINED),
        (cell.strikethrough, Modifier::CROSSED_OUT),
        (cell.inverse, Modifier::REVERSED),
        (cell.concealed, Modifier::HIDDEN),
    ] {
        if on {
            modifier |= flag;
        }
    }
    Style::default()
        .fg(colour(cell.fg))
        .bg(colour(cell.bg))
        .add_modifier(modifier)
}

/// Paints `screen` into `area` of `buf`: columns from the left, and when the
/// screen is taller than the area its bottom rows.
pub fn paint(screen: &PaneScreen, area: Rect, buf: &mut Buffer) {
    let first = layout::first_row(screen.rows, area.height);
    for y in 0..area.height.min(screen.rows) {
        for x in 0..area.width.min(screen.cols) {
            let Some(cell) = screen.cell(x, first + y) else {
                continue;
            };
            let target = &mut buf[(area.x + x, area.y + y)];
            match cell.wide {
                PaneWide::Spacer => {}
                // Concealed: a blank in its style, so the text never reaches
                // the outer terminal, whatever it makes of SGR 8. A wide
                // cell's second column is left to its spacer, blank too.
                PaneWide::Wide | PaneWide::Narrow if cell.concealed => {
                    target.set_symbol(" ").set_style(style_of(cell));
                    if cell.wide == PaneWide::Wide && x + 1 < area.width {
                        buf[(area.x + x + 1, area.y + y)]
                            .set_symbol(" ")
                            .set_style(style_of(cell));
                    }
                }
                PaneWide::Wide if x + 1 >= area.width => {
                    target.set_symbol(" ").set_style(style_of(cell));
                }
                PaneWide::Wide => {
                    target.set_symbol(&cell.text).set_style(style_of(cell));
                    buf[(area.x + x + 1, area.y + y)].reset();
                }
                PaneWide::Narrow => {
                    let text = if cell.text.is_empty() {
                        " "
                    } else {
                        &cell.text
                    };
                    target.set_symbol(text).set_style(style_of(cell));
                }
            }
        }
    }
}

/// The pane's title: the issue, the agent's own title (unknown while
/// opening), how the agent is doing when it is not simply running, and how
/// many lines back the view is when it is not live, so a person reading
/// back knows it.
pub fn title(pane: &PaneView) -> String {
    let (named, after) = match &pane.phase {
        PanePhase::Opening => (false, Some("opening")),
        PanePhase::Open => (true, None),
        PanePhase::Exited => (true, Some("exited")),
        PanePhase::Lost(_) => (true, Some("gone")),
    };
    let mut parts = vec![pane.identifier.clone()];
    if named && !pane.title.is_empty() {
        parts.push(pane.title.clone());
    }
    parts.extend(after.map(str::to_owned));
    let readable = matches!(pane.phase, PanePhase::Open | PanePhase::Exited);
    match pane.screen.scrolled_back {
        0 => {}
        _ if !readable => {}
        1 => parts.push("1 line back".to_owned()),
        back => parts.push(format!("{back} lines back")),
    }
    parts.join(" \u{b7} ")
}

/// Where the terminal cursor goes: the agent's cursor, moved by the same
/// offset `paint` applies, while the pane is open and has the keys.
/// `has_keys` is `App::pane_has_keys`: not while an overlay of linear-tui
/// (the help, a popup, a field being typed in) is over the pane.
pub fn cursor_at(pane: &PaneView, has_keys: bool, inner: Rect) -> Option<Position> {
    if pane.phase != PanePhase::Open || !has_keys {
        return None;
    }
    let (x, y) = pane.screen.cursor?;
    let y = y.checked_sub(layout::first_row(pane.screen.rows, inner.height))?;
    if x >= inner.width || y >= inner.height {
        return None;
    }
    Some(Position::new(inner.x + x, inner.y + y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::core::entity::AgentStatus;

    fn cell(text: &str) -> PaneCell {
        PaneCell {
            text: text.into(),
            ..PaneCell::default()
        }
    }

    fn screen(cols: u16, rows: u16, cells: Vec<PaneCell>) -> PaneScreen {
        assert_eq!(cells.len(), usize::from(cols) * usize::from(rows));
        PaneScreen {
            cols,
            rows,
            cells,
            cursor: None,
            ..PaneScreen::default()
        }
    }

    fn painted(screen: &PaneScreen, area: Rect) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, area.x + area.width, area.y + area.height));
        paint(screen, area, &mut buf);
        buf
    }

    fn view(screen: PaneScreen, phase: PanePhase, keys: Side) -> PaneView {
        PaneView {
            identifier: "ENG-42".into(),
            title: "\u{2733} Claude Code".into(),
            status: AgentStatus::Working,
            screen,
            phase,
            keys,
            size: (80, 24),
            fitted: None,
        }
    }

    /// Where the cursor goes for `pane` held by an app with nothing over it,
    /// after `change` has been made to that app.
    fn cursor_in_app(
        pane: PaneView,
        inner: Rect,
        change: impl FnOnce(&mut App),
    ) -> Option<Position> {
        let mut app = App::new(&Config::default());
        app.pane = Some(pane);
        change(&mut app);
        cursor_at(app.pane.as_ref().unwrap(), app.pane_has_keys(), inner)
    }

    fn shown(pane: PaneView, inner: Rect) -> Option<Position> {
        cursor_in_app(pane, inner, |_| {})
    }

    /// Indexed, default and RGB colours go out as such, for both ground.
    #[test]
    fn indexed_default_and_rgb_colours_go_out_as_such() {
        let mut a = cell("a");
        a.fg = PaneColor::Indexed(1);
        a.bg = PaneColor::Rgb(1, 2, 3);
        let b = cell("b");
        let buf = painted(&screen(2, 1, vec![a, b]), Rect::new(0, 0, 2, 1));
        assert_eq!(buf[(0, 0)].fg, Color::Indexed(1));
        assert_eq!(buf[(0, 0)].bg, Color::Rgb(1, 2, 3));
        assert_eq!(buf[(1, 0)].fg, Color::Reset);
        assert_eq!(buf[(1, 0)].bg, Color::Reset);

        let mut c = cell("c");
        c.fg = PaneColor::Rgb(1, 2, 3);
        c.bg = PaneColor::Indexed(1);
        let buf = painted(&screen(1, 1, vec![c]), Rect::new(0, 0, 1, 1));
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(1, 2, 3));
        assert_eq!(buf[(0, 0)].bg, Color::Indexed(1));
    }

    /// Each attribute of a cell goes out as its modifier.
    #[test]
    fn attributes_go_out_as_modifiers() {
        let mut a = cell("a");
        a.bold = true;
        a.italic = true;
        a.faint = true;
        a.underline = true;
        a.strikethrough = true;
        a.inverse = true;
        let buf = painted(&screen(1, 1, vec![a]), Rect::new(0, 0, 1, 1));
        assert_eq!(
            buf[(0, 0)].modifier,
            Modifier::BOLD
                | Modifier::ITALIC
                | Modifier::DIM
                | Modifier::UNDERLINED
                | Modifier::CROSSED_OUT
                | Modifier::REVERSED
        );
    }

    /// Concealed text is painted as a blank with its background, and hidden,
    /// so it never shows, whatever the outer terminal makes of SGR 8.
    #[test]
    fn concealed_text_is_painted_blank_and_hidden() {
        let mut a = cell("s");
        a.concealed = true;
        a.bg = PaneColor::Indexed(4);
        let mut wide = cell("\u{4e2d}");
        wide.wide = PaneWide::Wide;
        wide.concealed = true;
        let mut spacer = cell("");
        spacer.wide = PaneWide::Spacer;
        let buf = painted(&screen(3, 1, vec![a, wide, spacer]), Rect::new(0, 0, 3, 1));
        assert_eq!(buf[(0, 0)].symbol(), " ");
        assert_eq!(buf[(0, 0)].bg, Color::Indexed(4));
        assert!(buf[(0, 0)].modifier.contains(Modifier::HIDDEN));
        assert_eq!(buf[(1, 0)].symbol(), " ");
        assert_eq!(buf[(2, 0)].symbol(), " ");
    }

    /// A cell with no text is a space that keeps its background.
    #[test]
    fn an_empty_cell_is_a_space_with_its_background() {
        let mut a = cell("");
        a.bg = PaneColor::Indexed(4);
        let buf = painted(&screen(1, 1, vec![a]), Rect::new(0, 0, 1, 1));
        assert_eq!(buf[(0, 0)].symbol(), " ");
        assert_eq!(buf[(0, 0)].bg, Color::Indexed(4));
    }

    /// A wide cell takes its column and the next; its spacer is skipped.
    #[test]
    fn a_wide_cell_takes_two_columns_and_its_spacer_is_skipped() {
        let mut wide = cell("\u{4e2d}");
        wide.wide = PaneWide::Wide;
        let mut spacer = cell("");
        spacer.wide = PaneWide::Spacer;
        let buf = painted(
            &screen(3, 1, vec![wide, spacer, cell("a")]),
            Rect::new(0, 0, 3, 1),
        );
        assert_eq!(buf[(0, 0)].symbol(), "\u{4e2d}");
        assert_eq!(buf[(2, 0)].symbol(), "a");
    }

    /// A wide cell in the last column has no room for its second half.
    #[test]
    fn a_wide_cell_cut_by_the_right_edge_is_painted_blank() {
        let mut wide = cell("\u{4e2d}");
        wide.wide = PaneWide::Wide;
        let mut spacer = cell("");
        spacer.wide = PaneWide::Spacer;
        let buf = painted(&screen(2, 1, vec![wide, spacer]), Rect::new(0, 0, 1, 1));
        assert_eq!(buf[(0, 0)].symbol(), " ");
    }

    /// When the screen is taller than the pane, its bottom rows show.
    #[test]
    fn a_screen_taller_than_the_pane_shows_its_bottom_rows() {
        let buf = painted(
            &screen(1, 3, vec![cell("a"), cell("b"), cell("c")]),
            Rect::new(0, 0, 1, 2),
        );
        assert_eq!(buf[(0, 0)].symbol(), "b");
        assert_eq!(buf[(0, 1)].symbol(), "c");
    }

    /// When the screen is wider than the pane, its left columns show.
    #[test]
    fn a_screen_wider_than_the_pane_shows_its_left_columns() {
        let buf = painted(
            &screen(3, 1, vec![cell("a"), cell("b"), cell("c")]),
            Rect::new(0, 0, 2, 1),
        );
        assert_eq!(buf[(0, 0)].symbol(), "a");
        assert_eq!(buf[(1, 0)].symbol(), "b");
    }

    /// The cursor shows only while the pane has the keys.
    #[test]
    fn the_cursor_shows_only_while_the_pane_has_the_keys() {
        let mut s = screen(4, 3, vec![PaneCell::default(); 12]);
        s.cursor = Some((2, 1));
        let inner = Rect::new(107, 1, 20, 3);
        let pane = view(s.clone(), PanePhase::Open, Side::Pane);
        assert_eq!(shown(pane, inner), Some(Position::new(109, 2)));
        let board = view(s, PanePhase::Open, Side::Board);
        assert_eq!(shown(board, inner), None);
    }

    /// An overlay of linear-tui over a pane that holds the keys has the keys
    /// itself, so the agent's cursor does not blink inside or beside it.
    #[test]
    fn the_agents_cursor_is_not_shown_under_an_overlay() {
        let mut s = screen(4, 3, vec![PaneCell::default(); 12]);
        s.cursor = Some((2, 1));
        let inner = Rect::new(107, 1, 20, 3);
        let pane = view(s, PanePhase::Open, Side::Pane);
        let under_help = cursor_in_app(pane, inner, |app| app.view.show_help = true);
        assert_eq!(under_help, None);
    }

    /// A cursor the agent hides is not shown.
    #[test]
    fn a_cursor_the_agent_hides_is_not_shown() {
        let s = screen(4, 3, vec![PaneCell::default(); 12]);
        let pane = view(s, PanePhase::Open, Side::Pane);
        assert_eq!(shown(pane, Rect::new(0, 0, 4, 3)), None);
    }

    /// A cursor outside the pane is not shown.
    #[test]
    fn a_cursor_outside_the_pane_is_not_shown() {
        let mut s = screen(4, 3, vec![PaneCell::default(); 12]);
        s.cursor = Some((1, 0));
        let pane = view(s, PanePhase::Open, Side::Pane);
        // The area shows the bottom 2 rows, so row 0 is cut off.
        assert_eq!(shown(pane, Rect::new(0, 0, 4, 2)), None);
    }

    /// After the exit the title says so.
    #[test]
    fn after_the_exit_the_title_says_so() {
        let pane = view(PaneScreen::default(), PanePhase::Exited, Side::Pane);
        assert_eq!(
            title(&pane),
            "ENG-42 \u{b7} \u{2733} Claude Code \u{b7} exited"
        );
        let lost = view(
            PaneScreen::default(),
            PanePhase::Lost("x".into()),
            Side::Pane,
        );
        assert_eq!(
            title(&lost),
            "ENG-42 \u{b7} \u{2733} Claude Code \u{b7} gone"
        );
    }

    /// While the attach has not answered the title says so, and no cursor shows.
    #[test]
    fn while_opening_the_title_says_so() {
        let mut s = screen(4, 3, vec![PaneCell::default(); 12]);
        s.cursor = Some((0, 0));
        let pane = view(s, PanePhase::Opening, Side::Pane);
        assert_eq!(title(&pane), "ENG-42 \u{b7} opening");
        assert_eq!(shown(pane, Rect::new(0, 0, 4, 3)), None);
    }

    /// A pane in `phase` whose view is `back` rows above the bottom.
    fn scrolled(phase: PanePhase, back: usize) -> PaneView {
        let screen = PaneScreen {
            scrolled_back: back,
            ..PaneScreen::default()
        };
        view(screen, phase, Side::Pane)
    }

    /// A pane scrolled back says how many lines back its view is.
    #[test]
    fn a_pane_scrolled_back_says_how_far() {
        assert_eq!(
            title(&scrolled(PanePhase::Open, 120)),
            "ENG-42 \u{b7} \u{2733} Claude Code \u{b7} 120 lines back"
        );
        assert_eq!(
            title(&scrolled(PanePhase::Open, 1)),
            "ENG-42 \u{b7} \u{2733} Claude Code \u{b7} 1 line back"
        );
    }

    /// A live pane says nothing of scrolling.
    #[test]
    fn a_live_pane_says_nothing_of_scrolling() {
        assert_eq!(
            title(&scrolled(PanePhase::Open, 0)),
            "ENG-42 \u{b7} \u{2733} Claude Code"
        );
    }

    /// An exited pane scrolled back says both, the exit first.
    #[test]
    fn an_exited_pane_scrolled_back_says_both() {
        assert_eq!(
            title(&scrolled(PanePhase::Exited, 3)),
            "ENG-42 \u{b7} \u{2733} Claude Code \u{b7} exited \u{b7} 3 lines back"
        );
    }
}
