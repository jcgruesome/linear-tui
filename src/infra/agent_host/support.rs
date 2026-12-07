//! Stub hosts on real PTYs, for the tests of the host and of whatever
//! lists, watches, or shows hosts. A stub is `sh -c script`.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream as StdStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use ghostty_vt::render::{CellIterator, RowIterator};
use ghostty_vt::{RenderState, Terminal};

use super::EMULATOR;
use super::client::{self, Attached};
use super::host::{HostConfig, Seen, serve};
use super::protocol::{ClientHello, Frame, HostHello, PROTOCOL, Purpose};
pub(crate) use super::scratch::{Scratch, scratch};
use crate::core::entity::HostStart;

/// How long any one wait in these tests may take before it fails.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

/// The terminal's viewport as text, one line per row, through the render
/// state, as a pane would read it.
pub(crate) fn screen(term: &Terminal) -> String {
    let mut state = RenderState::new().unwrap();
    let mut rows = RowIterator::new().unwrap();
    let mut cells = CellIterator::new().unwrap();
    let snapshot = state.update(term).unwrap();
    let mut lines = Vec::new();
    let mut row_iter = rows.update(&snapshot).unwrap();
    while let Some(row) = row_iter.next() {
        let mut line = String::new();
        let mut cell_iter = cells.update(row).unwrap();
        while let Some(cell) = cell_iter.next() {
            let before = line.len();
            cell.graphemes_utf8(&mut line).unwrap();
            if line.len() == before {
                line.push(' ');
            }
        }
        lines.push(line.trim_end().to_owned());
    }
    lines.join("\n")
}

/// Feed `bytes` to `term` and throw away what it would answer: only the
/// host answers the agent.
pub(crate) fn feed(term: &mut Terminal, bytes: &[u8]) {
    term.vt_write(bytes);
    term.events().for_each(drop);
}

/// A host running on a thread of its own. Dropping it stops the host and
/// its agent, whether the test passed or not.
pub(crate) struct Running {
    pub(crate) socket: PathBuf,
    thread: Option<JoinHandle<Result<()>>>,
    /// The scratch directory; a host started beside another uses the other's.
    pub(crate) scratch: PathBuf,
    /// Shared with every host started beside this one: the directory is
    /// removed when the last of them is dropped, after its host has stopped,
    /// so they may be dropped in any order.
    owner: Arc<Scratch>,
    /// What the host lets a test see.
    seen: Arc<Seen>,
}

impl Running {
    /// How many inputs the host has taken from its clients.
    pub(crate) fn inputs(&self) -> usize {
        self.seen.inputs.load(Ordering::SeqCst)
    }

    /// Wait until the host has taken `count` inputs from its clients, or
    /// fail at the deadline.
    pub(crate) async fn until_inputs(&self, count: usize) {
        until_count(&self.seen.inputs, count, "inputs taken").await;
    }

    /// Wait until `count` attachers wait for a copyable screen, or fail at
    /// the deadline.
    pub(crate) async fn until_waiting(&self, count: usize) {
        until_count(&self.seen.waiting, count, "attachers waiting").await;
    }

    /// Wait until `count` clients are registered, or fail at the deadline.
    pub(crate) async fn until_clients(&self, count: usize) {
        until_count(&self.seen.clients, count, "clients registered").await;
    }

    /// The state directory the host serves in.
    pub(crate) fn state_dir(&self) -> PathBuf {
        self.scratch.join("state")
    }

