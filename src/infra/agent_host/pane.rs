//! The pane engine: one thread per open pane that attaches to an agent's
//! host, mirrors its terminal, and publishes what it shows as plain data.
//!
//! The emulator's handles are `!Send`, so the mirror, its reader and its key
//! and wheel encoders are made on the engine's thread and die there. The
//! connection (`Attached`) never leaves that thread either. Only
//! [`PaneCommand`]s, [`PaneEvent`]s and [`PaneScreen`]s cross to the UI
//! thread, which never waits on a host.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use ghostty_vt::terminal::Mode;
use ghostty_vt::{Terminal, snapshot};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use super::client::{self, Attached};
use super::files::Agents;
use super::host::{MAX_COLS, MAX_ROWS};
use super::keys::KeyEncoder;
use super::mouse::WheelEncoder;
use super::protocol::{Frame, Rgb};
use crate::core::entity::{PaneCommand, PaneEvent, PaneScreen};
use crate::core::usecase::agent::{Scrolled, Scrolling, scroll};

use self::hold::Hold;
use self::paste::encode_paste;
pub use self::reader::Reader;
use self::reader::{keep_the_hosts_scrollback, modes, unreadable};

/// Given to `client::attach`: over the host's 2 seconds (`ATTACH_WAIT`), so
/// a host that holds its screen back answers, with its screen or its
/// refusal, before the client gives up.
pub const ATTACH_LIMIT: Duration = Duration::from_secs(3);
/// How long a frame drawn inside a synchronized-output hold is kept back.
pub const HOLD_LIMIT: Duration = Duration::from_millis(150);
/// How long the host is given to take each frame of a paste under way when
/// the pane closes: a paste is never cut after its start marker while the
/// host takes it, and a host that takes nothing for this long has the
/// connection closed instead, so the close still ends the engine.
pub const CLOSE_GRACE: Duration = Duration::from_secs(1);
/// The shortest time between two published screens.
const PUBLISH_EVERY: Duration = Duration::from_millis(4);
/// The most frames one batch takes before the screen is looked at.
const BATCH: usize = 64;
/// What a pane whose engine ended without saying why is told.
const STOPPED: &str = "the pane's engine stopped";

/// The newest screen not yet taken by the UI.
type Slot = Arc<Mutex<Option<PaneScreen>>>;

/// A size a host takes: `1..=MAX_COLS` by `1..=MAX_ROWS`.
fn clamp(cols: u16, rows: u16) -> (u16, u16) {
    (cols.clamp(1, MAX_COLS), rows.clamp(1, MAX_ROWS))
}

/// The open pane's engine, from the outside. `Send`. Dropping it sends `Close`:
/// the connection closes, the thread ends, the agent runs on.
pub struct Pane {
    commands: UnboundedSender<PaneCommand>,
    /// Set by `Close`, and dropped with the pane: it reaches the engine even
    /// while a send to the host is held back, which the commands, taken in
    /// order, would wait behind.
    closed: watch::Sender<bool>,
    events: mpsc::Receiver<PaneEvent>,
    screen: Slot,
    /// Whether `Exited` or `Lost` was told: after either, an engine that
    /// ends is no news.
    ended: bool,
    /// The text of every `Prompt` sent and not yet answered, oldest first:
    /// each is answered once, by the engine (`PromptPasted`,
    /// `PromptNotPasted`), or by the pane when the engine ends or the pane
    /// closes first, so notes on their way are never lost.
    unanswered: VecDeque<String>,
    /// Whether the engine's thread has ended, as `poll` saw it.
    #[cfg(test)]
    engine_gone: bool,
    /// See `Engine::pastes_begun`.
    #[cfg(test)]
    pastes_begun: Arc<std::sync::atomic::AtomicUsize>,
}

impl Pane {
    /// Start attaching to the host of `identifier` at `cols` by `rows`, and return
    /// at once. The outcome is an event: `Opened`, or `Lost` with the reason.
    pub fn open(
        state_dir: &Path,
        identifier: &str,
        cols: u16,
        rows: u16,
        fg: Option<Rgb>,
        bg: Option<Rgb>,
    ) -> Pane {
        Self::open_holding(
            state_dir,
            identifier,
            cols,
            rows,
            fg,
            bg,
            HOLD_LIMIT,
            CLOSE_GRACE,
        )
    }

