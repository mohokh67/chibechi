//! History through the core API: a Monitor with a FakePlatform records
//! Samples built here to real SQLite in a temporary file. Time comes only
//! from the Sample timestamps.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Cpu, Disk, FakePlatform, Gpu, HISTORY_SIZE_CAP, History, Memory, Monitor, Network, Point,
    Process, QueryError, RANGE_POINTS, Resource, Sample, TimeRange, Timestamp, Unavailable, Value,
    top_processes,
};

/// 2025-12-23 00:00:00 UTC, the start of a minute.
const START: u64 = 1_766_448_000;
const MINUTE: u64 = 60;
const DAY: u64 = 24 * 60 * MINUTE;

/// A folder of its own for one test's History file, deleted afterwards.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new(test: &str) -> Self {
        let folder =
            std::env::temp_dir().join(format!("chibechi-history-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn history_file(&self) -> PathBuf {
        self.0.join("history.sqlite")
    }

    fn open(&self, size_cap: u64) -> History {
        History::open(&self.history_file(), size_cap).unwrap()
    }

    /// How much disk every file in the folder takes together.
    fn disk_size(&self) -> u64 {
        fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .sum()
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `seconds` after [`START`].
fn at(seconds: u64) -> Timestamp {
    Timestamp::from(UNIX_EPOCH + Duration::from_secs(START + seconds))
}

fn sample(seconds: u64, total_cpu: Value<f64>, processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: at(seconds),
        cpu: Cpu {
            total_load_percent: total_cpu,
            ..Cpu::default()
        },
        gpu: Gpu::default(),
        disk: Disk::default(),
        processes: Value::Available(processes),
        memory: Memory::default(),
        network: Network::default(),
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Value::default(),
    }
}

fn cpu(percent: f64) -> Value<f64> {
    Value::Available(percent)
}

/// A Process of the current user, with every value History keeps measured.
/// History keeps no PID version, labels, parent, responsible PID, start time,
/// GPU use, disk use or Suspended state, so those are left unrecorded.
fn own_process(pid: u32, cpu: f64, memory: f64) -> Process {
    Process {
        pid,
        pid_version: Value::default(),
        name: format!("process-{pid}"),
        user: "alice".into(),
        protected: Value::default(),
        volume: Value::default(),
        path: Value::Available(format!(
            "/Applications/Process {pid}.app/Contents/MacOS/p{pid}"
        )),
        suspended: Value::default(),
        parent_pid: Value::default(),
        responsible_pid: Value::default(),
        started_at: Value::default(),
        cpu_percent: Value::Available(cpu),
        memory_bytes: Value::Available(memory),
        gpu_percent: Value::default(),
        disk_read_bytes_per_second: Value::default(),
        disk_write_bytes_per_second: Value::default(),
        threads: Value::Available(4.0),
        download_bytes_per_second: Value::default(),
        upload_bytes_per_second: Value::default(),
        idle_read_at: None,
    }
}

/// A Protected Process: macOS hides its CPU, memory and threads without the
/// Helper.
fn protected_process(pid: u32) -> Process {
    let hidden = || Value::Unavailable(Unavailable::NeedsHelper);
    Process {
        pid,
        pid_version: Value::default(),
        name: format!("daemon-{pid}"),
        user: "root".into(),
        protected: Value::default(),
        volume: Value::default(),
        path: Value::Available(format!("/usr/libexec/daemon-{pid}")),
        suspended: Value::default(),
        parent_pid: Value::default(),
        responsible_pid: Value::default(),
        started_at: Value::default(),
        cpu_percent: hidden(),
        memory_bytes: hidden(),
        gpu_percent: Value::default(),
        disk_read_bytes_per_second: Value::default(),
        disk_write_bytes_per_second: Value::default(),
        threads: hidden(),
        download_bytes_per_second: Value::default(),
        upload_bytes_per_second: Value::default(),
        idle_read_at: None,
    }
}

/// Takes every Sample with a Monitor that records to `history`.
fn record(history: History, samples: Vec<Sample>) -> Monitor<FakePlatform> {
    let count = samples.len();
    let mut monitor = Monitor::with_history(FakePlatform::new(samples), history);
    for _ in 0..count {
        monitor.take_sample();
        assert_eq!(monitor.history_error(), None);
    }
    monitor
}

fn history(monitor: &Monitor<FakePlatform>) -> &History {
    monitor.history().unwrap()
}

/// Total CPU over all the time the tests use.
fn all_total_cpu(history: &History) -> Vec<Point> {
    history.total_cpu(at(0), at(40 * DAY)).unwrap()
}

fn point(seconds: u64, value: Value<f64>) -> Point {
    Point {
        timestamp: at(seconds),
        value,
    }
}

#[test]
fn each_sample_is_saved_to_the_history_file_and_kept_after_a_restart() {
    let folder = TempFolder::new("saved");
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(
                0,
                Value::Unavailable(Unavailable::NeedsEarlierSample),
                vec![],
            ),
            sample(1, cpu(12.5), vec![]),
            sample(2, cpu(40.0), vec![]),
        ],
    );
    drop(monitor);

    let reopened = folder.open(HISTORY_SIZE_CAP);

    assert_eq!(
        all_total_cpu(&reopened),
        vec![
            point(0, Value::Unavailable(Unavailable::NeedsEarlierSample)),
            point(1, cpu(12.5)),
            point(2, cpu(40.0)),
        ]
    );
}

