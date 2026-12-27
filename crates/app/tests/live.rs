//! Live suite: the core API against the real Platform on this Mac.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::ops::Deref;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use chibechi::platform::MacPlatform;
use chibechi::platform::app_icon::{self, ICON_PIXELS, IconPixels};
use chibechi_core::{
    ActionCheck, ActionError, ActionResult, ActionTarget, App, BatteryDetail, ClusterKind,
    CpuDetail, DataMode, DiskMetric, Environment, Exposure, GpuMetric, IDLE_AFTER,
    IDLE_READ_INTERVAL, InterfaceKind, LaunchdService, ListeningPort, LocationPermission,
    MemoryMetric, Monitor, NetworkName, NetworkSpeed, NetworkTotal, OnShow, OpenFileKind, Platform,
    Point, Ports, Process, ProcessAction, ProcessColumn, ProcessSort, ProcessView, ProgramVolume,
    Protocol, Sample, SampleReader, Sensor, Signal, SortOrder, Subject, TableRow, TcpState, Tile,
    TimeRange, Unavailable, Value, apps, check_action, check_app_action, process_table,
};

#[test]
fn the_overview_describes_this_mac_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // A second apart, as in total_cpu_is_measured_from_the_second_sample.
    thread::sleep(Duration::from_millis(1100));
    monitor.take_sample();

    for tile in [Tile::Cpu, Tile::Memory] {
        for shown in monitor.tile(tile) {
            assert!(
                shown.value.available().is_some(),
                "{}: {:?}",
                shown.metric.name,
                shown.value
            );
        }
    }
    let summary = monitor.summary();
    assert!(summary.ends_with('.'), "{summary}");
    assert_ne!(summary, "ChiBeChi has not taken a Sample yet.");
}

#[test]
fn total_cpu_is_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // macOS adds CPU ticks in bursts, with gaps of up to about a second, so
    // a Sample right after another may have no ticks to measure yet.
    let percent = (0..30)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(100));
            monitor.take_sample();
            let points = monitor.total_cpu(TimeRange::Live).unwrap();
            points.last().unwrap().value.available().copied()
        })
        .expect("a later Sample measures total CPU load");

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    assert!(
        (0.0..=100.0).contains(&percent),
        "{percent}% is out of range"
    );
}

#[test]
fn cpu_details_are_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // macOS adds CPU ticks in bursts, so wait as long as a real update.
    thread::sleep(Duration::from_secs(1));
    monitor.take_sample();

    let newest = |detail: CpuDetail| {
        let points = monitor.cpu(detail, TimeRange::Live).unwrap();
        points.last().unwrap().value.clone()
    };
    let total = monitor.total_cpu(TimeRange::Live).unwrap();
    let total = *total.last().unwrap().value.available().unwrap();
    let user = *newest(CpuDetail::UserLoad).available().expect("user load");
    let system = *newest(CpuDetail::SystemLoad)
        .available()
        .expect("system load");
    assert!((user + system - total).abs() < 1e-9, "{user} + {system}");

    let load = monitor.load_average();
    let load = load.available().expect("the load average");
    assert!(load.one_minute >= 0.0, "{load:?}");

    match newest(CpuDetail::Power) {
        Value::Available(watts) => assert!(watts >= 0.0, "{watts} W"),
        other => assert_eq!(other, Value::Unavailable(Unavailable::NotReported)),
    }

    // A virtual Mac, such as a CI runner, may list no clusters.
    let clusters = match monitor.cpu_clusters() {
        Ok(clusters) => clusters,
        Err(reason) => {
            eprintln!("no CPU clusters on this Mac: {reason}");
            return;
        }
    };
    assert_eq!(clusters[0].kind, ClusterKind::Performance);
    let cores: usize = clusters.iter().map(|cluster| cluster.cores.len()).sum();
    assert_eq!(cores, thread::available_parallelism().unwrap().get());
    for (index, cluster) in clusters.iter().enumerate() {
        for core in &cluster.cores {
            let load = *core.load_percent.available().expect("core load");
            assert!(
                (0.0..=100.0).contains(&load),
                "core {}: {load}%",
                core.number
            );
        }
        let Some(&top) = cluster.top_clock_speed_mhz.available() else {
            continue;
        };
        let points = monitor.cluster_clock_speed(index, TimeRange::Live).unwrap();
        match points.last().unwrap().value {
            Value::Available(speed) => {
                assert!(speed > 0.0 && speed <= top, "{speed} MHz, top {top} MHz")
            }
            ref other => assert_eq!(other, &Value::Unavailable(Unavailable::Resting)),
        }
    }
}

#[test]
fn memory_is_measured_without_the_helper() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let newest = |metric: MemoryMetric| {
        let points = monitor.memory(metric, TimeRange::Live).unwrap();
        assert_eq!(points.len(), 2, "{metric:?}");
        points[1]
            .value
            .available()
            .copied()
            .unwrap_or_else(|| panic!("{metric:?} is measured: {:?}", points[1].value))
    };
    let physical = newest(MemoryMetric::Physical);
    assert!(physical >= 4e9, "{physical} bytes of memory");
    let used = newest(MemoryMetric::Used);
    let cached = newest(MemoryMetric::CachedFiles);
    assert!(used > 0.0 && used + cached <= physical, "{used} + {cached}");
    for metric in [MemoryMetric::App, MemoryMetric::Wired] {
        assert!(newest(metric) > 0.0, "{metric:?}");
    }
    for metric in [
        MemoryMetric::Compressed,
        MemoryMetric::SwapUsed,
        MemoryMetric::SwapActivity,
    ] {
        assert!(newest(metric) >= 0.0, "{metric:?}");
    }
    let pressure = newest(MemoryMetric::Pressure);
    assert!(
        MemoryMetric::Pressure
            .metric()
            .level(&Value::Available(pressure))
            .is_some()
    );
}

#[test]
fn every_sensor_is_measured_without_root_or_says_why() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();
    let newest = |points: Vec<Point>| points.last().unwrap().value.clone();

    let fans = match monitor.fan_count() {
        Value::Available(fans) => fans,
        Value::Unavailable(reason) => {
            assert_ne!(reason, Unavailable::NotRecorded);
            0
        }
    };
    let sensors = Sensor::TEMPERATURES
        .into_iter()
        .chain(Sensor::POWER)
        .chain((0..fans).map(Sensor::FanSpeed));
    for sensor in sensors {
        match newest(monitor.sensor(sensor, TimeRange::Live).unwrap()) {
            Value::Available(value) => assert!(
                value >= 0.0
                    && sensor
                        .metric()
                        .unit
                        .full_scale()
                        .is_none_or(|top| value < 2.0 * top),
                "{sensor:?} reads {value}"
            ),
            Value::Unavailable(reason) => assert!(
                !matches!(
                    reason,
                    Unavailable::NotRecorded | Unavailable::NeedsEarlierSample
                ),
                "{sensor:?}: {reason}"
            ),
        }
    }

    // A Mac mini or a CI runner has no battery; a laptop has a charge.
    match newest(
        monitor
            .battery(BatteryDetail::Charge, TimeRange::Live)
            .unwrap(),
    ) {
        Value::Available(percent) => assert!((0.0..=100.0).contains(&percent), "{percent}%"),
        Value::Unavailable(reason) => assert_eq!(reason, Unavailable::NoBattery),
    }
}

