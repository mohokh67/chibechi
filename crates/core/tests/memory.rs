//! The Memory page's metrics through the core API, with a FakePlatform that
//! replays Samples recorded on an Apple Silicon Mac with 32 GB of memory (12
//! Samples, one per second, without their Processes).

use std::fs::File;
use std::io::BufReader;

use chibechi_core::{
    FakePlatform, Level, MemoryMetric, MemoryPressure, Monitor, Point, Sample, TimeRange,
    Unavailable, Value, read_sample_file, write_sample_line,
};

/// Every memory metric.
const ALL: [MemoryMetric; 9] = [
    MemoryMetric::Physical,
    MemoryMetric::Used,
    MemoryMetric::App,
    MemoryMetric::Wired,
    MemoryMetric::Compressed,
    MemoryMetric::CachedFiles,
    MemoryMetric::SwapUsed,
    MemoryMetric::SwapActivity,
    MemoryMetric::Pressure,
];

fn recorded_samples() -> Vec<Sample> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/memory.jsonl");
    read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap()
}

/// A Monitor that has taken every one of `samples`.
fn monitor_with(samples: Vec<Sample>) -> Monitor<FakePlatform> {
    let count = samples.len();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    for _ in 0..count {
        monitor.take_sample();
    }
    monitor
}

/// The Live values of `metric`, oldest first.
fn values(monitor: &Monitor<FakePlatform>, metric: MemoryMetric) -> Vec<Value<f64>> {
    monitor
        .memory(metric, TimeRange::Live)
        .unwrap()
        .into_iter()
        .map(|point| point.value)
        .collect()
}

/// What the user reads for each Live value of `metric`, oldest first.
fn texts(monitor: &Monitor<FakePlatform>, metric: MemoryMetric) -> Vec<String> {
    values(monitor, metric)
        .iter()
        .map(|value| metric.metric().format(value))
        .collect()
}

fn number(value: &Value<f64>) -> f64 {
    *value.available().expect("the value is measured")
}

#[test]
fn memory_categories_read_like_activity_monitors_memory_summary() {
    let first = recorded_samples().remove(0);
    let monitor = monitor_with(vec![first]);

    let shown = MemoryMetric::CATEGORIES.map(|metric| {
        let metric_texts = texts(&monitor, metric);
        (metric.metric().name, metric_texts[0].clone())
    });

    assert_eq!(
        shown,
        [
            ("Physical memory", String::from("32.00 GB")),
            ("Memory used", String::from("16.42 GB")),
            ("App memory", String::from("9.31 GB")),
            ("Wired memory", String::from("3.64 GB")),
            ("Compressed memory", String::from("3.47 GB")),
            ("Cached files", String::from("12.78 GB")),
        ]
    );
}

#[test]
fn memory_used_is_app_wired_and_compressed_memory_together() {
    let monitor = monitor_with(recorded_samples());
    let series = |metric| values(&monitor, metric);
    let (used, app, wired, compressed, cached, physical) = (
        series(MemoryMetric::Used),
        series(MemoryMetric::App),
        series(MemoryMetric::Wired),
        series(MemoryMetric::Compressed),
        series(MemoryMetric::CachedFiles),
        series(MemoryMetric::Physical),
    );

    assert_eq!(used.len(), 12);
    for index in 0..used.len() {
        let parts = number(&app[index]) + number(&wired[index]) + number(&compressed[index]);
        assert_eq!(number(&used[index]), parts, "Sample {index}");
        // Cached files are not part of memory used, and both fit in the Mac.
        assert!(
            number(&used[index]) + number(&cached[index]) <= number(&physical[index]),
            "Sample {index}"
        );
    }
}

