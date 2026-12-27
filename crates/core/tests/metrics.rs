//! What the user reads for a metric: its value, its Level, its legend and its
//! plain-words explanations.

use std::fs::File;
use std::io::BufReader;

use chibechi_core::{
    CONNECTION_BYTES_IN, CONNECTION_BYTES_OUT, DiskMetric, FakePlatform, GpuMetric, Level, Metric,
    Monitor, NetworkSpeed, NetworkTotal, PROCESS_CPU, PROCESS_DISK_READ, PROCESS_DISK_WRITE,
    PROCESS_DOWNLOAD, PROCESS_GPU, PROCESS_MEMORY, PROCESS_THREADS, PROCESS_UPLOAD, SPACE_USED,
    SsdMetric, TOTAL_CPU, TimeRange, Unavailable, Unit, Value, read_sample_file,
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
        Some([
            (Level::Green, String::from("Normal: under 60%")),
            (Level::Yellow, String::from("Busy: 60% to 90%")),
            (Level::Red, String::from("At its limit: 90% or more")),
        ])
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
    assert_eq!(Unit::Percent.full_scale(), Some(100.0));
    assert_eq!(Unit::Percent.format_scale(0.0), "0%");
    assert_eq!(Unit::Percent.format_scale(75.0), "75%");
    assert_eq!(Unit::Percent.format_scale(100.0), "100%");
}

#[test]
fn every_metric_has_a_one_sentence_summary_and_a_longer_explanation() {
    let gpu = GpuMetric::ALL.map(|metric| *metric.metric());
    let disk = DiskMetric::ALL.map(|metric| *metric.metric());
    let ssd = SsdMetric::ALL.map(|metric| *metric.metric());
    let network = NetworkSpeed::ALL
        .map(|speed| *speed.metric())
        .into_iter()
        .chain(NetworkTotal::ALL.map(|total| *total.metric()));
    let process = [
        PROCESS_CPU,
        PROCESS_MEMORY,
        PROCESS_GPU,
        PROCESS_DISK_READ,
        PROCESS_DISK_WRITE,
        PROCESS_DOWNLOAD,
        PROCESS_UPLOAD,
        PROCESS_THREADS,
    ];
    let metrics = [TOTAL_CPU, SPACE_USED]
        .into_iter()
        .chain(gpu)
        .chain(disk)
        .chain(ssd)
        .chain(network);
    for metric in metrics.chain(process) {
        let summary = metric.summary;
        assert!(summary.ends_with('.'), "{summary}");
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the hover tooltip is one sentence: {summary}"
        );
        assert!(metric.explanation.len() > summary.len(), "{}", metric.name);
    }
}

#[test]
fn process_cpu_reads_like_activity_monitor_and_can_pass_100_percent() {
    for (percent, text) in [(0.0, "0.0%"), (3.25, "3.2%"), (250.0, "250.0%")] {
        assert_eq!(PROCESS_CPU.format(&Value::Available(percent)), text);
    }
}

#[test]
fn memory_sizes_read_like_activity_monitor() {
    // Each pair was written by macOS 27.3's ByteCountFormatter in memory style.
    for (bytes, text) in [
        (0.0, "Zero KB"),
        (1.0, "1 byte"),
        (999.0, "999 bytes"),
        (1_000.0, "1,000 bytes"),
        (1_023.0, "1,023 bytes"),
        (1_024.0, "1 KB"),
        (1_536.0, "2 KB"),
        (2_560.0, "3 KB"),
        (1_000_000.0, "977 KB"),
        (1_048_063.0, "1,023 KB"),
        (1_048_064.0, "1 MB"),
        (1_310_720.0, "1.3 MB"),
        (12_345_678.0, "11.8 MB"),
        (104_857_599.0, "100 MB"),
        (999_500_000.0, "953.2 MB"),
        (1_072_693_248.0, "1,023 MB"),
        (1_073_216_512.0, "1,023.5 MB"),
        (1_073_741_823.0, "1 GB"),
        (1_100_585_369.0, "1.02 GB"),
        (1_207_959_552.0, "1.13 GB"),
        (1_234_567_890.0, "1.15 GB"),
        (1_283_457_024.0, "1.2 GB"),
        (34_359_738_368.0, "32 GB"),
        (1_098_437_885_952.0, "1,023 GB"),
        (1_649_267_441_664.0, "1.5 TB"),
        (1_125_899_906_842_624.0, "1 PB"),
    ] {
        assert_eq!(
            PROCESS_MEMORY.format(&Value::Available(bytes)),
            text,
            "{bytes} bytes"
        );
    }
}

