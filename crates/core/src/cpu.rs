//! The CPU in depth: its clusters and cores, clock speeds, load average,
//! user/system split and power. Holds what a Sample keeps about them, the
//! Metric of each one, and the Monitor queries the CPU page shows.

use serde::{Deserialize, Serialize};

use crate::{
    Cpu, Levels, Metric, Monitor, Platform, Point, QueryError, TimeRange, Unavailable, Unit, Value,
};

/// How many threads were running or waiting for a core, on average, over
/// the last 1, 5 and 15 minutes, as `uptime` and `top` show it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoadAverage {
    pub one_minute: f64,
    pub five_minutes: f64,
    pub fifteen_minutes: f64,
}

/// What kind of cores a cluster has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClusterKind {
    /// Fast cores for heavy work.
    Performance,
    /// Cores that use little power, for light and background work.
    Efficiency,
}

/// A group of CPU cores that share one clock speed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuCluster {
    pub kind: ClusterKind,
    /// The cluster's cores, in macOS's CPU number order.
    pub cores: Vec<CpuCore>,
    /// How fast the cores ran while they worked since the previous Sample, in
    /// MHz.
    #[serde(default)]
    pub clock_speed_mhz: Value<f64>,
    /// The highest clock speed the cluster can run at, in MHz.
    #[serde(default)]
    pub top_clock_speed_mhz: Value<f64>,
}

/// One CPU core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuCore {
    /// The number macOS gives this core, counted from 0.
    pub number: u32,
    /// How busy the core was since the previous Sample, from 0 (idle) to 100
    /// (busy all the time).
    #[serde(default)]
    pub load_percent: Value<f64>,
}

impl CpuCluster {
    /// How busy the cluster's cores were together, from 0 to 100: the average
    /// of their loads. Unavailable when any core's load is.
    pub fn load(&self) -> Value<f64> {
        if self.cores.is_empty() {
            return Value::Unavailable(Unavailable::NotReported);
        }
        let mut total = 0.0;
        for core in &self.cores {
            match &core.load_percent {
                Value::Available(load) => total += load,
                Value::Unavailable(reason) => return Value::Unavailable(reason.clone()),
            }
        }
        Value::Available(total / self.cores.len() as f64)
    }

    /// The Metric of this cluster's clock speed. Its chart tops out at the
    /// cluster's top speed, and its Levels are shares of that speed, because
    /// each kind of core has its own top speed.
    pub fn clock_speed_metric(&self) -> Metric {
        let Some(&top) = self.top_clock_speed_mhz.available() else {
            return CLOCK_SPEED;
        };
        // Level boundaries are rounded to 0.1 GHz, so the legend shows them
        // exactly.
        let share = |share: f64| (top * share / 100.0).round() * 100.0;
        Metric {
            unit: Unit::Megahertz {
                full_scale: top.ceil() as u16,
            },
            levels: Some(Levels {
                yellow_from: share(0.6),
                red_from: share(0.9),
                green_name: "Saving power",
                yellow_name: "Fast",
                red_name: "Top speed",
            }),
            ..CLOCK_SPEED
        }
    }
}

/// The name of each cluster as the user reads it: "Performance cluster",
/// "Efficiency cluster", and numbered ("Performance cluster 2") when the Mac
/// has more than one cluster of a kind.
pub fn cluster_names(clusters: &[CpuCluster]) -> Vec<String> {
    clusters
        .iter()
        .enumerate()
        .map(|(index, cluster)| {
            let kind = match cluster.kind {
                ClusterKind::Performance => "Performance",
                ClusterKind::Efficiency => "Efficiency",
            };
            let same_kind = |other: &CpuCluster| other.kind == cluster.kind;
            if clusters.iter().filter(|other| same_kind(other)).count() == 1 {
                format!("{kind} cluster")
            } else {
                let number = clusters[..index]
                    .iter()
                    .filter(|other| same_kind(other))
                    .count()
                    + 1;
                format!("{kind} cluster {number}")
            }
        })
        .collect()
}