#[test]
fn every_sample_is_kept_for_24_hours_then_only_its_1_minute_average() {
    let folder = TempFolder::new("downsampling");
    let later = DAY + 2 * MINUTE;
    let samples = vec![
        sample(0, cpu(10.0), vec![]),
        sample(20, cpu(20.0), vec![]),
        // An unavailable value is left out of the average, not counted as 0.
        sample(30, Value::Unavailable(Unavailable::NeedsHelper), vec![]),
        sample(40, cpu(30.0), vec![]),
        sample(MINUTE, cpu(50.0), vec![]),
        // 24 hours and 2 minutes later, both early minutes are past 24 hours.
        sample(later, cpu(5.0), vec![]),
    ];
    let mut monitor = Monitor::with_history(
        FakePlatform::new(samples.clone()),
        folder.open(HISTORY_SIZE_CAP),
    );

    for _ in 0..5 {
        monitor.take_sample();
    }
    let every_sample: Vec<Point> = samples[..5]
        .iter()
        .map(|sample| Point {
            timestamp: sample.timestamp,
            value: sample.cpu.total_load_percent.clone(),
        })
        .collect();
    assert_eq!(all_total_cpu(history(&monitor)), every_sample);

    monitor.take_sample();
    assert_eq!(monitor.history_error(), None);
    assert_eq!(
        all_total_cpu(history(&monitor)),
        vec![
            point(0, cpu(20.0)),
            point(MINUTE, cpu(50.0)),
            point(later, cpu(5.0)),
        ]
    );
}

#[test]
fn the_minute_in_progress_at_quit_keeps_its_average_and_top_processes() {
    let folder = TempFolder::new("quit");
    let mut monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, cpu(10.0), vec![own_process(100, 40.0, 1e9)]),
            sample(30, cpu(30.0), vec![own_process(100, 60.0, 1e9)]),
        ],
    );
    // Quit before the minute ends.
    monitor
        .history_mut()
        .unwrap()
        .save_minute_in_progress()
        .unwrap();
    drop(monitor);

    // ChiBeChi runs again a day later, so that minute is past 24 hours.
    let later = DAY + 2 * MINUTE;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(later, cpu(5.0), vec![]),
            sample(later + MINUTE, cpu(5.0), vec![]),
        ],
    );
    let history = history(&monitor);

    assert_eq!(
        all_total_cpu(history),
        vec![
            point(0, cpu(20.0)),
            point(later, cpu(5.0)),
            point(later + MINUTE, cpu(5.0)),
        ]
    );
    assert_eq!(
        history.processes_at(at(0)).unwrap(),
        vec![own_process(100, 50.0, 1e9)]
    );
}

#[test]
fn an_idle_process_counts_each_read_once_not_the_samples_that_keep_it() {
    let folder = TempFolder::new("idle");
    // Read at 0 s, kept by the Samples at 1 to 4 s, read again at 5 s.
    let idle = |read_at: u64, memory: f64| Process {
        idle_read_at: Some(at(read_at)),
        ..own_process(100, 0.0, memory)
    };
    let mut samples: Vec<Sample> = (0..5)
        .map(|seconds| sample(seconds, cpu(10.0), vec![idle(0, 1e9)]))
        .collect();
    samples.push(sample(5, cpu(10.0), vec![idle(5, 3e9)]));
    samples.push(sample(MINUTE, cpu(10.0), vec![]));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    assert_eq!(
        history(&monitor).processes_at(at(0)).unwrap(),
        vec![own_process(100, 0.0, 2e9)],
        "the two reads average 2 GB; counting the Samples that kept a read would give 1.33 GB"
    );
}

