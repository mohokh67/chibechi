//! Metrics: what each one means in plain words, how its values are written,
//! and its Levels. Each metric is defined here once, so every page shows it
//! the same way and a new metric needs no new UI code.

use crate::Value;

/// A metric the user can read, defined once for every page that shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metric {
    /// The metric's name, such as "Total CPU load".
    pub name: &'static str,
    /// One plain-words sentence, shown when the user hovers the metric.
    pub summary: &'static str,
    /// A longer plain-words explanation, shown when the user clicks "?".
    pub explanation: &'static str,
    /// How the metric's values are written.
    pub unit: Unit,
    /// Where the metric turns yellow and red, or `None` for a metric with no
    /// Levels, such as one Process's thread count.
    pub levels: Option<Levels>,
}

/// How busy all CPU cores are together.
pub const TOTAL_CPU: Metric = Metric {
    name: "Total CPU load",
    summary: "How busy the Mac's processor is, from 0% (resting) to 100% (every core working).",
    explanation: "The CPU (processor) runs every App and Process on this Mac. It has several \
        cores, and each core works on one thing at a time. Total CPU load is how much of all \
        cores together was busy in the last moment. A low number means the Mac has room to \
        spare. A high number for a short time is normal, for example while an App opens. If it \
        stays high, Apps can feel slow and the Mac can get warm, so look for the Process that \
        uses the most CPU.",
    unit: Unit::Percent,
    levels: Some(Levels {
        yellow_from: 60.0,
        red_from: 90.0,
        green_name: "Normal",
        yellow_name: "Busy",
        red_name: "At its limit",
    }),
};

/// How much CPU time one Process used.
pub const PROCESS_CPU: Metric = Metric {
    name: "CPU",
    summary: "How much processor time this Process used in the last moment, where 100% is one \
        core busy all the time.",
    explanation: "Each core of the processor works on one thing at a time. This number is how \
        much of one core's time this Process used since the last Sample. 100% means it kept one \
        core busy the whole time, so a Process that works on several cores at once can go above \
        100%. A Process that stays high for a long time can make the Mac slow and warm.",
    unit: Unit::Percent,
    levels: None,
};

/// How much memory one Process takes up.
pub const PROCESS_MEMORY: Metric = Metric {
    name: "Memory",
    summary: "How much memory only this Process takes up, including memory macOS compressed for \
        it.",
    explanation: "Every Process needs memory (RAM) to hold what it works on. This is its memory \
        footprint: the memory only this Process uses, including the part macOS has compressed \
        to save space. Memory it shares with other Processes, such as parts of macOS itself, is \
        not counted. When the Mac runs low on memory, quitting the Processes that use the most \
        frees the most.",
    unit: Unit::MemorySize,
    levels: None,
};

/// How many threads one Process runs.
pub const PROCESS_THREADS: Metric = Metric {
    name: "Threads",
    summary: "How many threads this Process runs, where each thread is one line of work it can \
        do at the same time as the others.",
    explanation: "A thread is one line of work inside a Process. A Process with several threads \
        can do several things at once, for example draw its window while it saves a file. Most \
        Processes run from a few to a few dozen threads. A high number is not a problem by \
        itself.",
    unit: Unit::Count,
    levels: None,
};

/// How much data came in through one Connection.
pub const CONNECTION_BYTES_IN: Metric = Metric {
    name: "Bytes in",
    summary: "How much data this Connection received since it opened.",
    explanation: "Each Connection counts the data that came in from the other end, from the \
        moment it opened. A big number on a Connection to an address you do not know can show \
        which Process downloads the most.",
    unit: Unit::DataSize,
    levels: None,
};

/// How much data went out through one Connection.
pub const CONNECTION_BYTES_OUT: Metric = Metric {
    name: "Bytes out",
    summary: "How much data this Connection sent since it opened.",
    explanation: "Each Connection counts the data it sent to the other end, from the moment it \
        opened. A big number shows which Process uploads the most.",
    unit: Unit::DataSize,
    levels: None,
};

/// How much CPU time one thread of a Process used.
pub const THREAD_CPU: Metric = Metric {
    name: "CPU",
    summary: "How much processor time this thread used in the last moment, where 100% is one \
        core busy all the time.",
    explanation: "A thread is one line of work inside a Process, and one core of the processor \
        runs one thread at a time. This number is how much of one core's time the thread used \
        since the last Sample, so it never goes above 100%. The busiest threads show what the \
        Process is working on.",
    unit: Unit::Percent,
    levels: None,
};

