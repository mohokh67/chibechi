//! Process Actions on Protected Processes through the core API with a
//! FakePlatform, in Limited Mode and with the Helper: which actions need the
//! Helper, which need confirmation, which stay blocked, and which Processes
//! the Platform was asked to act on, and how.
//!
//! The Samples are built here, shaped like the ones the real Platform takes:
//! in Limited Mode macOS hides the usage of a Protected Process, and with the
//! Helper the Helper reads it.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionError, ActionResult, ActionTarget, App, Cpu, FakePlatform, Monitor, Process,
    ProcessAction, ProgramVolume, Sample, Signal, Timestamp, Unavailable, Value, apps,
    check_action, check_app_action, read_sample_file,
};

const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const CHROME_HELPER: &str = "/Applications/Google Chrome.app/Contents/Frameworks/\
                             Google Chrome Framework.framework/Versions/1/Helpers/\
                             Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
const BACKUP_AGENT: &str =
    "/Library/Application Support/Backup/Backup Agent.app/Contents/MacOS/backupd";

/// A Process of the current user, with every value measured.
fn own(pid: u32, path: &str) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: path.rsplit('/').next().unwrap().into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(path.into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(1.0),
        memory_bytes: Value::Available(10_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(2.0),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// `process` run by `user`, as ChiBeChi sees it in Limited Mode: macOS hides
/// its usage and who is responsible for it.
fn limited(user: &str, process: Process) -> Process {
    let hidden = || Value::Unavailable(Unavailable::NeedsHelper);
    Process {
        cpu_percent: hidden(),
        memory_bytes: hidden(),
        threads: hidden(),
        ..read_by_helper(user, process)
    }
}

/// `process` run by `user`, with its usage read by the Helper.
fn read_by_helper(user: &str, process: Process) -> Process {
    Process {
        user: user.into(),
        protected: Value::Available(true),
        responsible_pid: Value::Unavailable(Unavailable::NeedsHelper),
        started_at: Value::Unavailable(Unavailable::NeedsHelper),
        ..process
    }
}

/// mds, the Spotlight server: a Protected Process run by root.
fn mds(read: fn(&str, Process) -> Process) -> Process {
    read(
        "root",
        own(412, "/System/Library/Frameworks/CoreServices.framework/mds"),
    )
}

fn kernel_task(read: fn(&str, Process) -> Process) -> Process {
    Process {
        name: "kernel_task".into(),
        path: Value::Unavailable(Unavailable::MacOsError("ESRCH".into())),
        ..read("root", own(0, "kernel_task"))
    }
}

fn launchd(read: fn(&str, Process) -> Process) -> Process {
    read("root", own(1, "/sbin/launchd"))
}

/// Chrome, its own helper, and an updater that root runs from inside
/// Chrome's bundle. macOS hides who is responsible for the updater, so it
/// joins Chrome by its bundle path.
fn chrome_with_updater(read: fn(&str, Process) -> Process) -> Vec<Process> {
    let mut helper = own(610, CHROME_HELPER);
    helper.responsible_pid = Value::Available(600);
    vec![
        own(600, CHROME),
        helper,
        read("root", own(800, CHROME_HELPER)),
    ]
}

/// An App run by root, with no Process of the user.
fn backup_agent(read: fn(&str, Process) -> Process) -> Process {
    read("root", own(810, BACKUP_AGENT))
}

fn sample_at(millis: u64, processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_millis(millis)),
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

/// A Monitor that has taken the first of `samples`, one second apart.
fn monitor_with(samples: Vec<Vec<Process>>) -> Monitor<FakePlatform> {
    let samples = samples
        .into_iter()
        .enumerate()
        .map(|(index, processes)| sample_at(index as u64 * 1_000, processes))
        .collect();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();
    monitor
}

/// The App named `name` in the newest Sample.
fn app(monitor: &Monitor<FakePlatform>, name: &str) -> App {
    apps(monitor.processes().unwrap())
        .into_iter()
        .find(|app| app.name == name)
        .unwrap_or_else(|| panic!("no App named {name}"))
}

/// The Process Actions the FakePlatform ran the usual way, by PID.
fn ran(monitor: &Monitor<FakePlatform>) -> Vec<(u32, ProcessAction)> {
    by_pid(monitor.platform().ran_actions())
}

/// The Process Actions the FakePlatform ran through the Helper, by PID.
fn ran_through_helper(monitor: &Monitor<FakePlatform>) -> Vec<(u32, ProcessAction)> {
    by_pid(monitor.platform().helper_actions())
}

fn by_pid(actions: &[(ActionTarget, ProcessAction)]) -> Vec<(u32, ProcessAction)> {
    actions
        .iter()
        .map(|(target, action)| (target.pid, *action))
        .collect()
}

/// The five Process Actions, Send Signal with every signal.
fn every_action() -> Vec<ProcessAction> {
    let mut actions = vec![
        ProcessAction::Quit,
        ProcessAction::ForceKill,
        ProcessAction::Suspend,
        ProcessAction::Resume,
    ];
    actions.extend(Signal::ALL.map(ProcessAction::SendSignal));
    actions
}

#[test]
fn in_limited_mode_every_action_on_a_protected_process_needs_the_helper_and_sends_nothing() {
    let mut monitor = monitor_with(vec![vec![mds(limited)], vec![mds(limited)]]);

    for action in every_action() {
        let ActionCheck::NeedsHelper(reason) = check_action(&mds(limited), action) else {
            panic!(
                "{} on a Protected Process runs in Limited Mode",
                action.name()
            );
        };
        assert_eq!(
            reason,
            "mds (PID 412) runs as root, not as you, so it is a Protected Process. macOS lets \
             ChiBeChi act on it only through the Helper, which is not installed or not running \
             (Limited Mode)."
        );
    }
    monitor.take_sample();

    assert!(ran(&monitor).is_empty());
    assert!(ran_through_helper(&monitor).is_empty());
    assert!(monitor.last_action().is_none());
}

#[test]
fn with_the_helper_each_process_action_on_a_protected_process_runs_through_it_once_confirmed() {
    for (action, result) in [
        (ProcessAction::Quit, ActionResult::Waiting),
        (ProcessAction::ForceKill, ActionResult::Done),
        (ProcessAction::Suspend, ActionResult::Done),
        (ProcessAction::Resume, ActionResult::Done),
        (
            ProcessAction::SendSignal(Signal::SIGUSR1),
            ActionResult::Done,
        ),
    ] {
        let mut monitor = monitor_with(vec![vec![mds(read_by_helper)]]);

        let ActionCheck::NeedsConfirmation(confirmation) =
            check_action(&mds(read_by_helper), action)
        else {
            panic!(
                "{} on a Protected Process runs without a confirmation",
                action.name()
            );
        };
        assert!(
            ran_through_helper(&monitor).is_empty(),
            "nothing runs before the user confirms"
        );
        let report = monitor.run_action(confirmation.confirm());

        assert_eq!(report.result, result, "{}", action.name());
        assert_eq!(
            monitor.platform().helper_actions(),
            [(
                ActionTarget {
                    pid: 412,
                    pid_version: 10_412
                },
                action
            )]
        );
        assert!(ran(&monitor).is_empty(), "nothing goes the usual way");
    }
}

#[test]
fn the_protected_confirmation_says_who_the_process_runs_as() {
    let ActionCheck::NeedsConfirmation(suspend) =
        check_action(&mds(read_by_helper), ProcessAction::Suspend)
    else {
        panic!("Suspend on a Protected Process runs without a confirmation");
    };
    let ActionCheck::NeedsConfirmation(force_kill) =
        check_action(&mds(read_by_helper), ProcessAction::ForceKill)
    else {
        panic!("Force Kill on a Protected Process runs without a confirmation");
    };

    let protected = "mds (PID 412) runs as root, not as you, so it is a Protected Process. \
                     Acting on it can break macOS or another user's work. ChiBeChi asks the \
                     Helper to do it, with admin rights.";
    assert_eq!(suspend.question(), "Suspend mds (PID 412)?");
    assert_eq!(suspend.detail(), protected);
    assert_eq!(force_kill.question(), "Force Kill mds (PID 412)?");
    assert_eq!(
        force_kill.detail(),
        format!(
            "It stops at once, with no save and no cleanup. Any work it has not saved is lost. \
             {protected}"
        )
    );
}

#[test]
fn critical_processes_stay_blocked_in_limited_mode_and_with_the_helper() {
    for read in [limited, read_by_helper] {
        for critical in [kernel_task(read), launchd(read)] {
            for action in every_action() {
                assert!(
                    matches!(
                        check_action(&critical, action),
                        ActionCheck::Blocked(reason) if reason.contains("is a Critical Process")
                    ),
                    "{} on {} is not blocked",
                    action.name(),
                    critical.name
                );
            }
        }
    }
}

#[test]
fn a_protected_action_needs_the_helper_when_it_stops_before_the_user_confirms() {
    // The Helper read mds when the user opened the confirmation. Before they
    // confirm, the Helper is removed, so the newest Sample is in Limited Mode.
    let mut monitor = monitor_with(vec![vec![mds(read_by_helper)], vec![mds(limited)]]);
    let ActionCheck::NeedsConfirmation(confirmation) =
        check_action(&mds(read_by_helper), ProcessAction::Suspend)
    else {
        panic!("Suspend on a Protected Process runs without a confirmation");
    };
    monitor.take_sample();

    let report = monitor.run_action(confirmation.confirm());

    assert_eq!(
        report.result,
        ActionResult::Failed(ActionError::NeedsHelper)
    );
    assert_eq!(
        report.text(),
        "Could not Suspend mds (PID 412): macOS lets ChiBeChi act only on your own Processes, so \
         this one needs the Helper. Nothing was sent."
    );
    assert!(ran_through_helper(&monitor).is_empty());
    assert!(ran(&monitor).is_empty());
}

#[test]
fn a_protected_action_never_reaches_a_new_process_with_the_same_pid() {
    let new_process = Process {
        pid_version: Value::Available(99_999),
        ..mds(read_by_helper)
    };
    let mut monitor = monitor_with(vec![vec![mds(read_by_helper)], vec![new_process]]);
    let ActionCheck::NeedsConfirmation(confirmation) =
        check_action(&mds(read_by_helper), ProcessAction::ForceKill)
    else {
        panic!("Force Kill on a Protected Process runs without a confirmation");
    };
    monitor.take_sample();

    let report = monitor.run_action(confirmation.confirm());

    assert_eq!(report.result, ActionResult::Failed(ActionError::Ended));
    assert!(ran_through_helper(&monitor).is_empty());
}

#[test]
fn a_process_not_known_to_be_protected_never_goes_through_the_helper() {
    // Saved by a version of ChiBeChi that did not record which Processes are
    // Protected. macOS itself refuses the action if mds is another user's.
    let line = br#"{"timestamp":0,"processes":{"available":[{"pid":412,"pid_version":{"available":7},"name":"mds","user":"root"}]}}"#;
    let mut monitor = Monitor::new(FakePlatform::new(read_sample_file(&line[..]).unwrap()));
    monitor.take_sample();
    let old_mds = monitor.processes().unwrap()[0].clone();
    let ActionCheck::RunsNow(request) = check_action(&old_mds, ProcessAction::Suspend) else {
        panic!("Suspend asks for more than a click");
    };

    monitor.run_action(request);

    assert_eq!(ran(&monitor), [(412, ProcessAction::Suspend)]);
    assert!(ran_through_helper(&monitor).is_empty());
}

#[test]
fn with_the_helper_an_app_action_names_every_protected_process_it_reaches() {
    let mut monitor = monitor_with(vec![chrome_with_updater(read_by_helper)]);
    let chrome = app(&monitor, "Google Chrome");

    let ActionCheck::NeedsConfirmation(confirmation) =
        check_app_action(&chrome, ProcessAction::Suspend)
    else {
        panic!("Suspend on an App with a Protected Process runs without a confirmation");
    };
    assert_eq!(
        confirmation.question(),
        "Suspend Google Chrome (3 Processes)?"
    );
    assert_eq!(
        confirmation.detail(),
        "It reaches 1 Protected Process, which runs as another user: Google Chrome Helper (root, \
         PID 800). Acting on it can break macOS or another user's work. ChiBeChi asks the Helper \
         to do it, with admin rights."
    );
    assert!(ran(&monitor).is_empty() && ran_through_helper(&monitor).is_empty());

    let report = monitor.run_action(confirmation.confirm());

    assert_eq!(report.result, ActionResult::Done);
    assert_eq!(
        ran(&monitor),
        [(600, ProcessAction::Suspend), (610, ProcessAction::Suspend)]
    );
    assert_eq!(
        ran_through_helper(&monitor),
        [(800, ProcessAction::Suspend)]
    );
}

#[test]
fn a_force_kill_on_an_app_names_each_of_its_protected_processes() {
    let bobs_helper = read_by_helper("bob", own(820, CHROME_HELPER));
    let mut processes = chrome_with_updater(read_by_helper);
    processes.push(bobs_helper);
    let monitor = monitor_with(vec![processes]);
    let chrome = app(&monitor, "Google Chrome");

    let ActionCheck::NeedsConfirmation(confirmation) =
        check_app_action(&chrome, ProcessAction::ForceKill)
    else {
        panic!("Force Kill on an App runs without a confirmation");
    };

    assert_eq!(
        confirmation.detail(),
        "It stops at once, with no save and no cleanup. Any work it has not saved is lost. It \
         reaches 2 Protected Processes, which run as other users: Google Chrome Helper (root, \
         PID 800), Google Chrome Helper (bob, PID 820). Acting on them can break macOS or \
         another user's work. ChiBeChi asks the Helper to do it, with admin rights."
    );
}

#[test]
fn in_limited_mode_an_app_action_reaches_only_the_users_own_processes() {
    let mut monitor = monitor_with(vec![chrome_with_updater(limited)]);
    let chrome = app(&monitor, "Google Chrome");

    // Nothing reaches a Protected Process, so there is nothing to confirm.
    let ActionCheck::RunsNow(request) = check_app_action(&chrome, ProcessAction::Suspend) else {
        panic!("Suspend on an App asks for more than a click in Limited Mode");
    };
    let report = monitor.run_action(request);

    assert_eq!(
        report.result,
        ActionResult::PartlyDone {
            failed: 1,
            error: ActionError::NeedsHelper
        }
    );
    assert_eq!(
        report.text(),
        "Could not Suspend 1 of the 3 Processes of Google Chrome: macOS lets ChiBeChi act only \
         on your own Processes, so this one needs the Helper. It reached the others."
    );
    assert_eq!(
        ran(&monitor),
        [(600, ProcessAction::Suspend), (610, ProcessAction::Suspend)]
    );
    assert!(ran_through_helper(&monitor).is_empty());
}

#[test]
fn in_limited_mode_an_app_of_only_protected_processes_needs_the_helper() {
    let monitor = monitor_with(vec![vec![backup_agent(limited)]]);
    let agent = app(&monitor, "Backup Agent");

    let ActionCheck::NeedsHelper(reason) = check_app_action(&agent, ProcessAction::Suspend) else {
        panic!("Suspend on an App of Protected Processes runs in Limited Mode");
    };

    assert_eq!(
        reason,
        "Backup Agent runs as root, not as you, so its Processes are Protected Processes. macOS \
         lets ChiBeChi act on them only through the Helper, which is not installed or not \
         running (Limited Mode)."
    );
}

#[test]
fn quit_on_an_app_reaches_its_protected_app_process_through_the_helper_as_quit() {
    // The Helper cannot send Cmd-Q, only signals: the App Process gets SIGTERM.
    let agent = Process {
        responsible_pid: Value::Available(810),
        ..backup_agent(read_by_helper)
    };
    let mut monitor = monitor_with(vec![vec![agent]]);
    let ActionCheck::NeedsConfirmation(confirmation) =
        check_app_action(&app(&monitor, "Backup Agent"), ProcessAction::Quit)
    else {
        panic!("Quit on a Protected App runs without a confirmation");
    };

    let report = monitor.run_action(confirmation.confirm());

    assert_eq!(report.result, ActionResult::Waiting);
    assert_eq!(ran_through_helper(&monitor), [(810, ProcessAction::Quit)]);
    assert!(monitor.platform().quit_apps().is_empty());
}