#[test]
fn connection_bytes_read_like_finder_file_sizes() {
    // Each pair was written by macOS 27.3's ByteCountFormatter in file style.
    for (bytes, text) in [
        (0.0, "Zero KB"),
        (1.0, "1 byte"),
        (999.0, "999 bytes"),
        (1_000.0, "1 KB"),
        (1_499.0, "1 KB"),
        (1_500.0, "2 KB"),
        (999_499.0, "999 KB"),
        (999_500.0, "1 MB"),
        (1_234_567.0, "1.2 MB"),
        (12_345_678.0, "12.3 MB"),
        (999_949_999.0, "999.9 MB"),
        (999_950_000.0, "1 GB"),
        (1_100_000_000.0, "1.1 GB"),
        (1_234_567_890.0, "1.23 GB"),
        (1_500_000_000_000.0, "1.5 TB"),
        (1_000_000_000_000_000.0, "1 PB"),
    ] {
        for metric in [CONNECTION_BYTES_IN, CONNECTION_BYTES_OUT] {
            assert_eq!(
                metric.format(&Value::Available(bytes)),
                text,
                "{bytes} bytes"
            );
        }
    }
}

#[test]
fn counts_have_thousands_separators() {
    for (count, text) in [
        (0.0, "0"),
        (7.0, "7"),
        (999.0, "999"),
        (1_234.0, "1,234"),
        (1_234_567.0, "1,234,567"),
    ] {
        assert_eq!(PROCESS_THREADS.format(&Value::Available(count)), text);
    }
}

#[test]
fn units_without_a_fixed_top_let_a_chart_scale_to_its_data() {
    assert_eq!(Unit::MemorySize.full_scale(), None);
    assert_eq!(Unit::Count.full_scale(), None);
    assert_eq!(Unit::FileSize.full_scale(), None);
    assert_eq!(Unit::FileSizePerSecond.full_scale(), None);
}

#[test]
fn whole_percents_have_no_decimals() {
    assert_eq!(Unit::WholePercent.full_scale(), Some(100.0));
    for (percent, text) in [(0.0, "0%"), (75.25, "75%"), (99.5, "100%"), (130.0, "130%")] {
        assert_eq!(SPACE_USED.format(&Value::Available(percent)), text);
    }
}

/// How a value of `unit` reads.
fn reading(unit: Unit, value: f64) -> String {
    let metric = Metric {
        unit,
        ..PROCESS_CPU
    };
    metric.format(&Value::Available(value))
}

#[test]
fn clock_speeds_read_in_megahertz_under_1_ghz_and_in_gigahertz_above() {
    let unit = Unit::Megahertz { full_scale: 5000 };
    for (megahertz, text) in [
        (600.0, "600 MHz"),
        (999.4, "999 MHz"),
        (999.6, "1.00 GHz"),
        (1440.0, "1.44 GHz"),
        (4788.0, "4.79 GHz"),
    ] {
        assert_eq!(reading(unit, megahertz), text);
    }
    assert_eq!(unit.full_scale(), Some(5000.0));
    assert_eq!(unit.format_scale(600.0), "600 MHz");
    assert_eq!(unit.format_scale(2900.0), "2.9 GHz");
    assert_eq!(unit.format_scale(3000.0), "3 GHz");
}

#[test]
fn power_reads_in_watts_with_one_decimal() {
    let unit = Unit::Watts { full_scale: 40 };
    assert_eq!(reading(unit, 0.43), "0.4 W");
    assert_eq!(reading(unit, 15.0), "15.0 W");
    assert_eq!(unit.full_scale(), Some(40.0));
    assert_eq!(unit.format_scale(15.0), "15 W");
}

