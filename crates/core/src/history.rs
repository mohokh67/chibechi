//! History: the Samples ChiBeChi saves to disk, so past moments can be looked
//! at again.
//!
//! History is one SQLite file. It keeps every Sample for 24 hours and
//! 1-minute averages for 30 days. For each minute it also keeps the top 20
//! Processes for each [`Resource`], with their averages over that minute (an
//! idle Process's over its reads, [`Process::idle_read_at`]).
//! Past its size cap, the oldest minutes go first. "Now" is always the
//! newest Sample's timestamp, never the clock.
//!
//! History saves only the values in this file's tables. Ports, Connections
//! and remote addresses are never saved.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, Transaction, params};
use rustc_hash::FxHashMap;

use crate::{Point, Process, Resource, Sample, Timestamp, Unavailable, Value, top_processes};

/// About how much disk History may use: 500 MB.
pub const HISTORY_SIZE_CAP: u64 = 500_000_000;

/// How long History keeps every Sample.
const DETAIL_SPAN: Duration = Duration::from_secs(24 * 60 * 60);
/// How long History keeps 1-minute averages and the top Processes.
const AVERAGE_SPAN: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How many Processes History keeps for each resource, each minute.
const TOP_COUNT: usize = 20;
const MINUTE_MILLIS: i64 = 60_000;

/// The version of the table layout below, kept in the file's `user_version`.
/// A change to the tables needs a new version and a migration.
const SCHEMA_VERSION: i64 = 1;

/// `samples` holds every Sample, `minutes` the 1-minute averages, and
/// `minute_processes` the top Processes of each minute. Times are
/// milliseconds since the Unix epoch; a minute is named by its start.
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
    size_cap: u64,
    /// The averages of the minute in progress. It is saved when the first
    /// Sample of a later minute comes.
    minute: Option<MinuteAverages>,
}

