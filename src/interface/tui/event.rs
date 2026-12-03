//! Terminal events, routed: keys to the binding table, clicks and the wheel
//! to what the last frame drew.

use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyEventKind, MouseButton, MouseEventKind};

use crate::interface::tui::app::{App, Popup};
use crate::interface::tui::keys::handle_key;
use crate::interface::tui::palette;

/// How long to block waiting for input before returning to redraw.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// How long to block while an agent's pane is open: what the agent draws is
/// taken in the pass after, so it reaches the screen within a frame.
pub const PANE_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// How long the loop blocks waiting for input: [`PANE_POLL_INTERVAL`] while
/// a pane is open, [`POLL_INTERVAL`] otherwise.
pub fn poll_interval(app: &App) -> Duration {
    if app.pane.is_some() {
        PANE_POLL_INTERVAL
    } else {
        POLL_INTERVAL
    }
}

/// Drain all pending terminal events. Returns true if anything changed and the
/// frame should be redrawn.
pub fn poll_and_handle(app: &mut App) -> Result<bool> {
    let mut dirty = false;

    // Block briefly so an idle TUI doesn't spin the CPU, then drain whatever
    // arrived without blocking again — this keeps held-down keys responsive.
    let mut timeout = poll_interval(app);
    while event::poll(timeout)? {
        timeout = Duration::ZERO;
        dirty |= handle(app, event::read()?);
        if app.should_quit {
            break;
        }
    }

    Ok(dirty)
}

/// Route one event — from the terminal, or pressed by an agent. Returns
/// whether it may have changed the frame.
pub fn handle(app: &mut App, event: Event) -> bool {
    match event {
        Event::Key(key) if key.kind == KeyEventKind::Press => {
            app.cancel_restore();
            // A status says how the last action went: the next key press
            // ends it, and may leave one of its own.
            app.clear_status();
            handle_key(app, key);
            true
        }
        Event::Mouse(mouse) => {
            if let MouseEventKind::Down(_) = mouse.kind {
                app.cancel_restore();
            }
            // The palette's rows come from the binding table, which the
            // app does not know about, so its clicks are routed here.
            let palette = app.view.popup == Popup::Palette;
            match mouse.kind {
                MouseEventKind::ScrollDown if palette => palette::wheel(app, 1),
                MouseEventKind::ScrollUp if palette => palette::wheel(app, -1),
                MouseEventKind::Down(MouseButton::Left) if palette => {
                    palette::click(app, mouse.column, mouse.row)
                }
                MouseEventKind::ScrollDown => app.wheel(mouse.column, mouse.row, 1),
                MouseEventKind::ScrollUp => app.wheel(mouse.column, mouse.row, -1),
                MouseEventKind::Down(MouseButton::Left) => app.click(mouse.column, mouse.row),
                _ => return false,
            }
            true
        }
        Event::Resize(_, _) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// While a pane is open the loop polls every 5 ms, so what the agent
    /// draws is on screen within a frame; otherwise every 50 ms.
    #[test]
    fn the_loop_polls_every_5_ms_while_a_pane_is_open() {
        let mut app = App::new(&Config::default());
        assert_eq!(poll_interval(&app), Duration::from_millis(50));
        app.pane_opening("ENG-42".into(), (80, 24));
        assert_eq!(poll_interval(&app), Duration::from_millis(5));
    }
}
