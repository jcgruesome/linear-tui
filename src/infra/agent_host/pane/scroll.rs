//! Scrolling the mirror: its own view moves, never the host's, and comes
//! back to the bottom before the agent is sent anything.

use std::time::Instant;

use anyhow::{Result, bail};
use ghostty_vt::screen::Screen;
use ghostty_vt::terminal::ScrollViewport;

use super::Mirror;
use super::reader::unreadable;
use crate::core::usecase::agent::Scrolled;

impl Mirror<'_> {
    /// Move the mirror's view as `scrolled` says, and show it. Only a move
    /// of the view: nothing reaches the host.
    pub(super) fn apply_scroll(&mut self, scrolled: Scrolled) -> Result<()> {
        match scrolled {
            Scrolled::Scrollback(rows) => {
                self.term.scroll_viewport(ScrollViewport::Delta(rows));
                self.show(Instant::now())
            }
            Scrolled::Nothing => Ok(()),
            // The wheel is encoded for the agent by its own arm; a page key
            // never goes to the agent.
            Scrolled::ToAgent => bail!("only the wheel goes to the agent"),
        }
    }

    /// Before anything is sent to the agent: a view scrolled back returns to
    /// the bottom, so what the agent does with it is seen. On the alternate
    /// screen, which has no scrollback, the primary screen's view is owed
    /// the same once the agent is back on it ([`Mirror::pay_the_bottom`]).
    pub(super) fn back_to_the_bottom(&mut self, now: Instant) -> Result<()> {
        if self.term.active_screen().map_err(unreadable)? == Screen::Alternate {
            self.bottom_owed = true;
            return Ok(());
        }
        if self.term.is_viewport_active().map_err(unreadable)? {
            return Ok(());
        }
        self.term.scroll_viewport(ScrollViewport::Bottom);
        self.show(now)
    }

    /// After a batch: the primary screen back, a view owed the bottom goes
    /// there, before the screen is published.
    pub(super) fn pay_the_bottom(&mut self) -> Result<()> {
        if !self.bottom_owed || self.term.active_screen().map_err(unreadable)? == Screen::Alternate
        {
            return Ok(());
        }
        self.bottom_owed = false;
        if !self.term.is_viewport_active().map_err(unreadable)? {
            self.term.scroll_viewport(ScrollViewport::Bottom);
        }
        Ok(())
    }
}