#[test]
fn the_sensors_are_read_less_often_and_say_so_until_their_page_shows() {
    let mut reader = MacPlatform::new().reader();
    let first = reader.sample();
    assert_eq!(first.sensors.slow_read_at, Some(first.timestamp));
    // Memory power needs two reads, so on a Mac that reports it the second
    // Sample reads the Sensors too.
    thread::sleep(Duration::from_millis(100));
    let read = reader.sample();

    thread::sleep(Duration::from_millis(100));
    let kept = reader.sample();
    assert_eq!(kept.sensors.slow_read_at, read.sensors.slow_read_at);
    assert!(kept.sensors.slow_read_at < Some(kept.timestamp));
    assert_eq!(kept.sensors.chip_temperature, read.sensors.chip_temperature);
    assert_eq!(kept.sensors.memory_power, read.sensors.memory_power);
    // The CPU and GPU readers measure these for every Sample.
    assert_eq!(kept.sensors.cpu_power, kept.cpu.power_watts);
    assert_eq!(kept.sensors.gpu_power, kept.gpu.power_watts);

    reader.watch_sensors(true);
    assert_eq!(reader.sample().sensors.slow_read_at, None);
    reader.watch_sensors(false);
    thread::sleep(IDLE_READ_INTERVAL);
    let again = reader.sample();
    assert_eq!(again.sensors.slow_read_at, Some(again.timestamp));
}

#[test]
fn gpu_use_by_process_is_read_less_often_and_says_so_until_its_page_shows() {
    let own = |sample: Sample| {
        let Value::Available(processes) = sample.processes else {
            panic!("the Process list is available");
        };
        processes
            .into_iter()
            .find(|process| process.pid == std::process::id())
            .unwrap()
    };
    let mut reader = MacPlatform::new().reader();
    let first = own(reader.sample());
    if first.gpu_percent == Value::Unavailable(Unavailable::NotReported) {
        return; // This Mac reports no GPU.
    }
    assert_eq!(
        first.gpu_percent,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    // The second Sample has a value; it does not wait for 5 seconds.
    thread::sleep(Duration::from_millis(100));
    let second = own(reader.sample());
    assert!(second.gpu_percent.available().is_some());
    assert!(second.gpu_read_less_often);
    assert!(ProcessColumn::Gpu.idle_note(&[second]).is_some());

    // This test does not use the GPU, so once every Sample reads its GPU
    // use, nothing of it is old.
    reader.watch_processes(true);
    assert!(!own(reader.sample()).gpu_read_less_often);
}

#[test]
fn the_thermal_state_is_read_without_the_helper() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();

    let sample = monitor.newest_sample().unwrap();
    assert!(
        sample.thermal_state.available().is_some(),
        "{:?}",
        sample.thermal_state
    );
}

#[test]
fn every_running_process_appears_including_protected_processes() {
    let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // Network use is read only while a page that shows it is open.
    for process in monitor.processes().unwrap() {
        for value in [
            &process.download_bytes_per_second,
            &process.upload_bytes_per_second,
        ] {
            assert_eq!(value, &Value::Unavailable(Unavailable::NotWatched));
        }
    }
    monitor.watch_process_traffic(true);
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let processes = monitor.processes().unwrap();
    let find = |pid: u32| -> &Process {
        processes
            .iter()
            .find(|process| process.pid == pid)
            .unwrap_or_else(|| panic!("PID {pid} is missing"))
    };

    let sleep = find(child.id());
    assert_eq!(sleep.name, "sleep");
    assert_eq!(sleep.path, Value::Available(String::from("/bin/sleep")));

    // This test's own Process is fully measured.
    let own = find(std::process::id());
    assert_eq!(own.user, sleep.user);
    assert_eq!(own.protected, Value::Available(false));
    assert_eq!(sleep.protected, Value::Available(false));
    let cpu = *own.cpu_percent.available().expect("own CPU is measured");
    assert!(cpu >= 0.0, "{cpu}%");
    assert!(*own.memory_bytes.available().expect("own memory") > 1_000_000.0);
    assert!(*own.threads.available().expect("own threads") >= 1.0);
    for value in [
        &own.disk_read_bytes_per_second,
        &own.disk_write_bytes_per_second,
    ] {
        assert!(*value.available().expect("own disk use is measured") >= 0.0);
    }
    for value in [&own.download_bytes_per_second, &own.upload_bytes_per_second] {
        assert!(*value.available().expect("own network use is measured") >= 0.0);
    }

    // launchd is a Protected Process: its name, user and path are known, but
    // macOS hides its usage without the Helper.
    let launchd = find(1);
    assert_eq!(launchd.name, "launchd");
    assert_eq!(launchd.user, "root");
    assert_eq!(launchd.protected, Value::Available(true));
    assert_eq!(
        launchd.path,
        Value::Available(String::from("/sbin/launchd"))
    );
    for value in [
        &launchd.cpu_percent,
        &launchd.memory_bytes,
        &launchd.disk_read_bytes_per_second,
        &launchd.disk_write_bytes_per_second,
        &launchd.threads,
        &launchd.download_bytes_per_second,
        &launchd.upload_bytes_per_second,
    ] {
        assert_eq!(value, &Value::Unavailable(Unavailable::NeedsHelper));
    }

    // kernel_task has no executable file, so it is named by its short name.
    let kernel_task = find(0);
    assert_eq!(kernel_task.name, "kernel_task");
    assert_eq!(kernel_task.user, "root");

    child.kill().unwrap();
    child.wait().unwrap();
}

/// Whether `value` is in `range`, or unavailable because this Mac has no
/// such counter (a virtual Mac, such as a CI runner, may have no GPU
/// counters). Never 0 for a missing value.
fn measured_or_not_reported(value: &Value<f64>, range: std::ops::RangeInclusive<f64>) -> bool {
    match value {
        Value::Available(value) => range.contains(value),
        Value::Unavailable(reason) => *reason == Unavailable::NotReported,
    }
}

#[test]
fn gpu_is_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    for (metric, range) in [
        (GpuMetric::Load, 0.0..=100.0),
        (GpuMetric::ClockSpeed, 0.0..=5_000.0),
        (GpuMetric::Power, 0.0..=500.0),
    ] {
        let points = monitor.gpu(metric, TimeRange::Live).unwrap();
        assert!(
            matches!(
                points[0].value,
                Value::Unavailable(Unavailable::NeedsEarlierSample | Unavailable::NotReported)
            ),
            "{metric:?}: {:?}",
            points[0].value
        );
        assert!(
            measured_or_not_reported(&points[1].value, range),
            "{metric:?}: {:?}",
            points[1].value
        );
    }

    // launchd is a Protected Process, but its GPU use needs no Helper.
    let launchd = monitor
        .processes()
        .unwrap()
        .iter()
        .find(|process| process.pid == 1)
        .unwrap();
    assert!(
        measured_or_not_reported(&launchd.gpu_percent, 0.0..=100.0),
        "{:?}",
        launchd.gpu_percent
    );
}

/// A CUPS filter that ships with macOS, in a folder on the data volume.
const CUPS_FILTER: &str = "/usr/libexec/cups/filter/gziptoany";

