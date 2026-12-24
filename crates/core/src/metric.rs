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

/// How fast one Process receives data from the network.
pub const PROCESS_DOWNLOAD: Metric = Metric {
    name: "Download",
    summary: "How fast this Process receives data from the network, in bytes each second.",
    explanation: "This is how much data arrived over the network for this Process since the \
        last Sample, counted each second. Data that Processes send each other inside this Mac \
        is not counted, because it never leaves the Mac. macOS gives ChiBeChi this number for \
        your own Processes only, so it is unavailable for Protected Processes.",
    unit: Unit::FileSizePerSecond,
    levels: None,
};

/// How fast one Process sends data to the network.
pub const PROCESS_UPLOAD: Metric = Metric {
    name: "Upload",
    summary: "How fast this Process sends data to the network, in bytes each second.",
    explanation: "This is how much data this Process sent over the network since the last \
        Sample, counted each second. Data that Processes send each other inside this Mac is not \
        counted, because it never leaves the Mac. macOS gives ChiBeChi this number for your own \
        Processes only, so it is unavailable for Protected Processes.",
    unit: Unit::FileSizePerSecond,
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
        let [(bottom, _), (middle, low), (top, high)] = levels.bands();
        let low = self.unit.format_scale(low);
        let high = self.unit.format_scale(high);
        let mut legend = [
            (bottom, format!("under {low}")),
            (middle, format!("{low} to {high}")),
            (top, format!("{high} or more")),
        ];
        if levels.lower_is_worse() {
            legend.reverse();
        }
        Some(legend.map(|(level, range)| (level, format!("{}: {range}", levels.name(level)))))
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
///
/// Usually a higher value is the less healthy one. When `red_from` is below
/// `yellow_from`, a lower value is the less healthy one, as for Wi-Fi signal
/// strength. Either way, each Level starts at its boundary value and goes up
/// to the next boundary, not included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    /// The value where yellow starts.
    pub yellow_from: f64,
    /// The value where red starts.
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
        let [(bottom, _), (middle, low), (top, high)] = self.bands();
        if value >= high {
            top
        } else if value >= low {
            middle
        } else {
            bottom
        }
    }

    /// Whether a lower value is the less healthy one, as for Wi-Fi signal
    /// strength.
    fn lower_is_worse(&self) -> bool {
        self.red_from < self.yellow_from
    }

    /// Each Level with the value where it starts, lowest values first. The
    /// first Level covers every value below the second one's start.
    pub fn bands(&self) -> [(Level, f64); 3] {
        if self.lower_is_worse() {
            [
                (Level::Red, f64::NEG_INFINITY),
                (Level::Yellow, self.red_from),
                (Level::Green, self.yellow_from),
            ]
        } else {
            [
                (Level::Green, f64::NEG_INFINITY),
                (Level::Yellow, self.yellow_from),
                (Level::Red, self.red_from),
            ]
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
    /// A whole number, with thousands separators: "1,234".
    Count,
    /// A size in bytes, written like Finder writes file and disk sizes
    /// (base 1000): "999 bytes", "1 KB", "12.3 MB", "494.38 GB".
    FileSize,
    /// Bytes moved each second, written like [`Unit::FileSize`] per second,
    /// with zero as a number: "0 bytes/s", "12.3 MB/s".
    FileSizePerSecond,
    /// A radio signal level in decibel-milliwatts, as the Wi-Fi menu writes
    /// it: "-57 dBm". It is below 0, and closer to 0 is stronger.
    Dbm,
    /// A link speed in megabits per second, with no decimals: "1,200 Mbps".
    Mbps,
}

impl Unit {
    fn format(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.1}%"),
            Unit::MemorySize => format_memory_size(value),
            Unit::Count => group_thousands(value.round() as u64),
            Unit::FileSize => format_file_size(value),
            Unit::FileSizePerSecond if value.round() == 0.0 => String::from("0 bytes/s"),
            Unit::FileSizePerSecond => format!("{}/s", format_file_size(value)),
            Unit::Dbm => format!("{value:.0} dBm"),
            Unit::Mbps => format!("{} Mbps", group_thousands(value.round() as u64)),
        }
    }

    /// The highest value a chart of this unit shows, or `None` when the unit
    /// has no fixed top and a chart scales to its data.
    pub fn full_scale(self) -> Option<f64> {
        match self {
            Unit::Percent => Some(100.0),
            Unit::MemorySize
            | Unit::Count
            | Unit::FileSize
            | Unit::FileSizePerSecond
            | Unit::Dbm
            | Unit::Mbps => None,
        }
    }

    /// A round value on a scale, such as a chart axis label or a Level
    /// boundary in a legend, with no decimals: "60%".
    pub fn format_scale(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.0}%"),
            Unit::MemorySize
            | Unit::Count
            | Unit::FileSize
            | Unit::FileSizePerSecond
            | Unit::Dbm
            | Unit::Mbps => self.format(value),
        }
    }
}

/// Writes a memory size the way macOS writes it in memory style
/// (`ByteCountFormatter.CountStyle.memory`, checked on macOS 27.3). Under
/// 1 KB it counts bytes. Above, it picks the largest unit (each 1024 times
/// the last) whose rounded value stays under 1024, rounds half up to 0
/// decimals for KB, 1 for MB and 2 for larger units, and drops trailing
/// zeros.
fn format_memory_size(bytes: f64) -> String {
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
        2..1024 => return format!("{} bytes", group_thousands(bytes)),
        _ => {}
    }
    let mut size = bytes as f64;
    for (unit, decimals) in UNITS {
        size /= 1024.0;
        let scale = 10_u64.pow(decimals);
        let rounded = (size * scale as f64).round() as u64;
        if rounded < 1024 * scale {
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
    unreachable!("a u64 byte count is under 16 EB")
}

/// Writes a size the way Finder writes it (`ByteCountFormatter.CountStyle
/// .file`, checked on macOS 27.3): the same as [`format_memory_size`], but
/// each unit is 1000 times the last and the rounded value stays under 1000:
/// "999 bytes", "1 KB", "1 MB" for 999,500 bytes, "494.38 GB". It rounds in
/// whole numbers, because dividing by 1000 is not exact in binary and
/// 1,005,000,000 bytes must round up to "1.01 GB".
fn format_file_size(bytes: f64) -> String {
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
        2..1000 => return format!("{bytes} bytes"),
        _ => {}
    }
    let mut unit_bytes: u128 = 1;
    for (unit, decimals) in UNITS {
        unit_bytes *= 1000;
        let scale = 10_u128.pow(decimals);
        // `bytes / unit_bytes` with `decimals` decimals, rounded half up.
        let rounded = (u128::from(bytes) * scale * 2 + unit_bytes) / (unit_bytes * 2);
        if rounded < 1000 * scale {
            let whole = rounded / scale;
            let fraction = format!("{:0width$}", rounded % scale, width = decimals as usize);
            let fraction = fraction.trim_end_matches('0');
            return if fraction.is_empty() {
                format!("{whole} {unit}")
            } else {
                format!("{whole}.{fraction} {unit}")
            };
        }
    }
    unreachable!("a u64 byte count is under 19 EB")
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
