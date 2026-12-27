//! Reads how many bytes the sockets of Protected Processes moved, through the
//! Helper. macOS hides them from ChiBeChi (ADR 0005). The speeds of the
//! user's own Processes come from `network::statistics` instead.

use std::time::Duration;

use chibechi_core::{HelperTraffic, SocketTraffic, Unavailable, Value};
use chibechi_helper::Client;

use super::processes::nanos_per_tick;

pub(super) struct ProtectedTrafficReader {
    /// Asks the Helper. It reaches the Helper only at the first ask.
    helper: Client,
    /// Nanoseconds per tick of the Mach clock, the unit of the Helper's
    /// times.
    nanos_per_tick: Result<f64, Unavailable>,
}

impl ProtectedTrafficReader {
    pub(super) fn new() -> Self {
        Self {
            helper: Client::new(),
            nanos_per_tick: nanos_per_tick(),
        }
    }

    /// The byte counts of every user's sockets, as the Helper reads them now
    /// with root rights. In Limited Mode, with an older Helper, or when the
    /// Helper refuses (the user is not an admin), it is
    /// [`Unavailable::NeedsHelper`]; the Helper's errors are not logged.
    pub(super) fn read(&mut self) -> Value<HelperTraffic> {
        let nanos_per_tick = match &self.nanos_per_tick {
            Ok(nanos_per_tick) => *nanos_per_tick,
            Err(reason) => return Value::Unavailable(reason.clone()),
        };
        let since_start = |ticks: u64| Duration::from_nanos((ticks as f64 * nanos_per_tick) as u64);
        match self.helper.read_traffic() {
            Ok(Ok(list)) => Value::Available(HelperTraffic {
                read_at: since_start(list.read_at_ticks),
                sockets: list
                    .sockets
                    .into_iter()
                    .map(|socket| SocketTraffic {
                        id: socket.id,
                        owner_pid: socket.pid,
                        owner_pid_version: socket.pid_version,
                        received_bytes: socket.received,
                        sent_bytes: socket.sent,
                        opened_at: since_start(socket.start_ticks),
                    })
                    .collect(),
            }),
            // The Helper answered, but macOS gave it no counts.
            Ok(Err(reason)) => Value::Unavailable(reason),
            Err(_) => Value::Unavailable(Unavailable::NeedsHelper),
        }
    }
}