/// A CPU value the CPU page shows over time, beside total CPU load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CpuDetail {
    UserLoad,
    SystemLoad,
    Power,
}

impl CpuDetail {
    /// What this detail means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            CpuDetail::UserLoad => &USER_CPU,
            CpuDetail::SystemLoad => &SYSTEM_CPU,
            CpuDetail::Power => &CPU_POWER,
        }
    }

    fn value(self, cpu: &Cpu) -> Value<f64> {
        match self {
            CpuDetail::UserLoad => cpu.user_load_percent.clone(),
            CpuDetail::SystemLoad => cpu.system_load_percent.clone(),
            CpuDetail::Power => cpu.power_watts.clone(),
        }
    }
}

impl<P: Platform> Monitor<P> {
    /// One CPU detail over `range`, oldest point first.
    pub fn cpu(&self, detail: CpuDetail, range: TimeRange) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| detail.value(&sample.cpu))
    }

    /// The CPU clusters at the newest Sample, performance clusters first, or
    /// why they are unavailable.
    pub fn cpu_clusters(&self) -> Result<&[CpuCluster], Unavailable> {
        match self.newest().map(|sample| &sample.cpu.clusters) {
            Some(Value::Available(clusters)) => Ok(clusters),
            Some(Value::Unavailable(reason)) => Err(reason.clone()),
            None => Err(Unavailable::NeedsEarlierSample),
        }
    }

    /// The clock speed of the cluster at `index` in
    /// [`cpu_clusters`](Self::cpu_clusters) over `range`, oldest point first.
    pub fn cluster_clock_speed(
        &self,
        index: usize,
        range: TimeRange,
    ) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| match &sample.cpu.clusters {
            Value::Available(clusters) => clusters
                .get(index)
                .map_or(Value::Unavailable(Unavailable::NotReported), |cluster| {
                    cluster.clock_speed_mhz.clone()
                }),
            Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
        })
    }

    /// The load average at the newest Sample.
    pub fn load_average(&self) -> Value<LoadAverage> {
        self.newest().map_or(
            Value::Unavailable(Unavailable::NeedsEarlierSample),
            |sample| sample.cpu.load_average.clone(),
        )
    }

    /// The Metric of the load average. Its Levels depend on how many cores
    /// the newest Sample found: the load turns yellow at 70% of the core
    /// count and red when there is more work than cores. It has no Levels
    /// while the core count is unknown.
    pub fn load_average_metric(&self) -> Metric {
        let Ok(clusters) = self.cpu_clusters() else {
            return LOAD_AVERAGE;
        };
        let cores = clusters
            .iter()
            .map(|cluster| cluster.cores.len())
            .sum::<usize>() as f64;
        if cores == 0.0 {
            return LOAD_AVERAGE;
        }
        Metric {
            levels: Some(Levels {
                yellow_from: cores * 0.7,
                red_from: cores,
                green_name: "Normal",
                yellow_name: "Busy",
                red_name: "Overloaded",
            }),
            ..LOAD_AVERAGE
        }
    }
}

/// The part of the CPU load that Processes spend running their own code.
const USER_CPU: Metric = Metric {
    name: "User CPU load",
    summary: "How much of the processor's time went to Apps and other Processes doing their own \
        work, from 0% to 100%.",
    explanation: "Total CPU load has two parts. This part is the time the cores spent running \
        the code of Apps and other Processes, for example a web page in Safari or a build in \
        Terminal. Terminal tools such as top call it \"user\" time. It is usually the bigger \
        part. If it stays high, look at the top Processes to see which one uses the CPU.",
    unit: Unit::Percent,
    levels: Some(Levels {
        yellow_from: 60.0,
        red_from: 90.0,
        green_name: "Normal",
        yellow_name: "Busy",
        red_name: "At its limit",
    }),
};