#[test]
fn labels_follow_the_real_program_file_and_its_user() {
    // A copy of sleep outside the system volume, started through a path
    // that begins with /usr. macOS runs a copied system program only after
    // it is signed again.
    let folder = TestFolder::new("labels");
    let copy = folder.join("sleep");
    signed_copy("/bin/sleep", &copy);
    let disguised = format!("/usr/bin/../..{}", copy.display());
    let copied_sleep = Child::start(Command::new(&disguised).arg("30"));
    let system_sleep = Child::start(Command::new("/bin/sleep").arg("30"));
    // A CUPS filter: macOS links /usr/libexec/cups to the writable data
    // volume. With no file named, it waits for its input.
    let cups_filter = Child::start(
        Command::new(CUPS_FILTER)
            .args(["1", "alice", "title", "1", ""])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );

    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    let processes = monitor.processes().unwrap();
    let find = |pid: u32| -> &Process {
        processes
            .iter()
            .find(|process| process.pid == pid)
            .unwrap_or_else(|| panic!("PID {pid} is missing"))
    };
    let labels = |process: &Process| (process.is_system_process(), process.protected.clone());
    let yes = || Value::Available(true);
    let no = || Value::Available(false);

    // macOS gives the real place of the copy, so ".." cannot fake a System
    // Process.
    let copied = find(copied_sleep.pid());
    let real_path = std::fs::canonicalize(&copy).unwrap();
    assert_eq!(
        copied.path,
        Value::Available(real_path.to_string_lossy().into_owned())
    );
    assert_eq!(labels(copied), (no(), no()));
    // The same program in /bin is a System Process run by this user.
    assert_eq!(labels(find(system_sleep.pid())), (yes(), no()));
    // launchd ships with macOS and runs as root.
    let launchd = find(1);
    assert_eq!(launchd.volume, Value::Available(ProgramVolume::System));
    assert_eq!(labels(launchd), (yes(), yes()));
    // A program under /usr on the data volume is not a System Process.
    let cups = find(cups_filter.pid());
    assert_eq!(cups.path, Value::Available(CUPS_FILTER.to_owned()));
    assert_eq!(cups.volume, Value::Available(ProgramVolume::Other));
    assert_eq!(labels(cups), (no(), no()));
    // This test's own program, built by cargo, is neither.
    assert_eq!(labels(find(std::process::id())), (no(), no()));
    // Safari and WebKit run from cryptexes of macOS, when they run at all.
    let in_cryptex = |path: &String| {
        ["OS", "App"].iter().any(|cryptex| {
            path.starts_with(&format!("/System/Volumes/Preboot/Cryptexes/{cryptex}/"))
        })
    };
    for process in processes
        .iter()
        .filter(|process| process.path.available().is_some_and(in_cryptex))
    {
        assert_eq!(
            process.volume,
            Value::Available(ProgramVolume::Cryptex),
            "{process:?}"
        );
        assert_eq!(process.is_system_process(), yes(), "{process:?}");
    }
}

#[test]
fn a_program_swapped_for_a_symlink_to_launchd_is_never_a_system_process() {
    let folder = TestFolder::new("symlink");
    let program = folder.join("program");
    signed_copy("/bin/dash", &program);
    // The program says when it runs, then waits for a line that never comes.
    let mut child = Child::start(
        Command::new(&program)
            .args(["-c", "echo running; read line"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    );
    let mut running = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut running)
        .unwrap();
    // macOS still reads the file while the program starts, so only now does
    // the file make way for a symlink to launchd's.
    std::fs::remove_file(&program).unwrap();
    std::os::unix::fs::symlink("/sbin/launchd", &program).unwrap();

    let mut monitor = Monitor::new(MacPlatform::new());
    let process = wait_for(&mut monitor, child.pid(), |_| true);

    assert_ne!(
        process.volume,
        Value::Available(ProgramVolume::System),
        "{process:?}"
    );
    assert_ne!(
        process.is_system_process(),
        Value::Available(true),
        "{process:?}"
    );
}

#[test]
fn without_the_helper_a_protected_process_needs_it_for_every_process_action() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    let processes = monitor.processes().unwrap();
    // A plain cargo build has no Team ID, so it never asks the Helper: this
    // is Limited Mode. The checks only say what would happen; nothing is sent.
    let root = processes
        .iter()
        .find(|process| process.pid > 1 && process.user == "root")
        .expect("a Process other than launchd runs as root");
    assert_eq!(root.protected, Value::Available(true));

    for action in [
        ProcessAction::Quit,
        ProcessAction::ForceKill,
        ProcessAction::Suspend,
        ProcessAction::Resume,
        ProcessAction::SendSignal(Signal::SIGHUP),
    ] {
        let ActionCheck::NeedsHelper(reason) = check_action(root, action) else {
            panic!(
                "{} on {} does not need the Helper",
                action.name(),
                root.name
            );
        };
        assert!(reason.contains("Limited Mode"), "{reason}");
    }
    let launchd = processes.iter().find(|process| process.pid == 1).unwrap();
    assert!(matches!(
        check_action(launchd, ProcessAction::Suspend),
        ActionCheck::Blocked(_)
    ));
}

/// A child Process this test starts. It is the only kind of Process the live
/// tests act on. Dropping it ends it, even when a test fails half way.
struct Child(std::process::Child);

impl Child {
    fn start(command: &mut Command) -> Self {
        Self(command.spawn().unwrap())
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    /// Waits for the child to end, and returns the signal that ended it.
    fn ending_signal(&mut self) -> Option<i32> {
        self.0.wait().unwrap().signal()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Takes Samples until the Process with `pid` matches `condition`, and
/// returns it as the newest Sample shows it.
fn wait_for(
    monitor: &mut Monitor<MacPlatform>,
    pid: u32,
    condition: impl Fn(&Process) -> bool,
) -> Process {
    for _ in 0..100 {
        monitor.take_sample();
        let found = monitor
            .processes()
            .unwrap()
            .iter()
            .find(|process| process.pid == pid && condition(process));
        if let Some(process) = found {
            return process.clone();
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("PID {pid} never reached the expected state");
}

fn run(
    monitor: &mut Monitor<MacPlatform>,
    process: &Process,
    action: ProcessAction,
) -> ActionResult {
    let request = match check_action(process, action) {
        ActionCheck::RunsNow(request) => request,
        ActionCheck::NeedsConfirmation(confirmation) => confirmation.confirm(),
        ActionCheck::NeedsHelper(reason) | ActionCheck::Blocked(reason) => {
            panic!("{} does not run: {reason}", action.name())
        }
    };
    monitor.run_action(request).result.clone()
}

#[test]
fn an_idle_process_is_read_less_often_and_says_so_while_actions_still_reach_it() {
    let child = Child::start(Command::new("/bin/sleep").arg("60"));
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let fresh = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(
        fresh.idle_read_at, None,
        "a new Process is read every Sample"
    );

    // sleep uses no CPU, so it is idle once IDLE_AFTER has passed.
    thread::sleep(IDLE_AFTER);
    let idle = wait_for(&mut monitor, pid, |process| process.idle_read_at.is_some());
    // Until its next read, a Sample keeps that read's values and says so.
    let resting = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(resting.idle_read_at, idle.idle_read_at);
    assert_eq!(resting.cpu_percent, Value::Available(0.0));
    assert_eq!(resting.memory_bytes, idle.memory_bytes);
    assert!(
        ProcessColumn::Cpu
            .idle_note(std::slice::from_ref(&resting))
            .is_some()
    );

    // Its PID version and Suspended state are still read on every Sample,
    // so a Process Action reaches it and its result shows at once.
    assert_eq!(resting.pid_version, fresh.pid_version);
    assert_eq!(
        run(&mut monitor, &resting, ProcessAction::Suspend),
        ActionResult::Done
    );
    let suspended = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(suspended.suspended, Value::Available(true));
    assert_eq!(suspended.idle_read_at, idle.idle_read_at, "still resting");
    assert_eq!(
        run(&mut monitor, &suspended, ProcessAction::Resume),
        ActionResult::Done
    );
    let resumed = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(resumed.suspended, Value::Available(false));
}

#[test]
fn a_process_that_uses_the_cpu_is_read_on_every_sample() {
    let busy = Child::start(Command::new("/bin/sh").args(["-c", "while :; do :; done"]));
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    for _ in 0..3 {
        thread::sleep(IDLE_AFTER);
        let process = wait_for(&mut monitor, busy.pid(), |_| true);
        assert_eq!(process.idle_read_at, None);
        let cpu = *process.cpu_percent.available().unwrap();
        assert!(cpu > 1.0, "{cpu}% CPU");
    }
}

#[test]
fn with_the_window_closed_only_the_reads_of_a_page_stop() {
    let busy = Child::start(Command::new("/bin/sh").args(["-c", "while :; do :; done"]));
    let mut monitor = Monitor::new(MacPlatform::new());
    for page in [
        OnShow::Processes,
        OnShow::Network,
        OnShow::Ports,
        OnShow::Sensors,
    ] {
        monitor.watch(page.watches());
        monitor.take_sample();
        monitor.watch(OnShow::Closed.watches());
        // macOS adds CPU ticks in bursts up to about a second apart.
        thread::sleep(Duration::from_secs(1));
        monitor.take_sample();

        // What only a page shows stops, and says so.
        assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
        assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));
        let sample = monitor.newest_sample().unwrap();
        assert!(sample.sensors.slow_read_at.is_some(), "{page:?}");
        // What History and the Diagnosis use is in this Sample all the same.
        for tile in [Tile::Cpu, Tile::Memory, Tile::Disk] {
            for shown in monitor.tile(tile) {
                assert!(shown.value.available().is_some(), "{page:?}: {shown:?}");
            }
        }
        assert!(sample.thermal_state.available().is_some());
        let processes = monitor.processes().unwrap();
        let busy = processes.iter().find(|p| p.pid == busy.pid()).unwrap();
        assert_eq!(busy.idle_read_at, None);
        assert!(*busy.cpu_percent.available().unwrap() > 1.0);
        assert_eq!(
            busy.download_bytes_per_second,
            Value::Unavailable(Unavailable::NotWatched)
        );
    }
}

#[test]
fn a_child_process_is_suspended_resumed_and_force_killed() {
    let mut child = Child::start(Command::new("/bin/sleep").arg("60"));
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());

    let sleep = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(sleep.name, "sleep");
    assert!(sleep.pid_version.available().is_some());
    assert_eq!(sleep.suspended, Value::Available(false));

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::Suspend),
        ActionResult::Done
    );
    let sleep = wait_for(&mut monitor, pid, |process| {
        process.suspended == Value::Available(true)
    });

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::Resume),
        ActionResult::Done
    );
    let sleep = wait_for(&mut monitor, pid, |process| {
        process.suspended == Value::Available(false)
    });

    assert!(matches!(
        check_action(&sleep, ProcessAction::ForceKill),
        ActionCheck::NeedsConfirmation(_)
    ));
    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::ForceKill),
        ActionResult::Done
    );
    assert_eq!(child.ending_signal(), Some(libc::SIGKILL));
    monitor.take_sample();
    assert!(
        !monitor
            .processes()
            .unwrap()
            .iter()
            .any(|process| process.pid == pid && process.pid_version == sleep.pid_version),
        "the Force Killed Process is gone"
    );
}

