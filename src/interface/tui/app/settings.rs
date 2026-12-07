//! The settings screen (`g s`): linear-tui's own settings by section, and
//! changing the one under the cursor. Which settings there are and what a
//! value may be is `usecase::settings`'s to say; this finds the row and asks.

use super::*;
use crate::core::entity::settings::{self as setting, Kind};
use crate::core::usecase::settings::{self as settings_usecase, Row};

/// Something asked of the settings while a request was under way, held
/// until its answer comes. A change is held as asked, the key and the value
/// typed, and judged only when its turn comes, against the settings as the
/// answers before it left them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsAsk {
    Read,
    Change { key: Key, value: Option<String> },
}

impl App {
    /// Open the settings screen on its first row, remembering the screen it
    /// was opened from. The file is read again, so an edit made by hand or
    /// with `linear-tui config set` shows, and the next change is judged
    /// against it.
    pub fn open_settings(&mut self) {
        if self.nav.screen != Screen::Settings {
            self.nav.settings_return = self.nav.screen;
        }
        self.nav.screen = Screen::Settings;
        self.view.sidebar.focus = false;
        self.view.settings_section = 0;
        self.view.settings_row = 0;
        if self.settings_busy {
            self.settings_held.push_back(SettingsAsk::Read);
        } else {
            self.send_settings(settings_usecase::Request::Read);
        }
    }

    /// Back to the screen the settings screen was opened from.
    pub fn leave_settings(&mut self) {
        self.cancel_setting();
        self.nav.screen = self.nav.settings_return;
    }

    /// The sections down the left: this directory's only once it is known,
    /// the teams' repositories only when there is a team.
    pub fn settings_sections(&self) -> Vec<setting::Section> {
        let mut sections = vec![
            setting::Section::General,
            setting::Section::Appearance,
            setting::Section::Agents,
        ];
        if self.settings_directory.is_some() {
            sections.push(setting::Section::Directory);
        }
        if !self.settings_teams().is_empty() {
            sections.push(setting::Section::Teams);
        }
        sections
    }

    /// The teams the Repositories section has a row for: each team the app
    /// holds and each team config.toml has an entry for, once each, by key.
    fn settings_teams(&self) -> Vec<&str> {
        let held = self.store.teams.iter().map(|team| team.key.as_str());
        let filed = self
            .settings
            .values
            .keys()
            .filter_map(|key| match key.0.as_slice() {
                [first, team, _] if first == "teams" => Some(team.as_str()),
                _ => None,
            });
        let teams: std::collections::BTreeSet<&str> = held.chain(filed).collect();
        teams.into_iter().collect()
    }

    /// The section the cursor is in.
    pub fn settings_section(&self) -> setting::Section {
        let sections = self.settings_sections();
        let last = sections.len() - 1;
        sections[self.view.settings_section.min(last)]
    }

    /// The rows of the section the cursor is in, as the use case lists them.
    pub fn settings_rows(&self) -> Vec<Row> {
        let section = self.settings_section();
        let teams = self.settings_teams();
        settings_usecase::list(&self.settings, self.settings_directory.as_deref(), &teams)
            .into_iter()
            .filter(|row| row.definition.section == section)
            .collect()
    }

    /// The row under the cursor.
    pub fn setting_under_cursor(&self) -> Option<Row> {
        let mut rows = self.settings_rows();
        let last = rows.len().checked_sub(1)?;
        Some(rows.swap_remove(self.view.settings_row.min(last)))
    }

    /// Move the row cursor by `delta`, stopping at either end.
    pub fn move_setting(&mut self, delta: isize) {
        let len = self.settings_rows().len();
        Self::nav_by(len, &mut self.view.settings_row, delta);
    }

    /// Move to the next section (`delta` 1) or the one before (-1), round
    /// the ends, on its first row.
    pub fn next_settings_section(&mut self, delta: isize) {
        let len = self.settings_sections().len() as isize;
        let current = self.view.settings_section as isize;
        self.view.settings_section = (current + delta).rem_euclid(len) as usize;
        self.view.settings_row = 0;
    }

