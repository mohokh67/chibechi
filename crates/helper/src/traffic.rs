//! Reads how many bytes each socket moved over the network, for the download
//! and upload speed of Protected Processes (ADR 0005). It comes from the same
//! kernel control as the socket list ([`sockets`](crate::sockets)). The app
//! reads the user's own Processes itself, with a framework that also counts
//! sockets that close between two reads.
//!
//! The Helper keeps nothing between two reads: it gives each socket's total
//! since it opened, and the app takes the difference. So the bytes a socket
//! moved between the last read and its close are not counted.

use chibechi_core::Unavailable;
use mach2::mach_time::mach_continuous_time;
use serde::{Deserialize, Serialize};

use crate::protocol::MAX_SOCKETS;
use crate::sockets::NetworkStatistics;

/// The byte counts of every socket whose Process still runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrafficList {
    /// When the read began, in ticks of `mach_continuous_time`. A socket
    /// that opened later was not open at the time of this read.
    pub read_at_ticks: u64,
    /// At most [`MAX_SOCKETS`] sockets.
    pub sockets: Vec<SocketTraffic>,
}

/// What one socket moved. It leaves out the socket's addresses, because the
/// speed of a Process does not need them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketTraffic {
    /// A number that stays the same from read to read while the socket is
    /// open.
    pub id: u64,
    /// The Process that holds the socket, by PID and PID version (ADR 0004).
    pub pid: u32,
    pub pid_version: u32,
    /// Bytes received and sent over the network since the socket opened.
    /// Data that stays inside this Mac (loopback) is not counted.
    pub received: u64,
    pub sent: u64,
    /// When the socket opened, in ticks of `mach_continuous_time`.
    pub start_ticks: u64,
}

impl TrafficList {
    /// This list, or why it gives no counts when it holds more than
    /// [`MAX_SOCKETS`] sockets: with a part of them left out, a speed would be
    /// too low and look right.
    pub fn whole(self) -> Result<Self, Unavailable> {
        if self.sockets.len() > MAX_SOCKETS {
            return Err(Unavailable::MacOsError(format!(
                "more than {MAX_SOCKETS} sockets are open"
            )));
        }
        Ok(self)
    }
}

/// The byte counts of every socket the network statistics show this program,
/// read over a connection that closes again at once. As root (the Helper)
/// that is every user's sockets; as a user, only that user's. A socket whose
/// PID went to another Process is left out: its Process has ended. So is one
/// with no open time, because then its id could name a later socket too.
pub fn read_traffic() -> Result<TrafficList, Unavailable> {
    // SAFETY: no preconditions.
    let read_at_ticks = unsafe { mach_continuous_time() };
    let sockets = NetworkStatistics::connect()?
        .updates()?
        .into_iter()
        .filter_map(|update| {
            Some(SocketTraffic {
                id: update.found.lasting_id(),
                pid: update.found.pid,
                pid_version: update.found.pid_version?,
                received: update.network_in,
                sent: update.network_out,
                start_ticks: update.found.start_ticks?,
            })
        })
        .collect();
    Ok(TrafficList {
        read_at_ticks,
        sockets,
    })
}
