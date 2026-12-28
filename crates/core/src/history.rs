//! History: the Samples ChiBeChi saves to disk, so past moments can be looked
//! at again.
//!
//! History is one SQLite file. It keeps total CPU load of every Sample for
//! 24 hours, and 1-minute averages of each [`SavedMetric`] for 30 days. For
//! each minute it also keeps the top 20 Processes for each [`Resource`], with
//! their averages over that minute (an idle Process's over its reads,
//! [`Process::idle_read_at`]), and the top Finding at the minute's end. The
//! Sensors' averages too are over their reads
//! ([`Sensors::slow_read_at`](crate::Sensors::slow_read_at)).
//! Past its size cap, the oldest minutes go first. "Now" is always the
//! newest Sample's timestamp, never the clock.
//!
//! A clock that is far ahead looks the same as a Mac that was off for that
//! long. So after a jump of the time, however far, no age counts to the new
//! time until an hour is recorded there ([`SETTLES_AFTER`]). The size cap
//! holds meanwhile.
//!
//! Samples wait in memory and go to the file together, once in each
//! [`WRITE_EVERY`]. Every query counts the waiting ones too.
//!
//! Quit saves the minute in progress, and with it the running averages of
//! every metric and Process in it. When ChiBeChi starts again in that minute,
//! it goes on with them, so the minute is saved as if ChiBeChi never quit.
//! They leave the file when that minute ends.
//!
//! A minute ends when a Sample of a later minute comes, and what is saved of
//! it then stays. When the clock goes back, the minute it left goes on once the
//! clock gets there again. A Sample in a minute that ended before is still
//! saved itself, but counts for no average.
//!
//! The queries are on a [`HistoryReader`], which sees History as it was at
//! one moment. A read of 30 days takes many milliseconds, so it must not
//! keep anyone from recording the next Sample.
//!
//! History saves only the values in this file's tables. Ports, Connections
//! and remote addresses are never saved.

use std::collections::BTreeMap;
use std::fmt;
use std::mem;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params, params_from_iter};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::diagnosis::rank;
use crate::{
    DiskMetric, Finding, GpuMetric, Level, MemoryMetric, Metric, NetworkSpeed, Point, Process,
    RANGE_POINTS, Resource, Sample, Sensor, TOTAL_CPU, TimeRange, Timestamp, Unavailable, Value,
    top_processes,
};

/// About how much disk History may use: 500 MB.
pub const HISTORY_SIZE_CAP: u64 = 500_000_000;

/// How long History keeps every Sample.
const DETAIL_SPAN: Duration = Duration::from_secs(24 * 60 * 60);
/// How long History keeps 1-minute averages and the top Processes.
const AVERAGE_SPAN: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How much ChiBeChi records after a jump of the time before ages count to
/// the new time. A clock that is ahead for less than this makes no data too
/// old. After a real break, old data stays until this much is recorded.
const SETTLES_AFTER: Duration = Duration::from_secs(60 * 60);
/// How many Processes History keeps for each resource, each minute.
const TOP_COUNT: usize = 20;
const MINUTE_MILLIS: i64 = 60_000;
/// How often the Samples go to the file: with the first Sample of each such
/// stretch of time. A crash loses at most the Samples of this long. A minute
/// is a whole number of these, so a minute's end is never a write of its own.
const WRITE_EVERY: Duration = Duration::from_secs(10);
/// How long a Sample waits at most while writes fail, so that they do not
/// fill the memory. No chart shows every Sample of a longer time.
const WAITS_AT_MOST: Duration = Duration::from_secs(60 * 60);

/// The version of the table layout, kept in the file's `user_version`. A
/// change to the tables needs a new version and a migration in
/// [`MIGRATIONS`].
const SCHEMA_VERSION: i64 = 3;

/// The tables of layout 1: `samples` holds every Sample, `minutes` the
/// 1-minute averages, and `minute_processes` the top Processes of each
/// minute. Times are milliseconds since the Unix epoch; a minute is named by
/// its start. [`MIGRATIONS`] bring them up to [`SCHEMA_VERSION`].
///
/// Every metric column holds one `Value`, as [`stored`] writes it. SQL's
/// `avg` would count an unavailable value as 0, so averages are made in Rust.
const SCHEMA: &str = "
    CREATE TABLE samples (
        timestamp INTEGER PRIMARY KEY,
        total_cpu ANY
    ) STRICT;
    CREATE TABLE minutes (
        minute INTEGER PRIMARY KEY,
        total_cpu ANY
    ) STRICT;
    CREATE TABLE minute_processes (
        minute INTEGER NOT NULL,
        pid INTEGER NOT NULL,
        name TEXT NOT NULL,
        user TEXT NOT NULL,
        path ANY,
        cpu ANY,
        memory ANY,
        threads ANY,
        PRIMARY KEY (minute, pid)
    ) STRICT, WITHOUT ROWID;
";

