//! The Sample: one snapshot of every metric at one moment.

use std::fmt;
use std::io::{self, BufRead, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Socket, Volume};

/// One snapshot of every metric at one moment.
///
/// A Sample file holds Samples as JSON Lines (one Sample per line). Every
/// section except the timestamp is optional in a file: a section or value that
/// is missing reads as [`Unavailable::NotRecorded`]. So a file saved by an
/// older version stays readable when later versions add metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// When the Sample was taken.
    pub timestamp: Timestamp,
    /// System-wide CPU metrics.
    #[serde(default)]
    pub cpu: Cpu,
    /// Every Process that was running.
    #[serde(default)]
    pub processes: Value<Vec<Process>>,
    /// The TCP and UDP sockets over IPv4 and IPv6 that the Platform can
    /// read. Ports data is live only, so a Sample file never holds it: no log
    /// of what the Mac connected to stays on disk.
    #[serde(skip)]
    pub sockets: Value<Vec<Socket>>,
}

/// System-wide CPU metrics.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cpu {
    /// How busy all cores are together, from 0 (idle) to 100 (every core busy).
    pub total_load_percent: Value<f64>,
}

/// One running Process at the moment of a Sample.
///
/// Every metric value is an `f64`, so each one formats and sorts the same
/// way. macOS hides most metrics of Protected Processes from ChiBeChi, so
/// those values are [`Unavailable::NeedsHelper`], never 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Process {
    /// The Process ID: unique among the Processes running at one moment.
    pub pid: u32,
    /// Tells this Process apart from every other Process that had the same
    /// PID. macOS changes it when it gives the PID to a new Process, and when
    /// the Process starts running another program. A Process Action names
    /// the PID and this number, so it never reaches another Process.
    #[serde(default)]
    pub pid_version: Value<u32>,
    /// The name of the program, such as "Safari" or "kernel_task".
    pub name: String,
    /// The user account the Process runs as, such as "root".
    pub user: String,
    /// Whether this is a Protected Process: it runs as a user other than the
    /// one ChiBeChi runs as.
    #[serde(default)]
    pub protected: Value<bool>,
    /// The kind of volume that holds the program file.
    #[serde(default)]
    pub volume: Value<Volume>,
    /// Where the program file is on disk.
    #[serde(default)]
    pub path: Value<String>,
    /// Whether the Process is Suspended: frozen in place until it is Resumed.
    #[serde(default)]
    pub suspended: Value<bool>,
    /// The PID of the Process that started this one. When that Process
    /// ends, macOS gives this one to launchd (PID 1), so the PID always
    /// names a Process that runs at the moment of the Sample.
    #[serde(default)]
    pub parent_pid: Value<u32>,
    /// The PID of the Process that macOS holds responsible for this one,
    /// such as the App that started a helper or asked for an XPC service.
    /// It is the Process's own PID when it is responsible for itself, as an
    /// App is.
    #[serde(default)]
    pub responsible_pid: Value<u32>,
    /// When the Process started. Unlike the PID version, it stays the same
    /// when the Process runs another program, so it tells which of two
    /// Processes began first.
    #[serde(default)]
    pub started_at: Value<Timestamp>,
    /// CPU use since the previous Sample, where 100 is one core busy all the
    /// time. A Process that uses several cores at once goes above 100.
    #[serde(default)]
    pub cpu_percent: Value<f64>,
    /// The memory footprint in bytes: the memory only this Process uses,
    /// compressed memory included, as in Activity Monitor's Memory column.
    #[serde(default)]
    pub memory_bytes: Value<f64>,
    /// How many threads the Process runs.
    #[serde(default)]
    pub threads: Value<f64>,
}

/// A moment in time, in milliseconds since the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(u64);

impl Timestamp {
    /// The time from `earlier` to `self`, or zero if `earlier` is later.
    pub fn duration_since(self, earlier: Timestamp) -> Duration {
        Duration::from_millis(self.0.saturating_sub(earlier.0))
    }
}

impl From<SystemTime> for Timestamp {
    fn from(time: SystemTime) -> Self {
        let since_epoch = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        Self(u64::try_from(since_epoch.as_millis()).unwrap_or(u64::MAX))
    }
}

impl From<Timestamp> for SystemTime {
    fn from(timestamp: Timestamp) -> Self {
        UNIX_EPOCH + Duration::from_millis(timestamp.0)
    }
}

/// A metric value that macOS may not give. An unavailable value is never 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value<T> {
    Available(T),
    Unavailable(Unavailable),
}

impl<T> Value<T> {
    /// The value, or `None` when it is unavailable.
    pub fn available(&self) -> Option<&T> {
        match self {
            Value::Available(value) => Some(value),
            Value::Unavailable(_) => None,
        }
    }
}

impl<T> Default for Value<T> {
    fn default() -> Self {
        Value::Unavailable(Unavailable::NotRecorded)
    }
}

/// Why a value is unavailable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    /// The value needs an earlier Sample: it is a rate with nothing to compare
    /// with yet, or no Sample is taken yet.
    NeedsEarlierSample,
    /// macOS refused or failed the call that gives the value.
    MacOsError(String),
    /// macOS gives the value only to root, so ChiBeChi needs the Helper to
    /// read it.
    NeedsHelper,
    /// The Sample was saved before ChiBeChi measured this value.
    NotRecorded,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unavailable::NeedsEarlierSample => {
                f.write_str("not measured yet, ChiBeChi needs one more Sample")
            }
            Unavailable::MacOsError(error) => write!(f, "macOS did not give this value ({error})"),
            Unavailable::NeedsHelper => f.write_str("needs the Helper"),
            Unavailable::NotRecorded => f.write_str("not saved in this Sample"),
        }
    }
}

impl Unavailable {
    /// What the user reads instead of a value that is unavailable for this
    /// reason: "Unavailable: <reason>". Never "0".
    pub fn text(&self) -> String {
        format!("Unavailable: {self}")
    }
}

/// Reads a Sample file: JSON Lines, one Sample per line. Blank lines are skipped.
pub fn read_sample_file(reader: impl BufRead) -> io::Result<Vec<Sample>> {
    let mut samples = Vec::new();
    for (index, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let sample = serde_json::from_str(&line).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("line {}: {error}", index + 1),
            )
        })?;
        samples.push(sample);
    }
    Ok(samples)
}

/// Writes one Sample as one line of a Sample file.
pub fn write_sample_line(mut writer: impl Write, sample: &Sample) -> io::Result<()> {
    serde_json::to_writer(&mut writer, sample)?;
    writer.write_all(b"\n")
}
