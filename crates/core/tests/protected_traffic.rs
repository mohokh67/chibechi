//! The download and upload speed of Protected Processes through the core API
//! with a FakePlatform: the Helper's byte counts fill them in like those of
//! the user's own Processes; a closed socket or a reused PID never makes a
//! speed negative or jump; in Limited Mode, or with a Helper that does not
//! give them, they need the Helper and are never 0; and the Monitor asks the
//! Helper only while they show.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Cpu, DataMode, FakePlatform, HelperTraffic, Monitor, Process, ProcessColumn, ProgramVolume,
    Resource, Sample, SocketTraffic, Timestamp, Unavailable, Value, top_processes,
};

const LAUNCHD: u32 = 1;
const UPDATER: u32 = 300;
const CURL: u32 = 500;

const NEEDS_HELPER: Value<f64> = Value::Unavailable(Unavailable::NeedsHelper);
const NOT_MEASURED: Value<f64> = Value::Unavailable(Unavailable::NeedsEarlierSample);
const NOT_WATCHED: Value<f64> = Value::Unavailable(Unavailable::NotWatched);

/// A Process of `user` as the Platform reads it itself with the Helper in
/// use: everything but the network use of a Protected Process.
fn process(pid: u32, name: &str, user: &str) -> Process {
    let protected = user != "alice";
    let speed = |own: f64| {
        if protected {
            NEEDS_HELPER
        } else {
            Value::Available(own)
        }
    };
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: name.into(),
        user: user.into(),
        protected: Value::Available(protected),
        volume: Value::Available(ProgramVolume::System),
        path: Value::Available(format!("/usr/libexec/{name}")),
        suspended: Value::Available(false),
        parent_pid: Value::Available(LAUNCHD),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(1.0),
        memory_bytes: Value::Available(1_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(2.0),
        download_bytes_per_second: speed(400.0),
        upload_bytes_per_second: speed(40.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// launchd, which has no socket here, an updater of root and the user's own
/// curl.
fn every_process() -> Vec<Process> {
    vec![
        process(LAUNCHD, "launchd", "root"),
        process(UPDATER, "softwareupdated", "root"),
        process(CURL, "curl", "alice"),
    ]
}

/// The Processes as they are without the Helper.
fn in_limited_mode() -> Vec<Process> {
    let mut processes = every_process();
    for process in &mut processes {
        if process.is_protected() {
            process.cpu_percent = NEEDS_HELPER;
            process.memory_bytes = NEEDS_HELPER;
            process.threads = NEEDS_HELPER;
        }
    }
    processes
}

/// One Sample per list of Processes, a second apart.
fn samples(lists: Vec<Vec<Process>>) -> Vec<Sample> {
    (1..)
        .zip(lists)
        .map(|(second, processes)| Sample {
            timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(second)),
            cpu: Cpu::default(),
            processes: Value::Available(processes),
            gpu: Default::default(),
            disk: Default::default(),
            memory: Default::default(),
            network: Default::default(),
            sensors: Default::default(),
            battery: Default::default(),
            thermal_state: Default::default(),
            sockets: Default::default(),
        })
        .collect()
}

/// Socket `id` of the updater, which opened `opened` seconds after the Mac
/// started and moved these bytes since.
fn socket(id: u64, opened: u64, received_bytes: u64, sent_bytes: u64) -> SocketTraffic {
    SocketTraffic {
        id,
        owner_pid: UPDATER,
        owner_pid_version: UPDATER + 10_000,
        received_bytes,
        sent_bytes,
        opened_at: Duration::from_secs(opened),
    }
}

/// The Helper's read `second` seconds after the Mac started.
fn read(second: u64, sockets: Vec<SocketTraffic>) -> Value<HelperTraffic> {
    Value::Available(HelperTraffic {
        read_at: Duration::from_secs(second),
        sockets,
    })
}

/// A Monitor that shows the network use of every Process, as the Network and
/// Processes pages do.
fn watching(lists: Vec<Vec<Process>>, answers: Vec<Value<HelperTraffic>>) -> Monitor<FakePlatform> {
    let platform = FakePlatform::new(samples(lists)).with_helper_traffic(answers);
    let mut monitor = Monitor::new(platform);
    monitor.watch_process_traffic(true);
    monitor.watch_protected_traffic(true);
    monitor
}

/// The download and upload speed of the Process `pid` in the newest Sample.
fn speeds(monitor: &Monitor<FakePlatform>, pid: u32) -> (Value<f64>, Value<f64>) {
    let process = monitor
        .processes()
        .unwrap()
        .iter()
        .find(|process| process.pid == pid)
        .unwrap();
    (
        process.download_bytes_per_second.clone(),
        process.upload_bytes_per_second.clone(),
    )
}

fn measured(download: f64, upload: f64) -> (Value<f64>, Value<f64>) {
    (Value::Available(download), Value::Available(upload))
}

/// The updater's speeds at each Sample but the first, for these reads of the
/// Helper.
fn updater_speeds(answers: Vec<Value<HelperTraffic>>) -> Vec<(Value<f64>, Value<f64>)> {
    let count = answers.len();
    let mut monitor = watching(vec![every_process(); count], answers);
    monitor.take_sample();
    (1..count)
        .map(|_| {
            monitor.take_sample();
            speeds(&monitor, UPDATER)
        })
        .collect()
}

#[test]
fn with_the_helper_protected_processes_have_speeds_and_rank_like_the_others() {
    let mut monitor = watching(
        vec![every_process(); 2],
        vec![
            read(100, vec![socket(1, 10, 9_000_000, 5_000)]),
            // 2 seconds later.
            read(102, vec![socket(1, 10, 9_006_000, 5_200)]),
        ],
    );

    monitor.take_sample();
    // A speed needs two reads: neither 0 nor "needs the Helper".
    assert_eq!(speeds(&monitor, UPDATER), (NOT_MEASURED, NOT_MEASURED));
    assert_eq!(monitor.data_mode(), DataMode::FullData);

    monitor.take_sample();
    assert_eq!(speeds(&monitor, UPDATER), measured(3_000.0, 100.0));
    // launchd was read and has no socket, so 0 is a measured value here.
    assert_eq!(speeds(&monitor, LAUNCHD), measured(0.0, 0.0));
    // The user's own Process keeps what the Platform read.
    assert_eq!(speeds(&monitor, CURL), measured(400.0, 40.0));

    let processes = monitor.processes().unwrap();
    let top = top_processes(processes, Resource::Download, 5);
    let names: Vec<&str> = top.processes.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["softwareupdated", "curl", "launchd"]);
    assert_eq!(top.unranked, 0);
    let updater = processes.iter().find(|p| p.pid == UPDATER).unwrap().clone();
    assert_eq!(
        ProcessColumn::Download.text(&updater),
        Value::Available("3 KB/s".into())
    );
    // Process Detail shows the same values.
    let detail = monitor.process_detail(&updater).unwrap();
    assert_eq!(
        detail.process.download_bytes_per_second,
        Value::Available(3_000.0)
    );
}

#[test]
fn a_socket_that_closes_never_makes_a_speed_negative_or_jump() {
    let speeds = updater_speeds(vec![
        read(
            100,
            vec![socket(1, 10, 8_000_000, 900), socket(2, 20, 500, 50)],
        ),
        // The socket with nearly all the bytes closed.
        read(101, vec![socket(2, 20, 700, 60)]),
        // Every socket closed.
        read(102, Vec::new()),
        // Counts that went down, which macOS should never give.
        read(103, vec![socket(3, 50, 600, 60)]),
        read(104, vec![socket(3, 50, 100, 10)]),
    ]);

    assert_eq!(
        speeds,
        [
            measured(200.0, 10.0),
            measured(0.0, 0.0),
            measured(0.0, 0.0),
            measured(0.0, 0.0),
        ]
    );
}

#[test]
fn a_new_socket_counts_all_its_bytes_and_an_old_one_only_from_now_on() {
    let speeds = updater_speeds(vec![
        read(100, Vec::new()),
        read(
            101,
            vec![
                // Opened since the previous read.
                socket(1, 101, 3_000, 300),
                // Open since long before, but the updater got it only now.
                socket(2, 10, 70_000_000, 70_000),
            ],
        ),
        read(
            102,
            vec![
                socket(1, 101, 3_000, 300),
                socket(2, 10, 70_000_500, 70_050),
            ],
        ),
    ]);

    assert_eq!(speeds, [measured(3_000.0, 300.0), measured(500.0, 50.0)]);
}

#[test]
fn a_reused_pid_never_gets_the_speed_of_the_process_that_had_it() {
    let mut new_process = every_process();
    new_process[1].pid_version = Value::Available(99_999);
    let mut unknown = every_process();
    unknown[1].pid_version = Value::Unavailable(Unavailable::MacOsError("gone".into()));
    let mut monitor = watching(
        vec![every_process(), new_process, unknown],
        vec![
            read(100, vec![socket(1, 10, 1_000, 100)]),
            read(101, vec![socket(1, 10, 2_000, 200)]),
            read(102, vec![socket(1, 10, 3_000, 300)]),
        ],
    );

    monitor.take_sample();
    for _ in 0..2 {
        monitor.take_sample();
        assert_eq!(speeds(&monitor, UPDATER), (NOT_MEASURED, NOT_MEASURED));
    }
}

#[test]
fn two_reads_at_the_same_moment_give_no_speed() {
    let sockets = || vec![socket(1, 10, 1_000, 100)];

    assert_eq!(
        updater_speeds(vec![read(100, sockets()), read(100, sockets())]),
        [(NOT_MEASURED, NOT_MEASURED)]
    );
}

#[test]
fn the_helpers_count_wins_over_the_part_the_platform_sees() {
    // macOS names a Protected Process as the last user of a socket the user
    // opened, so the Platform sees that one socket of it.
    let mut processes = every_process();
    processes[1].download_bytes_per_second = Value::Available(7.0);
    processes[1].upload_bytes_per_second = Value::Available(1.0);
    let mut monitor = watching(
        vec![processes; 3],
        vec![
            read(100, vec![socket(1, 10, 1_000, 100)]),
            read(101, vec![socket(1, 10, 2_000, 200)]),
            Value::Unavailable(Unavailable::NeedsHelper),
        ],
    );

    monitor.take_sample();
    monitor.take_sample();
    assert_eq!(speeds(&monitor, UPDATER), measured(1_000.0, 100.0));
    monitor.take_sample();
    assert_eq!(speeds(&monitor, UPDATER), measured(7.0, 1.0));
}

#[test]
fn in_limited_mode_or_with_an_older_helper_the_speeds_need_the_helper_and_link_to_it() {
    // An older Helper refuses every request of a newer app, so the Platform
    // gets none of the Helper's values, the same as with no Helper.
    let mut monitor = watching(vec![in_limited_mode(); 2], Vec::new());

    for _ in 0..2 {
        monitor.take_sample();

        assert_eq!(monitor.data_mode(), DataMode::LimitedMode);
        for pid in [LAUNCHD, UPDATER] {
            assert_eq!(speeds(&monitor, pid), (NEEDS_HELPER, NEEDS_HELPER));
        }
        for column in [ProcessColumn::Download, ProcessColumn::Upload] {
            assert!(
                monitor
                    .data_mode()
                    .column_links_to_install(column, &Unavailable::NeedsHelper)
            );
        }
        let top = top_processes(monitor.processes().unwrap(), Resource::Download, 5);
        assert_eq!(top.processes.len(), 1, "no Protected Process ranks as 0");
        assert_eq!(top.unranked, 2);
    }
}

#[test]
fn a_helper_that_refuses_only_the_byte_counts_keeps_full_data_and_offers_no_install() {
    // The user is not an admin: usage comes, byte counts do not.
    let refused = Value::Unavailable(Unavailable::NeedsHelper);
    let mut monitor = watching(vec![every_process()], vec![refused]);

    monitor.take_sample();

    assert_eq!(speeds(&monitor, UPDATER), (NEEDS_HELPER, NEEDS_HELPER));
    let mode = monitor.data_mode();
    assert_eq!(mode, DataMode::FullData);
    assert!(!mode.column_links_to_install(ProcessColumn::Download, &Unavailable::NeedsHelper));
}

#[test]
fn after_a_failed_read_the_speeds_say_why_and_then_start_anew() {
    let busy = Unavailable::MacOsError("connect to the network statistics: busy".into());
    let speeds = updater_speeds(vec![
        read(100, vec![socket(1, 10, 1_000, 100)]),
        Value::Unavailable(busy.clone()),
        read(160, vec![socket(1, 10, 61_000, 6_100)]),
        read(161, vec![socket(1, 10, 61_500, 6_150)]),
    ]);

    let failed = Value::Unavailable(busy);
    assert_eq!(
        speeds,
        [
            (failed.clone(), failed),
            (NOT_MEASURED, NOT_MEASURED),
            measured(500.0, 50.0),
        ]
    );
}

#[test]
fn the_helper_is_asked_only_while_the_speeds_of_protected_processes_show() {
    let platform = FakePlatform::new(samples(vec![every_process(); 6])).with_helper_traffic(vec![
        read(100, vec![socket(1, 10, 1_000, 100)]),
        read(101, vec![socket(1, 10, 2_000, 200)]),
        read(200, vec![socket(1, 10, 9_000, 900)]),
    ]);
    let mut monitor = Monitor::new(platform);

    // The Overview.
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_traffic_reads(), 0);
    assert_eq!(speeds(&monitor, UPDATER), (NOT_WATCHED, NOT_WATCHED));

    // The network part of the user's own Process.
    monitor.watch_process_traffic(true);
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_traffic_reads(), 0);

    // The Network or Processes page.
    monitor.watch_protected_traffic(true);
    monitor.take_sample();
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_traffic_reads(), 2);
    assert_eq!(speeds(&monitor, UPDATER), measured(1_000.0, 100.0));

    // Back on the Overview.
    monitor.watch_process_traffic(false);
    monitor.watch_protected_traffic(false);
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_traffic_reads(), 2);
    assert_eq!(speeds(&monitor, UPDATER), (NOT_WATCHED, NOT_WATCHED));

    // On the page again: no speed over the time in between.
    monitor.watch_process_traffic(true);
    monitor.watch_protected_traffic(true);
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_traffic_reads(), 3);
    assert_eq!(speeds(&monitor, UPDATER), (NOT_MEASURED, NOT_MEASURED));
}