/// What turns each layout into the next: the first turns layout 1 into 2. A
/// new file gets [`SCHEMA`] and then every migration, so it has the same
/// tables as a migrated one.
///
/// Layout 2 gives `minutes` a column for each [`SavedMetric`] besides total
/// CPU load, and the Level and title of the top Finding at the minute's end
/// (NULL when there was none). Minutes saved before read those metrics as
/// [`Unavailable::NotRecorded`].
///
/// Layout 3 adds `minute_at_quit`: the running averages of the minute in
/// progress at Quit ([`MinuteAverages`] as JSON), so that ChiBeChi goes on
/// with them when it starts again in that minute. It has one row at most, and
/// none once that minute has ended.
const MIGRATIONS: [&str; 2] = [
    "
    ALTER TABLE minutes ADD COLUMN memory_pressure ANY;
    ALTER TABLE minutes ADD COLUMN memory_used ANY;
    ALTER TABLE minutes ADD COLUMN gpu_load ANY;
    ALTER TABLE minutes ADD COLUMN disk_read ANY;
    ALTER TABLE minutes ADD COLUMN disk_write ANY;
    ALTER TABLE minutes ADD COLUMN download ANY;
    ALTER TABLE minutes ADD COLUMN upload ANY;
    ALTER TABLE minutes ADD COLUMN chip_temperature ANY;
    ALTER TABLE minutes ADD COLUMN system_power ANY;
    ALTER TABLE minutes ADD COLUMN finding_level INTEGER;
    ALTER TABLE minutes ADD COLUMN finding_title TEXT;
",
    "
    CREATE TABLE minute_at_quit (averages TEXT NOT NULL) STRICT;
",
];

/// A metric of the whole Mac that History saves as 1-minute averages: the
/// values the Overview's tiles show. Total CPU load is also saved for every
/// Sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SavedMetric {
    TotalCpu,
    MemoryPressure,
    MemoryUsed,
    GpuLoad,
    DiskRead,
    DiskWrite,
    Download,
    Upload,
    ChipTemperature,
    SystemPower,
}

impl SavedMetric {
    /// Every saved metric, in the order they are declared, which
    /// [`Averages::get`] counts on.
    pub(crate) const ALL: [SavedMetric; 10] = [
        SavedMetric::TotalCpu,
        SavedMetric::MemoryPressure,
        SavedMetric::MemoryUsed,
        SavedMetric::GpuLoad,
        SavedMetric::DiskRead,
        SavedMetric::DiskWrite,
        SavedMetric::Download,
        SavedMetric::Upload,
        SavedMetric::ChipTemperature,
        SavedMetric::SystemPower,
    ];

    /// Its column in `minutes`.
    fn column(self) -> &'static str {
        match self {
            SavedMetric::TotalCpu => "total_cpu",
            SavedMetric::MemoryPressure => "memory_pressure",
            SavedMetric::MemoryUsed => "memory_used",
            SavedMetric::GpuLoad => "gpu_load",
            SavedMetric::DiskRead => "disk_read",
            SavedMetric::DiskWrite => "disk_write",
            SavedMetric::Download => "download",
            SavedMetric::Upload => "upload",
            SavedMetric::ChipTemperature => "chip_temperature",
            SavedMetric::SystemPower => "system_power",
        }
    }

    pub(crate) fn metric(self) -> &'static Metric {
        match self {
            SavedMetric::TotalCpu => &TOTAL_CPU,
            SavedMetric::MemoryPressure => MemoryMetric::Pressure.metric(),
            SavedMetric::MemoryUsed => MemoryMetric::Used.metric(),
            SavedMetric::GpuLoad => GpuMetric::Load.metric(),
            SavedMetric::DiskRead => DiskMetric::ReadSpeed.metric(),
            SavedMetric::DiskWrite => DiskMetric::WriteSpeed.metric(),
            SavedMetric::Download => NetworkSpeed::Download.metric(),
            SavedMetric::Upload => NetworkSpeed::Upload.metric(),
            SavedMetric::ChipTemperature => Sensor::ChipTemperature.metric(),
            SavedMetric::SystemPower => Sensor::SystemPower.metric(),
        }
    }

    /// Whether its value was read for `sample`, not kept from an earlier
    /// read, so that an average counts each read once.
    fn read_for(self, sample: &Sample) -> bool {
        match self {
            SavedMetric::ChipTemperature | SavedMetric::SystemPower => {
                sample.sensors.read_for(sample.timestamp)
            }
            _ => true,
        }
    }

    /// Its value in `sample`.
    pub(crate) fn value(self, sample: &Sample) -> Value<f64> {
        match self {
            SavedMetric::TotalCpu => sample.cpu.total_load_percent.clone(),
            SavedMetric::MemoryPressure => MemoryMetric::Pressure.value(&sample.memory),
            SavedMetric::MemoryUsed => MemoryMetric::Used.value(&sample.memory),
            SavedMetric::GpuLoad => GpuMetric::Load.value(&sample.gpu),
            SavedMetric::DiskRead => DiskMetric::ReadSpeed.value(&sample.disk),
            SavedMetric::DiskWrite => DiskMetric::WriteSpeed.value(&sample.disk),
            SavedMetric::Download => NetworkSpeed::Download.of_mac(&sample.network),
            SavedMetric::Upload => NetworkSpeed::Upload.of_mac(&sample.network),
            SavedMetric::ChipTemperature => Sensor::ChipTemperature.value(&sample.sensors),
            SavedMetric::SystemPower => Sensor::SystemPower.value(&sample.sensors),
        }
    }
}

/// The average of each [`SavedMetric`] over a stretch of time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Averages([Value<f64>; SavedMetric::ALL.len()]);