    /// [`Pane::open`] with no colours, a hold limit of `hold_limit` and a
    /// close's grace of `close_grace`.
    #[cfg(test)]
    fn open_with(
        state_dir: &Path,
        identifier: &str,
        cols: u16,
        rows: u16,
        hold_limit: Duration,
        close_grace: Duration,
    ) -> Pane {
        Self::open_holding(
            state_dir,
            identifier,
            cols,
            rows,
            None,
            None,
            hold_limit,
            close_grace,
        )
    }

    /// [`Pane::open`], with a frame inside a hold kept back for up to
    /// `hold_limit`, and a paste under way when the pane closes given
    /// `close_grace` for the host to take each frame.
    #[allow(clippy::too_many_arguments, reason = "the limits are the tests' own")]
    fn open_holding(
        state_dir: &Path,
        identifier: &str,
        cols: u16,
        rows: u16,
        fg: Option<Rgb>,
        bg: Option<Rgb>,
        hold_limit: Duration,
        close_grace: Duration,
    ) -> Pane {
        let (cols, rows) = clamp(cols, rows);
        let (commands, commands_rx) = unbounded_channel();
        let (closed, closed_rx) = watch::channel(false);
        let (events_tx, events) = mpsc::channel();
        let screen: Slot = Arc::new(Mutex::new(None));
        let start = Start {
            state_dir: state_dir.to_path_buf(),
            identifier: identifier.to_owned(),
            cols,
            rows,
            fg,
            bg,
            hold_limit,
            close_grace,
        };
        #[cfg(test)]
        let pastes_begun = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let engine = Engine {
            events: events_tx.clone(),
            slot: Arc::clone(&screen),
            #[cfg(test)]
            pastes_begun: Arc::clone(&pastes_begun),
        };
        let spawned = std::thread::Builder::new()
            .name(format!("pane {identifier}"))
            .spawn(move || engine.run(start, commands_rx, closed_rx));
        if let Err(error) = spawned {
            // The receiver is right here: this send cannot fail.
            let _ = events_tx.send(PaneEvent::Lost(format!(
                "the pane's engine could not start: {error}"
            )));
        }
        drop(events_tx);
        Pane {
            commands,
            closed,
            events,
            screen,
            ended: false,
            unanswered: VecDeque::new(),
            #[cfg(test)]
            engine_gone: false,
            #[cfg(test)]
            pastes_begun,
        }
    }

    /// Never waits. `Close` ends the engine whatever it is doing, a send the
    /// host holds back included, but for the rest of a paste under way,
    /// which the host is given `CLOSE_GRACE` per frame to take.
    pub fn send(&mut self, command: PaneCommand) {
        match &command {
            PaneCommand::Close => {
                self.closed.send_replace(true);
            }
            PaneCommand::Prompt(text) => self.unanswered.push_back(text.clone()),
            _ => {}
        }
        // An engine that has ended takes no command; `poll` tells why, and
        // answers a prompt it took none of.
        let _ = self.commands.send(command);
    }

    /// Close the pane. Never waits: the engine ends on its own, but first
    /// finishes a paste under way (see [`CLOSE_GRACE`]), so a prompt is
    /// answered truthfully later, by [`Pane::closing_answers`].
    pub fn close(&mut self) {
        self.send(PaneCommand::Close);
    }

    /// For a closed pane: the answers to its prompts told since the last
    /// call, and whether every prompt is now answered, after which the pane
    /// can be dropped. A prompt the engine wrote whole before it ended is
    /// answered pasted; one it never wrote, given back once the engine has
    /// ended. Never waits.
    pub fn closing_answers(&mut self) -> (Vec<PaneEvent>, bool) {
        let answers = self
            .poll()
            .into_iter()
            .filter(|event| {
                matches!(
                    event,
                    PaneEvent::PromptPasted | PaneEvent::PromptNotPasted(_)
                )
            })
            .collect();
        (answers, self.unanswered.is_empty())
    }

    /// Every prompt not yet answered, given back.
    fn give_back_unanswered(&mut self) -> Vec<PaneEvent> {
        self.unanswered
            .drain(..)
            .map(PaneEvent::PromptNotPasted)
            .collect()
    }

