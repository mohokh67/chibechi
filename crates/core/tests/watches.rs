//! What Samples read for what the main window has on show, through the core
//! API with a FakePlatform: each page and Process Detail has its own reads;
//! with no window they all stop, and say so, and start again with the window;
//! and History and the Diagnosis get the same either way. And how often a
//! Sample comes for it.

use std::fs::{self, File};
use std::io::BufReader;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    CLOSED_INTERVAL, FakePlatform, Finding, HISTORY_SIZE_CAP, HelperSockets, HelperTraffic,
    History, LocationPermission, Monitor, OnShow, Point, Process, ProgramVolume, Protocol, Sample,
    SavedOverview, Socket, SocketId, SocketTraffic, TcpState, TimeRange, Timestamp, Unavailable,
    UpdateRate, Value, Watches, WiFi, read_sample_file,
};

/// Everything the main window can have on show that is not nothing.
const EVERYTHING: [OnShow; 9] = [
    OnShow::Overview,
    OnShow::OtherPage,
    OnShow::Network,
    OnShow::Ports,
    OnShow::Sensors,
    OnShow::Processes,
    OnShow::ProcessDetail {
        network: false,
        protected: true,
    },
    OnShow::ProcessDetail {
        network: true,
        protected: false,
    },
    OnShow::ProcessDetail {
        network: true,
        protected: true,
    },
];

/// A Protected Process with a socket, and the user's own Process that uses
/// the most CPU.
const UPDATER: u32 = 300;
const FFMPEG: u32 = 500;

const NOT_WATCHED: Value<f64> = Value::Unavailable(Unavailable::NotWatched);
const NOT_MEASURED: Value<f64> = Value::Unavailable(Unavailable::NeedsEarlierSample);

