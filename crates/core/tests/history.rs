//! History through the core API: a Monitor with a FakePlatform records
//! Samples built here to real SQLite in a temporary file. Time comes only
//! from the Sample timestamps.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    CLOSED_INTERVAL, Cpu, Disk, FakePlatform, Gpu, HISTORY_SIZE_CAP, History, HistoryReader,
    InterfaceKind, Level, Memory, MemoryPressure, Monitor, Network, NetworkInterface, Point,
    Process, QueryError, RANGE_POINTS, Resource, Sample, SavedFinding, SavedOverview, Sensor,
    Sensors, SharedMonitor, TimeRange, Timestamp, TopListLength, Unavailable, Value,
    app_bundles_of, top_processes,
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
        sockets: Value::default(),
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
        gpu_read_less_often: false,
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
        gpu_read_less_often: false,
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

fn history(monitor: &Monitor<FakePlatform>) -> HistoryReader {
    monitor.history().unwrap().reader().unwrap()
}

/// What ChiBeChi does with its History when it quits.
fn quit(monitor: Monitor<FakePlatform>) {
    let mut history = monitor.history().unwrap();
    history.save_minute_in_progress().unwrap();
}

/// Total CPU over all the time the tests use.
fn all_total_cpu(history: &HistoryReader) -> Vec<Point> {
    history.total_cpu(at(0), at(40 * DAY)).unwrap()
}

fn point(seconds: u64, value: Value<f64>) -> Point {
    Point {
        timestamp: at(seconds),
        value,
    }
}

/// What a past range shows of `samples` while History has every Sample.
fn points_of(samples: &[Sample]) -> Vec<Point> {
    samples
        .iter()
        .map(|sample| Point {
            timestamp: sample.timestamp,
            value: sample.cpu.total_load_percent.clone(),
        })
        .collect()
}

/// A Sample a minute for the hour before `seconds`. After a jump of the time,
/// History deletes old data only once that much is recorded.
fn hour_before(seconds: u64) -> Vec<Sample> {
    (seconds - 60 * MINUTE..seconds)
        .step_by(MINUTE as usize)
        .map(|seconds| sample(seconds, cpu(30.0), vec![]))
        .collect()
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
    quit(monitor);

    let reopened = folder.open(HISTORY_SIZE_CAP);

    assert_eq!(
        all_total_cpu(&reopened.reader().unwrap()),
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
    let hour = hour_before(later);
    let mut samples = vec![
        sample(0, cpu(10.0), vec![]),
        sample(20, cpu(20.0), vec![]),
        // An unavailable value is left out of the average, not counted as 0.
        sample(30, Value::Unavailable(Unavailable::NeedsHelper), vec![]),
        sample(40, cpu(30.0), vec![]),
        sample(MINUTE, cpu(50.0), vec![]),
    ];
    let early = points_of(&samples);
    samples.extend(hour.clone());
    // 24 hours and 2 minutes later, both early minutes are past 24 hours.
    samples.push(sample(later, cpu(5.0), vec![]));
    let mut monitor =
        Monitor::with_history(FakePlatform::new(samples), folder.open(HISTORY_SIZE_CAP));

    for _ in 0..5 {
        monitor.take_sample();
    }
    assert_eq!(all_total_cpu(&history(&monitor)), early);

    for _ in 0..=hour.len() {
        monitor.take_sample();
        assert_eq!(monitor.history_error(), None);
    }
    assert_eq!(
        all_total_cpu(&history(&monitor)),
        [
            vec![point(0, cpu(20.0)), point(MINUTE, cpu(50.0))],
            points_of(&hour),
            vec![point(later, cpu(5.0))],
        ]
        .concat()
    );
}

#[test]
fn the_minute_in_progress_at_quit_keeps_its_average_and_top_processes() {
    let folder = TempFolder::new("quit");
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, cpu(10.0), vec![own_process(100, 40.0, 1e9)]),
            sample(30, cpu(30.0), vec![own_process(100, 60.0, 1e9)]),
        ],
    );
    // Quit before the minute ends.
    quit(monitor);

    // ChiBeChi runs again a day later, so that minute is past 24 hours.
    let later = DAY + 2 * MINUTE;
    let mut samples = hour_before(later);
    samples.push(sample(later, cpu(5.0), vec![]));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples.clone());
    let history = history(&monitor);

    assert_eq!(
        all_total_cpu(&history),
        [vec![point(0, cpu(20.0))], points_of(&samples)].concat()
    );
    assert_eq!(
        history.processes_at(at(0)).unwrap(),
        vec![own_process(100, 50.0, 1e9)]
    );
}

/// The History file as another program sees it: only what is written.
struct File(rusqlite::Connection);

impl File {
    fn open(folder: &TempFolder) -> Self {
        Self(rusqlite::Connection::open(folder.history_file()).unwrap())
    }

    /// A number that changes with each write to the file.
    fn version(&self) -> i64 {
        self.number("PRAGMA data_version")
    }

    fn number(&self, sql: &str) -> i64 {
        self.0.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// The times of the Samples in the file, in seconds after [`START`].
    fn samples(&self) -> Vec<u64> {
        let mut statement = self
            .0
            .prepare("SELECT timestamp FROM samples ORDER BY timestamp")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(|millis: rusqlite::Result<i64>| millis.unwrap() as u64 / 1000 - START)
            .collect()
    }
    /// The start of each saved minute, in seconds after [`START`], and its
    /// average of total CPU load.
    fn minutes(&self) -> Vec<(u64, f64)> {
        let mut statement = self
            .0
            .prepare("SELECT minute, total_cpu FROM minutes ORDER BY minute")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .map(|(minute, load)| (minute as u64 / 1000 - START, load))
            .collect()
    }
}

/// Makes every write of a Sample to the file fail.
const FAIL_WRITES: &str = "CREATE TRIGGER fail BEFORE INSERT ON samples
    BEGIN SELECT RAISE(ABORT, 'the disk is full'); END";

/// A Sample at each of `seconds`, its CPU load the same number.
fn samples_at(seconds: impl IntoIterator<Item = u64>) -> Vec<Sample> {
    seconds
        .into_iter()
        .map(|seconds| sample(seconds, cpu(seconds as f64), vec![]))
        .collect()
}

/// What [`all_total_cpu`] gives for [`samples_at`] the same `seconds`.
fn points_at(seconds: impl IntoIterator<Item = u64>) -> Vec<Point> {
    seconds
        .into_iter()
        .map(|seconds| point(seconds, cpu(seconds as f64)))
        .collect()
}

/// Takes a Sample at each of `seconds` and gives the times of those that
/// made a write to the file.
fn writes(test: &str, seconds: impl IntoIterator<Item = u64> + Clone) -> Vec<u64> {
    let folder = TempFolder::new(test);
    let mut monitor = Monitor::with_history(
        FakePlatform::new(samples_at(seconds.clone())),
        folder.open(HISTORY_SIZE_CAP),
    );
    let file = File::open(&folder);
    let mut version = file.version();
    let mut writes = Vec::new();
    for seconds in seconds {
        monitor.take_sample();
        assert_eq!(monitor.history_error(), None);
        if file.version() != version {
            version = file.version();
            writes.push(seconds);
        }
    }
    writes
}

#[test]
fn samples_go_to_the_file_in_one_write_every_10_seconds() {
    let every_10_seconds = vec![0, 10, 20, 30, 40, 50, 60, 70];
    // The minute that ends at 60 s goes into the write of that moment.
    assert_eq!(writes("writes-1s", 0..75), every_10_seconds);
    assert_eq!(writes("writes-5s", (0..75).step_by(5)), every_10_seconds);
    // The first Sample after a sleep does not wait, nor does the first one
    // after the clock went back.
    assert_eq!(
        writes("writes-jumps", [100, 101, 102, 5000, 5001, 200, 201]),
        vec![100, 5000, 200]
    );
}

#[test]
fn a_past_range_holds_the_waiting_samples_once() {
    let folder = TempFolder::new("waiting");
    let mut monitor = Monitor::with_history(
        FakePlatform::new(samples_at(0..=25)),
        folder.open(HISTORY_SIZE_CAP),
    );
    let file = File::open(&folder);

    for newest in 0..=25 {
        monitor.take_sample();
        assert_eq!(all_total_cpu(&history(&monitor)), points_at(0..=newest));
    }

    assert_eq!(file.samples(), (0..=20).collect::<Vec<_>>());
    // Each point of the chart averages 10 Samples; the last one holds a
    // written Sample and 5 waiting ones.
    let chart = monitor.total_cpu(TimeRange::OneHour).unwrap();
    assert_eq!(
        chart[RANGE_POINTS - 3..],
        [
            point(0, cpu(4.5)),
            point(10, cpu(14.5)),
            point(20, cpu(22.5))
        ]
    );
}

/// Everything a past range shows, as `reader` sees it.
fn past(reader: &HistoryReader) -> (Vec<Point>, SavedOverview, Vec<Point>, Vec<Process>) {
    (
        reader.range_total_cpu(TimeRange::OneHour).unwrap(),
        reader.overview(TimeRange::OneHour).unwrap(),
        all_total_cpu(reader),
        reader.processes_at(at(0)).unwrap(),
    )
}

#[test]
fn a_read_sees_each_sample_once_and_none_recorded_since_it_started() {
    let folder = TempFolder::new("reader");
    let last = 2 * MINUTE + 15;
    let samples: Vec<Sample> = (0..=last)
        .map(|seconds| sample(seconds, cpu(seconds as f64), vec![own_process(7, 1.0, 1e9)]))
        .collect();
    let monitor = SharedMonitor::new(Monitor::with_history(
        FakePlatform::new(samples),
        folder.open(HISTORY_SIZE_CAP),
    ));

    // A read starts after each Sample, and reads only after the last one, so
    // they span writes, waiting Samples and the end of a minute.
    let mut reads = Vec::new();
    for _ in 0..=last {
        monitor.take_sample();
        reads.push(monitor.history_reader().unwrap());
    }

    assert_eq!(monitor.lock().history_error(), None);
    for (newest, reader) in (0..=last).zip(&reads) {
        let (chart, overview, samples, processes) = past(reader);
        assert_eq!(samples, points_at(0..=newest));
        // "Now" is the newest Sample, also at the end of the 1 hour chart.
        assert_eq!(chart.last().unwrap().timestamp, at(newest - newest % 10));
        // The minute in progress has no saved Processes yet, and counts once.
        assert_eq!(processes.is_empty(), newest < MINUTE);
        let averages: Vec<f64> = (0..=newest / MINUTE)
            .map(|minute| {
                let first = minute * MINUTE;
                let last = newest.min(first + MINUTE - 1);
                (first + last) as f64 / 2.0
            })
            .collect();
        let average = averages.iter().sum::<f64>() / averages.len() as f64;
        assert_eq!(overview.tiles[0][0].value, cpu(average), "at {newest} s");
    }
}

#[test]
fn data_deleted_during_a_read_stays_in_it() {
    let folder = TempFolder::new("reader-deletion");
    let processes = || (1..=40).map(|pid| own_process(pid, 1.0, 1e9)).collect();
    let mut samples: Vec<Sample> = (0..60)
        .map(|minute| sample(minute * MINUTE, cpu(minute as f64), processes()))
        .collect();
    // So much later that the last write deletes every minute above.
    let hour = hour_before(40 * DAY);
    samples.extend(hour.clone());
    samples.push(sample(40 * DAY, cpu(5.0), vec![]));
    // The size cap holds only some of those minutes.
    let mut monitor = Monitor::with_history(FakePlatform::new(samples), folder.open(150_000));
    for _ in 0..30 {
        monitor.take_sample();
    }
    let during = history(&monitor);
    let before = past(&during);
    let oldest = |reader| all_total_cpu(reader)[0].timestamp;
    let oldest_before = oldest(&during);

    for _ in 30..60 {
        monitor.take_sample();
    }
    assert!(
        oldest(&history(&monitor)) > oldest_before,
        "nothing was trimmed"
    );
    for _ in 0..=hour.len() {
        monitor.take_sample();
        assert_eq!(monitor.history_error(), None);
    }

    assert_eq!(
        all_total_cpu(&history(&monitor)),
        [points_of(&hour), vec![point(40 * DAY, cpu(5.0))]].concat()
    );
    assert_eq!(past(&during), before);
}

#[test]
fn quit_during_a_read_saves_everything() {
    let folder = TempFolder::new("reader-quit");
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples_at(0..=65));
    let during = history(&monitor);

