//! Text fields and the new-issue form.

use super::*;

/// A single-line text field with a cursor, used for search and comment input.
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub value: String,
    /// Cursor position as a byte offset into `value`.
    pub cursor: usize,
}

impl Input {
    /// A field holding `text`, the cursor at its end.
    pub fn with(text: &str) -> Self {
        Self {
            value: text.to_string(),
            cursor: text.len(),
        }
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    pub fn insert(&mut self, c: char) {
        self.value.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn backspace(&mut self) {
        if let Some(prev) = self.prev_boundary() {
            self.value.remove(prev);
            self.cursor = prev;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.value.len() {
            self.value.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        if let Some(prev) = self.prev_boundary() {
            self.cursor = prev;
        }
    }

    pub fn right(&mut self) {
        if let Some(next) = self.next_boundary() {
            self.cursor = next;
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.len();
    }

    /// Ctrl+U — delete everything before the cursor.
    pub fn kill_to_start(&mut self) {
        self.value.drain(..self.cursor);
        self.cursor = 0;
    }

    /// Ctrl+K — delete everything from the cursor onward.
    pub fn kill_to_end(&mut self) {
        self.value.truncate(self.cursor);
    }

    /// Ctrl+W — delete the whitespace-delimited word before the cursor.
    pub fn kill_word(&mut self) {
        let head = &self.value[..self.cursor];
        let trimmed = head.trim_end();
        let start = trimmed
            .rfind(char::is_whitespace)
            .map(|i| i + trimmed[i..].chars().next().map_or(1, char::len_utf8))
            .unwrap_or(0);
        self.value.drain(start..self.cursor);
        self.cursor = start;
    }

    fn prev_boundary(&self) -> Option<usize> {
        if self.cursor == 0 {
            return None;
        }
        self.value[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
    }

    fn next_boundary(&self) -> Option<usize> {
        self.value[self.cursor..]
            .chars()
            .next()
            .map(|c| self.cursor + c.len_utf8())
    }
}

/// Which field of the new-issue form has focus.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FormField {
    #[default]
    Title,
    Description,
    Priority,
}

impl FormField {
    pub(super) fn next(self) -> Self {
        match self {
            Self::Title => Self::Description,
            Self::Description => Self::Priority,
            Self::Priority => Self::Title,
        }
    }

    pub(super) fn prev(self) -> Self {
        match self {
            Self::Title => Self::Priority,
            Self::Description => Self::Title,
            Self::Priority => Self::Description,
        }
    }
}

/// Draft state for the issue-creation form.
#[derive(Debug, Default)]
pub struct NewIssueForm {
    pub title: Input,
    pub description: Input,
    pub priority: Priority,
    pub field: FormField,
}

/// Which part of the Build dialog has focus.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BuildField {
    #[default]
    Agent,
    Environment,
    Repository,
    Description,
}

impl BuildField {
    const ORDER: [Self; 4] = [
        Self::Agent,
        Self::Environment,
        Self::Repository,
        Self::Description,
    ];

    /// The next part, or the previous one, wrapping round.
    pub(super) fn step(self, forward: bool) -> Self {
        let at = Self::ORDER.iter().position(|f| *f == self).unwrap_or(0);
        let n = Self::ORDER.len();
        Self::ORDER[if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        }]
    }
}

/// The Build dialog: what `usecase::agent::prepare_build` offered, what is
/// chosen of it, and the first message as written.
#[derive(Debug, Clone)]
pub struct BuildForm {
    pub draft: crate::core::usecase::agent::BuildDraft,
    /// Into `draft.agents`; `None` while no agent is chosen.
    pub agent: Option<usize>,
    /// Into `draft.terminals`.
    pub terminal: usize,
    /// Into `draft.repositories`.
    pub repository: usize,
    pub description: Input,
    pub field: BuildField,
}

impl BuildForm {
    /// The dialog on `draft`, its defaults chosen.
    pub fn new(draft: crate::core::usecase::agent::BuildDraft) -> Self {
        let agent = draft
            .agent
            .as_ref()
            .and_then(|agent| draft.agents.iter().position(|a| a == agent));
        let terminal = draft
            .terminals
            .iter()
            .position(|t| *t == draft.terminal)
            .unwrap_or(0);
        let repository = draft
            .repositories
            .iter()
            .position(|r| *r == draft.repository)
            .unwrap_or(0);
        let mut description = Input::with(&draft.prompt);
        description.home();
        Self {
            agent,
            terminal,
            repository,
            description,
            field: BuildField::Agent,
            draft,
        }
    }

    /// Move the choice of the focused part by `delta`, wrapping round. The
    /// description has no choice to move.
    pub fn cycle(&mut self, delta: isize) {
        fn moved(at: usize, len: usize, delta: isize) -> usize {
            let len = len.max(1) as isize;
            (((at as isize + delta) % len + len) % len) as usize
        }
        match self.field {
            BuildField::Agent => {
                let len = self.draft.agents.len();
                self.agent = Some(match self.agent {
                    Some(at) => moved(at, len, delta),
                    None if delta < 0 => len.saturating_sub(1),
                    None => 0,
                });
            }
            BuildField::Environment => {
                self.terminal = moved(self.terminal, self.draft.terminals.len(), delta);
            }
            BuildField::Repository => {
                self.repository = moved(self.repository, self.draft.repositories.len(), delta);
            }
            BuildField::Description => {}
        }
    }

    /// What was chosen, each part left `None` where it is what the
    /// settings give, so the build decides as it would without the dialog.
    pub fn choice(&self) -> crate::core::entity::BuildChoice {
        let harness = self.agent.map(|at| self.draft.agents[at].clone());
        let terminal = self.draft.terminals[self.terminal];
        let repository = self.draft.repositories[self.repository].clone();
        crate::core::entity::BuildChoice {
            harness: harness.filter(|h| Some(h) != self.draft.agent.as_ref()),
            terminal: (terminal != self.draft.terminal).then_some(terminal),
            repository: (repository != self.draft.repository).then_some(repository),
            prompt: (self.description.value != self.draft.prompt)
                .then(|| self.description.value.clone()),
        }
    }
}