#[test]
fn quit_sends_sigterm_and_its_result_follows_the_process() {
    let mut child = Child::start(Command::new("/bin/sleep").arg("60"));
    let mut monitor = Monitor::new(MacPlatform::new());
    let sleep = wait_for(&mut monitor, child.pid(), |_| true);

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::Quit),
        ActionResult::Waiting
    );
    assert_eq!(child.ending_signal(), Some(libc::SIGTERM));
    monitor.take_sample();

    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Done);
}

#[test]
fn send_signal_sends_the_signal_the_user_picks() {
    for (signal, number) in [
        (Signal::SIGHUP, libc::SIGHUP),
        (Signal::SIGINT, libc::SIGINT),
        (Signal::SIGALRM, libc::SIGALRM),
        (Signal::SIGUSR1, libc::SIGUSR1),
        (Signal::SIGUSR2, libc::SIGUSR2),
    ] {
        let mut child = Child::start(Command::new("/bin/sleep").arg("60"));
        let mut monitor = Monitor::new(MacPlatform::new());
        let sleep = wait_for(&mut monitor, child.pid(), |_| true);

        assert_eq!(
            run(&mut monitor, &sleep, ProcessAction::SendSignal(signal)),
            ActionResult::Done
        );

        assert_eq!(child.ending_signal(), Some(number), "{}", signal.name());
    }
}

#[test]
fn a_process_action_never_reaches_a_process_once_it_runs_another_program() {
    // The child waits for a line, then runs another program in the same PID.
    let mut child = Child::start(
        Command::new("/bin/sh")
            .args(["-c", "read line; exec /bin/sleep 60"])
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let shell = wait_for(&mut monitor, pid, |_| true);

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let sleep = wait_for(&mut monitor, pid, |process| process.name == "sleep");
    assert_ne!(sleep.pid_version, shell.pid_version);

    // The user acts on the row they saw before the exec.
    assert_eq!(
        run(&mut monitor, &shell, ProcessAction::ForceKill),
        ActionResult::Failed(ActionError::Ended)
    );
    thread::sleep(Duration::from_millis(100));
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the child still runs"
    );

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::ForceKill),
        ActionResult::Done
    );
    assert_eq!(child.ending_signal(), Some(libc::SIGKILL));
}

/// The PIDs of the Processes that `rows` are for.
fn subject_pids(rows: &[TableRow]) -> Vec<u32> {
    rows.iter()
        .map(|row| match &row.subject {
            Subject::Process(process) => process.pid,
            Subject::App(app) => panic!("a row of an App: {}", app.name),
        })
        .collect()
}

/// The row of the Process with `pid`, at any depth of `rows`.
fn find_row(rows: &[TableRow], pid: u32) -> Option<&TableRow> {
    rows.iter().find_map(|row| match &row.subject {
        Subject::Process(process) if process.pid == pid => Some(row),
        _ => find_row(&row.children, pid),
    })
}

#[test]
fn an_app_icon_is_read_from_its_bundle_off_the_main_thread() {
    // Every Mac has the Finder. A test runs on a thread of its own.
    let icon = app_icon::read("/System/Library/CoreServices/Finder.app");

    let Some(IconPixels(pixels)) = icon else {
        assert!(is_virtual_mac(), "macOS did not draw the Finder's icon");
        return;
    };
    assert_eq!(pixels.len(), (ICON_PIXELS * ICON_PIXELS * 4) as usize);
    let alpha = |x: u32, y: u32| pixels[((y * ICON_PIXELS + x) * 4 + 3) as usize];
    let middle = ICON_PIXELS / 2;
    assert_eq!(alpha(middle, middle), 255, "the icon fills its middle");
    assert!(alpha(0, 0) < 128, "its round corners are clear");
}

#[test]
fn a_bundle_that_is_gone_has_no_icon() {
    // macOS would give the picture of a blank page.
    assert!(app_icon::read("/Applications/ChiBeChi Was Never Here.app").is_none());
}

/// Whether this Mac is a virtual one, such as a CI runner.
fn is_virtual_mac() -> bool {
    let output = Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.hv_vmm_present"])
        .output()
        .unwrap();
    output.stdout.starts_with(b"1")
}