    quit(monitor);

    assert_eq!(all_total_cpu(&during), points_at(0..=65));
    drop(during);
    let reopened = folder.open(HISTORY_SIZE_CAP);
    assert_eq!(
        all_total_cpu(&reopened.reader().unwrap()),
        points_at(0..=65)
    );
}

#[test]
fn a_minute_saved_at_quit_and_in_progress_again_counts_once() {
    let folder = TempFolder::new("reader-restart");
    quit(record(folder.open(HISTORY_SIZE_CAP), samples_at(0..=5)));

    // ChiBeChi starts again in the same minute.
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples_at(6..=9));

    let overview = monitor.saved_overview(TimeRange::OneHour).unwrap();
    assert_eq!(overview.tiles[0][0].value, cpu(4.5));
    let chart = monitor.total_cpu(TimeRange::TwentyFourHours).unwrap();
    assert_eq!(chart.last().unwrap().value, cpu(4.5));
}

/// Records each of `runs` with a ChiBeChi of its own, which quits before the
/// next one starts. The last one still runs.
fn record_runs(folder: &TempFolder, runs: Vec<Vec<Sample>>) -> Monitor<FakePlatform> {
    let mut running = None;
    for samples in runs {
        if let Some(monitor) = running.take() {
            quit(monitor);
        }
        running = Some(record(folder.open(HISTORY_SIZE_CAP), samples));
    }
    running.unwrap()
}

/// The first Sample of the minute after [`START`]'s. It ends that minute and
/// has no value itself, so a range shows that minute alone.
fn next_minute() -> Sample {
    sample(MINUTE, Value::default(), vec![])
}

#[test]
fn a_minute_with_a_restart_in_it_averages_all_its_samples() {
    let folder = TempFolder::new("restart-average");
    let at_load = |seconds, load, gpu| {
        mac_sample(seconds, |sample| {
            sample.cpu.total_load_percent = cpu(load);
            sample.gpu.load_percent = gpu;
            sample.disk.read_bytes_per_second = Value::Unavailable(Unavailable::NotReported);
        })
    };
    let no_gpu = || Value::Unavailable(Unavailable::NotReported);
    let monitor = record_runs(
        &folder,
        vec![
            vec![
                at_load(0, 10.0, Value::Available(40.0)),
                at_load(1, 10.0, no_gpu()),
                at_load(2, 10.0, no_gpu()),
            ],
            vec![at_load(30, 90.0, Value::Available(80.0)), next_minute()],
        ],
    );

    let tiles = saved_tiles(&monitor, TimeRange::OneHour);
    // Three Samples of 10% and one of 90%.
    assert_eq!(tiles[0], ("Total CPU load", cpu(30.0)));
    // One read before the restart and one after it: an unavailable value
    // counts for nothing.
    assert_eq!(tiles[3], ("GPU load", Value::Available(60.0)));
    assert_eq!(tiles[4].0, "Disk read speed");
    assert_eq!(tiles[4].1.available(), None);
}

/// A minute of Samples in which every saved metric and 60 Processes change
/// all the time. Processes start and end, change places in the top 20, and
/// one PID goes to another Process.
fn eventful_minute() -> Vec<Sample> {
    (0..MINUTE)
        .map(|seconds| {
            // Whole numbers, so that sums have no rounding to compare.
            let value = |step: u64| Value::Available((seconds * step % 97) as f64);
            mac_sample(seconds, |sample| {
                sample.cpu.total_load_percent = value(7);
                sample.memory.wired_bytes = value(11);
                sample.memory.pressure = Value::Available(if seconds < 20 {
                    MemoryPressure::Normal
                } else {
                    MemoryPressure::Warning
                });
                sample.gpu.load_percent = if seconds % 3 == 0 {
                    value(13)
                } else {
                    Value::Unavailable(Unavailable::NotReported)
                };
                sample.disk.write_bytes_per_second = value(17);
                sample.sensors.chip_temperature = value(19);
                sample.sensors.slow_read_at = Some(at(seconds - seconds % 5));
                let processes = (1..=60).filter(|pid| (seconds + u64::from(*pid)) % 50 > 9);
                sample.processes = Value::Available(
                    processes
                        .map(|pid| {
                            let used = |step: u64| (seconds * step * u64::from(pid) % 101) as f64;
                            let mut process = own_process(pid, used(3), used(5));
                            let reused = pid % 10 == 0 && seconds >= 25;
                            process.pid_version = Value::Available(if reused { 2 } else { 1 });
                            if reused {
                                process.name = format!("new-{pid}");
                            }
                            process
                        })
                        .chain([protected_process(1000)])
                        .collect(),
                );
            })
        })
        .collect()
}

#[test]
fn restarts_in_a_minute_change_nothing_that_is_saved_of_it() {
    let saved = |test: &str, quits_at: &[usize]| {
        let folder = TempFolder::new(test);
        let mut runs = Vec::new();
        let mut samples = eventful_minute();
        for &quit_at in quits_at.iter().rev() {
            runs.insert(0, samples.split_off(quit_at));
        }
        runs.insert(0, samples);
        runs.last_mut().unwrap().push(next_minute());
        let monitor = record_runs(&folder, runs);
        (
            saved_tiles(&monitor, TimeRange::OneHour)
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect::<Vec<_>>(),
            monitor.processes_at(at(0)).unwrap(),
        )
    };
    let (tiles, processes) = saved("no-restart", &[]);
    assert!(processes.len() > 20, "{}", processes.len());

    for (test, quits_at) in [
        ("one-restart", &[30][..]),
        ("early-restart", &[1]),
        ("late-restart", &[59]),
        ("many-restarts", &[3, 20, 21, 40, 55]),
    ] {
        let (tiles_after, processes_after) = saved(test, quits_at);
        assert_eq!(tiles_after, tiles, "{test}");
        assert_eq!(processes_after, processes, "{test}");
    }
}

