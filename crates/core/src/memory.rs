//! Memory: what a Sample keeps about the Mac's memory, the Metric of each
//! memory value, and the Monitor query the Memory page shows. The memory
//! categories are the ones Activity Monitor shows, so the numbers agree.

use serde::{Deserialize, Serialize};

use crate::{Levels, Metric, Monitor, Platform, Point, QueryError, TimeRange, Unit, Value};

/// The Mac's memory at one moment.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// All the memory (RAM) in the Mac, in bytes.
    pub physical_bytes: Value<f64>,
    /// Memory that Apps and Processes use for their own data, in bytes
    /// (Activity Monitor's "App Memory").
    pub app_bytes: Value<f64>,
    /// Memory that macOS keeps in place for itself, in bytes ("Wired
    /// Memory").
    pub wired_bytes: Value<f64>,
    /// Memory that holds compressed data, in bytes ("Compressed").
    pub compressed_bytes: Value<f64>,
    /// Memory that holds copies of files, which macOS frees when Apps need
    /// it, in bytes ("Cached Files").
    pub cached_files_bytes: Value<f64>,
    /// Memory data that macOS moved to the swap files on disk, in bytes
    /// ("Swap Used").
    pub swap_used_bytes: Value<f64>,
    /// Bytes moved between memory and the swap files each second since the
    /// previous Sample, out and in together.
    pub swap_bytes_per_second: Value<f64>,
    /// How short of memory macOS says the Mac is.
    pub pressure: Value<MemoryPressure>,
}

/// How short of memory macOS says the Mac is: the memory pressure that
/// Activity Monitor shows in green, yellow and red.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryPressure {
    /// Apps get the memory they need (green).
    Normal,
    /// macOS compresses and swaps memory to keep up (yellow).
    Warning,
    /// macOS is out of memory (red).
    Critical,
}

/// A memory metric that the Memory page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemoryMetric {
    Physical,
    Used,
    App,
    Wired,
    Compressed,
    CachedFiles,
    SwapUsed,
    SwapActivity,
    Pressure,
}

impl MemoryMetric {
    /// The memory categories, in the order the Memory page shows them.
    pub const CATEGORIES: [MemoryMetric; 6] = [
        MemoryMetric::Physical,
        MemoryMetric::Used,
        MemoryMetric::App,
        MemoryMetric::Wired,
        MemoryMetric::Compressed,
        MemoryMetric::CachedFiles,
    ];

    /// The swap metrics, in the order the Memory page shows them.
    pub const SWAP: [MemoryMetric; 2] = [MemoryMetric::SwapUsed, MemoryMetric::SwapActivity];

    /// What this metric means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            MemoryMetric::Physical => &PHYSICAL_MEMORY,
            MemoryMetric::Used => &MEMORY_USED,
            MemoryMetric::App => &APP_MEMORY,
            MemoryMetric::Wired => &WIRED_MEMORY,
            MemoryMetric::Compressed => &COMPRESSED_MEMORY,
            MemoryMetric::CachedFiles => &CACHED_FILES,
            MemoryMetric::SwapUsed => &SWAP_USED,
            MemoryMetric::SwapActivity => &SWAP_ACTIVITY,
            MemoryMetric::Pressure => &MEMORY_PRESSURE,
        }
    }

    pub(crate) fn value(self, memory: &Memory) -> Value<f64> {
        match self {
            MemoryMetric::Physical => memory.physical_bytes.clone(),
            MemoryMetric::Used => used(memory),
            MemoryMetric::App => memory.app_bytes.clone(),
            MemoryMetric::Wired => memory.wired_bytes.clone(),
            MemoryMetric::Compressed => memory.compressed_bytes.clone(),
            MemoryMetric::CachedFiles => memory.cached_files_bytes.clone(),
            MemoryMetric::SwapUsed => memory.swap_used_bytes.clone(),
            MemoryMetric::SwapActivity => memory.swap_bytes_per_second.clone(),
            MemoryMetric::Pressure => match &memory.pressure {
                Value::Available(pressure) => Value::Available(pressure.level_number()),
                Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
            },
        }
    }
}

impl MemoryPressure {
    /// The value of the memory pressure Metric: the number of its Level.
    fn level_number(self) -> f64 {
        match self {
            MemoryPressure::Normal => 0.0,
            MemoryPressure::Warning => 1.0,
            MemoryPressure::Critical => 2.0,
        }
    }
}

/// Memory used as Activity Monitor counts it: App, wired and compressed
/// memory together. Cached files are left out, because macOS frees them as
/// soon as Apps need the memory. Unavailable when any part is.
fn used(memory: &Memory) -> Value<f64> {
    let mut total = 0.0;
    for part in [
        &memory.app_bytes,
        &memory.wired_bytes,
        &memory.compressed_bytes,
    ] {
        match part {
            Value::Available(bytes) => total += bytes,
            Value::Unavailable(reason) => return Value::Unavailable(reason.clone()),
        }
    }
    Value::Available(total)
}

impl<P: Platform> Monitor<P> {
    /// One memory metric over `range`, oldest point first.
    pub fn memory(&self, metric: MemoryMetric, range: TimeRange) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| metric.value(&sample.memory))
    }
}