    /// What happened since the last call, in order, then the newest screen if there is one. Never waits.
    pub fn poll(&mut self) -> Vec<PaneEvent> {
        // The screen is taken before the events are read: every event the
        // engine sent before it published this screen is then in the channel,
        // so nothing it said first comes after the screen.
        let screen = self
            .screen
            .lock()
            // The slot holds a whole screen or none, whatever panicked.
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let mut events = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    if matches!(event, PaneEvent::Exited | PaneEvent::Lost(_)) {
                        self.ended = true;
                    }
                    if matches!(
                        event,
                        PaneEvent::PromptPasted | PaneEvent::PromptNotPasted(_)
                    ) {
                        self.unanswered.pop_front();
                    }
                    // A loss is the engine's last word: what it did not
                    // answer by then, it never will.
                    let lost = matches!(event, PaneEvent::Lost(_));
                    events.push(event);
                    if lost {
                        events.extend(self.give_back_unanswered());
                    }
                }
                Err(TryRecvError::Empty) => break,
                // A panic on the engine's thread must not leave a pane that
                // looks alive and takes keys.
                Err(TryRecvError::Disconnected) => {
                    #[cfg(test)]
                    {
                        self.engine_gone = true;
                    }
                    if !self.ended {
                        self.ended = true;
                        events.push(PaneEvent::Lost(STOPPED.to_owned()));
                    }
                    // Quiet or not, an engine gone answers nothing more.
                    events.extend(self.give_back_unanswered());
                    break;
                }
            }
        }
        events.extend(screen.map(PaneEvent::Screen));
        events
    }

    /// A pane whose engine has already stopped without a word.
    #[cfg(test)]
    fn stopped() -> Pane {
        let (commands, _) = unbounded_channel();
        let (closed, _) = watch::channel(false);
        let (_, events) = mpsc::channel();
        Pane {
            commands,
            closed,
            events,
            screen: Arc::new(Mutex::new(None)),
            ended: false,
            unanswered: VecDeque::new(),
            #[cfg(test)]
            engine_gone: false,
            #[cfg(test)]
            pastes_begun: Arc::default(),
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // An engine that has ended needs no telling. Dropping the senders
        // would end it too; `Close` says so.
        self.send(PaneCommand::Close);
    }
}

/// What the engine attaches to.
struct Start {
    state_dir: PathBuf,
    identifier: String,
    cols: u16,
    rows: u16,
    fg: Option<Rgb>,
    bg: Option<Rgb>,
    hold_limit: Duration,
    close_grace: Duration,
}

/// The engine's ends of the pane: what it tells, and where it puts screens.
struct Engine {
    events: mpsc::Sender<PaneEvent>,
    slot: Slot,
    /// How many pastes have had their first frame handed to the
    /// connection: a test closes the pane once one is under way.
    #[cfg(test)]
    pastes_begun: Arc<std::sync::atomic::AtomicUsize>,
}

impl Engine {
    /// The thread's body: attach, mirror, and tell how it ended.
    fn run(
        self,
        start: Start,
        commands: UnboundedReceiver<PaneCommand>,
        closed: watch::Receiver<bool>,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("starting the pane's runtime");
        let outcome = match runtime {
            Ok(runtime) => runtime.block_on(self.attach_and_mirror(start, commands, closed)),
            Err(error) => Err(error),
        };
        if let Err(error) = outcome {
            self.tell(PaneEvent::Lost(format!("{error:#}")));
        }
    }

    fn tell(&self, event: PaneEvent) {
        // The pane was dropped, and with it the command channel, which ends
        // this thread at its next turn: nobody is left to tell.
        let _ = self.events.send(event);
    }

    /// `Ok` when the pane closed, or when the host's linger ended after the
    /// agent's exit; an error, with its words, for whatever else ended it.
    async fn attach_and_mirror(
        &self,
        start: Start,
        mut commands: UnboundedReceiver<PaneCommand>,
        close: watch::Receiver<bool>,
    ) -> Result<()> {
        let socket = Agents::open(&start.state_dir)?.socket(&start.identifier)?;
        let attach = client::attach(
            &socket,
            ATTACH_LIMIT,
            start.cols,
            start.rows,
            start.fg,
            start.bg,
        );
        let attached = tokio::select! {
            attached = attach => attached?,
            // Dropping the attach closes its connection: the host forgets it.
            () = closed(&mut commands) => return Ok(()),
        };
        let mut mirror = Mirror::new(self, attached, close, start.hold_limit, start.close_grace)?;
        mirror.serve(&mut commands).await
    }
}

