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
/// Whatever it sends before it closes is ignored (the frozen sequence in
/// `protocol::Frame`): the close is the answer.
pub async fn stop(socket: &Path, limit: Duration) -> Result<()> {
    within(socket, limit, "stop", async {
        let mut stream = connect(socket).await?;
        write_frame(&mut stream, &hello(Purpose::Ask)).await?;
        host_hello(read_frame(&mut stream).await?)?;
        write_frame(&mut stream, &Frame::Stop).await?;
        let mut ignored = Vec::new();
        stream
            .read_to_end(&mut ignored)
            .await
            .context("waiting for the host to stop")?;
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
/// that say what to do. `limit` bounds the hello and the screen; a host
/// whose agent is inside a long escape sequence holds the screen back for
/// up to 2 seconds, so pass more than that.
pub async fn attach(
    socket: &Path,
    limit: Duration,
    cols: u16,
    rows: u16,
    fg: Option<Rgb>,
    bg: Option<Rgb>,
) -> Result<Attached> {
    within(socket, limit, "show its screen", async {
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
    })
    .await
}

/// How much room a read makes for the host's bytes.
const READ_AHEAD: usize = 64 * 1024;

/// Frames off a stream, kept whole across cancelled reads.
struct Frames {
    reader: OwnedReadHalf,
    /// Bytes read but not yet taken as a frame.
    pending: Vec<u8>,
}

impl Frames {
    async fn next(&mut self) -> Result<Frame> {
        loop {
            if let Some((frame, used)) = decode(&self.pending)? {
                self.pending.drain(..used);
                return Ok(frame);
            }
            // `read_buf` is cancel safe: bytes are either appended here,
            // after the await, or left in the socket.
            self.pending.reserve(READ_AHEAD);
            let read = self
                .reader
                .read_buf(&mut self.pending)
                .await
                .context("reading from the host")?;
            if read == 0 {
                bail!("the host closed the connection");
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::agent_host::scratch::scratch;

    /// A stop is done when the host closes the connection, whatever the
    /// host sent after its hello: a newer host may say more.
    #[tokio::test(flavor = "current_thread")]
    async fn a_stop_ignores_what_the_host_says_before_it_closes() {
        use crate::core::entity::AgentStatus;
        let dir = scratch("client-chatty");
        let socket = dir.join("chatty.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let chatty = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            assert!(matches!(
                read_frame(&mut stream).await.unwrap(),
                Frame::ClientHello(_)
            ));
            let hello = HostHello {
                protocol: PROTOCOL,
                emulator: EMULATOR.into(),
                organization: None,
                status: AgentStatus::Idle,
                title: String::new(),
                command: vec!["claude".into()],
                cwd: "/w".into(),
                cols: 100,
                rows: 30,
            };
            write_frame(&mut stream, &Frame::HostHello(hello))
                .await
                .unwrap();
            assert_eq!(read_frame(&mut stream).await.unwrap(), Frame::Stop);
            write_frame(&mut stream, &Frame::State(AgentStatus::Done))
                .await
                .unwrap();
            write_frame(&mut stream, &Frame::Title("bye".into()))
                .await
                .unwrap();
        });
        stop(&socket, Duration::from_secs(10)).await.unwrap();
        chatty.await.unwrap();
    }

    /// An attach to a host that never answers gives up at its limit, with
    /// words that say so.
    #[tokio::test(flavor = "current_thread")]
    async fn an_attach_to_a_host_that_never_answers_gives_up() {
        let dir = scratch("client-mute");
        let socket = dir.join("mute.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let mute = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let limit = Duration::from_millis(200);
        let error = attach(&socket, limit, 80, 24, None, None)
            .await
            .err()
            .expect("the attach did not give up");
        assert!(
            format!("{error:#}").contains("did not show its screen within 200ms"),
            "{error:#}"
        );
        mute.abort();
    }
}
