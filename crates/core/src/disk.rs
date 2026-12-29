//! The disk: the values a Sample keeps, the Metric of each one, and the
//! Monitor queries the Disk page shows.

use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::{
    Levels, Metric, Monitor, Platform, Point, QueryError, TimeRange, Unavailable, Unit, Value,
};

/// Disk read and write speed, the space on each volume and SSD health.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Disk {
    /// Bytes read from every disk per second since the previous Sample.
    pub read_bytes_per_second: Value<f64>,
    /// Bytes written to every disk per second since the previous Sample.
    pub write_bytes_per_second: Value<f64>,
    /// Every volume of this Mac that Finder shows.
    pub volumes: Value<Vec<Volume>>,
    /// The health of each SSD that reports it, or why none does.
    pub ssds: Value<Vec<Ssd>>,
}

/// A volume: one disk, or one part of a disk, that holds files, such as
/// Macintosh HD.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Volume {
    /// The name Finder shows, such as "Macintosh HD".
    pub name: String,
    /// Where its files are on this Mac, such as "/" or "/Volumes/Backup".
    pub mount_point: String,
    /// Its size in bytes. Volumes of one APFS disk share its size.
    pub total_bytes: f64,
    /// The bytes free for new files. Volumes of one APFS disk share it.
    pub free_bytes: f64,
}

impl Volume {
    /// How full the volume is, from 0 to 100 percent: its [`SPACE_USED`].
    pub fn used_percent(&self) -> Value<f64> {
        if self.total_bytes <= 0.0 {
            return Value::Unavailable(Unavailable::NotReported);
        }
        Value::Available(self.used_bytes() / self.total_bytes * 100.0)
    }

    /// Its used and free space as the user reads it, written like Finder:
    /// "371.29 GB used of 494.33 GB, 123.05 GB free".
    pub fn space_text(&self) -> String {
        let size = |bytes| Unit::FileSize.format(bytes);
        format!(
            "{} used of {}, {} free",
            size(self.used_bytes()),
            size(self.total_bytes),
            size(self.free_bytes)
        )
    }

    fn used_bytes(&self) -> f64 {
        (self.total_bytes - self.free_bytes).max(0.0)
    }
}

/// The health of one SSD, as the drive itself reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ssd {
    /// The drive's model name, such as "APPLE SSD AP0512Z".
    pub name: String,
    /// How much of its rated life the drive has used, in percent. It can
    /// pass 100.
    #[serde(default)]
    pub wear_percent: Value<f64>,
    /// Bytes written to the drive over its whole life.
    #[serde(default)]
    pub data_written_bytes: Value<f64>,
}

/// How many bytes one Process has read from and written to disk since it
/// started, as one read found them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskTotals {
    pub read_bytes: u64,
    pub written_bytes: u64,
    /// When they were read.
    pub at: Instant,
}

impl DiskTotals {
    /// How many bytes the Process read and wrote each second since the
    /// `earlier` read of the same Process. A total that is lower than before
    /// gives no speed, and neither does a first read.
    pub fn speeds_since(self, earlier: Option<DiskTotals>) -> (Value<f64>, Value<f64>) {
        let speed = |count: fn(&DiskTotals) -> u64| {
            earlier
                .and_then(|earlier| {
                    let seconds = self.at.duration_since(earlier.at).as_secs_f64();
                    let moved = count(&self).checked_sub(count(&earlier))?;
                    (seconds > 0.0).then(|| Value::Available(moved as f64 / seconds))
                })
                .unwrap_or(Value::Unavailable(Unavailable::NeedsEarlierSample))
        };
        (
            speed(|totals| totals.read_bytes),
            speed(|totals| totals.written_bytes),
        )
    }
}

/// A disk speed the Disk page shows over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiskMetric {
    ReadSpeed,
    WriteSpeed,
}

impl DiskMetric {
    /// Every disk speed, in the order the Disk page shows them.
    pub const ALL: [DiskMetric; 2] = [DiskMetric::ReadSpeed, DiskMetric::WriteSpeed];

    /// What this metric means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            DiskMetric::ReadSpeed => &DISK_READ_SPEED,
            DiskMetric::WriteSpeed => &DISK_WRITE_SPEED,
        }
    }

    pub(crate) fn value(self, disk: &Disk) -> Value<f64> {
        match self {
            DiskMetric::ReadSpeed => disk.read_bytes_per_second.clone(),
            DiskMetric::WriteSpeed => disk.write_bytes_per_second.clone(),
        }
    }
}

/// A health value of an SSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SsdMetric {
    Wear,
    DataWritten,
}

impl SsdMetric {
    /// Every SSD health value, in the order the Disk page shows them.
    pub const ALL: [SsdMetric; 2] = [SsdMetric::Wear, SsdMetric::DataWritten];

    /// What this metric means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            SsdMetric::Wear => &SSD_WEAR,
            SsdMetric::DataWritten => &SSD_DATA_WRITTEN,
        }
    }

    /// This metric's value for `ssd`.
    pub fn value(self, ssd: &Ssd) -> &Value<f64> {
        match self {
            SsdMetric::Wear => &ssd.wear_percent,
            SsdMetric::DataWritten => &ssd.data_written_bytes,
        }
    }
}

