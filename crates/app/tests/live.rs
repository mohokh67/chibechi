//! Live suite: the core API against the real Platform on this Mac.

use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{Monitor, TimeRange, Unavailable, Value};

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