#[test]
fn a_minute_with_a_restart_in_it_keeps_the_top_processes_of_the_whole_minute() {
    let folder = TempFolder::new("restart-processes");
    // 20 Processes that use more than the ones below, for the whole minute.
    let steady = || (1..=20).map(|pid| own_process(pid, 50.0, 5e9));
    let with = |others: Vec<Process>| steady().chain(others).collect::<Vec<_>>();
    let version = |process: Process, version: u32| Process {
        pid_version: Value::Available(version),
        ..process
    };
    let named = |process: Process, name: &str| Process {
        name: name.into(),
        ..process
    };
    let before = with(vec![
        // Not in the top 20 before the restart, in it after.
        version(own_process(100, 0.0, 1e6), 1),
        // The other way round: not in the top 20 of the whole minute.
        version(own_process(101, 90.0, 1e6), 1),
        // Its PID goes to another Process.
        named(version(own_process(102, 90.0, 9e9), 1), "ended"),
        // Only before the restart.
        own_process(103, 70.0, 1e6),
    ]);
    let after = with(vec![
        version(own_process(100, 120.0, 1e6), 1),
        version(own_process(101, 0.0, 1e6), 1),
        named(version(own_process(102, 60.0, 6e9), 2), "started"),
        // Only after the restart.
        own_process(104, 80.0, 1e6),
    ]);
    let monitor = record_runs(
        &folder,
        vec![
            vec![sample(0, cpu(10.0), before)],
            vec![sample(30, cpu(10.0), after), next_minute()],
        ],
    );

    let saved = monitor.processes_at(at(0)).unwrap();

    let others: Vec<Process> = saved
        .into_iter()
        .filter(|process| process.pid > 20)
        .collect();
    assert_eq!(
        others,
        vec![
            own_process(100, 60.0, 1e6),
            named(own_process(102, 60.0, 6e9), "started"),
            own_process(103, 70.0, 1e6),
            own_process(104, 80.0, 1e6),
        ]
    );
}

#[test]
fn a_restart_in_a_later_minute_leaves_the_minute_saved_at_quit_as_it_is() {
    let folder = TempFolder::new("restart-later");
    // High memory pressure, which is a Finding once it lasts 30 seconds.
    let samples = |seconds: std::ops::Range<u64>, load: f64| -> Vec<Sample> {
        seconds
            .map(|seconds| {
                mac_sample(seconds, |sample| {
                    sample.cpu.total_load_percent = cpu(load);
                    sample.memory.pressure = Value::Available(MemoryPressure::Warning);
                    sample.processes = Value::Available(vec![own_process(100, load, 1e9)]);
                })
            })
            .collect()
    };
    let monitor = record_runs(
        &folder,
        vec![
            samples(0..40, 10.0),
            samples(3 * MINUTE..4 * MINUTE + 1, 70.0),
        ],
    );

    let file = File::open(&folder);
    assert_eq!(file.number("SELECT count(*) FROM minutes"), 2);
    assert_eq!(
        monitor.processes_at(at(0)).unwrap(),
        vec![own_process(100, 10.0, 1e9)]
    );
    // Quit saves no Finding, and those of a later minute are not of this one.
    let first = START * 1000;
    assert_eq!(
        file.number(&format!(
            "SELECT count(*) FROM minutes
             WHERE minute = {first} AND total_cpu = 10.0 AND finding_title IS NULL"
        )),
        1
    );
    let finding = monitor.saved_overview(TimeRange::OneHour).unwrap().finding;
    assert_eq!(finding.unwrap().last, at(3 * MINUTE));
}

#[test]
fn a_minute_with_a_restart_in_it_gets_its_finding_when_it_ends() {
    let folder = TempFolder::new("restart-finding");
    let samples = |seconds: std::ops::Range<u64>| -> Vec<Sample> {
        seconds
            .map(|seconds| {
                mac_sample(seconds, |sample| {
                    sample.memory.pressure = Value::Available(MemoryPressure::Warning);
                })
            })
            .collect()
    };
    let monitor = record_runs(&folder, vec![samples(0..10), samples(12..MINUTE + 1)]);

    let finding = monitor.saved_overview(TimeRange::OneHour).unwrap().finding;
    let finding = finding.expect("the minute ended with a Finding");
    assert_eq!((finding.minutes, finding.last), (1, at(0)));
}

#[test]
fn a_crash_after_a_restart_keeps_what_quit_saved_of_the_minute() {
    let folder = TempFolder::new("restart-crash");
    let at_load = |seconds, load| sample(seconds, cpu(load), vec![own_process(7, load, 1e9)]);
    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        vec![at_load(0, 10.0), at_load(1, 10.0)],
    ));
    // This one crashes, so nothing saves the averages with its Samples.
    drop(record(
        folder.open(HISTORY_SIZE_CAP),
        vec![at_load(10, 50.0)],
    ));

    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![at_load(20, 40.0), next_minute()],
    );

    assert_eq!(
        saved_tiles(&monitor, TimeRange::OneHour)[0],
        ("Total CPU load", cpu(20.0))
    );
    assert_eq!(
        monitor.processes_at(at(0)).unwrap(),
        vec![own_process(7, 20.0, 1e9)]
    );
}

#[test]
fn a_clock_set_back_before_a_restart_loses_no_minute_saved_at_quit() {
    let at_load = |seconds, load| sample(seconds, cpu(load), vec![]);
    let last = 2 * MINUTE;

    // Back to an earlier second of the same minute.
    let folder = TempFolder::new("restart-clock-minute");
    let _monitor = record_runs(
        &folder,
        vec![
            vec![at_load(last + 30, 10.0), at_load(last + 40, 10.0)],
            vec![at_load(last + 20, 40.0), at_load(last + MINUTE, 5.0)],
        ],
    );
    assert_eq!(File::open(&folder).minutes(), vec![(last, 20.0)]);

    // Back to an earlier minute.
    let folder = TempFolder::new("restart-clock-earlier");
    let _monitor = record_runs(
        &folder,
        vec![
            vec![at_load(last + 30, 10.0), at_load(last + 40, 10.0)],
            vec![at_load(0, 40.0), at_load(MINUTE, 50.0)],
        ],
    );
    assert_eq!(File::open(&folder).minutes(), vec![(0, 40.0), (last, 10.0)]);
}

/// A Sample in which total CPU load and the one Process both use `load`.
fn at_load(seconds: u64, load: f64) -> Sample {
    sample(seconds, cpu(load), vec![own_process(7, load, 1e9)])
}

/// What History saved of the minute that starts at `seconds` for the Process
/// of [`at_load`].
fn saved_load(monitor: &Monitor<FakePlatform>, seconds: u64) -> Vec<Process> {
    monitor.processes_at(at(seconds)).unwrap()
}

#[test]
fn a_clock_that_goes_back_over_the_start_of_a_minute_changes_neither_minute() {
    let folder = TempFolder::new("clock-correction");
    let mut samples: Vec<Sample> = (0..MINUTE).map(|seconds| at_load(seconds, 10.0)).collect();
    samples.extend([
        // The next minute starts, then the clock goes back one second.
        at_load(MINUTE, 80.0),
        at_load(MINUTE - 1, 90.0),
        at_load(MINUTE + 1, 20.0),
        at_load(MINUTE + 2, 20.0),
        at_load(2 * MINUTE, 5.0),
    ]);

    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    // The second minute has its first Sample too.
    assert_eq!(
        File::open(&folder).minutes(),
        vec![(0, 10.0), (MINUTE, 40.0)]
    );
    assert_eq!(saved_load(&monitor, 0), vec![own_process(7, 10.0, 1e9)]);
    assert_eq!(
        saved_load(&monitor, MINUTE),
        vec![own_process(7, 40.0, 1e9)]
    );
}

#[test]
fn a_clock_that_goes_back_into_a_minute_never_recorded_keeps_both_minutes_whole() {
    let folder = TempFolder::new("clock-correction-first");
    // The first Sample after a start or a wake, then the clock goes back.
    let samples = vec![
        at_load(MINUTE, 80.0),
        at_load(MINUTE - 1, 90.0),
        at_load(MINUTE + 1, 20.0),
        at_load(MINUTE + 2, 20.0),
        at_load(2 * MINUTE, 5.0),
    ];

    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    assert_eq!(
        File::open(&folder).minutes(),
        vec![(0, 90.0), (MINUTE, 40.0)]
    );
    assert_eq!(
        saved_load(&monitor, MINUTE),
        vec![own_process(7, 40.0, 1e9)]
    );
}

#[test]
fn a_clock_set_back_an_hour_keeps_the_saved_minutes_and_fills_the_others() {
    let folder = TempFolder::new("clock-hour");
    let hour = 60 * MINUTE;
    let every_half_minute = |from: u64, to: u64, load: f64| {
        (from..to)
            .step_by(30)
            .map(move |seconds| at_load(seconds, load))
    };
    // ChiBeChi did not run from minute 20 to minute 30. The clock goes back
    // to minute 10 in the first half of the minute after the hour.
    let samples = every_half_minute(0, 20 * MINUTE, 10.0)
        .chain(every_half_minute(30 * MINUTE, hour + 30, 10.0))
        .chain(every_half_minute(10 * MINUTE, hour, 90.0))
        .chain(every_half_minute(hour + 30, hour + 2 * MINUTE, 30.0))
        .chain([at_load(hour + 2 * MINUTE, 5.0)]);

    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples.collect());

    let expected: Vec<(u64, f64)> = (0..=61)
        .map(|minute| {
            let load = match minute {
                20..30 => 90.0,
                60 => 20.0,
                61 => 30.0,
                _ => 10.0,
            };
            (minute * MINUTE, load)
        })
        .collect();
    assert_eq!(File::open(&folder).minutes(), expected);
    for (minute, load) in expected {
        assert_eq!(
            saved_load(&monitor, minute),
            vec![own_process(7, load, 1e9)]
        );
    }
}

