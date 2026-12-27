//! What a SharedMonitor answers and does while another thread reads a
//! Sample. The FakePlatform runs a step of the test in the middle of a read,
//! where the Monitor must be free: a query sees the whole Sample before,
//! and what the user does then is never undone by the Sample on its way.

use std::fs;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionResult, ActionTarget, Cpu, FakePlatform, HISTORY_SIZE_CAP, History,
    LocationPermission, Monitor, Network, OnShow, Process, ProcessAction, ProgramVolume, Protocol,
    Sample, SharedMonitor, Socket, SocketId, TcpState, TimeRange, Timestamp, Unavailable, Value,
    Watches, WiFi, check_action,
};

type Shared = SharedMonitor<FakePlatform>;

fn process(name: &str) -> Process {
    Process {
        pid: 4096,
        pid_version: Value::Available(7),
        name: name.into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(format!("/usr/local/bin/{name}")),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(4096),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(1.0),
        memory_bytes: Value::Available(1e6),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(1.0),
        download_bytes_per_second: Value::Available(5.0),
        upload_bytes_per_second: Value::Available(5.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// A Sample taken `seconds` after the epoch, whose total CPU load is also
/// `seconds`, with one Process, one Listening Port and a Wi-Fi network.
fn sample(seconds: u32) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds.into())),
        cpu: Cpu {
            total_load_percent: Value::Available(seconds.into()),
            ..Cpu::default()
        },
        gpu: Default::default(),
        disk: Default::default(),
        processes: Value::Available(vec![process(&format!("cargo-{seconds}"))]),
        memory: Default::default(),
        network: Network {
            wifi: Value::Available(Some(WiFi {
                interface_id: "en1".into(),
                signal_dbm: Value::Available(-57.0),
                noise_dbm: Value::default(),
                link_speed_mbps: Value::default(),
                channel: Value::default(),
                ip_addresses: Value::default(),
                network_name: Value::default(),
                location_permission: LocationPermission::NotAsked,
            })),
            ..Network::default()
        },
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Default::default(),
        sockets: Value::Available(vec![Socket {
            id: SocketId {
                generation: 1,
                number: 1,
            },
            protocol: Protocol::Tcp(TcpState::Listen),
            local: "127.0.0.1:3000".parse().unwrap(),
            remote: None,
            owner_pid: 4096,
            owner_pid_version: Some(7),
            bytes_in: Value::default(),
            bytes_out: Value::default(),
            opened_at: Value::default(),
        }]),
    }
}

/// A SharedMonitor over `platform` that runs `during` with itself in the
/// middle of each Sample, given how many Samples have started.
fn shared(
    platform: FakePlatform,
    history: Option<History>,
    mut during: impl FnMut(&Shared, usize) + Send + 'static,
) -> Shared {
    let handle: Arc<OnceLock<Shared>> = Arc::default();
    let mut started = 0;
    let platform = platform.while_reading({
        let handle = Arc::clone(&handle);
        move || {
            started += 1;
            during(handle.get().unwrap(), started);
        }
    });
    let monitor = SharedMonitor::new(match history {
        Some(history) => Monitor::with_history(platform, history),
        None => Monitor::new(platform),
    });
    assert!(handle.set(monitor.clone()).is_ok());
    monitor
}

/// The total CPU load of every live Sample, and the name of the Process.
fn seen(monitor: &Shared) -> (Vec<f64>, String) {
    let monitor = monitor.lock();
    let loads = monitor.total_cpu(TimeRange::Live).unwrap();
    (
        loads
            .iter()
            .map(|point| *point.value.available().unwrap())
            .collect(),
        monitor.processes().unwrap()[0].name.clone(),
    )
}

fn quit() -> chibechi_core::ActionRequest {
    match check_action(&process("cargo"), ProcessAction::Quit) {
        ActionCheck::RunsNow(request) => request,
        _ => panic!("Quit asks for more than a click"),
    }
}

