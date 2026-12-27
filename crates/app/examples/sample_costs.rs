//! Measures what each part of a Sample costs: the CPU time and the core
//! cycles it takes to read it from macOS, to record it to History and to
//! answer the start page's queries, at the 1-second update rate. It does
//! what `tests/cpu_budget.rs` does, part by part.
//!
//! Compare cycles, not CPU time. The same Sample takes about three times the
//! CPU time on a quiet Mac, whose cores run at a low clock speed, as on a
//! busy one.
//!
//! Usage: `cargo run -p chibechi --example sample_costs -- [count]
//! [traffic|processes|closed]`
//!
//! Takes `count` Samples (default 30), one per second, after a first one
//! that is not counted. With `--release` it measures the build that ships,
//! which CI runs the CPU budget test in. With `traffic` it also reads each
//! Process's network use, as the Network and Processes pages do. With
//! `processes` it makes every read of the Processes page, and with `closed`
//! it makes them for the first Sample only, and takes the others 5 seconds
//! apart, as after the main window closes on that page. Compare that one by
//! the cycles per second.

use std::fs;
use std::iter::Sum;
use std::mem;
use std::ops::Sub;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use chibechi::platform::{MacPlatform, MacReader};
use chibechi_core::{
    ActionError, ActionTarget, DetailFields, HISTORY_SIZE_CAP, History, Monitor, OnShow, Platform,
    Process, ProcessAction, Resource, Sample, SampleReader, Tile, TimeRange, UpdateRate, Watches,
    top_processes,
};

const USAGE: &str = "usage: sample_costs [count] [traffic|processes|closed]";

