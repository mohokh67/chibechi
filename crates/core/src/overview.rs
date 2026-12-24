//! The Overview: a tile for each part of the Mac with its main values, and a
//! summary of what the Mac is doing now in plain sentences, such as "Google
//! Chrome uses 38% of memory. The disk is idle." Both come from the newest
//! Sample, and the summary's rules are here, so tests can check them.

use crate::app::app_bundles;
use crate::diagnosis::{rank, users};
use crate::{
    DiskMetric, GpuMetric, Level, MemoryMetric, Metric, Monitor, NetworkSpeed, Platform, Resource,
    Sample, Sensor, TOTAL_CPU, Unavailable, Unit, Value,
};

/// Under this total CPU load, in percent, the CPU is idle.
const IDLE_CPU: f64 = 10.0;

/// Under this GPU load, in percent, the GPU is idle.
const IDLE_GPU: f64 = 5.0;

/// Under this read and write speed together, the disk is idle: 1 MB each
/// second.
const IDLE_DISK: f64 = 1_000_000.0;

/// Under this download and upload speed together, the network is idle:
/// 100 KB each second.
const IDLE_NETWORK: f64 = 100_000.0;

/// The summary names the App or Process that uses the most memory when it
/// uses at least this part of all the memory in the Mac.
const NAMED_MEMORY_SHARE: f64 = 0.1;

/// A tile of the Overview. Each shows the main values of one part of the Mac
/// and opens that part's page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tile {
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Sensors,
}

impl Tile {
    /// Every tile, in the order the Overview shows them.
    pub const ALL: [Tile; 6] = [
        Tile::Cpu,
        Tile::Memory,
        Tile::Gpu,
        Tile::Disk,
        Tile::Network,
        Tile::Sensors,
    ];

    /// The part of the Mac, as the sidebar names its page.
    pub fn name(self) -> &'static str {
        match self {
            Tile::Cpu => "CPU",
            Tile::Memory => "Memory",
            Tile::Gpu => "GPU",
            Tile::Disk => "Disk",
            Tile::Network => "Network",
            Tile::Sensors => "Sensors",
        }
    }

    /// The tile's values in `sample`, or why they are unavailable before the
    /// first Sample.
    fn values(self, sample: Option<&Sample>) -> Vec<TileValue> {
        let value = |metric: &'static Metric, value: &dyn Fn(&Sample) -> Value<f64>| TileValue {
            metric,
            value: sample.map_or(Value::Unavailable(Unavailable::NeedsEarlierSample), value),
        };
        match self {
            Tile::Cpu => vec![value(&TOTAL_CPU, &|sample| {
                sample.cpu.total_load_percent.clone()
            })],
            Tile::Memory => [MemoryMetric::Pressure, MemoryMetric::Used]
                .map(|metric| value(metric.metric(), &|sample| metric.value(&sample.memory)))
                .into(),
            Tile::Gpu => vec![value(GpuMetric::Load.metric(), &|sample| {
                GpuMetric::Load.value(&sample.gpu)
            })],
            Tile::Disk => DiskMetric::ALL
                .map(|metric| value(metric.metric(), &|sample| metric.value(&sample.disk)))
                .into(),
            Tile::Network => NetworkSpeed::ALL
                .map(|speed| value(speed.metric(), &|sample| speed.of_mac(&sample.network)))
                .into(),
            Tile::Sensors => [Sensor::ChipTemperature, Sensor::SystemPower]
                .map(|sensor| value(sensor.metric(), &|sample| sensor.value(&sample.sensors)))
                .into(),
        }
    }
}

/// One value on a tile, and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct TileValue {
    pub metric: &'static Metric,
    pub value: Value<f64>,
}

impl<P: Platform> Monitor<P> {
    /// The values `tile` shows, from the newest Sample, most important first.
    pub fn tile(&self, tile: Tile) -> Vec<TileValue> {
        tile.values(self.newest())
    }

