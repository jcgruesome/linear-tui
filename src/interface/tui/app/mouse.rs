//! Mouse input, hit-tested against what the last frame drew.

use ratatui::layout::Rect;

use super::*;

fn contains(area: Rect, x: u16, y: u16) -> bool {
    area.width > 0
        && x >= area.x
        && x < area.x + area.width
        && y >= area.y
        && y < area.y + area.height
}

impl App {
    /// A left click at terminal cell `(x, y)`.
    ///
    /// Hit-testing runs against the rows and areas the last frame recorded, so
    /// a click always lands on what the user actually saw. Clicking a row
    /// selects it; clicking the selected row again opens it — the terminal's
    /// stand-in for a double-click, which crossterm cannot report.
    pub fn click(&mut self, x: u16, y: u16) {
        match self.front() {
            Front::Error => {
                self.dismiss_error();
                return;
            }
            Front::Help => {
                self.close_help();
                return;
            }
            Front::Palette | Front::Picker => {
                if contains(self.frame.popup_area, x, y) {
                    self.popup_pick(
                        self.frame.popup_offset + (y - self.frame.popup_area.y) as usize,
                    );
                } else {
                    self.close_popup();
                }
                return;
            }
            Front::Input => return,
            // The pane and the board are hit-tested where the click landed.
            Front::Pane | Front::CoveredBoard | Front::Board => {}
        }
        // A click in the pane gives it the keys, unless its agent has ended,
        // and does nothing more; anywhere else gives them to the board.
        if let Some(pane) = self.pane.as_mut() {
            if contains(self.frame.pane_area, x, y) {
                if !pane.has_ended() {
                    self.give_pane_the_keys();
                }
                return;
            }
            pane.keys = Side::Board;
        }

        if contains(self.frame.sidebar_area, x, y) {
            let index = self.frame.sidebar_offset + (y - self.frame.sidebar_area.y) as usize;
            let Some(SidebarRow::Item(item)) = self.frame.sidebar_rows.get(index).cloned() else {
                return;
            };
            self.view.sidebar.index = index;
            self.run_sidebar_action(item.action);
            return;
        }

        if let Some((_, chip)) = self
            .frame
            .chip_areas
            .iter()
            .find(|(r, _)| contains(*r, x, y))
        {
            let chip = *chip;
            self.view.sidebar.focus = false;
            match chip {
                Chip::Preset(preset) => self.set_preset(preset),
                Chip::ViewKind(kind) => self.set_view_kind(kind),
            }
            return;
        }

        if self.nav.screen == Screen::IssueDetail {
            self.click_link(x, y);
            return;
        }
        if !contains(self.frame.list_area, x, y) {
            return;
        }
        self.view.sidebar.focus = false;
        let row = (y - self.frame.list_area.y) as usize;
        match self.nav.screen {
            Screen::IssueList | Screen::ProjectDetail | Screen::CycleDetail => {
                match self.frame.list_rows.get(row).cloned() {
                    Some(ListRow::Group { key, .. }) => self.toggle_group(&key),
                    Some(ListRow::Issue { ordinal, .. }) => {
                        if ordinal == self.selected_index() {
                            self.open_selected();
                        } else {
                            self.set_selected_index(ordinal);
                            self.maybe_prefetch();
                        }
                    }
                    None => {}
                }
            }
            Screen::ProjectList | Screen::CycleList | Screen::ViewList => {
                let Some(Some(target)) = self.frame.row_targets.get(row).copied() else {
                    return;
                };
                let current = match self.nav.screen {
                    Screen::ProjectList => self.project_cursor_mut(),
                    Screen::CycleList => &mut self.view.selected_cycle_index,
                    _ => &mut self.view.selected_view_index,
                };
                if *current != target {
                    *current = target;
                    return;
                }
                self.open_selected();
            }
            Screen::IssueDetail | Screen::Settings => {}
        }
    }

    /// A click in the issue detail: follow the link under the pointer, if
    /// there is one. Another issue opens here; any other page in the browser.
    fn click_link(&mut self, x: u16, y: u16) {
        let Some(text) = self
            .frame
            .detail_links
            .iter()
            .find(|(area, _)| contains(*area, x, y))
            .map(|(_, text)| text.clone())
        else {
            return;
        };
        let Some(issue) = self.store.current_issue.as_ref() else {
            return;
        };
        let mut sources: Vec<&str> = issue.description.as_deref().into_iter().collect();
        if let Some(comments) = &issue.comments {
            sources.extend(comments.nodes.iter().map(|c| c.body.as_str()));
        }
        match usecase::issue::follow_link(&sources, &text) {
            Ok(usecase::issue::Link::Issue(identifier)) => {
                self.open_issue_by_identifier(&identifier);
            }
            Ok(usecase::issue::Link::Page(url)) => {
                self.run(usecase::issue::open_url(Some(url)));
            }
            Err(refusal) => self.set_status(refusal.to_string()),
        }
    }

    /// The mouse wheel at `(x, y)`: scroll whatever is under the pointer.
    pub fn wheel(&mut self, x: u16, y: u16, delta: i16) {
        if self.view.popup != Popup::None {
            if delta > 0 {
                self.popup_next();
            } else {
                self.popup_prev();
            }
        } else if contains(self.frame.sidebar_area, x, y) {
            let max = self
                .frame
                .sidebar_rows
                .len()
                .saturating_sub(self.frame.sidebar_area.height as usize);
            self.frame.sidebar_offset = (self.frame.sidebar_offset as isize + delta as isize)
                .clamp(0, max as isize) as usize;
        } else if self.view.show_help {
            self.scroll_help(delta);
        } else if contains(self.frame.pane_area, x, y) {
            self.wheel_over_pane(x, y, delta < 0);
        } else if self.pane_covers_board() {
            // The board is hidden by the pane.
        } else {
            self.scroll_list_or_detail(delta);
        }
    }
}