#[test]
fn a_child_process_is_under_this_test_in_the_tree_and_keeps_its_start_time() {
    // The child waits for a line, then runs another program in the same PID.
    let mut child = Child::start(
        Command::new("/bin/sh")
            .args(["-c", "read line; exec /bin/sleep 60"])
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let shell = wait_for(&mut monitor, pid, |_| true);
    let processes = monitor.processes().unwrap();
    let own = processes
        .iter()
        .find(|process| process.pid == std::process::id())
        .unwrap();

    assert_eq!(shell.parent_pid, Value::Available(std::process::id()));
    // A child belongs to the same App as the Process that started it.
    assert!(own.responsible_pid.available().is_some());
    assert_eq!(shell.responsible_pid, own.responsible_pid);
    let started = *shell.started_at.available().expect("a child's start time");
    assert!(*own.started_at.available().expect("own start time") <= started);

    let by_pid = ProcessSort {
        column: ProcessColumn::Pid,
        order: SortOrder::Ascending,
    };
    let rows = process_table(processes, ProcessView::Tree, &pid.to_string(), by_pid);
    let own_row = find_row(&rows, std::process::id()).expect("this test leads to its child");
    assert!(find_row(&own_row.children, pid).is_some());

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let sleep = wait_for(&mut monitor, pid, |process| process.name == "sleep");
    assert_ne!(sleep.pid_version, shell.pid_version);
    assert_eq!(sleep.started_at, shell.started_at);
}

/// An App this test builds and opens: an AppleScript App that stays open
/// until it is asked to quit, and then leaves a file named `quit-asked` in
/// its folder. A signal ends it without that file. Dropping it ends it, even
/// when a test fails half way, and deletes it.
struct TestApp {
    folder: TestFolder,
    bundle_path: String,
}

impl TestApp {
    fn open(name: &str) -> Self {
        let folder = TestFolder::new("live-app");
        let bundle = folder.join(format!("{name}.app"));
        let touch = format!(
            "do shell script \"touch \" & quoted form of \"{}\"",
            folder.join("quit-asked").display()
        );
        let built = Command::new("/usr/bin/osacompile")
            .arg("-s")
            .arg("-o")
            .arg(&bundle)
            .args(["-e", "on idle", "-e", "return 1", "-e", "end idle"])
            .args([
                "-e",
                "on quit",
                "-e",
                &touch,
                "-e",
                "continue quit",
                "-e",
                "end quit",
            ])
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let opened = Command::new("/usr/bin/open")
            .args(["-g", "-n"])
            .arg(&bundle)
            .status()
            .unwrap();
        assert!(opened.success());
        Self {
            folder,
            bundle_path: bundle.to_string_lossy().into_owned(),
        }
    }

    /// Takes Samples until the App runs, and returns it as the newest Sample
    /// shows it.
    fn wait_until_it_runs(&self, monitor: &mut Monitor<MacPlatform>) -> App {
        for _ in 0..250 {
            monitor.take_sample();
            let found = apps(monitor.processes().unwrap())
                .into_iter()
                .find(|app| app.bundle_path == self.bundle_path);
            if let Some(app) = found {
                return app;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("{} never ran", self.bundle_path);
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        // Only this test's App runs from this folder.
        let _ = Command::new("/usr/bin/pkill")
            .args(["-KILL", "-f"])
            .arg(&self.bundle_path)
            .status();
    }
}

#[test]
fn quit_on_an_app_asks_it_to_quit_like_cmd_q() {
    let test_app = TestApp::open("ChiBeChi Quit Test");
    let mut monitor = Monitor::new(MacPlatform::new());
    let app = test_app.wait_until_it_runs(&mut monitor);
    assert_eq!(app.name, "ChiBeChi Quit Test");

    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Quit) else {
        panic!("Quit on an App asks for more than a click");
    };
    assert_eq!(monitor.run_action(request).result, ActionResult::Waiting);

    for _ in 0..250 {
        monitor.take_sample();
        if monitor.last_action().unwrap().result != ActionResult::Waiting {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Done);
    assert!(
        test_app.folder.join("quit-asked").exists(),
        "the App got the request to quit, not a signal"
    );
}

/// A test's own empty temp folder. Dropping it deletes it, even when a test
/// fails half way: a later run can get the same PID, and with it this name.
struct TestFolder(PathBuf);

impl TestFolder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("chibechi-{name}-{}", std::process::id()));
        // A run that was killed leaves its folder.
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir(&folder).unwrap();
        // The path macOS gives, without links such as /var to /private/var.
        Self(folder.canonicalize().unwrap())
    }
}

impl Deref for TestFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Copies the macOS program at `from` to `to` and signs the copy again,
/// since macOS runs a copy of its own program only once it is signed again.
fn signed_copy(from: &str, to: &Path) {
    // Copy only the bytes. `std::fs::copy` keeps macOS's file compression,
    // which stores the program in the copy's resource fork, and it opens
    // that fork without close-on-exec. A Process another test starts
    // meanwhile then holds the fork open, and until that Process ends
    // nothing can read the copy ("Attribute not found").
    std::fs::write(to, std::fs::read(from).unwrap()).unwrap();
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o755)).unwrap();
    let signed = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(to)
        .output()
        .unwrap();
    assert!(signed.status.success(), "{signed:?}");
}

