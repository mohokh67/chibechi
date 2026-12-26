//! The Network page through the core API with a FakePlatform: download and
//! upload speed over time, what the Mac and each Network Interface moved
//! since ChiBeChi started, and the network use of each Process.
//!
//! The recorded Samples come from `network.jsonl`, taken on macOS 27.3 while
//! `curl` (a Process of the user's own) downloaded at about 400 KB/s, over
//! Wi-Fi with a VPN on. The other Samples are built here, shaped like them.

use std::fs::File;
use std::io::BufReader;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    FakePlatform, InterfaceKind, Level, Monitor, Network, NetworkInterface, NetworkSpeed,
    NetworkTotal, Resource, Sample, TimeRange, Timestamp, Unavailable, Value, read_sample_file,
    top_processes,
};

fn recorded_samples() -> Vec<Sample> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/network.jsonl");
    read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap()
}

/// A Monitor that has taken every Sample in `samples`.
fn monitor_after(samples: Vec<Sample>) -> Monitor<FakePlatform> {
    let count = samples.len();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    for _ in 0..count {
        monitor.take_sample();
    }
    monitor
}

/// The interface `id` of a Sample that has interfaces.
fn interface<'a>(sample: &'a Sample, id: &str) -> &'a NetworkInterface {
    let Value::Available(interfaces) = &sample.network.interfaces else {
        panic!("the Sample has no interfaces");
    };
    interfaces
        .iter()
        .find(|interface| interface.id == id)
        .unwrap()
}

fn available(value: &Value<f64>) -> f64 {
    *value.available().unwrap()
}

/// A connected interface with byte counters but no speed yet.
fn counters(id: &str, kind: InterfaceKind, received: f64, sent: f64) -> NetworkInterface {
    NetworkInterface {
        id: id.into(),
        name: id.into(),
        kind,
        received_bytes: Value::Available(received),
        sent_bytes: Value::Available(sent),
        download_bytes_per_second: Value::Unavailable(Unavailable::NeedsEarlierSample),
        upload_bytes_per_second: Value::Unavailable(Unavailable::NeedsEarlierSample),
    }
}

/// `interface` with its speeds, in bytes per second.
fn speeds(interface: NetworkInterface, download: f64, upload: f64) -> NetworkInterface {
    NetworkInterface {
        download_bytes_per_second: Value::Available(download),
        upload_bytes_per_second: Value::Available(upload),
        ..interface
    }
}

fn sample(seconds: u64, interfaces: Value<Vec<NetworkInterface>>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
        cpu: Default::default(),
        gpu: Default::default(),
        disk: Default::default(),
        processes: Value::Available(Vec::new()),
        memory: Default::default(),
        network: Network {
            interfaces,
            ..Default::default()
        },
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Default::default(),
        sockets: Default::default(),
    }
}

fn values(points: &[chibechi_core::Point]) -> Vec<Value<f64>> {
    points.iter().map(|point| point.value.clone()).collect()
}

#[test]
fn recorded_speed_over_time_is_the_wifi_speed_with_the_vpn_left_out() {
    let samples = recorded_samples();
    let monitor = monitor_after(samples.clone());

    for speed in NetworkSpeed::ALL {
        let wifi_speed = |interface: &NetworkInterface| match speed {
            NetworkSpeed::Download => interface.download_bytes_per_second.clone(),
            NetworkSpeed::Upload => interface.upload_bytes_per_second.clone(),
        };
        let points = monitor.network_speed(speed, TimeRange::Live).unwrap();

        assert_eq!(points.len(), samples.len());
        assert_eq!(
            points[0].value,
            Value::Unavailable(Unavailable::NeedsEarlierSample),
            "the first Sample has no speed yet"
        );
        // Wi-Fi is the only interface besides the VPN, whose data also
        // crossed Wi-Fi and would count twice.
        let expected: Vec<Value<f64>> = samples
            .iter()
            .map(|sample| wifi_speed(interface(sample, "en1")))
            .collect();
        assert_eq!(values(&points), expected, "{speed:?}");
    }
}

