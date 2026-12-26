//! Measures what each part of a Sample costs: the CPU time the sampling
//! thread spends reading it from macOS, recording it to History and
//! answering the start page's queries, at the 1-second update rate. It does
//! what `tests/cpu_budget.rs` does, part by part.
//!
//! Usage: `cargo run -p chibechi --example sample_costs -- [count] [traffic]`
//!
//! Takes `count` Samples (default 30), one per second, after a first one
//! that is not counted. With `--release` it measures the build that ships,
//! which CI runs the CPU budget test in. With `traffic` it also reads each
//! Process's network use, as the Network and Processes pages do.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use chibechi::platform::{MacPlatform, thread_cpu_time};
use chibechi_core::{
    ActionError, ActionTarget, DetailFields, HISTORY_SIZE_CAP, History, Monitor, Platform,
    ProcessAction, Resource, Sample, Tile, TimeRange, UpdateRate, top_processes,
};

const USAGE: &str = "usage: sample_costs [count] [traffic]";

/// The real Platform, keeping how much CPU time each part of the newest
/// Sample took.
struct TimedPlatform {
    platform: MacPlatform,
    newest: Vec<(&'static str, Duration)>,
}

impl Platform for TimedPlatform {
    fn sample(&mut self) -> Sample {
        self.newest.clear();
        let newest = &mut self.newest;
        self.platform
            .sample_timed(&mut |part, spent| newest.push((part, spent)))
    }

    fn process_detail(&mut self, target: ActionTarget) -> Option<DetailFields> {
        self.platform.process_detail(target)
    }

    fn run_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        self.platform.run_action(target, action)
    }

    fn run_protected_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        self.platform.run_protected_action(target, action)
    }

    fn quit_app(&mut self, target: ActionTarget) -> Result<(), ActionError> {
        self.platform.quit_app(target)
    }

    fn watch_process_traffic(&mut self, watch: bool) {
        self.platform.watch_process_traffic(watch);
    }

    fn request_location_permission(&mut self) {
        unreachable!("measuring never asks for Location permission");
    }
}

/// The CPU time of each part, one entry per counted Sample, in the order the
/// parts first came.
#[derive(Default)]
struct Costs(Vec<(&'static str, Vec<Duration>)>);

impl Costs {
    fn add(&mut self, part: &'static str, spent: Duration) {
        match self.0.iter_mut().find(|(name, _)| *name == part) {
            Some((_, spents)) => spents.push(spent),
            None => self.0.push((part, vec![spent])),
        }
    }

    /// Runs `query` and adds the CPU time it took to `part`.
    fn time<T>(&mut self, part: &'static str, query: impl FnOnce() -> T) -> T {
        let started = thread_cpu_time();
        let answer = query();
        self.add(part, thread_cpu_time() - started);
        answer
    }
}

fn main() {
    let count: usize = std::env::args()
        .nth(1)
        .map_or(30, |count| count.parse().expect(USAGE));
    let traffic = match std::env::args().nth(2).as_deref() {
        None => false,
        Some("traffic") => true,
        Some(_) => panic!("{USAGE}"),
    };
    let interval = UpdateRate::OneSecond.interval();
    // Like the app, record every Sample to History.
    let folder = std::env::temp_dir().join(format!("chibechi-sample-costs-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let history = History::open(&folder.join("history.sqlite"), HISTORY_SIZE_CAP).unwrap();
    let platform = TimedPlatform {
        platform: MacPlatform::new(),
        newest: Vec::new(),
    };
    let mut monitor = Monitor::with_history(platform, history);
    monitor.watch_process_traffic(traffic);
    // The first Sample looks up every Process's program, so it costs more
    // than the rest and is not counted.
    monitor.take_sample();

    let mut costs = Costs::default();
    let process_before = ProcessCpuTime::now();
    let thread_before = thread_cpu_time();
    let started = Instant::now();
    for _ in 0..count {
        thread::sleep(interval);
        let sample_started = thread_cpu_time();
        monitor.take_sample();
        let whole = thread_cpu_time() - sample_started;
        let parts = &monitor.platform().newest;
        for &(part, spent) in parts {
            costs.add(part, spent);
        }
        let platform_spent: Duration = parts.iter().map(|(_, spent)| *spent).sum();
        costs.add("History and Monitor", whole.saturating_sub(platform_spent));
        // The queries the start page, the Overview, and the mode indicator
        // make for each Sample.
        costs.time("Overview queries", || {
            monitor.summary();
            monitor.diagnosis();
            for tile in Tile::ALL {
                monitor.tile(tile);
            }
            monitor.total_cpu(TimeRange::Live).unwrap();
            top_processes(monitor.processes().unwrap(), Resource::Cpu, 5);
            monitor.data_mode();
        });
    }
    let elapsed = started.elapsed();
    let thread_spent = thread_cpu_time() - thread_before;
    let process_after = ProcessCpuTime::now();
    let user_spent = process_after.user - process_before.user;
    let system_spent = process_after.system - process_before.system;
    let process_spent = user_spent + system_spent;
    assert_eq!(monitor.history_error(), None);
    drop(monitor);
    fs::remove_dir_all(&folder).unwrap();

    println!("CPU time per Sample in µs, over {count} Samples:");
    println!("{:<28}{:>8}{:>8}{:>8}", "part", "median", "mean", "max");
    for (part, spents) in &mut costs.0 {
        spents.sort();
        let micros = |spent: Duration| spent.as_micros();
        let mean = spents.iter().sum::<Duration>() / spents.len() as u32;
        println!(
            "{part:<28}{:>8}{:>8}{:>8}",
            micros(spents[spents.len() / 2]),
            micros(mean),
            micros(*spents.last().expect("one per Sample")),
        );
    }
    // A debug build adds only user time: system time is the kernel's work,
    // the same in every build.
    for (total, spent) in [
        ("sampling thread, all", thread_spent),
        ("other threads", process_spent.saturating_sub(thread_spent)),
        ("whole process, user", user_spent),
        ("whole process, system", system_spent),
    ] {
        println!("{total:<28}{:>16}", (spent / count as u32).as_micros());
    }
    println!(
        "Process: {process_spent:?} of CPU time in {elapsed:.1?}: {:.3}% CPU",
        process_spent.as_secs_f64() / elapsed.as_secs_f64() * 100.0
    );
}

/// The CPU time this process has used so far, every thread.
struct ProcessCpuTime {
    user: Duration,
    system: Duration,
}

impl ProcessCpuTime {
    fn now() -> Self {
        // SAFETY: `rusage` is plain data, so all zeros is a valid value.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `usage` is a valid `rusage` for getrusage to fill in.
        let result = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
        assert_eq!(result, 0, "getrusage failed");
        let duration = |time: libc::timeval| {
            Duration::from_secs(time.tv_sec as u64) + Duration::from_micros(time.tv_usec as u64)
        };
        Self {
            user: duration(usage.ru_utime),
            system: duration(usage.ru_stime),
        }
    }
}
