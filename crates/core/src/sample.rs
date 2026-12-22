//! The Sample: one snapshot of every metric at one moment.

use std::fmt;
use std::io::{self, BufRead, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Battery, Sensors};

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
    /// Temperatures, fan speeds and power draw.
    #[serde(default)]
    pub sensors: Sensors,
    /// Battery details, or why there are none (for example, this Mac has no
    /// battery).
    #[serde(default)]
    pub battery: Value<Battery>,
}

/// System-wide CPU metrics.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cpu {
    /// How busy all cores are together, from 0 (idle) to 100 (every core busy).
    pub total_load_percent: Value<f64>,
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
    /// The value is a rate, and there is no earlier Sample to compare with yet.
    NeedsEarlierSample,
    /// macOS refused or failed the call that gives the value.
    MacOsError(String),
    /// The Sample was saved before ChiBeChi measured this value.
    NotRecorded,
    /// This Mac does not report the value, for example a Sensor it lacks.
    NotReported,
    /// The value is a battery detail, and this Mac has no battery.
    NoBattery,
    /// The value is about a charger, and none is connected.
    NoCharger,
    /// The value is the battery time left, and the Mac runs on its charger.
    OnCharger,
    /// macOS has not finished estimating the value yet.
    Estimating,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unavailable::NeedsEarlierSample => {
                f.write_str("not measured yet, ChiBeChi needs one more Sample")
            }
            Unavailable::MacOsError(error) => write!(f, "macOS did not give this value ({error})"),
            Unavailable::NotRecorded => f.write_str("not saved in this Sample"),
            Unavailable::NotReported => f.write_str("this Mac does not report it"),
            Unavailable::NoBattery => f.write_str("this Mac has no battery"),
            Unavailable::NoCharger => f.write_str("no charger is connected"),
            Unavailable::OnCharger => f.write_str("the Mac is running on its charger"),
            Unavailable::Estimating => f.write_str("macOS is still estimating it"),
        }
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
