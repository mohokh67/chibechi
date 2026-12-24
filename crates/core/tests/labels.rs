//! The System Process and Protected Process labels and the "Hide System
//! Processes" toggle, through the core API with a FakePlatform. The paths
//! and users are the ones the real Platform reads on macOS 27.3, for a Mac
//! where ChiBeChi runs as "alice".

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Cpu, FakePlatform, Monitor, Process, ProcessColumn, ProcessSort, Sample, SortOrder, Timestamp,
    Unavailable, Value, process_rows, read_sample_file, without_system_processes,
};

const AIRPLAY_RECEIVER: &str =
    "/System/Library/CoreServices/AirPlay Receiver.app/Contents/MacOS/AirPlay Receiver";
const VPN_NETWORK_EXTENSION: &str = "/Library/SystemExtensions/\
    0A1B2C3D-0000-4000-8000-000000000001/\
    io.tailscale.ipn.macsys.network-extension.systemextension/Contents/MacOS/\
    io.tailscale.ipn.macsys.network-extension";
const KDC: &str = "/System/Library/PrivateFrameworks/Heimdal.framework/Helpers/kdc";

/// A Process that runs the program at `path` as `user`. macOS measures only
/// alice's own Processes; those of every other user are Protected Processes.
fn process(pid: u32, user: &str, path: &str) -> Process {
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
        name: path.rsplit('/').next().unwrap_or(path).into(),
        user: user.into(),
        protected: Value::Available(!own),
        path: Value::Available(path.into()),
        cpu_percent: usage(1.5),
        memory_bytes: usage(20_000_000.0),
        threads: usage(4.0),
    }
}

/// kernel_task: macOS gives no path for it, because it has no program file.
fn kernel_task() -> Process {
    Process {
        path: Value::Unavailable(Unavailable::MacOsError(
            "proc_pidpath: No such process (os error 3)".into(),
        )),
        name: "kernel_task".into(),
        ..process(0, "root", "")
    }
}

/// The Processes of a Mac in Limited Mode, one of each kind.
fn mixed_processes() -> Vec<Process> {
    vec![
        kernel_task(),
        process(1, "root", "/sbin/launchd"),
        process(120, "root", KDC),
        process(410, "root", VPN_NETWORK_EXTENSION),
        process(701, "alice", AIRPLAY_RECEIVER),
        process(702, "alice", "/usr/libexec/rapportd"),
        process(
            900,
            "alice",
            "/Applications/Firefox.app/Contents/MacOS/firefox",
        ),
        process(950, "alice", "/usr/local/bin/node"),
        process(960, "alice", "/bin/zsh"),
    ]
}

fn sample(processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(1)),
        cpu: Cpu::default(),
        processes: Value::Available(processes),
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

/// The labels of a lone Process at `path`, run by alice.
fn labels_of_path(path: &str) -> [Value<String>; 2] {
    labels(&monitor_with(vec![process(5000, "alice", path)]), 5000)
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

    // /usr/local is on the writable data volume, unlike the rest of /usr.
    assert_eq!(labels(&monitor, 950), [no(), no()]);
}

#[test]
fn programs_in_bin_and_sbin_are_system_processes() {
    assert_eq!(labels_of_path("/bin/zsh"), [yes(), no()]);
    assert_eq!(labels_of_path("/sbin/mount"), [yes(), no()]);
}

#[test]
fn programs_macos_ships_in_a_cryptex_are_system_processes() {
    // Safari and WebKit come with macOS in read-only cryptexes, which macOS
    // shows under /System/Volumes/Preboot.
    assert_eq!(
        labels_of_path(
            "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app/Contents/MacOS/Safari"
        ),
        [yes(), no()]
    );
}

#[test]
fn the_data_volume_under_system_volumes_is_not_a_system_process() {
    assert_eq!(
        labels_of_path("/System/Volumes/Data/tools/bin/tool"),
        [no(), no()]
    );
}

#[test]
fn a_folder_that_only_starts_like_a_system_folder_is_not_one() {
    assert_eq!(labels_of_path("/Systemwide/bin/tool"), [no(), no()]);
    assert_eq!(labels_of_path("/binaries/tool"), [no(), no()]);
}

#[test]
fn a_path_that_is_not_resolved_never_counts_as_a_system_process() {
    // macOS gives the real place of a program file. A path with ".." or "."
    // left in it, or one that does not start at "/", could point anywhere,
    // so it gives no System Process label, not a guess.
    for path in [
        "/usr/bin/../../Users/alice/tool",
        "/usr/./local/bin/node",
        "/usr//local/bin/node",
        "usr/bin/tool",
        "",
    ] {
        let [system, protected] = labels_of_path(path);
        let Value::Unavailable(reason) = system else {
            panic!("{path:?} is labeled {system:?}");
        };
        assert_eq!(
            reason.text(),
            "Unavailable: macOS did not give this value (the program path is not resolved)",
            "{path:?}"
        );
        assert_eq!(protected, no(), "{path:?}");
    }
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
fn a_sample_saved_before_the_protected_label_shows_it_as_not_recorded() {
    let line = br#"{"timestamp":1,"processes":{"available":[{"pid":1,"name":"launchd","user":"root","path":{"available":"/sbin/launchd"}}]}}"#;
    let samples = read_sample_file(&line[..]).unwrap();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();

    assert_eq!(
        labels(&monitor, 1),
        [yes(), Value::Unavailable(Unavailable::NotRecorded)]
    );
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