#[test]
fn recorded_totals_are_what_the_wifi_counters_moved_since_the_first_sample() {
    let samples = recorded_samples();
    let (first, last) = (&samples[0], samples.last().unwrap());
    let (before, after) = (interface(first, "en1"), interface(last, "en1"));
    let received = available(&after.received_bytes) - available(&before.received_bytes);
    let sent = available(&after.sent_bytes) - available(&before.sent_bytes);
    let monitor = monitor_after(samples.clone());

    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Available(received)
    );
    assert_eq!(
        monitor.network_total(NetworkTotal::Uploaded),
        Value::Available(sent)
    );
    assert!(received > 0.0);
}

#[test]
fn recorded_interfaces_show_their_names_speeds_and_totals_vpn_included() {
    let samples = recorded_samples();
    let last = samples.last().unwrap().clone();
    let monitor = monitor_after(samples.clone());

    let interfaces = monitor.network_interfaces().unwrap();

    let shown: Vec<_> = interfaces
        .iter()
        .map(|traffic| {
            let interface = traffic.interface;
            (
                interface.id.as_str(),
                interface.name.as_str(),
                interface.kind,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("en1", "Wi-Fi", InterfaceKind::WiFi),
            ("utun1", "VPN", InterfaceKind::Vpn),
        ]
    );
    for traffic in &interfaces {
        let id = &traffic.interface.id;
        let newest = interface(&last, id);
        assert_eq!(
            traffic.speed(NetworkSpeed::Download),
            &newest.download_bytes_per_second
        );
        assert_eq!(
            traffic.speed(NetworkSpeed::Upload),
            &newest.upload_bytes_per_second
        );
        let downloaded = available(&newest.received_bytes)
            - available(&interface(&samples[0], id).received_bytes);
        assert_eq!(
            traffic.total(NetworkTotal::Downloaded),
            &Value::Available(downloaded),
            "{id}"
        );
    }
}

#[test]
fn recorded_process_network_values_fill_own_processes_and_name_why_protected_ones_are_hidden() {
    let samples = recorded_samples();
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));
    monitor.watch_process_traffic(true);

    monitor.take_sample();
    let curl = |monitor: &Monitor<FakePlatform>| {
        let processes = monitor.processes().unwrap();
        processes
            .iter()
            .find(|process| process.name == "curl")
            .unwrap()
            .clone()
    };
    assert_eq!(
        curl(&monitor).download_bytes_per_second,
        Value::Unavailable(Unavailable::NeedsEarlierSample),
        "a speed needs an earlier Sample"
    );

    for _ in 1..samples.len() {
        monitor.take_sample();
        let curl = curl(&monitor);
        // curl was limited to 400 KB/s.
        let download = available(&curl.download_bytes_per_second);
        assert!((300_000.0..500_000.0).contains(&download), "{download}");
        assert_eq!(curl.upload_bytes_per_second, Value::Available(0.0));
    }

    let processes = monitor.processes().unwrap();
    let launchd = processes.iter().find(|process| process.pid == 1).unwrap();
    for value in [
        &launchd.download_bytes_per_second,
        &launchd.upload_bytes_per_second,
    ] {
        assert_eq!(value, &Value::Unavailable(Unavailable::NeedsHelper));
    }
    let top = top_processes(processes, Resource::Download, 5);
    assert_eq!(top.processes.len(), 1);
    assert_eq!(top.processes[0].name, "curl");
    assert_eq!(top.unranked, 1, "launchd is not ranked as 0 bytes/s");
}

