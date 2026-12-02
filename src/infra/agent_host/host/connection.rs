//! The host's side of each client connection: accepting it, reading its
//! hello, and carrying frames between the socket and the host's loop.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rustix::process::getuid;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};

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
    Input(Vec<u8>),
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
pub(super) async fn accept(listener: UnixListener, requests: mpsc::Sender<Request>) {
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
                tokio::spawn(async move {
                    if let Err(error) = serve_client(stream, requests).await {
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
async fn serve_client(mut stream: UnixStream, requests: mpsc::Sender<Request>) -> Result<()> {
    let hello = match read_frame(&mut stream).await? {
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
            // the connection, and so does the asker closing it.
            match read_frame(&mut stream).await {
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
                outcome = read_client(reader, client, &requests) => outcome,
                outcome = write_client(writer, hello, frames) => outcome,
                Ok(()) = killed => Err(anyhow!("the host dropped it")),
            };
            // Nobody to tell once the host is ending.
            let _ = requests.send(Request::Gone(client)).await;
            outcome
        }
    }
}

/// An attached client's frames, as requests to the loop.
async fn read_client(
    mut reader: OwnedReadHalf,
    client: u64,
    requests: &mpsc::Sender<Request>,
) -> Result<()> {
    loop {
        let request = match read_frame(&mut reader).await? {
            Frame::Input(bytes) => Request::Input(bytes),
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