#[test]
fn a_clock_set_back_two_days_deletes_nothing() {
    let folder = TempFolder::new("clock-days");
    let mut samples = vec![at_load(0, 10.0), at_load(MINUTE, 10.0)];
    samples.extend((0..5).map(|minute| at_load(2 * DAY + minute * MINUTE, 10.0)));
    let file = |folder: &TempFolder| {
        let file = File::open(folder);
        (file.minutes(), file.samples())
    };
    quit(record(folder.open(HISTORY_SIZE_CAP), samples));
    let (minutes, samples) = file(&folder);

    // Through the two saved minutes and one more.
    let again = [0, MINUTE, 2 * MINUTE, 3 * MINUTE].map(|seconds| at_load(seconds + 1, 90.0));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), again.to_vec());

    let (minutes_after, samples_after) = file(&folder);
    assert!(minutes.iter().all(|minute| minutes_after.contains(minute)));
    assert!(samples.iter().all(|sample| samples_after.contains(sample)));
    assert!(minutes_after.contains(&(2 * MINUTE, 90.0)));
    // The past ranges end at the clock's new time.
    let chart = monitor.total_cpu(TimeRange::OneHour).unwrap();
    assert_eq!(chart.last().unwrap().timestamp, at(3 * MINUTE));
}

#[test]
fn a_past_range_counts_each_minute_once_while_the_clock_is_behind() {
    let folder = TempFolder::new("clock-range");
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            at_load(0, 10.0),
            at_load(MINUTE, 40.0),
            at_load(2 * MINUTE, 70.0),
            // In a saved minute again: it shows what was saved of it, and the
            // minute after "now" is not in the range.
            at_load(MINUTE + 1, 90.0),
        ],
    );

    let average = |monitor: &Monitor<FakePlatform>| {
        monitor.saved_overview(TimeRange::OneHour).unwrap().tiles[0][0]
            .value
            .clone()
    };
    assert_eq!(average(&monitor), cpu(25.0));
}

#[test]
fn a_restart_while_the_clock_is_behind_goes_on_with_the_minute_it_left() {
    let folder = TempFolder::new("clock-restart");
    let monitor = record_runs(
        &folder,
        vec![
            vec![
                at_load(0, 10.0),
                at_load(MINUTE, 80.0),
                // Quit in a saved minute, before the clock is back.
                at_load(MINUTE - 1, 90.0),
            ],
            vec![at_load(MINUTE - 1, 90.0), at_load(MINUTE + 1, 20.0)],
            // Quit in the minute in progress, and the clock goes back before
            // the restart.
            vec![
                at_load(MINUTE - 1, 90.0),
                at_load(MINUTE + 2, 20.0),
                at_load(2 * MINUTE, 5.0),
            ],
        ],
    );

    assert_eq!(
        File::open(&folder).minutes(),
        vec![(0, 10.0), (MINUTE, 40.0)]
    );
    assert_eq!(saved_load(&monitor, 0), vec![own_process(7, 10.0, 1e9)]);
    assert_eq!(
        saved_load(&monitor, MINUTE),
        vec![own_process(7, 40.0, 1e9)]
    );
}

#[test]
fn a_minute_saved_in_part_that_ended_keeps_that_part() {
    let folder = TempFolder::new("clock-part");
    // Quit in the first minute, a start in the third, then the clock goes
    // back into the first.
    let _monitor = record_runs(
        &folder,
        vec![
            vec![at_load(0, 10.0), at_load(1, 10.0)],
            vec![
                at_load(2 * MINUTE, 20.0),
                at_load(3 * MINUTE, 20.0),
                at_load(30, 90.0),
                at_load(4 * MINUTE, 20.0),
            ],
        ],
    );

    assert_eq!(
        File::open(&folder).minutes(),
        vec![(0, 10.0), (2 * MINUTE, 20.0), (3 * MINUTE, 20.0)]
    );
}

#[test]
fn a_minute_saved_with_no_value_takes_the_values_of_its_second_time() {
    let folder = TempFolder::new("clock-unavailable");
    let _monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, Value::Unavailable(Unavailable::NotReported), vec![]),
            at_load(MINUTE, 20.0),
            at_load(1, 30.0),
            at_load(MINUTE + 1, 20.0),
            at_load(2 * MINUTE, 20.0),
        ],
    );

    assert_eq!(
        File::open(&folder).minutes(),
        vec![(0, 30.0), (MINUTE, 20.0)]
    );
}

#[test]
fn a_clock_that_was_ahead_and_is_set_right_records_from_then_on() {
    let folder = TempFolder::new("clock-ahead");
    let ahead = 20 * DAY;
    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            at_load(ahead, 10.0),
            at_load(ahead + MINUTE, 10.0),
            at_load(0, 30.0),
            at_load(MINUTE, 40.0),
            at_load(2 * MINUTE, 50.0),
        ],
    ));

    // Quit saves the minute the clock left too.
    assert_eq!(
        File::open(&folder).minutes(),
        vec![
            (0, 30.0),
            (MINUTE, 40.0),
            (2 * MINUTE, 50.0),
            (ahead, 10.0),
            (ahead + MINUTE, 10.0),
        ]
    );
}

/// One Sample in each of `minutes` minutes from `from` on, 15 seconds into
/// it, so that it cannot be taken for the minute's average.
fn each_minute(from: u64, minutes: u64) -> Vec<Sample> {
    (0..minutes)
        .map(|minute| at_load(from + minute * MINUTE + 15, 10.0))
        .collect()
}

/// Records two hours up to day 20, then `wrong` from a clock that is ahead,
/// then a few minutes at the right time. Checks that everything from before
/// is still there, both in one run and with a restart at each change of the
/// clock. An older minute has only its average left.
fn assert_a_clock_ahead_deletes_nothing(test: &str, wrong: Vec<Sample>) {
    let now = 20 * DAY;
    let first = now - 120 * MINUTE;
    let mut before = vec![at_load(0, 10.0)];
    before.extend(each_minute(first, 120));
    let runs = vec![before, wrong, each_minute(now, 3)];

    for (name, runs) in [("run", vec![runs.concat()]), ("restarts", runs)] {
        let folder = TempFolder::new(&format!("{test}-{name}"));
        let monitor = record_runs(&folder, runs);

        let starts: Vec<u64> = [0]
            .into_iter()
            .chain((first..now).step_by(MINUTE as usize))
            .collect();
        let mut minutes = File::open(&folder).minutes();
        minutes.retain(|(minute, _)| *minute < now);
        let averages: Vec<(u64, f64)> = starts.iter().map(|&start| (start, 10.0)).collect();
        assert_eq!(minutes, averages, "{test}, {name}");
        for &start in &starts {
            assert_eq!(
                saved_load(&monitor, start),
                vec![own_process(7, 10.0, 1e9)],
                "{test}, {name}, minute {start}"
            );
        }
        // Every Sample of the last two hours, and each minute once.
        let mut points = vec![point(0, cpu(10.0))];
        points.extend(starts[1..].iter().map(|start| point(start + 15, cpu(10.0))));
        assert_eq!(
            history(&monitor).total_cpu(at(0), at(now - 1)).unwrap(),
            points,
            "{test}, {name}"
        );
    }
}

#[test]
fn a_clock_far_ahead_for_less_than_an_hour_deletes_nothing() {
    for days in [2, 40] {
        let ahead = (20 + days) * DAY;
        for minutes in [1, 5, 59] {
            assert_a_clock_ahead_deletes_nothing(
                &format!("clock-{days}-days-{minutes}"),
                each_minute(ahead, minutes),
            );
        }
    }
}

#[test]
fn a_clock_far_ahead_twice_deletes_nothing() {
    let mut wrong = each_minute(60 * DAY, 5);
    wrong.extend(each_minute(20 * DAY, 1));
    wrong.extend(each_minute(61 * DAY, 5));

    assert_a_clock_ahead_deletes_nothing("clock-twice", wrong);
}

#[test]
fn a_clock_far_ahead_deletes_nothing_of_a_history_shorter_than_an_hour() {
    let folder = TempFolder::new("clock-new-file");
    let runs = vec![
        each_minute(0, 5),
        each_minute(40 * DAY, 5),
        each_minute(5 * MINUTE, 3),
    ];
    let monitor = record_runs(&folder, runs);

    let points: Vec<Point> = (0..8)
        .map(|minute| point(minute * MINUTE + 15, cpu(10.0)))
        .collect();
    let recorded = history(&monitor).total_cpu(at(0), at(DAY)).unwrap();
    assert_eq!(recorded, points);
}

