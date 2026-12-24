//! The GPU page and the per-Process GPU column through the core API, with a
//! FakePlatform that replays Samples recorded on an Apple Silicon Mac without
//! the Helper (8 Samples, one per second). The recording keeps two Protected
//! Processes: WindowServer, which draws the screen, and launchd, which never
//! uses the GPU.

use std::fs::File;
use std::io::BufReader;

use chibechi_core::{
    FakePlatform, GpuMetric, Level, Monitor, Point, ProcessColumn, Resource, Sample, TimeRange,
    Unavailable, Unit, Value, read_sample_file, top_processes,
};

fn recorded_samples() -> Vec<Sample> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/gpu.jsonl");
    read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap()
}

fn monitor_after(samples: Vec<Sample>, taken: usize) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    for _ in 0..taken {
        monitor.take_sample();
    }
    monitor
}

/// The chart points the user should see for `metric` in `samples`.
fn gpu_points(samples: &[Sample], metric: GpuMetric) -> Vec<Point> {
    samples
        .iter()
        .map(|sample| Point {
            timestamp: sample.timestamp,
            value: match metric {
                GpuMetric::Load => sample.gpu.load_percent.clone(),
                GpuMetric::ClockSpeed => sample.gpu.clock_mhz.clone(),
                GpuMetric::Power => sample.gpu.power_watts.clone(),
            },
        })
        .collect()
}

#[test]
fn live_gpu_charts_add_each_new_sample() {
    let samples = recorded_samples();
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));

    for taken in 1..=samples.len() {
        monitor.take_sample();
        for metric in GpuMetric::ALL {
            assert_eq!(
                monitor.gpu(metric, TimeRange::Live).unwrap(),
                gpu_points(&samples[..taken], metric),
                "{metric:?}"
            );
        }
    }
}

#[test]
fn gpu_values_from_the_first_sample_are_unavailable_not_zero() {
    let monitor = monitor_after(recorded_samples(), 1);

    for metric in GpuMetric::ALL {
        let points = monitor.gpu(metric, TimeRange::Live).unwrap();
        assert_eq!(
            points[0].value,
            Value::Unavailable(Unavailable::NeedsEarlierSample)
        );
        assert_eq!(
            metric.metric().format(&points[0].value),
            "Unavailable: not measured yet, ChiBeChi needs one more Sample"
        );
    }
}

#[test]
fn recorded_gpu_values_are_measured_from_the_second_sample_on() {
    let samples = recorded_samples();
    let monitor = monitor_after(samples.clone(), samples.len());

    for metric in GpuMetric::ALL {
        let points = monitor.gpu(metric, TimeRange::Live).unwrap();
        for point in &points[1..] {
            let value = point.value.available().unwrap();
            assert!(*value >= 0.0, "{metric:?}: {value}");
            assert!(metric.metric().level(&point.value).is_some(), "{metric:?}");
        }
    }
    let clock = monitor.gpu(GpuMetric::ClockSpeed, TimeRange::Live).unwrap();
    assert_eq!(
        GpuMetric::ClockSpeed.metric().format(&clock[1].value),
        "502 MHz",
        "the GPU's slowest working speed on this Mac's chip"
    );
}

#[test]
fn a_sample_saved_without_gpu_data_shows_gpu_values_as_not_recorded() {
    let line = br#"{"timestamp":1797845392180,"processes":{"available":[{"pid":1,"name":"launchd","user":"root"}]}}"#;
    let samples = read_sample_file(&line[..]).unwrap();
    let monitor = monitor_after(samples, 1);

    for metric in GpuMetric::ALL {
        let points = monitor.gpu(metric, TimeRange::Live).unwrap();
        assert_eq!(
            points[0].value,
            Value::Unavailable(Unavailable::NotRecorded)
        );
    }
    let launchd = &monitor.processes().unwrap()[0];
    assert_eq!(
        ProcessColumn::Gpu.text(launchd),
        Value::Unavailable(Unavailable::NotRecorded)
    );
}