impl History {
    /// Opens the History file at `path`, or creates it. History keeps the
    /// file under about `size_cap` bytes.
    pub fn open(path: &Path, size_cap: u64) -> Result<Self, HistoryError> {
        let connection = Connection::open(path)?;
        // Only an empty file takes this, so it must come before the tables.
        // It lets deleted data give its disk space back.
        connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        // A write-ahead log saves each Sample without waiting for the disk.
        connection.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => connection.execute_batch(&format!(
                "BEGIN; {SCHEMA} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?,
            SCHEMA_VERSION => {}
            newer => {
                return Err(HistoryError(format!(
                    "{} was saved by a newer version of ChiBeChi (layout {newer})",
                    path.display()
                )));
            }
        }
        Ok(Self {
            connection,
            size_cap,
            minute: None,
        })
    }

    /// Saves `sample`. The first Sample of a new minute also saves the
    /// averages and top Processes of the minute before, then deletes data
    /// past its age and past the size cap.
    pub fn record(&mut self, sample: &Sample) -> Result<(), HistoryError> {
        let now = millis(sample.timestamp);
        let minute_start = start_of_minute(now);
        let transaction = self.connection.transaction()?;
        transaction
            .prepare_cached(
                "INSERT OR REPLACE INTO samples (timestamp, total_cpu) VALUES (?1, ?2)",
            )?
            .execute(params![now, stored(&sample.cpu.total_load_percent)])?;
        match &mut self.minute {
            Some(minute) if minute.start == minute_start => minute.add(sample),
            _ => {
                let new_minute = MinuteAverages::new(minute_start, sample);
                if let Some(finished) = self.minute.replace(new_minute) {
                    let finished_start = finished.start;
                    save_minute(&transaction, finished)?;
                    delete_old_data(&transaction, now)?;
                    keep_under_size_cap(&transaction, self.size_cap, finished_start)?;
                }
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Saves the averages and top Processes of the minute in progress, from
    /// the Samples it has so far. Call it before ChiBeChi quits, so that
    /// minute keeps its average after its Samples are deleted.
    pub fn save_minute_in_progress(&mut self) -> Result<(), HistoryError> {
        let Some(minute) = self.minute.take() else {
            return Ok(());
        };
        let transaction = self.connection.transaction()?;
        save_minute(&transaction, minute)?;
        transaction.commit()?;
        Ok(())
    }

    /// Total CPU load from `from` to `to`, oldest first: every Sample saved
    /// in that time, and before the oldest one, 1-minute averages. A 1-minute
    /// average is timed at the start of its minute.
    pub fn total_cpu(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Point>, HistoryError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT minute, total_cpu FROM minutes
                 WHERE minute BETWEEN ?1 AND ?2
                     AND minute < ifnull((SELECT min(timestamp) FROM samples), ?2 + 1)
             UNION ALL
             SELECT timestamp, total_cpu FROM samples WHERE timestamp BETWEEN ?1 AND ?2
             ORDER BY 1",
        )?;
        let points = statement
            .query_map(params![millis(from), millis(to)], |row| {
                Ok(Point {
                    timestamp: timestamp(row.get(0)?),
                    value: read_number(row.get_ref(1)?),
                })
            })?
            .collect::<Result<_, _>>()?;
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
            let in_progress = self.minute.as_ref().map(|minute| minute.start);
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
            if let Some(minute) = &self.minute {
                add(minute.start, &minute.total_cpu.value());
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
                // History keeps no PID version, so a Process from it can
                // never be the target of a Process Action.
                Ok(Process {
                    pid: row.get(0)?,
                    pid_version: Value::default(),
                    name: row.get(1)?,
                    user: row.get(2)?,
                    protected: Value::default(),
                    volume: Value::default(),
                    path: read_text(row.get_ref(3)?),
                    suspended: Value::default(),
                    parent_pid: Value::default(),
                    responsible_pid: Value::default(),
                    started_at: Value::default(),
                    cpu_percent: read_number(row.get_ref(4)?),
                    memory_bytes: read_number(row.get_ref(5)?),
                    gpu_percent: Value::default(),
                    disk_read_bytes_per_second: Value::default(),
                    disk_write_bytes_per_second: Value::default(),
                    threads: read_number(row.get_ref(6)?),
                    download_bytes_per_second: Value::default(),
                    upload_bytes_per_second: Value::default(),
                    // Each value is an average of the minute's reads.
                    idle_read_at: None,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(processes)
    }
}

/// The running averages of one minute's Samples.
struct MinuteAverages {
    start: i64,
    total_cpu: Average,
    /// Each Process seen in the minute, by PID.
    processes: FxHashMap<u32, ProcessAverages>,
}

/// One Process's averages over the Samples of a minute it appears in.
struct ProcessAverages {
    /// The Process as first seen in the minute, for its name, user and path.
    process: Process,
    cpu: Average,
    memory: Average,
    threads: Average,
}

impl MinuteAverages {
    fn new(start: i64, sample: &Sample) -> Self {
        let mut minute = Self {
            start,
            total_cpu: Average::default(),
            processes: FxHashMap::default(),
        };
        minute.add(sample);
        minute
    }

    fn add(&mut self, sample: &Sample) {
        self.total_cpu.add(&sample.cpu.total_load_percent);
        let Value::Available(processes) = &sample.processes else {
            return;
        };
        for process in processes {
            let averages = self
                .processes
                .entry(process.pid)
                .or_insert_with(|| ProcessAverages::new(process));
            // A new Process can get the PID of one that ended.
            if averages.process.name != process.name {
                *averages = ProcessAverages::new(process);
            }
            // An idle Process is read only now and then, and its values are
            // kept in between: each read counts once.
            if !process.usage_read_for(sample.timestamp) {
                continue;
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

/// The average of the available values among those added. Unavailable
/// values are left out, never counted as 0.
#[derive(Default)]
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

/// Saves a finished minute: its averages, and the top Processes for each
/// resource (each Process once, even when it tops several).
fn save_minute(transaction: &Transaction, minute: MinuteAverages) -> rusqlite::Result<()> {
    transaction
        .prepare_cached("INSERT OR REPLACE INTO minutes (minute, total_cpu) VALUES (?1, ?2)")?
        .execute(params![minute.start, stored(&minute.total_cpu.value())])?;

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
        "INSERT OR REPLACE INTO minute_processes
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
/// [`AVERAGE_SPAN`].
fn delete_old_data(transaction: &Transaction, now: i64) -> rusqlite::Result<()> {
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