#[test]
fn one_minute_averages_are_deleted_after_30_days() {
    let folder = TempFolder::new("expiry");
    let later = 30 * DAY + 2 * MINUTE;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, cpu(10.0), vec![own_process(100, 50.0, 1e9)]),
            sample(MINUTE, cpu(20.0), vec![own_process(100, 50.0, 1e9)]),
            sample(29 * DAY, cpu(30.0), vec![own_process(100, 50.0, 1e9)]),
            sample(later, cpu(40.0), vec![own_process(100, 50.0, 1e9)]),
        ],
    );
    let history = history(&monitor);

    assert_eq!(
        all_total_cpu(history),
        vec![point(29 * DAY, cpu(30.0)), point(later, cpu(40.0))]
    );
    assert_eq!(history.processes_at(at(0)).unwrap(), vec![]);
    assert_eq!(history.processes_at(at(MINUTE)).unwrap(), vec![]);
    assert_eq!(
        history.processes_at(at(29 * DAY)).unwrap(),
        vec![own_process(100, 50.0, 1e9)]
    );
}

#[test]
fn a_minute_with_no_available_value_keeps_it_unavailable_never_zero() {
    let folder = TempFolder::new("unavailable");
    let failed = || Value::Unavailable(Unavailable::MacOsError("host_statistics failed".into()));
    let later = DAY + 2 * MINUTE;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, failed(), vec![]),
            sample(30, failed(), vec![]),
            sample(MINUTE, cpu(10.0), vec![]),
            sample(later, failed(), vec![]),
        ],
    );

    assert_eq!(
        all_total_cpu(history(&monitor)),
        vec![
            point(0, failed()),
            point(MINUTE, cpu(10.0)),
            point(later, failed())
        ]
    );
}

#[test]
fn each_minute_keeps_the_top_20_processes_for_each_resource() {
    let folder = TempFolder::new("top20");
    // Process `pid` uses `pid`% CPU and `51 - pid` GB of memory, so the top
    // 20 by CPU (31 to 50) and by memory (1 to 20) are different Processes.
    // Its second Sample uses 2 points more CPU.
    let processes = |extra_cpu: f64| -> Vec<Process> {
        let mut processes: Vec<Process> = (1..=50)
            .map(|pid| own_process(pid, f64::from(pid) + extra_cpu, f64::from(51 - pid) * 1e9))
            .collect();
        processes.extend((1000..1010).map(protected_process));
        processes
    };
    let mut busy = own_process(77, 500.0, 1.0);
    busy.memory_bytes = Value::Unavailable(Unavailable::MacOsError("proc_pid_rusage".into()));
    let mut first = processes(0.0);
    first.push(busy.clone());

    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, cpu(10.0), first),
            sample(30, cpu(10.0), processes(2.0)),
            // The first Sample of the next minute saves the minute before.
            sample(MINUTE, cpu(10.0), processes(0.0)),
        ],
    );

    let saved = history(&monitor).processes_at(at(45)).unwrap();

    // The busy Process below pushes Process 31 out of the top 20 by CPU.
    let mut expected: Vec<Process> = (1..=20)
        .chain(32..=50)
        .map(|pid| own_process(pid, f64::from(pid) + 1.0, f64::from(51 - pid) * 1e9))
        .collect();
    // A Process that tops CPU in only one Sample still counts, and its
    // unavailable memory stays unavailable.
    expected.push(busy);
    assert_eq!(saved, expected);
}

