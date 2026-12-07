//! A paste for the agent: encoded as a terminal sends one, cut into frames
//! no larger than a frame carries, and sent whole.

use anyhow::{Result, anyhow};
use ghostty_vt::paste;

use super::{Mirror, Sent};
use crate::infra::agent_host::protocol::{Frame, MAX_FRAME};

/// The most bytes one `Input` frame carries: the protocol's limit on a
/// frame, less its tag.
pub(super) const INPUT_MAX: usize = MAX_FRAME - 1;

/// The bracketed paste markers' length, start and end together.
pub(super) const PASTE_MARKERS: usize = 12;

/// `text` as a terminal sends a paste: between the bracketed paste markers
/// when the agent asked for them, its line breaks as Enter when it did not,
/// and its unsafe control bytes as spaces either way.
pub(super) fn encode_paste(text: String, bracketed: bool) -> Result<Vec<u8>> {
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
pub(super) fn input_frames(bytes: &[u8], max: usize) -> impl Iterator<Item = Frame> + '_ {
    bytes.chunks(max).map(|piece| Frame::Input(piece.to_vec()))
}

impl Mirror<'_> {
    /// Send `bytes` as one paste: its frames in order, never cut after its
    /// start marker while the host takes it. A close before the first byte
    /// is handed over sends nothing. A close after it is honoured once the
    /// paste is written whole, or once the host takes nothing of a frame for
    /// the close's grace, when the connection is closed instead: the host
    /// then sees the connection end, never a live one left inside a paste.
    pub(super) async fn send_paste(&mut self, bytes: &[u8]) -> Sent {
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
}