#[test]
fn load_averages_read_with_two_decimals_like_terminal_tools() {
    assert_eq!(reading(Unit::Decimal, 1.0693359375), "1.07");
    assert_eq!(reading(Unit::Decimal, 12.0), "12.00");
    assert_eq!(Unit::Decimal.full_scale(), None);
    assert_eq!(Unit::Decimal.format_scale(8.4), "8.4");
    assert_eq!(Unit::Decimal.format_scale(12.0), "12");
}

#[test]
fn a_metric_with_no_levels_has_no_level_and_no_legend() {
    let metrics: [Metric; 11] = [
        PROCESS_CPU,
        PROCESS_MEMORY,
        PROCESS_GPU,
        PROCESS_DISK_READ,
        PROCESS_DISK_WRITE,
        PROCESS_DOWNLOAD,
        PROCESS_UPLOAD,
        PROCESS_THREADS,
        *SsdMetric::DataWritten.metric(),
        CONNECTION_BYTES_IN,
        CONNECTION_BYTES_OUT,
    ];
    for metric in metrics {
        assert_eq!(
            metric.level(&Value::Available(1_000.0)),
            None,
            "{}",
            metric.name
        );
        assert_eq!(metric.legend(), None, "{}", metric.name);
    }
}

#[test]
fn an_unavailable_process_metric_reads_as_unavailable_with_its_reason_not_zero() {
    for metric in [
        PROCESS_CPU,
        PROCESS_MEMORY,
        PROCESS_GPU,
        PROCESS_DISK_READ,
        PROCESS_DISK_WRITE,
        PROCESS_DOWNLOAD,
        PROCESS_UPLOAD,
        PROCESS_THREADS,
    ] {
        assert_eq!(
            metric.format(&Value::Unavailable(Unavailable::NeedsHelper)),
            "Unavailable: needs the Helper"
        );
    }
}

/// The labels of a chart of `unit` whose highest point is `highest`, from the
/// bottom up.
fn scale_labels(unit: Unit, highest: f64) -> Vec<String> {
    let scale = unit.chart_scale(highest);
    scale.iter().map(|&line| unit.format_scale(line)).collect()
}

#[test]
fn a_chart_with_no_fixed_top_gets_a_round_scale_above_its_points() {
    let speed = Unit::FileSizePerSecond;
    let quiet = [
        "0 bytes/s",
        "1 KB/s",
        "2 KB/s",
        "3 KB/s",
        "4 KB/s",
        "5 KB/s",
    ];
    assert_eq!(scale_labels(speed, 0.0), quiet);
    assert_eq!(scale_labels(speed, 5_000.0), quiet);
    assert_eq!(
        scale_labels(speed, 312_400.0),
        [
            "0 bytes/s",
            "100 KB/s",
            "200 KB/s",
            "300 KB/s",
            "400 KB/s",
            "500 KB/s"
        ]
    );
}

#[test]
fn a_chart_of_memory_counts_in_1024s() {
    assert_eq!(
        scale_labels(Unit::MemorySize, 1.5 * 1024.0 * 1024.0),
        ["Zero KB", "512 KB", "1 MB", "1.5 MB", "2 MB"]
    );
}

#[test]
fn a_chart_with_a_full_scale_keeps_it() {
    assert_eq!(
        scale_labels(Unit::Percent, 3.0),
        ["0%", "20%", "40%", "60%", "80%", "100%"]
    );
}

/// A label that is rounded would name a value its line is not at, and two
/// lines could get the same label.
#[test]
fn the_labels_of_a_size_chart_name_exact_values() {
    for (unit, base) in [
        (Unit::FileSizePerSecond, 1000.0),
        (Unit::SystemMemorySize, 1024.0),
    ] {
        let mut highest = 1.0;
        while highest < 1e12 {
            for line in unit.chart_scale(highest) {
                let mut value = line;
                let mut steps = 0;
                while value >= base {
                    value /= base;
                    steps += 1;
                }
                // macOS writes bytes and KB whole, and MB with 1 decimal.
                let shown = if steps < 2 { value } else { value * 10.0 };
                assert!(
                    (shown - shown.round()).abs() < 1e-6,
                    "{} is not at {line} bytes",
                    unit.format_scale(line)
                );
            }
            highest *= 1.7;
        }
    }
}
