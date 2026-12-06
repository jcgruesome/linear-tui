//! A turn of the wheel as the bytes an agent that tracks the mouse expects,
//! from the mouse encoder of the emulator, which follows the modes the
//! program has set.

use anyhow::{Context, Result};
use ghostty_vt::Terminal;
use ghostty_vt::mouse::{Action, Button, Encoder, EncoderSize, Event, Position};

/// A cell's size in pixels, as the encoder is told it. Any non-zero size
/// works: the encoder turns pixels back into cells, and whole cells make the
/// position exact.
const CELL_WIDTH: u32 = 10;
const CELL_HEIGHT: u32 = 20;

/// Turns a turn of the wheel into bytes. Lives on the engine's thread: the
/// emulator's handles are `!Send`.
pub struct WheelEncoder {
    encoder: Encoder,
    event: Event,
}

impl WheelEncoder {
    pub fn new() -> Result<Self> {
        let mut event = Event::new().context("creating a mouse event")?;
        event.set_action(Action::Press);
        Ok(Self {
            encoder: Encoder::new().context("creating the mouse encoder")?,
            event,
        })
    }

    /// The bytes a wheel turn at the cell `col`, `row` sends to a program in
    /// `term`'s mouse modes. Empty when the program tracks no mouse.
    ///
    /// No modifiers are sent: no agent reads a modified wheel, and the pane
    /// is not told them.
    pub fn encode(&mut self, term: &Terminal, up: bool, col: u16, row: u16) -> Result<Vec<u8>> {
        let cols = u32::from(term.cols().context("reading the terminal's columns")?);
        let rows = u32::from(term.rows().context("reading the terminal's rows")?);
        self.encoder
            .set_options_from_terminal(term)
            .set_size(EncoderSize {
                screen_width: cols * CELL_WIDTH,
                screen_height: rows * CELL_HEIGHT,
                cell_width: CELL_WIDTH,
                cell_height: CELL_HEIGHT,
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            });
        // The centre of the cell.
        let x = u32::from(col) * CELL_WIDTH + CELL_WIDTH / 2;
        let y = u32::from(row) * CELL_HEIGHT + CELL_HEIGHT / 2;
        self.event
            .set_button(Some(if up { Button::Four } else { Button::Five }))
            .set_position(Position {
                x: x as f32,
                y: y as f32,
            });
        let mut bytes = Vec::new();
        self.encoder
            .encode_to_vec(&self.event, &mut bytes)
            .context("encoding a turn of the wheel")?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use ghostty_vt::Terminal;
    use ghostty_vt::terminal::Options;

    use super::*;
    use crate::infra::agent_host::SCROLLBACK;

    /// A terminal of 80 by 24 that has read `bytes`.
    fn fed(bytes: &[u8]) -> Terminal {
        let mut term = Terminal::new(Options {
            cols: 80,
            rows: 24,
            max_scrollback: SCROLLBACK,
        })
        .unwrap();
        term.vt_write(bytes);
        term
    }

    /// Settled before the engine sent the wheel: a turn is buttons 4 (up)
    /// and 5 (down), in the format the program asked for, xterm's bytes; a
    /// program that tracks no mouse is sent nothing.
    #[test]
    fn a_wheel_turn_is_encoded_as_buttons_4_and_5() {
        let mut wheel = WheelEncoder::new().unwrap();
        let sgr = fed(b"\x1b[?1000h\x1b[?1006h");
        assert_eq!(wheel.encode(&sgr, true, 0, 0).unwrap(), b"\x1b[<64;1;1M");
        assert_eq!(wheel.encode(&sgr, false, 4, 2).unwrap(), b"\x1b[<65;5;3M");
        let x10 = fed(b"\x1b[?1000h");
        assert_eq!(wheel.encode(&x10, true, 0, 0).unwrap(), b"\x1b[M`!!");
        assert!(wheel.encode(&fed(b""), true, 0, 0).unwrap().is_empty());
    }
}