#[test]
fn history_stays_under_its_size_cap_by_deleting_the_oldest_minutes_first() {
    let folder = TempFolder::new("size-cap");
    let size_cap = 200_000;
    let minutes = 60;
    // Long paths make each minute's top Processes take about 10 KB, so 60
    // minutes do not fit in the cap.
    let processes: Vec<Process> = (1..=40)
        .map(|pid| {
            let mut process = own_process(pid, f64::from(pid), f64::from(pid) * 1e6);
            process.path = Value::Available(format!("/{}/p{pid}", "deep folder".repeat(20)));
            process
        })
        .collect();
    let samples = (0..=minutes)
        .map(|minute| sample(minute * MINUTE, cpu(minute as f64), processes.clone()))
        .collect();

    let monitor = record(folder.open(size_cap), samples);
    let kept: Vec<bool> = (0..minutes)
        .map(|minute| {
            !history(&monitor)
                .processes_at(at(minute * MINUTE))
                .unwrap()
                .is_empty()
        })
        .collect();
    let first_kept = kept.iter().position(|kept| *kept).unwrap();
    let total_cpu = all_total_cpu(history(&monitor));
    drop(monitor);

    assert!(first_kept > 0, "nothing was deleted");
    assert!(
        kept[first_kept..].iter().all(|kept| *kept),
        "a newer minute was deleted before an older one: {kept:?}"
    );
    assert_eq!(
        total_cpu.first().unwrap().timestamp,
        at(first_kept as u64 * MINUTE)
    );
    // macOS's SQLite keeps its 32 KB shared-memory index file next to the
    // database, which "about" the cap allows for.
    let allowed = size_cap + 32 * 1024;
    assert!(
        folder.disk_size() <= allowed,
        "History takes {} bytes, over its cap of {size_cap}",
        folder.disk_size()
    );
}

/// The chart of a range from History, as the user should see it:
/// [`RANGE_POINTS`] points `every` seconds apart from `first`, each with the
/// value `values` gives for its index, or a gap (no Sample) where it gives
/// none.
fn range_points(first: u64, every: u64, values: &[(usize, Value<f64>)]) -> Vec<Point> {
    (0..RANGE_POINTS)
        .map(|index| {
            let value = values
                .iter()
                .find(|(at, _)| *at == index)
                .map_or(Value::Unavailable(Unavailable::NoSample), |(_, value)| {
                    value.clone()
                });
            point(first + every * index as u64, value)
        })
        .collect()
}

#[test]
fn the_1_hour_range_averages_every_sample_into_10_second_points() {
    let folder = TempFolder::new("range-hour");
    let failed = || Value::Unavailable(Unavailable::MacOsError("host_statistics failed".into()));
    let now = 2 * 60 * MINUTE;
    // Points start at whole multiples of 10 seconds; the last holds `now`.
    let first = now - (RANGE_POINTS as u64 - 1) * 10;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            // Just before the first point, so left out.
            sample(first - 5, cpu(99.0), vec![]),
            sample(first, cpu(10.0), vec![]),
            sample(first + 5, cpu(30.0), vec![]),
            // An unavailable value is left out of the average, never 0.
            sample(
                first + 10,
                Value::Unavailable(Unavailable::NeedsHelper),
                vec![],
            ),
            sample(first + 15, cpu(40.0), vec![]),
            // A point with no available value keeps the reason.
            sample(first + 20, failed(), vec![]),
            sample(now, cpu(50.0), vec![]),
        ],
    );

    assert_eq!(
        monitor.total_cpu(TimeRange::OneHour).unwrap(),
        range_points(
            first,
            10,
            &[
                (0, cpu(20.0)),
                (1, cpu(40.0)),
                (2, failed()),
                (RANGE_POINTS - 1, cpu(50.0)),
            ]
        )
    );
}

#[test]
fn the_24_hour_range_averages_1_minute_averages_into_4_minute_points() {
    let folder = TempFolder::new("range-day");
    let now = 2 * DAY;
    let first = now - (RANGE_POINTS as u64 - 1) * 4 * MINUTE;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(first - MINUTE, cpu(99.0), vec![]),
            // The first point holds two minutes: one averages 10 and 30 to
            // 20, the other is 50.
            sample(first, cpu(10.0), vec![]),
            sample(first + 30, cpu(30.0), vec![]),
            sample(first + MINUTE, cpu(50.0), vec![]),
            sample(
                first + 4 * MINUTE,
                Value::Unavailable(Unavailable::NeedsHelper),
                vec![],
            ),
            sample(now - MINUTE, cpu(60.0), vec![]),
            // The minute in progress counts with its Samples so far.
            sample(now, cpu(80.0), vec![]),
        ],
    );

    assert_eq!(
        monitor.total_cpu(TimeRange::TwentyFourHours).unwrap(),
        range_points(
            first,
            4 * MINUTE,
            &[
                // Each minute counts once: (20 + 50) / 2, not the average
                // of its three Samples.
                (0, cpu(35.0)),
                (1, Value::Unavailable(Unavailable::NeedsHelper)),
                (RANGE_POINTS - 2, cpu(60.0)),
                (RANGE_POINTS - 1, cpu(80.0)),
            ]
        )
    );
}

