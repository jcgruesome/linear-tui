//! The frames the host and its clients speak over the host's socket.
//!
//! On the wire a frame is a 4-byte big-endian length (of the tag plus the
//! body), a 1-byte tag, then the body.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::core::entity::AgentStatus;

/// The protocol version both hellos carry.
pub const PROTOCOL: u32 = 1;

/// The longest frame (tag plus body) either side will read, in bytes.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

const TAG_CLIENT_HELLO: u8 = 1;
const TAG_HOST_HELLO: u8 = 2;
const TAG_STOP: u8 = 3;
const TAG_STATE: u8 = 4;
const TAG_INPUT: u8 = 16;
const TAG_RESIZE: u8 = 17;
const TAG_SNAPSHOT: u8 = 32;
const TAG_OUTPUT: u8 = 33;
const TAG_SIZE: u8 = 34;
const TAG_TITLE: u8 = 35;
const TAG_EXITED: u8 = 36;
const TAG_REFUSED: u8 = 37;

/// A terminal color.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// Why a client connects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "purpose", rename_all = "snake_case")]
pub enum Purpose {
    /// Only to ask the host what it is.
    Ask,
    /// To show the agent's terminal.
    Attach {
        cols: u16,
        rows: u16,
        fg: Option<Rgb>,
        bg: Option<Rgb>,
    },
}

/// The first frame a client sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientHello {
    pub protocol: u32,
    pub emulator: String,
    #[serde(flatten)]
    pub purpose: Purpose,
}

/// The host's answer to a hello.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostHello {
    pub protocol: u32,
    pub emulator: String,
    pub organization: Option<String>,
    pub status: AgentStatus,
    pub title: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
}

/// One message on the socket.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    // Frozen across versions: tags 1 to 4 never change shape. Their bodies
    // are JSON and a reader ignores fields it does not know. So is the
    // sequence that lists and stops a host: a client hello to ask, the
    // host's hello, then, to stop, a stop, after which the host closes the
    // connection as it exits. A client ignores whatever the host sends
    // before it closes. A host of an older version answers a purpose it
    // does not know by closing the connection before its hello.
    ClientHello(ClientHello),
    HostHello(HostHello),
    Stop,
    State(AgentStatus),
    // Client to host.
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    // Host to client.
    Snapshot(Vec<u8>),
    Output(Vec<u8>),
    Size { cols: u16, rows: u16 },
    Title(String),
    Exited,
    Refused(String),
}

#[derive(Serialize, Deserialize)]
struct Dims {
    cols: u16,
    rows: u16,
}

fn json<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("a frame body serializes")
}

fn from_json<'a, T: Deserialize<'a>>(body: &'a [u8], what: &str) -> Result<T> {
    serde_json::from_slice(body).with_context(|| format!("bad {what} frame"))
}

fn empty(body: &[u8], what: &str) -> Result<()> {
    if !body.is_empty() {
        bail!("{what} frame has a body of {} bytes", body.len());
    }
    Ok(())
}

impl Frame {
    /// The frame's name, for errors: a snapshot's bytes are no use in a message.
    pub fn name(&self) -> &'static str {
        match self {
            Self::ClientHello(_) => "a client hello",
            Self::HostHello(_) => "a host hello",
            Self::Stop => "a stop",
            Self::State(_) => "a state",
            Self::Input(_) => "input",
            Self::Resize { .. } => "a resize",
            Self::Snapshot(_) => "a snapshot",
            Self::Output(_) => "output",
            Self::Size { .. } => "a size",
            Self::Title(_) => "a title",
            Self::Exited => "an exit",
            Self::Refused(_) => "a refusal",
        }
    }

    /// The frame as it goes on the wire.
    pub fn encode(&self) -> Vec<u8> {
        let (tag, body): (u8, Vec<u8>) = match self {
            Self::ClientHello(h) => (TAG_CLIENT_HELLO, json(h)),
            Self::HostHello(h) => (TAG_HOST_HELLO, json(h)),
            Self::Stop => (TAG_STOP, Vec::new()),
            Self::State(s) => (TAG_STATE, json(s)),
            Self::Input(b) => (TAG_INPUT, b.clone()),
            Self::Resize { cols, rows } => (
                TAG_RESIZE,
                json(&Dims {
                    cols: *cols,
                    rows: *rows,
                }),
            ),
            Self::Snapshot(b) => (TAG_SNAPSHOT, b.clone()),
            Self::Output(b) => (TAG_OUTPUT, b.clone()),
            Self::Size { cols, rows } => (
                TAG_SIZE,
                json(&Dims {
                    cols: *cols,
                    rows: *rows,
                }),
            ),
            Self::Title(t) => (TAG_TITLE, t.clone().into_bytes()),
            Self::Exited => (TAG_EXITED, Vec::new()),
            Self::Refused(r) => (TAG_REFUSED, r.clone().into_bytes()),
        };
        let len = u32::try_from(body.len() + 1).expect("a frame fits the length prefix");
        let mut out = Vec::with_capacity(5 + body.len());
        out.extend_from_slice(&len.to_be_bytes());
        out.push(tag);
        out.extend_from_slice(&body);
        out
    }

    fn from_parts(tag: u8, body: &[u8]) -> Result<Self> {
        Ok(match tag {
            TAG_CLIENT_HELLO => Self::ClientHello(from_json(body, "client hello")?),
            TAG_HOST_HELLO => Self::HostHello(from_json(body, "host hello")?),
            TAG_STOP => {
                empty(body, "stop")?;
                Self::Stop
            }
            TAG_STATE => Self::State(from_json(body, "state")?),
            TAG_INPUT => Self::Input(body.to_vec()),
            TAG_RESIZE => {
                let d: Dims = from_json(body, "resize")?;
                Self::Resize {
                    cols: d.cols,
                    rows: d.rows,
                }
            }
            TAG_SNAPSHOT => Self::Snapshot(body.to_vec()),
            TAG_OUTPUT => Self::Output(body.to_vec()),
            TAG_SIZE => {
                let d: Dims = from_json(body, "size")?;
                Self::Size {
                    cols: d.cols,
                    rows: d.rows,
                }
            }
            TAG_TITLE => {
                Self::Title(String::from_utf8(body.to_vec()).context("title frame is not UTF-8")?)
            }
            TAG_EXITED => {
                empty(body, "exited")?;
                Self::Exited
            }
            TAG_REFUSED => Self::Refused(
                String::from_utf8(body.to_vec()).context("refused frame is not UTF-8")?,
            ),
            other => bail!("unknown frame tag {other}"),
        })
    }
}

