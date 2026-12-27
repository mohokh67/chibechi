//! Measures what a past time range reads from a full History: 30 days of
//! 1-minute averages with each minute's top Processes, and 24 hours of every
//! Sample. Run a release build with no other build going.
//!
//! Usage: `cargo run -p chibechi-core --release --example history_reads --
//! <file> [count]`
//!
//! The first run makes the History file, which takes a few minutes and about
//! 300 MB. It records made-up Samples through the core API: one each second
//! for the last 24 hours, two a minute before that, each with 60 made-up
//! Processes. A later run only reads it. Each read runs `count` times
//! (default 20) on a file macOS has no cached data of (a fresh copy), then
//! `count` times again on the last of those, a second apart: after a rest a
//! read takes longer than in a hot loop, and the app rests between two reads.
//!
//! The app makes these reads in the background. The last line is the only
//! part of them that can keep the next Sample waiting.

use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};
use std::{env, fs, thread};

use chibechi_core::{
    Chart, Check, Cpu, Disk, FakePlatform, Finding, Gpu, HISTORY_SIZE_CAP, History, InterfaceKind,
    Level, Memory, MemoryPressure, Monitor, Network, NetworkInterface, Process, Sample, Sensors,
    TOTAL_CPU, TimeRange, Timestamp, Unavailable, Value,
};

const USAGE: &str = "usage: history_reads <file> [count]";

/// The time between two reads of cached data.
const REST: Duration = Duration::from_secs(1);

/// 2025-12-01 00:00:00 UTC, the first Sample.
const START: u64 = 1_764_547_200;
const MINUTE: u64 = 60;
const DAY: u64 = 24 * 60 * MINUTE;
/// The newest Sample. The minute it is in has just begun.
const END: u64 = START + 30 * DAY;

fn main() {
    let mut args = env::args().skip(1);
    let file = args.next().expect(USAGE);
    let file = Path::new(&file);
    let count: usize = args.next().map_or(20, |count| count.parse().expect(USAGE));
    if !file.exists() {
        make(file);
    }

    let mebibytes = fs::metadata(file).unwrap().len() / (1 << 20);
    println!("{mebibytes} MiB, {count} reads each, in ms");
    println!(
        "{:<26}{:>10}{:>10}{:>10}{:>10}",
        "", "cold", "longest", "warm", "longest"
    );
    type Read = fn(&Monitor<FakePlatform>, TimeRange) -> bool;
    let reads: [(&str, Read); 2] = [
        ("saved_overview", |monitor, range| {
            monitor.saved_overview(range).is_ok()
        }),
        ("total_cpu", |monitor, range| {
            monitor
                .total_cpu(range)
                .is_ok_and(|points| !points.is_empty())
        }),
    ];
    for (name, read) in reads {
        for range in &TimeRange::ALL[1..] {
            measure(&format!("{name}, {range}"), file, count, |monitor| {
                read(monitor, *range)
            });
        }
    }
    let moment = at(END - 10 * DAY);
    measure("processes_at", file, count, |monitor| {
        monitor
            .processes_at(moment)
            .is_ok_and(|processes| !processes.is_empty())
    });
    // What a page needs in all, about once a minute.
    for range in &TimeRange::ALL[1..] {
        measure(&format!("together, {range}"), file, count, |monitor| {
            let reader = monitor.history().unwrap().reader().unwrap();
            reader.overview(*range).is_ok() && reader.range_total_cpu(*range).is_ok()
        });
    }
    measure("History is held for", file, count, |monitor| {
        monitor
            .history()
            .is_some_and(|history| history.reader().is_ok())
    });
}

/// Prints the median and the longest time `read` takes, cold and then warm.
fn measure(name: &str, file: &Path, count: usize, read: impl Fn(&Monitor<FakePlatform>) -> bool) {
    let copy = file.with_extension("copy");
    let time = |monitor: &Monitor<FakePlatform>| {
        let started = Instant::now();
        assert!(read(monitor), "{name} reads something");
        started.elapsed()
    };
    let mut newest = None;
    let mut cold: Vec<Duration> = (0..count)
        .map(|_| {
            // On APFS a copy shares the data on disk, but macOS caches it
            // apart.
            let _ = fs::remove_file(&copy);
            fs::copy(file, &copy).unwrap();
            let monitor = newest.insert(open(&copy));
            time(monitor)
        })
        .collect();
    let monitor = newest.expect("at least one read");
    let mut warm: Vec<Duration> = (0..count)
        .map(|_| {
            thread::sleep(REST);
            time(&monitor)
        })
        .collect();
    drop(monitor);
    for suffix in ["copy", "copy-wal", "copy-shm"] {
        let _ = fs::remove_file(file.with_extension(suffix));
    }

    print!("{name:<26}");
    for times in [&mut cold, &mut warm] {
        times.sort();
        for time in [times[times.len() / 2], times[times.len() - 1]] {
            print!("{:>10.2}", time.as_secs_f64() * 1000.0);
        }
    }
    println!();
}

