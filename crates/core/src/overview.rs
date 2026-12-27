//! The Overview: a tile for each part of the Mac with its main values, and a
//! summary of what the Mac is doing in plain sentences, such as "Google
//! Chrome uses the most CPU. The disk is idle." Live, both come from the
//! newest Sample; for a past range, from the averages History saved
//! ([`HistoryReader::overview`]). The summary's rules are here, so tests can
//! check them.

use crate::app::{app_bundles, app_bundles_of};
use crate::diagnosis::{User, rank, users};
use crate::history::SavedMetric;
use crate::{
    HistoryError, HistoryReader, IDLE_READ_INTERVAL, Level, Metric, Monitor, Platform, Process,
    QueryError, Resource, SavedFinding, TimeRange, Unavailable, Unit, Value,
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

/// The summary before the first Sample.
const NO_SAMPLE_YET: &str = "ChiBeChi has not taken a Sample yet.";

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

    /// The metrics the tile shows, most important first. History saves each
    /// of them, so a tile can show a past range too.
    fn metrics(self) -> &'static [SavedMetric] {
        match self {
            Tile::Cpu => &[SavedMetric::TotalCpu],
            Tile::Memory => &[SavedMetric::MemoryPressure, SavedMetric::MemoryUsed],
            Tile::Gpu => &[SavedMetric::GpuLoad],
            Tile::Disk => &[SavedMetric::DiskRead, SavedMetric::DiskWrite],
            Tile::Network => &[SavedMetric::Download, SavedMetric::Upload],
            Tile::Sensors => &[SavedMetric::ChipTemperature, SavedMetric::SystemPower],
        }
    }

    /// The tile's values, as `value` gives each of its metrics.
    fn values(self, value: impl Fn(SavedMetric) -> Value<f64>) -> Vec<TileValue> {
        self.metrics()
            .iter()
            .map(|&metric| TileValue {
                metric: metric.metric(),
                value: value(metric),
            })
            .collect()
    }
}

/// One value on a tile, and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct TileValue {
    pub metric: &'static Metric,
    pub value: Value<f64>,
}

/// The Overview of a past time range, from History.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedOverview {
    /// The summary of the range's averages.
    pub summary: String,
    /// The values of each tile, averaged over the range, in the order of
    /// [`Tile::ALL`].
    pub tiles: Vec<Vec<TileValue>>,
    /// The Finding that slowed the Mac the most in the range, if any.
    pub finding: Option<SavedFinding>,
}

impl<P: Platform> Monitor<P> {
    /// The values `tile` shows, from the newest Sample, most important first.
    pub fn tile(&self, tile: Tile) -> Vec<TileValue> {
        let sample = self.newest();
        tile.values(|metric| {
            sample.map_or(
                Value::Unavailable(Unavailable::NeedsEarlierSample),
                |sample| metric.value(sample),
            )
        })
    }

    /// Why the values of `tile` can be older than the newest Sample, or
    /// `None` when they are from it.
    pub fn tile_note(&self, tile: Tile) -> Option<String> {
        let sensors = &self.newest()?.sensors;
        (tile == Tile::Sensors && sensors.slow_read_at.is_some()).then(|| {
            format!(
                "Read every {} seconds while the Sensors page is closed, to save CPU time.",
                IDLE_READ_INTERVAL.as_secs()
            )
        })
    }

    /// What the Mac is doing now, in plain sentences, from the newest Sample:
    /// each part that is busy (yellow or red) with its values, the App or
    /// Process that uses the most CPU while the CPU is in use, high memory
    /// pressure with the one that uses a big part of the memory, a warm chip,
    /// and then the parts that are idle. A value that is unavailable says
    /// nothing, so it never reads as 0.
    pub fn summary(&self) -> String {
        let Some(sample) = self.newest() else {
            return String::from(NO_SAMPLE_YET);
        };
        summarize(
            |metric| metric.value(sample),
            Period::Now {
                processes: self.processes().unwrap_or(&[]),
                physical_memory: &sample.memory.physical_bytes,
                sensors_read_less_often: sample.sensors.slow_read_at.is_some(),
            },
        )
    }