#[test]
fn an_hour_recorded_far_ahead_does_not_make_a_later_jump_count_at_once() {
    let folder = TempFolder::new("clock-ahead-first");
    let runs = vec![
        each_minute(40 * DAY, 70),
        each_minute(0, 5),
        each_minute(2 * DAY, 2),
        each_minute(5 * MINUTE, 1),
    ];
    let monitor = record_runs(&folder, runs);

    let points: Vec<Point> = (0..6)
        .map(|minute| point(minute * MINUTE + 15, cpu(10.0)))
        .collect();
    let recorded = history(&monitor).total_cpu(at(0), at(DAY)).unwrap();
    assert_eq!(recorded, points);
}

#[test]
fn after_a_month_without_chibechi_the_old_data_goes_once_an_hour_is_recorded() {
    let folder = TempFolder::new("month-off");
    let back = 40 * DAY;
    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        each_minute(0, 2 * 60),
    ));
    let after = each_minute(back, 61);
    let mut monitor =
        Monitor::with_history(FakePlatform::new(after), folder.open(HISTORY_SIZE_CAP));
    let file = File::open(&folder);
    let old = |table: &str, time: &str| {
        let back = (START + back) * 1000;
        file.number(&format!(
            "SELECT count(*) FROM {table} WHERE {time} < {back}"
        ))
    };
    let all_old = || {
        [
            old("samples", "timestamp"),
            old("minutes", "minute"),
            old("minute_processes", "minute"),
        ]
    };

    // The 60th minute is saved when the Sample after it comes.
    for _ in 0..60 {
        monitor.take_sample();
        assert_eq!(all_old(), [120, 120, 120]);
    }
    monitor.take_sample();

    assert_eq!(monitor.history_error(), None);
    assert_eq!(all_old(), [0, 0, 0]);
}

#[test]
fn while_chibechi_records_all_the_time_the_ages_are_24_hours_and_30_days() {
    let folder = TempFolder::new("ages");
    let day_30 = 30 * DAY;
    // The hour before day 30 is there when the first minutes get too old.
    let hours = |from: u64, hours: u64| {
        (0..hours * 60).map(move |minute| at_load(from + minute * MINUTE, 10.0))
    };
    let samples = hours(0, 25).chain(hours(day_30 - 60 * MINUTE, 2)).collect();
    let mut monitor =
        Monitor::with_history(FakePlatform::new(samples), folder.open(HISTORY_SIZE_CAP));
    let file = File::open(&folder);
    let oldest = |sql: &str| file.number(sql) as u64 / 1000 - START;

    for minute in 0..25 * 60_u64 {
        monitor.take_sample();
        let kept_from = minute.saturating_sub(24 * 60) * MINUTE;
        assert_eq!(
            oldest("SELECT min(timestamp) FROM samples"),
            kept_from,
            "minute {minute}"
        );
    }
    for minute in 0..120_u64 {
        monitor.take_sample();
        let kept_from = minute.saturating_sub(60) * MINUTE;
        for table in ["minutes", "minute_processes"] {
            assert_eq!(
                oldest(&format!("SELECT min(minute) FROM {table}")),
                kept_from,
                "minute {minute}, {table}"
            );
        }
    }
    assert_eq!(monitor.history_error(), None);
}

#[test]
fn history_stays_under_its_size_cap_while_the_clock_is_far_ahead_and_after() {
    let folder = TempFolder::new("clock-size-cap");
    let size_cap = 200_000;
    let full = |from: u64, minutes: u64| {
        (0..minutes).map(move |minute| sample(from + minute * MINUTE, cpu(10.0), large_processes()))
    };
    // A full file, then five minutes from a clock that is ahead.
    let samples: Vec<Sample> = full(0, 60)
        .chain(full(40 * DAY, 5))
        .chain(full(60 * MINUTE, 5))
        .collect();
    let count = samples.len();
    let mut monitor = Monitor::with_history(FakePlatform::new(samples), folder.open(size_cap));
    let file = File::open(&folder);

    let mut kept = Vec::new();
    for _ in 0..count {
        monitor.take_sample();
        assert_eq!(monitor.history_error(), None);
        let size = file
            .number("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()");
        assert!(size as u64 <= size_cap, "{size} bytes");
        kept.push(file.minutes().len());
    }

    // The cap takes about one old minute for each new one, never all of them.
    assert!(kept[59] < 59, "the file was not full");
    assert!(
        kept[59..].iter().all(|&minutes| minutes + 1 >= kept[59]),
        "{kept:?}"
    );
    let newest: Vec<u64> = file.minutes().iter().map(|(minute, _)| *minute).collect();
    assert!(newest.contains(&(63 * MINUTE)));
}

#[test]
fn a_finding_goes_to_the_minute_it_was_found_in_after_the_clock_went_back() {
    let folder = TempFolder::new("clock-finding");
    let hour = 60 * MINUTE;
    // High memory pressure, which is a Finding once it lasts 30 seconds.
    let pressure = |seconds| {
        mac_sample(seconds, |sample| {
            sample.memory.pressure = Value::Available(MemoryPressure::Warning);
        })
    };
    // The clock leaves a minute after its first Sample, and jumps forward
    // past it at the end of an earlier minute that has a Finding.
    let mut samples = vec![mac_sample(hour, |_| {})];
    samples.extend((0..MINUTE).map(pressure));
    samples.push(pressure(hour + MINUTE));

    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    let with_finding = "SELECT count(*) FROM minutes WHERE finding_title IS NOT NULL";
    let file = File::open(&folder);
    assert_eq!(file.number("SELECT count(*) FROM minutes"), 2);
    assert_eq!(file.number(with_finding), 1);
    let finding = monitor
        .saved_overview(TimeRange::TwentyFourHours)
        .unwrap()
        .finding;
    assert_eq!(finding.unwrap().last, at(0));
}

#[test]
fn a_new_files_first_minute_shows_once_after_a_restart() {
    let folder = TempFolder::new("first-minute-restart");
    // The first Sample ever comes 25 s into its minute.
    let minute = 2 * 60 * MINUTE;
    let before = minute + 25..=minute + 34;
    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        samples_at(before.clone()),
    ));

    let reopened = folder.open(HISTORY_SIZE_CAP);
    assert_eq!(
        all_total_cpu(&reopened.reader().unwrap()),
        points_at(before.clone())
    );

    // ChiBeChi records again in the same minute, so the average in the file
    // is of only some of the minute's Samples.
    let after = minute + 45..=minute + 54;
    let monitor = record(reopened, samples_at(after.clone()));
    assert_eq!(
        all_total_cpu(&history(&monitor)),
        points_at(before.chain(after))
    );
    let load = |seconds: f64| cpu(minute as f64 + seconds);
    assert_eq!(
        monitor.total_cpu(TimeRange::OneHour).unwrap(),
        range_points(
            minute + 50 - (RANGE_POINTS as u64 - 1) * 10,
            10,
            // No point before the first Sample.
            &[
                (RANGE_POINTS - 4, load(27.0)),
                (RANGE_POINTS - 3, load(32.0)),
                (RANGE_POINTS - 2, load(47.0)),
                (RANGE_POINTS - 1, load(52.0)),
            ]
        )
    );
}

#[test]
fn a_new_files_first_minute_shows_once_after_it_ends() {
    let folder = TempFolder::new("first-minute-end");
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples_at(25..=65));

    assert_eq!(all_total_cpu(&history(&monitor)), points_at(25..=65));
}

#[test]
fn averages_end_where_the_samples_left_after_24_hours_begin() {
    let folder = TempFolder::new("border");
    let at_30_percent = |seconds: &[u64]| -> Vec<Sample> {
        seconds
            .iter()
            .map(|&seconds| sample(seconds, cpu(30.0), vec![]))
            .collect()
    };
    let times = |history: &HistoryReader| -> Vec<Timestamp> {
        let points = all_total_cpu(history);
        assert!(points.iter().all(|point| point.value == cpu(30.0)));
        points.iter().map(|point| point.timestamp).collect()
    };
    // Quit and start again in the middle of the third minute.
    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        at_30_percent(&[10, 40, 70, 100, 130, 140]),
    ));
    let hour = hour_before(DAY + 120);
    let samples = [
        at_30_percent(&[160, 170]),
        hour.clone(),
        at_30_percent(&[DAY + 150, DAY + 190]),
    ];
    let mut monitor = Monitor::with_history(
        FakePlatform::new(samples.concat()),
        folder.open(HISTORY_SIZE_CAP),
    );
    let around_the_hour = |before: &[u64], after: &[u64]| -> Vec<Timestamp> {
        let before = before.iter().map(|&seconds| at(seconds));
        let hour = hour.iter().map(|sample| sample.timestamp);
        let after = after.iter().map(|&seconds| at(seconds));
        before.chain(hour).chain(after).collect()
    };

    for _ in 0..2 + hour.len() + 1 {
        monitor.take_sample();
    }
    // Only the first two minutes are past 24 hours.
    assert_eq!(
        times(&history(&monitor)),
        around_the_hour(&[0, 60, 130, 140, 160, 170], &[DAY + 150])
    );
    // A minute later the third minute is too.
    monitor.take_sample();
    assert_eq!(
        times(&history(&monitor)),
        around_the_hour(&[0, 60, 120], &[DAY + 150, DAY + 190])
    );
    assert_eq!(monitor.history_error(), None);
}