/// The length a header claims, checked against the limit.
fn frame_len(header: [u8; 4]) -> Result<usize> {
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 {
        bail!("frame has no tag");
    }
    if len > MAX_FRAME {
        bail!("frame of {len} bytes is over the limit of {MAX_FRAME}");
    }
    Ok(len)
}

/// One frame off the front of `buf`, and how many bytes it took; `None` when
/// more bytes are needed.
pub fn decode(buf: &[u8]) -> Result<Option<(Frame, usize)>> {
    let Some(header) = buf.first_chunk::<4>() else {
        return Ok(None);
    };
    let len = frame_len(*header)?;
    let total = 4 + len;
    if buf.len() < total {
        return Ok(None);
    }
    let frame = Frame::from_parts(buf[4], &buf[5..total])?;
    Ok(Some((frame, total)))
}

/// Reads exactly one frame.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Frame> {
    let mut header = [0u8; 4];
    r.read_exact(&mut header)
        .await
        .context("reading a frame length")?;
    let len = frame_len(header)?;
    let mut rest = vec![0u8; len];
    r.read_exact(&mut rest).await.context("reading a frame")?;
    Frame::from_parts(rest[0], &rest[1..])
}

/// Writes one frame and flushes it.
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, frame: &Frame) -> Result<()> {
    w.write_all(&frame.encode())
        .await
        .context("writing a frame")?;
    w.flush().await.context("flushing a frame")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::entity::AgentStatus;
    use std::path::PathBuf;

    fn every_frame() -> Vec<Frame> {
        vec![
            Frame::ClientHello(ClientHello {
                protocol: PROTOCOL,
                emulator: "e".into(),
                purpose: Purpose::Ask,
            }),
            Frame::ClientHello(ClientHello {
                protocol: PROTOCOL,
                emulator: "e".into(),
                purpose: Purpose::Attach {
                    cols: 80,
                    rows: 24,
                    fg: Some(Rgb(1, 2, 3)),
                    bg: None,
                },
            }),
            Frame::HostHello(HostHello {
                protocol: PROTOCOL,
                emulator: "e".into(),
                organization: Some("acme".into()),
                status: AgentStatus::Working,
                title: "t".into(),
                command: vec!["claude".into(), "--x".into()],
                cwd: PathBuf::from("/tmp"),
                cols: 100,
                rows: 30,
            }),
            Frame::Stop,
            Frame::State(AgentStatus::Idle),
            Frame::Input(vec![0, 1, 255]),
            Frame::Resize { cols: 1, rows: 2 },
            Frame::Snapshot(vec![9; 10]),
            Frame::Output(Vec::new()),
            Frame::Size { cols: 3, rows: 4 },
            Frame::Title("héllo".into()),
            Frame::Exited,
            Frame::Refused("no".into()),
        ]
    }

    /// Every frame reads back as it was written.
    #[test]
    fn every_frame_round_trips() {
        for frame in every_frame() {
            let bytes = frame.encode();
            let len = bytes.len();
            assert_eq!(decode(&bytes).unwrap(), Some((frame, len)));
        }
    }

    /// A frame that has not all arrived yet is waited for.
    #[test]
    fn a_partial_frame_asks_for_more() {
        for frame in every_frame() {
            let bytes = frame.encode();
            for end in 0..bytes.len() {
                assert_eq!(decode(&bytes[..end]).unwrap(), None, "{frame:?} at {end}");
            }
        }
    }

    /// Bytes after a frame are left for the next one.
    #[test]
    fn decode_takes_one_frame_off_the_front() {
        let mut bytes = Frame::Stop.encode();
        let first = bytes.len();
        bytes.extend(Frame::Exited.encode());
        assert_eq!(decode(&bytes).unwrap(), Some((Frame::Stop, first)));
    }

    /// A frame longer than the limit is refused before it is read.
    #[test]
    fn a_frame_longer_than_the_limit_is_refused_before_it_is_read() {
        let header = u32::try_from(MAX_FRAME + 1).unwrap().to_be_bytes();
        assert!(decode(&header).is_err());
    }

    /// An unknown tag is an error.
    #[test]
    fn an_unknown_tag_is_refused() {
        assert!(decode(&[0, 0, 0, 1, 99]).is_err());
    }

    /// A frame with no tag is an error.
    #[test]
    fn an_empty_frame_is_refused() {
        assert!(decode(&[0, 0, 0, 0]).is_err());
    }

    /// A frame that must be empty but is not is an error.
    #[test]
    fn a_stop_with_a_body_is_refused() {
        assert!(decode(&[0, 0, 0, 2, 3, 0]).is_err());
    }

    /// A hello from a newer version, with fields this one does not know, still reads.
    #[test]
    fn a_hello_with_unknown_fields_still_reads() {
        let body = br#"{"protocol":2,"emulator":"e","organization":null,"status":"idle","title":"t","command":[],"cwd":"/","cols":1,"rows":1,"later":1}"#;
        let mut bytes = u32::try_from(body.len() + 1)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        bytes.push(2);
        bytes.extend_from_slice(body);
        let (frame, _) = decode(&bytes).unwrap().unwrap();
        assert!(matches!(frame, Frame::HostHello(h) if h.protocol == 2));
    }

    /// The body of a frame, which must be exactly one.
    fn body(frame: &Frame) -> String {
        let bytes = frame.encode();
        let (decoded, used) = decode(&bytes).unwrap().unwrap();
        assert_eq!((&decoded, used), (frame, bytes.len()));
        String::from_utf8(bytes[5..].to_vec()).unwrap()
    }

    /// A client's hello to ask is frozen to the byte, so any version can
    /// list and stop any host.
    #[test]
    fn a_hello_to_ask_is_frozen() {
        let hello = Frame::ClientHello(ClientHello {
            protocol: 1,
            emulator: "e".into(),
            purpose: Purpose::Ask,
        });
        assert_eq!(
            body(&hello),
            r#"{"protocol":1,"emulator":"e","purpose":"ask"}"#
        );
    }

    /// A client's hello to attach is frozen to the byte.
    #[test]
    fn a_hello_to_attach_is_frozen() {
        let hello = Frame::ClientHello(ClientHello {
            protocol: 1,
            emulator: "e".into(),
            purpose: Purpose::Attach {
                cols: 80,
                rows: 24,
                fg: Some(Rgb(1, 2, 3)),
                bg: None,
            },
        });
        assert_eq!(
            body(&hello),
            r#"{"protocol":1,"emulator":"e","purpose":"attach","cols":80,"rows":24,"fg":[1,2,3],"bg":null}"#
        );
    }

    /// The host's hello is frozen to the byte.
    #[test]
    fn a_host_hello_is_frozen() {
        let hello = Frame::HostHello(HostHello {
            protocol: 1,
            emulator: "e".into(),
            organization: Some("acme".into()),
            status: AgentStatus::Blocked,
            title: "t".into(),
            command: vec!["claude".into()],
            cwd: PathBuf::from("/w"),
            cols: 100,
            rows: 30,
        });
        assert_eq!(
            body(&hello),
            r#"{"protocol":1,"emulator":"e","organization":"acme","status":"blocked","title":"t","command":["claude"],"cwd":"/w","cols":100,"rows":30}"#
        );
    }

    /// The frozen frames keep their tags.
    #[test]
    fn the_frozen_frames_keep_their_tags() {
        let frames = every_frame();
        let tags: Vec<u8> = [&frames[0], &frames[2], &frames[3], &frames[4]]
            .iter()
            .map(|f| f.encode()[4])
            .collect();
        assert_eq!(tags, [1, 2, 3, 4]);
    }

    /// A frame goes through a stream and comes out the other end.
    #[tokio::test]
    async fn a_frame_goes_through_a_stream() {
        let (mut a, mut b) = tokio::io::duplex(4096);
        for frame in every_frame() {
            write_frame(&mut a, &frame).await.unwrap();
            assert_eq!(read_frame(&mut b).await.unwrap(), frame);
        }
    }

    /// A stream that claims too long a frame is refused without reading it.
    #[tokio::test]
    async fn a_stream_claiming_too_long_a_frame_is_refused() {
        use tokio::io::AsyncWriteExt;
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&u32::try_from(MAX_FRAME + 1).unwrap().to_be_bytes())
            .await
            .unwrap();
        assert!(read_frame(&mut b).await.is_err());
    }
}
