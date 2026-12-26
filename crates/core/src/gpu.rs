//! The GPU: the values a Sample keeps, the Metric of each one, and the
//! Monitor query the GPU page shows.

use serde::{Deserialize, Serialize};

use crate::{Levels, Metric, Monitor, Platform, Point, QueryError, TimeRange, Unit, Value};

/// GPU load, clock speed and power, each measured since the previous Sample.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Gpu {
    /// How much of the time the GPU was working, from 0 to 100 percent.
    pub load_percent: Value<f64>,
    /// The GPU's average clock speed while it was working, in MHz. 0 when
    /// it rested, switched off, the whole time.
    pub clock_mhz: Value<f64>,
    /// Power the GPU drew, in watts.
    pub power_watts: Value<f64>,
}

/// A GPU metric the GPU page shows over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuMetric {
    Load,
    ClockSpeed,
    Power,
}

impl GpuMetric {
    /// Every GPU metric, in the order the GPU page shows them.
    pub const ALL: [GpuMetric; 3] = [GpuMetric::Load, GpuMetric::ClockSpeed, GpuMetric::Power];

    /// What this metric means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            GpuMetric::Load => &GPU_LOAD,
            GpuMetric::ClockSpeed => &GPU_CLOCK_SPEED,
            GpuMetric::Power => &GPU_POWER,
        }
    }

    pub(crate) fn value(self, gpu: &Gpu) -> Value<f64> {
        match self {
            GpuMetric::Load => gpu.load_percent.clone(),
            GpuMetric::ClockSpeed => gpu.clock_mhz.clone(),
            GpuMetric::Power => gpu.power_watts.clone(),
        }
    }
}

impl<P: Platform> Monitor<P> {
    /// One GPU metric over `range`, oldest point first.
    pub fn gpu(&self, metric: GpuMetric, range: TimeRange) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| metric.value(&sample.gpu))
    }
}

/// How busy the GPU is.
const GPU_LOAD: Metric = Metric {
    name: "GPU load",
    summary: "How busy the Mac's GPU (graphics processor) is, from 0% (resting) to 100% (working \
        all the time).",
    explanation: "The GPU draws everything on the screen, and runs games, video effects and \
        machine learning. GPU load is how much of the last moment the GPU was working. A low \
        number means it has room to spare. Games, video editing and 3D Apps can keep it high, \
        which is what the GPU is built for. If it stays high while you do nothing heavy, look \
        for the Process that uses the most GPU.",
    unit: Unit::Percent,
    levels: Some(Levels {
        yellow_from: 60.0,
        red_from: 90.0,
        green_name: "Normal",
        yellow_name: "Busy",
        red_name: "At its limit",
    }),
};

/// How fast the GPU runs while it works.
const GPU_CLOCK_SPEED: Metric = Metric {
    name: "GPU clock speed",
    summary: "How fast the GPU runs while it works, in megahertz (millions of steps a second).",
    explanation: "The GPU speeds up when it has a lot to draw or compute, and slows down to save \
        energy when it has little. This is its average speed while it worked in the last \
        moment. When it rests the whole time, it switches off and reads 0 MHz. Its top speed \
        depends on the Mac's chip, from about 1.3 to 1.8 GHz on Apple Silicon. A GPU that \
        stays near its top speed is working as hard as it can.",
    unit: Unit::Megahertz { full_scale: 2000 },
    // Level boundaries from 1 GHz are whole tenths of a GHz, so the legend
    // writes them exactly.
    levels: Some(Levels {
        yellow_from: 750.0,
        red_from: 1300.0,
        green_name: "Saving energy",
        yellow_name: "Working",
        red_name: "Working hard",
    }),
};

/// Power the GPU draws. The Sensors page shows it too.
pub(crate) const GPU_POWER: Metric = Metric {
    name: "GPU power",
    summary: "How much electrical power the GPU uses right now, in watts.",
    explanation: "The GPU uses more power when it draws games, edits video or runs machine \
        learning. More power makes the Mac warmer and, on a laptop, empties the battery \
        faster. A resting GPU uses well under 1 W. Heavy work can take 15 W or more.",
    unit: Unit::Watts { full_scale: 40 },
    levels: Some(Levels {
        yellow_from: 15.0,
        red_from: 30.0,
        green_name: "Light",
        yellow_name: "Heavy",
        red_name: "Very heavy",
    }),
};