impl Averages {
    pub(crate) fn get(&self, metric: SavedMetric) -> &Value<f64> {
        &self.0[metric as usize]
    }
}

/// The Finding that slowed the Mac the most in a stretch of History. Each
/// minute, History saves the Level and title of the top Finding at the
/// minute's end.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedFinding {
    pub level: Level,
    /// Such as "Google Chrome uses most of the CPU".
    pub title: String,
    /// How many minutes of the stretch ended with it as the top Finding.
    pub minutes: u32,
    /// The start of the newest of those minutes.
    pub last: Timestamp,
}

/// Why History could not open, save or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryError(String);

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HistoryError {}

impl From<rusqlite::Error> for HistoryError {
    fn from(error: rusqlite::Error) -> Self {
        Self(error.to_string())
    }
}

/// The Samples ChiBeChi saves to disk.
pub struct History {
    connection: Connection,
    /// Where the file is, for the readers.
    path: PathBuf,
    size_cap: u64,
    /// The averages of each minute that has not ended, by its start: the
    /// minute in progress and, after the clock went back, the later one it
    /// left. A minute is saved when the first Sample of a later one comes.
    unfinished: BTreeMap<i64, MinuteAverages>,
    /// Total CPU load of each Sample that is not in the file yet, by its
    /// time in milliseconds.
    waiting: BTreeMap<i64, Value<f64>>,
    /// The start of the [`WRITE_EVERY`] stretch of the newest Sample in the
    /// last write that worked.
    written: Option<i64>,
    /// The time of the newest Sample recorded.
    newest: Option<Timestamp>,
}

impl History {
    /// Opens the History file at `path`, or creates it. History keeps the
    /// file under about `size_cap` bytes.
    pub fn open(path: &Path, size_cap: u64) -> Result<Self, HistoryError> {
        let connection = Connection::open(path)?;
        // Only an empty file takes this, so it must come before the tables.
        // It lets deleted data give its disk space back.
        connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        // A write-ahead log saves the Samples without waiting for the disk.
        connection.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            SCHEMA_VERSION => {}
            0..SCHEMA_VERSION => connection.execute_batch(&upgrade(version))?,
            newer => {
                return Err(HistoryError(format!(
                    "{} was saved by a newer version of ChiBeChi (layout {newer})",
                    path.display()
                )));
            }
        }
        // The minute ChiBeChi quit in goes on. When the first Sample is of
        // another minute, it is saved again as it is.
        let minute = minute_at_quit(&connection)?;
        Ok(Self {
            connection,
            path: path.to_owned(),
            size_cap,
            unfinished: minute.map(|m| (m.start, m)).into_iter().collect(),
            waiting: BTreeMap::new(),
            written: None,
            newest: None,
        })
    }

    /// Records `sample`. The first Sample of each [`WRITE_EVERY`] stretch
    /// writes itself and every waiting Sample to the file; another one waits
    /// in memory. The first Sample of a new minute also saves the averages,
    /// top Processes and top Finding of the minute before, then deletes data
    /// past its age and past the size cap, all in the same write.
    /// `top_finding` gives the top Finding at the end of that minute; it runs
    /// only then. A Sample in a minute that ended before, because the clock
    /// went back, leaves what was saved of that minute as it is.
    ///
    /// After a write that failed, the Samples keep waiting (for
    /// [`WAITS_AT_MOST`]) and the next Sample tries again.
    pub fn record(
        &mut self,
        sample: &Sample,
        top_finding: impl FnOnce() -> Option<Finding>,
    ) -> Result<(), HistoryError> {
        let now = millis(sample.timestamp);
        let minute_start = start_of_minute(now);
        // The top Finding is of the Sample before, so of its minute.
        let found_in = self
            .newest
            .replace(sample.timestamp)
            .map(|newest| start_of_minute(millis(newest)));
        self.waiting
            .insert(now, sample.cpu.total_load_percent.clone());
        let ended = if self.finishes_minute(sample) {
            let later = self.unfinished.split_off(&minute_start);
            mem::replace(&mut self.unfinished, later)
        } else {
            BTreeMap::new()
        };
        if let Some(minute) = self.unfinished.get_mut(&minute_start) {
            minute.add(sample);
        } else if !has_values(&self.connection, minute_start) {
            self.unfinished
                .insert(minute_start, MinuteAverages::new(minute_start, sample));
        }
        let stretch = Some(start_of(now, span_millis(WRITE_EVERY)));
        let newest_ended = ended.last_key_value().map(|(&start, _)| start);
        if newest_ended.is_none() && self.written == stretch {
            return Ok(());
        }
        let size_cap = self.size_cap;
        let written = self.write(|transaction| {
            let Some(newest_ended) = newest_ended else {
                return Ok(());
            };
            let finding = top_finding();
            for (start, minute) in ended {
                let finding = finding.as_ref().filter(|_| found_in == Some(start));
                save_minute(transaction, minute, finding)?;
            }
            delete_old_data(transaction, now)?;
            keep_under_size_cap(transaction, size_cap, newest_ended)
        });
        match written {
            Ok(()) => self.written = stretch,
            Err(_) => {
                let oldest = now - span_millis(WAITS_AT_MOST);
                self.waiting = self.waiting.split_off(&oldest);
            }
        }
        Ok(written?)
    }

    /// Whether recording `sample` finishes a minute, so [`History::record`]
    /// asks for the top Finding.
    pub(crate) fn finishes_minute(&self, sample: &Sample) -> bool {
        let minute_start = start_of_minute(millis(sample.timestamp));
        self.unfinished
            .first_key_value()
            .is_some_and(|(&start, _)| start < minute_start)
    }

    /// Saves the waiting Samples, and the averages and top Processes of the
    /// minute in progress, from the Samples it has so far, without a Finding.
    /// Call it before ChiBeChi quits, so that no Sample is lost and that
    /// minute keeps its average after its Samples are deleted. The next
    /// [`History::open`] goes on with that minute. The minute the clock left
    /// when it went back is saved too, and goes on only when no earlier one is
    /// in progress.
    pub fn save_minute_in_progress(&mut self) -> Result<(), HistoryError> {
        let unfinished = mem::take(&mut self.unfinished);
        let averages = unfinished
            .first_key_value()
            .map(|(_, minute)| serde_json::to_string(minute))
            .transpose()
            .map_err(|error| HistoryError(error.to_string()))?;
        self.write(|transaction| {
            for minute in unfinished.into_values() {
                save_minute(transaction, minute, None)?;
            }
            if let Some(averages) = averages {
                transaction.execute("INSERT INTO minute_at_quit VALUES (?1)", [averages])?;
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Writes the waiting Samples, and what `write_more` writes, in one
    /// transaction. If it fails, the file stays as it was and the Samples
    /// keep waiting.
    fn write(
        &mut self,
        write_more: impl FnOnce(&Transaction) -> rusqlite::Result<()>,
    ) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT OR REPLACE INTO samples (timestamp, total_cpu) VALUES (?1, ?2)",
            )?;
            for (time, total_cpu) in &self.waiting {
                insert.execute(params![time, stored(total_cpu)])?;
            }
        }
        write_more(&transaction)?;
        transaction.commit()?;
        self.waiting.clear();
        Ok(())
    }

    /// What History holds now, to read while more Samples are recorded. This
    /// takes about a millisecond; the reads can take a hundred.
    pub fn reader(&self) -> Result<HistoryReader, HistoryError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(&self.path, flags)?;
        // The first read of a transaction decides what the rest of it sees,
        // so make one now. The write-ahead log lets History write meanwhile.
        connection.execute_batch("BEGIN; SELECT 1 FROM minutes LIMIT 1")?;
        Ok(HistoryReader {
            connection,
            waiting: self.waiting.clone(),
            minute: self.unfinished.first_key_value().map(|(&start, minute)| {
                let averages = minute.metrics.each_ref().map(Average::value);
                (start, Averages(averages))
            }),
            newest: self.newest,
        })
    }
}