impl<P: Platform> Monitor<P> {
    /// One disk speed over `range`, oldest point first.
    pub fn disk(&self, metric: DiskMetric, range: TimeRange) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| metric.value(&sample.disk))
    }

    /// Every volume at the newest Sample, in no set order, or why the list is
    /// unavailable.
    pub fn volumes(&self) -> Result<&[Volume], Unavailable> {
        newest_list(self.newest().map(|sample| &sample.disk.volumes))
    }

    /// The health of each SSD at the newest Sample, or why there is none.
    pub fn ssds(&self) -> Result<&[Ssd], Unavailable> {
        newest_list(self.newest().map(|sample| &sample.disk.ssds))
    }
}

/// The items of a list in the newest Sample, or why there are none.
fn newest_list<T>(list: Option<&Value<Vec<T>>>) -> Result<&[T], Unavailable> {
    match list {
        Some(Value::Available(items)) => Ok(items),
        Some(Value::Unavailable(reason)) => Err(reason.clone()),
        None => Err(Unavailable::NeedsEarlierSample),
    }
}

/// How fast the Mac reads from its disks.
const DISK_READ_SPEED: Metric = Metric {
    name: "Disk read speed",
    summary: "How much data the Mac read from its disks each second in the last moment.",
    explanation: "The Mac reads from its disk when an App opens a file, starts up or looks \
        through folders. This is how much it read from all its disks together each second \
        since the last Sample. Short bursts are normal, for example while an App opens. If it \
        stays high, Apps that need the disk can feel slow, so look for the Process that reads \
        the most. Sizes are written like Finder writes them: 1 MB is 1,000,000 bytes.",
    unit: Unit::FileSizePerSecond,
    levels: Some(DISK_SPEED_LEVELS),
};

/// How fast the Mac writes to its disks.
const DISK_WRITE_SPEED: Metric = Metric {
    name: "Disk write speed",
    summary: "How much data the Mac wrote to its disks each second in the last moment.",
    explanation: "The Mac writes to its disk when an App saves a file, an update installs or \
        macOS moves memory it does not need right now to the disk. This is how much it wrote \
        to all its disks together each second since the last Sample. Short bursts are normal. \
        If it stays high, Apps that need the disk can feel slow, so look for the Process that \
        writes the most. Sizes are written like Finder writes them: 1 MB is 1,000,000 bytes.",
    unit: Unit::FileSizePerSecond,
    levels: Some(DISK_SPEED_LEVELS),
};

/// The Levels of both disk speeds: a disk that moves 100 MB each second for a
/// while keeps other Apps waiting.
const DISK_SPEED_LEVELS: Levels = Levels {
    yellow_from: 100e6,
    red_from: 1e9,
    green_name: "Normal",
    yellow_name: "Busy",
    red_name: "Very busy",
};

/// How full a volume is. Red starts where under 10% is free, which slows the
/// Mac down.
pub const SPACE_USED: Metric = Metric {
    name: "Space used",
    summary: "How full this volume is, from 0% (empty) to 100% (no room for new files).",
    explanation: "A volume is one disk, or one part of a disk, that holds files, such as \
        Macintosh HD. macOS needs free space to work well: it keeps caches, updates and memory \
        it moves out of the way there. When less than 10% is free, the Mac can slow down and \
        updates can fail, so delete or move files you do not need. Volumes on one disk share \
        its free space. Finder can show a little more space as available, because it also \
        counts files that macOS can delete by itself when it needs room.",
    unit: Unit::WholePercent,
    levels: Some(Levels {
        yellow_from: 80.0,
        red_from: 90.0,
        green_name: "Plenty of room",
        yellow_name: "Filling up",
        red_name: "Almost full",
    }),
};

/// How much of its rated life an SSD has used.
const SSD_WEAR: Metric = Metric {
    name: "Wear level",
    summary: "How much of the SSD's rated life is used up, as the drive itself estimates it.",
    explanation: "An SSD (solid-state drive) wears a little each time data is written to it. \
        The drive keeps its own estimate of how much of its rated life it has used: 0% when \
        new, and 100% when it has taken all the writing it is built for. Normal use takes many \
        years to get there. A drive can keep working past 100%, but it is more likely to fail, \
        so keep a backup.",
    unit: Unit::WholePercent,
    levels: Some(Levels {
        yellow_from: 80.0,
        red_from: 100.0,
        green_name: "Healthy",
        yellow_name: "Getting worn",
        red_name: "Past rated life",
    }),
};

/// How much an SSD has taken in over its life.
const SSD_DATA_WRITTEN: Metric = Metric {
    name: "Total data written",
    summary: "How much data has been written to the SSD over its whole life.",
    explanation: "Every saved file, installed update and bit of memory that macOS moves to the \
        disk is written to the SSD. This is the total since the drive was made, as the drive \
        counts it. Each SSD is built for a set amount of writing, and the wear level shows how \
        much of it is used. How much is a lot differs from drive to drive, so this number has \
        no Levels of its own.",
    unit: Unit::FileSize,
    levels: None,
};
