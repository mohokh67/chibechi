//! Total CPU through the core API, with a FakePlatform that replays Samples
//! recorded on an Apple Silicon Mac (70 Samples, one per second).

use std::fs::File;
use std::io::BufReader;
use std::time::Duration;

use chibechi_core::{
    FakePlatform, LIVE_SPAN, Monitor, Point, QueryError, Sample, TimeRange, Unavailable, Value,
    read_sample_file, write_sample_line,
};

fn recorded_samples() -> Vec<Sample> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/total_cpu.jsonl"
    );
    read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap()
}

/// The total CPU chart points the user should see for `samples`.
fn total_cpu_points<'a>(samples: impl IntoIterator<Item = &'a Sample>) -> Vec<Point> {
    samples
        .into_iter()
        .map(|sample| Point {
            timestamp: sample.timestamp,
            value: sample.cpu.total_load_percent.clone(),
        })
        .collect()
}

#[test]
fn live_total_cpu_adds_each_new_sample() {
    let samples = recorded_samples();
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));

    for taken in 1..=10 {
        monitor.take_sample();
        assert_eq!(
            monitor.total_cpu(TimeRange::Live).unwrap(),
            total_cpu_points(&samples[..taken])
        );
    }
}

#[test]
fn total_cpu_from_the_first_sample_is_unavailable_not_zero() {
    let mut monitor = Monitor::new(FakePlatform::new(recorded_samples()));
    monitor.take_sample();

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(points.len(), 1);
    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
}

#[test]
fn live_total_cpu_keeps_only_the_last_60_seconds() {
    let samples = recorded_samples();
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));
    for _ in &samples {
        monitor.take_sample();
    }

    // The Sample 60 steps back counts too, although timers made it 60.2
    // seconds old. The one before it does not.
    let newest = samples.last().unwrap().timestamp;
    let last_60_seconds: Vec<&Sample> = samples
        .iter()
        .filter(|sample| {
            newest.duration_since(sample.timestamp) <= LIVE_SPAN + Duration::from_millis(750)
        })
        .collect();
    assert_eq!(last_60_seconds.len(), 61);
    assert!(last_60_seconds.len() < samples.len());
    assert_eq!(
        monitor.total_cpu(TimeRange::Live).unwrap(),
        total_cpu_points(last_60_seconds)
    );
}

#[test]
fn live_total_cpu_shows_the_samples_taken_while_the_window_was_closed_as_they_were() {
    // A Sample every 5 seconds, then the window opens and they come each second.
    let samples: Vec<Sample> = recorded_samples()
        .into_iter()
        .enumerate()
        .filter(|(index, _)| *index >= 50 || index % 5 == 0)
        .map(|(_, sample)| sample)
        .collect();
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));
    for _ in &samples {
        monitor.take_sample();
    }

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    let newest = samples.last().unwrap().timestamp;
    let last_60_seconds: Vec<&Sample> = samples
        .iter()
        .filter(|sample| newest.duration_since(sample.timestamp) <= LIVE_SPAN)
        .collect();
    assert!(
        last_60_seconds[0].timestamp < samples[10].timestamp,
        "the chart reaches back into the time with the window closed"
    );
    assert_eq!(points, total_cpu_points(last_60_seconds));
}

#[test]
fn past_time_ranges_need_history() {
    // A Monitor without History, as when ChiBeChi cannot open it.
    let mut monitor = Monitor::new(FakePlatform::new(recorded_samples()));
    monitor.take_sample();

    for range in [
        TimeRange::OneHour,
        TimeRange::TwentyFourHours,
        TimeRange::ThirtyDays,
    ] {
        let error = monitor.total_cpu(range).unwrap_err();
        assert_eq!(error, QueryError::NoHistory);
        assert!(error.to_string().contains("Live data only"), "{error}");
    }
}

#[test]
fn a_sample_saved_without_cpu_data_shows_total_cpu_as_not_recorded() {
    let samples = read_sample_file(&b"{\"timestamp\":1797845392180}\n"[..]).unwrap();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NotRecorded)
    );
}

#[test]
fn saved_samples_read_back_unchanged() {
    let samples = recorded_samples();
    let mut file = Vec::new();
    for sample in &samples {
        write_sample_line(&mut file, sample).unwrap();
    }

    assert_eq!(read_sample_file(&file[..]).unwrap(), samples);
}