#[test]
fn a_process_that_runs_another_program_with_the_same_short_name_shows_the_new_one() {
    // macOS keeps only the first 16 characters of a program's name as its
    // short name, so these two programs share one.
    let folder = TestFolder::new("live");
    let first = folder.join("chibechi-program-first");
    let second = folder.join("chibechi-program-second");
    // Not /bin/sh: it runs another shell at once, a third program in the PID.
    signed_copy("/bin/bash", &first);
    signed_copy("/bin/sleep", &second);

    let mut child = Child::start(
        Command::new(&first)
            .arg("-c")
            .arg(format!("read line; exec {} 60", second.display()))
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let before = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(before.name, "chibechi-program-first");

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let after = wait_for(&mut monitor, pid, |process| {
        process.pid_version != before.pid_version
    });

    assert_eq!(after.name, "chibechi-program-second");
    assert_eq!(
        after.path,
        Value::Available(second.to_string_lossy().into_owned())
    );
}

#[test]
fn an_idle_process_that_runs_another_program_shows_it_in_the_next_sample() {
    let mut child = Child::start(
        Command::new("/bin/bash")
            .args(["-c", "read line; exec /bin/sleep 60"])
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    // Wait until bash itself has started and waits for the line.
    thread::sleep(Duration::from_millis(500));
    wait_for(&mut monitor, pid, |process| process.name == "bash");
    thread::sleep(IDLE_AFTER);
    let idle = wait_for(&mut monitor, pid, |process| process.idle_read_at.is_some());

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    thread::sleep(Duration::from_millis(500));
    // One Sample, not `wait_for`: the change must not wait for the next read
    // of an idle Process.
    monitor.take_sample();
    let processes = monitor.processes().unwrap();
    let after = processes.iter().find(|process| process.pid == pid).unwrap();
    assert_eq!(after.name, "sleep");
    assert_ne!(after.pid_version, idle.pid_version);
}

#[test]
fn a_new_process_can_show_late_but_an_ended_one_never_stays() {
    let sleep = || Child::start(Command::new("/bin/sleep").arg("60"));
    let mut reader = MacPlatform::new().reader();
    let mut listed = move |pid: u32, watch: bool| {
        reader.watch_processes(watch);
        let Value::Available(processes) = reader.sample().processes else {
            panic!("the Process list is available");
        };
        processes.iter().any(|process| process.pid == pid)
    };
    let mut early = sleep();
    assert!(listed(early.pid(), false));

    let late = sleep();
    assert!(!listed(late.pid(), false), "the list stands for 5 seconds");
    assert!(listed(late.pid(), true), "a page that needs it reads it");

    // No one has waited for it yet, so macOS still keeps its PID.
    early.0.kill().unwrap();
    thread::sleep(Duration::from_millis(100));
    assert!(!listed(early.pid(), false));
    assert_eq!(early.ending_signal(), Some(libc::SIGKILL));
    assert!(!listed(early.pid(), false));
}

#[test]
fn each_process_keeps_its_own_details_while_others_start_and_end() {
    let sleep = || Child::start(Command::new("/bin/sleep").arg("60"));
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.watch_processes(true);
    let (ends, stays) = (sleep(), sleep());
    let first = wait_for(&mut monitor, stays.pid(), |process| process.name == "sleep");
    let ended = ends.pid();
    drop(ends);
    let later = Child::start(Command::new("/bin/cat").stdin(Stdio::piped()));

    // A Sample is made from the list of two Samples before it.
    for _ in 0..4 {
        monitor.take_sample();
        let processes = monitor.processes().unwrap();
        let named = |pid| processes.iter().find(|process| process.pid == pid);
        assert!(named(ended).is_none());
        let kept = named(stays.pid()).unwrap();
        assert_eq!((&kept.name, &kept.path), (&first.name, &first.path));
        assert_eq!(kept.pid_version, first.pid_version);
        let own = named(std::process::id()).unwrap();
        assert!(own.name.starts_with("live-"), "{}", own.name);
        assert!(named(later.pid()).is_some());
        let pids: std::collections::HashSet<u32> =
            processes.iter().map(|process| process.pid).collect();
        assert_eq!(pids.len(), processes.len(), "each Process has one row");
    }
}

#[test]
fn disk_speed_volumes_and_ssd_health_are_read_without_the_helper() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    for metric in DiskMetric::ALL {
        let points = monitor.disk(metric, TimeRange::Live).unwrap();
        assert_eq!(
            points[0].value,
            Value::Unavailable(Unavailable::NeedsEarlierSample)
        );
        let speed = *points[1].value.available().expect("the second Sample");
        assert!(speed >= 0.0, "{metric:?}: {speed}");
    }

    // The startup volume is mounted at "/" on every Mac.
    let volumes = monitor.volumes().unwrap();
    let startup = volumes
        .iter()
        .find(|volume| volume.mount_point == "/")
        .unwrap_or_else(|| panic!("no startup volume in {volumes:?}"));
    assert!(!startup.name.is_empty());
    assert!(startup.free_bytes > 0.0 && startup.free_bytes < startup.total_bytes);
    let used = *startup.used_percent().available().unwrap();
    assert!((0.0..=100.0).contains(&used), "{used}%");

    // A virtual Mac, such as a CI runner, may have no SSD that reports its
    // health.
    match monitor.ssds() {
        Ok(ssds) => {
            for ssd in ssds {
                assert!(!ssd.name.is_empty());
                let measured =
                    |value: &Value<f64>| *value.available().unwrap_or_else(|| panic!("{ssd:?}"));
                let wear = measured(&ssd.wear_percent);
                assert!((0.0..=255.0).contains(&wear), "{wear}%");
                assert!(measured(&ssd.data_written_bytes) > 0.0);
            }
        }
        Err(reason) => assert_eq!(reason, Unavailable::NotReported),
    }
}

#[test]
fn connected_network_interfaces_show_their_speed_from_the_second_sample_without_loopback() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let interfaces = monitor.network_interfaces().unwrap();

    for traffic in &interfaces {
        let interface = traffic.interface;
        assert!(
            !interface.id.starts_with("lo"),
            "{} is loopback",
            interface.id
        );
        assert!(!interface.name.is_empty());
        for speed in NetworkSpeed::ALL {
            let value = traffic.speed(speed).available().copied();
            assert!(
                value.is_some_and(|value| value >= 0.0),
                "{}: {value:?}",
                interface.id
            );
        }
        for total in NetworkTotal::ALL {
            assert!(
                traffic.total(total).available().is_some(),
                "{}",
                interface.id
            );
        }
    }
    for total in NetworkTotal::ALL {
        assert!(monitor.network_total(total).available().is_some());
    }
}

#[test]
fn own_process_upload_counts_what_it_sends_to_the_network_but_not_loopback() {
    const LOOPBACK_BYTES: usize = 1_000_000;
    const NETWORK_BYTES: usize = 64_000;
    let started = Instant::now();
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.watch_process_traffic(true);
    monitor.take_sample();

    // 1 MB to another socket of this Process, over loopback.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    let writer = thread::spawn(move || client.write_all(&vec![0; LOOPBACK_BYTES]).unwrap());
    let mut received = Vec::new();
    server.read_to_end(&mut received).unwrap();
    writer.join().unwrap();
    assert_eq!(received.len(), LOOPBACK_BYTES);
    // 64 KB over the network, to TEST-NET-1 (RFC 5737), which no host
    // answers. It fails on a Mac with no network.
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    let sent_to_network =
        (0..NETWORK_BYTES / 8_000).all(|_| udp.send_to(&[0; 8_000], "192.0.2.1:9").is_ok());
    thread::sleep(Duration::from_millis(300));
    monitor.take_sample();
    let elapsed = started.elapsed().as_secs_f64();

    let processes = monitor.processes().unwrap();
    let own = processes
        .iter()
        .find(|process| process.pid == std::process::id())
        .unwrap();
    let upload = *own.upload_bytes_per_second.available().unwrap();
    // The speed is over the time between the two Samples, which is shorter
    // than `elapsed`, so this is the most it can have counted.
    let counted = upload * elapsed;
    assert!(
        counted < LOOPBACK_BYTES as f64,
        "loopback was counted: {counted}"
    );
    if sent_to_network {
        assert!(counted >= NETWORK_BYTES as f64, "{counted} bytes counted");
    }
}

/// Reads Wi-Fi but never opens the network-name section, so it only reads
/// whether ChiBeChi may use Location and never asks: macOS shows no dialog.
/// The messages never print the Wi-Fi details, which hold personal data.
#[test]
fn wifi_details_are_read_only_while_watched_and_the_name_waits_for_location_permission() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));

    monitor.watch_wifi(true);
    monitor.take_sample();
    let Some(wifi) = monitor.wifi().unwrap().cloned() else {
        // Wi-Fi is off or not connected on this Mac: the section is hidden.
        assert_eq!(monitor.network_name(), None);
        return;
    };

    let signal = *wifi.signal_dbm.available().expect("signal strength");
    assert!((-120.0..0.0).contains(&signal), "{signal} dBm");
    if let Some(noise) = wifi.noise_dbm.available() {
        assert!((-130.0..0.0).contains(noise), "{noise} dBm");
    }
    if let Some(speed) = wifi.link_speed_mbps.available() {
        assert!(*speed > 0.0, "{speed} Mbps");
    }
    assert!(wifi.channel.available().expect("channel").number > 0);
    let interfaces = monitor.network_interfaces().unwrap();
    if let Some(traffic) = interfaces
        .iter()
        .find(|traffic| traffic.interface.id == wifi.interface_id)
    {
        assert_eq!(traffic.interface.kind, InterfaceKind::WiFi);
        let addresses = wifi.ip_addresses.available().expect("IP addresses");
        assert!(
            !addresses.is_empty(),
            "a connected interface has an address"
        );
        assert!(addresses.iter().all(|ip| !ip.is_loopback()));
    }
    if wifi.location_permission != LocationPermission::Allowed {
        assert_eq!(
            wifi.network_name,
            Value::Unavailable(Unavailable::NeedsLocationPermission)
        );
    }
    assert!(
        matches!(monitor.network_name(), Some(NetworkName::Closed { .. })),
        "the section stays closed until the user opens it"
    );

    // Read at most every few seconds: a Sample right after shows the same
    // reading.
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();
    assert!(
        monitor.wifi().unwrap() == Some(&wifi),
        "read again too soon"
    );

    monitor.watch_wifi(false);
    monitor.take_sample();
    assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));
}