    /// Enter on a row: a switch is flipped, a choice offers its choices on
    /// the current one, and text, a number, or a list opens a field holding
    /// the current value (a list's paths separated by commas).
    pub fn change_setting_under_cursor(&mut self) {
        let Some(row) = self.setting_under_cursor() else {
            return;
        };
        match row.definition.kind {
            Kind::Switch => {
                let on = match row.value {
                    Some(Value::Switch(on)) => on,
                    other => panic!("{} holds {other:?}, not a switch", row.key),
                };
                let flipped = if on { "off" } else { "on" };
                self.ask_or_say(&row.key, Some(flipped));
            }
            Kind::Choice(choices) => {
                let current = row.value.map(|value| value.to_string());
                let index = choices
                    .iter()
                    .position(|choice| Some(*choice) == current.as_deref())
                    .unwrap_or(0);
                self.show_popup(Popup::SettingChoice(row.key), index);
            }
            Kind::Text
            | Kind::Words
            | Kind::Number { .. }
            | Kind::KeyPress
            | Kind::Paths
            | Kind::Program => {
                let current = row.value.map(|value| value.to_string());
                self.view.setting = Input::with(current.as_deref().unwrap_or_default());
                self.view.setting_key = Some(row.key);
                self.view.setting_error = None;
                self.view.input_mode = InputMode::Setting;
            }
        }
    }

    /// `x` or Backspace on a row: unset it, back to its default.
    pub fn unset_setting_under_cursor(&mut self) {
        if let Some(row) = self.setting_under_cursor() {
            self.ask_or_say(&row.key, None);
        }
    }

    /// Enter in the field: ask for the typed value. A refusal stays in the
    /// field's place, the field open with what was typed.
    pub fn submit_setting(&mut self) {
        let Some(key) = self.view.setting_key.clone() else {
            return;
        };
        let typed = self.view.setting.value.clone();
        match self.ask(&key, Some(&typed)) {
            Ok(()) => self.cancel_setting(),
            Err(refusal) => self.view.setting_error = Some(refusal.to_string()),
        }
    }

    /// Esc in the field: give up on it.
    pub fn cancel_setting(&mut self) {
        self.view.setting = Input::default();
        self.view.setting_key = None;
        self.view.setting_error = None;
        if self.view.input_mode == InputMode::Setting {
            self.view.input_mode = InputMode::Normal;
        }
    }

    /// The choices of the setting the choice popup is open on.
    pub fn setting_choices(&self) -> &'static [&'static str] {
        let Popup::SettingChoice(key) = &self.view.popup else {
            return &[];
        };
        match crate::core::entity::definition(key).map(|d| d.kind) {
            Some(Kind::Choice(choices)) => choices,
            other => panic!("{key} offers no choices: {other:?}"),
        }
    }

    /// Enter in the choice popup: ask for the highlighted choice.
    pub(super) fn apply_setting_choice(&mut self) {
        let Some(choice) = self
            .popup_choice()
            .and_then(|i| self.setting_choices().get(i).copied())
        else {
            return;
        };
        if let Popup::SettingChoice(key) = self.take_popup() {
            self.ask_or_say(&key, Some(choice));
        }
    }

    /// Ask to change `key` to `value` (`None` unsets it), or show why not.
    fn ask_or_say(&mut self, key: &Key, value: Option<&str>) {
        if let Err(refusal) = self.ask(key, value) {
            self.set_error(refusal.to_string());
        }
    }

    /// Have the use case judge `value` for `key` against the settings last
    /// read, and send the change to be written. While another settings
    /// request is under way the change is held, and judged when its turn
    /// comes: a refusal then shows as an error.
    fn ask(&mut self, key: &Key, value: Option<&str>) -> Result<(), Refusal> {
        if self.settings_busy {
            self.settings_held.push_back(SettingsAsk::Change {
                key: key.clone(),
                value: value.map(str::to_string),
            });
            return Ok(());
        }
        let change = settings_usecase::change(&self.settings, &key.to_string(), value)?;
        self.send_settings(settings_usecase::Request::Write(change));
        Ok(())
    }

    /// Whether every settings request asked for has been answered: none is
    /// under way and none waits its turn. The main loop ends a session (a
    /// workspace switch, a quit) only then, so no change is dropped.
    pub fn settings_settled(&self) -> bool {
        !self.settings_busy && self.settings_held.is_empty()
    }

    fn send_settings(&mut self, request: settings_usecase::Request) {
        self.settings_busy = true;
        self.request(request);
    }

    /// A settings request was answered: do the first thing held since, and
    /// show the refusal of each held change that is refused on the way.
    pub(super) fn settings_answered(&mut self) {
        self.settings_busy = false;
        while let Some(held) = self.settings_held.pop_front() {
            match held {
                SettingsAsk::Read => {
                    return self.send_settings(settings_usecase::Request::Read);
                }
                SettingsAsk::Change { key, value } => {
                    match settings_usecase::change(
                        &self.settings,
                        &key.to_string(),
                        value.as_deref(),
                    ) {
                        Ok(change) => {
                            return self.send_settings(settings_usecase::Request::Write(change));
                        }
                        Err(refusal) => self.set_error(refusal.to_string()),
                    }
                }
            }
        }
    }
}
