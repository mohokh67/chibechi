//! Live suite: ChiBeChi's own CPU use at the 1-second update rate stays
//! within its budget. This file holds one test, so its process does nothing
//! else while it measures.

use std::thread;
use std::time::{Duration, Instant};

use chibechi::platform::MacPlatform;
use chibechi_core::{Monitor, TimeRange, UpdateRate};

/// The most CPU ChiBeChi may use at the 1-second update rate, in percent of
/// one core (as Activity Monitor counts it).
const BUDGET_PERCENT: f64 = 1.0;

/// How long the test measures.
const MEASURED_FOR: Duration = Duration::from_secs(60);

#[test]
#[ignore = "takes over a minute; CI runs it with --include-ignored"]
fn sampling_at_the_1_second_update_rate_uses_under_1_percent_cpu() {
    let interval = UpdateRate::OneSecond.interval();
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();

    let cpu_before = own_cpu_time();
    let started = Instant::now();
    let mut samples = 0;
    while started.elapsed() < MEASURED_FOR {
        thread::sleep(interval);
        monitor.take_sample();
        // The queries the CPU page and the mode indicator make for each
        // redraw.
        monitor.total_cpu(TimeRange::Live).unwrap();
        monitor.data_mode();
        samples += 1;
    }
    let cpu_used = own_cpu_time() - cpu_before;
    let elapsed = started.elapsed();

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