/// The memory only one Process uses, in Process Detail's memory breakdown.
pub const PROCESS_FOOTPRINT: Metric = Metric {
    name: "Footprint",
    summary: "The memory only this Process uses, including memory macOS compressed for it, as in \
        the Memory column.",
    explanation: "The footprint is the real memory cost of a Process: the memory only it uses, \
        whether it is in RAM now or compressed. Memory it shares with other Processes, such as \
        parts of macOS itself, is not counted. Quitting the Process frees about this much \
        memory.",
    unit: Unit::MemorySize,
    levels: None,
};

/// How much of one Process's memory is in RAM.
pub const PROCESS_RESIDENT_MEMORY: Metric = Metric {
    name: "Resident memory",
    summary: "How much of this Process's memory is in RAM now, including memory it shares with \
        other Processes.",
    explanation: "Resident memory is the part of a Process's memory that sits in RAM at this \
        moment. It counts memory the Process shares with other Processes, such as parts of \
        macOS, so it can be larger than the footprint. It leaves out memory that macOS has \
        compressed, so it can also be smaller.",
    unit: Unit::MemorySize,
    levels: None,
};

/// How much of one Process's memory macOS has compressed.
pub const PROCESS_COMPRESSED_MEMORY: Metric = Metric {
    name: "Compressed memory",
    summary: "How much of this Process's memory macOS has compressed to save space.",
    explanation: "When RAM gets full, macOS packs memory that a Process has not used for a while \
        into less space instead of moving it to the disk. The Process gets it back unpacked the \
        moment it needs it, which costs a little CPU time. A large number means the Mac is \
        short of memory, or the Process holds much it rarely uses.",
    unit: Unit::MemorySize,
    levels: None,
};

/// How many page faults one Process had.
pub const PROCESS_PAGE_FAULTS: Metric = Metric {
    name: "Page faults",
    summary: "How many times this Process needed memory that macOS had to get ready first, \
        since it started.",
    explanation: "macOS gives a Process its memory in small pieces called pages, and often gets \
        a page ready only when the Process first uses it. Each time the Process touches a page \
        that is not ready, it waits while macOS fills the page, finds it in compressed memory or \
        reads it from the disk. Most page faults take a moment; many of them in a short time \
        can slow the Process down.",
    unit: Unit::Count,
    levels: None,
};

/// How many context switches one Process had.
pub const PROCESS_CONTEXT_SWITCHES: Metric = Metric {
    name: "Context switches",
    summary: "How many times a core of the processor started or stopped running a thread of \
        this Process, since it started.",
    explanation: "Each core runs one thread at a time and switches often, so that every Process \
        gets a turn. A switch happens when a thread has used its turn, waits for something such \
        as the disk or the network, or makes way for more urgent work. A Process that switches \
        very often does many small pieces of work.",
    unit: Unit::Count,
    levels: None,
};

impl Metric {
    /// A value as the user reads it, or why it is unavailable. Never "0" for
    /// an unavailable value.
    pub fn format(&self, value: &Value<f64>) -> String {
        match value {
            Value::Available(value) => self.unit.format(*value),
            Value::Unavailable(reason) => reason.text(),
        }
    }

    /// The Level of a value, or `None` when the value is unavailable or the
    /// metric has no Levels.
    pub fn level(&self, value: &Value<f64>) -> Option<Level> {
        let levels = self.levels?;
        value.available().map(|value| levels.level(*value))
    }

    /// What each Level means for this metric, green first, such as
    /// "Normal: under 60%", or `None` when the metric has no Levels.
    pub fn legend(&self) -> Option<[(Level, String); 3]> {
        let levels = self.levels?;
        let yellow = self.unit.format_scale(levels.yellow_from);
        let red = self.unit.format_scale(levels.red_from);
        Some(
            [
                (Level::Green, format!("under {yellow}")),
                (Level::Yellow, format!("{yellow} to {red}")),
                (Level::Red, format!("{red} or more")),
            ]
            .map(|(level, range)| (level, format!("{}: {range}", levels.name(level)))),
        )
    }
}

