//! Talking to a host over its socket: asking what it runs, stopping it, and
//! attaching to its terminal.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use super::EMULATOR;
use super::protocol::{
    ClientHello, Frame, HostHello, PROTOCOL, Purpose, Rgb, decode, read_frame, write_frame,
};

/// What a host is and does, without resizing it.
pub async fn ask(socket: &Path, limit: Duration) -> Result<HostHello> {
    within(socket, limit, "answer", async {
        let mut stream = connect(socket).await?;
        write_frame(&mut stream, &hello(Purpose::Ask)).await?;
        host_hello(read_frame(&mut stream).await?)
    })
    .await
}

/// Stop a host: it ends its agent, then closes the connection as it exits.
pub async fn stop(socket: &Path, limit: Duration) -> Result<()> {
    within(socket, limit, "stop", async {
        let mut stream = connect(socket).await?;
        write_frame(&mut stream, &hello(Purpose::Ask)).await?;
        host_hello(read_frame(&mut stream).await?)?;
        write_frame(&mut stream, &Frame::Stop).await?;
        let mut rest = Vec::new();
        stream
            .read_to_end(&mut rest)
            .await
            .context("waiting for the host to stop")?;
        if !rest.is_empty() {
            bail!("the host sent {} bytes after its hello", rest.len());
        }
        Ok(())
    })
    .await
}

/// A connection showing a host's terminal.
pub struct Attached {
    pub hello: HostHello,
    /// The host's terminal as it was at the attach, for `snapshot::Decoder`.
    pub snapshot: Vec<u8>,
    frames: Frames,
    writer: OwnedWriteHalf,
}

impl Attached {
    /// The next frame after the snapshot: `Output`, `Size`, `State`, `Title`
    /// or `Exited`. An error once the host closes the connection.
    ///
    /// Cancel safe: a frame half read when the future is dropped is kept for
    /// the next call.
    pub async fn next(&mut self) -> Result<Frame> {
        let frame = self.frames.next().await?;
        match frame {
            Frame::Output(_)
            | Frame::Size { .. }
            | Frame::State(_)
            | Frame::Title(_)
            | Frame::Exited => Ok(frame),
            other => bail!("the host sent {} after the snapshot", other.name()),
        }
    }

    /// Send `Input`, `Resize` or `Stop`.
    pub async fn send(&mut self, frame: &Frame) -> Result<()> {
        match frame {
            Frame::Input(_) | Frame::Resize { .. } | Frame::Stop => {
                write_frame(&mut self.writer, frame).await
            }
            other => bail!("a client does not send {}", other.name()),
        }
    }
}

/// Attach at `cols` by `rows`, with the outer terminal's colours when known.
/// The host takes this size. A host of another version refuses, with words
/// that say what to do.
pub async fn attach(
    socket: &Path,
    cols: u16,
    rows: u16,
    fg: Option<Rgb>,
    bg: Option<Rgb>,
) -> Result<Attached> {
    let mut stream = connect(socket).await?;
    let purpose = Purpose::Attach { cols, rows, fg, bg };
    write_frame(&mut stream, &hello(purpose)).await?;
    let (reader, writer) = stream.into_split();
    let mut frames = Frames {
        reader,
        pending: Vec::new(),
    };
    let hello = host_hello(frames.next().await?)?;
    let snapshot = match frames.next().await? {
        Frame::Snapshot(bytes) => bytes,
        Frame::Refused(reason) => bail!("{reason}"),
        other => bail!("the host sent {} instead of its screen", other.name()),
    };
    Ok(Attached {
        hello,
        snapshot,
        frames,
        writer,
    })
}

/// Frames off a stream, kept whole across cancelled reads.
struct Frames {
    reader: OwnedReadHalf,
    /// Bytes read but not yet taken as a frame.
    pending: Vec<u8>,
}

impl Frames {
    async fn next(&mut self) -> Result<Frame> {
        let mut chunk = [0u8; 64 * 1024];
        loop {
            if let Some((frame, used)) = decode(&self.pending)? {
                self.pending.drain(..used);
                return Ok(frame);
            }
            // `read` is cancel safe: bytes are either taken here, after the
            // await, or left in the socket.
            let read = self
                .reader
                .read(&mut chunk)
                .await
                .context("reading from the host")?;
            if read == 0 {
                bail!("the host closed the connection");
            }
            self.pending.extend_from_slice(&chunk[..read]);
        }
    }
}

fn hello(purpose: Purpose) -> Frame {
    Frame::ClientHello(ClientHello {
        protocol: PROTOCOL,
        emulator: EMULATOR.to_owned(),
        purpose,
    })
}

fn host_hello(frame: Frame) -> Result<HostHello> {
    match frame {
        Frame::HostHello(hello) => Ok(hello),
        other => bail!("the host sent {} instead of its hello", other.name()),
    }
}

async fn connect(socket: &Path) -> Result<UnixStream> {
    UnixStream::connect(socket)
        .await
        .with_context(|| format!("connecting to {}", socket.display()))
}

async fn within<T>(
    socket: &Path,
    limit: Duration,
    what: &str,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(limit, work).await.with_context(|| {
        format!(
            "the host at {} did not {what} within {limit:?}",
            socket.display()
        )
    })?
}