/// The Ports of a new Sample that reads the socket list.
fn ports_now(monitor: &mut Monitor<MacPlatform>) -> Ports {
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor.ports().expect("macOS gives the socket list")
}

fn find_port(ports: &Ports, protocol: &str, port: u16) -> ListeningPort {
    ports
        .listening_ports
        .iter()
        .find(|found| found.port == port && found.protocol.name() == protocol)
        .unwrap_or_else(|| panic!("{protocol} port {port} is missing"))
        .clone()
}

#[test]
fn a_loopback_listener_is_open_to_this_mac_only_and_a_wildcard_one_to_the_network() {
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let wildcard = TcpListener::bind("0.0.0.0:0").unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    // Until the UI shows Ports, Samples skip the socket list.
    monitor.take_sample();
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
    let ports = ports_now(&mut monitor);
    let own = std::process::id();

    let port = find_port(&ports, "TCP", loopback.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::ThisMacOnly);
    assert_eq!(port.state(), "Listening");
    assert_eq!(port.owner.pid, own);
    let owner = port.owner.process.expect("this test's Process owns it");
    assert_eq!(owner.pid, own);

    let port = find_port(&ports, "TCP", wildcard.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::OpenToNetwork);
    assert!(port.address.is_unspecified());
    assert_eq!(port.owner.pid, own);
}

#[test]
fn a_socket_keeps_its_id_while_watched_and_gets_a_new_one_after_a_break() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut monitor = Monitor::new(MacPlatform::new());
    let first = find_port(&ports_now(&mut monitor), "TCP", port);
    let second = find_port(&ports_now(&mut monitor), "TCP", port);
    assert_eq!(second.id, first.id);
    assert!(second.is_same(&first));

    monitor.watch_ports(false);
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
    let after = find_port(&ports_now(&mut monitor), "TCP", port);
    assert_ne!(after.id, first.id);
    assert!(!after.is_same(&first));
}

#[test]
fn without_the_helper_the_ports_of_protected_processes_say_they_need_it() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    // A plain cargo build has no Team ID, so it never asks the Helper: this
    // is Limited Mode.
    monitor.watch_protected_ports(true);
    let ports = ports_now(&mut monitor);

    assert_eq!(ports.protected_ports_hidden, Some(Unavailable::NeedsHelper));
    assert!(!ports.cut_short);
    // The user's own ports still come from ChiBeChi's own read.
    find_port(&ports, "TCP", listener.local_addr().unwrap().port());
}

#[test]
fn ipv6_and_udp_listening_ports_appear_too() {
    let ipv6 = TcpListener::bind("[::1]:0").unwrap();
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    let ports = ports_now(&mut monitor);

    let port = find_port(&ports, "TCP", ipv6.local_addr().unwrap().port());
    assert_eq!(port.address, ipv6.local_addr().unwrap().ip());
    assert_eq!(port.exposure, Exposure::ThisMacOnly);
    let port = find_port(&ports, "UDP", udp.local_addr().unwrap().port());
    assert_eq!(port.protocol, Protocol::Udp);
    assert_eq!(port.exposure, Exposure::OpenToNetwork);
}

#[test]
fn a_loopback_connection_shows_its_state_bytes_and_open_time() {
    let start = SystemTime::now() - Duration::from_secs(1);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    client.write_all(&[7; 5_000]).unwrap();
    server.read_exact(&mut [0; 5_000]).unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    let ports = ports_now(&mut monitor);
    let end = SystemTime::now() + Duration::from_secs(1);

    let connection = ports
        .connections
        .iter()
        .find(|connection| connection.local_port == client.local_addr().unwrap().port())
        .expect("the client's Connection is listed");
    assert_eq!(connection.remote, listener.local_addr().unwrap());
    assert_eq!(connection.state(), "Established");
    assert_eq!(connection.owner.pid, std::process::id());
    let sent = *connection.bytes_out.available().expect("bytes out");
    assert!(sent >= 5_000.0, "{sent} bytes out");
    let opened = SystemTime::from(
        *connection
            .open_since
            .available()
            .expect("macOS says when it opened"),
    );
    assert!((start..end).contains(&opened), "{opened:?}");
}

#[test]
fn process_detail_of_an_own_process_shows_every_field() {
    let folder = TestFolder::new("live-detail");
    // macOS leaves the environment of its own programs out, so the child runs
    // a copy, signed again on this Mac.
    let sleep = folder.join("chibechi-detail-sleep");
    signed_copy("/bin/sleep", &sleep);
    let child = Child::start(
        Command::new(&sleep)
            .arg("60")
            .env_clear()
            .env("CHIBECHI_LIVE", "detail")
            .stdin(std::fs::File::open(&sleep).unwrap()),
    );
    let mut monitor = Monitor::new(MacPlatform::new());
    let process = wait_for(&mut monitor, child.pid(), |_| true);

    let detail = monitor.process_detail(&process).expect("the child runs");

    let sleep_path = sleep.to_string_lossy().into_owned();
    let fields = &detail.fields;
    assert_eq!(
        fields.command_line,
        Value::Available(vec![sleep_path.clone(), "60".into()])
    );
    assert_eq!(
        fields.environment,
        Value::Available(Environment(vec!["CHIBECHI_LIVE=detail".into()]))
    );
    assert_eq!(
        subject_pids(&detail.ancestors).last(),
        Some(&std::process::id())
    );
    let Value::Available(open_files) = &fields.open_files else {
        panic!("open files: {:?}", fields.open_files);
    };
    let input = open_files.iter().find(|file| file.descriptor == 0).unwrap();
    assert_eq!(input.kind, OpenFileKind::File);
    assert_eq!(input.path.as_deref(), Some(sleep_path.as_str()));
    for size in [
        &fields.memory.footprint_bytes,
        &fields.memory.resident_bytes,
    ] {
        assert!(*size.available().expect("memory size") > 0.0, "{size:?}");
    }
    assert!(fields.memory.compressed_bytes.available().is_some());
    assert!(fields.page_faults.available().is_some());
    assert!(fields.context_switches.available().is_some());
    assert!(!fields.needs_helper());
    let Value::Available(threads) = &fields.threads else {
        panic!("threads: {:?}", fields.threads);
    };
    assert!(!threads.is_empty());
    assert!(
        threads
            .iter()
            .all(|thread| thread.cpu_percent == Value::Unavailable(Unavailable::NeedsEarlierSample))
    );

    // A second read measures each thread's CPU use since the first.
    thread::sleep(Duration::from_millis(100));
    monitor.take_sample();
    let detail = monitor.process_detail(&process).expect("the child runs");
    let Value::Available(threads) = &detail.fields.threads else {
        panic!("threads: {:?}", detail.fields.threads);
    };
    for thread in threads {
        let percent = *thread.cpu_percent.available().expect("thread CPU");
        assert!((0.0..=100.0).contains(&percent), "{percent}%");
    }

    drop(child);
    monitor.take_sample();
    assert_eq!(monitor.process_detail(&process), None);
}

/// Whether System Integrity Protection is fully on: macOS reports no part of
/// it turned off. A normal Mac has it on; a CI runner, a virtual Mac, may
/// not.
fn sip_fully_on() -> bool {
    unsafe extern "C" {
        // From the private `sys/csr.h`, in libSystem: the parts of SIP that
        // are turned off, as bits. Reading it needs no rights.
        fn csr_get_active_config(config: *mut u32) -> libc::c_int;
    }
    let mut turned_off = 0;
    // SAFETY: `turned_off` is a valid u32 for the call to fill in.
    unsafe { csr_get_active_config(&mut turned_off) == 0 && turned_off == 0 }
}

