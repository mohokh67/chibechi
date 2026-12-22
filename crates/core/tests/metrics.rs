//! What the user reads for a metric: its value, its Level, its legend and its
//! plain-words explanations.

use std::fs::File;
use std::io::BufReader;

use chibechi_core::{
    FakePlatform, Level, Monitor, TOTAL_CPU, TimeRange, Unavailable, Unit, Value, read_sample_file,
};

#[test]
fn total_cpu_reads_like_activity_monitor() {
    for (percent, text) in [
        (0.0, "0.0%"),
        (0.04, "0.0%"),
        (7.25, "7.2%"),
        (12.345, "12.3%"),
        (99.96, "100.0%"),
        (100.0, "100.0%"),
    ] {
        assert_eq!(TOTAL_CPU.format(&Value::Available(percent)), text);
    }
}

#[test]
fn an_unavailable_total_cpu_reads_as_unavailable_with_its_reason_not_zero() {
    let text = TOTAL_CPU.format(&Value::Unavailable(Unavailable::NeedsEarlierSample));

    assert_eq!(
        text,
        "Unavailable: not measured yet, ChiBeChi needs one more Sample"
    );
}

#[test]
fn total_cpu_turns_yellow_at_60_percent_and_red_at_90_percent() {
    for (percent, level) in [
        (0.0, Level::Green),
        (59.9, Level::Green),
        (60.0, Level::Yellow),
        (89.9, Level::Yellow),
        (90.0, Level::Red),
        (100.0, Level::Red),
    ] {
        assert_eq!(
            TOTAL_CPU.level(&Value::Available(percent)),
            Some(level),
            "{percent}%"
        );
    }
}

#[test]
fn an_unavailable_total_cpu_has_no_level() {
    assert_eq!(
        TOTAL_CPU.level(&Value::Unavailable(Unavailable::NotRecorded)),
        None
    );
}

#[test]
fn the_total_cpu_legend_names_each_level_and_its_range() {
    assert_eq!(
        TOTAL_CPU.legend(),
        [
            (Level::Green, String::from("Normal: under 60%")),
            (Level::Yellow, String::from("Busy: 60% to 90%")),
            (Level::Red, String::from("At its limit: 90% or more")),
        ]
    );
}

#[test]
fn recorded_total_cpu_points_get_a_level_once_measured() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/total_cpu.jsonl"
    );
    let samples = read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    for _ in 0..10 {
        monitor.take_sample();
    }

    let levels: Vec<Option<Level>> = monitor
        .total_cpu(TimeRange::Live)
        .unwrap()
        .iter()
        .map(|point| TOTAL_CPU.level(&point.value))
        .collect();

    assert_eq!(levels[0], None, "the first Sample has no measurement yet");
    assert!(levels[1..].iter().all(Option::is_some), "{levels:?}");
}

#[test]
fn percent_scale_marks_have_no_decimals() {
    assert_eq!(Unit::Percent.full_scale(), 100.0);
    assert_eq!(Unit::Percent.format_scale(0.0), "0%");
    assert_eq!(Unit::Percent.format_scale(75.0), "75%");
    assert_eq!(Unit::Percent.format_scale(100.0), "100%");
}

#[test]
fn total_cpu_has_a_one_sentence_summary_and_a_longer_explanation() {
    let summary = TOTAL_CPU.summary;
    assert!(summary.ends_with('.'), "{summary}");
    assert!(
        !summary.trim_end_matches('.').contains(". "),
        "the hover tooltip is one sentence: {summary}"
    );
    assert!(TOTAL_CPU.explanation.len() > summary.len());
}
