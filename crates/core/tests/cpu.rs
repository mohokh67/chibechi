//! The CPU page through the core API, with a FakePlatform that replays
//! Samples recorded on an M6 Mac mini (one performance and one efficiency
//! cluster of 6 cores each, 20 Samples, one per second). Its IOReport has
//! no CPU energy counter, so CPU power is not reported in them.

use std::fs::File;
use std::io::BufReader;

use chibechi_core::{
    CLUSTER_LOAD, ClusterKind, CpuCluster, CpuDetail, FakePlatform, Level, LoadAverage, Metric,
    Monitor, Point, QueryError, Sample, TOTAL_CPU, TimeRange, Unavailable, Value, cluster_names,
    read_sample_file,
};

const SAMPLE_COUNT: usize = 20;

fn recorded_samples() -> Vec<Sample> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cpu.jsonl");
    let samples = read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap();
    assert_eq!(samples.len(), SAMPLE_COUNT);
    samples
}

/// A Monitor that has taken the first `count` recorded Samples.
fn monitor_after(count: usize) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(FakePlatform::new(recorded_samples()));
    for _ in 0..count {
        monitor.take_sample();
    }
    monitor
}

/// The clusters a recorded Sample holds.
fn clusters(sample: &Sample) -> &[CpuCluster] {
    sample
        .cpu
        .clusters
        .available()
        .expect("every recorded Sample has the clusters")
}

#[test]
fn performance_cores_and_efficiency_cores_show_as_separate_clusters() {
    let monitor = monitor_after(SAMPLE_COUNT);
    let clusters = monitor.cpu_clusters().unwrap();

    assert_eq!(
        cluster_names(clusters),
        ["Performance cluster", "Efficiency cluster"]
    );
    assert_eq!(clusters[0].kind, ClusterKind::Performance);
    assert_eq!(clusters[1].kind, ClusterKind::Efficiency);
    let numbers = |cluster: &CpuCluster| -> Vec<u32> {
        cluster.cores.iter().map(|core| core.number).collect()
    };
    assert_eq!(numbers(&clusters[0]), [6, 7, 8, 9, 10, 11]);
    assert_eq!(numbers(&clusters[1]), [0, 1, 2, 3, 4, 5]);
}

#[test]
fn clusters_of_one_kind_are_numbered() {
    let mut clusters = monitor_after(1).cpu_clusters().unwrap().to_vec();
    clusters.insert(1, clusters[0].clone());

    assert_eq!(
        cluster_names(&clusters),
        [
            "Performance cluster 1",
            "Performance cluster 2",
            "Efficiency cluster"
        ]
    );
}

#[test]
fn core_loads_from_the_first_sample_are_unavailable_not_zero() {
    let monitor = monitor_after(1);

    for cluster in monitor.cpu_clusters().unwrap() {
        for core in &cluster.cores {
            assert_eq!(
                core.load_percent,
                Value::Unavailable(Unavailable::NeedsEarlierSample)
            );
        }
        assert_eq!(
            CLUSTER_LOAD.format(&cluster.load()),
            "Unavailable: not measured yet, ChiBeChi needs one more Sample"
        );
        assert_eq!(CLUSTER_LOAD.level(&cluster.load()), None);
    }
}

#[test]
fn every_core_load_is_measured_from_the_second_sample() {
    let mut monitor = monitor_after(1);

    for _ in 1..SAMPLE_COUNT {
        monitor.take_sample();
        for cluster in monitor.cpu_clusters().unwrap() {
            for core in &cluster.cores {
                let load = *core
                    .load_percent
                    .available()
                    .unwrap_or_else(|| panic!("core {} is not measured", core.number));
                assert!(
                    (0.0..=100.0).contains(&load),
                    "core {}: {load}%",
                    core.number
                );
            }
        }
    }
}

#[test]
fn cluster_load_is_the_average_of_its_core_loads() {
    let monitor = monitor_after(SAMPLE_COUNT);
    let clusters = monitor.cpu_clusters().unwrap();

    for cluster in clusters {
        let loads: Vec<f64> = cluster
            .cores
            .iter()
            .map(|core| *core.load_percent.available().unwrap())
            .collect();
        let average = loads.iter().sum::<f64>() / loads.len() as f64;
        assert_eq!(cluster.load(), Value::Available(average));
    }
    let efficiency = clusters[1].load();
    assert_eq!(CLUSTER_LOAD.format(&efficiency), "4.0%");
    assert_eq!(CLUSTER_LOAD.level(&efficiency), Some(Level::Green));
}