/// The part of the CPU load that macOS spends working for Processes.
const SYSTEM_CPU: Metric = Metric {
    name: "System CPU load",
    summary: "How much of the processor's time macOS itself used to do work for Processes, \
        from 0% to 100%.",
    explanation: "Total CPU load has two parts. This part is the time the cores spent in macOS \
        itself (the kernel), for example to read and write files, send network data or manage \
        memory for Processes. Terminal tools such as top call it \"sys\" time. It is usually \
        much smaller than the user part. A high value can mean heavy disk or network work, or \
        that the Mac is short of memory.",
    unit: Unit::Percent,
    levels: Some(Levels {
        yellow_from: 25.0,
        red_from: 50.0,
        green_name: "Normal",
        yellow_name: "High",
        red_name: "Very high",
    }),
};

/// The power all CPU cores draw.
const CPU_POWER: Metric = Metric {
    name: "CPU power",
    summary: "How much electrical power the CPU uses right now, in watts.",
    explanation: "The more work the CPU does, the more power it uses and the warmer the Mac \
        gets. On a laptop, more power also empties the battery faster. A resting CPU uses \
        well under 1 W. Heavy work can take 15 W or more.",
    unit: Unit::Watts { full_scale: 40 },
    levels: Some(Levels {
        yellow_from: 15.0,
        red_from: 30.0,
        green_name: "Light",
        yellow_name: "Heavy",
        red_name: "Very heavy",
    }),
};

/// How busy the cores of one cluster are.
pub const CLUSTER_LOAD: Metric = Metric {
    name: "Cluster load",
    summary: "How busy the cores of this cluster were in the last moment, from 0% (resting) to \
        100% (every core working).",
    explanation: "The chip groups its cores into clusters. Performance clusters have fast cores \
        for heavy work. Efficiency clusters have cores that use little power, for light and \
        background work. This is how busy the cores of one cluster were on average, and each \
        bar shows one core. If one core is full while the others rest, one Process is doing \
        work that it cannot spread over several cores.",
    unit: Unit::Percent,
    levels: Some(Levels {
        yellow_from: 60.0,
        red_from: 90.0,
        green_name: "Normal",
        yellow_name: "Busy",
        red_name: "At its limit",
    }),
};

/// How fast the cores of one cluster run. A template:
/// [`CpuCluster::clock_speed_metric`] gives it the cluster's top speed and
/// Levels.
const CLOCK_SPEED: Metric = Metric {
    name: "Clock speed",
    summary: "How fast the cores of this cluster ran while they worked, in gigahertz (billions \
        of steps per second).",
    explanation: "macOS changes the speed of each cluster all the time. It slows the cores down \
        to save power and keep the Mac cool when there is little to do, and speeds them up to \
        their top speed for heavy work. This is the average speed while the cores worked since \
        the last Sample. If the speed stays low while the CPU load is high, the Mac may be \
        slowing itself down because it is hot.",
    // Apple Silicon cores top out under 5 GHz.
    unit: Unit::Megahertz { full_scale: 5000 },
    levels: None,
};

/// How many threads run or wait for a core. A template:
/// [`Monitor::load_average_metric`] gives it Levels for the Mac's core count.
const LOAD_AVERAGE: Metric = Metric {
    name: "Load average",
    summary: "How many threads were working or waiting for a core, on average, over the last \
        1, 5 and 15 minutes.",
    explanation: "Each core works on one thread at a time. The load average counts the threads \
        that were running on a core or waiting for one, averaged over the last 1, 5 and 15 \
        minutes, as the uptime and top tools in Terminal show it. Compare it with the number \
        of cores. When it is lower, the Mac has room to spare. When it is higher, work waits \
        for a free core and the Mac can feel slow. If the 1-minute number is higher than the \
        15-minute number, the load is going up.",
    unit: Unit::Decimal,
    levels: None,
};