/// How healthy a value is: green, yellow or red.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    Green,
    Yellow,
    Red,
}

/// Where a metric turns yellow and red, and what each Level is called for it.
/// A higher value is always the less healthy one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    /// The lowest yellow value. Every lower value is green.
    pub yellow_from: f64,
    /// The lowest red value.
    pub red_from: f64,
    /// What green means for this metric, in plain words.
    pub green_name: &'static str,
    /// What yellow means for this metric, in plain words.
    pub yellow_name: &'static str,
    /// What red means for this metric, in plain words.
    pub red_name: &'static str,
}

impl Levels {
    fn level(&self, value: f64) -> Level {
        if value >= self.red_from {
            Level::Red
        } else if value >= self.yellow_from {
            Level::Yellow
        } else {
            Level::Green
        }
    }

    /// What `level` is called for this metric.
    pub fn name(&self, level: Level) -> &'static str {
        match level {
            Level::Green => self.green_name,
            Level::Yellow => self.yellow_name,
            Level::Red => self.red_name,
        }
    }
}

/// How a metric's values are written, matching Activity Monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// A percent, with one decimal like Activity Monitor's "% CPU" column:
    /// "12.3%". Charts show 0 to 100.
    Percent,
    /// A memory size in bytes, written like Activity Monitor's Memory column
    /// (base 1024): "1,000 bytes", "976 KB", "11.8 MB", "1.15 GB".
    MemorySize,
    /// An amount of data in bytes, such as what went through a Connection,
    /// written like Finder writes file sizes (base 1000): "999 bytes",
    /// "1 KB", "12.3 MB", "1.23 GB".
    DataSize,
    /// A whole number, with thousands separators: "1,234".
    Count,
}

impl Unit {
    fn format(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.1}%"),
            Unit::MemorySize => format_byte_count(value, 1024),
            Unit::DataSize => format_byte_count(value, 1000),
            Unit::Count => group_thousands(value.round() as u64),
        }
    }

    /// The highest value a chart of this unit shows, or `None` when the unit
    /// has no fixed top and a chart scales to its data.
    pub fn full_scale(self) -> Option<f64> {
        match self {
            Unit::Percent => Some(100.0),
            Unit::MemorySize | Unit::DataSize | Unit::Count => None,
        }
    }

    /// A round value on a scale, such as a chart axis label or a Level
    /// boundary in a legend, with no decimals: "60%".
    pub fn format_scale(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.0}%"),
            Unit::MemorySize | Unit::DataSize | Unit::Count => self.format(value),
        }
    }
}

/// Writes a byte count the way macOS writes it in memory style (`base` 1024,
/// `ByteCountFormatter.CountStyle.memory`) or file style (`base` 1000,
/// `.file`), checked on macOS 27.3. Under 1 KB it counts bytes. Above, it
/// picks the largest unit (each `base` times the last) whose rounded value
/// stays under `base`, rounds half up to 0 decimals for KB, 1 for MB and 2
/// for larger units, and drops trailing zeros.
fn format_byte_count(bytes: f64, base: u64) -> String {
    const UNITS: [(&str, u32); 6] = [
        ("KB", 0),
        ("MB", 1),
        ("GB", 2),
        ("TB", 2),
        ("PB", 2),
        ("EB", 2),
    ];
    let bytes = bytes.round() as u64;
    match bytes {
        0 => return String::from("Zero KB"),
        1 => return String::from("1 byte"),
        2.. if bytes < base => return format!("{} bytes", group_thousands(bytes)),
        _ => {}
    }
    let mut size = bytes as f64;
    for (unit, decimals) in UNITS {
        size /= base as f64;
        let scale = 10_u64.pow(decimals);
        let rounded = (size * scale as f64).round() as u64;
        if rounded < base * scale {
            let whole = group_thousands(rounded / scale);
            let fraction = format!("{:0width$}", rounded % scale, width = decimals as usize);
            let fraction = fraction.trim_end_matches('0');
            return if fraction.is_empty() {
                format!("{whole} {unit}")
            } else {
                format!("{whole}.{fraction} {unit}")
            };
        }
    }
    unreachable!("a u64 byte count is under 1,000 EB")
}

/// A whole number with a comma between each group of three digits: "1,234".
fn group_thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}
