//! Process Actions through the core API with a FakePlatform: which actions
//! run at once, which need confirmation, which are blocked, the result the
//! user reads, and what the Platform was asked to run.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionError, ActionResult, ActionTarget, Cpu, FakePlatform, Monitor, Process,
    ProcessAction, ProgramVolume, QUIT_WAIT, Sample, Signal, Timestamp, Value, check_action,
};

/// A Process of the current user, as the real Platform reads it.
fn process(pid: u32, pid_version: u32, name: &str) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid_version),
        name: name.into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(format!("/usr/local/bin/{name}")),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(1.0),
        memory_bytes: Value::Available(10_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(1.0),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

fn cargo() -> Process {
    process(4096, 7, "cargo")
}

fn kernel_task() -> Process {
    process(0, 0, "kernel_task")
}

fn launchd() -> Process {
    process(1, 1050, "launchd")
}

fn sample_at(millis: u64, processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_millis(millis)),
        cpu: Cpu::default(),
        gpu: Default::default(),
        disk: Default::default(),
        processes: Value::Available(processes),
        sensors: Default::default(),
        battery: Default::default(),
        memory: Default::default(),
        network: Default::default(),
        thermal_state: Default::default(),
        sockets: Value::default(),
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

/// The Process Actions the FakePlatform ran, by PID.
fn ran(monitor: &Monitor<FakePlatform>) -> Vec<(u32, ProcessAction)> {
    monitor
        .platform()
        .ran_actions()
        .iter()
        .map(|(target, action)| (target.pid, *action))
        .collect()
}

/// Every Process Action the user can pick, Send Signal with every signal
/// included.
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
fn each_action_sends_its_unix_signal() {
    for (action, signal) in [
        (ProcessAction::Quit, "SIGTERM"),
        (ProcessAction::ForceKill, "SIGKILL"),
        (ProcessAction::Suspend, "SIGSTOP"),
        (ProcessAction::Resume, "SIGCONT"),
        (ProcessAction::SendSignal(Signal::SIGUSR1), "SIGUSR1"),
    ] {
        assert_eq!(action.signal().name(), signal, "{}", action.name());
    }
}

#[test]
fn quit_suspend_resume_and_send_signal_run_on_the_first_click() {
    for action in [
        ProcessAction::Quit,
        ProcessAction::Suspend,
        ProcessAction::Resume,
        ProcessAction::SendSignal(Signal::SIGHUP),
    ] {
        let mut monitor = monitor_with(vec![vec![cargo()]]);

        let ActionCheck::RunsNow(request) = check_action(&cargo(), action) else {
            panic!("{} asks for more than a click", action.name());
        };
        assert!(ran(&monitor).is_empty(), "checking runs nothing");
        monitor.run_action(request);

        assert_eq!(ran(&monitor), [(4096, action)]);
    }
}

#[test]
fn the_platform_is_asked_for_exactly_the_process_the_user_saw() {
    let mut monitor = monitor_with(vec![vec![cargo()]]);
    let ActionCheck::RunsNow(request) = check_action(&cargo(), ProcessAction::Suspend) else {
        panic!("Suspend asks for more than a click");
    };

    monitor.run_action(request);

    assert_eq!(
        monitor.platform().ran_actions(),
        [(
            ActionTarget {
                pid: 4096,
                pid_version: 7
            },
            ProcessAction::Suspend
        )]
    );
}

#[test]
fn force_kill_runs_only_after_the_user_confirms() {
    let mut monitor = monitor_with(vec![vec![cargo()]]);

    let ActionCheck::NeedsConfirmation(confirmation) =
        check_action(&cargo(), ProcessAction::ForceKill)
    else {
        panic!("Force Kill runs without a confirmation");
    };
    assert_eq!(confirmation.question(), "Force Kill cargo (PID 4096)?");
    assert_eq!(
        confirmation.detail(),
        "It stops at once, with no save and no cleanup. Any work it has not saved is lost."
    );
    assert!(
        ran(&monitor).is_empty(),
        "nothing runs before the user confirms"
    );

    let report = monitor.run_action(confirmation.confirm());

    assert_eq!(report.result, ActionResult::Done);
    assert_eq!(report.text(), "Force Killed cargo (PID 4096).");
    assert_eq!(ran(&monitor), [(4096, ProcessAction::ForceKill)]);
}

#[test]
fn sending_sigkill_is_a_force_kill_and_needs_confirmation_too() {
    let action = ProcessAction::SendSignal(Signal::SIGKILL);

    let ActionCheck::NeedsConfirmation(confirmation) = check_action(&cargo(), action) else {
        panic!("SIGKILL is sent without a confirmation");
    };

    assert_eq!(confirmation.question(), "Send SIGKILL to cargo (PID 4096)?");
    assert_eq!(confirmation.action(), action);
}

#[test]
fn every_process_action_on_a_critical_process_is_blocked_with_a_reason() {
    for critical in [kernel_task(), launchd()] {
        for action in every_action() {
            let ActionCheck::Blocked(reason) = check_action(&critical, action) else {
                panic!("{} on {} is not blocked", action.name(), critical.name);
            };
            assert_eq!(
                reason,
                format!(
                    "{} is a Critical Process. Any Process Action on it could crash the Mac, so \
                     ChiBeChi blocks them all.",
                    critical.name
                )
            );
        }
    }
}

#[test]
fn a_quit_waits_and_is_done_once_the_process_ends() {
    let mut monitor = monitor_with(vec![vec![cargo()], vec![]]);
    let ActionCheck::RunsNow(request) = check_action(&cargo(), ProcessAction::Quit) else {
        panic!("Quit asks for more than a click");
    };

    let report = monitor.run_action(request);
    assert_eq!(report.result, ActionResult::Waiting);
    assert_eq!(
        report.text(),
        "Asked cargo (PID 4096) to quit. Waiting for it to end."
    );

    monitor.take_sample();

    let report = monitor.last_action().unwrap();
    assert_eq!(report.result, ActionResult::Done);
    assert_eq!(report.text(), "cargo (PID 4096) quit.");
}

#[test]
fn a_quit_is_refused_while_the_process_still_runs_after_the_wait() {
    let wait = QUIT_WAIT.as_millis() as u64;
    let samples = vec![
        sample_at(0, vec![cargo()]),
        sample_at(wait - 1_000, vec![cargo()]),
        sample_at(wait, vec![cargo()]),
        sample_at(wait + 1_000, vec![]),
    ];
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();
    let ActionCheck::RunsNow(request) = check_action(&cargo(), ProcessAction::Quit) else {
        panic!("Quit asks for more than a click");
    };
    monitor.run_action(request);

    monitor.take_sample();
    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Waiting);

    monitor.take_sample();
    let report = monitor.last_action().unwrap();
    assert_eq!(report.result, ActionResult::Refused);
    assert_eq!(
        report.text(),
        "cargo (PID 4096) has not quit. It may still be saving its work, be Suspended, or \
         refuse to quit. Force Kill stops it at once, without saving."
    );

    // It may still end later, after saving its work.
    monitor.take_sample();
    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Done);
}