    /// The Overview of a past `range`, from History
    /// ([`HistoryReader::overview`]). It takes as long as
    /// [`Monitor::total_cpu`] says.
    pub fn saved_overview(&self, range: TimeRange) -> Result<SavedOverview, QueryError> {
        Ok(self.history_reader()?.overview(range)?)
    }
}

impl HistoryReader {
    /// The Overview of a past `range`: each tile's values averaged over the
    /// range, the summary of those averages, and the Finding that slowed the
    /// Mac the most in it. That summary names no App or Process: History
    /// keeps only each minute's top Processes, and adding them up over 30
    /// days would read too much on each refresh.
    pub fn overview(&self, range: TimeRange) -> Result<SavedOverview, HistoryError> {
        let Some(now) = self.newest else {
            let nothing = |_| Value::Unavailable(Unavailable::NeedsEarlierSample);
            return Ok(SavedOverview {
                summary: String::from(NO_SAMPLE_YET),
                tiles: Tile::ALL.map(|tile| tile.values(nothing)).into(),
                finding: None,
            });
        };
        let span = range.span();
        let averages = self.averages(now, span)?;
        let value = |metric| averages.get(metric).clone();
        Ok(SavedOverview {
            summary: summarize(value, Period::Past(range)),
            tiles: Tile::ALL.map(|tile| tile.values(value)).into(),
            finding: self.top_finding(now, span)?,
        })
    }
}

/// What a summary is about.
#[derive(Clone, Copy)]
enum Period<'a> {
    /// The newest Sample, with its Processes, which the summary may name,
    /// the memory of the Mac, and whether its Sensors are read less often.
    Now {
        processes: &'a [Process],
        physical_memory: &'a Value<f64>,
        sensors_read_less_often: bool,
    },
    /// The averages of a past range from History.
    Past(TimeRange),
}

/// The summary's rules, over `value`, which gives each saved metric's value
/// in `period`.
fn summarize(value: impl Fn(SavedMetric) -> Value<f64>, period: Period) -> String {
    let mut summary = Summary::new(period);
    let shown = |word, metric: SavedMetric| (word, metric.metric(), value(metric));

    let cpu_in_use = summary.part("CPU", IDLE_CPU, &[shown("", SavedMetric::TotalCpu)]);
    if let Period::Now { processes, .. } = period
        && cpu_in_use
        && let Some(sentence) = top_cpu_user(processes)
    {
        summary.say(sentence);
    }

    let pressure = SavedMetric::MemoryPressure.metric();
    if let Some(level) = unhealthy(pressure, &value(SavedMetric::MemoryPressure)) {
        summary.say(format!(
            "Memory pressure {} {}.",
            summary.is(),
            level_name(pressure, level)
        ));
        if let Period::Now {
            processes,
            physical_memory,
            ..
        } = period
            && let Some(sentence) = top_memory_user(processes, physical_memory)
        {
            summary.say(sentence);
            // That share counts every Process, so an idle one's memory from
            // its newest read too, which says so.
            if let Some(note) = Resource::Memory.column().idle_note(processes) {
                summary.say(note);
            }
        }
    }

    summary.part("GPU", IDLE_GPU, &[shown("", SavedMetric::GpuLoad)]);
    summary.part(
        "disk",
        IDLE_DISK,
        &[
            shown("reading", SavedMetric::DiskRead),
            shown("writing", SavedMetric::DiskWrite),
        ],
    );
    summary.part(
        "network",
        IDLE_NETWORK,
        &[
            shown("downloading", SavedMetric::Download),
            shown("uploading", SavedMetric::Upload),
        ],
    );

    let chip = SavedMetric::ChipTemperature.metric();
    let temperature = value(SavedMetric::ChipTemperature);
    if let Some(level) = unhealthy(chip, &temperature) {
        let age = match period {
            Period::Now {
                sensors_read_less_often: true,
                ..
            } => format!(", up to {} seconds old", IDLE_READ_INTERVAL.as_secs()),
            _ => String::new(),
        };
        summary.say(format!(
            "The chip {} {} ({}{age}).",
            summary.is(),
            level_name(chip, level),
            chip.format(&temperature)
        ));
    }

    summary.finish()
}

