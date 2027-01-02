//! The Sample: one snapshot of every metric at one moment.

use std::fmt;
use std::io::{self, BufRead, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{
    Battery, CpuCluster, Disk, Gpu, LoadAverage, Memory, Network, ProgramVolume, Sensors, Socket,
    ThermalState,
};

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
    /// GPU load, clock speed and power.
    #[serde(default)]
    pub gpu: Gpu,
    /// Disk read and write speed, the space on each volume and SSD health.
    #[serde(default)]
    pub disk: Disk,
    /// Temperatures, fan speeds and power draw.
    #[serde(default)]
    pub sensors: Sensors,
    /// Battery details, or why there are none (for example, this Mac has no
    /// battery).
    #[serde(default)]
    pub battery: Value<Battery>,
    /// Every Process that was running.
    #[serde(default)]
    pub processes: Value<Vec<Process>>,
    /// System-wide memory metrics.
    #[serde(default)]
    pub memory: Memory,
    /// The traffic of each Network Interface.
    #[serde(default)]
    pub network: Network,
    /// How hot macOS says the Mac is.
    #[serde(default)]
    pub thermal_state: Value<ThermalState>,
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
    /// The part of the total load spent running the code of Processes
    /// ("user" time in Terminal tools), from 0 to 100.
    pub user_load_percent: Value<f64>,
    /// The part of the total load macOS itself spent working for Processes
    /// ("system" time in Terminal tools), from 0 to 100.
    pub system_load_percent: Value<f64>,
    /// How many threads were running or waiting for a core, on average.
    pub load_average: Value<LoadAverage>,
    /// The power all CPU cores drew since the previous Sample, in watts.
    pub power_watts: Value<f64>,
    /// The CPU's clusters of cores, performance clusters first.
    pub clusters: Value<Vec<CpuCluster>>,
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
    pub volume: Value<ProgramVolume>,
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
    /// GPU use since the previous Sample, where 100 is the whole GPU busy all
    /// the time. macOS gives it for every Process, Protected Processes
    /// included, and a Process that has not used the GPU reads 0.
    #[serde(default)]
    pub gpu_percent: Value<f64>,
    /// Bytes read from disk per second since the previous Sample. Data
    /// macOS already held in memory does not count.
    #[serde(default)]
    pub disk_read_bytes_per_second: Value<f64>,
    /// Bytes written to disk per second since the previous Sample.
    #[serde(default)]
    pub disk_write_bytes_per_second: Value<f64>,
    /// How many threads the Process runs.
    #[serde(default)]
    pub threads: Value<f64>,
    /// Bytes per second the Process received from the network since the
    /// previous Sample. Data between Processes inside this Mac (loopback) is
    /// not counted. Read only while a page that shows it is open
    /// ([`Monitor::watch_process_traffic`](crate::Monitor::watch_process_traffic)),
    /// so [`Unavailable::NotWatched`] otherwise.
    #[serde(default)]
    pub download_bytes_per_second: Value<f64>,
    /// Bytes per second the Process sent to the network since the previous
    /// Sample, loopback not counted. Read only while watched, as download.
    #[serde(default)]
    pub upload_bytes_per_second: Value<f64>,
    /// Set while the Process is idle: its CPU time has not grown for
    /// [`IDLE_AFTER`](crate::IDLE_AFTER), so ChiBeChi reads its CPU, memory,
    /// disk and thread values only once in
    /// [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL) and shows that
    /// read's values until the next one. This is the timestamp of the Sample
    /// that read them. `None` when they are from this Sample's own read and
    /// the Process is busy.
    #[serde(default)]
    pub idle_read_at: Option<Timestamp>,
    /// Whether part of `gpu_percent` is read only once in
    /// [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL), so it can be that
    /// old. True for every Process while the Overview is open
    /// ([`Monitor::watch_processes`](crate::Monitor::watch_processes)):
    /// `gpu_percent` is then what the newest read measured, 0 for a Process
    /// that started after it. Else only for a Process that holds the GPU open
    /// but has not used it for that long, which counts as 0 until the next
    /// read.
    #[serde(default, alias = "gpu_idle")]
    pub gpu_read_less_often: bool,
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

    /// Milliseconds since the Unix epoch.
    pub(crate) fn millis(self) -> u64 {
        self.0
    }

    pub(crate) fn from_millis(millis: u64) -> Self {
        Self(millis)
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
    /// macOS refused or failed the call that gives the value, or left the
    /// value out of its answer.
    MacOsError(String),
    /// macOS gives the value only to root, so ChiBeChi needs the Helper to
    /// read it.
    NeedsHelper,
    /// The Helper reads the value, but gives it only to an admin, and the
    /// user is not one.
    NeedsAdmin,
    /// The Sample was saved before ChiBeChi measured this value.
    NotRecorded,
    /// This Mac does not report the value, for example a Sensor it lacks.
    NotReported,
    /// The value is a clock speed, and the cores rested the whole time since
    /// the previous Sample, so they had no speed to measure.
    Resting,
    /// The value is a battery detail, and this Mac has no battery.
    NoBattery,
    /// The value is about a charger, and none is connected.
    NoCharger,
    /// The value is the battery time left, and the Mac runs on its charger.
    OnCharger,
    /// macOS has not finished estimating the value yet.
    Estimating,
    /// macOS gives the value only to Apps that may use Location, such as
    /// the Wi-Fi network name.
    NeedsLocationPermission,
    /// ChiBeChi reads the value only while a page that shows it is open, to
    /// save CPU time, and no such page was open at this Sample.
    NotWatched,
    /// History has no Sample for this time: ChiBeChi was not running, or the
    /// Mac was asleep.
    NoSample,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unavailable::NeedsEarlierSample => {
                f.write_str("not measured yet, ChiBeChi needs one more Sample")
            }
            Unavailable::MacOsError(error) => write!(f, "macOS did not give this value ({error})"),
            Unavailable::NeedsHelper => f.write_str("needs the Helper"),
            Unavailable::NeedsAdmin => f.write_str("needs an admin account"),
            Unavailable::NotRecorded => f.write_str("not saved in this Sample"),
            Unavailable::NotReported => f.write_str("this Mac does not report it"),
            Unavailable::Resting => f.write_str("the cores rested the whole time"),
            Unavailable::NoBattery => f.write_str("this Mac has no battery"),
            Unavailable::NoCharger => f.write_str("no charger is connected"),
            Unavailable::OnCharger => f.write_str("the Mac is running on its charger"),
            Unavailable::Estimating => f.write_str("macOS is still estimating it"),
            Unavailable::NeedsLocationPermission => f.write_str("needs Location permission"),
            Unavailable::NotWatched => f.write_str("read only while a page that shows it is open"),
            Unavailable::NoSample => f.write_str(
                "no Sample saved for this time, ChiBeChi was not running or the Mac was asleep",
            ),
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
