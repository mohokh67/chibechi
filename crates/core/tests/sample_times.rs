//! When Samples are due, with times given as input: no test waits for one.

use std::time::{Duration, Instant};

use chibechi_core::{
    CLOSED_INTERVAL, FakePlatform, IDLE_AFTER, IDLE_READ_INTERVAL, LIVE_SPAN, Monitor, SampleTimes,
    TimeRange, UpdateRate, read_is_due, read_sample_file, shortest_gap,
};

const SECOND: Duration = Duration::from_secs(1);

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// When each of `count` Samples began, counted from the first one. The Sample
/// `n` comes `late(n)` after it is due, and each takes `takes`.
fn began(
    interval: Duration,
    count: usize,
    takes: Duration,
    late: impl Fn(usize) -> Duration,
) -> Vec<Duration> {
    let start = Instant::now();
    let mut times = SampleTimes::starting(start);
    let mut due = start;
    (0..count)
        .map(|n| {
            let began = due + late(n);
            due = times.next_due(began, began + takes, interval);
            began - start
        })
        .collect()
}

/// How late macOS's timer can wake ChiBeChi for the Sample `n`: up to a tenth
/// of the wait, by a different part of it each time.
fn timer(interval: Duration) -> impl Fn(usize) -> Duration {
    move |n| interval / 10 * (n as u32 * 7 % 11) / 10
}

/// The time from each Sample to the next.
fn gaps(began: &[Duration]) -> impl Iterator<Item = Duration> {
    began.windows(2).map(|pair| pair[1] - pair[0])
}

#[test]
fn samples_are_one_interval_apart_on_average() {
    for interval in UpdateRate::ALL.map(UpdateRate::interval) {
        let late = timer(interval);
        // The first one at the start, and 60 after it.
        let began = began(interval, 61, ms(20), &late);

        assert_eq!(began[60], 60 * interval + late(60), "{interval:?}");
        for (n, began) in began.iter().enumerate() {
            assert_eq!(*began, n as u32 * interval + late(n), "{interval:?}");
        }
    }
}

#[test]
fn after_a_slow_sample_the_next_comes_at_the_next_whole_step() {
    let start = Instant::now();
    let mut times = SampleTimes::starting(start);

    let due = times.next_due(start, start + ms(3_400), SECOND);
    assert_eq!(due - start, 4 * SECOND);
    let due = times.next_due(due, due + ms(20), SECOND);
    assert_eq!(due - start, 5 * SECOND);
}

#[test]
fn after_a_long_stop_one_sample_comes_and_then_the_next_whole_steps() {
    // The Sample due at 3 s comes an hour and a bit late, as if the clock had
    // gone on while the Mac slept.
    let stop = Duration::from_secs(3_600) + ms(40);
    let began = began(SECOND, 6, ms(20), |n| {
        if n == 3 { stop } else { Duration::ZERO }
    });

    assert_eq!(began[3], 3 * SECOND + stop);
    assert_eq!(began[4..], [3_604 * SECOND, 3_605 * SECOND]);
}

#[test]
fn a_sample_that_would_come_too_soon_after_a_late_one_is_left_out() {
    let next_after = |late| {
        let began = began(SECOND, 3, ms(20), |n| if n == 1 { late } else { ms(0) });
        began[2]
    };
    assert_eq!(next_after(ms(100)), 2 * SECOND);
    assert_eq!(next_after(ms(150)), 2 * SECOND);
    assert_eq!(next_after(ms(151)), 3 * SECOND);

    // However late a Sample comes, at every rate.
    for interval in UpdateRate::ALL.map(UpdateRate::interval) {
        for percent in 0..300 {
            let late = |n| {
                if n % 3 == 1 {
                    interval * percent / 100
                } else {
                    ms(0)
                }
            };
            let began = began(interval, 9, ms(20), late);
            assert!(
                gaps(&began).all(|gap| gap >= shortest_gap(interval)),
                "{interval:?}, {percent}% late: {began:?}"
            );
        }
    }
}

