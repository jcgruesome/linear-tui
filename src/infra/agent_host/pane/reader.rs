//! The mirror read as plain data: every cell of its viewport, its cursor,
//! and the modes the app routes a paste and the wheel by.

use anyhow::{Result, anyhow, ensure};
use ghostty_vt::render::{CellIteration, CellIterator, RowIterator};
use ghostty_vt::screen::{CellContentTag, CellWide, Screen};
use ghostty_vt::style::{StyleColor, Underline};
use ghostty_vt::terminal::Mode;
use ghostty_vt::{RenderState, Terminal};

use crate::core::entity::{PaneCell, PaneColor, PaneModes, PaneScreen, PaneWide};
use crate::infra::agent_host::SCROLLBACK;

/// Reads a terminal's viewport as plain data.
pub struct Reader {
    state: RenderState,
    rows: RowIterator,
    cells: CellIterator,
}

impl Reader {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: RenderState::new().map_err(unreadable)?,
            rows: RowIterator::new().map_err(unreadable)?,
            cells: CellIterator::new().map_err(unreadable)?,
        })
    }

    /// Every cell of `term`'s viewport, and its cursor.
    pub fn read(&mut self, term: &Terminal) -> Result<PaneScreen> {
        self.read_viewport(term)
            .map_err(|error| unreadable(format!("{error:#}")))
    }

    fn read_viewport(&mut self, term: &Terminal) -> Result<PaneScreen> {
        let snapshot = self.state.update(term)?;
        let cols = snapshot.cols()?;
        let rows = snapshot.rows()?;
        let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
        let mut rows_read: u16 = 0;
        let mut row_iter = self.rows.update(&snapshot)?;
        while let Some(row) = row_iter.next() {
            let mut cell_iter = self.cells.update(row)?;
            let mut cols_read: u16 = 0;
            while let Some(cell) = cell_iter.next() {
                cells.push(read_cell(cell)?);
                cols_read += 1;
            }
            ensure!(
                cols_read == cols,
                "row {rows_read} has {cols_read} cells, not {cols}"
            );
            rows_read += 1;
        }
        ensure!(
            rows_read == rows,
            "the viewport has {rows_read} rows, not {rows}"
        );
        let cursor = snapshot.cursor()?;
        let cursor = cursor
            .viewport
            .filter(|_| cursor.visible)
            .map(|at| (at.x, at.y));
        snapshot.clean()?;
        Ok(PaneScreen {
            cols,
            rows,
            cells,
            cursor,
            modes: modes(term)?,
            scrolled_back: scrolled_back(term)?,
        })
    }
}

/// The modes of `term` that route a paste and the wheel.
pub(super) fn modes(term: &Terminal) -> Result<PaneModes> {
    Ok(PaneModes {
        bracketed_paste: term.mode(Mode::BRACKETED_PASTE)?,
        mouse_tracking: term.is_mouse_tracking()?,
        mouse_x10_only: term.mode(Mode::X10_MOUSE)?
            && !term.mode(Mode::NORMAL_MOUSE)?
            && !term.mode(Mode::BUTTON_MOUSE)?
            && !term.mode(Mode::ANY_MOUSE)?,
        mouse_pixels: term.mode(Mode::SGR_PIXELS_MOUSE)?,
        alternate_screen: term.active_screen()? == Screen::Alternate,
    })
}

/// How many rows `term`'s view is above the bottom of its scrollback: 0
/// when live. The scrollbar "may be expensive", so it is read only when the
/// view is not live.
fn scrolled_back(term: &Terminal) -> Result<usize> {
    if term.is_viewport_active()? {
        return Ok(0);
    }
    let bar = term.scrollbar()?;
    let back = bar.total.saturating_sub(bar.offset).saturating_sub(bar.len);
    Ok(usize::try_from(back)?)
}

/// A mirror keeps as much scrollback as its host, whatever the snapshot it
/// was decoded from carried.
pub(super) fn keep_the_hosts_scrollback(term: &mut Terminal) -> Result<()> {
    term.set_scrollback_max_bytes(Some(SCROLLBACK))
        .map_err(unreadable)?;
    Ok(())
}

/// One cell, with its colours as the program set them: never through
/// `CellIteration::fg_color` or `bg_color`, which flatten the palette to RGB.
fn read_cell(cell: &CellIteration<'_>) -> Result<PaneCell> {
    let raw = cell.raw_cell()?;
    let mut text = String::new();
    let wide = match raw.wide()? {
        CellWide::Wide => PaneWide::Wide,
        // The column a wide cell fills: no text of its own.
        CellWide::SpacerTail => PaneWide::Spacer,
        CellWide::Narrow | CellWide::SpacerHead => PaneWide::Narrow,
    };
    if wide != PaneWide::Spacer {
        cell.graphemes_utf8(&mut text)?;
    }
    let style = cell.style()?;
    let bg = match raw.content_tag()? {
        CellContentTag::BgColorPalette => PaneColor::Indexed(raw.bg_color_palette()?.0),
        CellContentTag::BgColorRgb => {
            let rgb = raw.bg_color_rgb()?;
            PaneColor::Rgb(rgb.r, rgb.g, rgb.b)
        }
        CellContentTag::Codepoint | CellContentTag::CodepointGrapheme => color(style.bg_color),
    };
    Ok(PaneCell {
        text,
        fg: color(style.fg_color),
        bg,
        wide,
        bold: style.bold,
        italic: style.italic,
        faint: style.faint,
        underline: style.underline != Underline::None,
        strikethrough: style.strikethrough,
        inverse: style.inverse,
        concealed: style.invisible,
    })
}

fn color(color: StyleColor) -> PaneColor {
    match color {
        StyleColor::None => PaneColor::Default,
        StyleColor::Palette(index) => PaneColor::Indexed(index.0),
        StyleColor::Rgb(rgb) => PaneColor::Rgb(rgb.r, rgb.g, rgb.b),
    }
}

/// A ghostty call that failed, as the pane is told it.
pub(super) fn unreadable(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("the agent's screen could not be read: {error}")
}