/// Wait for the pane to close. Any other command before the attach is
/// dropped: the app sends none then.
async fn closed(commands: &mut UnboundedReceiver<PaneCommand>) {
    loop {
        match commands.recv().await {
            None | Some(PaneCommand::Close) => return,
            Some(
                PaneCommand::Key(_)
                | PaneCommand::Paste(_)
                | PaneCommand::Resize { .. }
                | PaneCommand::Page { .. }
                | PaneCommand::Wheel { .. }
                | PaneCommand::Prompt(_),
            ) => {}
        }
    }
}

/// How a send to the host ended.
enum Sent {
    Done,
    /// The pane closed first: the engine ends.
    Closed,
    Failed(anyhow::Error),
}

/// Why the screen published last is not the terminal's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stale {
    /// Kept back by a hold, until `Hold::deadline`.
    Held,
    /// Kept back by the pace, until `PUBLISH_EVERY` after the last publish.
    Paced,
}

/// The host's terminal, mirrored, and what is owed to the pane.
struct Mirror<'e> {
    engine: &'e Engine,
    attached: Attached,
    closed: watch::Receiver<bool>,
    term: Terminal,
    reader: Reader,
    keys: KeyEncoder,
    wheel: WheelEncoder,
    hold: Hold,
    stale: Option<Stale>,
    last_publish: Option<Instant>,
    exited: bool,
    /// See [`CLOSE_GRACE`].
    close_grace: Duration,
    /// Something was sent to the agent while its alternate screen was
    /// active: the primary screen's view goes to the bottom once it is back.
    bottom_owed: bool,
}

impl<'e> Mirror<'e> {
    /// Decode the snapshot, tell `Opened`, the title and the state, then the
    /// first screen (through the hold: an attach inside one starts its clock).
    fn new(
        engine: &'e Engine,
        attached: Attached,
        closed: watch::Receiver<bool>,
        hold_limit: Duration,
        close_grace: Duration,
    ) -> Result<Self> {
        let mut term = snapshot::Decoder::from_slice(&attached.snapshot)
            .decode()
            .map_err(unreadable)?;
        keep_the_hosts_scrollback(&mut term)?;
        // Only the host answers the agent.
        term.events().for_each(drop);
        let reader = Reader::new()?;
        let keys = KeyEncoder::new().map_err(|error| unreadable(format!("{error:#}")))?;
        let wheel = WheelEncoder::new().map_err(|error| unreadable(format!("{error:#}")))?;
        // The mirror's own size: the host's hello may predate its resize.
        let cols = term.cols().map_err(unreadable)?;
        let rows = term.rows().map_err(unreadable)?;
        engine.tell(PaneEvent::Opened { cols, rows });
        engine.tell(PaneEvent::Title(attached.hello.title.clone()));
        engine.tell(PaneEvent::Status(attached.hello.status));
        let mut mirror = Self {
            engine,
            attached,
            closed,
            term,
            reader,
            keys,
            wheel,
            hold: Hold::new(hold_limit),
            stale: None,
            last_publish: None,
            exited: false,
            close_grace,
            bottom_owed: false,
        };
        mirror.settle(Instant::now())?;
        Ok(mirror)
    }