fn process(pid: u32, name: &str, user: &str, cpu: f64) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: name.into(),
        user: user.into(),
        protected: Value::Available(user != "alice"),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(format!("/opt/{name}")),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(cpu),
        memory_bytes: Value::Available(1_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(2.0),
        download_bytes_per_second: Value::Available(400.0),
        upload_bytes_per_second: Value::Available(40.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

fn wifi() -> WiFi {
    WiFi {
        interface_id: "en1".into(),
        signal_dbm: Value::Available(-57.0),
        noise_dbm: Value::Available(-96.0),
        link_speed_mbps: Value::Available(1_200.0),
        channel: Value::default(),
        ip_addresses: Value::default(),
        network_name: Value::default(),
        location_permission: LocationPermission::Denied,
    }
}

fn socket(generation: u64, owner: u32) -> Socket {
    Socket {
        id: SocketId {
            generation,
            number: 1,
        },
        protocol: Protocol::Tcp(TcpState::Listen),
        local: "127.0.0.1:5432".parse().unwrap(),
        remote: None,
        owner_pid: owner,
        owner_pid_version: Some(owner + 10_000),
        bytes_in: Value::Available(0.0),
        bytes_out: Value::Available(0.0),
        opened_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
    }
}

/// The Helper's byte counts `second` seconds after the Mac started: the
/// updater's socket moves 1,000 bytes each second.
fn helper_traffic(second: u64) -> Value<HelperTraffic> {
    Value::Available(HelperTraffic {
        read_at: Duration::from_secs(second),
        sockets: vec![SocketTraffic {
            id: 1,
            owner_pid: UPDATER,
            owner_pid_version: UPDATER + 10_000,
            received_bytes: 1_000 * second,
            sent_bytes: 0,
            opened_at: Duration::ZERO,
        }],
    })
}

/// 70 recorded Samples, a second apart, with the CPU at its limit from the
/// 17th on, and with everything a page can ask for in each.
fn samples() -> Vec<Sample> {
    let path = format!(
        "{}/tests/fixtures/diagnosis_cpu_at_limit.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut samples = read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap();
    for sample in &mut samples {
        sample.processes = Value::Available(vec![
            Process {
                download_bytes_per_second: Value::Unavailable(Unavailable::NeedsHelper),
                upload_bytes_per_second: Value::Unavailable(Unavailable::NeedsHelper),
                ..process(UPDATER, "updater", "root", 5.0)
            },
            process(FFMPEG, "ffmpeg", "alice", 900.0),
        ]);
        sample.sockets = Value::Available(vec![socket(1, FFMPEG)]);
        sample.network.wifi = Value::Available(Some(wifi()));
    }
    samples
}

fn platform() -> FakePlatform {
    FakePlatform::new(samples())
        .with_helper_sockets(Value::Available(HelperSockets {
            sockets: vec![socket(0, UPDATER)],
            cut_short: false,
        }))
        .with_helper_traffic((100..170).map(helper_traffic).collect())
}

fn show(monitor: &mut Monitor<FakePlatform>, on_show: OnShow) {
    monitor.watch(on_show.watches());
}

/// The download speed of the Process `pid` in the newest Sample.
fn download(monitor: &Monitor<FakePlatform>, pid: u32) -> Value<f64> {
    let processes = monitor.processes().unwrap();
    let process = processes.iter().find(|process| process.pid == pid);
    process.unwrap().download_bytes_per_second.clone()
}

/// How often the Helper was asked for sockets and for byte counts.
fn helper_reads(monitor: &Monitor<FakePlatform>) -> (usize, usize) {
    let platform = monitor.platform();
    (
        platform.helper_socket_reads(),
        platform.helper_traffic_reads(),
    )
}

#[test]
fn each_page_and_process_detail_has_only_the_reads_it_shows() {
    let processes = Watches {
        processes: true,
        ..Watches::default()
    };
    let own_network = Watches {
        ports: true,
        process_traffic: true,
        ..processes
    };
    let expected = [
        // The Overview reads no more than with no window.
        Watches::default(),
        processes,
        Watches {
            wifi: true,
            process_traffic: true,
            protected_traffic: true,
            ..processes
        },
        Watches {
            ports: true,
            protected_ports: true,
            ..processes
        },
        Watches {
            sensors: true,
            ..processes
        },
        Watches {
            process_traffic: true,
            protected_traffic: true,
            ..processes
        },
        // Process Detail reads the network only while its network part shows,
        // and asks the Helper only for a Protected Process.
        processes,
        own_network,
        Watches {
            protected_ports: true,
            protected_traffic: true,
            ..own_network
        },
    ];

    for (on_show, expected) in EVERYTHING.into_iter().zip(expected) {
        assert_eq!(on_show.watches(), expected, "{on_show:?}");
    }
    assert_eq!(OnShow::Closed.watches(), Watches::default());
    assert_eq!(OnShow::OutOfView.watches(), Watches::default());
}

#[test]
fn samples_come_every_5_seconds_only_while_the_window_is_closed() {
    assert_eq!(CLOSED_INTERVAL, Duration::from_secs(5));
    assert_eq!(OnShow::default(), OnShow::Closed);
    for rate in UpdateRate::ALL {
        for on_show in EVERYTHING.into_iter().chain([OnShow::OutOfView]) {
            assert_eq!(on_show.sample_interval(rate), rate.interval());
        }
        // Never more often than the user asked for.
        assert_eq!(
            OnShow::Closed.sample_interval(rate),
            rate.interval().max(CLOSED_INTERVAL)
        );
    }
}

#[test]
fn with_no_window_every_read_of_a_page_stops_and_is_unavailable_never_0() {
    for on_show in EVERYTHING {
        let mut monitor = Monitor::new(platform());
        let at_the_start = monitor.platform().watching();
        show(&mut monitor, on_show);
        monitor.take_sample();
        monitor.take_sample();
        let asked = helper_reads(&monitor);
        let watches = on_show.watches();
        assert_eq!(
            asked,
            (
                2 * usize::from(watches.protected_ports),
                2 * usize::from(watches.protected_traffic)
            ),
            "{on_show:?}"
        );

        show(&mut monitor, OnShow::Closed);

        assert_eq!(monitor.platform().watching(), at_the_start, "{on_show:?}");
        // At once, and in every later Sample.
        for _ in 0..2 {
            assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
            assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));
            monitor.take_sample();
            assert_eq!(download(&monitor, FFMPEG), NOT_WATCHED);
            assert_eq!(download(&monitor, UPDATER), NOT_WATCHED);
        }
        assert_eq!(helper_reads(&monitor), asked, "{on_show:?}");
    }
}

#[test]
fn a_page_that_shows_again_has_its_first_values_at_the_next_sample() {
    let mut monitor = Monitor::new(platform());
    // The window opens before the first Sample.
    show(&mut monitor, OnShow::Ports);
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
    monitor.take_sample();
    assert_eq!(monitor.ports().unwrap().listening_ports.len(), 2);

    // The window closes and opens again between two Samples.
    show(&mut monitor, OnShow::Closed);
    show(&mut monitor, OnShow::Ports);
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
    monitor.take_sample();
    assert_eq!(monitor.ports().unwrap().listening_ports.len(), 2);

    show(&mut monitor, OnShow::Network);
    monitor.take_sample();
    assert_eq!(monitor.wifi(), Ok(Some(&wifi())));
    assert_eq!(download(&monitor, FFMPEG), Value::Available(400.0));
}

#[test]
fn no_speed_spans_the_time_with_no_window() {
    let mut monitor = Monitor::new(platform());
    show(&mut monitor, OnShow::Processes);
    monitor.take_sample();
    monitor.take_sample();
    assert_eq!(download(&monitor, UPDATER), Value::Available(1_000.0));

    // Also when no Sample came in between.
    show(&mut monitor, OnShow::Closed);
    show(&mut monitor, OnShow::Processes);
    monitor.take_sample();
    assert_eq!(download(&monitor, UPDATER), NOT_MEASURED);
    monitor.take_sample();
    assert_eq!(download(&monitor, UPDATER), Value::Available(1_000.0));
}

/// What History and the Diagnosis have after every Sample.
#[derive(Debug, PartialEq)]
struct Kept {
    /// The averages of every tile's metrics, and the top Finding saved at the
    /// end of a minute.
    overview: SavedOverview,
    /// The points of the 1 hour chart, which come from every Sample.
    total_cpu: Vec<Point>,
    /// The top Processes of the minute in which the window closes.
    processes: Vec<Process>,
    findings: Vec<Finding>,
    covers: Duration,
}

/// Takes every Sample with a Monitor that records to History, with `on_show`
/// on show for the first 5 and `later` for the rest.
fn kept(name: &str, on_show: OnShow, later: OnShow) -> Kept {
    let folder = std::env::temp_dir().join(format!("chibechi-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let history = History::open(&folder.join("history.sqlite"), HISTORY_SIZE_CAP).unwrap();
    let samples = samples();
    let closes_at = samples[5].timestamp;
    let mut monitor = Monitor::with_history(platform(), history);
    show(&mut monitor, on_show);
    for taken in 0..samples.len() {
        if taken == 5 {
            show(&mut monitor, later);
        }
        monitor.take_sample();
        assert_eq!(monitor.history_error(), None);
    }
    let kept = Kept {
        overview: monitor.saved_overview(TimeRange::OneHour).unwrap(),
        total_cpu: monitor.total_cpu(TimeRange::OneHour).unwrap(),
        processes: monitor.processes_at(closes_at).unwrap(),
        // A next step holds its Process as the newest Sample read it, so with
        // its network use only while a page shows that.
        findings: monitor
            .diagnosis()
            .into_iter()
            .map(|finding| Finding {
                next_step: None,
                ..finding
            })
            .collect(),
        covers: monitor.diagnosis_covers(),
    };
    drop(monitor);
    fs::remove_dir_all(&folder).unwrap();
    kept
}

#[test]
fn history_and_the_diagnosis_get_every_sample_with_no_window() {
    let with_window = kept("window", OnShow::Processes, OnShow::Processes);
    let closed = kept("closed", OnShow::Processes, OnShow::Closed);

    assert_eq!(closed, with_window);
    // And they are not both empty.
    assert!(closed.overview.finding.is_some());
    assert_eq!(closed.findings.len(), 1, "{:#?}", closed.findings);
    let saved: Vec<u32> = closed.processes.iter().map(|process| process.pid).collect();
    assert_eq!(saved, [UPDATER, FFMPEG]);
    assert!(
        closed
            .total_cpu
            .iter()
            .any(|point| point.value.available().is_some())
    );
}