/// A Monitor with the newest Sample, on the History in `file`.
fn open(file: &Path) -> Monitor<FakePlatform> {
    let history = History::open(file, HISTORY_SIZE_CAP).unwrap();
    let newest = sample(END, &mut Random(1));
    let mut monitor = Monitor::with_history(FakePlatform::new(vec![newest]), history);
    monitor.take_sample();
    assert_eq!(monitor.history_error(), None);
    monitor
}

/// Makes the History file, minute by minute, as ChiBeChi does.
fn make(file: &Path) {
    println!("Making {}", file.display());
    let mut history = History::open(file, HISTORY_SIZE_CAP).unwrap();
    let mut random = Random(START);
    let mut seconds = START;
    while seconds < END {
        let sample = sample(seconds, &mut random);
        let slow = random.below(20.0) < 1.0;
        history
            .record(&sample, || slow.then(|| finding(sample.timestamp)))
            .unwrap();
        seconds += if seconds < END - DAY { MINUTE / 2 } else { 1 };
    }
    history.save_minute_in_progress().unwrap();
}

fn at(seconds: u64) -> Timestamp {
    Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds))
}

/// Made-up numbers, the same in each run.
struct Random(u64);

impl Random {
    /// A number from 0 up to `limit`.
    fn below(&mut self, limit: f64) -> f64 {
        // xorshift64
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        limit * ((self.0 >> 11) as f64 / (1_u64 << 53) as f64)
    }
}

/// A Sample with every value History saves.
fn sample(seconds: u64, random: &mut Random) -> Sample {
    let mut some = |limit: f64| Value::Available(random.below(limit));
    let cpu = Cpu {
        total_load_percent: some(100.0),
        ..Cpu::default()
    };
    let gpu = Gpu {
        load_percent: some(100.0),
        ..Gpu::default()
    };
    let disk = Disk {
        read_bytes_per_second: some(5e7),
        write_bytes_per_second: some(5e7),
        ..Disk::default()
    };
    let memory = Memory {
        app_bytes: some(1.6e10),
        wired_bytes: some(3e9),
        compressed_bytes: some(4e9),
        pressure: Value::Available(MemoryPressure::Normal),
        ..Memory::default()
    };
    let network = Network {
        interfaces: Value::Available(vec![NetworkInterface {
            id: "en0".into(),
            name: "Wi-Fi".into(),
            kind: InterfaceKind::WiFi,
            received_bytes: some(1e10),
            sent_bytes: some(1e9),
            download_bytes_per_second: some(1e6),
            upload_bytes_per_second: some(1e5),
        }]),
        ..Network::default()
    };
    let sensors = Sensors {
        chip_temperature: some(90.0),
        system_power: some(40.0),
        ..Sensors::default()
    };
    Sample {
        timestamp: at(seconds),
        cpu,
        gpu,
        disk,
        sensors,
        battery: Value::default(),
        processes: Value::Available((0..60).map(|index| process(index, random)).collect()),
        memory,
        network,
        thermal_state: Value::default(),
        sockets: Value::default(),
    }
}

/// One of the Processes. The even ones use CPU and the odd ones memory, so a
/// minute's top 20 of the two have few in common.
fn process(index: u32, random: &mut Random) -> Process {
    let (cpu, memory) = if index.is_multiple_of(2) {
        (100.0, 1e8)
    } else {
        (1.0, 4e9)
    };
    let measured = |value| Value::Available(value);
    let unread = || Value::Unavailable(Unavailable::NotRecorded);
    Process {
        pid: 400 + index * 37,
        pid_version: Value::Available(index),
        name: format!("Example App Helper {index}"),
        user: "alice".into(),
        protected: Value::default(),
        volume: Value::default(),
        path: Value::Available(format!(
            "/Applications/Example App {index}.app/Contents/Frameworks/Example App Helper \
             {index}.app/Contents/MacOS/Example App Helper {index}"
        )),
        suspended: Value::default(),
        parent_pid: Value::default(),
        responsible_pid: Value::default(),
        started_at: Value::default(),
        cpu_percent: measured(random.below(cpu)),
        memory_bytes: measured(random.below(memory)),
        gpu_percent: unread(),
        disk_read_bytes_per_second: unread(),
        disk_write_bytes_per_second: unread(),
        threads: measured(random.below(60.0).floor()),
        download_bytes_per_second: unread(),
        upload_bytes_per_second: unread(),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// A Finding, of which History saves the Level and the title.
fn finding(since: Timestamp) -> Finding {
    Finding {
        check: Check::Cpu,
        level: Level::Yellow,
        title: "Example App uses most of the CPU".into(),
        app_bundle: None,
        explanation: String::new(),
        since,
        evidence: Vec::new(),
        top_users: Vec::new(),
        idle_note: None,
        chart: Chart {
            metric: &TOTAL_CPU,
            points: Vec::new(),
        },
        next_step: None,
    }
}