/// What History held at the moment of [`History::reader`]: the file, the
/// Samples that waited to go into it and the minute in progress, each Sample
/// once. What is recorded or deleted later changes nothing here. It reads the
/// file with a connection of its own, so it can go to another thread and
/// holds nobody up. Drop it soon: SQLite's write-ahead log grows until then.
pub struct HistoryReader {
    /// In a transaction, which keeps the file as it was.
    connection: Connection,
    waiting: BTreeMap<i64, Value<f64>>,
    /// The start of the minute in progress and its averages so far. While the
    /// clock is back in a minute that ended before, the later one it left.
    minute: Option<(i64, Averages)>,
    /// "Now" for the past ranges: the time of the newest Sample, or `None`
    /// before the first one since ChiBeChi started.
    pub(crate) newest: Option<Timestamp>,
}

impl HistoryReader {
    /// Total CPU load over a past `range` that ends at the newest Sample, as
    /// [`RANGE_POINTS`] averages, oldest first. Empty before the first Sample.
    pub fn range_total_cpu(&self, range: TimeRange) -> Result<Vec<Point>, HistoryError> {
        let Some(newest) = self.newest else {
            return Ok(Vec::new());
        };
        let every = range.span() / RANGE_POINTS as u32;
        self.total_cpu_averages(newest, every, RANGE_POINTS)
    }

