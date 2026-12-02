//! Where the host's files live, and the lock that makes "one host per issue" true.
//!
//! Each issue has `<state>/agents/<ID>.sock` (the host's socket) and
//! `<state>/agents/<ID>.lock`. A host holds an exclusive advisory lock on
//! the lock file for as long as it runs. The lock is released when the file
//! closes, so a killed host frees it and its socket becomes stale.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use rustix::process::getuid;

use crate::core::entity::is_identifier;

/// The longest socket path the platform accepts, terminator included.
#[cfg(target_os = "macos")]
pub const SOCKET_PATH_MAX: usize = 104;
/// The longest socket path the platform accepts, terminator included.
#[cfg(not(target_os = "macos"))]
pub const SOCKET_PATH_MAX: usize = 108;

const SOCKET_EXT: &str = "sock";
const LOCK_EXT: &str = "lock";

/// The directory of host sockets and locks, `<state>/agents`.
pub struct Agents {
    dir: PathBuf,
}

impl Agents {
    /// Creates the directory `0700` when absent. Fails when it is there
    /// but not the user's own, or open to others: its sockets carry what
    /// is typed to the agents.
    pub fn open(state_dir: &Path) -> Result<Self> {
        let dir = state_dir.join("agents");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("creating {}", dir.display()))?;
        let metadata = fs::metadata(&dir).with_context(|| format!("reading {}", dir.display()))?;
        private(&dir, metadata.uid(), metadata.mode(), getuid().as_raw())?;
        Ok(Self { dir })
    }

    /// Refuses a name that is not an issue identifier, and a path over the socket limit.
    pub fn socket(&self, identifier: &str) -> Result<PathBuf> {
        let path = self.file(identifier, SOCKET_EXT)?;
        // The path plus its terminator must fit in `sockaddr_un.sun_path`.
        let length = path.as_os_str().len() + 1;
        if length > SOCKET_PATH_MAX {
            bail!(
                "{} is too long for a Unix socket ({length} bytes with its terminator, the limit is {SOCKET_PATH_MAX}); use a shorter state directory",
                path.display()
            );
        }
        Ok(path)
    }

    /// The path of the issue's lock file.
    pub fn lock(&self, identifier: &str) -> Result<PathBuf> {
        self.file(identifier, LOCK_EXT)
    }

    /// Take the issue's lock, or `None` when a host holds it.
    pub fn claim(&self, identifier: &str) -> Result<Option<Claim>> {
        let socket = self.socket(identifier)?;
        let lock = self.lock(identifier)?;
        let Some(file) = lock_current(&lock)? else {
            return Ok(None);
        };
        Ok(Some(Claim {
            _file: file,
            socket,
            lock,
        }))
    }

    /// The identifiers that have a socket file.
    pub fn sockets(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let entries =
            fs::read_dir(&self.dir).with_context(|| format!("reading {}", self.dir.display()))?;
        for entry in entries {
            let path = entry
                .with_context(|| format!("reading {}", self.dir.display()))?
                .path();
            if path.extension().is_none_or(|ext| ext != SOCKET_EXT) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if is_identifier(stem) {
                found.push(stem.to_owned());
            }
        }
        Ok(found)
    }

    /// Remove a socket and lock nobody holds. `false` when a host holds the lock.
    pub fn clear_if_dead(&self, identifier: &str) -> Result<bool> {
        let socket = self.socket(identifier)?;
        let lock = self.lock(identifier)?;
        let Some(file) = lock_current(&lock)? else {
            return Ok(false);
        };
        // The lock is ours until `file` closes, so no host can start meanwhile.
        remove_if_present(&socket)?;
        remove_if_present(&lock)?;
        drop(file);
        Ok(true)
    }

    fn file(&self, identifier: &str, extension: &str) -> Result<PathBuf> {
        if !is_identifier(identifier) {
            bail!("{identifier:?} is not an issue identifier");
        }
        Ok(self
            .dir
            .join(format!("{}.{extension}", identifier.to_ascii_uppercase())))
    }
}

