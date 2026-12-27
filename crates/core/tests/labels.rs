//! The System Process and Protected Process labels and the "Hide System
//! Processes" toggle, through the core API with a FakePlatform. The paths,
//! users and volumes are the ones the real Platform reads on macOS 27.3,
//! for a Mac where ChiBeChi runs as "alice".

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Cpu, FakePlatform, Monitor, Process, ProcessColumn, ProcessSort, ProgramVolume, Sample,
    SortOrder, Timestamp, Unavailable, Value, process_rows, read_sample_file,
    without_system_processes,
};

const AIRPLAY_RECEIVER: &str =
    "/System/Library/CoreServices/AirPlay Receiver.app/Contents/MacOS/AirPlay Receiver";
const VPN_NETWORK_EXTENSION: &str = "/Library/SystemExtensions/\
    0A1B2C3D-0000-4000-8000-000000000001/\
    io.tailscale.ipn.macsys.network-extension.systemextension/Contents/MacOS/\
    io.tailscale.ipn.macsys.network-extension";
const KDC: &str = "/System/Library/PrivateFrameworks/Heimdal.framework/Helpers/kdc";
const SAFARI: &str =
    "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app/Contents/MacOS/Safari";

/// A Process that runs the program at `path`, on `volume`, as `user`. macOS
/// measures only alice's own Processes; those of every other user are
/// Protected Processes.
fn process(pid: u32, user: &str, path: &str, volume: ProgramVolume) -> Process {
    let own = user == "alice";
    let usage = |value: f64| {
        if own {
            Value::Available(value)
        } else {
            Value::Unavailable(Unavailable::NeedsHelper)
        }
    };
    Process {
        pid,
        pid_version: Value::Available(1),
        name: path.rsplit('/').next().unwrap_or(path).into(),
        user: user.into(),
        protected: Value::Available(!own),
        volume: Value::Available(volume),
        path: Value::Available(path.into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: usage(1.5),
        memory_bytes: usage(20_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: usage(0.0),
        disk_write_bytes_per_second: usage(0.0),
        threads: usage(4.0),
        download_bytes_per_second: usage(0.0),
        upload_bytes_per_second: usage(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// kernel_task: macOS gives no path for it, because it has no program file.
fn kernel_task() -> Process {
    let no_path = Unavailable::MacOsError("proc_pidpath: No such process (os error 3)".into());
    Process {
        name: "kernel_task".into(),
        path: Value::Unavailable(no_path.clone()),
        volume: Value::Unavailable(no_path),
        ..process(0, "root", "", ProgramVolume::Other)
    }
}

/// The Processes of a Mac in Limited Mode, one of each kind.
fn mixed_processes() -> Vec<Process> {
    vec![
        kernel_task(),
        process(1, "root", "/sbin/launchd", ProgramVolume::System),
        process(120, "root", KDC, ProgramVolume::System),
        process(410, "root", VPN_NETWORK_EXTENSION, ProgramVolume::Other),
        process(701, "alice", AIRPLAY_RECEIVER, ProgramVolume::System),
        process(702, "alice", "/usr/libexec/rapportd", ProgramVolume::System),
        process(
            900,
            "alice",
            "/Applications/Firefox.app/Contents/MacOS/firefox",
            ProgramVolume::Other,
        ),
        process(950, "alice", "/usr/local/bin/node", ProgramVolume::Other),
        process(960, "alice", "/bin/zsh", ProgramVolume::System),
    ]
}

fn sample(processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(1)),
        cpu: Cpu::default(),
        gpu: Default::default(),
        disk: Default::default(),
        processes: Value::Available(processes),
        memory: Default::default(),
        network: Default::default(),
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Default::default(),
        sockets: Default::default(),
    }
}

/// A Monitor that has taken one Sample with `processes`.
fn monitor_with(processes: Vec<Process>) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(FakePlatform::new(vec![sample(processes)]));
    monitor.take_sample();
    monitor
}

/// What the table shows in the System Process and Protected Process columns
/// for the Process with `pid`.
fn labels(monitor: &Monitor<FakePlatform>, pid: u32) -> [Value<String>; 2] {
    let process = monitor
        .processes()
        .unwrap()
        .iter()
        .find(|process| process.pid == pid)
        .unwrap_or_else(|| panic!("PID {pid} is missing"));
    [
        ProcessColumn::SystemProcess.text(process),
        ProcessColumn::ProtectedProcess.text(process),
    ]
}

/// The labels of a lone Process of alice's.
fn labels_of(process: Process) -> [Value<String>; 2] {
    let pid = process.pid;
    labels(&monitor_with(vec![process]), pid)
}

/// The labels of a lone Process of alice's that runs the program at `path`
/// on `volume`.
fn labels_of_path(path: &str, volume: ProgramVolume) -> [Value<String>; 2] {
    labels_of(process(5000, "alice", path, volume))
}

/// A Process of alice's whose volume macOS did not give.
fn without_volume(path: &str) -> Process {
    Process {
        volume: Value::Unavailable(Unavailable::MacOsError(
            "statfs: Permission denied (os error 13)".into(),
        )),
        ..process(5000, "alice", path, ProgramVolume::Other)
    }
}

fn yes() -> Value<String> {
    Value::Available("Yes".into())
}

fn no() -> Value<String> {
    Value::Available("No".into())
}

fn pids(rows: &[&Process]) -> Vec<u32> {
    rows.iter().map(|process| process.pid).collect()
}

fn by_pid() -> ProcessSort {
    ProcessSort {
        column: ProcessColumn::Pid,
        order: SortOrder::Ascending,
    }
}

#[test]
fn a_system_process_run_by_the_user_is_not_protected() {
    let monitor = monitor_with(mixed_processes());

    // AirPlay Receiver and rapportd ship with macOS but run as the user.
    assert_eq!(labels(&monitor, 701), [yes(), no()]);
    assert_eq!(labels(&monitor, 702), [yes(), no()]);
}

#[test]
fn a_vpn_network_extension_is_protected_but_not_a_system_process() {
    let monitor = monitor_with(mixed_processes());

    assert_eq!(labels(&monitor, 410), [no(), yes()]);
}

#[test]
fn kdc_is_both_a_system_process_and_protected() {
    let monitor = monitor_with(mixed_processes());

    assert_eq!(labels(&monitor, 120), [yes(), yes()]);
    // launchd too.
    assert_eq!(labels(&monitor, 1), [yes(), yes()]);
}

#[test]
fn an_app_in_applications_is_neither() {
    let monitor = monitor_with(mixed_processes());

    assert_eq!(labels(&monitor, 900), [no(), no()]);
}

#[test]
fn a_program_in_usr_local_is_not_a_system_process() {
    let monitor = monitor_with(mixed_processes());

    // macOS links /usr/local to the writable data volume.
    assert_eq!(labels(&monitor, 950), [no(), no()]);
}

#[test]
fn usr_local_and_the_data_volume_are_never_system_processes_whatever_the_volume() {
    for path in ["/usr/local/bin/node", "/System/Volumes/Data/tools/tool"] {
        assert_eq!(
            labels_of_path(path, ProgramVolume::System),
            [no(), no()],
            "{path}"
        );
    }
}

#[test]
fn programs_in_bin_and_sbin_are_system_processes() {
    assert_eq!(
        labels_of_path("/bin/zsh", ProgramVolume::System),
        [yes(), no()]
    );
    assert_eq!(
        labels_of_path("/sbin/mount", ProgramVolume::System),
        [yes(), no()]
    );
}

#[test]
fn programs_macos_ships_in_a_cryptex_are_system_processes() {
    // Safari and WebKit come with macOS in read-only cryptexes, which macOS
    // shows under /System/Volumes/Preboot.
    assert_eq!(
        labels_of_path(SAFARI, ProgramVolume::Cryptex),
        [yes(), no()]
    );
}

#[test]
fn a_program_in_a_folder_linked_to_the_data_volume_is_not_a_system_process() {
    // These folders sit under /System and /usr, but macOS links them to the
    // writable data volume, where any program could hide.
    for path in [
        "/usr/libexec/cups/backend/tool",
        "/usr/share/snmp/tool",
        "/System/Library/Caches/tool",
        "/System/Library/AssetsV2/tool",
        "/System/Volumes/Data/tools/tool",
    ] {
        assert_eq!(
            labels_of_path(path, ProgramVolume::Other),
            [no(), no()],
            "{path}"
        );
    }
}

#[test]
fn a_path_with_dot_dot_follows_the_volume_of_the_real_file() {
    // The Platform reads the volume of the file itself, which is not the
    // system volume, so ".." in a path cannot fake a System Process.
    assert_eq!(
        labels_of_path("/usr/bin/../../Users/alice/tool", ProgramVolume::Other),
        [no(), no()]
    );
}

#[test]
fn a_program_outside_the_system_folders_needs_no_volume_to_be_labeled() {
    for path in [
        "/Applications/Firefox.app/Contents/MacOS/firefox",
        "/Systemwide/bin/tool",
        "/binaries/tool",
    ] {
        assert_eq!(labels_of(without_volume(path)), [no(), no()], "{path}");
    }
}

#[test]
fn without_its_volume_a_program_in_a_system_folder_has_no_label_not_a_guess() {
    assert_eq!(
        labels_of(without_volume("/usr/bin/tool")),
        [
            Value::Unavailable(Unavailable::MacOsError(
                "statfs: Permission denied (os error 13)".into()
            )),
            no(),
        ]
    );
}

#[test]
fn without_a_path_the_system_process_label_is_unavailable_not_a_guess() {
    let monitor = monitor_with(mixed_processes());

    assert_eq!(
        labels(&monitor, 0),
        [
            Value::Unavailable(Unavailable::MacOsError(
                "proc_pidpath: No such process (os error 3)".into()
            )),
            yes(),
        ]
    );
}

#[test]
fn a_sample_saved_before_the_labels_shows_them_as_not_recorded() {
    let line = br#"{"timestamp":1,"processes":{"available":[{"pid":1,"name":"launchd","user":"root","path":{"available":"/sbin/launchd"}},{"pid":900,"name":"firefox","user":"alice","path":{"available":"/Applications/Firefox.app/Contents/MacOS/firefox"}}]}}"#;
    let samples = read_sample_file(&line[..]).unwrap();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();

    let not_recorded = || Value::Unavailable(Unavailable::NotRecorded);
    assert_eq!(labels(&monitor, 1), [not_recorded(), not_recorded()]);
    assert_eq!(labels(&monitor, 900), [no(), not_recorded()]);
}

#[test]
fn sorting_by_a_label_puts_yes_first_and_unavailable_last() {
    let monitor = monitor_with(mixed_processes());
    let processes = monitor.processes().unwrap();
    let sort = |column, order| ProcessSort { column, order };

    let rows = process_rows(
        processes,
        "",
        sort(ProcessColumn::SystemProcess, SortOrder::Descending),
    );
    assert_eq!(pids(&rows), [1, 120, 701, 702, 960, 410, 900, 950, 0]);

    let rows = process_rows(
        processes,
        "",
        sort(ProcessColumn::ProtectedProcess, SortOrder::Ascending),
    );
    assert_eq!(pids(&rows), [701, 702, 900, 950, 960, 0, 1, 120, 410]);
}

#[test]
fn hiding_system_processes_keeps_every_other_process() {
    let monitor = monitor_with(mixed_processes());
    let rows = process_rows(monitor.processes().unwrap(), "", by_pid());

    let shown = without_system_processes(rows);

    // The VPN network extension is Protected but not a System Process, so
    // it stays. kernel_task has no label, and ChiBeChi hides nothing on a
    // guess.
    assert_eq!(pids(&shown), [0, 410, 900, 950]);
}

#[test]
fn hiding_system_processes_applies_to_search_results_too() {
    let monitor = monitor_with(mixed_processes());
    let processes = monitor.processes().unwrap();

    // "r" matches kernel_task, the VPN network extension, AirPlay Receiver,
    // rapportd and Firefox.
    assert_eq!(
        pids(&without_system_processes(process_rows(
            processes,
            "r",
            by_pid()
        ))),
        [0, 410, 900]
    );
    assert!(without_system_processes(process_rows(processes, "kdc", by_pid())).is_empty());
}