#[test]
fn live_memory_metrics_add_each_new_sample() {
    let samples = recorded_samples();
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));
    type Field = fn(&Sample) -> Value<f64>;
    let recorded_fields: [(MemoryMetric, Field); 6] = [
        (MemoryMetric::Physical, |s| s.memory.physical_bytes.clone()),
        (MemoryMetric::App, |s| s.memory.app_bytes.clone()),
        (MemoryMetric::Wired, |s| s.memory.wired_bytes.clone()),
        (MemoryMetric::Compressed, |s| {
            s.memory.compressed_bytes.clone()
        }),
        (MemoryMetric::CachedFiles, |s| {
            s.memory.cached_files_bytes.clone()
        }),
        (MemoryMetric::SwapUsed, |s| s.memory.swap_used_bytes.clone()),
    ];

    for taken in 1..=samples.len() {
        monitor.take_sample();
        for (metric, field) in recorded_fields {
            let recorded: Vec<Point> = samples[..taken]
                .iter()
                .map(|sample| Point {
                    timestamp: sample.timestamp,
                    value: field(sample),
                })
                .collect();
            assert_eq!(
                monitor.memory(metric, TimeRange::Live).unwrap(),
                recorded,
                "{metric:?}"
            );
        }
    }
}

#[test]
fn the_recorded_mac_had_normal_memory_pressure() {
    let monitor = monitor_with(recorded_samples());
    let pressure = MemoryMetric::Pressure.metric();

    let levels: Vec<Option<Level>> = values(&monitor, MemoryMetric::Pressure)
        .iter()
        .map(|value| pressure.level(value))
        .collect();

    assert_eq!(levels, [Some(Level::Green); 12]);
    assert_eq!(texts(&monitor, MemoryMetric::Pressure)[11], "Normal");
}

#[test]
fn memory_pressure_shows_the_level_macos_reports_over_time() {
    // macOS reports Warning and Critical only while the Mac is really short
    // of memory, which cannot be recorded on demand. So these are recorded
    // Samples with the pressure changed to what macOS reports then.
    let mut samples = recorded_samples();
    let reported = [
        Value::Available(MemoryPressure::Normal),
        Value::Available(MemoryPressure::Warning),
        Value::Available(MemoryPressure::Warning),
        Value::Available(MemoryPressure::Critical),
        Value::Unavailable(Unavailable::MacOsError(String::from(
            "unknown memory pressure level 8",
        ))),
        Value::Available(MemoryPressure::Normal),
    ];
    samples.truncate(reported.len());
    for (sample, pressure) in samples.iter_mut().zip(reported) {
        sample.memory.pressure = pressure;
    }
    let monitor = monitor_with(samples);
    let pressure = MemoryMetric::Pressure.metric();

    let levels: Vec<Option<Level>> = values(&monitor, MemoryMetric::Pressure)
        .iter()
        .map(|value| pressure.level(value))
        .collect();

    assert_eq!(
        levels,
        [
            Some(Level::Green),
            Some(Level::Yellow),
            Some(Level::Yellow),
            Some(Level::Red),
            None,
            Some(Level::Green),
        ]
    );
    assert_eq!(
        texts(&monitor, MemoryMetric::Pressure),
        [
            "Normal",
            "High",
            "High",
            "Very high",
            "Unavailable: macOS did not give this value (unknown memory pressure level 8)",
            "Normal",
        ]
    );
}

#[test]
fn the_memory_pressure_legend_names_each_level() {
    assert_eq!(
        MemoryMetric::Pressure.metric().legend(),
        Some([
            (Level::Green, String::from("Normal")),
            (Level::Yellow, String::from("High")),
            (Level::Red, String::from("Very high")),
        ])
    );
}

#[test]
fn memory_sizes_have_no_levels_because_macos_puts_free_memory_to_work() {
    for metric in MemoryMetric::CATEGORIES
        .into_iter()
        .chain(MemoryMetric::SWAP)
    {
        let metric = metric.metric();
        assert_eq!(metric.legend(), None, "{}", metric.name);
        assert_eq!(
            metric.level(&Value::Available(30e9)),
            None,
            "{}",
            metric.name
        );
        assert_eq!(metric.unit.full_scale(), None, "{}", metric.name);
    }
}