/// Fails unless the directory `dir`, owned by `owner` with `mode`, is the
/// user `me`'s own and `0700`.
fn private(dir: &Path, owner: u32, mode: u32, me: u32) -> Result<()> {
    if owner != me {
        bail!(
            "{} belongs to user {owner}, not to you (user {me}): use a state directory of your own",
            dir.display()
        );
    }
    let permissions = mode & 0o777;
    if permissions != 0o700 {
        bail!(
            "{} has mode {permissions:04o}, not 0700: make it private with `chmod 700 {}`",
            dir.display(),
            dir.display()
        );
    }
    Ok(())
}

/// The held lock. Dropping it removes the socket and the lock file.
pub struct Claim {
    /// Holds the advisory lock; closing it releases the lock.
    _file: File,
    socket: PathBuf,
    lock: PathBuf,
}

impl Drop for Claim {
    fn drop(&mut self) {
        // Remove while the lock is still held; the file closes after this.
        for path in [&self.socket, &self.lock] {
            if let Err(error) = remove_if_present(path) {
                tracing::warn!("{error:#}");
            }
        }
    }
}

/// Most times `lock_current` reopens a lock file that was removed under it.
const LOCK_ATTEMPTS: usize = 16;

/// Open and lock the file at `path`. `None` when a host holds it. A lock on
/// a file that was removed meanwhile is on nothing anyone else opens, so it
/// is dropped and the path opened again.
fn lock_current(path: &Path) -> Result<Option<File>> {
    for _ in 0..LOCK_ATTEMPTS {
        let file = open_lock(path)?;
        if !try_lock(&file, path)? {
            return Ok(None);
        }
        if is_current(&file, path)? {
            return Ok(Some(file));
        }
    }
    bail!(
        "{} was removed and recreated {LOCK_ATTEMPTS} times while locking it",
        path.display()
    )
}

/// Whether `path` still names the file that `file` has open.
fn is_current(file: &File, path: &Path) -> Result<bool> {
    let held = file
        .metadata()
        .with_context(|| format!("reading {}", path.display()))?;
    match fs::metadata(path) {
        Ok(named) => Ok(named.dev() == held.dev() && named.ino() == held.ino()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

fn open_lock(path: &Path) -> Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))
}

