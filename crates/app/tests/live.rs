//! Live suite: the core API against the real Platform on this Mac.

use std::process::Command;
use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{
    BatteryDetail, Monitor, Point, Process, Sensor, TimeRange, Unavailable, Value,
};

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
fn every_sensor_is_measured_without_root_or_says_why() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();
    let newest = |points: Vec<Point>| points.last().unwrap().value.clone();

    let fans = match monitor.fan_count() {
        Value::Available(fans) => fans,
        Value::Unavailable(reason) => {
            assert_ne!(reason, Unavailable::NotRecorded);
            0
        }
    };
    let sensors = Sensor::TEMPERATURES
        .into_iter()
        .chain(Sensor::POWER)
        .chain((0..fans).map(Sensor::FanSpeed));
    for sensor in sensors {
        match newest(monitor.sensor(sensor, TimeRange::Live).unwrap()) {
            Value::Available(value) => assert!(
                value >= 0.0
                    && sensor
                        .metric()
                        .unit
                        .full_scale()
                        .is_none_or(|top| value < 2.0 * top),
                "{sensor:?} reads {value}"
            ),
            Value::Unavailable(reason) => assert!(
                !matches!(
                    reason,
                    Unavailable::NotRecorded | Unavailable::NeedsEarlierSample
                ),
                "{sensor:?}: {reason}"
            ),
        }
    }

    // A Mac mini or a CI runner has no battery; a laptop has a charge.
    match newest(
        monitor
            .battery(BatteryDetail::Charge, TimeRange::Live)
            .unwrap(),
    ) {
        Value::Available(percent) => assert!((0.0..=100.0).contains(&percent), "{percent}%"),
        Value::Unavailable(reason) => assert_eq!(reason, Unavailable::NoBattery),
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