#[test]
fn each_cluster_clock_speed_follows_the_samples_over_time() {
    let samples = recorded_samples();
    let monitor = monitor_after(SAMPLE_COUNT);

    for (index, cluster) in monitor.cpu_clusters().unwrap().iter().enumerate() {
        let expected: Vec<Point> = samples
            .iter()
            .map(|sample| Point {
                timestamp: sample.timestamp,
                value: clusters(sample)[index].clock_speed_mhz.clone(),
            })
            .collect();
        let points = monitor.cluster_clock_speed(index, TimeRange::Live).unwrap();
        assert_eq!(points, expected);

        let top = *cluster.top_clock_speed_mhz.available().unwrap();
        for point in &points {
            if let Value::Available(speed) = point.value {
                assert!(speed > 0.0 && speed <= top, "{speed} MHz, top {top} MHz");
            }
        }
    }
}

#[test]
fn clock_speed_reads_in_gigahertz_with_a_level_for_its_cluster() {
    let monitor = monitor_after(SAMPLE_COUNT);
    let clusters = monitor.cpu_clusters().unwrap();

    let newest = |index: usize| {
        let points = monitor.cluster_clock_speed(index, TimeRange::Live).unwrap();
        points.last().unwrap().value.clone()
    };
    let performance = clusters[0].clock_speed_metric();
    assert_eq!(performance.format(&newest(0)), "2.91 GHz");
    assert_eq!(performance.level(&newest(0)), Some(Level::Yellow));
    let efficiency = clusters[1].clock_speed_metric();
    assert_eq!(efficiency.format(&newest(1)), "1.16 GHz");
    assert_eq!(efficiency.level(&newest(1)), Some(Level::Green));
}

#[test]
fn clock_speed_levels_and_chart_top_follow_each_cluster_top_speed() {
    let monitor = monitor_after(1);
    let clusters = monitor.cpu_clusters().unwrap();

    let performance = clusters[0].clock_speed_metric();
    assert_eq!(performance.unit.full_scale(), Some(4788.0));
    assert_eq!(
        performance.legend(),
        Some([
            (Level::Green, String::from("Saving power: under 2.9 GHz")),
            (Level::Yellow, String::from("Fast: 2.9 GHz to 4.3 GHz")),
            (Level::Red, String::from("Top speed: 4.3 GHz or more")),
        ])
    );
    let efficiency = clusters[1].clock_speed_metric();
    assert_eq!(efficiency.unit.full_scale(), Some(2940.0));
    assert_eq!(
        efficiency.legend(),
        Some([
            (Level::Green, String::from("Saving power: under 1.8 GHz")),
            (Level::Yellow, String::from("Fast: 1.8 GHz to 2.6 GHz")),
            (Level::Red, String::from("Top speed: 2.6 GHz or more")),
        ])
    );
}

#[test]
fn a_cluster_that_rested_since_the_previous_sample_has_no_clock_speed_not_zero() {
    let monitor = monitor_after(SAMPLE_COUNT);
    let performance = &monitor.cpu_clusters().unwrap()[0];

    // In the third Sample every performance core rested.
    let points = monitor.cluster_clock_speed(0, TimeRange::Live).unwrap();
    assert_eq!(points[2].value, Value::Unavailable(Unavailable::Resting));
    assert_eq!(
        performance.clock_speed_metric().format(&points[2].value),
        "Unavailable: the cores rested the whole time"
    );
}

#[test]
fn user_and_system_load_add_up_to_total_load() {
    let monitor = monitor_after(SAMPLE_COUNT);
    let total = monitor.total_cpu(TimeRange::Live).unwrap();
    let user = monitor.cpu(CpuDetail::UserLoad, TimeRange::Live).unwrap();
    let system = monitor.cpu(CpuDetail::SystemLoad, TimeRange::Live).unwrap();

    for points in [&user, &system] {
        assert_eq!(
            points[0].value,
            Value::Unavailable(Unavailable::NeedsEarlierSample)
        );
    }
    for ((total, user), system) in total.iter().zip(&user).zip(&system).skip(1) {
        let total = total.value.available().unwrap();
        let user = user.value.available().unwrap();
        let system = system.value.available().unwrap();
        assert!((user + system - total).abs() < 1e-9, "{user} + {system}");
    }
    let newest = user.last().unwrap();
    assert_eq!(CpuDetail::UserLoad.metric().format(&newest.value), "1.3%");
}