/// `true` when taken, `false` when a host holds it.
#[expect(
    clippy::incompatible_msrv,
    reason = "`File::try_lock` needs Rust 1.89; this module builds only with `agent-terminal`, whose toolchain is newer than the default build's MSRV"
)]
fn try_lock(file: &File, path: &Path) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("locking {}", path.display()))
        }
    }
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::infra::agent_host::scratch::{Scratch, scratch};

    fn open(name: &str) -> (Agents, Scratch) {
        let state = scratch(name);
        (Agents::open(&state).unwrap(), state)
    }

    /// The agents directory is private to the user.
    #[test]
    fn the_agents_directory_is_private() {
        let state = scratch("private");
        Agents::open(&state).unwrap();
        let mode = std::fs::metadata(state.join("agents"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    /// An agents directory that others may enter is refused, with words
    /// that say how to make it private.
    #[test]
    fn an_agents_directory_open_to_others_is_refused() {
        let state = scratch("open-dir");
        let dir = state.join("agents");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = Agents::open(&state)
            .err()
            .expect("an open directory was used");
        let error = format!("{error:#}");
        assert!(error.contains("has mode 0755, not 0700"), "{error}");
        assert!(error.contains("chmod 700"), "{error}");
    }

    /// An agents directory that belongs to another user is refused. (A test
    /// cannot make a directory another user's, so this asks the check with
    /// the owner it would read.)
    #[test]
    fn an_agents_directory_of_another_user_is_refused() {
        let dir = Path::new("/shared/agents");
        let error = private(dir, 501, 0o40700, 502).unwrap_err().to_string();
        assert!(
            error.contains("belongs to user 501, not to you (user 502)"),
            "{error}"
        );
        private(dir, 502, 0o40700, 502).unwrap();
    }

    /// A name that is not an identifier is refused.
    #[test]
    fn a_name_that_is_not_an_identifier_is_refused() {
        let (agents, state) = open("refuse");
        assert!(agents.socket("../x").is_err());
        assert!(agents.lock("../x").is_err());
        assert!(agents.claim("../x").is_err());
        assert_eq!(std::fs::read_dir(state.join("agents")).unwrap().count(), 0);
    }

    /// A path too long for a socket is refused, with words that say so.
    #[test]
    fn a_path_too_long_for_a_socket_is_refused() {
        let state = scratch(&format!("long-{}", "x".repeat(100)));
        let agents = Agents::open(&state).unwrap();
        let err = agents.socket("ENG-1").unwrap_err();
        assert!(
            format!("{err:#}").contains("too long for a Unix socket"),
            "{err:#}"
        );
    }

    /// Identifiers are folded to upper case in the file names.
    #[test]
    fn the_file_names_use_the_upper_case_identifier() {
        let (agents, state) = open("fold");
        assert_eq!(
            agents.socket("eng-1").unwrap(),
            state.join("agents/ENG-1.sock")
        );
        assert_eq!(
            agents.lock("eng-1").unwrap(),
            state.join("agents/ENG-1.lock")
        );
    }

    /// One host per issue: the lock is held by one claim at a time.
    #[test]
    fn a_second_claim_on_an_issue_is_refused() {
        let (agents, _state) = open("second");
        let first = agents.claim("ENG-1").unwrap();
        assert!(first.is_some());
        assert!(agents.claim("ENG-1").unwrap().is_none());
        assert!(agents.claim("ENG-2").unwrap().is_some());
    }

    /// Dropping a claim frees the issue and removes its files.
    #[test]
    fn dropping_a_claim_frees_the_issue() {
        let (agents, _state) = open("drop");
        let claim = agents.claim("ENG-1").unwrap().unwrap();
        let socket = agents.socket("ENG-1").unwrap();
        std::fs::write(&socket, b"").unwrap();
        let lock = agents.lock("ENG-1").unwrap();
        assert!(lock.exists());
        drop(claim);
        assert!(!socket.exists());
        assert!(!lock.exists());
        assert!(agents.claim("ENG-1").unwrap().is_some());
    }

    /// A socket whose lock nobody holds is cleared.
    #[test]
    fn a_socket_nobody_holds_is_cleared() {
        let (agents, _state) = open("clear");
        let socket = agents.socket("ENG-1").unwrap();
        std::fs::write(&socket, b"").unwrap();
        assert!(agents.clear_if_dead("ENG-1").unwrap());
        assert!(!socket.exists());
        assert!(!agents.lock("ENG-1").unwrap().exists());
    }

    /// A socket whose lock a host holds is never cleared.
    #[test]
    fn a_socket_a_host_holds_is_never_cleared() {
        let (agents, _state) = open("held");
        let _claim = agents.claim("ENG-1").unwrap().unwrap();
        let socket = agents.socket("ENG-1").unwrap();
        std::fs::write(&socket, b"").unwrap();
        assert!(!agents.clear_if_dead("ENG-1").unwrap());
        assert!(socket.exists());
        assert!(agents.lock("ENG-1").unwrap().exists());
    }

    /// The identifiers that have a socket file are listed.
    #[test]
    fn sockets_lists_the_identifiers_with_a_socket() {
        let (agents, _state) = open("list");
        std::fs::write(agents.socket("ENG-2").unwrap(), b"").unwrap();
        std::fs::write(agents.socket("ENG-10").unwrap(), b"").unwrap();
        std::fs::write(agents.lock("ENG-3").unwrap(), b"").unwrap();
        let mut found = agents.sockets().unwrap();
        found.sort();
        assert_eq!(found, ["ENG-10", "ENG-2"]);
    }

    /// A lock taken on a file that was removed meanwhile does not count.
    #[test]
    fn a_lock_on_a_removed_file_does_not_count() {
        let state = scratch("removed");
        let path = state.join("ENG-1.lock");
        let stale = open_lock(&path).unwrap();
        assert!(is_current(&stale, &path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(!is_current(&stale, &path).unwrap());
        let fresh = open_lock(&path).unwrap();
        assert!(!is_current(&stale, &path).unwrap());
        assert!(is_current(&fresh, &path).unwrap());
    }
}
