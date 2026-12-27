//! The messages between the app and the Helper, and the checks each side
//! makes on what it receives.
//!
//! A message is JSON, `{"version": 5, "body": ...}`, carried as one XPC data
//! value. Each side reads only messages of [`VERSION`] and up to a size limit,
//! and refuses any field it does not know.

use std::collections::HashSet;
use std::ffi::CStr;
use std::fmt;

use chibechi_core::{ActionError, ProcessAction, Unavailable, is_critical_pid};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::detail::Detail;
use crate::libproc::Usage;
use crate::sockets::Found;
use crate::traffic::TrafficList;

/// The key of the request data in an XPC message.
pub(crate) const REQUEST_KEY: &CStr = c"request";
/// The key of the reply data in an XPC reply.
pub(crate) const REPLY_KEY: &CStr = c"reply";

/// The version of the messages. The app and the Helper ship in one bundle, so
/// they always match unless an old Helper still runs after an update.
///
/// The core's `ProcessAction`, `ActionError` and `Protocol` are part of the
/// messages, so a change to any of them changes them too.
pub const VERSION: u32 = 5;

/// The highest PID macOS gives a Process (`PID_MAX` in the kernel).
pub const MAX_PID: u32 = 99_999;

/// The most PIDs one request may name: about twice `kern.maxproc` (8,000 on a
/// 32 GB Mac), the most Processes macOS runs at once.
pub const MAX_PIDS: usize = 16_384;

/// The largest request the Helper reads, in bytes: enough for [`MAX_PIDS`].
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;

/// The largest reply the app reads, in bytes: enough for the usage of
/// [`MAX_PIDS`] Processes. The Helper refuses to send a larger one.
pub const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;

/// The most sockets one [`SocketList`] or [`TrafficList`] holds. A socket
/// takes at most about 350 bytes of JSON, so a full list stays under
/// [`MAX_REPLY_BYTES`]. A Mac has a few hundred to a few thousand sockets
/// open.
pub const MAX_SOCKETS: usize = 16_384;

/// What the app asks the Helper to do.
///
/// The Helper has exactly two jobs (ADR 0002): reading Protected Process data
/// ([`Request::ReadUsage`], [`Request::ReadDetail`],
/// [`Request::ReadSockets`] and [`Request::ReadTraffic`]) and Process Actions
/// on Protected Processes ([`Request::RunAction`]). It does nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Read the usage of these Processes, each named once.
    ReadUsage { pids: Vec<u32> },
    /// Run one of the five Process Actions on exactly the Process with this
    /// PID and PID version (ADR 0004). The Helper runs it only for an admin,
    /// and never on a Critical Process.
    RunAction {
        pid: u32,
        pid_version: u32,
        action: ProcessAction,
    },
    /// Read the Process Detail of exactly the Process with this PID and PID
    /// version, which the user opened.
    ReadDetail { pid: u32, pid_version: u32 },
    /// Read the socket list of every user, which holds the Listening Ports
    /// and Connections of Protected Processes. The Helper answers only an
    /// admin (ADR 0006). It names no field, and no field is allowed.
    ReadSockets {},
    /// Read how many bytes each socket of every user moved over the network,
    /// for the download and upload speed of Protected Processes. The Helper
    /// answers only an admin (ADR 0005). It names no field, and no field is
    /// allowed.
    ReadTraffic {},
}

/// The Helper's answer to one [`Request`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// The usage of each Process of a [`Request::ReadUsage`], in the order
    /// the request named them.
    Usage(Vec<ProcessUsage>),
    /// What came of a [`Request::RunAction`]: the signal was sent, or why
    /// nothing was sent.
    Action(Result<(), ActionError>),
    /// The Process Detail of a [`Request::ReadDetail`], or `None` when the
    /// PID names another Process by now, or the Process runs another
    /// program.
    Detail(Option<Detail>),
    /// The socket list of a [`Request::ReadSockets`], or why macOS did not
    /// give it even to root.
    Sockets(Result<SocketList, Unavailable>),
    /// The byte counts of a [`Request::ReadTraffic`], or why there are none.
    Traffic(Result<TrafficList, Unavailable>),
    /// The Helper did not run the request, because it broke a rule.
    Refused(ProtocolError),
}