#[test]
fn macos_hides_the_environment_of_its_own_programs_while_sip_is_on() {
    // A known environment, so one that macOS gives can be checked.
    let child = Child::start(
        Command::new("/bin/sleep")
            .arg("60")
            .env_clear()
            .env("CHIBECHI_LIVE", "apple"),
    );
    let mut monitor = Monitor::new(MacPlatform::new());
    let process = wait_for(&mut monitor, child.pid(), |_| true);

    let fields = monitor
        .process_detail(&process)
        .expect("the child runs")
        .fields;

    assert_eq!(
        fields.command_line,
        Value::Available(vec!["/bin/sleep".into(), "60".into()])
    );
    // The Helper gets no more, so nothing says it is needed.
    assert!(!fields.needs_helper());
    let hidden = Value::Unavailable(Unavailable::MacOsError(
        "KERN_PROCARGS2 gave no environment".into(),
    ));
    if sip_fully_on() {
        // `KERN_PROCARGS2` ends right after the arguments of Apple's own
        // programs.
        assert_eq!(fields.environment, hidden);
    } else {
        // With part of SIP off, macOS can give it. Then it is the real one,
        // never an empty or made-up list.
        let given = Value::Available(Environment(vec!["CHIBECHI_LIVE=apple".into()]));
        assert!(
            fields.environment == hidden || fields.environment == given,
            "{:?}",
            fields.environment
        );
    }
    assert!(fields.threads.available().is_some());
    assert!(fields.memory.footprint_bytes.available().is_some());
}

#[test]
fn process_detail_of_a_protected_process_shows_its_tree_and_needs_the_helper_for_the_rest() {
    let mut monitor = Monitor::new(MacPlatform::new());
    // As while its network part shows.
    monitor.watch_ports(true);
    monitor.watch_protected_ports(true);
    monitor.take_sample();
    let launchd = monitor
        .processes()
        .unwrap()
        .iter()
        .find(|process| process.pid == 1)
        .unwrap()
        .clone();

    let detail = monitor.process_detail(&launchd).expect("launchd runs");

    assert_eq!(detail.process.name, "launchd");
    assert_eq!(subject_pids(&detail.ancestors), [0], "only kernel_task");
    assert!(!detail.children.is_empty());
    let fields = &detail.fields;
    assert!(fields.needs_helper());
    let hidden = Unavailable::NeedsHelper;
    assert_eq!(fields.command_line, Value::Unavailable(hidden.clone()));
    assert_eq!(fields.environment, Value::Unavailable(hidden.clone()));
    assert_eq!(fields.threads, Value::Unavailable(hidden.clone()));
    assert_eq!(fields.open_files, Value::Unavailable(hidden.clone()));
    for value in [
        &fields.memory.footprint_bytes,
        &fields.memory.resident_bytes,
        &fields.memory.compressed_bytes,
        &fields.page_faults,
        &fields.context_switches,
    ] {
        assert_eq!(value, &Value::Unavailable(hidden.clone()));
    }
    // macOS leaves other users' sockets out of the socket list, and a plain
    // cargo build never asks the Helper.
    assert_eq!(fields.sockets_hidden, Some(hidden.clone()));
    assert_eq!(detail.network, Value::Unavailable(hidden));
}

#[test]
fn process_detail_shows_the_listening_ports_and_connections_of_this_process() {
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let wildcard = TcpListener::bind("0.0.0.0:0").unwrap();
    let client = TcpStream::connect(loopback.local_addr().unwrap()).unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    let own = std::process::id();
    let find_own = |monitor: &Monitor<MacPlatform>| {
        monitor
            .processes()
            .unwrap()
            .iter()
            .find(|process| process.pid == own)
            .unwrap()
            .clone()
    };
    // Until the network section shows, Samples skip the socket list.
    monitor.take_sample();
    let this_test = find_own(&monitor);
    assert_eq!(
        monitor.process_detail(&this_test).unwrap().network,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );

    ports_now(&mut monitor);
    let this_test = find_own(&monitor);
    let detail = monitor.process_detail(&this_test).unwrap();

    let Value::Available(network) = &detail.network else {
        panic!("network: {:?}", detail.network);
    };
    let port = find_port(network, "TCP", loopback.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::ThisMacOnly);
    let port = find_port(network, "TCP", wildcard.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::OpenToNetwork);
    assert!(
        network
            .connections
            .iter()
            .any(|connection| connection.local_port == client.local_addr().unwrap().port())
    );
    // Only this test's own sockets, of all the Mac's.
    for owner in network
        .listening_ports
        .iter()
        .map(|port| &port.owner)
        .chain(
            network
                .connections
                .iter()
                .map(|connection| &connection.owner),
        )
    {
        assert_eq!(owner.pid, own);
    }
}

#[test]
fn launchd_definitions_of_macos_ask_for_file_sharing_and_remote_login() {
    let mut platform = MacPlatform::new();
    assert_eq!(platform.new_launchd_definitions(), None);
    platform.read_launchd_definitions();
    // The read runs in the background.
    let mut definitions = None;
    for _ in 0..500 {
        definitions = platform.new_launchd_definitions();
        if definitions.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let services = definitions.expect("the read ends within 10 s").services;
    // Taken once.
    assert_eq!(platform.new_launchd_definitions(), None);
    let macos = |label: &str, port: u16, protocol: Protocol| LaunchdService {
        label: label.into(),
        port,
        protocol,
        ships_with_macos: true,
    };

    let tcp = Protocol::Tcp(TcpState::Listen);
    for service in [
        macos("com.apple.smbd", 445, tcp),
        macos("com.openssh.sshd", 22, tcp),
        macos("com.apple.screensharing", 5900, tcp),
        macos("com.apple.netbiosd", 137, Protocol::Udp),
    ] {
        assert!(services.contains(&service), "{service:?} in {services:#?}");
    }
}

#[test]
fn the_platform_reads_no_detail_once_a_process_runs_another_program() {
    // The child waits for a line, then runs another program in the same PID.
    // Not /bin/sh: it runs another shell at once, which changes the PID
    // version too.
    let mut child = Child::start(
        Command::new("/bin/bash")
            .args(["-c", "read line; exec /bin/sleep 60"])
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let shell = wait_for(&mut monitor, pid, |_| true);
    let shell_target = ActionTarget {
        pid,
        pid_version: *shell.pid_version.available().unwrap(),
    };
    let mut platform = MacPlatform::new();
    assert!(platform.process_detail(shell_target).is_some());

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    wait_for(&mut monitor, pid, |process| process.name == "sleep");

    assert_eq!(platform.process_detail(shell_target), None);
}

#[test]
fn a_host_name_comes_in_the_background_only_while_host_names_are_on() {
    // Named by /etc/hosts, so the test sends no query off this Mac.
    let localhost: IpAddr = "127.0.0.1".parse().unwrap();
    let mut platform = MacPlatform::new();
    assert_eq!(platform.host_name(localhost), None);

    platform.look_up_host_names(true);
    let mut name = None;
    for _ in 0..250 {
        name = platform.host_name(localhost);
        if name.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(name.as_deref(), Some("localhost"));

    platform.look_up_host_names(false);
    assert_eq!(platform.host_name(localhost), None);
}

#[test]
fn without_the_helper_chibechi_runs_in_limited_mode() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();

    // A test build has no Team ID, so it never reaches a Helper, and macOS
    // hides the usage of Protected Processes such as launchd.
    assert_eq!(monitor.data_mode(), DataMode::LimitedMode);
}