#[test]
fn load_average_shows_the_last_1_5_and_15_minutes() {
    let monitor = monitor_after(SAMPLE_COUNT);

    let Value::Available(load) = monitor.load_average() else {
        panic!("the load average is measured from the first Sample");
    };
    assert_eq!(
        load,
        LoadAverage {
            one_minute: 1.0693359375,
            five_minutes: 1.4345703125,
            fifteen_minutes: 1.38330078125,
        }
    );
    let metric = monitor.load_average_metric();
    let text = [load.one_minute, load.five_minutes, load.fifteen_minutes]
        .map(|load| metric.format(&Value::Available(load)));
    assert_eq!(text, ["1.07", "1.43", "1.38"]);
}

#[test]
fn load_average_levels_follow_the_number_of_cores() {
    let metric = monitor_after(1).load_average_metric();

    // 12 cores: busy from 70% of them, overloaded with more work than cores.
    assert_eq!(
        metric.legend(),
        Some([
            (Level::Green, String::from("Normal: under 8.4")),
            (Level::Yellow, String::from("Busy: 8.4 to 12")),
            (Level::Red, String::from("Overloaded: 12 or more")),
        ])
    );
    assert_eq!(metric.level(&Value::Available(1.07)), Some(Level::Green));
    assert_eq!(metric.level(&Value::Available(12.5)), Some(Level::Red));
}

#[test]
fn cpu_power_this_mac_does_not_report_reads_as_unavailable_not_zero() {
    let monitor = monitor_after(SAMPLE_COUNT);
    let points = monitor.cpu(CpuDetail::Power, TimeRange::Live).unwrap();

    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    for point in &points[1..] {
        assert_eq!(
            CpuDetail::Power.metric().format(&point.value),
            "Unavailable: this Mac does not report it"
        );
    }
}

#[test]
fn every_cpu_page_metric_has_a_tooltip_an_explanation_and_levels() {
    let monitor = monitor_after(SAMPLE_COUNT);
    let clusters = monitor.cpu_clusters().unwrap();
    let mut metrics: Vec<Metric> = vec![
        TOTAL_CPU,
        *CpuDetail::UserLoad.metric(),
        *CpuDetail::SystemLoad.metric(),
        *CpuDetail::Power.metric(),
        CLUSTER_LOAD,
        monitor.load_average_metric(),
    ];
    metrics.extend(clusters.iter().map(CpuCluster::clock_speed_metric));

    for metric in metrics {
        let summary = metric.summary;
        assert!(summary.ends_with('.'), "{summary}");
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the hover tooltip is one sentence: {summary}"
        );
        assert!(metric.explanation.len() > summary.len(), "{}", metric.name);
        assert!(metric.legend().is_some(), "{} has Levels", metric.name);
    }
}

#[test]
fn a_sample_saved_before_cpu_details_shows_them_as_not_recorded() {
    let line = br#"{"timestamp":1797845392180,"cpu":{"total_load_percent":{"available":5.0}}}"#;
    let mut monitor = Monitor::new(FakePlatform::new(read_sample_file(&line[..]).unwrap()));
    monitor.take_sample();

    let not_recorded = Value::Unavailable(Unavailable::NotRecorded);
    assert_eq!(monitor.cpu_clusters(), Err(Unavailable::NotRecorded));
    assert_eq!(
        monitor.load_average(),
        Value::Unavailable(Unavailable::NotRecorded)
    );
    for detail in [CpuDetail::UserLoad, CpuDetail::SystemLoad, CpuDetail::Power] {
        let points = monitor.cpu(detail, TimeRange::Live).unwrap();
        assert_eq!(points[0].value, not_recorded);
    }
    let points = monitor.cluster_clock_speed(0, TimeRange::Live).unwrap();
    assert_eq!(points[0].value, not_recorded);
}

#[test]
fn cpu_details_over_other_time_ranges_are_not_available_yet() {
    let monitor = monitor_after(1);

    let range = TimeRange::OneHour;
    assert_eq!(
        monitor.cpu(CpuDetail::UserLoad, range),
        Err(QueryError::NotAvailableYet(range))
    );
    assert_eq!(
        monitor.cluster_clock_speed(0, range),
        Err(QueryError::NotAvailableYet(range))
    );
}