/// The usage of one Process, or why macOS did not give it even to root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessUsage {
    pub pid: u32,
    pub usage: Result<Usage, Unavailable>,
}

/// The socket list of every user, as the Helper read it with root rights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketList {
    /// At most [`MAX_SOCKETS`] sockets, each with an id that stays the same
    /// from read to read while it is open
    /// ([`read_sockets`](crate::sockets::read_sockets)).
    pub sockets: Vec<Found>,
    /// Whether the Helper left sockets out, to stay under [`MAX_SOCKETS`].
    pub cut_short: bool,
}

impl SocketList {
    /// The list of `sockets`: Listening Ports first, then Connections, then
    /// sockets the Ports page does not show, each in the order read. It is
    /// cut to the first [`MAX_SOCKETS`] when there are more, and then marked
    /// cut short, so Connections go before any Listening Port does.
    pub fn capped(mut sockets: Vec<Found>) -> Self {
        // A stable sort: `None` (no list) goes last.
        sockets.sort_by_cached_key(|socket| {
            let list = socket.port_list();
            (list.is_none(), list)
        });
        let cut_short = sockets.len() > MAX_SOCKETS;
        sockets.truncate(MAX_SOCKETS);
        Self { sockets, cut_short }
    }
}

/// Why a message was not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolError {
    TooLarge {
        bytes: usize,
        limit: usize,
    },
    /// Not JSON, or not the shape of a message.
    Malformed(String),
    WrongVersion {
        version: u32,
    },
    TooManyPids {
        count: usize,
    },
    PidOutOfRange {
        pid: u32,
    },
    RepeatedPid {
        pid: u32,
    },
    /// A reply that does not answer for exactly the Processes asked about.
    WrongProcesses,
    /// A reply of another kind than the request, such as usage for a
    /// Process Action.
    WrongReply,
    /// A Process Action on a Critical Process, which ChiBeChi never runs.
    CriticalProcess {
        pid: u32,
    },
    /// A Process Action asked by a user who is not an admin of this Mac.
    NotAdmin {
        uid: u32,
    },
    /// A caller that is not an admin asked for the Process Detail of
    /// another user's Process.
    NotYourProcess {
        pid: u32,
    },
    /// A user who is not an admin of this Mac asked for the socket list, or
    /// the byte counts, of every user.
    NotYourSockets {
        uid: u32,
    },
    /// A list of sockets longer than [`MAX_SOCKETS`].
    TooManySockets {
        count: usize,
    },
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtocolError::TooLarge { bytes, limit } => {
                write!(f, "the message is {bytes} bytes, more than {limit}")
            }
            ProtocolError::Malformed(error) => write!(f, "the message is malformed ({error})"),
            ProtocolError::WrongVersion { version } => write!(
                f,
                "the message is version {version}, not {VERSION}: \
                 the app and the Helper are different versions"
            ),
            ProtocolError::TooManyPids { count } => {
                write!(
                    f,
                    "the request names {count} Processes, more than {MAX_PIDS}"
                )
            }
            ProtocolError::PidOutOfRange { pid } => {
                write!(f, "{pid} is not a PID: PIDs go up to {MAX_PID}")
            }
            ProtocolError::RepeatedPid { pid } => {
                write!(f, "the request names PID {pid} more than once")
            }
            ProtocolError::WrongProcesses => {
                f.write_str("the reply is not about the Processes asked about")
            }
            ProtocolError::WrongReply => f.write_str("the reply does not answer the request"),
            ProtocolError::CriticalProcess { pid } => write!(
                f,
                "PID {pid} is a Critical Process, which ChiBeChi never acts on"
            ),
            ProtocolError::NotAdmin { uid } => write!(
                f,
                "only an admin can act on Protected Processes, and user {uid} is not one"
            ),
            ProtocolError::NotYourProcess { pid } => write!(
                f,
                "only an admin may read the Process Detail of PID {pid}, \
                 a Process of another user"
            ),
            ProtocolError::NotYourSockets { uid } => write!(
                f,
                "only an admin may read the sockets of other users, and user {uid} is not one"
            ),
            ProtocolError::TooManySockets { count } => write!(
                f,
                "the reply lists {count} sockets, more than {MAX_SOCKETS}"
            ),
        }
    }
}

impl std::error::Error for ProtocolError {}