#[test]
fn a_query_during_a_read_sees_the_whole_sample_before() {
    let folder = std::env::temp_dir().join(format!("chibechi-sampling-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let history = History::open(&folder.join("history.sqlite"), HISTORY_SIZE_CAP).unwrap();
    let platform = FakePlatform::new(vec![sample(1), sample(2)]);
    let monitor = shared(platform, Some(history), |monitor, started| {
        if started == 2 {
            assert_eq!(seen(monitor), (vec![1.0], "cargo-1".into()));
            // Also from History, which is free too.
            let history = monitor.history_reader().unwrap();
            let points = history.range_total_cpu(TimeRange::OneHour).unwrap();
            assert_eq!(points.last().unwrap().value, Value::Available(1.0));
        }
    });
    monitor.take_sample();
    monitor.take_sample();
    assert_eq!(seen(&monitor), (vec![1.0, 2.0], "cargo-2".into()));
    assert_eq!(monitor.lock().history_error(), None);
    drop(monitor);
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_page_closed_during_a_read_stays_forgotten() {
    let page = Watches {
        wifi: true,
        ports: true,
        ..Watches::default()
    };
    // The second time the user comes back at once.
    for comes_back in [false, true] {
        let platform = FakePlatform::new(vec![sample(1), sample(2), sample(3)]);
        let monitor = shared(platform, None, move |monitor, started| {
            if started == 2 {
                let mut monitor = monitor.lock();
                assert!(monitor.ports().is_ok() && monitor.wifi().is_ok());
                monitor.watch(OnShow::Closed.watches());
                if comes_back {
                    monitor.watch(page);
                }
            }
        });
        monitor.lock().watch(page);
        monitor.take_sample();
        monitor.take_sample();
        let forgotten = Unavailable::NeedsEarlierSample;
        assert_eq!(monitor.lock().ports().unwrap_err(), forgotten);
        assert_eq!(monitor.lock().wifi().unwrap_err(), forgotten);

        monitor.take_sample();
        assert_eq!(monitor.lock().wifi().is_ok(), comes_back);
        assert_eq!(monitor.lock().ports().is_ok(), comes_back);
    }
}

#[test]
fn a_page_closed_between_two_samples_changes_only_those_after_it() {
    let monitor = shared(
        FakePlatform::new(vec![sample(1), sample(2)]),
        None,
        |_, _| {},
    );
    monitor.lock().watch_ports(true);
    monitor.take_sample();
    monitor.lock().watch_ports(false);
    monitor.lock().watch_ports(true);
    assert!(monitor.lock().ports().is_err());
    monitor.take_sample();
    assert!(monitor.lock().ports().is_ok());
}

#[test]
fn a_switch_during_a_read_counts_from_the_next_sample() {
    let platform = FakePlatform::new((1..=5).map(sample).collect());
    let monitor = shared(platform, None, |monitor, started| match started {
        2 => monitor.lock().watch_process_traffic(true),
        4 => monitor.lock().watch_process_traffic(false),
        _ => {}
    });
    let watched: Vec<bool> = (0..5)
        .map(|_| {
            monitor.take_sample();
            let monitor = monitor.lock();
            monitor.processes().unwrap()[0].download_bytes_per_second
                != Value::Unavailable(Unavailable::NotWatched)
        })
        .collect();
    assert_eq!(watched, [false, false, true, true, false]);
}

#[test]
fn an_action_during_a_read_is_sent_at_once_and_followed_from_that_sample_on() {
    // At the slowest update rate, the Sample before is as old as the wait
    // for a Quit.
    let platform = FakePlatform::new(vec![sample(0), sample(5), sample(9), sample(10)]);
    let monitor = shared(platform, None, |monitor, started| {
        if started == 2 {
            let mut monitor = monitor.lock();
            monitor.run_action(quit());
            let target = ActionTarget {
                pid: 4096,
                pid_version: 7,
            };
            assert_eq!(
                monitor.platform().ran_actions(),
                [(target, ProcessAction::Quit)]
            );
            // The reader hears of it as soon as it is back.
            assert_eq!(monitor.platform().expected_changes(), 0);
        }
    });
    monitor.take_sample();
    monitor.take_sample();
    assert_eq!(monitor.lock().platform().expected_changes(), 1);
    let result = || monitor.lock().last_action().unwrap().result.clone();
    assert_eq!(result(), ActionResult::Waiting);
    monitor.take_sample();
    assert_eq!(result(), ActionResult::Waiting);
    monitor.take_sample();
    assert_eq!(result(), ActionResult::Refused);
}

#[test]
fn process_detail_is_read_during_a_read() {
    let platform = FakePlatform::new(vec![sample(1), sample(2)]);
    let monitor = shared(platform, None, |monitor, started| {
        if started == 2 {
            let mut monitor = monitor.lock();
            let detail = monitor.process_detail(&process("cargo")).unwrap();
            assert_eq!(detail.process.name, "cargo-1");
        }
    });
    monitor.take_sample();
    monitor.take_sample();
    assert_eq!(monitor.lock().platform().detail_reads().len(), 1);
}

#[test]
fn two_threads_take_samples_one_after_the_other() {
    let platform = FakePlatform::new((1..=20).map(sample).collect());
    let monitor = shared(platform, None, |_, _| {
        thread::sleep(Duration::from_millis(1));
    });
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..10 {
                    monitor.take_sample();
                }
            });
        }
    });
    let loads: Vec<f64> = (1..=20).map(f64::from).collect();
    assert_eq!(seen(&monitor), (loads, "cargo-20".into()));
}