/// All the memory in the Mac.
const PHYSICAL_MEMORY: Metric = Metric {
    name: "Physical memory",
    summary: "How much memory (RAM) this Mac has in total.",
    explanation: "Memory (RAM) holds what Apps and macOS work on right now. It is much faster \
        than the disk, but it forgets everything when the Mac turns off. This is all the \
        memory in this Mac. macOS uses as much of it as it can, because memory that does \
        nothing does not make the Mac faster.",
    unit: Unit::SystemMemorySize,
    levels: None,
};

/// App, wired and compressed memory together.
const MEMORY_USED: Metric = Metric {
    name: "Memory used",
    summary: "How much memory Apps and macOS use right now: App memory, wired memory and \
        compressed memory together.",
    explanation: "This is App memory, wired memory and compressed memory added together, the \
        same as Memory Used in Activity Monitor. Cached files are not part of it, because \
        macOS gives that memory to Apps as soon as they need it. A high number is normal: \
        macOS puts free memory to work to make the Mac faster. To know if the Mac needs \
        more memory, look at memory pressure, not at this number.",
    unit: Unit::SystemMemorySize,
    levels: None,
};

/// Memory that Apps and Processes use for their own data.
const APP_MEMORY: Metric = Metric {
    name: "App memory",
    summary: "How much memory Apps and Processes use for their own data, such as open \
        documents and web pages.",
    explanation: "Each App and Process keeps the data it works on in memory, for example your \
        open documents, web pages and pictures. This is the memory that data takes up now, \
        not counting the part that macOS has compressed. When you quit an App, macOS frees \
        its App memory. To see which Processes use the most, look at the list below.",
    unit: Unit::SystemMemorySize,
    levels: None,
};

/// Memory that macOS keeps in place for itself.
const WIRED_MEMORY: Metric = Metric {
    name: "Wired memory",
    summary: "Memory that macOS keeps in place for itself and can never compress, move to \
        disk or give to an App.",
    explanation: "Some memory must always stay where it is, for example the core of macOS and \
        data that the hardware reads directly. macOS calls this memory wired, because it is \
        fixed in place: macOS cannot compress it, move it to disk or give it to an App. \
        Wired memory grows while the Mac does a lot of disk, network or graphics work, and \
        gets smaller again after.",
    unit: Unit::SystemMemorySize,
    levels: None,
};

/// Memory that holds compressed data.
const COMPRESSED_MEMORY: Metric = Metric {
    name: "Compressed memory",
    summary: "Memory that holds data macOS squeezed into less space to make room, instead \
        of moving it to disk.",
    explanation: "When memory fills up, macOS compresses the data of Apps that are not busy, \
        so the same data takes less space. This is much faster than moving the data to \
        disk, and the App gets its data back when it needs it. This is the memory that \
        the compressed data takes up now. Some compressed memory is normal. If it keeps \
        growing, the Mac is short of memory.",
    unit: Unit::SystemMemorySize,
    levels: None,
};

/// Memory that holds copies of files.
const CACHED_FILES: Metric = Metric {
    name: "Cached files",
    summary: "Memory that holds copies of files Apps used recently, which macOS frees at once \
        when Apps need memory.",
    explanation: "When an App reads a file, macOS keeps a copy of it in memory that is not in \
        use, so the file opens much faster the next time. This memory is not really used: \
        macOS gives it to any App that needs memory. So a high number is good, not a \
        problem.",
    unit: Unit::SystemMemorySize,
    levels: None,
};

/// Memory data that macOS moved to disk.
const SWAP_USED: Metric = Metric {
    name: "Swap used",
    summary: "How much memory data macOS has moved to the disk because memory was full.",
    explanation: "When memory is full even after compressing, macOS moves some data from \
        memory to files on the disk, called swap. The disk is much slower than memory, so \
        an App that needs that data again must wait for it. Some swap after heavy work is \
        normal, and it can stay for a long time. Swap that keeps growing means the Mac is \
        short of memory: quit the Apps you do not need.",
    unit: Unit::SystemMemorySize,
    levels: None,
};

/// Data moved between memory and the swap files each second.
const SWAP_ACTIVITY: Metric = Metric {
    name: "Swap activity",
    summary: "How much data macOS moves between memory and the swap files on disk each \
        second.",
    explanation: "Swap activity is data going out of memory to the swap files on disk, and \
        back into memory when an App needs it again. While this happens, Apps can pause \
        and the Mac can feel slow. No activity most of the time is normal. Activity that \
        goes on for a long time means the Mac is short of memory: look at memory pressure \
        and at the Processes that use the most memory.",
    unit: Unit::MemorySizePerSecond,
    levels: None,
};

/// How short of memory macOS says the Mac is.
const MEMORY_PRESSURE: Metric = Metric {
    name: "Memory pressure",
    summary: "How hard macOS must work to give Apps the memory they need: Normal is fine, \
        High and Very high mean the Mac is short of memory.",
    explanation: "To give Apps the memory they need, macOS uses free memory, then compresses \
        data, then moves data to disk (swap). Memory pressure is how hard macOS says this \
        is right now, the same as in Activity Monitor. Normal: Apps get the memory they \
        need. High: macOS compresses and swaps a lot, so the Mac can slow down. Very high: \
        macOS is out of memory and the Mac is slow, so quit the Apps you do not need, \
        starting with the ones that use the most memory. Memory pressure tells you better \
        than memory used if this Mac needs more memory.",
    unit: Unit::Level,
    levels: Some(Levels {
        yellow_from: 1.0,
        red_from: 2.0,
        green_name: "Normal",
        yellow_name: "High",
        red_name: "Very high",
    }),
};