#[test]
fn a_history_that_cannot_be_read_says_so() {
    let folder = TempFolder::new("reader-error");
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples_at(0..=5));
    fs::remove_file(folder.history_file()).unwrap();

    let errors = [
        monitor.total_cpu(TimeRange::OneHour).unwrap_err(),
        monitor.saved_overview(TimeRange::OneHour).unwrap_err(),
        monitor.processes_at(at(0)).unwrap_err(),
    ];

    for error in errors {
        assert!(matches!(error, QueryError::History(_)), "{error}");
    }
}

#[test]
fn a_clock_that_goes_back_gives_no_sample_twice_and_keeps_the_order() {
    let folder = TempFolder::new("clock-back");
    let mut samples = samples_at([0, 12, 14, 16]);
    // The clock goes back to a time before the written Sample, then gives
    // the times of a written and of a waiting one again.
    for seconds in [11, 12, 14] {
        samples.push(sample(seconds, cpu(90.0), vec![]));
    }
    let expected = vec![
        point(0, cpu(0.0)),
        point(11, cpu(90.0)),
        point(12, cpu(90.0)),
        point(14, cpu(90.0)),
        point(16, cpu(16.0)),
    ];
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);
    assert_eq!(File::open(&folder).samples(), vec![0, 12]);

    assert_eq!(all_total_cpu(&history(&monitor)), expected);

    quit(monitor);
    assert_eq!(
        all_total_cpu(&folder.open(HISTORY_SIZE_CAP).reader().unwrap()),
        expected
    );
}

#[test]
fn a_crash_loses_only_the_samples_since_the_last_write() {
    let folder = TempFolder::new("crash");
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples_at(0..=19));

    // No Quit, so nothing saves the waiting Samples.
    drop(monitor);

    assert_eq!(
        all_total_cpu(&folder.open(HISTORY_SIZE_CAP).reader().unwrap()),
        points_at(0..=10)
    );
}

#[test]
fn quit_writes_the_waiting_samples_with_the_minute_in_progress() {
    let folder = TempFolder::new("quit-waiting");
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples_at(0..=5));
    let file = File::open(&folder);
    assert_eq!(file.samples(), vec![0]);

    quit(monitor);

    assert_eq!(file.samples(), (0..=5).collect::<Vec<_>>());
    assert_eq!(
        file.number("SELECT count(*) FROM minutes WHERE total_cpu = 2.5"),
        1
    );
}

#[test]
fn the_write_at_the_end_of_a_minute_saves_its_last_samples_and_the_minute_together() {
    let folder = TempFolder::new("minute-end");
    // High memory pressure, which is a Finding once it lasts 30 seconds.
    let samples: Vec<Sample> = (0..=MINUTE)
        .map(|seconds| {
            mac_sample(seconds, |sample| {
                sample.cpu.total_load_percent = cpu(seconds as f64);
                sample.memory.pressure = Value::Available(MemoryPressure::Warning);
                sample.processes = Value::Available(vec![own_process(100, seconds as f64, 1e9)]);
            })
        })
        .collect();
    let mut monitor =
        Monitor::with_history(FakePlatform::new(samples), folder.open(HISTORY_SIZE_CAP));
    let file = File::open(&folder);
    let minutes =
        "SELECT count(*) FROM minutes WHERE total_cpu = 29.5 AND finding_title IS NOT NULL";
    let processes = "SELECT count(*) FROM minute_processes WHERE pid = 100 AND cpu = 29.5";

    for _ in 0..MINUTE {
        monitor.take_sample();
    }
    assert_eq!(file.samples(), (0..=50).collect::<Vec<_>>());
    assert_eq!((file.number(minutes), file.number(processes)), (0, 0));
    monitor.take_sample();

    assert_eq!(monitor.history_error(), None);
    assert_eq!(file.samples(), (0..=60).collect::<Vec<_>>());
    assert_eq!((file.number(minutes), file.number(processes)), (1, 1));
}

#[test]
fn after_a_write_that_failed_the_samples_wait_for_the_next_one() {
    let folder = TempFolder::new("failed-write");
    let mut monitor = Monitor::with_history(
        FakePlatform::new(samples_at(0..=12)),
        folder.open(HISTORY_SIZE_CAP),
    );
    for _ in 0..10 {
        monitor.take_sample();
    }
    let file = File::open(&folder);
    file.0.execute_batch(FAIL_WRITES).unwrap();

    // Each Sample tries again, so the error stays until a write works.
    for newest in [10, 11] {
        monitor.take_sample();
        assert!(monitor.history_error().is_some());
        assert_eq!(all_total_cpu(&history(&monitor)), points_at(0..=newest));
    }
    assert_eq!(file.samples(), vec![0]);

    file.0.execute_batch("DROP TRIGGER fail").unwrap();
    monitor.take_sample();

    assert_eq!(monitor.history_error(), None);
    assert_eq!(file.samples(), (0..=12).collect::<Vec<_>>());
}

