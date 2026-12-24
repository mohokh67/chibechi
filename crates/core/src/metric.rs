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
        let yellow = self.unit.format_scale(self.levels.yellow_from);
        let red = self.unit.format_scale(self.levels.red_from);
        [
            (Level::Green, format!("under {yellow}")),
            (Level::Yellow, format!("{yellow} to {red}")),
            (Level::Red, format!("{red} or more")),
        ]
        .map(|(level, range)| (level, format!("{}: {range}", self.levels.name(level))))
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
    /// A percent from 0 to 100, with one decimal like Activity Monitor's
    /// "% CPU" column: "12.3%".
    Percent,
}

impl Unit {
    fn format(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.1}%"),
        }
    }

    /// The highest value a chart of this unit shows.
    pub fn full_scale(self) -> f64 {
        match self {
            Unit::Percent => 100.0,
        }
    }

    /// A round value on a scale, such as a chart axis label or a Level
    /// boundary in a legend, with no decimals: "60%".
    pub fn format_scale(self, value: f64) -> String {
        match self {
            Unit::Percent => format!("{value:.0}%"),
        }
    }
}