#[test]
fn a_quit_process_whose_pid_went_to_a_new_process_has_quit() {
    let mut monitor = monitor_with(vec![vec![cargo()], vec![process(4096, 9, "zsh")]]);
    let ActionCheck::RunsNow(request) = check_action(&cargo(), ProcessAction::Quit) else {
        panic!("Quit asks for more than a click");
    };
    monitor.run_action(request);

    monitor.take_sample();

    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Done);
}

#[test]
fn a_process_action_never_reaches_a_new_process_with_the_same_pid() {
    // The user opens the Force Kill confirmation for cargo. Before they
    // confirm, cargo ends and macOS gives its PID to a new Process.
    let mut monitor = monitor_with(vec![vec![cargo()], vec![process(4096, 9, "zsh")]]);
    let ActionCheck::NeedsConfirmation(confirmation) =
        check_action(&cargo(), ProcessAction::ForceKill)
    else {
        panic!("Force Kill runs without a confirmation");
    };
    monitor.take_sample();

    let report = monitor.run_action(confirmation.confirm());

    assert_eq!(report.result, ActionResult::Failed(ActionError::Ended));
    assert_eq!(
        report.text(),
        "Could not Force Kill cargo (PID 4096): it is no longer running. Nothing was sent."
    );
    assert!(ran(&monitor).is_empty());
}

