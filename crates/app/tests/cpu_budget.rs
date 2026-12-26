//! Live suite: ChiBeChi's own CPU use at the 1-second update rate stays
//! within its budget. This file holds one test, so its process does nothing
//! else while it measures.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use chibechi::platform::MacPlatform;
use chibechi_core::{
    HISTORY_SIZE_CAP, History, Monitor, Resource, Tile, TimeRange, UpdateRate, top_processes,
};

/// The most CPU ChiBeChi may use at the 1-second update rate, in percent of
/// one core (as Activity Monitor counts it).
const BUDGET_PERCENT: f64 = 1.0;

/// How long the test measures.
const MEASURED_FOR: Duration = Duration::from_secs(60);

#[test]
#[ignore = "takes over a minute and measures the release build; CI runs it with --release --include-ignored"]
fn sampling_at_the_1_second_update_rate_uses_under_1_percent_cpu() {
    let interval = UpdateRate::OneSecond.interval();
    // Like the app, record every Sample to History.
    let folder = std::env::temp_dir().join(format!("chibechi-cpu-budget-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let history = History::open(&folder.join("history.sqlite"), HISTORY_SIZE_CAP).unwrap();
    let mut monitor = Monitor::with_history(MacPlatform::new(), history);
    monitor.take_sample();

    let cpu_before = own_cpu_time();
    let started = Instant::now();
    let mut samples = 0;
    while started.elapsed() < MEASURED_FOR {
        thread::sleep(interval);
        monitor.take_sample();
        // What the Overview, the page ChiBeChi opens on, reads for each
        // Sample: its summary, top Finding, tiles, total CPU load chart and
        // top Processes, and what the mode indicator reads.
        monitor.summary();
        monitor.diagnosis();
        for tile in Tile::ALL {
            monitor.tile(tile);
        }
        monitor.total_cpu(TimeRange::Live).unwrap();
        top_processes(monitor.processes().unwrap(), Resource::Cpu, 5);
        monitor.data_mode();
        samples += 1;
    }
    let cpu_used = own_cpu_time() - cpu_before;
    let elapsed = started.elapsed();
    assert_eq!(monitor.history_error(), None);
    drop(monitor);
    fs::remove_dir_all(&folder).unwrap();

    let percent = cpu_used.as_secs_f64() / elapsed.as_secs_f64() * 100.0;
    println!("{samples} Samples in {elapsed:.1?} used {cpu_used:?} of CPU time: {percent:.3}% CPU");
    assert!(
        percent < BUDGET_PERCENT,
        "ChiBeChi used {percent:.3}% CPU, over its budget of {BUDGET_PERCENT}%"
    );
}

/// The CPU time this process has used so far, user and system together.
fn own_cpu_time() -> Duration {
    // SAFETY: `rusage` is plain data, so all zeros is a valid value.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `usage` is a valid `rusage` for getrusage to fill in.
    let result = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    assert_eq!(result, 0, "getrusage failed");
    let duration = |time: libc::timeval| {
        Duration::from_secs(time.tv_sec as u64) + Duration::from_micros(time.tv_usec as u64)
    };
    duration(usage.ru_utime) + duration(usage.ru_stime)
}