/// A message on the wire.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message<T> {
    version: u32,
    body: T,
}

/// Writes a request, for the app to send.
pub fn encode_request(request: &Request) -> Vec<u8> {
    encode(request)
}

/// Reads a request the Helper received, and checks that it keeps every rule.
/// It comes from another program, so nothing in it is trusted: a Process
/// Action names a valid PID, and never a Critical Process, whatever the app
/// checked before. Whether the caller may ask is checked apart, from the
/// connection.
pub fn decode_request(bytes: &[u8]) -> Result<Request, ProtocolError> {
    let request = decode(bytes, MAX_REQUEST_BYTES)?;
    match &request {
        Request::ReadUsage { pids } => check_pids(pids)?,
        Request::RunAction { pid, .. } => check_action_target(*pid)?,
        Request::ReadDetail { pid, .. } => check_pids(&[*pid])?,
        Request::ReadSockets {} | Request::ReadTraffic {} => {}
    }
    Ok(request)
}

/// Writes a reply, for the Helper to send.
pub fn encode_reply(reply: &Reply) -> Vec<u8> {
    encode(reply)
}

/// Reads the Helper's reply to `request`, and checks that it answers exactly
/// that request.
pub fn decode_reply(bytes: &[u8], request: &Request) -> Result<Reply, ProtocolError> {
    let reply = decode(bytes, MAX_REPLY_BYTES)?;
    match (request, &reply) {
        (_, Reply::Refused(_))
        | (Request::RunAction { .. }, Reply::Action(_))
        | (Request::ReadDetail { .. }, Reply::Detail(_)) => {}
        (Request::ReadUsage { pids }, Reply::Usage(usages)) => {
            if !usages
                .iter()
                .map(|usage| usage.pid)
                .eq(pids.iter().copied())
            {
                return Err(ProtocolError::WrongProcesses);
            }
        }
        (Request::ReadSockets {}, Reply::Sockets(list)) => {
            check_socket_count(list.as_ref().map_or(0, |list| list.sockets.len()))?;
        }
        (Request::ReadTraffic {}, Reply::Traffic(list)) => {
            check_socket_count(list.as_ref().map_or(0, |list| list.sockets.len()))?;
        }
        // A reply of another kind answers another request.
        _ => return Err(ProtocolError::WrongReply),
    }
    Ok(reply)
}

fn check_socket_count(count: usize) -> Result<(), ProtocolError> {
    if count > MAX_SOCKETS {
        return Err(ProtocolError::TooManySockets { count });
    }
    Ok(())
}

fn check_action_target(pid: u32) -> Result<(), ProtocolError> {
    if pid > MAX_PID {
        return Err(ProtocolError::PidOutOfRange { pid });
    }
    if is_critical_pid(pid) {
        return Err(ProtocolError::CriticalProcess { pid });
    }
    Ok(())
}

fn check_pids(pids: &[u32]) -> Result<(), ProtocolError> {
    if pids.len() > MAX_PIDS {
        return Err(ProtocolError::TooManyPids { count: pids.len() });
    }
    let mut seen = HashSet::with_capacity(pids.len());
    for &pid in pids {
        if pid > MAX_PID {
            return Err(ProtocolError::PidOutOfRange { pid });
        }
        if !seen.insert(pid) {
            return Err(ProtocolError::RepeatedPid { pid });
        }
    }
    Ok(())
}

fn encode(body: &impl Serialize) -> Vec<u8> {
    let message = Message {
        version: VERSION,
        body,
    };
    serde_json::to_vec(&message).expect("messages are plain data, which always encodes")
}

fn decode<T: DeserializeOwned>(bytes: &[u8], limit: usize) -> Result<T, ProtocolError> {
    if bytes.len() > limit {
        return Err(ProtocolError::TooLarge {
            bytes: bytes.len(),
            limit,
        });
    }
    let malformed = |error: serde_json::Error| ProtocolError::Malformed(error.to_string());
    // Read the version first: a message of another version may not have the
    // shape of this version's messages.
    let message: Message<serde_json::Value> = serde_json::from_slice(bytes).map_err(malformed)?;
    if message.version != VERSION {
        return Err(ProtocolError::WrongVersion {
            version: message.version,
        });
    }
    serde_json::from_value(message.body).map_err(malformed)
}
