//! Listing the hosts in the background, so the main loop never waits on a
//! socket.

use std::path::PathBuf;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::spawn::{ASK_LIMIT, list_in};
use crate::core::entity::Hosted;

/// How often the hosts are listed when nobody asks.
pub const EVERY: Duration = Duration::from_secs(10);

/// What a listing says: the hosts, or why they could not be listed.
type Answer = Result<Vec<Hosted>, String>;

/// Lists the hosts in the background and holds the latest answer that
/// changed.
#[derive(Debug)]
pub struct HostWatch {
    latest: Arc<Mutex<Option<Answer>>>,
    ask: mpsc::Sender<()>,
    /// How many listings have completed, each counted once its answer is
    /// held, so a test can wait for one instead of guessing how long it takes.
    #[cfg(test)]
    listings: Arc<AtomicUsize>,
}

impl HostWatch {
    /// List the hosts under `state_dir` now, every [`EVERY`], and when asked.
    /// Stops when dropped.
    pub fn start(state_dir: PathBuf) -> Self {
        Self::start_every(state_dir, EVERY)
    }

    fn start_every(state_dir: PathBuf, every: Duration) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let (ask, asked) = mpsc::channel();
        let shared = Arc::clone(&latest);
        #[cfg(test)]
        let listings = Arc::new(AtomicUsize::new(0));
        #[cfg(test)]
        let counted = Arc::clone(&listings);
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime for listing hosts");
            let mut last: Option<Answer> = None;
            loop {
                let answer = runtime
                    .block_on(list_in(&state_dir, ASK_LIMIT))
                    .map_err(|error| format!("{error:#}"));
                if last.as_ref() != Some(&answer) {
                    *shared.lock().expect("hosts lock") = Some(answer.clone());
                    last = Some(answer);
                }
                #[cfg(test)]
                counted.fetch_add(1, Ordering::SeqCst);
                // A host answers for itself as soon as it serves, so an ask
                // lists again at once.
                match asked.recv_timeout(every) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                // Every ask waiting now is answered by the one listing that
                // follows: a listing can take seconds when a host is silent,
                // and asks that queued meanwhile would each cost another.
                loop {
                    match asked.try_recv() {
                        Ok(()) => {}
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
            }
        });
        Self {
            latest,
            ask,
            #[cfg(test)]
            listings,
        }
    }

    /// The answer, when it changed since the last look.
    pub fn poll(&mut self) -> Option<Answer> {
        self.latest.lock().expect("hosts lock").take()
    }

    /// List again at once: an agent was started or stopped.
    pub fn ask(&self) {
        // The thread ends only when this is dropped, unless it panicked.
        self.ask
            .send(())
            .expect("the host watcher's thread has stopped, so nothing lists the hosts");
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::core::entity::AgentStatus;
    use crate::infra::agent_host::support::{PATIENCE, scratch, start, start_beside};

    /// The next answer, or a failure at the deadline.
    fn next(watch: &mut HostWatch, what: &str) -> Answer {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(answer) = watch.poll() {
                return answer;
            }
            assert!(
                Instant::now() < deadline,
                "{what} did not arrive within {PATIENCE:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The watcher lists the hosts when it starts.
    #[test]
    fn the_watcher_lists_hosts_at_start() {
        let running = start("watch-a", "cat");
        let mut watch = HostWatch::start(running.state_dir());
        let list = next(&mut watch, "the first answer").unwrap();
        assert_eq!(list[0].identifier, "ENG-42");
        assert_ne!(list[0].status, AgentStatus::Done);
    }

    /// Asking lists again without waiting for the ten seconds.
    #[test]
    fn asking_lists_again_at_once() {
        let running = start("watch-b", "cat");
        let mut watch = HostWatch::start_every(running.state_dir(), Duration::from_secs(3600));
        assert_eq!(next(&mut watch, "the first answer").unwrap().len(), 1);
        let _second = start_beside(&running, "ENG-51", "cat");
        watch.ask();
        let deadline = Instant::now() + PATIENCE;
        loop {
            let list = next(&mut watch, "an answer with two hosts").unwrap();
            if list.len() == 2 {
                break;
            }
            assert!(Instant::now() < deadline, "still {} hosts", list.len());
        }
    }

    /// An answer that has not changed is told once.
    #[test]
    fn an_unchanged_answer_is_told_once() {
        let running = start("watch-c", "cat");
        let mut watch = HostWatch::start(running.state_dir());
        next(&mut watch, "the first answer").unwrap();
        watch.ask();
        let deadline = Instant::now() + PATIENCE;
        while watch.listings.load(Ordering::SeqCst) < 2 {
            assert!(
                Instant::now() < deadline,
                "the second listing did not complete within {PATIENCE:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(watch.poll(), None);
    }

    /// Wait until at least `count` listings have completed, or fail.
    fn listed(watch: &HostWatch, count: usize) -> usize {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let done = watch.listings.load(Ordering::SeqCst);
            if done >= count {
                return done;
            }
            assert!(
                Instant::now() < deadline,
                "listing {count} did not complete within {PATIENCE:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Asks that pile up while the watcher lists, or before it wakes, cost
    /// one listing between them, not one each.
    #[test]
    fn asks_that_pile_up_cost_one_listing() {
        let running = start("watch-e", "cat");
        let mut watch = HostWatch::start_every(running.state_dir(), Duration::from_secs(3600));
        next(&mut watch, "the first answer").unwrap();
        let before = listed(&watch, 1);
        for _ in 0..20 {
            watch.ask();
        }
        listed(&watch, before + 1);
        std::thread::sleep(Duration::from_millis(500));
        let after = watch.listings.load(Ordering::SeqCst);
        assert!(
            after - before <= 2,
            "20 asks cost {} listings",
            after - before
        );
    }

    /// A state directory that cannot be read is told, with the reason.
    #[test]
    fn a_state_directory_that_cannot_be_read_is_told_with_the_reason() {
        let dir = scratch("watch-d");
        let not_a_directory = dir.join("file");
        std::fs::write(&not_a_directory, b"").unwrap();
        let mut watch = HostWatch::start(not_a_directory);
        let reason = next(&mut watch, "the answer").unwrap_err();
        assert!(!reason.is_empty());
    }
}
