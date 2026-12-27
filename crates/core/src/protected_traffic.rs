//! The download and upload speed of Protected Processes. macOS hides them from
//! ChiBeChi, so they come from byte counts the Helper reads as root
//! (ADR 0005).
//!
//! The Helper gives the total of each open socket, and this takes the
//! difference between two reads, socket by socket. A sum per Process would
//! drop when a socket closes, and jump when a Process gets an old socket.

use std::collections::HashMap;
use std::time::Duration;

use crate::{Process, SampleReader, Unavailable, Value};

/// How many bytes each socket moved over the network, as the Helper read it
/// as root.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HelperTraffic {
    /// When the Helper read it, as the time since the Mac started, sleep
    /// included.
    pub read_at: Duration,
    /// Every open socket whose Process still runs.
    pub sockets: Vec<SocketTraffic>,
}

/// What one socket moved over the network since it opened. Data that stays
/// inside this Mac (loopback) is not counted.
#[derive(Debug, Clone, PartialEq)]
pub struct SocketTraffic {
    /// Stays the same from read to read while the socket is open.
    pub id: u64,
    pub owner_pid: u32,
    pub owner_pid_version: u32,
    pub received_bytes: u64,
    pub sent_bytes: u64,
    /// When the socket opened, on the clock of [`HelperTraffic::read_at`].
    pub opened_at: Duration,
}

/// Bytes a socket or a Process received and sent.
#[derive(Clone, Copy, Default)]
struct Bytes {
    received: u64,
    sent: u64,
}

/// Bytes per second of the Process that has a PID, by that PID.
type Speeds = HashMap<u32, OwnerSpeed>;

struct OwnerSpeed {
    pid_version: u32,
    download: f64,
    upload: f64,
}

/// Fills in the network use of Protected Processes from the Helper, while it
/// is watched.
#[derive(Default)]
pub(crate) struct ProtectedTraffic {
    watching: bool,
    /// The Helper's previous read, to measure from: when it was, and the
    /// bytes of each socket then.
    previous: Option<(Duration, HashMap<u64, Bytes>)>,
}

impl ProtectedTraffic {
    /// Whether [`ProtectedTraffic::fill`] asks the Helper. Turning it off
    /// forgets the previous read, so no speed spans the time in between.
    pub(crate) fn watch(&mut self, watch: bool) {
        self.watching = watch;
        if !watch {
            self.previous = None;
        }
    }

    /// Sets the download and upload speed of each Protected Process in
    /// `processes` from the Helper. Without an answer, each one that needs the
    /// Helper says why. It asks only for a Sample that has network use, so
    /// never while the reader reads none.
    pub(crate) fn fill(
        &mut self,
        processes: &mut Value<Vec<Process>>,
        reader: &mut impl SampleReader,
    ) {
        // First, so other pages do not pay for the walk over every Process.
        if !self.watching {
            return;
        }
        let Value::Available(processes) = processes else {
            return;
        };
        let mut protected: Vec<&mut Process> = processes
            .iter_mut()
            .filter(|process| {
                process.is_protected()
                    && process.download_bytes_per_second
                        != Value::Unavailable(Unavailable::NotWatched)
            })
            .collect();
        if protected.is_empty() {
            return;
        }
        let speeds = match reader.helper_traffic() {
            Value::Available(traffic) => self.speeds(traffic),
            Value::Unavailable(reason) => {
                self.previous = None;
                Err(reason)
            }
        };
        match speeds {
            // Also over a speed the Platform gave: its own read can hold a
            // part of the sockets of a Protected Process.
            Ok(speeds) => {
                for process in protected {
                    (
                        process.download_bytes_per_second,
                        process.upload_bytes_per_second,
                    ) = speeds_of(process, &speeds);
                }
            }
            Err(reason) => {
                for value in protected.iter_mut().flat_map(|process| {
                    [
                        &mut process.download_bytes_per_second,
                        &mut process.upload_bytes_per_second,
                    ]
                }) {
                    if *value == Value::Unavailable(Unavailable::NeedsHelper) {
                        *value = Value::Unavailable(reason.clone());
                    }
                }
            }
        }
    }

    /// The speeds since the previous read, and `traffic` as the previous read
    /// of the next one.
    fn speeds(&mut self, traffic: HelperTraffic) -> Result<Speeds, Unavailable> {
        let newest = traffic
            .sockets
            .iter()
            .map(|socket| (socket.id, socket.bytes()))
            .collect();
        let (previous_at, before) = self
            .previous
            .replace((traffic.read_at, newest))
            .ok_or(Unavailable::NeedsEarlierSample)?;
        let seconds = traffic.read_at.saturating_sub(previous_at).as_secs_f64();
        if seconds <= 0.0 {
            return Err(Unavailable::NeedsEarlierSample);
        }
        let mut speeds = Speeds::new();
        for socket in &traffic.sockets {
            let now = socket.bytes();
            let before = match before.get(&socket.id) {
                Some(before) => *before,
                // It moved all its bytes since the previous read.
                None if socket.opened_at > previous_at => Bytes::default(),
                // It was open then, but the previous read did not have it
                // under this Process. Nobody knows when its bytes moved, so
                // it counts from now on.
                None => now,
            };
            let speed = speeds.entry(socket.owner_pid).or_insert(OwnerSpeed {
                pid_version: socket.owner_pid_version,
                download: 0.0,
                upload: 0.0,
            });
            speed.download += now.received.saturating_sub(before.received) as f64 / seconds;
            speed.upload += now.sent.saturating_sub(before.sent) as f64 / seconds;
        }
        Ok(speeds)
    }
}

impl SocketTraffic {
    fn bytes(&self) -> Bytes {
        Bytes {
            received: self.received_bytes,
            sent: self.sent_bytes,
        }
    }
}

/// The download and upload speed of exactly `process`: 0 when it has no
/// socket, and not measured when its PID went to another Process, or it ran
/// another program, between the Sample and the Helper's read (ADR 0004).
fn speeds_of(process: &Process, speeds: &Speeds) -> (Value<f64>, Value<f64>) {
    let speed = match (process.pid_version.available(), speeds.get(&process.pid)) {
        (Some(pid_version), Some(speed)) if speed.pid_version == *pid_version => {
            Some((speed.download, speed.upload))
        }
        (Some(_), None) => Some((0.0, 0.0)),
        _ => None,
    };
    match speed {
        Some((download, upload)) => (Value::Available(download), Value::Available(upload)),
        None => (
            Value::Unavailable(Unavailable::NeedsEarlierSample),
            Value::Unavailable(Unavailable::NeedsEarlierSample),
        ),
    }
}
