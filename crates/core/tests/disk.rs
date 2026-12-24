//! The Disk page and the per-Process disk columns through the core API, with
//! a FakePlatform that replays Samples recorded on an Apple Silicon Mac
//! without the Helper (10 Samples, one per second). While it recorded, one
//! Process of the user (python3.13) read and wrote about 16 MB each second.
//! The file keeps only that Process and launchd, a Protected Process.

use std::fs::File;
use std::io::BufReader;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Disk, DiskMetric, FakePlatform, Level, Monitor, Point, Process, ProcessColumn, Resource,
    SPACE_USED, Sample, SsdMetric, TimeRange, Timestamp, Unavailable, Value, Volume,
    read_sample_file, top_processes, write_sample_line,
};

fn recorded_samples() -> Vec<Sample> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/disk.jsonl");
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
fn disk_points(samples: &[Sample], metric: DiskMetric) -> Vec<Point> {
    samples
        .iter()
        .map(|sample| Point {
            timestamp: sample.timestamp,
            value: match metric {
                DiskMetric::ReadSpeed => sample.disk.read_bytes_per_second.clone(),
                DiskMetric::WriteSpeed => sample.disk.write_bytes_per_second.clone(),
            },
        })
        .collect()
}

fn find<'a>(processes: &'a [Process], name: &str) -> &'a Process {
    processes
        .iter()
        .find(|process| process.name == name)
        .unwrap_or_else(|| panic!("{name} is missing"))
}

/// A Sample at `seconds` with only `disk` measured.
fn sample_with(seconds: u64, disk: Disk) -> Sample {
    let mut sample = read_sample_file(&b"{\"timestamp\":0}\n"[..])
        .unwrap()
        .remove(0);
    sample.timestamp = Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds));
    sample.disk = disk;
    sample
}

#[test]
fn live_disk_speeds_add_each_new_sample() {
    let samples = recorded_samples();
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));

    for taken in 1..=samples.len() {
        monitor.take_sample();
        for metric in DiskMetric::ALL {
            assert_eq!(
                monitor.disk(metric, TimeRange::Live).unwrap(),
                disk_points(&samples[..taken], metric),
                "{metric:?}"
            );
        }
    }
}

#[test]
fn disk_speeds_from_the_first_sample_are_unavailable_not_zero() {
    let monitor = monitor_after(recorded_samples(), 1);

    for metric in DiskMetric::ALL {
        let points = monitor.disk(metric, TimeRange::Live).unwrap();
        assert_eq!(
            metric.metric().format(&points[0].value),
            "Unavailable: not measured yet, ChiBeChi needs one more Sample"
        );
        assert_eq!(metric.metric().level(&points[0].value), None);
    }
}

#[test]
fn recorded_disk_speeds_read_like_finder_with_a_level() {
    let samples = recorded_samples();
    let monitor = monitor_after(samples.clone(), samples.len());

    for metric in DiskMetric::ALL {
        let points = monitor.disk(metric, TimeRange::Live).unwrap();
        for point in &points[1..] {
            // The Process wrote and read about 16 MB/s: busy, but Normal.
            assert_eq!(metric.metric().level(&point.value), Some(Level::Green));
        }
    }
    let read = monitor
        .disk(DiskMetric::ReadSpeed, TimeRange::Live)
        .unwrap();
    let write = monitor
        .disk(DiskMetric::WriteSpeed, TimeRange::Live)
        .unwrap();
    assert_eq!(
        DiskMetric::ReadSpeed.metric().format(&read[1].value),
        "30.5 MB/s"
    );
    assert_eq!(
        DiskMetric::WriteSpeed.metric().format(&write[1].value),
        "17.7 MB/s"
    );
}

#[test]
fn a_process_that_reads_and_writes_shows_its_disk_speeds() {
    let monitor = monitor_after(recorded_samples(), 2);
    let processes = monitor.processes().unwrap();

    let python = find(processes, "python3.13");
    assert_eq!(
        ProcessColumn::DiskRead.text(python),
        Value::Available("14.5 MB/s".into())
    );
    assert_eq!(
        ProcessColumn::DiskWrite.text(python),
        Value::Available("15.7 MB/s".into())
    );

    // launchd is a Protected Process: its disk use needs the Helper, and is
    // never shown as 0.
    let launchd = find(processes, "launchd");
    for column in [ProcessColumn::DiskRead, ProcessColumn::DiskWrite] {
        assert_eq!(
            column.text(launchd),
            Value::Unavailable(Unavailable::NeedsHelper)
        );
    }
}