#[test]
fn the_30_day_range_averages_1_minute_averages_into_2_hour_points() {
    let folder = TempFolder::new("range-month");
    let two_hours = 120 * MINUTE;
    let now = 31 * DAY;
    let first = now - (RANGE_POINTS as u64 - 1) * two_hours;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(first - MINUTE, cpu(99.0), vec![]),
            // These Samples are past 24 hours, so only their 1-minute
            // averages are left.
            sample(first, cpu(10.0), vec![]),
            sample(first + 60 * MINUTE, cpu(30.0), vec![]),
            sample(15 * DAY, cpu(40.0), vec![]),
            sample(now, cpu(60.0), vec![]),
        ],
    );
    let fifteenth_day = ((15 * DAY - first) / two_hours) as usize;

    assert_eq!(
        monitor.total_cpu(TimeRange::ThirtyDays).unwrap(),
        range_points(
            first,
            two_hours,
            &[
                (0, cpu(20.0)),
                (fifteenth_day, cpu(40.0)),
                (RANGE_POINTS - 1, cpu(60.0)),
            ]
        )
    );
}

#[test]
fn a_range_from_history_is_empty_before_the_first_sample() {
    let folder = TempFolder::new("range-empty");
    let monitor = Monitor::with_history(FakePlatform::new(vec![]), folder.open(HISTORY_SIZE_CAP));

    assert_eq!(monitor.total_cpu(TimeRange::OneHour).unwrap(), vec![]);
}

#[test]
fn a_moment_picked_on_a_range_shows_the_top_processes_saved_for_its_minute() {
    let folder = TempFolder::new("range-moment");
    // What used the CPU at 3 a.m.?
    let three_am = 3 * 60 * MINUTE;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(
                three_am,
                cpu(90.0),
                vec![
                    own_process(1, 5.0, 1e9),
                    own_process(2, 80.0, 2e9),
                    protected_process(3),
                ],
            ),
            sample(
                three_am + 30,
                cpu(90.0),
                vec![
                    own_process(1, 15.0, 1e9),
                    own_process(2, 60.0, 2e9),
                    protected_process(3),
                ],
            ),
            sample(three_am + MINUTE, cpu(5.0), vec![own_process(1, 1.0, 1e9)]),
        ],
    );
    let points = monitor.total_cpu(TimeRange::OneHour).unwrap();
    let picked = points
        .iter()
        .find(|point| point.timestamp == at(three_am))
        .unwrap();

    let saved = monitor.processes_at(picked.timestamp).unwrap();

    let top = top_processes(&saved, Resource::Cpu, 5);
    assert_eq!(
        top.processes,
        vec![&own_process(2, 70.0, 2e9), &own_process(1, 10.0, 1e9)]
    );
    assert_eq!(
        Monitor::new(FakePlatform::new(vec![])).processes_at(at(three_am)),
        Err(QueryError::NoHistory)
    );
}

/// History must never save Ports, Connections or remote addresses. Samples
/// carry no socket table yet, so this checks that no table can hold one.
/// When Samples gain one, also record a Sample with Connections here and
/// check that the file holds none of their addresses.
#[test]
fn ports_connections_and_remote_addresses_are_never_saved() {
    let folder = TempFolder::new("no-ports");
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, cpu(1.0), vec![own_process(1, 1.0, 1.0)]),
            sample(MINUTE, cpu(1.0), vec![own_process(1, 1.0, 1.0)]),
        ],
    );
    drop(monitor);

    let names = saved_names(&folder.history_file());

    assert!(!names.is_empty());
    for name in names {
        for word in ["port", "connection", "socket", "remote", "address"] {
            assert!(
                !name
                    .to_lowercase()
                    .split('_')
                    .any(|part| part.contains(word)),
                "History has a table or column named {name}"
            );
        }
    }
}

/// The name of every table and column in a History file.
fn saved_names(file: &Path) -> Vec<String> {
    let connection = rusqlite::Connection::open(file).unwrap();
    let mut statement = connection
        .prepare(
            "SELECT m.name, c.name FROM sqlite_schema AS m, pragma_table_info(m.name) AS c
             WHERE m.type = 'table'",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok([row.get(0)?, row.get(1)?]))
        .unwrap()
        .flat_map(|names: rusqlite::Result<[String; 2]>| names.unwrap())
        .collect()
}
