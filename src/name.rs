//! The names linear-tui goes by while it runs, in one place: the folders it
//! keeps its config and state in. A rename of the app changes this file, and
//! the test at its foot says what each name is today.
//!
//! Plain constants, with no I/O and no other module of the crate, so every
//! layer may read them, the core included.

/// The qualifier, organisation and application given to the `directories`
/// crate for the config and state folders, and the name of any folder or
/// file named after the app.
pub const QUALIFIER: &str = "";
pub const ORGANIZATION: &str = "";
pub const APPLICATION: &str = "linear-tui";

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name, as it is today. A rename changes these on purpose.
    #[test]
    fn the_names_are_those_of_today() {
        assert_eq!(QUALIFIER, "");
        assert_eq!(ORGANIZATION, "");
        assert_eq!(APPLICATION, "linear-tui");
    }
}