#[test]
fn process_disk_speeds_need_a_second_sample() {
    let monitor = monitor_after(recorded_samples(), 1);
    let python = find(monitor.processes().unwrap(), "python3.13");

    for column in [ProcessColumn::DiskRead, ProcessColumn::DiskWrite] {
        assert_eq!(
            column.text(python),
            Value::Unavailable(Unavailable::NeedsEarlierSample)
        );
    }
}

#[test]
fn top_processes_by_disk_rank_the_busiest_and_leave_hidden_ones_unranked() {
    let monitor = monitor_after(recorded_samples(), 5);
    let processes = monitor.processes().unwrap();

    for resource in [Resource::DiskRead, Resource::DiskWrite] {
        let top = top_processes(processes, resource, 5);
        let names: Vec<&str> = top
            .processes
            .iter()
            .map(|process| process.name.as_str())
            .collect();
        assert_eq!(names, ["python3.13"], "{resource:?}");
        assert_eq!(top.unranked, 1, "launchd is not ranked as if it used 0");
    }
    let top = top_processes(processes, Resource::DiskWrite, 5);
    assert_eq!(
        Resource::DiskWrite
            .metric()
            .format(Resource::DiskWrite.value(top.processes[0])),
        "15.4 MB/s"
    );
}

#[test]
fn each_volume_shows_its_used_and_free_space_like_finder() {
    let monitor = monitor_after(recorded_samples(), 1);

    let volumes = monitor.volumes().unwrap();

    assert_eq!(volumes.len(), 1);
    let startup = &volumes[0];
    assert_eq!(startup.name, "Macintosh HD");
    assert_eq!(startup.mount_point, "/");
    assert_eq!(
        startup.space_text(),
        "371.99 GB used of 494.33 GB, 122.34 GB free"
    );
    let used = startup.used_percent();
    assert_eq!(SPACE_USED.format(&used), "75%");
    assert_eq!(SPACE_USED.level(&used), Some(Level::Green));
}

#[test]
fn a_volume_turns_yellow_at_80_percent_used_and_red_under_10_percent_free() {
    let volume = |free_bytes: f64| Volume {
        name: "Backup".into(),
        mount_point: "/Volumes/Backup".into(),
        total_bytes: 1_000_000_000_000.0,
        free_bytes,
    };

    for (free_bytes, level, name) in [
        (201_000_000_000.0, Level::Green, "Plenty of room"),
        (200_000_000_000.0, Level::Yellow, "Filling up"),
        (100_000_000_001.0, Level::Yellow, "Filling up"),
        (100_000_000_000.0, Level::Red, "Almost full"),
        (0.0, Level::Red, "Almost full"),
    ] {
        let used = volume(free_bytes).used_percent();
        assert_eq!(SPACE_USED.level(&used), Some(level), "{free_bytes} free");
        assert_eq!(SPACE_USED.levels.unwrap().name(level), name);
    }
    assert_eq!(
        volume(40_000_000_000.0).space_text(),
        "960 GB used of 1 TB, 40 GB free"
    );
}

#[test]
fn ssd_health_shows_wear_level_and_total_data_written() {
    let monitor = monitor_after(recorded_samples(), 1);

    let ssds = monitor.ssds().unwrap();

    assert_eq!(ssds.len(), 1);
    let ssd = &ssds[0];
    assert_eq!(ssd.name, "APPLE SSD AP0512Z");
    let text = SsdMetric::ALL.map(|metric| metric.metric().format(metric.value(ssd)));
    assert_eq!(text, ["0%", "2.97 TB"]);
    let wear = SsdMetric::Wear;
    assert_eq!(wear.metric().level(wear.value(ssd)), Some(Level::Green));
    // How much writing is a lot differs by drive, so it has no Level.
    let written = SsdMetric::DataWritten;
    assert_eq!(written.metric().level(written.value(ssd)), None);
}

#[test]
fn ssd_health_that_macos_does_not_give_is_not_reported() {
    let disk = Disk {
        ssds: Value::Unavailable(Unavailable::NotReported),
        ..Disk::default()
    };
    let monitor = monitor_after(vec![sample_with(1, disk)], 1);

    let reason = monitor.ssds().unwrap_err();

    assert_eq!(reason, Unavailable::NotReported);
    assert_eq!(reason.to_string(), "this Mac does not report it");
}

#[test]
fn before_the_first_sample_volumes_and_ssds_are_not_measured_yet() {
    let monitor = Monitor::new(FakePlatform::new(Vec::new()));

    assert_eq!(monitor.volumes(), Err(Unavailable::NeedsEarlierSample));
    assert_eq!(monitor.ssds(), Err(Unavailable::NeedsEarlierSample));
}