#[test]
fn while_every_write_fails_a_sample_waits_for_an_hour_at_most() {
    let folder = TempFolder::new("failing-writes");
    let mut monitor = Monitor::with_history(
        FakePlatform::new(samples_at([0, 1, 2, 60 * MINUTE + 1])),
        folder.open(HISTORY_SIZE_CAP),
    );
    let file = File::open(&folder);
    file.0.execute_batch(FAIL_WRITES).unwrap();

    for _ in 0..4 {
        monitor.take_sample();
        assert!(monitor.history_error().is_some());
    }

    assert_eq!(
        all_total_cpu(&history(&monitor)),
        points_at([1, 2, 60 * MINUTE + 1])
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
fn a_sensor_counts_each_read_once_not_the_samples_that_keep_it() {
    let folder = TempFolder::new("slow-sensors");
    let sensors = |seconds: u64, read_at: Option<u64>, temperature: f64| Sample {
        sensors: Sensors {
            chip_temperature: Value::Available(temperature),
            slow_read_at: read_at.map(at),
            ..Sensors::default()
        },
        ..sample(seconds, cpu(10.0), vec![])
    };
    // Read at 0 s, kept by the Samples at 1 to 4 s, read again at 5 s. At
    // 6 s the Sensors page is open, so that Sample reads them too.
    let mut samples: Vec<Sample> = (0..5)
        .map(|seconds| sensors(seconds, Some(0), 40.0))
        .collect();
    samples.push(sensors(5, Some(5), 50.0));
    samples.push(sensors(6, None, 60.0));
    samples.push(sample(MINUTE, cpu(10.0), vec![]));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    let tiles = monitor
        .saved_overview(TimeRange::OneHour)
        .unwrap()
        .tiles
        .into_iter()
        .flatten();
    let chip: Vec<Value<f64>> = tiles
        .filter(|shown| *shown.metric == *Sensor::ChipTemperature.metric())
        .map(|shown| shown.value)
        .collect();
    assert_eq!(chip, vec![Value::Available(50.0)]);
}

#[test]
fn one_minute_averages_are_deleted_after_30_days() {
    let folder = TempFolder::new("expiry");
    let later = 30 * DAY + 2 * MINUTE;
    let hour = hour_before(later);
    let mut samples = vec![
        sample(0, cpu(10.0), vec![own_process(100, 50.0, 1e9)]),
        sample(MINUTE, cpu(20.0), vec![own_process(100, 50.0, 1e9)]),
        sample(29 * DAY, cpu(30.0), vec![own_process(100, 50.0, 1e9)]),
    ];
    samples.extend(hour.clone());
    samples.push(sample(later, cpu(40.0), vec![own_process(100, 50.0, 1e9)]));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);
    let history = history(&monitor);

    assert_eq!(
        all_total_cpu(&history),
        [
            vec![point(29 * DAY, cpu(30.0))],
            points_of(&hour),
            vec![point(later, cpu(40.0))],
        ]
        .concat()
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
    let hour = hour_before(later);
    let mut samples = vec![
        sample(0, failed(), vec![]),
        sample(30, failed(), vec![]),
        sample(MINUTE, cpu(10.0), vec![]),
    ];
    samples.extend(hour.clone());
    samples.push(sample(later, failed(), vec![]));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    assert_eq!(
        all_total_cpu(&history(&monitor)),
        [
            vec![point(0, failed()), point(MINUTE, cpu(10.0))],
            points_of(&hour),
            vec![point(later, failed())],
        ]
        .concat()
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

/// Processes with paths so long that a minute's top Processes take about
/// 10 KB, so 60 minutes do not fit in the size cap of a test.
fn large_processes() -> Vec<Process> {
    (1..=40)
        .map(|pid| {
            let mut process = own_process(pid, f64::from(pid), f64::from(pid) * 1e6);
            process.path = Value::Available(format!("/{}/p{pid}", "deep folder".repeat(20)));
            process
        })
        .collect()
}

#[test]
fn history_stays_under_its_size_cap_by_deleting_the_oldest_minutes_first() {
    let folder = TempFolder::new("size-cap");
    let size_cap = 200_000;
    let minutes = 60;
    let processes = large_processes();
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
    let total_cpu = all_total_cpu(&history(&monitor));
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
fn the_1_hour_range_has_no_gap_while_samples_come_every_5_seconds() {
    let folder = TempFolder::new("range-hour-closed");
    // On a Mac the Samples come up to 5.4 seconds apart: each 10-second point
    // holds one or two.
    let spacing = CLOSED_INTERVAL + Duration::from_millis(350);
    let start = UNIX_EPOCH + Duration::from_secs(START);
    let samples: Vec<Sample> = (0..800)
        .map(|index| Sample {
            timestamp: Timestamp::from(start + spacing * index),
            ..sample(0, cpu(f64::from(index % 2) * 10.0 + 10.0), vec![])
        })
        .collect();
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    let points = monitor.total_cpu(TimeRange::OneHour).unwrap();

    assert_eq!(points.len(), RANGE_POINTS);
    for point in points {
        let load = point.value.available().copied();
        assert!(
            load.is_some_and(|load| (10.0..=20.0).contains(&load)),
            "{point:?}"
        );
    }
}

#[test]
fn every_minute_with_the_window_closed_has_its_averages_top_processes_and_finding() {
    let folder = TempFolder::new("closed-minutes");
    let samples = (0..=4 * MINUTE)
        .step_by(CLOSED_INTERVAL.as_secs() as usize)
        .map(|seconds| {
            mac_sample(seconds, |sample| {
                sample.cpu.total_load_percent = cpu(99.0);
                sample.processes = Value::Available(vec![own_process(100, 80.0, GB)]);
            })
        })
        .collect();
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    for minute in 0..4 {
        assert_eq!(
            monitor.processes_at(at(minute * MINUTE)).unwrap(),
            vec![own_process(100, 80.0, GB)],
            "minute {minute}"
        );
    }
    let saved = monitor.saved_overview(TimeRange::OneHour).unwrap();
    assert_eq!(
        saved.finding,
        Some(SavedFinding {
            level: Level::Red,
            title: String::from("The CPU is at its limit"),
            minutes: 4,
            last: at(3 * MINUTE),
        })
    );
    for shown in saved.tiles.iter().flatten() {
        assert!(shown.value.available().is_some(), "{shown:?}");
    }
}

#[test]
fn a_minute_in_which_the_window_closes_counts_each_read_once() {
    let folder = TempFolder::new("mixed-minute");
    // 30 s with the window open: a Sample each second, which keep the Sensors
    // and the idle Process for 5 s. Then 30 s closed: a Sample every 5 s, and
    // each reads both.
    let sample_at = |seconds: u64, load: f64, value: f64| {
        let read_at = at(seconds - seconds % 5);
        mac_sample(seconds, |sample| {
            sample.cpu.total_load_percent = cpu(load);
            sample.sensors.chip_temperature = Value::Available(value);
            sample.sensors.slow_read_at = Some(read_at);
            sample.processes = Value::Available(vec![Process {
                idle_read_at: Some(read_at),
                ..own_process(100, 0.0, value * GB)
            }]);
        })
    };
    let mut samples: Vec<Sample> = (0..30).map(|s| sample_at(s, 10.0, 40.0)).collect();
    samples.extend((30..60).step_by(5).map(|s| sample_at(s, 70.0, 60.0)));
    samples.push(mac_sample(MINUTE, |_| {}));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    // 30 Samples of 10% and 6 of 70%.
    assert_eq!(
        history(&monitor).total_cpu_averages(at(0), Duration::from_secs(MINUTE), 1),
        Ok(vec![point(0, cpu(20.0))])
    );
    // 6 reads of each value, however many Samples kept the first 6.
    assert_eq!(
        monitor.processes_at(at(0)).unwrap(),
        vec![own_process(100, 0.0, 50.0 * GB)]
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

/// History keeps one list of a minute's top Processes by CPU and by memory, and
/// does not say which of the two a Process is in it for. So the longest top
/// list must still show the top Processes of its own resource only.
#[test]
fn every_length_of_a_top_list_shows_the_top_of_its_own_resource_for_a_past_minute() {
    let folder = TempFolder::new("top-list-lengths");
    // Process 1 uses the most CPU and the least memory, Process 60 the other
    // way round, so no Process is in both top lists.
    let processes: Vec<Process> = (1..=60)
        .map(|pid| own_process(pid, f64::from(61 - pid), f64::from(pid) * 1e6))
        .collect();
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, cpu(50.0), processes),
            // The next minute has 3 Processes, and CPU use for 2 of them.
            sample(
                MINUTE,
                cpu(50.0),
                vec![
                    own_process(1, 5.0, 1e9),
                    own_process(2, 80.0, 2e9),
                    protected_process(3),
                ],
            ),
            sample(2 * MINUTE, cpu(5.0), vec![]),
        ],
    );
    let top = |minute: u64, resource, length: TopListLength| -> Vec<u32> {
        let saved = monitor.processes_at(at(minute * MINUTE)).unwrap();
        top_processes(&saved, resource, length.rows())
            .processes
            .iter()
            .map(|process| process.pid)
            .collect()
    };

    for length in TopListLength::ALL {
        let rows = length.rows() as u32;
        let by_cpu: Vec<u32> = (1..=rows).collect();
        let by_memory: Vec<u32> = (61 - rows..=60).rev().collect();
        assert_eq!(top(0, Resource::Cpu, length), by_cpu);
        assert_eq!(top(0, Resource::Memory, length), by_memory);
        assert_eq!(top(1, Resource::Cpu, length), [2, 1]);
    }
}

/// The pages show an App's icon by this bundle path, on a past range too.
#[test]
fn a_saved_process_belongs_to_the_app_its_own_program_is_in() {
    let folder = TempFolder::new("saved-app");
    let terminal = own_process(1, 30.0, 1e9);
    // Live it belongs to Process 1's App. History does not keep that.
    let shell = Process {
        path: Value::Available("/bin/zsh".into()),
        responsible_pid: Value::Available(1),
        ..own_process(2, 20.0, 1e9)
    };
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            sample(0, cpu(50.0), vec![terminal, shell]),
            sample(MINUTE, cpu(5.0), vec![]),
        ],
    );

    let saved = history(&monitor).processes_at(at(0)).unwrap();

    let top = top_processes(&saved, Resource::Cpu, 5);
    let apps: Vec<_> = app_bundles_of(top.processes, &saved)
        .map(|(process, app_bundle)| (process.pid, app_bundle))
        .collect();
    assert_eq!(apps, [(1, Some("/Applications/Process 1.app")), (2, None)]);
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

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// A Sample `seconds` after [`START`] of a Mac with 32 GB of memory and
/// every value the Overview shows measured, with `change` made to it.
fn mac_sample(seconds: u64, change: impl FnOnce(&mut Sample)) -> Sample {
    let mut sample = sample(seconds, cpu(5.0), vec![]);
    sample.memory.physical_bytes = Value::Available(32.0 * GB);
    sample.memory.app_bytes = Value::Available(8.0 * GB);
    sample.memory.wired_bytes = Value::Available(3.0 * GB);
    sample.memory.compressed_bytes = Value::Available(1.0 * GB);
    sample.memory.pressure = Value::Available(MemoryPressure::Normal);
    sample.gpu.load_percent = Value::Available(1.0);
    sample.disk.read_bytes_per_second = Value::Available(200_000.0);
    sample.disk.write_bytes_per_second = Value::Available(300_000.0);
    sample.network = Network {
        interfaces: Value::Available(vec![NetworkInterface {
            id: "en0".into(),
            name: "Wi-Fi".into(),
            kind: InterfaceKind::WiFi,
            received_bytes: Value::Available(1e9),
            sent_bytes: Value::Available(1e8),
            download_bytes_per_second: Value::Available(20_000.0),
            upload_bytes_per_second: Value::Available(5_000.0),
        }]),
        ..Default::default()
    };
    sample.sensors.chip_temperature = Value::Available(45.0);
    sample.sensors.system_power = Value::Available(6.5);
    change(&mut sample);
    sample
}

/// Every value the tiles of a past range show, by metric name.
fn saved_tiles(monitor: &Monitor<FakePlatform>, range: TimeRange) -> Vec<(&str, Value<f64>)> {
    monitor
        .saved_overview(range)
        .unwrap()
        .tiles
        .into_iter()
        .flatten()
        .map(|shown| (shown.metric.name, shown.value))
        .collect()
}

#[test]
fn a_past_range_overview_shows_each_tile_value_averaged_over_the_range() {
    let folder = TempFolder::new("overview-tiles");
    let now = 3 * 60 * MINUTE;
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            // Two hours ago: in the 30 day range, not in the 1 hour range.
            mac_sample(now - 120 * MINUTE, |sample| {
                sample.cpu.total_load_percent = cpu(99.0);
            }),
            // One minute averages 10% and 30% to 20%. Its GPU load is 40%:
            // the unavailable value is left out, never counted as 0.
            mac_sample(now - 2 * MINUTE, |sample| {
                sample.cpu.total_load_percent = cpu(10.0);
                sample.gpu.load_percent = Value::Available(40.0);
                sample.memory.pressure = Value::Available(MemoryPressure::Warning);
            }),
            mac_sample(now - 2 * MINUTE + 30, |sample| {
                sample.cpu.total_load_percent = cpu(30.0);
                sample.gpu.load_percent = Value::Unavailable(Unavailable::NotReported);
            }),
            // The minute in progress counts with its Samples so far, and each
            // minute counts once.
            mac_sample(now, |sample| {
                sample.cpu.total_load_percent = cpu(50.0);
                sample.gpu.load_percent = Value::Available(20.0);
            }),
        ],
    );

    assert_eq!(
        saved_tiles(&monitor, TimeRange::OneHour),
        vec![
            ("Total CPU load", cpu(35.0)),
            // The Level numbers of Warning (1) and Normal (0), averaged.
            ("Memory pressure", Value::Available(0.25)),
            ("Memory used", Value::Available(12.0 * GB)),
            ("GPU load", Value::Available(30.0)),
            ("Disk read speed", Value::Available(200_000.0)),
            ("Disk write speed", Value::Available(300_000.0)),
            ("Download speed", Value::Available(20_000.0)),
            ("Upload speed", Value::Available(5_000.0)),
            ("Chip temperature", Value::Available(45.0)),
            ("Whole Mac power", Value::Available(6.5)),
        ]
    );
    assert_eq!(
        saved_tiles(&monitor, TimeRange::ThirtyDays)[0],
        ("Total CPU load", cpu((99.0 + 20.0 + 50.0) / 3.0))
    );
}

#[test]
fn a_past_range_summary_sums_up_its_averages_in_the_past_tense() {
    let folder = TempFolder::new("overview-summary");
    let now = 60 * MINUTE;
    let busy = |seconds, load| {
        mac_sample(seconds, |sample| {
            sample.cpu.total_load_percent = cpu(load);
            sample.memory.pressure = Value::Available(MemoryPressure::Warning);
            // History keeps only each minute's top Processes, so a past
            // range names none.
            sample.processes = Value::Available(vec![own_process(9, 300.0, 1e9)]);
        })
    };
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![
            busy(now - MINUTE, 64.0),
            busy(now - MINUTE + 30, 80.0),
            busy(now, 72.0),
        ],
    );

    assert_eq!(
        monitor.saved_overview(TimeRange::OneHour).unwrap().summary,
        "The CPU was busy (72.0%). Memory pressure was high. The GPU, disk and network were \
         idle."
    );
}