#[test]
fn a_new_interval_counts_from_the_newest_sample() {
    let start = Instant::now();
    let mut times = SampleTimes::starting(start);
    let mut due = start;
    let mut next = |interval| {
        due = times.next_due(due + ms(50), due + ms(70), interval);
        due - start
    };

    // As when the window closes, and as when it opens during a Sample.
    assert_eq!(next(SECOND), SECOND);
    assert_eq!(next(CLOSED_INTERVAL), 6 * SECOND);
    assert_eq!(next(CLOSED_INTERVAL), 11 * SECOND);
    assert_eq!(next(SECOND), 12 * SECOND);
}

/// The time between the Samples that read a value which is read once in
/// [`IDLE_READ_INTERVAL`].
fn ages_at_each_read(began: &[Duration]) -> Vec<Duration> {
    let mut read_at = began[0];
    let mut ages = Vec::new();
    for &now in &began[1..] {
        if read_is_due(now - read_at, IDLE_READ_INTERVAL) {
            ages.push(now - read_at);
            read_at = now;
        }
    }
    ages
}

#[test]
fn a_value_read_once_in_5_seconds_never_waits_one_more_sample() {
    // How many Samples from one read to the next, at each rate.
    let expected = [(ms(500), 9), (SECOND, 5), (2 * SECOND, 3), (5 * SECOND, 1)];
    for (interval, samples) in expected {
        let began = began(interval, 200, ms(20), timer(interval));
        let ages = ages_at_each_read(&began);

        assert_eq!(ages.len(), 199 / samples as usize, "{interval:?}");
        let longest = samples * interval + interval / 10;
        assert!(ages.iter().all(|age| *age <= longest), "{interval:?}");
    }
}

#[test]
fn with_the_window_closed_every_sample_makes_the_reads_of_every_5_seconds() {
    // Also around a late Sample.
    for percent in 0..300 {
        let late = |n| CLOSED_INTERVAL * if n == 4 { percent } else { n as u32 % 10 } / 100;
        let began = began(CLOSED_INTERVAL, 12, ms(20), late);
        assert_eq!(ages_at_each_read(&began).len(), 11, "{percent}% late");
    }
}

#[test]
fn a_process_counts_as_idle_after_one_quiet_second_not_two() {
    let began = began(SECOND, 60, ms(20), timer(SECOND));
    assert!(gaps(&began).all(|gap| gap >= shortest_gap(IDLE_AFTER)));
    // At the 0.5 second rate it still takes two Samples.
    assert!(ms(550) < shortest_gap(IDLE_AFTER));
}

#[test]
fn with_the_window_closed_no_10_second_point_of_history_is_empty() {
    const POINT: u128 = 10_000;
    // The first Sample can come at any moment of a point.
    for start in (0..10_000).step_by(100).map(ms) {
        let late = timer(CLOSED_INTERVAL);
        let began = began(CLOSED_INTERVAL, 100, ms(20), late);
        let mut samples = [0; 49];
        for time in began {
            if let Some(count) = samples.get_mut(((start + time).as_millis() / POINT) as usize) {
                *count += 1;
            }
        }
        // The first point starts before the first Sample. A Sample that comes
        // late across the end of a point counts for the next one.
        let samples = &samples[1..];
        assert!(
            samples.iter().all(|count| (1..=3).contains(count)),
            "{start:?}"
        );
        assert!(
            (95..=97).contains(&samples.iter().sum::<i32>()),
            "{start:?}"
        );
    }
}

#[test]
fn a_live_chart_has_the_same_number_of_points_at_every_sample() {
    let day = Duration::from_secs(20_000 * 24 * 60 * 60);
    for interval in UpdateRate::ALL.map(UpdateRate::interval) {
        let count = 3 * (LIVE_SPAN.as_millis() / interval.as_millis()) as usize;
        let lines: String = began(interval, count, ms(20), timer(interval))
            .into_iter()
            .map(|time| format!("{{\"timestamp\":{}}}\n", (day + time).as_millis()))
            .collect();
        let samples = read_sample_file(lines.as_bytes()).unwrap();
        let mut monitor = Monitor::new(FakePlatform::new(samples));
        let points: Vec<usize> = (0..count)
            .map(|_| {
                monitor.take_sample();
                monitor.total_cpu(TimeRange::Live).unwrap().len()
            })
            .collect();

        let full = &points[count / 2..];
        assert!(
            full.iter().all(|len| *len == full[0]),
            "{interval:?}: {full:?}"
        );
        assert!(full[0] > count / 3, "{interval:?}: the chart is full");
    }
}
