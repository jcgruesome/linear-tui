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

use anyhow::{Context, Result, anyhow, bail, ensure};
use ghostty_vt::render::{CellIteration, CellIterator, RowIterator};
use ghostty_vt::screen::{CellContentTag, CellWide, Screen};
use ghostty_vt::style::{StyleColor, Underline};
use ghostty_vt::terminal::{Mode, ScrollViewport};
use ghostty_vt::{RenderState, Terminal, paste, snapshot};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use super::SCROLLBACK;
use super::client::{self, Attached};
use super::files::Agents;
use super::host::{MAX_COLS, MAX_ROWS};
use super::keys::KeyEncoder;
use super::mouse::WheelEncoder;
use super::protocol::{Frame, MAX_FRAME, Rgb};
use crate::core::entity::{
    PaneCell, PaneColor, PaneCommand, PaneEvent, PaneModes, PaneScreen, PaneWide,
};
use crate::core::usecase::agent::{Scrolled, Scrolling, scroll};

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

/// Reads a terminal's viewport as plain data.
pub struct Reader {
    state: RenderState,
    rows: RowIterator,
    cells: CellIterator,
}

impl Reader {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: RenderState::new().map_err(unreadable)?,
            rows: RowIterator::new().map_err(unreadable)?,
            cells: CellIterator::new().map_err(unreadable)?,
        })
    }

    /// Every cell of `term`'s viewport, and its cursor.
    pub fn read(&mut self, term: &Terminal) -> Result<PaneScreen> {
        self.read_viewport(term)
            .map_err(|error| unreadable(format!("{error:#}")))
    }

    fn read_viewport(&mut self, term: &Terminal) -> Result<PaneScreen> {
        let snapshot = self.state.update(term)?;
        let cols = snapshot.cols()?;
        let rows = snapshot.rows()?;
        let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
        let mut rows_read: u16 = 0;
        let mut row_iter = self.rows.update(&snapshot)?;
        while let Some(row) = row_iter.next() {
            let mut cell_iter = self.cells.update(row)?;
            let mut cols_read: u16 = 0;
            while let Some(cell) = cell_iter.next() {
                cells.push(read_cell(cell)?);
                cols_read += 1;
            }
            ensure!(
                cols_read == cols,
                "row {rows_read} has {cols_read} cells, not {cols}"
            );
            rows_read += 1;
        }
        ensure!(
            rows_read == rows,
            "the viewport has {rows_read} rows, not {rows}"
        );
        let cursor = snapshot.cursor()?;
        let cursor = cursor
            .viewport
            .filter(|_| cursor.visible)
            .map(|at| (at.x, at.y));
        snapshot.clean()?;
        Ok(PaneScreen {
            cols,
            rows,
            cells,
            cursor,
            modes: modes(term)?,
            scrolled_back: scrolled_back(term)?,
        })
    }
}

/// The modes of `term` that route a paste and the wheel.
fn modes(term: &Terminal) -> Result<PaneModes> {
    Ok(PaneModes {
        bracketed_paste: term.mode(Mode::BRACKETED_PASTE)?,
        mouse_tracking: term.is_mouse_tracking()?,
        mouse_x10_only: term.mode(Mode::X10_MOUSE)?
            && !term.mode(Mode::NORMAL_MOUSE)?
            && !term.mode(Mode::BUTTON_MOUSE)?
            && !term.mode(Mode::ANY_MOUSE)?,
        mouse_pixels: term.mode(Mode::SGR_PIXELS_MOUSE)?,
        alternate_screen: term.active_screen()? == Screen::Alternate,
    })
}

/// How many rows `term`'s view is above the bottom of its scrollback: 0
/// when live. The scrollbar "may be expensive", so it is read only when the
/// view is not live.
fn scrolled_back(term: &Terminal) -> Result<usize> {
    if term.is_viewport_active()? {
        return Ok(0);
    }
    let bar = term.scrollbar()?;
    let back = bar.total.saturating_sub(bar.offset).saturating_sub(bar.len);
    Ok(usize::try_from(back)?)
}

/// A mirror keeps as much scrollback as its host, whatever the snapshot it
/// was decoded from carried.
fn keep_the_hosts_scrollback(term: &mut Terminal) -> Result<()> {
    term.set_scrollback_max_bytes(Some(SCROLLBACK))
        .map_err(unreadable)?;
    Ok(())
}

/// One cell, with its colours as the program set them: never through
/// `CellIteration::fg_color` or `bg_color`, which flatten the palette to RGB.
fn read_cell(cell: &CellIteration<'_>) -> Result<PaneCell> {
    let raw = cell.raw_cell()?;
    let mut text = String::new();
    let wide = match raw.wide()? {
        CellWide::Wide => PaneWide::Wide,
        // The column a wide cell fills: no text of its own.
        CellWide::SpacerTail => PaneWide::Spacer,
        CellWide::Narrow | CellWide::SpacerHead => PaneWide::Narrow,
    };
    if wide != PaneWide::Spacer {
        cell.graphemes_utf8(&mut text)?;
    }
    let style = cell.style()?;
    let bg = match raw.content_tag()? {
        CellContentTag::BgColorPalette => PaneColor::Indexed(raw.bg_color_palette()?.0),
        CellContentTag::BgColorRgb => {
            let rgb = raw.bg_color_rgb()?;
            PaneColor::Rgb(rgb.r, rgb.g, rgb.b)
        }
        CellContentTag::Codepoint | CellContentTag::CodepointGrapheme => color(style.bg_color),
    };
    Ok(PaneCell {
        text,
        fg: color(style.fg_color),
        bg,
        wide,
        bold: style.bold,
        italic: style.italic,
        faint: style.faint,
        underline: style.underline != Underline::None,
        strikethrough: style.strikethrough,
        inverse: style.inverse,
        concealed: style.invisible,
    })
}

fn color(color: StyleColor) -> PaneColor {
    match color {
        StyleColor::None => PaneColor::Default,
        StyleColor::Palette(index) => PaneColor::Indexed(index.0),
        StyleColor::Rgb(rgb) => PaneColor::Rgb(rgb.r, rgb.g, rgb.b),
    }
}

/// A ghostty call that failed, as the pane is told it.
fn unreadable(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("the agent's screen could not be read: {error}")
}

/// The most bytes one `Input` frame carries: the protocol's limit on a
/// frame, less its tag.
const INPUT_MAX: usize = MAX_FRAME - 1;

/// The bracketed paste markers' length, start and end together.
const PASTE_MARKERS: usize = 12;

/// `text` as a terminal sends a paste: between the bracketed paste markers
/// when the agent asked for them, its line breaks as Enter when it did not,
/// and its unsafe control bytes as spaces either way.
fn encode_paste(text: String, bracketed: bool) -> Result<Vec<u8>> {
    let pasted = text.into_bytes();
    // `paste::encode` rewrites the data it is given, so every try gets its
    // own copy of what was pasted.
    let mut buf = vec![0; pasted.len() + PASTE_MARKERS];
    let mut data = pasted.clone();
    let len = match paste::encode(&mut data, bracketed, &mut buf) {
        Ok(len) => len,
        Err(ghostty_vt::Error::OutOfSpace { required }) => {
            buf.resize(required, 0);
            let mut data = pasted;
            paste::encode(&mut data, bracketed, &mut buf).map_err(unpastable)?
        }
        Err(error) => return Err(unpastable(error)),
    };
    buf.truncate(len);
    Ok(buf)
}

/// A paste that could not be encoded, as the pane is told it.
fn unpastable(error: ghostty_vt::Error) -> anyhow::Error {
    anyhow!("a paste for the agent could not be encoded: {error}")
}

