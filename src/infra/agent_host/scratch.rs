//! Scratch directories for the agent host's tests.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Mutex;

/// Names of the scratch directories in use. Tests run in parallel in one
/// process, so two tests with the same name would share, and remove, one
/// directory.
static IN_USE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A scratch directory that removes itself, even when a test fails.
pub struct Scratch {
    dir: PathBuf,
    name: String,
}

impl std::ops::Deref for Scratch {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        IN_USE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.name);
    }
}

/// A short directory under `/tmp`, so socket paths fit the platform's limit.
/// Panics when another test holds the same name.
pub fn scratch(name: &str) -> Scratch {
    let fresh = IN_USE.lock().unwrap().insert(name.to_owned());
    assert!(fresh, "two tests use the scratch name {name:?}");
    let dir = PathBuf::from(format!("/tmp/lt-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Scratch {
        dir,
        name: name.to_owned(),
    }
}