#[test]
fn swap_activity_from_the_first_sample_is_unavailable_not_zero() {
    let monitor = monitor_with(recorded_samples());

    let activity = values(&monitor, MemoryMetric::SwapActivity);

    assert_eq!(
        activity[0],
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    // The recorded Mac did not swap.
    assert!(
        activity[1..]
            .iter()
            .all(|value| value == &Value::Available(0.0))
    );
    assert_eq!(texts(&monitor, MemoryMetric::SwapActivity)[1], "0 bytes/s");
    assert_eq!(texts(&monitor, MemoryMetric::SwapUsed)[1], "0 bytes");
}

#[test]
fn swap_reads_like_activity_monitors_memory_summary() {
    // Each size was written by macOS 27.3's ByteCountFormatter in memory
    // style, with zeroPadsFractionDigits on and allowsNonnumericFormatting
    // off.
    let swap_used = MemoryMetric::SwapUsed.metric();
    let swap_activity = MemoryMetric::SwapActivity.metric();
    for (bytes, text) in [
        (0.0, "0 bytes"),
        (1.0, "1 byte"),
        (1_000.0, "1,000 bytes"),
        (1_536.0, "2 KB"),
        (1_000_000.0, "977 KB"),
        (12_345_678.0, "11.8 MB"),
        (104_857_599.0, "100.0 MB"),
        (1_073_741_823.0, "1.00 GB"),
        (1_283_457_024.0, "1.20 GB"),
        (3_328_599_654.0, "3.10 GB"),
        (19_421_773_824.0, "18.09 GB"),
        (34_359_738_368.0, "32.00 GB"),
        (1_649_267_441_664.0, "1.50 TB"),
    ] {
        assert_eq!(swap_used.format(&Value::Available(bytes)), text);
        assert_eq!(
            swap_activity.format(&Value::Available(bytes)),
            format!("{text}/s")
        );
    }
}

#[test]
fn an_unavailable_part_makes_memory_used_unavailable_not_smaller() {
    let mut sample = recorded_samples().remove(0);
    let reason = Unavailable::MacOsError(String::from("host_statistics64 returned 5"));
    sample.memory.wired_bytes = Value::Unavailable(reason.clone());
    let monitor = monitor_with(vec![sample]);

    assert_eq!(
        values(&monitor, MemoryMetric::Used),
        [Value::Unavailable(reason)]
    );
    assert_eq!(
        texts(&monitor, MemoryMetric::Used),
        ["Unavailable: macOS did not give this value (host_statistics64 returned 5)"]
    );
}

#[test]
fn a_sample_saved_without_memory_data_shows_every_memory_metric_as_not_recorded() {
    let samples = read_sample_file(&b"{\"timestamp\":1797845392180}\n"[..]).unwrap();
    let monitor = monitor_with(samples);

    for metric in ALL {
        assert_eq!(
            values(&monitor, metric),
            [Value::Unavailable(Unavailable::NotRecorded)],
            "{metric:?}"
        );
    }
}

#[test]
fn other_time_ranges_are_not_available_yet() {
    let monitor = monitor_with(recorded_samples());

    for metric in ALL {
        assert!(monitor.memory(metric, TimeRange::OneHour).is_err());
    }
}

#[test]
fn saved_memory_samples_read_back_unchanged() {
    let mut samples = recorded_samples();
    samples[1].memory.pressure = Value::Available(MemoryPressure::Critical);
    let mut file = Vec::new();
    for sample in &samples {
        write_sample_line(&mut file, sample).unwrap();
    }

    assert_eq!(read_sample_file(&file[..]).unwrap(), samples);
}

#[test]
fn every_memory_metric_has_a_one_sentence_summary_and_a_longer_explanation() {
    for metric in ALL {
        let metric = metric.metric();
        let summary = metric.summary;
        assert!(summary.ends_with('.'), "{summary}");
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the hover tooltip is one sentence: {summary}"
        );
        assert!(metric.explanation.len() > summary.len(), "{}", metric.name);
    }
}
