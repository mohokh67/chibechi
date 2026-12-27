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

/// How much GPU time one Process used.
pub const PROCESS_GPU: Metric = Metric {
    name: "GPU",
    summary: "How much of the GPU's time this Process used in the last moment, where 100% is the \
        whole GPU busy all the time.",
    explanation: "The GPU (graphics processor) draws the screen and runs games, video effects and \
        machine learning. This number is how much of the GPU's time the work of this Process \
        took since the last Sample. Most Processes use none. Apps that draw a lot, such as \
        games, video editors and web browsers that play video, use the most. macOS gives this \
        number for every Process, Protected Processes included, so it needs no Helper.",
    unit: Unit::Percent,
    levels: None,
};

/// How fast one Process reads from disk.
pub const PROCESS_DISK_READ: Metric = Metric {
    name: "Disk read",
    summary: "How much data this Process read from disk each second in the last moment.",
    explanation: "A Process reads from the disk when it opens files, loads its own program or \
        looks through folders. This number is how much it read from the disk each second since \
        the last Sample. Data that macOS already keeps in memory is not counted, because \
        reading it does not touch the disk. A Process that reads a lot for a long time can make \
        other Apps wait for the disk.",
    unit: Unit::FileSizePerSecond,
    levels: None,
};

/// How fast one Process writes to disk.
pub const PROCESS_DISK_WRITE: Metric = Metric {
    name: "Disk write",
    summary: "How much data this Process wrote to disk each second in the last moment.",
    explanation: "A Process writes to the disk when it saves files, keeps caches or writes logs. \
        This number is how much it wrote to the disk each second since the last Sample. A \
        Process that writes a lot for a long time can make other Apps wait for the disk, and \
        it wears the SSD a little faster.",
    unit: Unit::FileSizePerSecond,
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
        is not counted, because it never leaves the Mac. For a Protected Process, ChiBeChi needs \
        the Helper and an admin account to read it, and does not count the last data of a \
        connection that closed since the last Sample.",
    unit: Unit::FileSizePerSecond,
    levels: None,
};

/// How fast one Process sends data to the network.
pub const PROCESS_UPLOAD: Metric = Metric {
    name: "Upload",
    summary: "How fast this Process sends data to the network, in bytes each second.",
    explanation: "This is how much data this Process sent over the network since the last \
        Sample, counted each second. Data that Processes send each other inside this Mac is not \
        counted, because it never leaves the Mac. For a Protected Process, ChiBeChi needs the \
        Helper and an admin account to read it, and does not count the last data of a \
        connection that closed since the last Sample.",
    unit: Unit::FileSizePerSecond,
    levels: None,
};

/// How much data came in through one Connection.
pub const CONNECTION_BYTES_IN: Metric = Metric {
    name: "Bytes in",
    summary: "How much data this Connection received since it opened.",
    explanation: "Each Connection counts the data that came in from the other end, from the \
        moment it opened. A big number on a Connection to an address you do not know can show \
        which Process downloads the most.",
    unit: Unit::FileSize,
    levels: None,
};

