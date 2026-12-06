//! The host's side of each client connection: accepting it, reading its
//! hello, and carrying frames between the socket and the host's loop.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rustix::process::getuid;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};

use super::pty::{Backlog, Queued};
use crate::infra::agent_host::protocol::{ClientHello, Frame, HostHello, read_frame, write_frame};

/// How long the listener pauses after a failed accept, so a persistent
/// failure (out of file descriptors) does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// What client connections ask of the loop.
pub(super) enum Request {
    Hello {
        hello: ClientHello,
        answer: oneshot::Sender<Answer>,
    },
    /// Input that has its room in the backlog.
    Input(Queued),
    Resize {
        client: u64,
        cols: u16,
        rows: u16,
    },
    Stop,
    Gone(u64),
}

/// The loop's answer to a hello.
pub(super) enum Answer {
    Asked(HostHello),
    Refused(HostHello, String),
    Attached {
        hello: HostHello,
        client: u64,
        frames: mpsc::Receiver<Frame>,
        killed: oneshot::Receiver<()>,
    },
}

/// Accept connections from this user, each served by a task of its own.
/// Each has `hello_limit` to send its hello (see `serve_client`), and its
/// input waits for room in `backlog` (see `read_client`).
pub(super) async fn accept(
    listener: UnixListener,
    requests: mpsc::Sender<Request>,
    hello_limit: Duration,
    backlog: Backlog,
) {
    let me = getuid().as_raw();
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                tracing::warn!("accepting a client failed: {error}");
                tokio::time::sleep(ACCEPT_PAUSE).await;
                continue;
            }
        };
        match stream.peer_cred() {
            Ok(peer) if peer.uid() == me => {
                let requests = requests.clone();
                let backlog = backlog.clone();
                tokio::spawn(async move {
                    if let Err(error) = serve_client(stream, requests, hello_limit, backlog).await {
                        tracing::debug!("a client was dropped: {error:#}");
                    }
                });
            }
            Ok(peer) => tracing::warn!("refused a connection from user {}", peer.uid()),
            Err(error) => tracing::warn!("refused a connection of unknown user: {error}"),
        }
    }
}

/// One connection: its hello, then asking, a refusal, or the attached stream.
/// A connection that has not sent its whole hello within `hello_limit` is
/// dropped, and so is an asker that, answered, neither sends its stop nor
/// leaves within it: a client that stays silent cannot hold a connection
/// open. An attached client may be idle for as long as it likes.
async fn serve_client(
    mut stream: UnixStream,
    requests: mpsc::Sender<Request>,
    hello_limit: Duration,
    backlog: Backlog,
) -> Result<()> {
    let first = tokio::time::timeout(hello_limit, read_frame(&mut stream))
        .await
        .map_err(|_| anyhow!("a client sent no hello within {hello_limit:?}"))??;
    let hello = match first {
        Frame::ClientHello(hello) => hello,
        other => bail!("a client began with {}", other.name()),
    };
    let (answer, answered) = oneshot::channel();
    requests
        .send(Request::Hello { hello, answer })
        .await
        .context("the host is ending")?;
    match answered.await.context("the host is ending")? {
        Answer::Asked(hello) => {
            write_frame(&mut stream, &Frame::HostHello(hello)).await?;
            // An asker may follow its hello with a stop. Anything else ends
            // the connection, and so do the asker closing it and its time
            // running out.
            let Ok(next) = tokio::time::timeout(hello_limit, read_frame(&mut stream)).await else {
                bail!("an asker neither stopped the host nor left within {hello_limit:?}");
            };
            match next {
                Ok(Frame::Stop) => {
                    requests
                        .send(Request::Stop)
                        .await
                        .context("the host is ending")?;
                    // Held open until the host exits: the close tells the
                    // asker that the stop is done.
                    std::future::pending::<()>().await;
                    Ok(())
                }
                Ok(other) => bail!("an asker sent {}", other.name()),
                Err(_closed) => Ok(()),
            }
        }
        Answer::Refused(hello, reason) => {
            write_frame(&mut stream, &Frame::HostHello(hello)).await?;
            write_frame(&mut stream, &Frame::Refused(reason)).await
        }
        Answer::Attached {
            hello,
            client,
            frames,
            killed,
        } => {
            let (reader, writer) = stream.into_split();
            // Whichever ends first ends the connection; dropping the halves
            // closes it.
            let outcome = tokio::select! {
                outcome = read_client(reader, client, &requests, &backlog) => outcome,
                outcome = write_client(writer, hello, frames) => outcome,
                Ok(()) = killed => Err(anyhow!("the host dropped it")),
            };
            // Nobody to tell once the host is ending.
            let _ = requests.send(Request::Gone(client)).await;
            outcome
        }
    }
}

/// An attached client's frames, as requests to the loop. Input waits for
/// room in `backlog`, a piece of at most its size at a time, and nothing
/// more is read from the client meanwhile: a client that types or pastes
/// faster than the agent reads is held back on its socket, and no input is
/// dropped.
async fn read_client(
    mut reader: OwnedReadHalf,
    client: u64,
    requests: &mpsc::Sender<Request>,
    backlog: &Backlog,
) -> Result<()> {
    loop {
        let request = match read_frame(&mut reader).await? {
            Frame::Input(bytes) => {
                let mut rest = bytes.as_slice();
                // At least once: an empty input still counts as the user's.
                loop {
                    let (piece, after) = rest.split_at(rest.len().min(backlog.size()));
                    let queued = backlog.queue(piece.to_vec()).await;
                    requests
                        .send(Request::Input(queued))
                        .await
                        .context("the host is ending")?;
                    rest = after;
                    if rest.is_empty() {
                        break;
                    }
                }
                continue;
            }
            Frame::Resize { cols, rows } => {
                ensure!(
                    super::size_allowed(cols, rows),
                    "a client asked for a terminal of {cols} by {rows}"
                );
                Request::Resize { client, cols, rows }
            }
            Frame::Stop => Request::Stop,
            other => bail!("an attached client sent {}", other.name()),
        };
        requests.send(request).await.context("the host is ending")?;
    }
}

/// The hello, then the client's queue, as it fills.
async fn write_client(
    mut writer: OwnedWriteHalf,
    hello: HostHello,
    mut frames: mpsc::Receiver<Frame>,
) -> Result<()> {
    write_frame(&mut writer, &Frame::HostHello(hello)).await?;
    while let Some(frame) = frames.recv().await {
        write_frame(&mut writer, &frame).await?;
    }
    Ok(())
}