#[test]
fn a_sample_saved_without_disk_data_shows_disk_values_as_not_recorded() {
    let line = br#"{"timestamp":1797845392180,"processes":{"available":[{"pid":1,"name":"launchd","user":"root"}]}}"#;
    let monitor = monitor_after(read_sample_file(&line[..]).unwrap(), 1);

    for metric in DiskMetric::ALL {
        let points = monitor.disk(metric, TimeRange::Live).unwrap();
        assert_eq!(
            points[0].value,
            Value::Unavailable(Unavailable::NotRecorded)
        );
    }
    assert_eq!(monitor.volumes(), Err(Unavailable::NotRecorded));
    assert_eq!(monitor.ssds(), Err(Unavailable::NotRecorded));
    let launchd = &monitor.processes().unwrap()[0];
    for column in [ProcessColumn::DiskRead, ProcessColumn::DiskWrite] {
        assert_eq!(
            column.text(launchd),
            Value::Unavailable(Unavailable::NotRecorded)
        );
    }
}

#[test]
fn samples_with_disk_data_read_back_unchanged() {
    let samples = recorded_samples();
    let mut file = Vec::new();
    for sample in &samples {
        write_sample_line(&mut file, sample).unwrap();
    }

    assert_eq!(read_sample_file(&file[..]).unwrap(), samples);
}

#[test]
fn disk_sizes_read_like_finder() {
    // Each pair was written by macOS 27.3's ByteCountFormatter in file style.
    for (bytes, text) in [
        (0.0, "Zero KB"),
        (1.0, "1 byte"),
        (2.0, "2 bytes"),
        (999.0, "999 bytes"),
        (1_000.0, "1 KB"),
        (1_499.0, "1 KB"),
        (1_500.0, "2 KB"),
        (2_500.0, "3 KB"),
        (999_499.0, "999 KB"),
        (999_500.0, "1 MB"),
        (1_050_000.0, "1.1 MB"),
        (12_345_678.0, "12.3 MB"),
        (99_950_000.0, "100 MB"),
        (999_949_999.0, "999.9 MB"),
        (999_950_000.0, "1 GB"),
        (1_005_000_000.0, "1.01 GB"),
        (1_234_567_890.0, "1.23 GB"),
        (494_384_795_648.0, "494.38 GB"),
        (999_995_000_000.0, "1 TB"),
        (1_100_000_000_000.0, "1.1 TB"),
        (45_200_000_000_000.0, "45.2 TB"),
        (1_000_000_000_000_000.0, "1 PB"),
    ] {
        assert_eq!(
            SsdMetric::DataWritten
                .metric()
                .format(&Value::Available(bytes)),
            text,
            "{bytes} bytes"
        );
    }
}

#[test]
fn disk_speeds_read_like_finder_sizes_per_second_with_zero_as_a_number() {
    for (bytes, text) in [
        (0.0, "0 bytes/s"),
        (0.4, "0 bytes/s"),
        (1.0, "1 byte/s"),
        (999.0, "999 bytes/s"),
        (14_515_991.6, "14.5 MB/s"),
        (2_714_927_046.7, "2.71 GB/s"),
    ] {
        assert_eq!(
            DiskMetric::ReadSpeed
                .metric()
                .format(&Value::Available(bytes)),
            text
        );
    }
}

#[test]
fn each_disk_legend_names_its_levels_and_their_ranges() {
    let speed = [
        (Level::Green, String::from("Normal: under 100 MB/s")),
        (Level::Yellow, String::from("Busy: 100 MB/s to 1 GB/s")),
        (Level::Red, String::from("Very busy: 1 GB/s or more")),
    ];
    for metric in DiskMetric::ALL {
        assert_eq!(metric.metric().legend(), Some(speed.clone()), "{metric:?}");
    }
    assert_eq!(
        SPACE_USED.legend(),
        Some([
            (Level::Green, String::from("Plenty of room: under 80%")),
            (Level::Yellow, String::from("Filling up: 80% to 90%")),
            (Level::Red, String::from("Almost full: 90% or more")),
        ])
    );
    assert_eq!(
        SsdMetric::Wear.metric().legend(),
        Some([
            (Level::Green, String::from("Healthy: under 80%")),
            (Level::Yellow, String::from("Getting worn: 80% to 100%")),
            (Level::Red, String::from("Past rated life: 100% or more")),
        ])
    );
    assert_eq!(SsdMetric::DataWritten.metric().legend(), None);
}

#[test]
fn disk_speed_charts_scale_to_their_data() {
    for metric in DiskMetric::ALL {
        assert_eq!(metric.metric().unit.full_scale(), None, "{metric:?}");
        assert_eq!(metric.metric().unit.format_scale(0.0), "0 bytes/s");
    }
}