/// How much data went out through one Connection.
pub const CONNECTION_BYTES_OUT: Metric = Metric {
    name: "Bytes out",
    summary: "How much data this Connection sent since it opened.",
    explanation: "Each Connection counts the data it sent to the other end, from the moment it \
        opened. A big number shows which Process uploads the most.",
    unit: Unit::FileSize,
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
            Value::Available(number) => match (self.unit, self.levels) {
                // A metric whose value is a Level reads as the Level's name.
                (Unit::Level, Some(levels)) => levels.name(levels.level(*number)).to_owned(),
                _ => self.unit.format(*number),
            },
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
        if self.unit == Unit::Level {
            // macOS reports the Level itself, so no range of values goes with
            // it.
            return Some(
                [Level::Green, Level::Yellow, Level::Red]
                    .map(|level| (level, levels.name(level).to_owned())),
            );
        }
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
/// `yellow_from`, a lower value is the less healthy one, as for battery
/// charge or Wi-Fi signal strength. Either way, each Level starts at its
/// boundary value and goes up to the next boundary, not included.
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

    /// Whether a lower value is the less healthy one, as for battery charge.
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
    /// A whole number, with thousands separators, such as a battery's cycle
    /// count: "1,024".
    Count,
    /// A memory size of the whole Mac, written like the memory summary under
    /// Activity Monitor's Memory table: the same as [`Unit::MemorySize`], but
    /// with every decimal kept and zero written as a number: "32.00 GB",
    /// "100.0 MB", "0 bytes".
    SystemMemorySize,
    /// Memory moved each second, written like [`Unit::SystemMemorySize`] per
    /// second: "0 bytes/s", "11.8 MB/s".
    MemorySizePerSecond,
    /// A Level that macOS reports itself instead of an amount: 0 is green, 1
    /// yellow and 2 red. It reads as the Level's name, such as "Normal".
    Level,
    /// A number with two decimals, as Terminal writes the load average:
    /// "2.31".
    Decimal,
    /// A clock speed, given in megahertz and written like "972 MHz" or, from
    /// 1,000 MHz, "3.21 GHz". A chart of it goes from 0 to `full_scale` MHz.
    Megahertz { full_scale: u16 },
    /// Power in watts with one decimal: "4.2 W". A chart of it goes from 0
    /// to `full_scale` watts.
    Watts { full_scale: u16 },
    /// A percent from 0 to 100 with no decimals, like Activity Monitor's
    /// remaining battery charge: "87%".
    WholePercent,
    /// Degrees Celsius with no decimals: "45°C".
    Celsius,
    /// Fan speed in revolutions per minute: "1,200 rpm".
    Rpm,
    /// A duration in minutes, written as hours and minutes like Activity
    /// Monitor's battery time remaining: "3:05".
    Minutes,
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
    pub(crate) fn format(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.1}%"),
            Unit::MemorySize => format_memory_size(value, false),
            Unit::Count => group_thousands(value.round() as u64),
            Unit::SystemMemorySize => format_memory_size(value, true),
            Unit::MemorySizePerSecond => format!("{}/s", format_memory_size(value, true)),
            // Only a Level metric without Levels gets here; it has no names.
            Unit::Level => format!("{value:.0}"),
            Unit::Decimal => format!("{value:.2}"),
            Unit::Megahertz { .. } if value.round() >= 1000.0 => {
                format!("{:.2} GHz", value / 1000.0)
            }
            Unit::Megahertz { .. } => format!("{value:.0} MHz"),
            Unit::Watts { .. } => format!("{value:.1} W"),
            Unit::WholePercent => format!("{value:.0}%"),
            Unit::Celsius | Unit::Rpm | Unit::Minutes => self.format_scale(value),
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
            Unit::Percent | Unit::WholePercent => Some(100.0),
            Unit::Megahertz { full_scale } | Unit::Watts { full_scale } => {
                Some(f64::from(full_scale))
            }
            // Apple Silicon slows down to cool itself at about 100°C.
            Unit::Celsius => Some(110.0),
            // Mac fans top out at about 5,000 to 6,000 rpm.
            Unit::Rpm => Some(6000.0),
            Unit::Minutes => Some(600.0),
            Unit::MemorySize
            | Unit::Count
            | Unit::SystemMemorySize
            | Unit::MemorySizePerSecond
            | Unit::Level
            | Unit::Decimal
            | Unit::FileSize
            | Unit::FileSizePerSecond
            | Unit::Dbm
            | Unit::Mbps => None,
        }
    }

    /// The values of the lines of a chart whose highest point is `highest`,
    /// evenly spread from 0 to the top. The top is the unit's full scale, or
    /// else the next round value, so it changes seldom.
    /// [`Unit::format_scale`] writes each line of a size without rounding it.
    pub fn chart_scale(self, highest: f64) -> Vec<f64> {
        let (top, parts) = match (self, self.full_scale()) {
            (_, Some(top)) => (top, 5),
            // Counted in 1024s: the powers of 2, which stay exact in quarters.
            (Unit::MemorySize | Unit::SystemMemorySize | Unit::MemorySizePerSecond, None) => {
                let mut top = 1024.0 * 1024.0;
                while top < highest {
                    top *= 2.0;
                }
                (top, 4)
            }
            // Counted in 1000s: 5, 10, 20, 50 and so on. No page draws a chart
            // of the other units that get here.
            (_, None) => {
                let mut top = 5000.0;
                for step in [2.0, 2.0, 2.5].into_iter().cycle() {
                    if top >= highest {
                        break;
                    }
                    top *= step;
                }
                (top, 5)
            }
        };
        (0..=parts)
            .map(|part| top * f64::from(part) / f64::from(parts))
            .collect()
    }

    /// A round value on a scale, such as a chart axis label or a Level
    /// boundary in a legend, with no decimals: "60%".
    pub fn format_scale(self, value: f64) -> String {
        match self {
            Unit::Percent | Unit::WholePercent => format!("{value:.0}%"),
            Unit::Decimal => trim_decimals(value, 2),
            Unit::Megahertz { .. } if value.round() >= 1000.0 => {
                format!("{} GHz", trim_decimals(value / 1000.0, 1))
            }
            Unit::Watts { .. } => format!("{value:.0} W"),
            Unit::MemorySize
            | Unit::Count
            | Unit::SystemMemorySize
            | Unit::MemorySizePerSecond
            | Unit::Level
            | Unit::Megahertz { .. }
            | Unit::FileSize
            | Unit::FileSizePerSecond
            | Unit::Dbm
            | Unit::Mbps => self.format(value),
            Unit::Celsius => format!("{value:.0}°C"),
            Unit::Rpm => format!("{} rpm", group_thousands(value.round().max(0.0) as u64)),
            Unit::Minutes => {
                let minutes = value.round().max(0.0) as u64;
                format!("{}:{:02}", minutes / 60, minutes % 60)
            }
        }
    }
}

/// `value` with at most `decimals` decimals and no trailing zeros: "8.4",
/// "12".
fn trim_decimals(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// Writes a memory size the way macOS writes it in memory style
/// (`ByteCountFormatter.CountStyle.memory`, checked on macOS 27.3). Under
/// 1 KB it counts bytes. Above, it picks the largest unit (each 1024 times
/// the last) whose rounded value stays under 1024, rounds half up to 0
/// decimals for KB, 1 for MB and 2 for larger units, and drops trailing
/// zeros.
///
/// With `pad`, it keeps trailing zeros and writes zero as "0 bytes", like
/// Activity Monitor's memory summary (the formatter's
/// `zeroPadsFractionDigits` on and `allowsNonnumericFormatting` off).
fn format_memory_size(bytes: f64, pad: bool) -> String {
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
        0 if !pad => return String::from("Zero KB"),
        1 => return String::from("1 byte"),
        0..1024 => return format!("{} bytes", group_thousands(bytes)),
        _ => {}
    }
    let mut size = bytes as f64;
    for (unit, decimals) in UNITS {
        size /= 1024.0;
        let scale = 10_u64.pow(decimals);
        let rounded = (size * scale as f64).round() as u64;
        if rounded < 1024 * scale {
            let whole = group_thousands(rounded / scale);
            let digits = format!("{:0width$}", rounded % scale, width = decimals as usize);
            let fraction = match decimals {
                0 => "",
                _ if pad => &digits,
                _ => digits.trim_end_matches('0'),
            };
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