#[test]
fn an_action_on_a_process_that_ended_fails_with_a_reason() {
    let mut monitor = monitor_with(vec![vec![cargo()], vec![]]);
    monitor.take_sample();
    let ActionCheck::RunsNow(request) =
        check_action(&cargo(), ProcessAction::SendSignal(Signal::SIGHUP))
    else {
        panic!("Send Signal asks for more than a click");
    };

    let report = monitor.run_action(request);

    assert_eq!(report.result, ActionResult::Failed(ActionError::Ended));
    assert_eq!(
        report.text(),
        "Could not send SIGHUP to cargo (PID 4096): it is no longer running. Nothing was sent."
    );
    assert!(ran(&monitor).is_empty());
}

#[test]
fn a_process_without_a_pid_version_is_never_acted_on_by_pid_alone() {
    // Saved by a version of ChiBeChi that did not record PID versions.
    let line = br#"{"timestamp":0,"processes":{"available":[{"pid":4096,"name":"cargo","user":"alice"}]}}"#;
    let samples = chibechi_core::read_sample_file(&line[..]).unwrap();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();
    let old_cargo = monitor.processes().unwrap()[0].clone();
    let ActionCheck::RunsNow(request) = check_action(&old_cargo, ProcessAction::Suspend) else {
        panic!("Suspend asks for more than a click");
    };

    let report = monitor.run_action(request);

    assert_eq!(
        report.result,
        ActionResult::Failed(ActionError::Unidentified)
    );
    assert_eq!(
        report.text(),
        "Could not Suspend cargo (PID 4096): ChiBeChi cannot tell it apart from a later Process \
         with the same PID. Nothing was sent."
    );
    assert!(ran(&monitor).is_empty());
}

#[test]
fn suspend_resume_and_send_signal_say_what_they_did() {
    for (action, text) in [
        (
            ProcessAction::Suspend,
            "Suspended cargo (PID 4096). Resume it to let it run again.",
        ),
        (ProcessAction::Resume, "Resumed cargo (PID 4096)."),
        (
            ProcessAction::SendSignal(Signal::SIGINFO),
            "Sent SIGINFO to cargo (PID 4096).",
        ),
    ] {
        let mut monitor = monitor_with(vec![vec![cargo()]]);
        let ActionCheck::RunsNow(request) = check_action(&cargo(), action) else {
            panic!("{} asks for more than a click", action.name());
        };

        let report = monitor.run_action(request);

        assert_eq!(report.result, ActionResult::Done);
        assert_eq!(report.result.name(), "Done");
        assert_eq!(report.text(), text);
    }
}

#[test]
fn a_process_is_the_same_only_with_the_same_pid_and_pid_version() {
    let mut busier_cargo = cargo();
    busier_cargo.cpu_percent = Value::Available(90.0);
    let mut unidentified_cargo = cargo();
    unidentified_cargo.pid_version = Value::default();

    assert!(cargo().is_same_process(&busier_cargo));
    assert!(!cargo().is_same_process(&process(4096, 9, "cargo")));
    assert!(!cargo().is_same_process(&process(4097, 7, "cargo")));
    assert!(!unidentified_cargo.is_same_process(&unidentified_cargo));
}

#[test]
fn taking_samples_never_runs_a_process_action() {
    let mut monitor = monitor_with(vec![vec![cargo()]; 5]);
    for _ in 1..5 {
        monitor.take_sample();
    }

    assert!(ran(&monitor).is_empty());
    assert!(monitor.last_action().is_none());
}

#[test]
fn every_action_has_a_one_sentence_plain_words_tooltip() {
    for action in every_action() {
        let summary = action.summary();
        assert!(summary.ends_with('.'), "{}: {summary}", action.name());
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the tooltip of {} is one sentence: {summary}",
            action.name()
        );
    }
}

#[test]
fn send_signal_offers_every_macos_signal_in_number_order() {
    let names = Signal::ALL.map(Signal::name);

    assert_eq!(names.len(), 31);
    assert_eq!(
        [
            names[0], names[8], names[14], names[16], names[18], names[30]
        ],
        [
            "SIGHUP", "SIGKILL", "SIGTERM", "SIGSTOP", "SIGCONT", "SIGUSR2"
        ]
    );
    for signal in Signal::ALL {
        assert!(signal.summary().ends_with('.'), "{}", signal.name());
    }
}