    async fn serve(&mut self, commands: &mut UnboundedReceiver<PaneCommand>) -> Result<()> {
        loop {
            let wake = self.wake();
            tokio::select! {
                frame = self.attached.next() => {
                    if let Some(end) = self.batch(frame).await? {
                        return self.end(end);
                    }
                }
                command = commands.recv() => match command {
                    None | Some(PaneCommand::Close) => return Ok(()),
                    Some(PaneCommand::Key(key)) => {
                        if self.exited {
                            continue;
                        }
                        let bytes = match self.keys.encode(&self.term, &key) {
                            Ok(bytes) => bytes,
                            // This key is dropped and nothing is sent: a key
                            // no terminal has (an F key outside 1..=25) says
                            // nothing about the connection or the mirror.
                            Err(error) => {
                                tracing::warn!("a key for the agent was dropped: {error:#}");
                                continue;
                            }
                        };
                        if !bytes.is_empty() {
                            self.back_to_the_bottom(Instant::now())?;
                            match self.send(&Frame::Input(bytes)).await {
                                Sent::Done => {}
                                Sent::Closed => return Ok(()),
                                Sent::Failed(error) => return self.end(error),
                            }
                        }
                    }
                    Some(PaneCommand::Paste(text)) => {
                        if self.exited {
                            continue;
                        }
                        let bracketed = self.term.mode(Mode::BRACKETED_PASTE).map_err(unreadable)?;
                        let bytes = encode_paste(text, bracketed)?;
                        self.back_to_the_bottom(Instant::now())?;
                        match self.send_paste(&bytes).await {
                            Sent::Done => {}
                            Sent::Closed => return Ok(()),
                            Sent::Failed(error) => return self.end(error),
                        }
                    }
                    Some(PaneCommand::Resize { cols, rows }) => {
                        let (cols, rows) = clamp(cols, rows);
                        // The mirror is resized when the host's `Size` comes
                        // back, never before.
                        match self.send(&Frame::Resize { cols, rows }).await {
                            Sent::Done => {}
                            Sent::Closed => return Ok(()),
                            Sent::Failed(error) => return self.end(error),
                        }
                    }
                    // Taken after the exit too: the mirror lingers with the
                    // host, and its last words can be read back.
                    Some(PaneCommand::Page { up }) => {
                        let rows = self.term.rows().map_err(unreadable)?;
                        let modes = modes(&self.term).map_err(unreadable)?;
                        self.apply_scroll(scroll(Scrolling::Page { up }, modes, self.exited, rows))?;
                    }
                    // Taken after the exit too, when it scrolls the mirror;
                    // an agent that has exited is sent nothing.
                    Some(PaneCommand::Wheel { up, col, row }) => {
                        let rows = self.term.rows().map_err(unreadable)?;
                        let modes = modes(&self.term).map_err(unreadable)?;
                        match scroll(Scrolling::Wheel { up }, modes, self.exited, rows) {
                            Scrolled::ToAgent => {
                                let bytes = self
                                    .wheel
                                    .encode(&self.term, up, col, row)
                                    .map_err(|error| unreadable(format!("{error:#}")))?;
                                if !bytes.is_empty() {
                                    self.back_to_the_bottom(Instant::now())?;
                                    match self.send(&Frame::Input(bytes)).await {
                                        Sent::Done => {}
                                        Sent::Closed => return Ok(()),
                                        Sent::Failed(error) => return self.end(error),
                                    }
                                }
                            }
                            other => self.apply_scroll(other)?,
                        }
                    }
                    // Pasted only whole: the app chose to paste from the
                    // last screen's modes, which the agent may have changed
                    // since. Given back rather than typed line by line,
                    // which would submit each line.
                    Some(PaneCommand::Prompt(text)) => {
                        let bracketed = self.term.mode(Mode::BRACKETED_PASTE).map_err(unreadable)?;
                        if self.exited || !bracketed {
                            self.engine.tell(PaneEvent::PromptNotPasted(text));
                            continue;
                        }
                        let bytes = encode_paste(text, true)?;
                        self.back_to_the_bottom(Instant::now())?;
                        // Answered only once written whole; any other end
                        // leaves the pane to give the text back.
                        match self.send_paste(&bytes).await {
                            Sent::Done => self.engine.tell(PaneEvent::PromptPasted),
                            Sent::Closed => return Ok(()),
                            Sent::Failed(error) => return self.end(error),
                        }
                    }
                },
                () = sleep_until(wake) => self.on_wake(Instant::now())?,
            }
        }
    }

    /// Send `frame` to the host, unless the pane closes first. A host holds a
    /// send back on purpose while its agent reads no input, for as long as
    /// that lasts, so a send has no limit of its own; only `Close`, or the
    /// pane dropped, ends one early, and the connection with it.
    async fn send(&mut self, frame: &Frame) -> Sent {
        tokio::select! {
            sent = self.attached.send(frame) => match sent {
                Ok(()) => Sent::Done,
                Err(error) => Sent::Failed(error),
            },
            // An error is the pane dropped: closed all the same.
            _ = self.closed.wait_for(|closed| *closed) => Sent::Closed,
        }
    }

