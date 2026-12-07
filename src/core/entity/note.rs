//! Notes the user writes for a coding agent while reading. Not Linear data:
//! they live in linear-tui until sent.

/// The issue a note is about.
#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    pub identifier: String,
    pub title: String,
}

/// One note, and what it is about.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// The issue it is about, or `None` for the view as a whole.
    pub about: Option<Subject>,
    pub body: String,
}

/// The notes written and not yet sent, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notes(Vec<Note>);

impl Notes {
    /// How many notes wait to be sent.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The notes, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Note> {
        self.0.iter()
    }

    /// The notes about the issue `identifier` (in any case), oldest first.
    pub fn about(&self, identifier: &str) -> impl Iterator<Item = &Note> {
        self.0.iter().filter(move |note| is_about(note, identifier))
    }

    /// Drop the oldest `count` notes about the issue `identifier`, leaving
    /// every other note in its place.
    pub fn remove_first_about(&mut self, identifier: &str, count: usize) {
        let mut left = count;
        self.0.retain(|note| {
            if left > 0 && is_about(note, identifier) {
                left -= 1;
                false
            } else {
                true
            }
        });
    }

    /// Put `earlier` back in front, in their order: notes taken out before
    /// any of these were written.
    pub fn put_back(&mut self, earlier: Notes) {
        let later = std::mem::replace(&mut self.0, earlier.0);
        self.0.extend(later);
    }

    pub fn push(&mut self, note: Note) {
        self.0.push(note);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

fn is_about(note: &Note, identifier: &str) -> bool {
    note.about
        .as_ref()
        .is_some_and(|subject| subject.identifier.eq_ignore_ascii_case(identifier))
}
