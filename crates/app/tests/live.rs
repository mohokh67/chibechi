//! Live suite: the core API against the real Platform on this Mac.

use std::process::Command;
use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{ClusterKind, CpuDetail, Monitor, Process, TimeRange, Unavailable, Value};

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
fn cpu_details_are_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // macOS adds CPU ticks in bursts, so wait as long as a real update.
    thread::sleep(Duration::from_secs(1));
    monitor.take_sample();

    let newest = |detail: CpuDetail| {
        let points = monitor.cpu(detail, TimeRange::Live).unwrap();
        points.last().unwrap().value.clone()
    };
    let total = monitor.total_cpu(TimeRange::Live).unwrap();
    let total = *total.last().unwrap().value.available().unwrap();
    let user = *newest(CpuDetail::UserLoad).available().expect("user load");
    let system = *newest(CpuDetail::SystemLoad)
        .available()
        .expect("system load");
    assert!((user + system - total).abs() < 1e-9, "{user} + {system}");

    let load = monitor.load_average();
    let load = load.available().expect("the load average");
    assert!(load.one_minute >= 0.0, "{load:?}");

    match newest(CpuDetail::Power) {
        Value::Available(watts) => assert!(watts >= 0.0, "{watts} W"),
        other => assert_eq!(other, Value::Unavailable(Unavailable::NotReported)),
    }

    // A virtual Mac, such as a CI runner, may list no clusters.
    let clusters = match monitor.cpu_clusters() {
        Ok(clusters) => clusters,
        Err(reason) => {
            eprintln!("no CPU clusters on this Mac: {reason}");
            return;
        }
    };
    assert_eq!(clusters[0].kind, ClusterKind::Performance);
    let cores: usize = clusters.iter().map(|cluster| cluster.cores.len()).sum();
    assert_eq!(cores, thread::available_parallelism().unwrap().get());
    for (index, cluster) in clusters.iter().enumerate() {
        for core in &cluster.cores {
            let load = *core.load_percent.available().expect("core load");
            assert!(
                (0.0..=100.0).contains(&load),
                "core {}: {load}%",
                core.number
            );
        }
        let Some(&top) = cluster.top_clock_speed_mhz.available() else {
            continue;
        };
        let points = monitor.cluster_clock_speed(index, TimeRange::Live).unwrap();
        match points.last().unwrap().value {
            Value::Available(speed) => {
                assert!(speed > 0.0 && speed <= top, "{speed} MHz, top {top} MHz")
            }
            ref other => assert_eq!(other, &Value::Unavailable(Unavailable::Resting)),
        }
    }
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