    /// What the Mac is doing now, in plain sentences, from the newest Sample:
    /// the App or Process that uses the most CPU while the CPU is in use, the
    /// one that uses a big part of the memory, each part that is busy (yellow
    /// or red) with its values, high memory pressure, a warm chip, and then
    /// the parts that are idle. A value that is unavailable says nothing,
    /// so it never reads as 0.
    pub fn summary(&self) -> String {
        let Some(sample) = self.newest() else {
            return String::from("ChiBeChi has not taken a Sample yet.");
        };
        let processes = self.processes().unwrap_or(&[]);
        let bundles = app_bundles(processes);
        // The App or Process that uses the most of `resource`: an App counts
        // all its Processes together.
        let top = |resource| {
            users(processes.iter().zip(bundles.iter().copied()), resource)
                .into_iter()
                .filter(|user| user.amount > 0.0)
                .max_by(|a, b| a.amount.total_cmp(&b.amount))
        };
        let mut summary = Summary::default();

        let cpu = sample.cpu.total_load_percent.clone();
        if summary.part("CPU", IDLE_CPU, &[("", &TOTAL_CPU, cpu)])
            && let Some(user) = top(Resource::Cpu)
        {
            summary.say(format!("{} uses the most CPU.", user.who.name()));
        }

        let memory = &sample.memory;
        if let (Some(user), Value::Available(physical)) =
            (top(Resource::Memory), &memory.physical_bytes)
            && *physical > 0.0
            && user.amount / physical >= NAMED_MEMORY_SHARE
        {
            let share = Unit::WholePercent.format(user.amount / physical * 100.0);
            summary.say(format!("{} uses {share} of memory.", user.who.name()));
        }
        let pressure = MemoryMetric::Pressure.metric();
        if let Some(level) = unhealthy(pressure, &MemoryMetric::Pressure.value(memory)) {
            summary.say(format!(
                "Memory pressure is {}.",
                level_name(pressure, level)
            ));
        }

        let gpu = GpuMetric::Load;
        summary.part(
            "GPU",
            IDLE_GPU,
            &[("", gpu.metric(), gpu.value(&sample.gpu))],
        );
        let (read, write) = (DiskMetric::ReadSpeed, DiskMetric::WriteSpeed);
        summary.part(
            "disk",
            IDLE_DISK,
            &[
                ("reading", read.metric(), read.value(&sample.disk)),
                ("writing", write.metric(), write.value(&sample.disk)),
            ],
        );
        let (download, upload) = (NetworkSpeed::Download, NetworkSpeed::Upload);
        summary.part(
            "network",
            IDLE_NETWORK,
            &[
                (
                    "downloading",
                    download.metric(),
                    download.of_mac(&sample.network),
                ),
                ("uploading", upload.metric(), upload.of_mac(&sample.network)),
            ],
        );

        let chip = Sensor::ChipTemperature.metric();
        let temperature = Sensor::ChipTemperature.value(&sample.sensors);
        if let Some(level) = unhealthy(chip, &temperature) {
            summary.say(format!(
                "The chip is {} ({}).",
                level_name(chip, level),
                chip.format(&temperature)
            ));
        }

        summary.finish()
    }
}

/// The summary's sentences so far, and the parts of the Mac found idle.
#[derive(Default)]
struct Summary {
    sentences: Vec<String>,
    idle: Vec<&'static str>,
}

impl Summary {
    fn say(&mut self, sentence: String) {
        self.sentences.push(sentence);
    }

    /// Looks at one part of the Mac through its `values`, each with the word
    /// its sentence writes before it, such as "reading". The part is idle
    /// while its values together stay under `idle_below`, and busy while any
    /// value is yellow or red, which gives a sentence such as "The disk is
    /// busy (reading 120.5 MB/s, writing 3.2 MB/s)." Returns whether the part
    /// is in use: measured and not idle. A part with an unavailable value is
    /// left out, so it is never judged on some of its values only.
    fn part(
        &mut self,
        name: &'static str,
        idle_below: f64,
        values: &[(&str, &Metric, Value<f64>)],
    ) -> bool {
        let mut total = 0.0;
        for (_, _, value) in values {
            match value {
                Value::Available(value) => total += value,
                Value::Unavailable(_) => return false,
            }
        }
        if total < idle_below {
            self.idle.push(name);
            return false;
        }
        let busiest = values
            .iter()
            .filter_map(|(_, metric, value)| Some((*metric, unhealthy(metric, value)?)))
            .max_by_key(|(_, level)| rank(*level));
        if let Some((metric, level)) = busiest {
            let shown: Vec<String> = values
                .iter()
                .map(|(word, metric, value)| {
                    if word.is_empty() {
                        metric.format(value)
                    } else {
                        format!("{word} {}", metric.format(value))
                    }
                })
                .collect();
            self.say(format!(
                "The {name} is {} ({}).",
                level_name(metric, level),
                shown.join(", ")
            ));
        }
        true
    }

    /// The sentences, with the idle parts last: "The GPU, disk and network
    /// are idle."
    fn finish(mut self) -> String {
        match self.idle.as_slice() {
            [] => {}
            [part] => self.sentences.push(format!("The {part} is idle.")),
            [parts @ .., last] => self
                .sentences
                .push(format!("The {} and {last} are idle.", parts.join(", "))),
        }
        if self.sentences.is_empty() {
            return String::from("Nothing stands out right now.");
        }
        self.sentences.join(" ")
    }
}

/// The Level of `value` when it is yellow or red.
fn unhealthy(metric: &Metric, value: &Value<f64>) -> Option<Level> {
    metric.level(value).filter(|level| *level != Level::Green)
}

/// What `level` is called for `metric`, inside a sentence: "at its limit".
fn level_name(metric: &Metric, level: Level) -> String {
    metric
        .levels
        .map_or(String::new(), |levels| levels.name(level).to_lowercase())
}