#[test]
fn process_network_values_are_read_only_while_watched_and_never_zero_otherwise() {
    let mut monitor = Monitor::new(FakePlatform::new(recorded_samples()));
    let not_watched = Value::Unavailable(Unavailable::NotWatched);
    let assert_not_watched = |monitor: &Monitor<FakePlatform>| {
        let processes = monitor.processes().unwrap();
        for process in processes {
            assert_eq!(process.download_bytes_per_second, not_watched);
            assert_eq!(process.upload_bytes_per_second, not_watched);
        }
        let top = top_processes(processes, Resource::Download, 5);
        assert!(top.processes.is_empty(), "nothing is ranked as 0 bytes/s");
        assert_eq!(top.unranked, processes.len());
    };

    monitor.take_sample();
    monitor.take_sample();
    assert_not_watched(&monitor);

    monitor.watch_process_traffic(true);
    monitor.take_sample();
    let processes = monitor.processes().unwrap();
    let curl = processes
        .iter()
        .find(|process| process.name == "curl")
        .unwrap();
    assert!(curl.download_bytes_per_second.available().is_some());

    monitor.watch_process_traffic(false);
    monitor.take_sample();
    assert_not_watched(&monitor);
}

#[test]
fn the_mac_speed_adds_every_interface_except_vpns() {
    let samples = vec![sample(
        1,
        Value::Available(vec![
            speeds(
                counters("en0", InterfaceKind::Ethernet, 0.0, 0.0),
                1_000.0,
                10.0,
            ),
            speeds(counters("en1", InterfaceKind::WiFi, 0.0, 0.0), 200.0, 20.0),
            speeds(counters("utun3", InterfaceKind::Vpn, 0.0, 0.0), 900.0, 30.0),
        ]),
    )];
    let monitor = monitor_after(samples);

    let speed = |speed| values(&monitor.network_speed(speed, TimeRange::Live).unwrap());
    assert_eq!(speed(NetworkSpeed::Download), [Value::Available(1_200.0)]);
    assert_eq!(speed(NetworkSpeed::Upload), [Value::Available(30.0)]);
}

#[test]
fn the_mac_speed_is_unavailable_while_one_interface_has_no_speed_never_a_partial_sum() {
    let samples = vec![sample(
        1,
        Value::Available(vec![
            speeds(counters("en1", InterfaceKind::WiFi, 0.0, 0.0), 200.0, 20.0),
            // Plugged in since the previous Sample.
            counters("en5", InterfaceKind::Ethernet, 0.0, 0.0),
        ]),
    )];
    let monitor = monitor_after(samples);

    let points = monitor
        .network_speed(NetworkSpeed::Download, TimeRange::Live)
        .unwrap();
    assert_eq!(
        values(&points),
        [Value::Unavailable(Unavailable::NeedsEarlierSample)]
    );
}

#[test]
fn with_no_network_connected_the_mac_moves_nothing() {
    let monitor = monitor_after(vec![sample(1, Value::Available(Vec::new()))]);

    let points = monitor
        .network_speed(NetworkSpeed::Download, TimeRange::Live)
        .unwrap();
    assert_eq!(values(&points), [Value::Available(0.0)]);
    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Available(0.0)
    );
    assert!(monitor.network_interfaces().unwrap().is_empty());
}

