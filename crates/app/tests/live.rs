//! Live suite: the core API against the real Platform on this Mac.

use std::process::Command;
use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{MemoryMetric, Monitor, Process, TimeRange, Unavailable, Value};

#[test]
fn total_cpu_is_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(points.len(), 2);
    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    let percent = *points[1]
        .value
        .available()
        .expect("the second Sample measures total CPU load");
    assert!(
        (0.0..=100.0).contains(&percent),
        "{percent}% is out of range"
    );
}

#[test]
fn memory_is_measured_without_the_helper() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let newest = |metric: MemoryMetric| {
        let points = monitor.memory(metric, TimeRange::Live).unwrap();
        assert_eq!(points.len(), 2, "{metric:?}");
        points[1]
            .value
            .available()
            .copied()
            .unwrap_or_else(|| panic!("{metric:?} is measured: {:?}", points[1].value))
    };
    let physical = newest(MemoryMetric::Physical);
    assert!(physical >= 4e9, "{physical} bytes of memory");
    let used = newest(MemoryMetric::Used);
    let cached = newest(MemoryMetric::CachedFiles);
    assert!(used > 0.0 && used + cached <= physical, "{used} + {cached}");
    for metric in [MemoryMetric::App, MemoryMetric::Wired] {
        assert!(newest(metric) > 0.0, "{metric:?}");
    }
    for metric in [
        MemoryMetric::Compressed,
        MemoryMetric::SwapUsed,
        MemoryMetric::SwapActivity,
    ] {
        assert!(newest(metric) >= 0.0, "{metric:?}");
    }
    let pressure = newest(MemoryMetric::Pressure);
    assert!(
        MemoryMetric::Pressure
            .metric()
            .level(&Value::Available(pressure))
            .is_some()
    );
}

#[test]
fn every_running_process_appears_including_protected_processes() {
    let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let processes = monitor.processes().unwrap();
    let find = |pid: u32| -> &Process {
        processes
            .iter()
            .find(|process| process.pid == pid)
            .unwrap_or_else(|| panic!("PID {pid} is missing"))
    };

    let sleep = find(child.id());
    assert_eq!(sleep.name, "sleep");
    assert_eq!(sleep.path, Value::Available(String::from("/bin/sleep")));

    // This test's own Process is fully measured.
    let own = find(std::process::id());
    assert_eq!(own.user, sleep.user);
    let cpu = *own.cpu_percent.available().expect("own CPU is measured");
    assert!(cpu >= 0.0, "{cpu}%");
    assert!(*own.memory_bytes.available().expect("own memory") > 1_000_000.0);
    assert!(*own.threads.available().expect("own threads") >= 1.0);

    // launchd is a Protected Process: its name, user and path are known, but
    // macOS hides its usage without the Helper.
    let launchd = find(1);
    assert_eq!(launchd.name, "launchd");
    assert_eq!(launchd.user, "root");
    assert_eq!(
        launchd.path,
        Value::Available(String::from("/sbin/launchd"))
    );
    for value in [
        &launchd.cpu_percent,
        &launchd.memory_bytes,
        &launchd.threads,
    ] {
        assert_eq!(value, &Value::Unavailable(Unavailable::NeedsHelper));
    }

    // kernel_task has no executable file, so it is named by its short name.
    let kernel_task = find(0);
    assert_eq!(kernel_task.name, "kernel_task");
    assert_eq!(kernel_task.user, "root");

    child.kill().unwrap();
    child.wait().unwrap();
}