    /// Wait for `serve` to return, and give its result.
    pub(crate) fn finish(&mut self) -> Result<()> {
        let thread = self.thread.take().expect("the host is still running");
        let deadline = Instant::now() + PATIENCE;
        while !thread.is_finished() {
            assert!(
                Instant::now() < deadline,
                "the host did not return within {PATIENCE:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        thread.join().expect("the host thread panicked")
    }

    /// Let a host started by `stuck_in_a_long_sequence` end its sequence (it
    /// then prints `ended`).
    pub(crate) fn release(&self) {
        std::fs::write(self.scratch.join("go"), b"").unwrap();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        // Blocking on purpose: a drop cannot await. Ask the host to stop,
        // then wait for it to close the connection.
        if let Ok(mut stream) = StdStream::connect(&self.socket) {
            let hello = Frame::ClientHello(ClientHello {
                protocol: PROTOCOL,
                emulator: EMULATOR.into(),
                purpose: Purpose::Ask,
            });
            let mut bytes = hello.encode();
            bytes.extend(Frame::Stop.encode());
            // A host that has already closed its end makes the socket option
            // fail (EINVAL on macOS): that is the connection closing, which
            // is what the read below waits for, so there is nothing to wait
            // for. The loop after this waits for the host thread itself.
            if stream.write_all(&bytes).is_ok() && stream.set_read_timeout(Some(PATIENCE)).is_ok() {
                let mut sink = Vec::new();
                let _ = stream.read_to_end(&mut sink);
            }
        }
        let deadline = Instant::now() + PATIENCE;
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !thread.is_finished() && !std::thread::panicking() {
            panic!("the host did not stop within {PATIENCE:?}");
        }
    }
}

/// The config of a host on `sh -c script` for ENG-42, in `scratch`.
pub(crate) fn config_for(scratch: &Path, script: &str) -> HostConfig {
    config_on(scratch, "ENG-42", script)
}

fn config_on(scratch: &Path, identifier: &str, script: &str) -> HostConfig {
    let start = HostStart {
        identifier: identifier.into(),
        cwd: scratch.to_path_buf(),
        command: vec!["sh".into(), "-c".into(), script.into()],
        organization: Some("acme".into()),
    };
    let mut config = HostConfig::new(scratch.join("state"), start);
    config.linger = Duration::from_secs(30);
    config.kill_after = Duration::from_secs(2);
    // These hosts share the test process: it keeps its own signals.
    config.own_signals = false;
    config
}

/// Start a host on a `sh -c script` stub (issue ENG-42, organisation
/// `acme`) and wait until it is ready.
pub(crate) fn start(name: &str, script: &str) -> Running {
    start_with(name, script, |_| {})
}

pub(crate) fn start_with(name: &str, script: &str, tweak: impl FnOnce(&mut HostConfig)) -> Running {
    let owner = scratch(name);
    let mut config = config_for(&owner, script);
    tweak(&mut config);
    launch(config, Arc::new(owner))
}

/// A second host, on `identifier`, in the state directory of `first`.
pub(crate) fn start_beside(first: &Running, identifier: &str, script: &str) -> Running {
    let config = config_on(&first.scratch, identifier, script);
    launch(config, Arc::clone(&first.owner))
}

/// Serve `config` on a thread, and wait until the host is ready.
fn launch(config: HostConfig, owner: Arc<Scratch>) -> Running {
    let socket = config
        .state_dir
        .join(format!("agents/{}.sock", config.start.identifier));
    let seen = Arc::clone(&config.seen);
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        serve(config, move |ready| {
            tx.send(ready).unwrap();
        })
    });
    let mut running = Running {
        socket,
        thread: Some(thread),
        scratch: owner.to_path_buf(),
        owner,
        seen,
    };
    match rx.recv_timeout(PATIENCE) {
        Ok(Ok(())) => running,
        Ok(Err(reason)) => {
            let result = running.finish();
            panic!("the host did not start: {reason} ({result:?})")
        }
        Err(error) => panic!("the host did not say it was ready: {error}"),
    }
}

/// Ask until `done` holds for the answer, or fail at the deadline.
pub(crate) async fn ask_until(
    socket: &Path,
    what: &str,
    done: impl Fn(&HostHello) -> bool,
) -> HostHello {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let hello = client::ask(socket, PATIENCE).await.unwrap();
        if done(&hello) {
            return hello;
        }
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within {PATIENCE:?}; the host says {hello:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The length of the unfinished clipboard write the mid-sequence stubs print.
pub(crate) const LONG: usize = super::host::CONTINUATION_MAX + 4096;

/// A host whose agent prints the start of a clipboard write (OSC 52) longer
/// than the continuation, then waits for a file named `go` (`release`)
/// before ending it and setting the title to `done`, then prints `ended`.
/// Gives the host, the client that has seen the whole unfinished sequence
/// (so the host is inside it), and the frames that client was sent after its
/// snapshot.
pub(crate) async fn stuck_watched(name: &str) -> (Running, Attached, Vec<Frame>) {
    let script = format!(
        "read x; printf '\\033]52;c;'; head -c {LONG} /dev/zero | tr '\\0' q; \
         while [ ! -e go ]; do sleep 0.05; done; printf '\\007\\033]2;done\\007ended'; cat"
    );
    let host = start(name, &script);
    let mut attached = client::attach(&host.socket, PATIENCE, 100, 30, None, None)
        .await
        .unwrap();
    attached.send(&Frame::Input(b"\n".to_vec())).await.unwrap();
    let deadline = Instant::now() + PATIENCE;
    let mut seen = 0;
    let mut frames = Vec::new();
    while seen < LONG {
        let left = deadline.saturating_duration_since(Instant::now());
        let frame = tokio::time::timeout(left, attached.next())
            .await
            .expect("the long sequence did not arrive")
            .unwrap();
        if let Frame::Output(bytes) = &frame {
            seen += bytes.iter().filter(|b| **b == b'q').count();
        }
        frames.push(frame);
    }
    (host, attached, frames)
}

/// [`stuck_watched`], without keeping the client: the host stays inside the
/// sequence, so an attach waits.
pub(crate) async fn stuck_in_a_long_sequence(name: &str) -> Running {
    stuck_watched(name).await.0
}

/// Wait until `seen` holds `count`, or fail at the deadline.
async fn until_count(seen: &AtomicUsize, count: usize, what: &str) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let now = seen.load(Ordering::SeqCst);
        if now == count {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "not {count} {what} within {PATIENCE:?}, but {now}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
