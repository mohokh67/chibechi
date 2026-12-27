//! Measures how long the main thread can wait for the Monitor. One thread
//! takes a Sample every second, as `sampler.rs` does. Another asks for the
//! Monitor, as a window does each time it is drawn, and measures how long it
//! waits. It asks every few milliseconds, and as often as it can while a
//! Sample is taken, so it meets every moment of one.
//!
//! It draws nothing, so it needs no window and no person, and it also works
//! while the screen is locked. Run a release build with no other build going.
//!
//! Usage: `cargo run -p chibechi --release --example monitor_wait --
//! <overview|processes|sensors|ports> [count]`
//!
//! Takes `count` Samples (default 240), with the `Monitor::watch_...`
//! switches as `MainWindow::open_page` sets them for that page, after a first
//! one that is not counted.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use chibechi::platform::MacPlatform;
use chibechi_core::{HISTORY_SIZE_CAP, History, Monitor, SharedMonitor, UpdateRate};

const USAGE: &str = "usage: monitor_wait <overview|processes|sensors|ports> [count]";

/// The shortest and the longest time between two asks while no Sample is
/// taken. A window on a 120 Hz display asks every 8.3 ms.
const ASK_EVERY: (Duration, Duration) = (Duration::from_millis(2), Duration::from_millis(9));

/// The time between two asks while a Sample is taken. macOS adds some more
/// to so short a sleep.
const ASK_IN_SAMPLE_EVERY: Duration = Duration::from_micros(20);

/// The most a wait may take.
const LIMIT: Duration = Duration::from_millis(1);

fn main() {
    let page = std::env::args().nth(1).expect(USAGE);
    let count: usize = std::env::args()
        .nth(2)
        .map_or(240, |count| count.parse().expect(USAGE));

    // Like the app, record every Sample to History.
    let folder = std::env::temp_dir().join(format!("chibechi-monitor-wait-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let history = History::open(&folder.join("history.sqlite"), HISTORY_SIZE_CAP).unwrap();
    let mut monitor = Monitor::with_history(MacPlatform::new(), history);
    show(&page, &mut monitor);
    // The first Sample looks up every Process's program, so it costs more
    // than the rest and is not counted.
    monitor.take_sample();
    let monitor = SharedMonitor::new(monitor);

    let (taking, done) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut took = Vec::with_capacity(count);
    let (mut waits, mut waits_in_sample) = (Vec::new(), Vec::new());
    thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..count {
                thread::sleep(UpdateRate::OneSecond.interval());
                taking.store(true, Ordering::Relaxed);
                let started = Instant::now();
                monitor.take_sample();
                took.push(started.elapsed());
                taking.store(false, Ordering::Relaxed);
            }
            done.store(true, Ordering::Relaxed);
        });
        // Spreads the asks evenly, so they start at every moment of a Sample.
        let mut spread = 0.0;
        while !done.load(Ordering::Relaxed) {
            thread::sleep(if taking.load(Ordering::Relaxed) {
                ASK_IN_SAMPLE_EVERY
            } else {
                spread = (spread + 0.618_034_f64).fract();
                ASK_EVERY.0 + (ASK_EVERY.1 - ASK_EVERY.0).mul_f64(spread)
            });
            let in_sample = taking.load(Ordering::Relaxed);
            let asked = Instant::now();
            let guard = monitor.lock();
            let wait = asked.elapsed();
            drop(guard);
            waits.push(wait);
            if in_sample {
                waits_in_sample.push(wait);
            }
        }
    });
    assert_eq!(monitor.lock().history_error(), None);
    drop(monitor);
    fs::remove_dir_all(&folder).unwrap();

    println!(
        "{page}: {count} Samples, {} asks, {} of them while a Sample was taken",
        waits.len(),
        waits_in_sample.len()
    );
    println!(
        "{:<28}{:>10}{:>10}{:>10}",
        "ms", "median", "99th", "longest"
    );
    print_times("Wait, every ask", &mut waits);
    print_times("Wait, in a Sample", &mut waits_in_sample);
    print_times("A Sample takes", &mut took);
    println!(
        "Waits over {LIMIT:?}: {}",
        waits.iter().filter(|wait| **wait > LIMIT).count()
    );
}

/// Sets the watch switches as `MainWindow::open_page` does for `page`. Those
/// it leaves out are off on each of these pages.
fn show(page: &str, monitor: &mut Monitor<MacPlatform>) {
    let pages = ["overview", "processes", "sensors", "ports"];
    assert!(pages.contains(&page), "{USAGE}");
    let (processes, ports) = (page == "processes", page == "ports");
    monitor.watch_sensors(page == "sensors");
    monitor.watch_processes(page != "overview");
    monitor.watch_ports(ports);
    monitor.watch_protected_ports(ports);
    monitor.watch_process_traffic(processes);
    monitor.watch_protected_traffic(processes);
}

/// Prints the median, the 99th percentile and the longest of `times`.
fn print_times(name: &str, times: &mut [Duration]) {
    times.sort();
    let at = |percent: usize| {
        times
            .get((times.len() * percent / 100).min(times.len().saturating_sub(1)))
            .map_or(0.0, |time| time.as_secs_f64() * 1000.0)
    };
    println!(
        "{name:<28}{:>10.3}{:>10.3}{:>10.3}",
        at(50),
        at(99),
        at(100)
    );
}