#[test]
fn a_past_range_with_nothing_measured_says_so() {
    let folder = TempFolder::new("overview-nothing");
    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![sample(
            0,
            Value::Unavailable(Unavailable::NotReported),
            vec![],
        )],
    );

    assert_eq!(
        monitor
            .saved_overview(TimeRange::TwentyFourHours)
            .unwrap()
            .summary,
        "History has no values for the CPU, GPU, disk or network from the last 24 hours."
    );
    assert_eq!(
        Monitor::new(FakePlatform::new(vec![])).saved_overview(TimeRange::OneHour),
        Err(QueryError::NoHistory)
    );
}

#[test]
fn a_past_range_shows_the_finding_that_slowed_the_mac_the_most() {
    let folder = TempFolder::new("overview-finding");
    let mut samples = Vec::new();
    // Three minutes of high memory pressure (a yellow Finding), then two
    // minutes with the CPU at its limit (a red one).
    for seconds in (0..3 * MINUTE).step_by(10) {
        samples.push(mac_sample(seconds, |sample| {
            sample.memory.pressure = Value::Available(MemoryPressure::Warning);
        }));
    }
    for seconds in (3 * MINUTE..5 * MINUTE).step_by(10) {
        samples.push(mac_sample(seconds, |sample| {
            sample.cpu.total_load_percent = cpu(99.0);
        }));
    }
    samples.push(mac_sample(5 * MINUTE, |_| {}));
    let monitor = record(folder.open(HISTORY_SIZE_CAP), samples);

    // A red Finding ranks above a yellow one that lasted longer.
    assert_eq!(
        monitor.saved_overview(TimeRange::OneHour).unwrap().finding,
        Some(SavedFinding {
            level: Level::Red,
            title: String::from("The CPU is at its limit"),
            minutes: 2,
            last: at(4 * MINUTE),
        })
    );
}

/// The tables of History layout 1, before the Overview's metrics.
const LAYOUT_1: &str = "
    CREATE TABLE samples (timestamp INTEGER PRIMARY KEY, total_cpu ANY) STRICT;
    CREATE TABLE minutes (minute INTEGER PRIMARY KEY, total_cpu ANY) STRICT;
    CREATE TABLE minute_processes (
        minute INTEGER NOT NULL, pid INTEGER NOT NULL, name TEXT NOT NULL,
        user TEXT NOT NULL, path ANY, cpu ANY, memory ANY, threads ANY,
        PRIMARY KEY (minute, pid)
    ) STRICT, WITHOUT ROWID;
    PRAGMA user_version = 1;
";

#[test]
fn a_history_file_of_layout_1_keeps_its_minutes_and_gains_the_overview_metrics() {
    let folder = TempFolder::new("layout-1");
    let connection = rusqlite::Connection::open(folder.history_file()).unwrap();
    connection.execute_batch(LAYOUT_1).unwrap();
    connection
        .execute(
            "INSERT INTO minutes (minute, total_cpu) VALUES (?1, 20.0)",
            [START as i64 * 1000],
        )
        .unwrap();
    drop(connection);

    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![mac_sample(2 * MINUTE, |sample| {
            sample.cpu.total_load_percent = cpu(50.0);
            sample.gpu.load_percent = Value::Available(30.0);
        })],
    );

    // The old minute still counts for total CPU load. It has no GPU load,
    // which is left out, never read as 0.
    let tiles = saved_tiles(&monitor, TimeRange::OneHour);
    assert_eq!(tiles[0], ("Total CPU load", cpu(35.0)));
    assert_eq!(tiles[3], ("GPU load", Value::Available(30.0)));
}

/// What layout 2 adds to [`LAYOUT_1`].
const LAYOUT_2: &str = "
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
    PRAGMA user_version = 2;
";

#[test]
fn a_history_file_of_layout_2_keeps_its_data_and_goes_on_after_a_restart() {
    let folder = TempFolder::new("layout-2");
    let connection = rusqlite::Connection::open(folder.history_file()).unwrap();
    connection.execute_batch(LAYOUT_1).unwrap();
    connection.execute_batch(LAYOUT_2).unwrap();
    let start = START * 1000;
    connection
        .execute_batch(&format!(
            "INSERT INTO samples VALUES ({start}, 20.0);
             INSERT INTO minutes (minute, total_cpu, gpu_load, finding_level, finding_title)
                 VALUES ({start}, 20.0, 40.0, 1, 'Memory pressure is high');
             INSERT INTO minute_processes
                 VALUES ({start}, 7, 'process-7', 'alice',
                         '/Applications/Process 7.app/Contents/MacOS/p7', 5.0, 1e9, 4.0);"
        ))
        .unwrap();
    drop(connection);

    let at_load = |seconds, load| sample(seconds, cpu(load), vec![]);
    let monitor = record_runs(
        &folder,
        vec![
            vec![at_load(MINUTE, 40.0)],
            vec![at_load(MINUTE + 30, 80.0), at_load(2 * MINUTE, 100.0)],
        ],
    );

    assert_eq!(
        all_total_cpu(&history(&monitor))[0],
        point(0, cpu(20.0)),
        "the Sample of the old file"
    );
    let tiles = saved_tiles(&monitor, TimeRange::OneHour);
    // Minutes of 20%, 60% and 100%.
    assert_eq!(tiles[0], ("Total CPU load", cpu(60.0)));
    assert_eq!(tiles[3], ("GPU load", Value::Available(40.0)));
    assert_eq!(
        monitor.processes_at(at(0)).unwrap(),
        vec![own_process(7, 5.0, 1e9)]
    );
    let finding = monitor.saved_overview(TimeRange::OneHour).unwrap().finding;
    assert_eq!(finding.unwrap().title, "Memory pressure is high");
}

#[test]
fn the_averages_quit_leaves_for_a_restart_go_when_their_minute_ends() {
    let folder = TempFolder::new("quit-averages");
    let left = "SELECT count(*) FROM minute_at_quit";
    let process = || vec![own_process(7, 1.0, 1e9)];

    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        vec![sample(0, cpu(10.0), process())],
    ));
    assert_eq!(File::open(&folder).number(left), 1);
    // A second Quit in that minute replaces them.
    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        vec![sample(5, cpu(10.0), process())],
    ));
    assert_eq!(File::open(&folder).number(left), 1);

    let _monitor = record(folder.open(HISTORY_SIZE_CAP), vec![next_minute()]);
    assert_eq!(File::open(&folder).number(left), 0);
}

#[test]
fn averages_from_quit_that_cannot_be_read_do_not_stop_history() {
    let folder = TempFolder::new("damaged-quit-averages");
    quit(record(
        folder.open(HISTORY_SIZE_CAP),
        vec![sample(0, cpu(10.0), vec![])],
    ));
    File::open(&folder)
        .0
        .execute("UPDATE minute_at_quit SET averages = '{}'", [])
        .unwrap();

    let monitor = record(
        folder.open(HISTORY_SIZE_CAP),
        vec![sample(MINUTE, cpu(30.0), vec![])],
    );

    // What Quit saved of the minute itself is still there.
    assert_eq!(
        saved_tiles(&monitor, TimeRange::OneHour)[0],
        ("Total CPU load", cpu(20.0))
    );
}