    /// Total CPU load from `from` to `to`, oldest first: every Sample
    /// recorded in that time, waiting or in the file, and before the minute of
    /// the oldest one in the file, 1-minute averages. A 1-minute average is
    /// timed at the start of its minute.
    pub fn total_cpu(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Point>, HistoryError> {
        let mut statement = self.connection.prepare_cached(
            // Only a minute that ended before the oldest Sample shows its
            // average: a later one still has its Samples, because they are
            // deleted by whole minutes.
            "SELECT minute, total_cpu FROM minutes
                 WHERE minute BETWEEN ?1 AND ?2
                     AND minute <= ifnull((SELECT min(timestamp) FROM samples) - ?3, ?2)
             UNION ALL
             SELECT timestamp, total_cpu FROM samples WHERE timestamp BETWEEN ?1 AND ?2
             ORDER BY 1",
        )?;
        let (from, to) = (millis(from), millis(to));
        let mut points: Vec<Point> = statement
            .query_map(params![from, to, MINUTE_MILLIS], |row| {
                Ok(Point {
                    timestamp: timestamp(row.get(0)?),
                    value: read_number(row.get_ref(1)?),
                })
            })?
            .collect::<Result<_, _>>()?;
        for (&time, total_cpu) in &self.waiting {
            if !(from..=to).contains(&time) {
                continue;
            }
            let point = Point {
                timestamp: timestamp(time),
                value: total_cpu.clone(),
            };
            // A clock that went back can give a Sample the time of one in
            // the file, or a time before it. The write replaces that one.
            match points.binary_search_by_key(&point.timestamp, |point| point.timestamp) {
                Ok(index) => points[index] = point,
                Err(index) => points.insert(index, point),
            }
        }
        Ok(points)
    }

    /// Total CPU load over `count` equal stretches of time, each `every`
    /// long, the last one holding `to`, oldest first. Each point is the
    /// average of the values saved in its stretch, timed at the stretch's
    /// start. Stretches start at whole multiples of `every` since the Unix
    /// epoch, so a stretch keeps its value as `to` moves on.
    ///
    /// A stretch shorter than a minute averages every Sample. A longer one
    /// averages the 1-minute averages (the minute in progress with its
    /// Samples so far), which is far less to read. A stretch with no saved
    /// value is unavailable ([`Unavailable::NoSample`]), never 0.
    pub fn total_cpu_averages(
        &self,
        to: Timestamp,
        every: Duration,
        count: usize,
    ) -> Result<Vec<Point>, HistoryError> {
        let every = span_millis(every).max(1);
        let last = start_of(millis(to), every);
        let first = last - every * (count.saturating_sub(1) as i64);
        let end = last + every - 1;
        let mut averages: Vec<Average> = (0..count).map(|_| Average::default()).collect();
        let mut add = |time: i64, value: &Value<f64>| {
            if let Ok(index) = usize::try_from((time - first).div_euclid(every))
                && let Some(average) = averages.get_mut(index)
            {
                average.add(value);
            }
        };
        if every < MINUTE_MILLIS {
            for point in self.total_cpu(timestamp(first), timestamp(end))? {
                add(millis(point.timestamp), &point.value);
            }
        } else {
            let in_progress = self.minute.as_ref().map(|(start, _)| start);
            let mut statement = self.connection.prepare_cached(
                // A minute saved at Quit can be in progress again after a
                // restart: count it once.
                "SELECT minute, total_cpu FROM minutes
                 WHERE minute BETWEEN ?1 AND ?2 AND minute IS NOT ?3",
            )?;
            let mut rows = statement.query(params![first, end, in_progress])?;
            while let Some(row) = rows.next()? {
                add(row.get(0)?, &read_number(row.get_ref(1)?));
            }
            if let Some((start, averages)) = &self.minute {
                add(*start, averages.get(SavedMetric::TotalCpu));
            }
        }
        Ok(averages
            .into_iter()
            .enumerate()
            .map(|(index, average)| Point {
                timestamp: timestamp(first + every * index as i64),
                value: average.value(),
            })
            .collect())
    }

    /// The average of each [`SavedMetric`] over the `span` that ends at `to`:
    /// the average of the 1-minute averages in that time, the minute in
    /// progress with its Samples so far, so each minute counts once. A metric
    /// with no saved value is unavailable ([`Unavailable::NoSample`]), never
    /// 0.
    pub(crate) fn averages(&self, to: Timestamp, span: Duration) -> Result<Averages, HistoryError> {
        let (from, to) = (millis(to) - span_millis(span), millis(to));
        let in_progress = self.minute.as_ref().map(|(start, _)| start);
        let mut averages: [Average; SavedMetric::ALL.len()] = Default::default();
        let mut statement = self.connection.prepare_cached(&format!(
            // A minute saved at Quit can be in progress again after a
            // restart: count it once.
            "SELECT {} FROM minutes WHERE minute BETWEEN ?1 AND ?2 AND minute IS NOT ?3",
            metric_columns()
        ))?;
        let mut rows = statement.query(params![from, to, in_progress])?;
        while let Some(row) = rows.next()? {
            for (index, average) in averages.iter_mut().enumerate() {
                average.add(&read_number(row.get_ref(index)?));
            }
        }
        if let Some((start, minute)) = &self.minute
            && (from..=to).contains(start)
        {
            for (average, minute_average) in averages.iter_mut().zip(&minute.0) {
                average.add(minute_average);
            }
        }
        Ok(Averages(averages.map(|average| average.value())))
    }

    /// The Finding that slowed the Mac the most in the `span` that ends at
    /// `to`, of those saved at the end of each minute: a red one before a
    /// yellow one, then the one that ended the most minutes, then the newest.
    /// `None` when no minute in that time ended with a Finding. The minute in
    /// progress has none yet.
    pub(crate) fn top_finding(
        &self,
        to: Timestamp,
        span: Duration,
    ) -> Result<Option<SavedFinding>, HistoryError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT finding_level, finding_title, count(*), max(minute) FROM minutes
             WHERE minute BETWEEN ?1 AND ?2 AND finding_title IS NOT NULL
             GROUP BY finding_level, finding_title
             ORDER BY finding_level DESC, count(*) DESC, max(minute) DESC
             LIMIT 1",
        )?;
        let finding = statement
            .query_row(params![millis(to) - span_millis(span), millis(to)], |row| {
                Ok(SavedFinding {
                    level: if row.get::<_, u8>(0)? == rank(Level::Red) {
                        Level::Red
                    } else {
                        Level::Yellow
                    },
                    title: row.get(1)?,
                    minutes: row.get(2)?,
                    last: timestamp(row.get(3)?),
                })
            })
            .optional()?;
        Ok(finding)
    }

    /// The Processes saved for the minute that holds `moment`, in PID order:
    /// the top 20 for each resource, each with its averages over that minute.
    /// Empty when History has nothing for that minute.
    pub fn processes_at(&self, moment: Timestamp) -> Result<Vec<Process>, HistoryError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT pid, name, user, path, cpu, memory, threads FROM minute_processes
             WHERE minute = ?1 ORDER BY pid",
        )?;
        let processes = statement
            .query_map(params![start_of_minute(millis(moment))], |row| {
                let path = read_text(row.get_ref(3)?);
                Ok(Process {
                    cpu_percent: read_number(row.get_ref(4)?),
                    memory_bytes: read_number(row.get_ref(5)?),
                    threads: read_number(row.get_ref(6)?),
                    ..saved_process(row.get(0)?, row.get(1)?, row.get(2)?, path)
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(processes)
    }
}

/// A Process from the file, without its averages. The minutes keep no PID
/// version, so a Process from them can never be the target of a Process
/// Action.
fn saved_process(pid: u32, name: String, user: String, path: Value<String>) -> Process {
    Process {
        pid,
        pid_version: Value::default(),
        name,
        user,
        protected: Value::default(),
        volume: Value::default(),
        path,
        suspended: Value::default(),
        parent_pid: Value::default(),
        responsible_pid: Value::default(),
        started_at: Value::default(),
        cpu_percent: Value::default(),
        memory_bytes: Value::default(),
        gpu_percent: Value::default(),
        disk_read_bytes_per_second: Value::default(),
        disk_write_bytes_per_second: Value::default(),
        threads: Value::default(),
        download_bytes_per_second: Value::default(),
        upload_bytes_per_second: Value::default(),
        // Each value is an average of the minute's reads.
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// The running averages of one minute's Samples. They go to the file as they
/// are when ChiBeChi quits before the minute ends: an average alone does not
/// say how many reads it is of, and a Process outside the top 20 so far can
/// be in it at the minute's end.
#[derive(Serialize, Deserialize)]
struct MinuteAverages {
    start: i64,
    /// Each [`SavedMetric`]'s average, in the order of [`SavedMetric::ALL`].
    metrics: [Average; SavedMetric::ALL.len()],
    /// Each Process seen in the minute, by PID.
    processes: FxHashMap<u32, ProcessAverages>,
}

/// One Process's averages over the Samples of a minute it appears in.
#[derive(Serialize, Deserialize)]
struct ProcessAverages {
    /// The Process as first seen in the minute, for its name, user and path.
    #[serde(with = "process_identity")]
    process: Process,
    cpu: Average,
    memory: Average,
    threads: Average,
}

impl MinuteAverages {
    fn new(start: i64, sample: &Sample) -> Self {
        let mut minute = Self {
            start,
            metrics: Default::default(),
            processes: FxHashMap::default(),
        };
        minute.add(sample);
        minute
    }

    fn add(&mut self, sample: &Sample) {
        for (average, metric) in self.metrics.iter_mut().zip(SavedMetric::ALL) {
            if metric.read_for(sample) {
                average.add(&metric.value(sample));
            }
        }
        let Value::Available(processes) = &sample.processes else {
            return;
        };
        for process in processes {
            // An idle Process is read only now and then, and its values are
            // kept in between: each read counts once.
            if !process.usage_read_for(sample.timestamp) {
                continue;
            }
            let averages = self
                .processes
                .entry(process.pid)
                .or_insert_with(|| ProcessAverages::new(process));
            // A new Process can get the PID of one that ended. The names are
            // compared only when the PID version does not settle it, because
            // comparing over 1,000 of them takes longer.
            if !averages.process.is_same_process(process) && averages.process.name != process.name {
                *averages = ProcessAverages::new(process);
            }
            averages.cpu.add(&process.cpu_percent);
            averages.memory.add(&process.memory_bytes);
            averages.threads.add(&process.threads);
        }
    }
}

impl ProcessAverages {
    fn new(process: &Process) -> Self {
        Self {
            process: process.clone(),
            cpu: Average::default(),
            memory: Average::default(),
            threads: Average::default(),
        }
    }

    /// The Process with its averages as its values.
    fn averaged(self) -> Process {
        Process {
            cpu_percent: self.cpu.value(),
            memory_bytes: self.memory.value(),
            threads: self.threads.value(),
            ..self.process
        }
    }
}

/// Which Process [`ProcessAverages`] are of, as it goes to the file at Quit:
/// what tells it from another Process, and what `minute_processes` shows.
mod process_identity {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::saved_process;
    use crate::{Process, Value};

    pub fn serialize<S: Serializer>(process: &Process, serializer: S) -> Result<S::Ok, S::Error> {
        let Process {
            pid,
            pid_version,
            name,
            user,
            path,
            ..
        } = process;
        (pid, pid_version, name, user, path).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Process, D::Error> {
        let (pid, pid_version, name, user, path): (_, Value<u32>, _, _, _) =
            Deserialize::deserialize(deserializer)?;
        Ok(Process {
            pid_version,
            ..saved_process(pid, name, user, path)
        })
    }
}

/// The average of the available values among those added. Unavailable
/// values are left out, never counted as 0.
#[derive(Default, Serialize, Deserialize)]
struct Average {
    sum: f64,
    count: u32,
    /// Why the newest unavailable value was unavailable.
    unavailable: Option<Unavailable>,
}

impl Average {
    fn add(&mut self, value: &Value<f64>) {
        match value {
            Value::Available(value) => {
                self.sum += value;
                self.count += 1;
            }
            Value::Unavailable(reason) => self.unavailable = Some(reason.clone()),
        }
    }

    /// The average, or why no value was available. With no value added at
    /// all, History had no Sample.
    fn value(&self) -> Value<f64> {
        if self.count > 0 {
            Value::Available(self.sum / f64::from(self.count))
        } else {
            Value::Unavailable(self.unavailable.clone().unwrap_or(Unavailable::NoSample))
        }
    }
}

/// The averages of the minute ChiBeChi quit in, or `None` when that minute
/// has ended. Averages that cannot be read count as none: what Quit saved of
/// that minute then stays as it is.
fn minute_at_quit(connection: &Connection) -> rusqlite::Result<Option<MinuteAverages>> {
    let averages: Option<String> = connection
        .query_row("SELECT averages FROM minute_at_quit", [], |row| row.get(0))
        .optional()?;
    Ok(averages.and_then(|averages| serde_json::from_str(&averages).ok()))
}

/// Whether the file has a value of a metric for the minute that starts at
/// `start`. A minute that cannot be read counts as one without.
fn has_values(connection: &Connection, start: i64) -> bool {
    let sql = format!("SELECT {} FROM minutes WHERE minute = ?1", metric_columns());
    let has_values = connection.prepare_cached(&sql).and_then(|mut statement| {
        statement.query_row([start], |row| {
            Ok((0..SavedMetric::ALL.len()).any(|index| {
                row.get_ref(index)
                    .is_ok_and(|value| read_number(value).available().is_some())
            }))
        })
    });
    has_values.unwrap_or(false)
}

/// Saves a minute: its averages, the Level and title of `top_finding`, and
/// the top Processes for each resource (each Process once, even when it tops
/// several). They replace all that Quit saved of a minute.
fn save_minute(
    transaction: &Transaction,
    minute: MinuteAverages,
    top_finding: Option<&Finding>,
) -> rusqlite::Result<()> {
    let placeholders: Vec<String> = (1..=SavedMetric::ALL.len() + 3)
        .map(|index| format!("?{index}"))
        .collect();
    let values = [SqlValue::from(minute.start)]
        .into_iter()
        .chain(
            minute
                .metrics
                .iter()
                .map(|average| stored(&average.value())),
        )
        .chain([
            top_finding.map_or(SqlValue::Null, |finding| {
                i64::from(rank(finding.level)).into()
            }),
            top_finding.map_or(SqlValue::Null, |finding| finding.title.clone().into()),
        ]);
    transaction
        .prepare_cached(&format!(
            "INSERT OR REPLACE INTO minutes (minute, {}, finding_level, finding_title)
             VALUES ({})",
            metric_columns(),
            placeholders.join(", ")
        ))?
        .execute(params_from_iter(values))?;

    // A Process in the top 20 at Quit is not always in that of the whole
    // minute.
    transaction.execute(
        "DELETE FROM minute_processes WHERE minute = ?1",
        [minute.start],
    )?;
    transaction.execute("DELETE FROM minute_at_quit", [])?;

    let processes: Vec<Process> = minute
        .processes
        .into_values()
        .map(ProcessAverages::averaged)
        .collect();
    let mut top: Vec<&Process> = Vec::new();
    for resource in Resource::ALL {
        for process in top_processes(&processes, resource, TOP_COUNT).processes {
            if !top.iter().any(|kept| kept.pid == process.pid) {
                top.push(process);
            }
        }
    }
    let mut insert = transaction.prepare_cached(
        "INSERT INTO minute_processes
             (minute, pid, name, user, path, cpu, memory, threads)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for process in top {
        insert.execute(params![
            minute.start,
            process.pid,
            process.name,
            process.user,
            stored(&process.path),
            stored(&process.cpu_percent),
            stored(&process.memory_bytes),
            stored(&process.threads),
        ])?;
    }
    Ok(())
}

/// Deletes Samples older than [`DETAIL_SPAN`] (whole minutes only, so a
/// minute is either every Sample or one average) and averages older than
/// [`AVERAGE_SPAN`], both counted back from [`settled_time`].
fn delete_old_data(transaction: &Transaction, now: i64) -> rusqlite::Result<()> {
    let Some(now) = settled_time(transaction, now)? else {
        return Ok(());
    };
    let detail_from = start_of_minute(now - span_millis(DETAIL_SPAN));
    let average_from = now - span_millis(AVERAGE_SPAN);
    transaction.execute("DELETE FROM samples WHERE timestamp < ?1", [detail_from])?;
    transaction.execute("DELETE FROM minutes WHERE minute < ?1", [average_from])?;
    transaction.execute(
        "DELETE FROM minute_processes WHERE minute < ?1",
        [average_from],
    )?;
    Ok(())
}

/// The time that ages count back from: [`SETTLES_AFTER`] after the start of
/// the 60th newest minute in the file, and never after `now`. While ChiBeChi
/// records without a break that is the start of the minute in progress. After
/// a jump of the time it goes on from before the jump, a minute for each
/// minute recorded, and reaches `now` with the 60th. `None` while the file
/// has fewer minutes. Minutes after `now`, from a clock that was ahead, do
/// not count.
fn settled_time(transaction: &Transaction, now: i64) -> rusqlite::Result<Option<i64>> {
    let settles_after = span_millis(SETTLES_AFTER);
    let oldest: Option<i64> = transaction
        .prepare_cached(
            "SELECT minute FROM minutes WHERE minute <= ?1
             ORDER BY minute DESC LIMIT 1 OFFSET ?2",
        )?
        .query_row([now, settles_after / MINUTE_MILLIS - 1], |row| row.get(0))
        .optional()?;
    Ok(oldest.map(|oldest| now.min(oldest + settles_after)))
}

/// Deletes the oldest minute of data, again and again, until the file fits
/// in `size_cap` bytes. Data from `keep_from` on (the newest saved minute
/// and the minute in progress) always stays.
fn keep_under_size_cap(
    transaction: &Transaction,
    size_cap: u64,
    keep_from: i64,
) -> rusqlite::Result<()> {
    loop {
        // Gives the space of deleted data back, so the size below is the
        // file's size.
        transaction.execute_batch("PRAGMA incremental_vacuum")?;
        let size: i64 = transaction.query_row(
            "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()",
            [],
            |row| row.get(0),
        )?;
        if u64::try_from(size).unwrap_or(0) <= size_cap {
            return Ok(());
        }
        let oldest: Option<i64> = transaction.query_row(
            "SELECT min(time) FROM (
                 SELECT min(timestamp) AS time FROM samples
                 UNION ALL SELECT min(minute) FROM minutes
                 UNION ALL SELECT min(minute) FROM minute_processes
             )",
            [],
            |row| row.get(0),
        )?;
        let Some(oldest) = oldest.filter(|oldest| *oldest < keep_from) else {
            return Ok(());
        };
        let end = start_of_minute(oldest) + MINUTE_MILLIS;
        transaction.execute("DELETE FROM samples WHERE timestamp < ?1", [end])?;
        transaction.execute("DELETE FROM minutes WHERE minute < ?1", [end])?;
        transaction.execute("DELETE FROM minute_processes WHERE minute < ?1", [end])?;
    }
}

/// The SQL that brings a file of layout `version` (0 for a new, empty file)
/// up to [`SCHEMA_VERSION`], in one transaction.
fn upgrade(version: i64) -> String {
    let mut sql = String::from("BEGIN;");
    if version == 0 {
        sql.push_str(SCHEMA);
    }
    let done = usize::try_from(version.max(1) - 1).unwrap_or(0);
    for migration in &MIGRATIONS[done..] {
        sql.push_str(migration);
    }
    sql.push_str(&format!("PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"));
    sql
}

/// The column of each [`SavedMetric`] in `minutes`, in the order of
/// [`SavedMetric::ALL`]: "total_cpu, memory_pressure, ...".
fn metric_columns() -> String {
    SavedMetric::ALL.map(SavedMetric::column).join(", ")
}

/// A value as History stores it: the value itself when available, or the
/// reason as JSON in a BLOB when unavailable. So an unavailable value never
/// reads back as 0.
fn stored<T: Clone + Into<SqlValue>>(value: &Value<T>) -> SqlValue {
    match value {
        Value::Available(value) => value.clone().into(),
        Value::Unavailable(reason) => match serde_json::to_vec(reason) {
            Ok(json) => SqlValue::Blob(json),
            Err(_) => SqlValue::Null,
        },
    }
}

/// Reads a value that [`stored`] wrote. `available` reads an available value.
fn read<T>(value: ValueRef, available: impl FnOnce(ValueRef) -> Option<T>) -> Value<T> {
    match value {
        ValueRef::Blob(json) => {
            Value::Unavailable(serde_json::from_slice(json).unwrap_or(Unavailable::NotRecorded))
        }
        other => available(other)
            .map(Value::Available)
            .unwrap_or(Value::Unavailable(Unavailable::NotRecorded)),
    }
}

fn read_number(value: ValueRef) -> Value<f64> {
    read(value, |value| match value {
        ValueRef::Real(number) => Some(number),
        ValueRef::Integer(number) => Some(number as f64),
        _ => None,
    })
}

fn read_text(value: ValueRef) -> Value<String> {
    read(value, |value| value.as_str().ok().map(String::from))
}

fn millis(timestamp: Timestamp) -> i64 {
    i64::try_from(timestamp.millis()).unwrap_or(i64::MAX)
}

fn timestamp(millis: i64) -> Timestamp {
    Timestamp::from_millis(u64::try_from(millis).unwrap_or(0))
}

fn span_millis(span: Duration) -> i64 {
    i64::try_from(span.as_millis()).unwrap_or(i64::MAX)
}

fn start_of_minute(millis: i64) -> i64 {
    start_of(millis, MINUTE_MILLIS)
}

/// The start of the stretch of `length` milliseconds that holds `millis`,
/// counting stretches from the Unix epoch.
fn start_of(millis: i64, length: i64) -> i64 {
    millis - millis.rem_euclid(length)
}
