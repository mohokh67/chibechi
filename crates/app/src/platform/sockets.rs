//! Reads the socket list: the sockets of the user's own Processes with the
//! network statistics reader it shares with the Helper
//! (`chibechi_helper::sockets`), and through the Helper, as root, the
//! sockets of every user. Without the Helper, the Helper's list stays
//! "needs the Helper" (Limited Mode, ADR 0006).

use std::time::{Duration, SystemTime};

use chibechi_core::{HelperSockets, Socket, SocketId, Timestamp, Unavailable, Value};
use chibechi_helper::protocol::ProtocolError;
use chibechi_helper::sockets::{Found, NetworkStatistics};
use chibechi_helper::{Client, ClientError};

use super::processes::nanos_per_tick;

/// The generation of every socket of the Helper's list. The Helper numbers
/// each socket by what stays the same while it is open, and the app's own
/// connections count from 1, so their ids never meet.
const HELPER_GENERATION: u64 = 0;

/// Reads the socket list while the UI watches it. It keeps its connection
/// to the network statistics between Samples, so each socket keeps its id.
pub(super) struct SocketReader {
    watching: bool,
    /// The connection, or `None` until the next Sample connects again.
    connection: Option<NetworkStatistics>,
    /// How many times it connected. Each connection numbers its sources
    /// from 1 again, so this tells their ids apart.
    generation: u64,
    /// Nanoseconds per tick of the Mach clock, the unit of open times.
    nanos_per_tick: Result<f64, Unavailable>,
    /// Asks the Helper for the socket list of every user. It reaches the
    /// Helper only at the first ask.
    helper: Client,
}

impl SocketReader {
    pub(super) fn new() -> Self {
        Self {
            watching: false,
            connection: None,
            generation: 0,
            nanos_per_tick: nanos_per_tick(),
            helper: Client::new(),
        }
    }

    /// Starts or stops reading the list. Stopping closes the connection, so
    /// the kernel stops following sockets for ChiBeChi.
    pub(super) fn watch(&mut self, watch: bool) {
        self.watching = watch;
        if !watch {
            self.connection = None;
        }
    }

    /// Every TCP and UDP socket of the user's own Processes, or why macOS
    /// gave no list. Until the UI watches the list, it waits for a later
    /// Sample.
    pub(super) fn read(&mut self) -> Value<Vec<Socket>> {
        if !self.watching {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        let now = SystemTime::now();
        let connection = match &mut self.connection {
            Some(connection) => connection,
            None => match NetworkStatistics::connect() {
                Ok(connection) => {
                    self.generation += 1;
                    self.connection.insert(connection)
                }
                Err(reason) => return Value::Unavailable(reason),
            },
        };
        match connection.sockets() {
            Ok(sockets) => Value::Available(
                sockets
                    .into_iter()
                    .map(|socket| self.socket(socket, self.generation, now))
                    .collect(),
            ),
            Err(reason) => {
                // Connect again at the next Sample.
                self.connection = None;
                Value::Unavailable(reason)
            }
        }
    }

    /// Every user's sockets, as the Helper read them with root rights, or
    /// why it gave none ([`no_list`]). The Helper's errors are not logged.
    pub(super) fn read_through_helper(&mut self) -> Value<HelperSockets> {
        let now = SystemTime::now();
        match self.helper.read_sockets() {
            Ok(Ok(list)) => Value::Available(HelperSockets {
                sockets: list
                    .sockets
                    .into_iter()
                    .map(|socket| self.socket(socket, HELPER_GENERATION, now))
                    .collect(),
                cut_short: list.cut_short,
            }),
            // The Helper answered, but macOS gave it no list.
            Ok(Err(reason)) => Value::Unavailable(reason),
            Err(error) => Value::Unavailable(no_list(&error)),
        }
    }

    fn socket(&self, found: Found, generation: u64, now: SystemTime) -> Socket {
        Socket {
            id: SocketId {
                generation,
                number: found.id,
            },
            protocol: found.protocol,
            local: found.local,
            remote: found.remote,
            owner_pid: found.pid,
            owner_pid_version: found.pid_version,
            bytes_in: Value::Available(found.bytes_in as f64),
            bytes_out: Value::Available(found.bytes_out as f64),
            opened_at: self.opened_at(found.age_ticks, now),
        }
    }

    fn opened_at(&self, age_ticks: Option<u64>, now: SystemTime) -> Value<Timestamp> {
        let nanos_per_tick = match &self.nanos_per_tick {
            Ok(nanos_per_tick) => *nanos_per_tick,
            Err(reason) => return Value::Unavailable(reason.clone()),
        };
        let opened_at = age_ticks
            .map(|ticks| Duration::from_nanos((ticks as f64 * nanos_per_tick) as u64))
            .and_then(|age| now.checked_sub(age));
        match opened_at {
            Some(opened_at) => Value::Available(Timestamp::from(opened_at)),
            None => Value::Unavailable(Unavailable::MacOsError(String::from(
                "macOS did not say when the socket opened",
            ))),
        }
    }
}

/// Why the Helper's list is missing after `error`. Only the Helper itself
/// says that the user is not an admin, so no other failure, such as no
/// Helper, an older one or no answer in time, asks for an admin account.
fn no_list(error: &ClientError) -> Unavailable {
    match error {
        ClientError::Protocol(ProtocolError::NotYourSockets { .. }) => Unavailable::NeedsAdmin,
        _ => Unavailable::NeedsHelper,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_refusal_because_the_user_is_not_an_admin_needs_an_admin() {
        let refused = ClientError::Protocol(ProtocolError::NotYourSockets { uid: 502 });
        assert_eq!(no_list(&refused), Unavailable::NeedsAdmin);

        for error in [
            ClientError::NotInstalled,
            ClientError::Waiting,
            ClientError::Closed,
            ClientError::NotTheHelper,
            ClientError::TimedOut,
            // An older Helper.
            ClientError::Protocol(ProtocolError::WrongVersion { version: 1 }),
            ClientError::Protocol(ProtocolError::TooManySockets { count: 20_000 }),
        ] {
            assert_eq!(no_list(&error), Unavailable::NeedsHelper, "{error}");
        }
    }
}