    /// The connection failed or closed with `error`. After the exit, a
    /// closed connection is the end of the host's linger: the thread returns
    /// quietly, with the last screen published. Before it, the pane is lost.
    fn end(&mut self, error: anyhow::Error) -> Result<()> {
        if !self.exited {
            return Err(error);
        }
        if self.stale.is_some() {
            self.publish(Instant::now())?;
        }
        Ok(())
    }

    /// Apply `first` and the frames already readable after it, up to
    /// [`BATCH`], without waiting; then decide whether to publish. Gives the
    /// error that ended the connection, if one did.
    async fn batch(&mut self, first: Result<Frame>) -> Result<Option<anyhow::Error>> {
        let mut next = first;
        let mut taken = 1;
        let end = loop {
            match next {
                Ok(frame) => self.apply(frame)?,
                Err(error) => break Some(error),
            }
            if taken == BATCH {
                break None;
            }
            next = tokio::select! {
                biased;
                frame = self.attached.next() => frame,
                () = std::future::ready(()) => break None,
            };
            taken += 1;
        };
        // `PtyWrite`: only the host answers the agent. `ClipboardWrite`,
        // `Bell` and `DesktopNotification`: not passed to the outer terminal
        // in the first version. The title and the hold come from the host's
        // frames and the terminal's mode.
        self.term.events().for_each(drop);
        self.pay_the_bottom()?;
        self.settle(Instant::now())?;
        Ok(end)
    }

    fn apply(&mut self, frame: Frame) -> Result<()> {
        match frame {
            Frame::Output(bytes) => self.term.vt_write(&bytes),
            // Asked for by this pane or another attacher: the app learns it
            // either way, so it knows the size the agent draws for.
            Frame::Size { cols, rows } => {
                self.term.resize(cols, rows, 0, 0).map_err(unreadable)?;
                self.engine.tell(PaneEvent::Resized { cols, rows });
            }
            Frame::Title(title) => self.engine.tell(PaneEvent::Title(title)),
            Frame::State(status) => self.engine.tell(PaneEvent::Status(status)),
            Frame::Exited => {
                self.exited = true;
                self.engine.tell(PaneEvent::Exited);
            }
            // `Attached::next` lets no other frame through.
            other => bail!("the host sent {} after the snapshot", other.name()),
        }
        Ok(())
    }

    /// After a batch: publish now, or say why not.
    fn settle(&mut self, now: Instant) -> Result<()> {
        let held = self.term.mode(Mode::SYNC_OUTPUT).map_err(unreadable)?;
        if self.hold.after_batch(held, now) {
            self.show(now)
        } else {
            self.stale = Some(Stale::Held);
            Ok(())
        }
    }

    /// Publish, unless the last publish was under [`PUBLISH_EVERY`] ago: a
    /// read copies every cell, and a screen the UI never takes is work
    /// thrown away. A lone key's echo is never delayed: nothing was
    /// published just before it.
    fn show(&mut self, now: Instant) -> Result<()> {
        if self
            .last_publish
            .is_some_and(|last| now.duration_since(last) < PUBLISH_EVERY)
        {
            self.stale = Some(Stale::Paced);
            return Ok(());
        }
        self.publish(now)
    }

    /// Read the mirror into the slot, replacing any screen not yet taken.
    fn publish(&mut self, now: Instant) -> Result<()> {
        let screen = self.reader.read(&self.term)?;
        *self
            .engine
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(screen);
        self.last_publish = Some(now);
        self.stale = None;
        Ok(())
    }

    /// When the screen kept back is due, chosen by why it waits: a held
    /// screen at the hold's deadline, a paced one at `PUBLISH_EVERY` after
    /// the last publish. Not the earlier of the two: a held screen whose
    /// pace time has passed would then be shown inside the hold.
    fn wake(&self) -> Option<Instant> {
        match self.stale? {
            Stale::Held => self.hold.deadline(),
            Stale::Paced => self.last_publish.map(|last| last + PUBLISH_EVERY),
        }
    }

    fn on_wake(&mut self, now: Instant) -> Result<()> {
        match self.stale {
            // The hold's deadline: shown anyway, whatever the terminal has.
            Some(Stale::Held) => {
                if self.hold.after_batch(true, now) {
                    self.show(now)?;
                }
                Ok(())
            }
            Some(Stale::Paced) => self.show(now),
            None => Ok(()),
        }
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

mod hold;
mod paste;
mod reader;
mod scroll;
#[cfg(test)]
mod tests;