/// The sentence that names the App or Process that uses the most CPU among
/// `processes`, the newest Sample's. Like the Diagnosis on each Sample, it
/// groups into Apps only the Processes that used CPU: the rest add nothing
/// to a total. While macOS hides the CPU use of some Processes, as it does
/// without the Helper, one of those may use more, so the sentence says so.
fn top_cpu_user(processes: &[Process]) -> Option<String> {
    let counted: Vec<&Process> = processes
        .iter()
        .filter(|process| process.cpu_percent != Value::Available(0.0))
        .collect();
    let some_hidden = counted
        .iter()
        .any(|process| process.cpu_percent.available().is_none());
    let top = top_user(users(app_bundles_of(counted, processes), Resource::Cpu))?;
    let name = top.who.name();
    Some(if some_hidden {
        format!("Of the Processes ChiBeChi can read, {name} uses the most CPU.")
    } else {
        format!("{name} uses the most CPU.")
    })
}

/// The sentence that names the App or Process that uses the most memory
/// among `processes`, the newest Sample's, when it uses at least
/// [`NAMED_MEMORY_SHARE`] of `physical_memory`. Every Process uses memory, so
/// this groups every Process into Apps: the summary asks only while memory
/// pressure is high.
fn top_memory_user(processes: &[Process], physical_memory: &Value<f64>) -> Option<String> {
    let physical = match *physical_memory {
        Value::Available(physical) if physical > 0.0 => physical,
        _ => return None,
    };
    let bundles = app_bundles(processes);
    let top = top_user(users(processes.iter().zip(bundles), Resource::Memory))?;
    let share = top.amount / physical;
    (share >= NAMED_MEMORY_SHARE).then(|| {
        format!(
            "{} uses {} of memory.",
            top.who.name(),
            Unit::WholePercent.format(share * 100.0)
        )
    })
}

/// The one of `users` that uses the most, if any uses some.
fn top_user(users: Vec<User>) -> Option<User> {
    users
        .into_iter()
        .filter(|user| user.amount > 0.0)
        .max_by(|a, b| a.amount.total_cmp(&b.amount))
}

/// The summary's sentences so far, and the parts of the Mac found idle.
struct Summary {
    /// The past range it sums up, or `None` for now.
    past: Option<TimeRange>,
    sentences: Vec<String>,
    idle: Vec<&'static str>,
    /// Whether any part had all its values available.
    measured: bool,
}

impl Summary {
    fn new(period: Period) -> Self {
        Self {
            past: match period {
                Period::Now { .. } => None,
                Period::Past(range) => Some(range),
            },
            sentences: Vec::new(),
            idle: Vec::new(),
            measured: false,
        }
    }

    /// "is" for now, "was" for a past range.
    fn is(&self) -> &'static str {
        if self.past.is_some() { "was" } else { "is" }
    }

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
        self.measured = true;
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
                "The {name} {} {} ({}).",
                self.is(),
                level_name(metric, level),
                shown.join(", ")
            ));
        }
        true
    }

    /// The sentences, with the idle parts last: "The GPU, disk and network
    /// are idle." With no sentence, it says whether anything was measured.
    fn finish(mut self) -> String {
        let are = if self.past.is_some() { "were" } else { "are" };
        match self.idle.as_slice() {
            [] => {}
            [part] => self
                .sentences
                .push(format!("The {part} {} idle.", self.is())),
            [parts @ .., last] => self
                .sentences
                .push(format!("The {} and {last} {are} idle.", parts.join(", "))),
        }
        if !self.sentences.is_empty() {
            return self.sentences.join(" ");
        }
        match (self.measured, self.past) {
            (true, None) => String::from("Nothing stands out right now."),
            (true, Some(range)) => format!("Nothing stood out in the last {range}."),
            (false, None) => {
                String::from("ChiBeChi has not measured the CPU, GPU, disk or network yet.")
            }
            (false, Some(range)) => format!(
                "History has no values for the CPU, GPU, disk or network from the last {range}."
            ),
        }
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