#[test]
fn recorded_protected_processes_have_gpu_use_without_the_helper() {
    let samples = recorded_samples();
    let expected = samples[1].clone();
    let monitor = monitor_after(samples, 2);
    let processes = monitor.processes().unwrap();
    let window_server = processes
        .iter()
        .find(|process| process.name == "WindowServer")
        .unwrap();
    let launchd = processes
        .iter()
        .find(|process| process.name == "launchd")
        .unwrap();

    assert_eq!(
        ProcessColumn::Cpu.text(window_server),
        Value::Unavailable(Unavailable::NeedsHelper),
        "WindowServer is a Protected Process"
    );
    let recorded = expected.processes.available().unwrap();
    assert_eq!(window_server.gpu_percent, recorded[0].gpu_percent);
    assert!(*window_server.gpu_percent.available().unwrap() > 0.0);
    assert_eq!(
        ProcessColumn::Gpu.text(launchd),
        Value::Available("0.0%".into())
    );

    let top = top_processes(processes, Resource::Gpu, 5);
    assert_eq!(top.processes[0].name, "WindowServer");
    assert_eq!(top.unranked, 0);
}

#[test]
fn gpu_clock_speed_reads_in_whole_megahertz() {
    for (mhz, text) in [
        (0.0, "0 MHz"),
        (502.0, "502 MHz"),
        (1_398.4, "1,398 MHz"),
        (1_735.0, "1,735 MHz"),
    ] {
        assert_eq!(
            GpuMetric::ClockSpeed
                .metric()
                .format(&Value::Available(mhz)),
            text
        );
    }
}

#[test]
fn gpu_power_reads_in_watts_with_one_decimal() {
    for (watts, text) in [
        (0.0, "0.0 W"),
        (0.04, "0.0 W"),
        (4.25, "4.2 W"),
        (31.0, "31.0 W"),
    ] {
        assert_eq!(
            GpuMetric::Power.metric().format(&Value::Available(watts)),
            text
        );
    }
}

#[test]
fn each_gpu_legend_names_its_levels_and_their_ranges() {
    let legends = GpuMetric::ALL.map(|metric| metric.metric().legend().unwrap());

    assert_eq!(
        legends,
        [
            [
                (Level::Green, String::from("Normal: under 60%")),
                (Level::Yellow, String::from("Busy: 60% to 90%")),
                (Level::Red, String::from("At its limit: 90% or more")),
            ],
            [
                (Level::Green, String::from("Saving energy: under 750 MHz")),
                (Level::Yellow, String::from("Working: 750 MHz to 1,250 MHz")),
                (Level::Red, String::from("Working hard: 1,250 MHz or more")),
            ],
            [
                (Level::Green, String::from("Light: under 15 W")),
                (Level::Yellow, String::from("Heavy: 15 W to 30 W")),
                (Level::Red, String::from("Very heavy: 30 W or more")),
            ],
        ]
    );
}

#[test]
fn gpu_levels_turn_at_their_boundaries() {
    for (metric, value, level) in [
        (GpuMetric::Load, 59.9, Level::Green),
        (GpuMetric::Load, 60.0, Level::Yellow),
        (GpuMetric::Load, 90.0, Level::Red),
        (GpuMetric::ClockSpeed, 0.0, Level::Green),
        (GpuMetric::ClockSpeed, 750.0, Level::Yellow),
        (GpuMetric::ClockSpeed, 1_250.0, Level::Red),
        (GpuMetric::Power, 14.9, Level::Green),
        (GpuMetric::Power, 15.0, Level::Yellow),
        (GpuMetric::Power, 30.0, Level::Red),
    ] {
        assert_eq!(
            metric.metric().level(&Value::Available(value)),
            Some(level),
            "{metric:?} at {value}"
        );
    }
}

#[test]
fn gpu_charts_have_a_fixed_top() {
    let scales = GpuMetric::ALL.map(|metric| {
        let unit = metric.metric().unit;
        (
            unit.full_scale(),
            unit.format_scale(unit.full_scale().unwrap()),
        )
    });

    assert_eq!(
        scales,
        [
            (Some(100.0), String::from("100%")),
            (Some(2_000.0), String::from("2,000 MHz")),
            (Some(40.0), String::from("40 W")),
        ]
    );
    assert_eq!(Unit::Watts { full_scale: 40 }.format_scale(15.0), "15 W");
}
