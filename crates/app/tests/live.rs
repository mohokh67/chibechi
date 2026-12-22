//! Live suite: the core API against the real Platform on this Mac.

use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{BatteryDetail, Monitor, Point, Sensor, TimeRange, Unavailable, Value};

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
                value >= 0.0 && value < 2.0 * sensor.metric().unit.full_scale(),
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