#[test]
fn totals_count_vpn_data_once_and_an_interface_that_restarted_from_zero() {
    let wifi = |received, sent| counters("en1", InterfaceKind::WiFi, received, sent);
    let vpn = |received, sent| counters("utun3", InterfaceKind::Vpn, received, sent);
    let samples = vec![
        sample(
            1,
            Value::Available(vec![wifi(5_000.0, 900.0), vpn(400.0, 100.0)]),
        ),
        sample(
            2,
            Value::Available(vec![wifi(8_000.0, 1_000.0), vpn(1_400.0, 150.0)]),
        ),
        // Wi-Fi was turned off and on: its counters started again from 0.
        sample(
            3,
            Value::Available(vec![wifi(700.0, 60.0), vpn(1_500.0, 160.0)]),
        ),
    ];
    let monitor = monitor_after(samples);

    // Wi-Fi: 3,000 then 700 received, 100 then 60 sent.
    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Available(3_700.0)
    );
    assert_eq!(
        monitor.network_total(NetworkTotal::Uploaded),
        Value::Available(160.0)
    );
    let interfaces = monitor.network_interfaces().unwrap();
    let totals: Vec<_> = interfaces
        .iter()
        .map(|traffic| {
            (
                traffic.interface.id.as_str(),
                traffic.total(NetworkTotal::Downloaded).clone(),
                traffic.total(NetworkTotal::Uploaded).clone(),
            )
        })
        .collect();
    assert_eq!(
        totals,
        [
            ("en1", Value::Available(3_700.0), Value::Available(160.0)),
            ("utun3", Value::Available(1_100.0), Value::Available(60.0)),
        ]
    );
}

#[test]
fn an_interface_seen_later_counts_only_what_it_moved_after_that() {
    let wifi = |received| counters("en1", InterfaceKind::WiFi, received, 0.0);
    let ethernet = |received| counters("en5", InterfaceKind::Ethernet, received, 0.0);
    let samples = vec![
        sample(1, Value::Available(vec![wifi(1_000.0)])),
        // An adapter that already moved 50,000 bytes before it was connected.
        sample(2, Value::Available(vec![wifi(1_500.0), ethernet(50_000.0)])),
        sample(3, Value::Available(vec![wifi(1_600.0), ethernet(52_000.0)])),
    ];
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();
    monitor.take_sample();

    let ethernet_total = |monitor: &Monitor<FakePlatform>| {
        let interfaces = monitor.network_interfaces().unwrap();
        interfaces[1].total(NetworkTotal::Downloaded).clone()
    };
    assert_eq!(ethernet_total(&monitor), Value::Available(0.0));
    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Available(500.0)
    );

    monitor.take_sample();
    assert_eq!(ethernet_total(&monitor), Value::Available(2_000.0));
    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Available(2_600.0)
    );
}

#[test]
fn a_sample_without_interfaces_keeps_the_totals_and_the_next_one_counts_the_gap() {
    let wifi = |received| counters("en1", InterfaceKind::WiFi, received, 0.0);
    let failed = Value::Unavailable(Unavailable::MacOsError("sysctl failed".into()));
    let samples = vec![
        sample(1, Value::Available(vec![wifi(1_000.0)])),
        sample(2, failed.clone()),
        sample(3, Value::Available(vec![wifi(4_000.0)])),
    ];
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();
    monitor.take_sample();

    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Available(0.0)
    );
    let Value::Unavailable(reason) = failed else {
        unreachable!()
    };
    assert_eq!(monitor.network_interfaces(), Err(reason.clone()));
    let points = monitor
        .network_speed(NetworkSpeed::Upload, TimeRange::Live)
        .unwrap();
    assert_eq!(points[1].value, Value::Unavailable(reason));

    monitor.take_sample();
    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Available(3_000.0)
    );
}

