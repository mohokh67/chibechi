//! The app's side of the XPC connection: asks the installed Helper for
//! Protected Process data (usage, Process Detail, the socket list and
//! network byte counts), and to run Process Actions on Protected Processes.

use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use chibechi_core::{ActionError, ActionTarget, ProcessAction, Unavailable};

use crate::config::HELPER_IDENTIFIER;
use crate::detail::Detail;
use crate::libproc::Usage;
use crate::protocol::{self, ProtocolError, REPLY_KEY, REQUEST_KEY, Reply, Request, SocketList};
use crate::requirement::{PeerRequirement, RequirementError};
use crate::traffic::TrafficList;
use crate::xpc::{Connection, Dictionary, ErrorKind, Event};

/// How long the app waits for a reply. Sampling waits for it, so a Helper that
/// hangs must not hang the app.
const REPLY_TIMEOUT: Duration = Duration::from_millis(500);

/// How long the app waits after the Helper failed to answer before it asks
/// again, so a missing Helper costs nothing while ChiBeChi samples.
const RETRY_INTERVAL: Duration = Duration::from_secs(10);

/// Asks the installed Helper for data. It checks that the service it reaches
/// is signed as the Helper, and reads every reply as untrusted input.
pub struct Client {
    /// What the Helper must be signed as, or why ChiBeChi cannot check it.
    requirement: Result<PeerRequirement, RequirementError>,
    connection: Option<Connection>,
    /// After the Helper failed to answer, when to ask it again.
    retry_at: Option<Instant>,
}

