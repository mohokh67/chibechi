//! Live suite: the core API against the real Platform on this Mac.

use std::process::Command;
use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{DiskMetric, Monitor, Process, TimeRange, Unavailable, Value};

#[test]
fn total_cpu_is_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // macOS adds CPU ticks in bursts, with gaps of up to about a second, so
    // a Sample right after another may have no ticks to measure yet.
    let percent = (0..30)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(100));
            monitor.take_sample();
            let points = monitor.total_cpu(TimeRange::Live).unwrap();
            points.last().unwrap().value.available().copied()
        })
        .expect("a later Sample measures total CPU load");

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    assert!(
        (0.0..=100.0).contains(&percent),
        "{percent}% is out of range"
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
    for value in [
        &own.disk_read_bytes_per_second,
        &own.disk_write_bytes_per_second,
    ] {
        assert!(*value.available().expect("own disk use is measured") >= 0.0);
    }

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
        &launchd.disk_read_bytes_per_second,
        &launchd.disk_write_bytes_per_second,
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

#[test]
fn disk_speed_volumes_and_ssd_health_are_read_without_the_helper() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    for metric in DiskMetric::ALL {
        let points = monitor.disk(metric, TimeRange::Live).unwrap();
        assert_eq!(
            points[0].value,
            Value::Unavailable(Unavailable::NeedsEarlierSample)
        );
        let speed = *points[1].value.available().expect("the second Sample");
        assert!(speed >= 0.0, "{metric:?}: {speed}");
    }

    // The startup volume is mounted at "/" on every Mac.
    let volumes = monitor.volumes().unwrap();
    let startup = volumes
        .iter()
        .find(|volume| volume.mount_point == "/")
        .unwrap_or_else(|| panic!("no startup volume in {volumes:?}"));
    assert!(!startup.name.is_empty());
    assert!(startup.free_bytes > 0.0 && startup.free_bytes < startup.total_bytes);
    let used = *startup.used_percent().available().unwrap();
    assert!((0.0..=100.0).contains(&used), "{used}%");

    // A virtual Mac, such as a CI runner, may have no SSD that reports its
    // health.
    match monitor.ssds() {
        Ok(ssds) => {
            for ssd in ssds {
                assert!(!ssd.name.is_empty());
                let measured =
                    |value: &Value<f64>| *value.available().unwrap_or_else(|| panic!("{ssd:?}"));
                let wear = measured(&ssd.wear_percent);
                assert!((0.0..=255.0).contains(&wear), "{wear}%");
                assert!(measured(&ssd.data_written_bytes) > 0.0);
            }
        }
        Err(reason) => assert_eq!(reason, Unavailable::NotReported),
    }
}