/// What each part of a Sample cost.
type Parts = Vec<(&'static str, Work)>;

/// The real Platform, whose reader sends what each part of a Sample cost.
struct MeasuredPlatform {
    platform: MacPlatform,
    parts: Sender<Parts>,
}

struct MeasuredReader {
    reader: MacReader,
    parts: Sender<Parts>,
}

impl Platform for MeasuredPlatform {
    type Reader = MeasuredReader;

    fn reader(&mut self) -> MeasuredReader {
        MeasuredReader {
            reader: self.platform.reader(),
            parts: self.parts.clone(),
        }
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
}

impl SampleReader for MeasuredReader {
    fn sample(&mut self) -> Sample {
        let mut parts = Parts::new();
        let mut before = Work::so_far();
        let sample = self.reader.sample_in_parts(&mut |part| {
            let after = Work::so_far();
            parts.push((part, after - before));
            before = after;
        });
        self.parts.send(parts).expect("main hears of every Sample");
        sample
    }

    fn reuse_processes(&mut self, processes: Vec<Process>) {
        self.reader.reuse_processes(processes);
    }

    fn watch_process_traffic(&mut self, watch: bool) {
        self.reader.watch_process_traffic(watch);
    }

    fn watch_sensors(&mut self, watch: bool) {
        self.reader.watch_sensors(watch);
    }

    fn watch_processes(&mut self, watch: bool) {
        self.reader.watch_processes(watch);
    }

    fn request_location_permission(&mut self) {
        unreachable!("measuring never asks for Location permission");
    }
}

/// What each part cost, one entry per counted Sample, in the order the parts
/// first came.
#[derive(Default)]
struct Costs(Vec<(&'static str, Vec<Work>)>);

impl Costs {
    fn add(&mut self, part: &'static str, work: Work) {
        match self.0.iter_mut().find(|(name, _)| *name == part) {
            Some((_, works)) => works.push(work),
            None => self.0.push((part, vec![work])),
        }
    }
}

fn main() {
    let count: usize = std::env::args()
        .nth(1)
        .map_or(30, |count| count.parse().expect(USAGE));
    let nothing = OnShow::Overview.watches();
    let processes = OnShow::Processes.watches();
    let traffic = Watches {
        process_traffic: true,
        ..nothing
    };
    let reads = std::env::args().nth(2);
    let closed = reads.as_deref() == Some("closed");
    // What the first Sample reads, and what the counted ones do.
    let (first, counted) = match reads.as_deref() {
        None => (nothing, nothing),
        Some("traffic") => (traffic, traffic),
        Some("processes") => (processes, processes),
        Some("closed") => (processes, nothing),
        Some(_) => panic!("{USAGE}"),
    };
    let on_show = if closed {
        OnShow::Closed
    } else {
        OnShow::Overview
    };
    let interval = on_show.sample_interval(UpdateRate::OneSecond);
    // Like the app, record every Sample to History.
    let folder = std::env::temp_dir().join(format!("chibechi-sample-costs-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let history = History::open(&folder.join("history.sqlite"), HISTORY_SIZE_CAP).unwrap();
    let (parts, new_parts) = mpsc::channel();
    let platform = MeasuredPlatform {
        platform: MacPlatform::new(),
        parts,
    };
    let mut monitor = Monitor::with_history(platform, history);
    monitor.watch(first);
    // The first Sample looks up every Process's program, so it costs more
    // than the rest and is not counted.
    monitor.take_sample();
    new_parts.recv().unwrap();
    monitor.watch(counted);

    let mut costs = Costs::default();
    let before = Work::so_far();
    let started = Instant::now();
    for _ in 0..count {
        thread::sleep(interval);
        let sample_before = Work::so_far();
        monitor.take_sample();
        let sampled = Work::so_far();
        let parts = new_parts.recv().unwrap();
        for &(part, work) in &parts {
            costs.add(part, work);
        }
        let platform_work: Work = parts.iter().map(|(_, work)| *work).sum();
        costs.add(
            "History and Monitor",
            sampled - sample_before - platform_work,
        );
        // The queries the start page, the Overview, and the mode indicator
        // make for each Sample.
        monitor.summary();
        monitor.diagnosis();
        for tile in Tile::ALL {
            monitor.tile(tile);
            monitor.tile_note(tile);
        }
        monitor.total_cpu(TimeRange::Live).unwrap();
        top_processes(monitor.processes().unwrap(), Resource::Cpu, 5);
        monitor.data_mode();
        costs.add("Overview queries", Work::so_far() - sampled);
    }
    let elapsed = started.elapsed();
    let all = Work::so_far() - before;
    assert_eq!(monitor.history_error(), None);
    drop(monitor);
    fs::remove_dir_all(&folder).unwrap();

    println!("Per Sample, over {count} Samples:");
    println!(
        "{:<22}{:>10}{:>10}{:>14}{:>14}{:>14}",
        "part", "median µs", "mean µs", "median kcycle", "mean kcycle", "mean kinstr"
    );
    for (part, works) in &mut costs.0 {
        let mean = works.iter().copied().sum::<Work>().each(count);
        works.sort_by_key(|work| work.cycles);
        let median_cycles = works[works.len() / 2].cycles;
        works.sort_by_key(|work| work.cpu_time());
        let median_time = works[works.len() / 2].cpu_time();
        println!(
            "{part:<22}{:>10}{:>10}{:>14}{:>14}{:>14}",
            median_time.as_micros(),
            mean.cpu_time().as_micros(),
            median_cycles / 1000,
            mean.cycles / 1000,
            mean.instructions / 1000,
        );
    }
    let mean = all.each(count);
    // A debug build adds only user time: system time is the kernel's work,
    // the same in every build.
    println!(
        "Whole process: {} kcycles, {} kinstructions, {} µs user and {} µs system, at {:.0} MHz",
        mean.cycles / 1000,
        mean.instructions / 1000,
        mean.user.as_micros(),
        mean.system.as_micros(),
        all.cycles as f64 / all.cpu_time().as_secs_f64() / 1e6,
    );
    println!(
        "Process: {:?} of CPU time in {elapsed:.1?}: {:.3}% CPU, {:.0} kcycles per second",
        all.cpu_time(),
        all.cpu_time().as_secs_f64() / elapsed.as_secs_f64() * 100.0,
        all.cycles as f64 / 1000.0 / elapsed.as_secs_f64(),
    );
}

/// What this process has done on the CPU, every thread together.
#[derive(Clone, Copy, Default)]
struct Work {
    user: Duration,
    system: Duration,
    cycles: u64,
    instructions: u64,
}

impl Work {
    /// What the process has done since it started.
    fn so_far() -> Self {
        // SAFETY: `rusage_info_v4` is plain data, so all zeros is a valid
        // value.
        let mut usage: libc::rusage_info_v4 = unsafe { mem::zeroed() };
        // SAFETY: `usage` is a `rusage_info_v4`, as RUSAGE_INFO_V4 expects.
        let result = unsafe {
            libc::proc_pid_rusage(
                libc::getpid(),
                libc::RUSAGE_INFO_V4,
                (&raw mut usage).cast(),
            )
        };
        assert_eq!(result, 0, "proc_pid_rusage failed");
        // The times are Mach ticks, 125/3 ns each on Apple Silicon.
        let time = |ticks: u64| Duration::from_nanos(ticks * 125 / 3);
        Self {
            user: time(usage.ri_user_time),
            system: time(usage.ri_system_time),
            cycles: usage.ri_cycles,
            instructions: usage.ri_instructions,
        }
    }

    fn cpu_time(self) -> Duration {
        self.user + self.system
    }

    /// An equal share of it for each of `count` Samples.
    fn each(self, count: usize) -> Self {
        Self {
            user: self.user / count as u32,
            system: self.system / count as u32,
            cycles: self.cycles / count as u64,
            instructions: self.instructions / count as u64,
        }
    }
}

impl Sub for Work {
    type Output = Self;

    fn sub(self, earlier: Self) -> Self {
        Self {
            user: self.user.saturating_sub(earlier.user),
            system: self.system.saturating_sub(earlier.system),
            cycles: self.cycles.saturating_sub(earlier.cycles),
            instructions: self.instructions.saturating_sub(earlier.instructions),
        }
    }
}

impl Sum for Work {
    fn sum<I: Iterator<Item = Self>>(works: I) -> Self {
        works.fold(Self::default(), |sum, work| Self {
            user: sum.user + work.user,
            system: sum.system + work.system,
            cycles: sum.cycles + work.cycles,
            instructions: sum.instructions + work.instructions,
        })
    }
}