/// Why the Helper gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// ChiBeChi cannot check the Helper's signature.
    Requirement(RequirementError),
    /// The Helper failed to answer a moment ago; ChiBeChi asks again soon.
    Waiting,
    /// No Helper answers: it is not installed, or not approved yet.
    NotInstalled,
    /// The Helper closed the connection: it turned this program away, or it
    /// stopped.
    Closed,
    /// The service is not signed as the Helper.
    NotTheHelper,
    TimedOut,
    /// The Helper refused the request, or its reply broke a rule.
    Protocol(ProtocolError),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Requirement(error) => error.fmt(f),
            ClientError::Waiting => f.write_str("the Helper did not answer a moment ago"),
            ClientError::NotInstalled => {
                f.write_str("no Helper answers: it is not installed, or not approved yet")
            }
            ClientError::Closed => f.write_str(
                "the Helper closed the connection: it turned this program away, or it stopped",
            ),
            ClientError::NotTheHelper => f.write_str("the service is not signed as the Helper"),
            ClientError::TimedOut => {
                write!(f, "the Helper did not answer within {REPLY_TIMEOUT:?}")
            }
            ClientError::Protocol(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ClientError {}

impl Client {
    /// A client of the installed Helper. It reaches the Helper only when it
    /// first asks something.
    pub fn new() -> Self {
        Self {
            requirement: PeerRequirement::chibechi_helper(),
            connection: None,
            retry_at: None,
        }
    }

    /// A client of `connection`, whose other end must meet `requirement`.
    #[cfg(test)]
    pub(crate) fn of(connection: Connection, requirement: PeerRequirement) -> Self {
        Self {
            connection: Some(open(connection, &requirement).expect("XPC takes the requirement")),
            requirement: Ok(requirement),
            retry_at: None,
        }
    }

    /// The usage of each Process in `pids`, as the Helper read it with root
    /// rights, or why the Helper gave no answer.
    pub fn read_usage(
        &mut self,
        pids: &[u32],
    ) -> Result<HashMap<u32, Result<Usage, Unavailable>>, ClientError> {
        let request = Request::ReadUsage {
            pids: pids.to_vec(),
        };
        match self.ask(&request)? {
            Reply::Usage(usages) => Ok(usages
                .into_iter()
                .map(|usage| (usage.pid, usage.usage))
                .collect()),
            Reply::Refused(error) => Err(ClientError::Protocol(error)),
            Reply::Action(_) | Reply::Detail(_) | Reply::Sockets(_) | Reply::Traffic(_) => {
                Err(ClientError::Protocol(ProtocolError::WrongReply))
            }
        }
    }

    /// The socket list of every user, as the Helper read it with root
    /// rights, or why macOS did not give it even to root; else why the
    /// Helper gave no answer. A caller that is not an admin gets
    /// [`ProtocolError::NotYourSockets`].
    pub fn read_sockets(&mut self) -> Result<Result<SocketList, Unavailable>, ClientError> {
        match self.ask(&Request::ReadSockets {})? {
            Reply::Sockets(list) => Ok(list),
            Reply::Refused(error) => Err(ClientError::Protocol(error)),
            _ => Err(ClientError::Protocol(ProtocolError::WrongReply)),
        }
    }

    /// How many bytes each socket of every user moved over the network, as
    /// the Helper read it with root rights, or why there are no counts; else
    /// why the Helper gave no answer. A caller that is not an admin gets
    /// [`ProtocolError::NotYourSockets`].
    pub fn read_traffic(&mut self) -> Result<Result<TrafficList, Unavailable>, ClientError> {
        match self.ask(&Request::ReadTraffic {})? {
            Reply::Traffic(list) => Ok(list),
            Reply::Refused(error) => Err(ClientError::Protocol(error)),
            _ => Err(ClientError::Protocol(ProtocolError::WrongReply)),
        }
    }

    /// Runs `action` on exactly the Process `target`, with the Helper's root
    /// rights. Returns [`ActionError::NeedsHelper`] when no Helper answers,
    /// and [`ActionError::Helper`] when the Helper refused the request or its
    /// reply broke a rule.
    pub fn run_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        let request = Request::RunAction {
            pid: target.pid,
            pid_version: target.pid_version,
            action,
        };
        match self.ask(&request) {
            Ok(Reply::Action(result)) => result,
            Ok(Reply::Refused(error)) => Err(ActionError::Helper(error.to_string())),
            Ok(Reply::Usage(_) | Reply::Detail(_) | Reply::Sockets(_) | Reply::Traffic(_)) => {
                Err(ActionError::Helper(ProtocolError::WrongReply.to_string()))
            }
            Err(
                ClientError::Requirement(_)
                | ClientError::Waiting
                | ClientError::NotInstalled
                | ClientError::Closed,
            ) => Err(ActionError::NeedsHelper),
            Err(error) => Err(ActionError::Helper(error.to_string())),
        }
    }

    /// The Process Detail of exactly the Process `pid` with `pid_version`,
    /// as the Helper read it with root rights, or `None` when the PID names
    /// another Process by now, or the Process runs another program. Nothing
    /// of it is kept here: the environment can hold passwords and keys.
    pub fn read_detail(
        &mut self,
        pid: u32,
        pid_version: u32,
    ) -> Result<Option<Detail>, ClientError> {
        match self.ask(&Request::ReadDetail { pid, pid_version })? {
            Reply::Detail(detail) => Ok(detail),
            Reply::Refused(error) => Err(ClientError::Protocol(error)),
            Reply::Usage(_) | Reply::Action(_) | Reply::Sockets(_) | Reply::Traffic(_) => {
                Err(ClientError::Protocol(ProtocolError::WrongReply))
            }
        }
    }

    fn ask(&mut self, request: &Request) -> Result<Reply, ClientError> {
        if self.retry_at.is_some_and(|at| Instant::now() < at) {
            return Err(ClientError::Waiting);
        }
        let reply = self.send(request);
        self.retry_at = match reply {
            Ok(_) => None,
            Err(_) => {
                // Start afresh next time: the Helper may be installed, or
                // restarted, by then.
                self.connection = None;
                Some(Instant::now() + RETRY_INTERVAL)
            }
        };
        reply
    }

    fn send(&mut self, request: &Request) -> Result<Reply, ClientError> {
        let connection = match &mut self.connection {
            Some(connection) => connection,
            empty => {
                let requirement = self
                    .requirement
                    .as_ref()
                    .map_err(|error| ClientError::Requirement(error.clone()))?;
                empty.insert(open(Connection::to_daemon(HELPER_IDENTIFIER), requirement)?)
            }
        };
        let message = Dictionary::with_data(REQUEST_KEY, &protocol::encode_request(request));
        let (sender, receiver) = mpsc::channel();
        connection.get().send_with_reply(&message, move |event| {
            let reply = match event {
                Event::Message(reply) => {
                    reply.data(REPLY_KEY).map(<[u8]>::to_vec).ok_or_else(|| {
                        ClientError::Protocol(ProtocolError::Malformed(String::from(
                            "the reply has no data",
                        )))
                    })
                }
                Event::Error(ErrorKind::Invalid) => Err(ClientError::NotInstalled),
                Event::Error(ErrorKind::Interrupted) => Err(ClientError::Closed),
                Event::Error(ErrorKind::PeerForbidden) => Err(ClientError::NotTheHelper),
                Event::Error(ErrorKind::Other) | Event::Connection(_) => Err(ClientError::Closed),
            };
            // Nobody receives it when the app stopped waiting.
            let _ = sender.send(reply);
        });
        let bytes = receiver
            .recv_timeout(REPLY_TIMEOUT)
            .map_err(|_| ClientError::TimedOut)??;
        protocol::decode_reply(&bytes, request).map_err(ClientError::Protocol)
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts `connection`, with XPC checking each reply against `requirement`.
fn open(connection: Connection, requirement: &PeerRequirement) -> Result<Connection, ClientError> {
    // When XPC cannot set the requirement it checks nothing, so nothing would
    // prove that the other end is the Helper.
    if connection.get().require(requirement).is_err() {
        connection.get().close();
        return Err(ClientError::NotTheHelper);
    }
    // Errors also reach the reply handler of each message, which handles them.
    connection.get().set_event_handler(|_| {});
    connection.get().resume();
    Ok(connection)
}
