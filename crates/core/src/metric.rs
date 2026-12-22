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
    /// Where the metric turns yellow and red.
    pub levels: Levels,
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
    levels: Levels {
        yellow_from: 60.0,
        red_from: 90.0,
        green_name: "Normal",
        yellow_name: "Busy",
        red_name: "At its limit",
    },
};

impl Metric {
    /// A value as the user reads it, or why it is unavailable. Never "0" for
    /// an unavailable value.
    pub fn format(&self, value: &Value<f64>) -> String {
        match value {
            Value::Available(value) => self.unit.format(*value),
            Value::Unavailable(reason) => format!("Unavailable: {reason}"),
        }
    }

    /// The Level of a value, or `None` when the value is unavailable.
    pub fn level(&self, value: &Value<f64>) -> Option<Level> {
        value.available().map(|value| self.levels.level(*value))
    }

    /// What each Level means for this metric, green first, such as
    /// "Normal: under 60%".
    pub fn legend(&self) -> [(Level, String); 3] {
        let [(bottom, _), (middle, low), (top, high)] = self.levels.bands();
        let low = self.unit.format_scale(low);
        let high = self.unit.format_scale(high);
        let mut legend = [
            (bottom, format!("under {low}")),
            (middle, format!("{low} to {high}")),
            (top, format!("{high} or more")),
        ];
        if self.levels.lower_is_worse() {
            legend.reverse();
        }
        legend.map(|(level, range)| (level, format!("{}: {range}", self.levels.name(level))))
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
/// charge. Either way, each Level starts at its boundary value and goes up to
/// the next boundary, not included.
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
    pub fn lower_is_worse(&self) -> bool {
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
    /// A percent from 0 to 100, with one decimal like Activity Monitor's
    /// "% CPU" column: "12.3%".
    Percent,
    /// A percent from 0 to 100 with no decimals, like Activity Monitor's
    /// remaining battery charge: "87%".
    WholePercent,
    /// Degrees Celsius with no decimals: "45°C".
    Celsius,
    /// Fan speed in revolutions per minute: "1,200 rpm".
    Rpm,
    /// Power in watts with one decimal: "4.2 W". A chart of it goes from 0
    /// to `full_scale` watts.
    Watts { full_scale: u16 },
    /// A whole number, such as a battery's cycle count: "1,024".
    Count,
    /// A duration in minutes, written as hours and minutes like Activity
    /// Monitor's battery time remaining: "3:05".
    Minutes,
}

impl Unit {
    fn format(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.1}%"),
            Unit::Watts { .. } => format!("{value:.1} W"),
            Unit::WholePercent | Unit::Celsius | Unit::Rpm | Unit::Count | Unit::Minutes => {
                self.format_scale(value)
            }
        }
    }

    /// The highest value a chart of this unit shows.
    pub fn full_scale(self) -> f64 {
        match self {
            Unit::Percent | Unit::WholePercent => 100.0,
            // Apple Silicon slows down to cool itself at about 100°C.
            Unit::Celsius => 110.0,
            // Mac fans top out at about 5,000 to 6,000 rpm.
            Unit::Rpm => 6000.0,
            Unit::Watts { full_scale } => f64::from(full_scale),
            // Apple rates its batteries for 1,000 cycles.
            Unit::Count => 1500.0,
            Unit::Minutes => 600.0,
        }
    }

    /// A round value on a scale, such as a chart axis label or a Level
    /// boundary in a legend, with no decimals: "60%".
    pub fn format_scale(self, value: f64) -> String {
        match self {
            Unit::Percent | Unit::WholePercent => format!("{value:.0}%"),
            Unit::Celsius => format!("{value:.0}°C"),
            Unit::Rpm => format!("{} rpm", group_thousands(value)),
            Unit::Watts { .. } => format!("{value:.0} W"),
            Unit::Count => group_thousands(value),
            Unit::Minutes => {
                let minutes = value.round().max(0.0) as u64;
                format!("{}:{:02}", minutes / 60, minutes % 60)
            }
        }
    }
}

/// A value rounded to a whole number, with a comma between each group of
/// three digits: "12,345".
fn group_thousands(value: f64) -> String {
    let digits = (value.round().max(0.0) as u64).to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}