/// `bytes` as `Input` frames, in order, none carrying more than `max`.
fn input_frames(bytes: &[u8], max: usize) -> impl Iterator<Item = Frame> + '_ {
    bytes.chunks(max).map(|piece| Frame::Input(piece.to_vec()))
}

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

    /// Move the mirror's view as `scrolled` says, and show it. Only a move
    /// of the view: nothing reaches the host.
    fn apply_scroll(&mut self, scrolled: Scrolled) -> Result<()> {
        match scrolled {
            Scrolled::Scrollback(rows) => {
                self.term.scroll_viewport(ScrollViewport::Delta(rows));
                self.show(Instant::now())
            }
            Scrolled::Nothing => Ok(()),
            // The wheel is encoded for the agent by its own arm; a page key
            // never goes to the agent.
            Scrolled::ToAgent => bail!("only the wheel goes to the agent"),
        }
    }

    /// Before anything is sent to the agent: a view scrolled back returns to
    /// the bottom, so what the agent does with it is seen. On the alternate
    /// screen, which has no scrollback, the primary screen's view is owed
    /// the same once the agent is back on it ([`Mirror::pay_the_bottom`]).
    fn back_to_the_bottom(&mut self, now: Instant) -> Result<()> {
        if self.term.active_screen().map_err(unreadable)? == Screen::Alternate {
            self.bottom_owed = true;
            return Ok(());
        }
        if self.term.is_viewport_active().map_err(unreadable)? {
            return Ok(());
        }
        self.term.scroll_viewport(ScrollViewport::Bottom);
        self.show(now)
    }

    /// After a batch: the primary screen back, a view owed the bottom goes
    /// there, before the screen is published.
    fn pay_the_bottom(&mut self) -> Result<()> {
        if !self.bottom_owed || self.term.active_screen().map_err(unreadable)? == Screen::Alternate
        {
            return Ok(());
        }
        self.bottom_owed = false;
        if !self.term.is_viewport_active().map_err(unreadable)? {
            self.term.scroll_viewport(ScrollViewport::Bottom);
        }
        Ok(())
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

    /// Send `bytes` as one paste: its frames in order, never cut after its
    /// start marker while the host takes it. A close before the first byte
    /// is handed over sends nothing. A close after it is honoured once the
    /// paste is written whole, or once the host takes nothing of a frame for
    /// the close's grace, when the connection is closed instead: the host
    /// then sees the connection end, never a live one left inside a paste.
    async fn send_paste(&mut self, bytes: &[u8]) -> Sent {
        if *self.closed.borrow() {
            return Sent::Closed;
        }
        #[cfg(test)]
        self.engine
            .pastes_begun
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        for frame in input_frames(bytes, INPUT_MAX) {
            let grace = self.close_grace;
            let send = self.attached.send(&frame);
            tokio::pin!(send);
            let sent = tokio::select! {
                biased;
                sent = &mut send => Some(sent),
                // An error is the pane dropped: closed all the same.
                _ = self.closed.wait_for(|closed| *closed) => None,
            };
            let sent = match sent {
                Some(sent) => sent,
                None => match tokio::time::timeout(grace, send).await {
                    Ok(sent) => sent,
                    Err(_) => return Sent::Closed,
                },
            };
            if let Err(error) = sent {
                return Sent::Failed(error);
            }
        }
        Sent::Done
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

/// Synchronized output (mode 2026): the agent asks for its frame to be held
/// back until it is drawn whole. The terminal never ends a hold itself and
/// has no clock, so the engine keeps the limit, without touching the
/// mirror's modes (it stays the host's twin).
///
/// The clock starts at the first batch held back and nothing pushes it back.
/// An agent that ends one hold and begins the next inside one batch (the
/// engine takes up to 64 frames in a batch) is held at the end of every
/// batch; were the clock
/// started again each time, the pane would show nothing for as long as the
/// agent kept printing. While the agent stays held, a picture is forced
/// every `limit` ([`HOLD_LIMIT`]), not on every batch. A snapshot carries the mode, so
/// an attach in the middle of a hold starts the clock then.
#[derive(Debug)]
struct Hold {
    limit: Duration,
    since: Option<Instant>,
}

impl Hold {
    fn new(limit: Duration) -> Self {
        Self { limit, since: None }
    }

    /// After a batch, or when the deadline comes: `held` says the terminal is held now
    /// (`term.mode(Mode::SYNC_OUTPUT)`). Whether to publish now.
    fn after_batch(&mut self, held: bool, now: Instant) -> bool {
        if !held {
            self.since = None;
            return true;
        }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) < self.limit {
            return false;
        }
        self.since = Some(now); // shown anyway: the next forced picture is `limit` away
        true
    }

    /// When a frame held back must be shown anyway.
    fn deadline(&self) -> Option<Instant> {
        self.since.map(|since| since + self.limit)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use ghostty_vt::terminal::{Event as TermEvent, Mode, Options, ScrollViewport};
    use ghostty_vt::{Terminal, snapshot};

    use super::*;
    use crate::core::entity::{
        AgentStatus, PaneCell, PaneColor, PaneCommand, PaneEvent, PaneKey, PaneKeyCode, PaneScreen,
        PaneWide,
    };
    use crate::infra::agent_host::SCROLLBACK;
    use crate::infra::agent_host::client;
    use crate::infra::agent_host::host::ATTACH_WAIT;
    use crate::infra::agent_host::support::{
        PATIENCE, Running, ask_until, scratch, start, stuck_in_a_long_sequence,
    };

    fn terminal() -> Terminal {
        sized(80, 24)
    }

    fn sized(cols: u16, rows: u16) -> Terminal {
        Terminal::new(Options {
            cols,
            rows,
            max_scrollback: SCROLLBACK,
        })
        .unwrap()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Settled before the engine was built: the hold is mode 2026, it is
    /// told as an event, and a snapshot carries it.
    #[test]
    fn a_hold_reads_as_mode_2026_and_is_told_as_an_event() {
        let mut term = terminal();
        term.vt_write(b"\x1b[?2026h");
        assert!(term.mode(Mode::SYNC_OUTPUT).unwrap());
        assert!(
            term.events()
                .any(|event| event == TermEvent::RenderHold(true))
        );
        let twin = snapshot::Decoder::from_slice(&snapshot::encode(&term).unwrap())
            .decode()
            .unwrap();
        assert!(twin.mode(Mode::SYNC_OUTPUT).unwrap()); // an attach inside a hold sees it
        term.vt_write(b"\x1b[?2026l");
        assert!(!term.mode(Mode::SYNC_OUTPUT).unwrap());
    }

    // The hold.

    /// A frame drawn inside a hold is kept back until the limit.
    #[test]
    fn a_held_frame_is_kept_back() {
        let t = Instant::now();
        let mut hold = Hold::new(HOLD_LIMIT);
        assert!(!hold.after_batch(true, t));
        assert_eq!(hold.deadline(), Some(t + ms(150)));
    }

    /// A frame held for 150 ms is shown anyway.
    #[test]
    fn a_frame_held_150_ms_is_shown() {
        let t = Instant::now();
        let mut hold = Hold::new(HOLD_LIMIT);
        assert!(!hold.after_batch(true, t));
        assert!(hold.after_batch(true, t + ms(150)));
    }

    /// The end of a hold shows the frame at once, and leaves no deadline.
    #[test]
    fn ending_the_hold_shows_the_frame_at_once() {
        let t = Instant::now();
        let mut hold = Hold::new(HOLD_LIMIT);
        assert!(!hold.after_batch(true, t));
        assert!(hold.after_batch(false, t + ms(10)));
        assert_eq!(hold.deadline(), None);
    }

    /// A hold that goes on batch after batch keeps the limit of its first.
    #[test]
    fn a_hold_that_goes_on_does_not_push_the_limit_back() {
        let t = Instant::now();
        let mut hold = Hold::new(HOLD_LIMIT);
        for later in [0, 50, 100] {
            assert!(!hold.after_batch(true, t + ms(later)));
            assert_eq!(hold.deadline(), Some(t + ms(150)));
        }
    }

    /// A picture forced at the limit starts the next 150 ms.
    #[test]
    fn a_picture_forced_at_the_limit_starts_the_next_150_ms() {
        let t = Instant::now();
        let mut hold = Hold::new(HOLD_LIMIT);
        assert!(!hold.after_batch(true, t));
        assert!(hold.after_batch(true, t + ms(150)));
        assert!(!hold.after_batch(true, t + ms(160)));
        assert_eq!(hold.deadline(), Some(t + ms(300)));
    }

    /// A hold that begins after a frame was shown has a clock of its own.
    #[test]
    fn a_new_hold_after_a_shown_frame_starts_its_own_clock() {
        let t = Instant::now();
        let mut hold = Hold::new(HOLD_LIMIT);
        assert!(hold.after_batch(false, t));
        assert!(!hold.after_batch(true, t + ms(200)));
        assert_eq!(hold.deadline(), Some(t + ms(350)));
    }

    // The reader.

    /// What a terminal of `cols` by `rows` shows once fed `bytes`.
    fn read(cols: u16, rows: u16, bytes: &[u8]) -> PaneScreen {
        let mut term = sized(cols, rows);
        term.vt_write(bytes);
        Reader::new().unwrap().read(&term).unwrap()
    }

    fn cell(screen: &PaneScreen, x: u16, y: u16) -> &PaneCell {
        screen.cell(x, y).expect("the cell is on the screen")
    }

    /// Palette, default and RGB colours stay apart, as the program set them.
    #[test]
    fn palette_default_and_rgb_colours_are_kept_apart() {
        let screen = read(80, 24, b"\x1b[31mA\x1b[38;5;200mB\x1b[38;2;1;2;3mC\x1b[0mD");
        let fg: Vec<PaneColor> = (0..4).map(|x| cell(&screen, x, 0).fg).collect();
        assert_eq!(
            fg,
            [
                PaneColor::Indexed(1),
                PaneColor::Indexed(200),
                PaneColor::Rgb(1, 2, 3),
                PaneColor::Default
            ]
        );
        let screen = read(80, 24, b"\x1b[41mA\x1b[48;5;200mB\x1b[48;2;1;2;3mC");
        let bg: Vec<PaneColor> = (0..3).map(|x| cell(&screen, x, 0).bg).collect();
        assert_eq!(
            bg,
            [
                PaneColor::Indexed(1),
                PaneColor::Indexed(200),
                PaneColor::Rgb(1, 2, 3)
            ]
        );
    }

    /// A cell with no text but a background, as an erase leaves it, keeps it.
    #[test]
    fn a_cell_with_only_a_background_keeps_it() {
        let screen = read(80, 24, b"\x1b[44m\x1b[K");
        assert_eq!(cell(&screen, 5, 0).text, "");
        assert_eq!(cell(&screen, 5, 0).bg, PaneColor::Indexed(4));
        let screen = read(80, 24, b"\x1b[48;2;9;8;7m\x1b[K");
        assert_eq!(cell(&screen, 5, 0).bg, PaneColor::Rgb(9, 8, 7));
    }

    /// Bold, faint, italic, underline, inverse and strikethrough are read.
    #[test]
    fn attributes_are_read() {
        let screen = read(80, 24, b"\x1b[1;2;3;4;7;9mX");
        let x = cell(&screen, 0, 0);
        assert_eq!(x.text, "X");
        assert!(x.bold && x.faint && x.italic && x.underline && x.inverse && x.strikethrough);
    }

    /// A wide character is one cell with the text and a spacer after it.
    #[test]
    fn a_wide_character_is_a_cell_and_a_spacer() {
        let screen = read(80, 24, "中a".as_bytes());
        let row: Vec<(PaneWide, &str)> = (0..3)
            .map(|x| (cell(&screen, x, 0).wide, cell(&screen, x, 0).text.as_str()))
            .collect();
        assert_eq!(
            row,
            [
                (PaneWide::Wide, "中"),
                (PaneWide::Spacer, ""),
                (PaneWide::Narrow, "a")
            ]
        );
    }

    /// A wide character with one column left in its row goes to the next.
    #[test]
    fn a_wide_character_that_does_not_fit_the_row_wraps() {
        let screen = read(4, 3, "abc中".as_bytes());
        assert_eq!(cell(&screen, 3, 0).wide, PaneWide::Narrow);
        assert_eq!(cell(&screen, 3, 0).text, "");
        assert_eq!(cell(&screen, 0, 1).wide, PaneWide::Wide);
    }

    /// Every row has a cell for every column, printed or not.
    #[test]
    fn every_row_has_every_column() {
        let screen = read(7, 3, b"");
        assert_eq!((screen.cols, screen.rows), (7, 3));
        assert_eq!(screen.cells.len(), 21);
    }

    /// Text concealed (SGR 8) is read as concealed, and text after the
    /// conceal is lifted (SGR 28) is not.
    #[test]
    fn concealed_text_is_read_as_concealed() {
        let screen = read(80, 24, b"\x1b[8mA\x1b[28mB");
        assert!(cell(&screen, 0, 0).concealed);
        assert!(!cell(&screen, 1, 0).concealed);
    }

    /// The cursor is where the program left it, and none when it hid it.
    #[test]
    fn the_cursor_is_where_the_program_left_it() {
        let mut term = terminal();
        let mut reader = Reader::new().unwrap();
        term.vt_write(b"ab");
        assert_eq!(reader.read(&term).unwrap().cursor, Some((2, 0)));
        term.vt_write(b"\x1b[?25l");
        assert_eq!(reader.read(&term).unwrap().cursor, None);
    }

    // Reading back: what the binding leaves open, settled first.

    /// A terminal of `cols` by `rows` that printed `line 0` to `line 49`.
    fn printed_50(cols: u16, rows: u16) -> Terminal {
        let mut term = sized(cols, rows);
        for n in 0..50 {
            term.vt_write(format!("line {n}\r\n").as_bytes());
        }
        term
    }

    /// Settled before the engine scrolled: a mirror decoded from the host's
    /// snapshot has the host's scrollback, so a pane opened after the agent
    /// printed can read it back.
    #[test]
    fn a_decoded_mirror_has_the_hosts_scrollback() {
        let host = printed_50(20, 5);
        let mirror = snapshot::Decoder::from_slice(&snapshot::encode(&host).unwrap())
            .decode()
            .unwrap();
        assert_eq!(
            mirror.scrollback_rows().unwrap(),
            host.scrollback_rows().unwrap()
        );
        assert!(mirror.scrollback_rows().unwrap() > 0);
    }

    /// Settled before the engine scrolled: a view scrolled back stays where
    /// it is while the agent prints, and only grows further from the bottom.
    #[test]
    fn the_viewport_stays_put_while_the_agent_prints() {
        let mut term = printed_50(20, 5);
        let mut reader = Reader::new().unwrap();
        term.scroll_viewport(ScrollViewport::Delta(-10));
        let before = reader.read(&term).unwrap();
        term.vt_write(b"more\r\nmore\r\n");
        let after = reader.read(&term).unwrap();
        assert_eq!(text(&before), text(&after));
        assert_eq!(after.scrolled_back, before.scrolled_back + 2);
    }

    /// A screen says how many rows its view is above the bottom.
    #[test]
    fn a_screen_says_how_far_back_it_is() {
        let mut term = printed_50(20, 5);
        let mut reader = Reader::new().unwrap();
        term.scroll_viewport(ScrollViewport::Delta(-10));
        assert_eq!(reader.read(&term).unwrap().scrolled_back, 10);
        term.scroll_viewport(ScrollViewport::Bottom);
        assert_eq!(reader.read(&term).unwrap().scrolled_back, 0);
    }

    /// A screen carries the modes that route a paste and the wheel.
    #[test]
    fn a_screen_carries_the_modes_that_route_a_paste_and_the_wheel() {
        let mut term = terminal();
        let mut reader = Reader::new().unwrap();
        term.vt_write(b"\x1b[?2004h\x1b[?1000h\x1b[?1049h");
        assert_eq!(
            reader.read(&term).unwrap().modes,
            PaneModes {
                bracketed_paste: true,
                mouse_tracking: true,
                alternate_screen: true,
                ..PaneModes::default()
            }
        );
        term.vt_write(b"\x1b[?2004l\x1b[?1000l\x1b[?1049l");
        assert_eq!(reader.read(&term).unwrap().modes, PaneModes::default());
    }

    /// A screen says when the agent tracks the mouse only in X10's mode 9,
    /// which reports no wheel, and not once a mode that does is on.
    #[test]
    fn a_screen_says_when_the_mouse_is_tracked_only_in_x10_mode() {
        let mut term = terminal();
        let mut reader = Reader::new().unwrap();
        term.vt_write(b"\x1b[?9h");
        let modes = reader.read(&term).unwrap().modes;
        assert!(modes.mouse_tracking && modes.mouse_x10_only, "{modes:?}");
        term.vt_write(b"\x1b[?1000h");
        assert!(!reader.read(&term).unwrap().modes.mouse_x10_only);
    }

    /// A mirror keeps as much scrollback as its host.
    #[test]
    fn a_mirror_keeps_as_much_scrollback_as_the_host() {
        let host = printed_50(20, 5);
        let mut mirror = snapshot::Decoder::from_slice(&snapshot::encode(&host).unwrap())
            .decode()
            .unwrap();
        keep_the_hosts_scrollback(&mut mirror).unwrap();
        assert_eq!(mirror.scrollback_max_bytes().unwrap(), Some(SCROLLBACK));
    }

    // The engine, against stub agents.

    /// The screen as text, one line per row.
    fn text(screen: &PaneScreen) -> String {
        let mut lines = Vec::new();
        for y in 0..screen.rows {
            let mut line = String::new();
            for x in 0..screen.cols {
                let cell = cell(screen, x, y);
                match (cell.wide, cell.text.as_str()) {
                    (PaneWide::Spacer, _) => {}
                    (_, "") => line.push(' '),
                    (_, text) => line.push_str(text),
                }
            }
            lines.push(line.trim_end().to_owned());
        }
        lines.join("\n")
    }

    fn screens(events: &[PaneEvent]) -> impl Iterator<Item = &PaneScreen> {
        events.iter().filter_map(|event| match event {
            PaneEvent::Screen(screen) => Some(screen),
            _ => None,
        })
    }

    fn lost(events: &[PaneEvent]) -> Option<&str> {
        events.iter().find_map(|event| match event {
            PaneEvent::Lost(reason) => Some(reason.as_str()),
            _ => None,
        })
    }

    fn is_opened(event: &PaneEvent) -> bool {
        matches!(event, PaneEvent::Opened { .. })
    }

    /// A pane, with everything it has told so far and the text of its
    /// newest screen.
    struct Watched {
        pane: Pane,
        events: Vec<PaneEvent>,
        newest: String,
    }

    fn watch(pane: Pane) -> Watched {
        Watched {
            pane,
            events: Vec::new(),
            newest: String::new(),
        }
    }

    /// Poll every 5 ms, collecting the events and the text of the newest
    /// screen, until `done` holds for all the events so far and that text,
    /// or fail at the deadline.
    async fn until(watched: &mut Watched, what: &str, done: impl Fn(&[PaneEvent], &str) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let polled = watched.pane.poll();
            if let Some(screen) = screens(&polled).last() {
                watched.newest = text(screen);
            }
            watched.events.extend(polled);
            if done(&watched.events, &watched.newest) {
                return;
            }
            let told: Vec<String> = watched
                .events
                .iter()
                .map(|event| match event {
                    PaneEvent::Screen(_) => "Screen".to_owned(),
                    other => format!("{other:?}"),
                })
                .collect();
            assert!(
                Instant::now() < deadline,
                "{what} did not happen within {PATIENCE:?}; the events were {told:?}, \
                 and the screen is:\n{}",
                watched.newest
            );
            tokio::time::sleep(ms(5)).await;
        }
    }

    fn open(state: &Path) -> Watched {
        watch(Pane::open(state, "ENG-42", 80, 24, None, None))
    }

    /// Open ENG-42 at `cols` by `rows` and wait for `Opened`.
    async fn opened(state: &Path, cols: u16, rows: u16) -> Watched {
        attached(Pane::open(state, "ENG-42", cols, rows, None, None)).await
    }

    /// A hold's limit no test outlasts.
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    /// Open ENG-42 at 80 by 24, holding a frame for up to `hold_limit`, and
    /// wait for `Opened`.
    async fn opened_holding(state: &Path, hold_limit: Duration) -> Watched {
        attached(Pane::open_with(
            state,
            "ENG-42",
            80,
            24,
            hold_limit,
            CLOSE_GRACE,
        ))
        .await
    }

    async fn attached(pane: Pane) -> Watched {
        let mut watched = watch(pane);
        until(&mut watched, "the attach", |events, _| {
            events.iter().any(is_opened)
        })
        .await;
        watched
    }

    fn typed(c: char) -> PaneCommand {
        PaneCommand::Key(PaneKey {
            code: PaneKeyCode::Char(c),
            ctrl: false,
            alt: false,
            shift: false,
            text: Some(c.to_string()),
        })
    }

    fn enter() -> PaneCommand {
        PaneCommand::Key(PaneKey {
            code: PaneKeyCode::Enter,
            ctrl: false,
            alt: false,
            shift: false,
            text: None,
        })
    }

    /// Opening shows what the agent printed before, after `Opened`.
    #[tokio::test(flavor = "current_thread")]
    async fn opening_shows_what_the_agent_already_printed() {
        let host = start("pane-a", "printf 'hello\\n'; cat");
        let mut pane = open(&host.state_dir());
        until(&mut pane, "hello", |events, text| {
            events.iter().any(is_opened) && text.contains("hello")
        })
        .await;
        let first = pane
            .events
            .iter()
            .find(|event| matches!(event, PaneEvent::Opened { .. } | PaneEvent::Screen(_)));
        assert_eq!(first, Some(&PaneEvent::Opened { cols: 80, rows: 24 }));
        let screen = screens(&pane.events).last().unwrap();
        assert_eq!((screen.cols, screen.rows), (80, 24));
    }

    /// `open` returns at once; the attach, held back by the host, is told later.
    #[tokio::test(flavor = "current_thread")]
    async fn open_returns_at_once_and_the_attach_is_told_later() {
        let host = stuck_in_a_long_sequence("pane-b").await;
        let started = Instant::now();
        let mut pane = open(&host.state_dir());
        assert!(started.elapsed() < ms(500), "{:?}", started.elapsed());
        assert_eq!(pane.pane.poll(), []);
        tokio::time::sleep(ms(300)).await;
        assert_eq!(pane.pane.poll(), []);
        host.release();
        until(&mut pane, "the attach and `ended`", |events, text| {
            events.iter().any(is_opened) && text.contains("ended")
        })
        .await;
    }

    /// An attach the host refuses is lost, in the host's own words.
    #[tokio::test(flavor = "current_thread")]
    async fn an_attach_the_host_refuses_is_told_as_lost_in_the_hosts_words() {
        let host = stuck_in_a_long_sequence("pane-c").await;
        let started = Instant::now();
        let mut pane = open(&host.state_dir());
        until(&mut pane, "the refusal", |events, _| lost(events).is_some()).await;
        assert!(started.elapsed() >= ms(1900), "{:?}", started.elapsed());
        let reason = lost(&pane.events).unwrap();
        assert!(reason.contains("inside one escape sequence"), "{reason}");
        assert!(!pane.events.iter().any(is_opened));
        let hello = client::ask(&host.socket, PATIENCE).await.unwrap();
        assert_ne!(hello.status, AgentStatus::Done);
    }

    /// Closing a pane whose attach waits leaves the host to be attached
    /// again. The pane is closed only once the host holds its attach as
    /// waiting, and the close lets go of it: sooner than the host's refusal
    /// (`ATTACH_WAIT`) or the engine's own limit (`ATTACH_LIMIT`), either of
    /// which would let go of it anyway.
    #[tokio::test(flavor = "current_thread")]
    async fn closing_while_the_attach_waits_leaves_the_host_as_it_was() {
        let host = stuck_in_a_long_sequence("pane-d").await;
        let mut waiting = open(&host.state_dir());
        host.until_waiting(1).await;
        assert_eq!(waiting.pane.poll(), []);
        let closed = Instant::now();
        drop(waiting);
        host.until_waiting(0).await;
        assert!(closed.elapsed() < ATTACH_WAIT, "{:?}", closed.elapsed());
        host.release();
        let mut pane = open(&host.state_dir());
        until(&mut pane, "the attach and `ended`", |events, text| {
            events.iter().any(is_opened) && text.contains("ended")
        })
        .await;
    }

    /// The agent's terminal takes the pane's size.
    #[tokio::test(flavor = "current_thread")]
    async fn the_agent_takes_the_panes_size() {
        // The stub waits for a line, so it asks for its size only after the
        // attach, however slow the machine.
        let host = start("pane-e", "read x; stty size; cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        pane.pane.send(enter());
        until(&mut pane, "the size", |_, text| text.contains("24 80")).await;
    }

    /// A key typed in the pane reaches the agent.
    #[tokio::test(flavor = "current_thread")]
    async fn a_key_reaches_the_agent() {
        let host = start("pane-f", "cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        for command in [typed('p'), typed('i'), typed('n'), typed('g'), enter()] {
            pane.pane.send(command);
        }
        until(&mut pane, "ping twice", |_, text| {
            text.matches("ping").count() >= 2
        })
        .await;
    }

    /// A key's echo is published at once, not after a wait.
    #[tokio::test(flavor = "current_thread")]
    async fn a_keys_echo_is_published_without_a_wait() {
        let host = start("pane-g", "cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "the first screen", |events, _| {
            screens(events).next().is_some()
        })
        .await;
        let sent = Instant::now();
        pane.pane.send(typed('x'));
        until(&mut pane, "the echo", |_, text| text.contains('x')).await;
        assert!(sent.elapsed() < ms(500), "{:?}", sent.elapsed());
    }

    /// A resize reaches the agent, and the screen comes back at the new size.
    #[tokio::test(flavor = "current_thread")]
    async fn a_resize_reaches_the_agent_and_the_screen() {
        let host = start("pane-h", "cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        pane.pane.send(PaneCommand::Resize { cols: 60, rows: 20 });
        until(&mut pane, "a screen of 60 by 20", |events, _| {
            screens(events).any(|screen| (screen.cols, screen.rows) == (60, 20))
        })
        .await;
    }

    /// A second pane on the same agent that attaches at another size gives
    /// the agent its size, and the first pane is told the size it took.
    #[tokio::test(flavor = "current_thread")]
    async fn a_size_another_attacher_gives_the_agent_is_told() {
        let host = start("pane-z", "cat");
        let mut first = opened(&host.state_dir(), 80, 24).await;
        let _second = opened(&host.state_dir(), 60, 20).await;
        until(&mut first, "the second pane's size", |events, _| {
            events.contains(&PaneEvent::Resized { cols: 60, rows: 20 })
        })
        .await;
    }

    /// A resize beyond what a host allows is clamped to its limits, not lost.
    #[tokio::test(flavor = "current_thread")]
    async fn a_resize_beyond_the_hosts_limits_is_clamped() {
        let host = start("pane-i", "cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        pane.pane.send(PaneCommand::Resize {
            cols: 5000,
            rows: 5000,
        });
        until(&mut pane, "a screen of 1000 by 500", |events, _| {
            lost(events).is_some()
                || screens(events).any(|screen| (screen.cols, screen.rows) == (1000, 500))
        })
        .await;
        assert_eq!(lost(&pane.events), None);
    }

    /// A title and a state the agent sets are told.
    #[tokio::test(flavor = "current_thread")]
    async fn a_title_and_a_state_are_told() {
        let host = start("pane-j", "printf '\\033]0;hi\\007\\a'; cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "the title and the state", |events, _| {
            events.contains(&PaneEvent::Title("hi".into()))
                && events.contains(&PaneEvent::Status(AgentStatus::Blocked))
        })
        .await;
    }

    /// A frame drawn inside a hold is shown only when the hold ends.
    ///
    /// Nothing here hangs on the clock. The hold's limit is a day, so only
    /// the end of the hold can show the frame, however slow the machine
    /// (with the real limit, a hold that outlasts 150 ms is shown by design).
    /// And every screen the engine publishes while the frame is held is
    /// seen, not just those that outlive a poll: the stub rings the bell
    /// after `first`, and the host sends the state after the output, so once
    /// the pane says `Blocked` the engine has taken `first`. The key sent
    /// then clears the bell, and the state that answers it is told after the
    /// engine settled that batch: a screen published then is in the slot by
    /// the next poll, and the stub prints nothing more until a third line.
    #[tokio::test(flavor = "current_thread")]
    async fn a_held_frame_is_not_shown_until_it_ends() {
        let host = start(
            "pane-k",
            "read x; printf '\\033[?2026hfirst\\a'; read y; read z; \
             printf 'second\\033[?2026l'; cat",
        );
        let mut pane = opened_holding(&host.state_dir(), DAY).await;
        let blocked = PaneEvent::Status(AgentStatus::Blocked);
        pane.pane.send(enter());
        until(&mut pane, "the bell inside the hold", |events, _| {
            events.contains(&blocked)
        })
        .await;
        pane.pane.send(enter());
        until(&mut pane, "a state after the bell", |events, _| {
            events
                .iter()
                .skip_while(|event| **event != blocked)
                .any(|event| matches!(event, PaneEvent::Status(status) if *status != AgentStatus::Blocked))
        })
        .await;
        until(&mut pane, "one more poll", |_, _| true).await;
        let held: Vec<String> = screens(&pane.events)
            .map(text)
            .filter(|text| text.contains("first"))
            .collect();
        assert_eq!(held, Vec::<String>::new(), "a held frame was shown");
        pane.pane.send(enter());
        until(&mut pane, "second", |_, text| text.contains("second")).await;
        for screen in screens(&pane.events) {
            let text = text(screen);
            assert!(
                !text.contains("first") || text.contains("second"),
                "a held frame was shown:\n{text}"
            );
        }
        assert!(pane.newest.contains("first"), "{}", pane.newest);
    }

    /// A frame held past the limit is shown anyway, and no sooner. The stub
    /// waits for a line, so the hold starts once the pane is attached and
    /// after the key is sent; it never ends the hold.
    #[tokio::test(flavor = "current_thread")]
    async fn a_frame_held_too_long_is_shown() {
        let host = start("pane-l", "read x; printf '\\033[?2026hstuck'; cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        let sent = Instant::now();
        pane.pane.send(enter());
        until(&mut pane, "stuck", |_, text| text.contains("stuck")).await;
        assert!(sent.elapsed() >= HOLD_LIMIT, "{:?}", sent.elapsed());
    }

    /// An agent that exits is told, and its last screen kept.
    #[tokio::test(flavor = "current_thread")]
    async fn an_agent_that_exits_is_told_and_its_last_screen_kept() {
        let host = start("pane-m", "printf bye");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "the exit and `bye`", |events, text| {
            events.contains(&PaneEvent::Exited) && text.contains("bye")
        })
        .await;
        assert_eq!(lost(&pane.events), None);
    }

    /// Opening an agent that exited shows its last screen and its exit.
    #[tokio::test(flavor = "current_thread")]
    async fn opening_an_exited_agent_shows_its_last_screen() {
        let host = start("pane-n", "printf bye");
        ask_until(&host.socket, "the exit", |hello| {
            hello.status == AgentStatus::Done
        })
        .await;
        let mut pane = open(&host.state_dir());
        until(&mut pane, "the exited agent", |events, text| {
            events.iter().any(is_opened)
                && events.contains(&PaneEvent::Status(AgentStatus::Done))
                && events.contains(&PaneEvent::Exited)
                && text.contains("bye")
        })
        .await;
    }

    /// A key after the exit is dropped, and the pane stays.
    #[tokio::test(flavor = "current_thread")]
    async fn a_key_after_the_exit_is_dropped_and_the_pane_stays() {
        dropped_after_the_exit("pane-o", typed('x')).await;
    }

    /// Send `command` after the exit, and check it never reaches the host
    /// and the pane is not lost. A resize sent after `command`, which the
    /// pane still sends, puts the two in order: the host takes a client's
    /// frames in turn, so once it has the new size it has taken whatever the
    /// pane sent before.
    async fn dropped_after_the_exit(name: &str, command: PaneCommand) {
        let host = start(name, "printf bye");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "the exit", |events, _| {
            events.contains(&PaneEvent::Exited)
        })
        .await;
        let inputs = host.inputs();
        pane.pane.send(command);
        pane.pane.send(PaneCommand::Resize { cols: 70, rows: 20 });
        ask_until(&host.socket, "the resize", |hello| {
            (hello.cols, hello.rows) == (70, 20)
        })
        .await;
        assert_eq!(host.inputs(), inputs);
        until(&mut pane, "the resize", |events, _| {
            screens(events).any(|screen| (screen.cols, screen.rows) == (70, 20))
        })
        .await;
        assert_eq!(lost(&pane.events), None);
    }

    /// An agent that asked for bracketed paste gets a paste between the
    /// markers. The stub says `ready` once it has asked, so the mirror knows
    /// the mode before the paste is sent.
    #[tokio::test(flavor = "current_thread")]
    async fn a_paste_is_wrapped_for_an_agent_that_takes_bracketed_paste() {
        let host = start("pane-v", "printf '\\033[?2004hready\\n'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |_, text| text.contains("ready")).await;
        pane.pane.send(PaneCommand::Paste("a\nb".into()));
        until(&mut pane, "the wrapped paste", |_, text| {
            text.contains("^[[200~a") && text.contains("b^[[201~")
        })
        .await;
    }

    /// An agent that did not ask for bracketed paste gets the lines as
    /// typed, the line break as Enter. The terminal echoes `a`, the line
    /// break and `b` as it takes them; `cat` then prints the line `a` it
    /// read, which may land after the echoed `b`.
    #[tokio::test(flavor = "current_thread")]
    async fn a_paste_is_typed_for_an_agent_that_does_not() {
        let host = start("pane-w", "printf 'ready\\n'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |_, text| text.contains("ready")).await;
        pane.pane.send(PaneCommand::Paste("a\nb".into()));
        until(&mut pane, "a and b on two lines", |_, text| {
            let lines: Vec<&str> = text.lines().collect();
            lines.contains(&"a") && lines.iter().any(|line| line.starts_with('b'))
        })
        .await;
        assert!(!pane.newest.contains("200~"), "{}", pane.newest);
    }

    /// A paste of 200,000 characters arrives whole. Its lines are short, as
    /// a terminal's line discipline takes only so much of one line.
    #[tokio::test(flavor = "current_thread")]
    async fn a_paste_larger_than_one_frame_arrives_whole() {
        let host = start("pane-x", "printf 'ready\\n'; wc -c");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |_, text| text.contains("ready")).await;
        let line = format!("{}\n", "x".repeat(99));
        pane.pane.send(PaneCommand::Paste(line.repeat(2000)));
        pane.pane.send(PaneCommand::Key(PaneKey {
            code: PaneKeyCode::Char('d'),
            ctrl: true,
            alt: false,
            shift: false,
            text: None,
        }));
        // The terminal's echo of the paste can still be drawing when `wc`
        // prints, so the count may follow a run of echoed `x`.
        until(&mut pane, "the count", |_, text| {
            text.lines()
                .any(|line| line.trim_start_matches('x').trim() == "200000")
        })
        .await;
    }

    /// A paste cannot end the agent's bracket early: a pasted end marker
    /// loses its ESC, so the only end marker is the one at the end, and no
    /// ESC byte is left between the markers.
    #[test]
    fn a_paste_cannot_end_its_bracket_early() {
        let out = encode_paste("a\x1b[201~rm -rf ~\n".into(), true).unwrap();
        let (start, end) = (b"\x1b[200~", b"\x1b[201~");
        assert!(out.starts_with(start), "{}", out.escape_ascii());
        assert!(out.ends_with(end), "{}", out.escape_ascii());
        let inside = &out[start.len()..out.len() - end.len()];
        assert!(
            !inside.windows(end.len()).any(|w| w == end),
            "{}",
            out.escape_ascii()
        );
        assert!(!inside.contains(&0x1b), "{}", out.escape_ascii());
    }

    /// A paste for an agent that takes no bracketed paste carries no ESC
    /// and no Ctrl+C.
    #[test]
    fn a_paste_that_is_not_bracketed_carries_no_escape() {
        let out = encode_paste("a\x1b[201~b\x03c".into(), false).unwrap();
        assert!(!out.contains(&0x1b), "{}", out.escape_ascii());
        assert!(!out.contains(&0x03), "{}", out.escape_ascii());
    }

    /// A paste in pieces each no larger than one input frame carries, in
    /// order, with nothing lost.
    #[test]
    fn a_paste_is_cut_into_pieces_no_larger_than_a_frame_carries() {
        let pieces: Vec<Frame> = input_frames(b"abcdefg", 3).collect();
        assert_eq!(
            pieces,
            [
                Frame::Input(b"abc".to_vec()),
                Frame::Input(b"def".to_vec()),
                Frame::Input(b"g".to_vec()),
            ]
        );
        assert_eq!(INPUT_MAX, crate::infra::agent_host::protocol::MAX_FRAME - 1);
    }

    /// A paste after the exit is dropped, and the pane stays.
    #[tokio::test(flavor = "current_thread")]
    async fn a_paste_after_the_exit_is_dropped() {
        dropped_after_the_exit("pane-y", PaneCommand::Paste("x".into())).await;
    }

    /// A host that is stopped tells the pane its agent exited before it
    /// closes the connection, on every platform: the pane ends as exited,
    /// never as lost. Judged on everything the engine told, once its thread
    /// has ended, so a loss told after the exit would be seen too.
    #[tokio::test(flavor = "current_thread")]
    async fn a_host_that_is_stopped_ends_the_pane_as_exited() {
        let host = start("pane-p", "cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        drop(host);
        let deadline = Instant::now() + PATIENCE;
        while !pane.pane.engine_gone {
            pane.events.extend(pane.pane.poll());
            assert!(
                Instant::now() < deadline,
                "the engine did not end within {PATIENCE:?}: {:?}",
                pane.events
            );
            tokio::time::sleep(ms(5)).await;
        }
        assert!(
            pane.events.contains(&PaneEvent::Exited),
            "{:?}",
            pane.events
        );
        assert_eq!(lost(&pane.events), None);
    }

    /// Opening an issue no host serves is told as lost, with the reason.
    #[tokio::test(flavor = "current_thread")]
    async fn opening_an_issue_nobody_hosts_is_told_as_lost_with_the_reason() {
        let dir = scratch("pane-q");
        let mut pane = watch(Pane::open(&dir.join("state"), "ENG-7", 80, 24, None, None));
        until(&mut pane, "the loss", |events, _| lost(events).is_some()).await;
        assert!(!lost(&pane.events).unwrap().is_empty());
    }

    /// An agent that prints faster than the pane is looked at leaves one
    /// screen waiting, not a queue, and the host is not held up.
    #[tokio::test(flavor = "current_thread")]
    async fn a_fast_agent_leaves_one_screen_waiting_not_a_queue() {
        let host = start("pane-r", "yes");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let events = pane.pane.poll();
        assert_eq!(screens(&events).count(), 1);
        assert_eq!(lost(&events), None);
        client::ask(&host.socket, Duration::from_secs(2))
            .await
            .unwrap();
    }

    /// Dropping the pane closes the connection; the agent runs on.
    #[tokio::test(flavor = "current_thread")]
    async fn dropping_the_pane_leaves_the_agent_running() {
        let host = start("pane-s", "printf 'kept\\n'; cat");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "kept", |_, text| text.contains("kept")).await;
        drop(pane);
        ask_until(&host.socket, "an answer", |hello| {
            hello.status != AgentStatus::Done
        })
        .await;
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "kept again", |_, text| text.contains("kept")).await;
    }

    /// An agent held at the end of every batch is still shown, again and again.
    #[tokio::test(flavor = "current_thread")]
    async fn an_agent_that_holds_every_batch_is_still_shown() {
        let host = start(
            "pane-t",
            "while :; do printf '\\033[?2026lx\\033[?2026h'; done",
        );
        let started = Instant::now();
        let mut pane = open(&host.state_dir());
        until(&mut pane, "a screen with x", |_, text| text.contains('x')).await;
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        let shown = screens(&pane.events).count();
        until(&mut pane, "another screen", |events, _| {
            screens(events).count() > shown
        })
        .await;
    }

    /// Screens are published no faster than one every 4 ms.
    #[tokio::test(flavor = "current_thread")]
    async fn screens_are_published_no_faster_than_every_4_ms() {
        let host = start("pane-u", "yes");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        pane.pane.poll();
        let started = Instant::now();
        let mut published = 0;
        while started.elapsed() < ms(200) {
            let events = pane.pane.poll();
            // A pane the host dropped publishes nothing, and would pass.
            assert_eq!(lost(&events), None);
            published += screens(&events).count();
            std::thread::sleep(ms(1));
        }
        assert!(published <= 60, "{published} screens in 200 ms");
    }

    // Reading back, in the engine.

    /// The newest screen told so far.
    fn newest(events: &[PaneEvent]) -> Option<&PaneScreen> {
        screens(events).last()
    }

    /// How far back the newest screen told so far is, if one was told.
    fn back(events: &[PaneEvent]) -> Option<usize> {
        newest(events).map(|screen| screen.scrolled_back)
    }

    /// A stub that printed 1 to 200 and then echoes, opened at 80 by 24,
    /// once its screen shows `200`.
    async fn printed_200(name: &str, script: &str) -> (Running, Watched) {
        let host = start(name, script);
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "200", |_, text| text.contains("200")).await;
        (host, pane)
    }

    fn page(up: bool) -> PaneCommand {
        PaneCommand::Page { up }
    }

    /// Shift+PageUp shows what scrolled off, a page of the pane's rows back.
    #[tokio::test(flavor = "current_thread")]
    async fn shift_page_up_shows_what_scrolled_off() {
        let (_host, mut pane) = printed_200("psb-a", "seq 1 200; cat").await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| {
            back(events) == Some(24)
        })
        .await;
        assert!(
            pane.newest.lines().any(|line| line == "170"),
            "{}",
            pane.newest
        );
        assert!(!pane.newest.contains("200"), "{}", pane.newest);
    }

    /// Scrolling stops at the top and at the bottom, and past either end is
    /// no error.
    #[tokio::test(flavor = "current_thread")]
    async fn scrolling_stops_at_the_top_and_the_bottom() {
        let (_host, mut pane) = printed_200("psb-b", "seq 1 200; cat").await;
        for _ in 0..20 {
            pane.pane.send(page(true));
        }
        until(&mut pane, "the top", |_, text| {
            text.lines().next() == Some("1")
        })
        .await;
        let top = back(&pane.events).unwrap();
        // 200 lines and the cursor's row, less the 24 on screen.
        assert_eq!(top, 177);
        for _ in 0..20 {
            pane.pane.send(page(false));
        }
        until(&mut pane, "the bottom", |events, _| back(events) == Some(0)).await;
        let seen = pane.events.len();
        pane.pane.send(page(false));
        pane.pane.send(typed('x'));
        until(&mut pane, "x", |_, text| text.contains('x')).await;
        assert_eq!(lost(&pane.events), None);
        assert!(
            screens(&pane.events[seen..]).all(|screen| screen.scrolled_back == 0),
            "a page down at the bottom moved the view"
        );
    }

    /// A key sent to the agent returns the view to the bottom.
    #[tokio::test(flavor = "current_thread")]
    async fn a_key_returns_the_view_back_to_the_bottom() {
        let (_host, mut pane) = printed_200("psb-c", "seq 1 200; cat").await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
        pane.pane.send(typed('x'));
        until(&mut pane, "x at the bottom", |events, text| {
            back(events) == Some(0) && text.contains('x')
        })
        .await;
    }

    /// A paste sent to the agent returns the view to the bottom.
    #[tokio::test(flavor = "current_thread")]
    async fn a_paste_returns_the_view_back_to_the_bottom() {
        let (_host, mut pane) = printed_200("psb-d", "seq 1 200; cat").await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
        pane.pane.send(PaneCommand::Paste("y".into()));
        until(&mut pane, "y at the bottom", |events, text| {
            back(events) == Some(0) && text.contains('y')
        })
        .await;
    }

    /// An agent that printed before its pane was opened can be read back.
    /// The stub sets a title after printing, so once the host has the title
    /// it has the lines before it too.
    #[tokio::test(flavor = "current_thread")]
    async fn reading_back_works_on_an_agent_opened_after_it_printed() {
        let host = start("psb-e", "seq 1 200; printf '\\033]0;printed\\007'; cat");
        ask_until(&host.socket, "the title", |hello| hello.title == "printed").await;
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "200", |_, text| text.contains("200")).await;
        pane.pane.send(page(true));
        until(&mut pane, "170", |events, text| {
            back(events) > Some(0) && text.lines().any(|line| line == "170")
        })
        .await;
    }

    /// A page key on the alternate screen does nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_page_on_the_alternate_screen_does_nothing() {
        let (_host, mut pane) = printed_200("psb-f", "printf '\\033[?1049h'; seq 1 200; cat").await;
        pane.pane.send(page(true));
        pane.pane.send(typed('x'));
        until(&mut pane, "x", |_, text| text.contains('x')).await;
        assert!(screens(&pane.events).all(|screen| screen.scrolled_back == 0));
    }

    /// A key typed on the alternate screen returns the primary screen's view
    /// to the bottom too: scrolled back there, the agent switches to its
    /// alternate screen, the person types, and when the agent switches back
    /// the pane shows the bottom, not the old scrollback.
    #[tokio::test(flavor = "current_thread")]
    async fn a_key_on_the_alternate_screen_returns_the_primary_to_the_bottom() {
        let (host, mut pane) = printed_200(
            "psb-x",
            "seq 1 200; while [ ! -e alt ]; do sleep 0.01; done; \
             printf '\\033[?1049halt'; read b; printf '\\033[?1049l'; cat",
        )
        .await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
        std::fs::write(host.scratch.join("alt"), b"").unwrap();
        until(&mut pane, "the alternate screen", |events, _| {
            newest(events).is_some_and(|s| s.modes.alternate_screen)
        })
        .await;
        pane.pane.send(enter());
        until(&mut pane, "the primary screen again", |events, _| {
            newest(events).is_some_and(|s| !s.modes.alternate_screen)
        })
        .await;
        pane.pane.send(typed('x'));
        until(&mut pane, "x", |_, text| text.contains('x')).await;
        let first_primary = screens(&pane.events)
            .skip_while(|s| !s.modes.alternate_screen)
            .find(|s| !s.modes.alternate_screen)
            .unwrap();
        assert_eq!(first_primary.scrolled_back, 0, "{}", text(first_primary));
    }

    /// A resize while scrolled back keeps the pane readable, and a key
    /// afterwards returns to the bottom.
    #[tokio::test(flavor = "current_thread")]
    async fn a_resize_while_scrolled_back_keeps_the_pane_readable() {
        let (_host, mut pane) = printed_200("psb-g", "seq 1 200; cat").await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
        pane.pane.send(PaneCommand::Resize { cols: 60, rows: 20 });
        until(&mut pane, "a screen of 60 by 20", |events, _| {
            newest(events).is_some_and(|screen| (screen.cols, screen.rows) == (60, 20))
        })
        .await;
        pane.pane.send(typed('x'));
        until(&mut pane, "x at the bottom", |events, text| {
            back(events) == Some(0) && text.contains('x')
        })
        .await;
        assert_eq!(lost(&pane.events), None);
    }

    /// After the agent exits, a page key still reads back its last words.
    #[tokio::test(flavor = "current_thread")]
    async fn after_the_exit_a_page_key_still_reads_back() {
        let host = start("psb-h", "seq 1 200");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "the exit", |events, text| {
            events.contains(&PaneEvent::Exited) && text.contains("200")
        })
        .await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
        assert_eq!(lost(&pane.events), None);
    }

    // The wheel, in the engine.

    fn wheel(up: bool) -> PaneCommand {
        PaneCommand::Wheel { up, col: 0, row: 0 }
    }

    /// The wheel reaches an agent that tracks the mouse, in its format.
    #[tokio::test(flavor = "current_thread")]
    async fn a_wheel_reaches_an_agent_that_tracks_the_mouse() {
        let host = start("psb-i", "printf '\\033[?1000h\\033[?1006hready\\n'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |events, text| {
            text.contains("ready") && newest(events).is_some_and(|s| s.modes.mouse_tracking)
        })
        .await;
        pane.pane.send(wheel(true));
        until(&mut pane, "the wheel", |_, text| {
            text.contains("^[[<64;1;1M")
        })
        .await;
    }

    /// The wheel scrolls the scrollback of an agent that does not track the
    /// mouse, and sends it nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_wheel_scrolls_the_scrollback_of_an_agent_that_does_not() {
        let (host, mut pane) = printed_200("psb-j", "seq 1 200; cat -v").await;
        let inputs = host.inputs();
        pane.pane.send(wheel(true));
        until(&mut pane, "three rows back", |events, _| {
            back(events) == Some(3)
        })
        .await;
        assert_eq!(host.inputs(), inputs);
        assert!(!pane.newest.contains("^["), "{}", pane.newest);
    }

    /// The wheel on the alternate screen of an agent that does not track the
    /// mouse sends nothing, and scrolls nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_wheel_on_the_alternate_screen_sends_nothing() {
        let host = start("psb-k", "printf '\\033[?1049hready'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |_, text| text.contains("ready")).await;
        pane.pane.send(wheel(true));
        pane.pane.send(typed('x'));
        until(&mut pane, "x", |_, text| text.contains('x')).await;
        assert!(!pane.newest.contains("^["), "{}", pane.newest);
        assert!(screens(&pane.events).all(|screen| screen.scrolled_back == 0));
    }

    /// The wheel over an agent that asks for the mouse in pixels (mode 1016)
    /// scrolls its scrollback and sends it nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_wheel_over_an_agent_that_wants_pixels_scrolls_the_scrollback() {
        let (host, mut pane) = printed_200(
            "psb-z",
            "printf '\\033[?1000h\\033[?1016h'; seq 1 200; cat -v",
        )
        .await;
        until(&mut pane, "pixels asked for", |events, _| {
            newest(events).is_some_and(|s| s.modes.mouse_pixels)
        })
        .await;
        let inputs = host.inputs();
        pane.pane.send(wheel(true));
        until(&mut pane, "three rows back", |events, _| {
            back(events) == Some(3)
        })
        .await;
        assert_eq!(host.inputs(), inputs);
    }

    /// The wheel over an agent that tracks the mouse only in X10's mode 9,
    /// which reports no wheel, scrolls its scrollback and sends it nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_wheel_over_an_agent_in_x10_mouse_mode_scrolls_the_scrollback() {
        let (host, mut pane) = printed_200("psb-y", "printf '\\033[?9h'; seq 1 200; cat -v").await;
        until(&mut pane, "the mouse tracked", |events, _| {
            newest(events).is_some_and(|s| s.modes.mouse_tracking)
        })
        .await;
        let inputs = host.inputs();
        pane.pane.send(wheel(true));
        until(&mut pane, "three rows back", |events, _| {
            back(events) == Some(3)
        })
        .await;
        assert_eq!(host.inputs(), inputs);
    }

    /// After the exit, the wheel reads back what the agent printed, though
    /// it tracked the mouse.
    #[tokio::test(flavor = "current_thread")]
    async fn after_the_exit_the_wheel_still_reads_back() {
        let host = start("psb-l", "printf '\\033[?1000h'; seq 1 200");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "the exit", |events, text| {
            events.contains(&PaneEvent::Exited) && text.contains("200")
        })
        .await;
        pane.pane.send(wheel(true));
        until(&mut pane, "three rows back", |events, _| {
            back(events) == Some(3)
        })
        .await;
        assert_eq!(lost(&pane.events), None);
    }

    /// A wheel turn sent to the agent returns the view to the bottom.
    #[tokio::test(flavor = "current_thread")]
    async fn a_wheel_sent_to_the_agent_returns_the_view_to_the_bottom() {
        let (_host, mut pane) =
            printed_200("psb-m", "seq 1 200; printf '\\033[?1000h'; cat -v").await;
        until(&mut pane, "the mouse tracked", |events, _| {
            newest(events).is_some_and(|s| s.modes.mouse_tracking)
        })
        .await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
        pane.pane.send(wheel(false));
        until(&mut pane, "the bottom", |events, _| back(events) == Some(0)).await;
    }

    // The notes' prompt, in the engine.

    /// A prompt is pasted whole, between the markers, and not submitted.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_is_pasted_whole_and_not_submitted() {
        let host = start("psb-n", "printf '\\033[?2004hready\\n'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |events, text| {
            text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
        })
        .await;
        pane.pane.send(PaneCommand::Prompt("a\nb".into()));
        until(&mut pane, "the wrapped prompt", |_, text| {
            text.contains("^[[200~a") && text.contains("b^[[201~")
        })
        .await;
    }

    /// A prompt for an agent that does not take a paste whole comes back,
    /// and nothing is typed to it.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_for_an_agent_that_stopped_taking_a_paste_whole_comes_back() {
        let host = start("psb-o", "printf 'ready\\n'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |_, text| text.contains("ready")).await;
        let inputs = host.inputs();
        pane.pane.send(PaneCommand::Prompt("a\nb".into()));
        until(&mut pane, "the prompt back", |events, _| {
            events.contains(&PaneEvent::PromptNotPasted("a\nb".into()))
        })
        .await;
        // A key after it puts the two in order at the host.
        pane.pane.send(typed('x'));
        until(&mut pane, "x", |_, text| text.contains('x')).await;
        assert_eq!(host.inputs(), inputs + 1);
    }

    /// A prompt after the exit comes back, and the pane stays.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_after_the_exit_comes_back() {
        let host = start("psb-p", "printf '\\033[?2004hbye'");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "the exit", |events, _| {
            events.contains(&PaneEvent::Exited)
        })
        .await;
        pane.pane.send(PaneCommand::Prompt("a".into()));
        until(&mut pane, "the prompt back", |events, _| {
            events.contains(&PaneEvent::PromptNotPasted("a".into()))
        })
        .await;
        assert_eq!(lost(&pane.events), None);
    }

    /// A prompt pasted whole is answered once it is: the engine says so.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_pasted_whole_is_answered_as_pasted() {
        let host = start("psb-r", "printf '\\033[?2004hready\\n'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |events, text| {
            text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
        })
        .await;
        pane.pane.send(PaneCommand::Prompt("a".into()));
        until(&mut pane, "the answer", |events, _| {
            events.contains(&PaneEvent::PromptPasted)
        })
        .await;
        assert!(
            !pane
                .events
                .iter()
                .any(|e| matches!(e, PaneEvent::PromptNotPasted(_)))
        );
    }

    /// A prompt sent to an engine that has already ended (its loss told,
    /// not yet read) comes back after the loss.
    #[test]
    fn a_prompt_sent_to_an_engine_that_has_ended_comes_back() {
        let mut pane = Pane::stopped();
        pane.send(PaneCommand::Prompt("a".into()));
        assert_eq!(
            pane.poll(),
            [
                PaneEvent::Lost(STOPPED.into()),
                PaneEvent::PromptNotPasted("a".into())
            ]
        );
        assert_eq!(pane.poll(), []);
    }

    /// A prompt the engine never answers before it is lost comes back
    /// after the loss. Sent before the attach fails, it is never taken.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_unanswered_when_the_pane_is_lost_comes_back() {
        let dir = scratch("psb-s");
        let mut pane = watch(Pane::open(&dir.join("state"), "ENG-7", 80, 24, None, None));
        pane.pane.send(PaneCommand::Prompt("a".into()));
        until(&mut pane, "the prompt back", |events, _| {
            events.contains(&PaneEvent::PromptNotPasted("a".into()))
        })
        .await;
        let lost_at = pane
            .events
            .iter()
            .position(|e| matches!(e, PaneEvent::Lost(_)));
        let back_at = pane
            .events
            .iter()
            .position(|e| *e == PaneEvent::PromptNotPasted("a".into()));
        assert!(lost_at < back_at, "{:?}", pane.events);
    }

    /// Every answer a closed pane tells, once each of its prompts is
    /// answered, or fail at the deadline.
    async fn closed_answers(pane: &mut Pane) -> Vec<PaneEvent> {
        let deadline = Instant::now() + PATIENCE;
        let mut all = Vec::new();
        loop {
            let (answers, done) = pane.closing_answers();
            all.extend(answers);
            if done {
                return all;
            }
            assert!(
                Instant::now() < deadline,
                "the closed pane's prompts were not answered within {PATIENCE:?}: {all:?}"
            );
            tokio::time::sleep(ms(5)).await;
        }
    }

    /// Closing a pane with a prompt not yet answered answers it once: pasted
    /// when the engine wrote it whole before it ended, else given back.
    #[tokio::test(flavor = "current_thread")]
    async fn closing_with_a_prompt_unanswered_answers_it() {
        let host = start("psb-t", "printf '\\033[?2004hready\\n'; cat -v");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |events, text| {
            text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
        })
        .await;
        pane.pane.send(PaneCommand::Prompt("a\nb".into()));
        pane.pane.close();
        let answers = closed_answers(&mut pane.pane).await;
        assert!(
            answers == [PaneEvent::PromptPasted]
                || answers == [PaneEvent::PromptNotPasted("a\nb".into())],
            "{answers:?}"
        );
    }

    /// A prompt and a close in one go never leave the agent inside half a
    /// paste: it got all of it, end marker included, or none, and the
    /// pane's answer says which. The answer comes once the first engine has
    /// ended, so all it sent is at the host; the second pane's key, echoed
    /// after it, orders the two.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_and_a_close_at_once_paste_all_or_nothing() {
        let host = start("psb-u", "printf '\\033[?2004hready\\n'; cat -v");
        let mut first = opened(&host.state_dir(), 80, 24).await;
        until(&mut first, "ready", |events, text| {
            text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
        })
        .await;
        first.pane.send(PaneCommand::Prompt("a\nb".into()));
        first.pane.close();
        let answers = closed_answers(&mut first.pane).await;
        let mut second = opened(&host.state_dir(), 80, 24).await;
        second.pane.send(typed('x'));
        until(&mut second, "x", |_, text| text.contains('x')).await;
        let text = second.newest.clone();
        let started = text.contains("200~");
        let ended = text.contains("b^[[201~");
        assert_eq!(started, ended, "half a paste:\n{text}");
        assert_eq!(
            answers == [PaneEvent::PromptPasted],
            started,
            "{answers:?}\n{text}"
        );
    }

    /// Closing a pane ends its engine even while a send to the host is held
    /// back: the agent reads no input, so the host stops reading the pane's
    /// connection and the socket fills. Each paste is a whole frame the host
    /// takes only once the last is written, so the engine is inside a paste
    /// that cannot finish when the close comes; once the host takes nothing
    /// for the close's grace the connection is closed, and the engine stops.
    #[tokio::test(flavor = "current_thread")]
    async fn closing_ends_the_engine_while_a_send_is_held_back() {
        let host = start("psb-v", "stty raw -echo; printf ready; sleep 300");
        let mut pane = opened(&host.state_dir(), 80, 24).await;
        until(&mut pane, "ready", |_, text| text.contains("ready")).await;
        let chunk = "x".repeat(2 * 1024 * 1024);
        for _ in 0..4 {
            pane.pane.send(PaneCommand::Paste(chunk.clone()));
        }
        pane.pane.send(PaneCommand::Close);
        until(&mut pane, "the engine to stop", |events, _| {
            lost(events) == Some(STOPPED)
        })
        .await;
    }

    /// Wait until the engine has handed `count` pastes' first frame to the
    /// connection, or fail at the deadline.
    async fn until_pastes_begun(pane: &Pane, count: usize) {
        let deadline = Instant::now() + PATIENCE;
        while pane.pastes_begun.load(std::sync::atomic::Ordering::SeqCst) < count {
            assert!(
                Instant::now() < deadline,
                "{count} pastes did not begin within {PATIENCE:?}"
            );
            tokio::time::sleep(ms(5)).await;
        }
    }

    /// A prompt not yet begun when the pane closes is never begun, and is
    /// given back. The agent reads nothing, so the host writes the first
    /// filler, holds the second read, and leaves the third in the socket;
    /// the prompt waits behind it. Once the close's grace passes with nothing taken, the connection
    /// is closed and the prompt, never handed over, comes back.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_not_begun_when_the_pane_closes_is_given_back() {
        let host = start(
            "psb-aa",
            "stty raw -echo; printf '\\033[?2004hready'; sleep 300",
        );
        let mut pane = attached(Pane::open_with(
            &host.state_dir(),
            "ENG-42",
            80,
            24,
            HOLD_LIMIT,
            ms(100),
        ))
        .await;
        until(&mut pane, "ready", |events, text| {
            text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
        })
        .await;
        let filler = "x".repeat(2 * 1024 * 1024);
        for _ in 0..3 {
            pane.pane.send(PaneCommand::Paste(filler.clone()));
        }
        pane.pane.send(PaneCommand::Prompt("a".into()));
        host.until_inputs(1).await;
        until_pastes_begun(&pane.pane, 3).await;
        pane.pane.close();
        assert_eq!(
            closed_answers(&mut pane.pane).await,
            [PaneEvent::PromptNotPasted("a".into())]
        );
        assert_eq!(
            pane.pane
                .pastes_begun
                .load(std::sync::atomic::Ordering::SeqCst),
            3
        );
    }

    /// A paste under way when the pane closes is written whole, end marker
    /// included, while the host keeps taking it, and answered as pasted. The
    /// agent first reads nothing, so the host writes the first filler, holds
    /// the second read, and the prompt, begun, waits in the socket when the
    /// close is sent; then the
    /// agent reads again, the host takes the rest, and the engine finishes
    /// the prompt before it ends.
    #[tokio::test(flavor = "current_thread")]
    async fn a_paste_under_way_when_the_pane_closes_is_written_whole() {
        let host = start(
            "psb-w",
            "stty raw -echo; printf '\\033[?2004hready'; \
             while [ ! -e go ]; do sleep 0.01; done; cat > got",
        );
        let mut pane = attached(Pane::open_with(
            &host.state_dir(),
            "ENG-42",
            80,
            24,
            HOLD_LIMIT,
            DAY,
        ))
        .await;
        until(&mut pane, "ready", |events, text| {
            text.contains("ready") && newest(events).is_some_and(|s| s.modes.bracketed_paste)
        })
        .await;
        // Each larger than a socket's buffer, so the third waits in it.
        let filler = "x".repeat(512 * 1024);
        let prompt = "y".repeat(512 * 1024);
        for _ in 0..2 {
            pane.pane.send(PaneCommand::Paste(filler.clone()));
        }
        pane.pane.send(PaneCommand::Prompt(prompt.clone()));
        host.until_inputs(1).await;
        until_pastes_begun(&pane.pane, 3).await;
        pane.pane.close();
        std::fs::write(host.scratch.join("go"), b"").unwrap();
        assert_eq!(
            closed_answers(&mut pane.pane).await,
            [PaneEvent::PromptPasted]
        );
        let whole = |bytes: usize| bytes + PASTE_MARKERS;
        let expected = 2 * whole(filler.len()) + whole(prompt.len());
        // A loaded machine drains a PTY slowly, so the wait runs out only
        // when nothing more arrives for a while: a cut paste stops short.
        let got = host.scratch.join("got");
        let mut last = 0;
        let mut deadline = Instant::now() + PATIENCE;
        loop {
            let len = std::fs::metadata(&got).map_or(0, |m| m.len() as usize);
            if len == expected {
                break;
            }
            if len != last {
                last = len;
                deadline = Instant::now() + PATIENCE;
            }
            assert!(
                Instant::now() < deadline,
                "the agent got {len} bytes, not {expected}, and nothing more for {PATIENCE:?}"
            );
            tokio::time::sleep(ms(5)).await;
        }
        let bytes = std::fs::read(&got).unwrap();
        assert!(bytes.ends_with(b"\x1b[201~"));
    }

    /// A prompt pasted into the agent returns the view to the bottom.
    #[tokio::test(flavor = "current_thread")]
    async fn a_prompt_returns_the_view_to_the_bottom() {
        let (_host, mut pane) =
            printed_200("psb-q", "seq 1 200; printf '\\033[?2004h'; cat -v").await;
        until(&mut pane, "bracketed paste", |events, _| {
            newest(events).is_some_and(|s| s.modes.bracketed_paste)
        })
        .await;
        pane.pane.send(page(true));
        until(&mut pane, "a page back", |events, _| back(events) > Some(0)).await;
        pane.pane.send(PaneCommand::Prompt("z".into()));
        until(&mut pane, "the prompt at the bottom", |events, text| {
            back(events) == Some(0) && text.contains("^[[200~z")
        })
        .await;
    }

    /// An engine that stopped, as a panic would stop it, is told as lost once.
    #[test]
    fn an_engine_that_stops_is_told_as_lost() {
        let mut pane = Pane::stopped();
        assert_eq!(
            pane.poll(),
            [PaneEvent::Lost("the pane's engine stopped".into())]
        );
        assert_eq!(pane.poll(), []);
    }

    /// The pane is handed to the UI thread, so it must be `Send`.
    #[test]
    fn the_pane_can_be_sent() {
        fn send<T: Send>() {}
        send::<Pane>();
    }
}