#[test]
fn before_the_first_sample_nothing_is_measured_yet() {
    let monitor = Monitor::new(FakePlatform::new(Vec::new()));

    assert_eq!(
        monitor.network_total(NetworkTotal::Downloaded),
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    assert_eq!(
        monitor.network_interfaces(),
        Err(Unavailable::NeedsEarlierSample)
    );
    assert_eq!(
        monitor.network_speed(NetworkSpeed::Download, TimeRange::Live),
        Ok(Vec::new())
    );
}

#[test]
fn a_sample_saved_without_network_shows_it_as_not_recorded() {
    let samples = read_sample_file(&b"{\"timestamp\":1797845392180}\n"[..]).unwrap();
    let monitor = monitor_after(samples);

    assert_eq!(monitor.network_interfaces(), Err(Unavailable::NotRecorded));
    assert_eq!(
        monitor.network_total(NetworkTotal::Uploaded),
        Value::Unavailable(Unavailable::NotRecorded)
    );
    let points = monitor
        .network_speed(NetworkSpeed::Upload, TimeRange::Live)
        .unwrap();
    assert_eq!(
        values(&points),
        [Value::Unavailable(Unavailable::NotRecorded)]
    );
}

#[test]
fn a_sample_with_network_reads_back_unchanged() {
    let saved = sample(
        1,
        Value::Available(vec![speeds(
            counters("en1", InterfaceKind::WiFi, 12_345.0, 678.0),
            1_000.0,
            20.0,
        )]),
    );
    let mut file = Vec::new();
    chibechi_core::write_sample_line(&mut file, &saved).unwrap();

    assert_eq!(read_sample_file(&file[..]).unwrap(), [saved]);
}

#[test]
fn data_sizes_read_like_finder() {
    // Each pair was written by macOS 27.3's ByteCountFormatter in file style.
    let downloaded = NetworkTotal::Downloaded.metric();
    for (bytes, text) in [
        (0.0, "Zero KB"),
        (1.0, "1 byte"),
        (999.0, "999 bytes"),
        (1_000.0, "1 KB"),
        (1_499.0, "1 KB"),
        (1_500.0, "2 KB"),
        (2_500.0, "3 KB"),
        (999_499.0, "999 KB"),
        (999_500.0, "1 MB"),
        (1_049_999.0, "1 MB"),
        (1_050_000.0, "1.1 MB"),
        (12_345_678.0, "12.3 MB"),
        (999_949_999.0, "999.9 MB"),
        (999_950_000.0, "1 GB"),
        (1_234_567_890.0, "1.23 GB"),
        (1_100_000_000_000.0, "1.1 TB"),
        (12_345_678_901_234.0, "12.35 TB"),
    ] {
        assert_eq!(
            downloaded.format(&Value::Available(bytes)),
            text,
            "{bytes} bytes"
        );
    }
}

#[test]
fn speeds_read_like_finder_sizes_each_second_with_zero_as_a_number() {
    let download = NetworkSpeed::Download.metric();
    for (bytes, text) in [
        (0.0, "0 bytes/s"),
        (0.4, "0 bytes/s"),
        (999.0, "999 bytes/s"),
        (427_445.3, "427 KB/s"),
        (7_323_890.6, "7.3 MB/s"),
    ] {
        assert_eq!(download.format(&Value::Available(bytes)), text);
    }
}

#[test]
fn network_metrics_have_levels_and_a_legend_with_their_ranges() {
    let legend = |metric: &chibechi_core::Metric| metric.legend().unwrap().map(|(_, text)| text);

    assert_eq!(
        legend(NetworkSpeed::Download.metric()),
        [
            "Light: under 1 MB/s",
            "Busy: 1 MB/s to 10 MB/s",
            "Very busy: 10 MB/s or more"
        ]
    );
    assert_eq!(
        legend(NetworkSpeed::Upload.metric()),
        [
            "Light: under 500 KB/s",
            "Busy: 500 KB/s to 5 MB/s",
            "Very busy: 5 MB/s or more"
        ]
    );
    for total in NetworkTotal::ALL {
        assert_eq!(
            legend(total.metric()),
            [
                "Light: under 1 GB",
                "Heavy: 1 GB to 10 GB",
                "Very heavy: 10 GB or more"
            ]
        );
    }
    let download = NetworkSpeed::Download.metric();
    for (speed, level) in [
        (0.0, Level::Green),
        (999_999.0, Level::Green),
        (1_000_000.0, Level::Yellow),
        (10_000_000.0, Level::Red),
    ] {
        assert_eq!(download.level(&Value::Available(speed)), Some(level));
    }
    assert_eq!(
        download.level(&Value::Unavailable(Unavailable::NeedsEarlierSample)),
        None
    );
}
