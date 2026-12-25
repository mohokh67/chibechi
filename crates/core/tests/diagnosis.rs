//! Diagnosis through the core API, with a FakePlatform that replays Samples
//! recorded on an Apple Silicon Mac with 12 cores and 32 GB of memory, one per
//! second, without their Processes:
//!
//! - `diagnosis_calm.jsonl`: 70 Samples of the Mac at rest.
//! - `diagnosis_cpu_at_limit.jsonl`: 70 Samples. From Sample 16, a busy loop
//!   runs on every core; the CPU is at 100% from Sample 17.
//!
//! macOS reports yellow or red memory pressure, and swap grows, only while
//! the Mac is really short of memory, which cannot be recorded on demand. So
//! those tests change the recorded memory values to what macOS reports then.
//! The Processes are built here, so no private data from the Mac is in the
//! fixtures.

use std::fs::File;
use std::io::BufReader;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionTarget, Check, Evidence, FakePlatform, Finding, Level, MemoryMetric,
    MemoryPressure, Monitor, NextStep, Process, ProcessAction, ProgramVolume, Sample, Subject,
    TOTAL_CPU, Timestamp, Unavailable, Value, check_action, check_app_action, read_sample_file,
    write_sample_line,
};

const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const CHROME_HELPER: &str = "/Applications/Google Chrome.app/Contents/Frameworks/\
                             Google Chrome Framework.framework/Versions/1/Helpers/\
                             Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
const XCODE: &str = "/Applications/Xcode.app/Contents/MacOS/Xcode";
const SAFARI: &str = "/Applications/Safari.app/Contents/MacOS/Safari";
const WEB_CONTENT: &str = "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/\
                           com.apple.WebKit.WebContent.xpc/Contents/MacOS/\
                           com.apple.WebKit.WebContent";
const MDS: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/\
                   Metadata.framework/Support/mds";

const GB: f64 = 1024.0 * 1024.0 * 1024.0;
const MB: f64 = 1024.0 * 1024.0;

/// The first Sample of `diagnosis_cpu_at_limit.jsonl` at 100% CPU.
const FIRST_AT_LIMIT: usize = 17;

fn recorded(name: &str) -> Vec<Sample> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap()
}

fn calm() -> Vec<Sample> {
    recorded("diagnosis_calm.jsonl")
}

fn cpu_at_limit() -> Vec<Sample> {
    recorded("diagnosis_cpu_at_limit.jsonl")
}

/// A Monitor that has taken every one of `samples`.
fn monitor_with(samples: Vec<Sample>) -> Monitor<FakePlatform> {
    let count = samples.len();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    for _ in 0..count {
        monitor.take_sample();
    }
    monitor
}

/// The only Finding of `monitor`'s Diagnosis.
fn only_finding(monitor: &Monitor<FakePlatform>) -> Finding {
    let mut findings = monitor.diagnosis();
    assert_eq!(findings.len(), 1, "{findings:#?}");
    findings.remove(0)
}

/// A Process of the current user that macOS holds responsible for itself,
/// started at the second of its PID, using `cpu` percent and `memory` bytes.
fn process(pid: u32, path: &str, cpu: f64, memory: f64) -> Process {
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
        started_at: Value::Available(Timestamp::from(
            UNIX_EPOCH + Duration::from_secs(pid.into()),
        )),
        cpu_percent: Value::Available(cpu),
        memory_bytes: Value::Available(memory),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(8.0),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
    }
}

/// Google Chrome: its own Process and a helper, using `cpu` and `memory`
/// each.
fn chrome_app(cpu: [f64; 2], memory: [f64; 2]) -> [Process; 2] {
    [
        process(600, CHROME, cpu[0], memory[0]),
        Process {
            responsible_pid: Value::Available(600),
            ..process(601, CHROME_HELPER, cpu[1], memory[1])
        },
    ]
}

/// Gives each of `samples` from `from` on the Processes `processes`.
fn run(samples: &mut [Sample], from: usize, processes: &[Process]) {
    for sample in &mut samples[from..] {
        sample.processes = Value::Available(processes.to_vec());
    }
}

fn set_pressure(samples: &mut [Sample], from: usize, pressure: MemoryPressure) {
    for sample in &mut samples[from..] {
        sample.memory.pressure = Value::Available(pressure);
    }
}

fn set_cpu_load(samples: &mut [Sample], range: std::ops::Range<usize>, load: f64) {
    for sample in &mut samples[range] {
        sample.cpu.total_load_percent = Value::Available(load);
    }
}

fn evidence(label: &str, value: &str) -> Evidence {
    Evidence {
        label: label.into(),
        value: value.into(),
    }
}

/// The App or Process the next step acts on, and the action.
fn next_step(finding: &Finding) -> (&Subject, ProcessAction) {
    match finding
        .next_step
        .as_ref()
        .expect("the Finding has a next step")
    {
        NextStep::ProcessAction { subject, action } => (subject, *action),
    }
}

// The CPU check.

#[test]
fn the_cpu_check_fires_when_the_cpu_stays_at_its_limit_and_names_the_busiest() {
    let mut samples = cpu_at_limit();
    let [chrome, chrome_helper] = chrome_app([50.0, 30.0], [GB, GB]);
    let processes = [
        process(300, MDS, 5.0, 50.0 * MB),
        chrome,
        chrome_helper,
        process(500, "/opt/homebrew/bin/ffmpeg", 1000.0, GB),
    ];
    run(&mut samples, 0, &processes);
    let newest = samples[69].timestamp;
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.check, Check::Cpu);
    assert_eq!(finding.level, Level::Red);
    assert_eq!(finding.title, "The CPU is at its limit");
    assert_eq!(finding.since, samples[FIRST_AT_LIMIT].timestamp);
    assert!(
        finding.explanation.contains("ffmpeg uses the most CPU now"),
        "{}",
        finding.explanation
    );
    assert_eq!(
        finding.evidence,
        [
            evidence("Total CPU load", "100.0% (At its limit)"),
            evidence("ffmpeg's part of all CPU use", "92%"),
        ]
    );
    assert_eq!(
        finding.top_users,
        [
            evidence("ffmpeg", "1000.0%"),
            evidence("Google Chrome", "80.0%"),
            evidence("mds", "5.0%"),
        ]
    );
    assert_eq!(finding.chart.metric, &TOTAL_CPU);
    assert_eq!(finding.chart.points.len(), 70);
    assert_eq!(finding.chart.points.last().unwrap().timestamp, newest);
    assert_eq!(finding.next_step.as_ref().unwrap().label(), "Quit ffmpeg");
}

#[test]
fn the_cpu_check_stays_quiet_on_a_calm_mac() {
    let mut samples = calm();
    let [chrome, chrome_helper] = chrome_app([3.0, 1.5], [GB, GB]);
    run(
        &mut samples,
        0,
        &[process(300, MDS, 0.4, 50.0 * MB), chrome, chrome_helper],
    );
    let monitor = monitor_with(samples.clone());

    assert_eq!(monitor.diagnosis(), []);
    // The page says how far back the checks looked so far.
    assert_eq!(
        monitor.diagnosis_covers(),
        samples[69].timestamp.duration_since(samples[0].timestamp)
    );
}

#[test]
fn before_the_first_sample_the_diagnosis_covers_nothing() {
    let monitor = Monitor::new(FakePlatform::new(calm()));

    assert_eq!(monitor.diagnosis(), []);
    assert_eq!(monitor.diagnosis_covers(), Duration::ZERO);
}

#[test]
fn the_cpu_check_names_an_app_that_uses_most_of_the_cpu() {
    let mut samples = calm();
    let [chrome, chrome_helper] = chrome_app([50.0, 10.0], [GB, GB]);
    run(
        &mut samples,
        0,
        &[process(300, MDS, 2.0, 50.0 * MB), chrome, chrome_helper],
    );
    // From Sample 20, Chrome uses 250% of the 252% in use.
    let [chrome, chrome_helper] = chrome_app([150.0, 100.0], [GB, GB]);
    let processes = [process(300, MDS, 2.0, 50.0 * MB), chrome, chrome_helper];
    run(&mut samples, 20, &processes);
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.check, Check::Cpu);
    assert_eq!(finding.level, Level::Yellow);
    assert_eq!(finding.title, "Google Chrome uses most of the CPU");
    assert_eq!(finding.since, samples[20].timestamp);
    assert_eq!(
        finding.evidence[0],
        evidence("Google Chrome's part of all CPU use", "99%")
    );
    assert_eq!(finding.evidence[1].label, "Total CPU load");
    let (subject, action) = next_step(&finding);
    let Subject::App(app) = subject else {
        panic!("the next step acts on the App: {subject:?}");
    };
    assert_eq!(app.name, "Google Chrome");
    assert_eq!(app.processes.len(), 2);
    assert_eq!(action, ProcessAction::Quit);
    assert_eq!(
        finding.next_step.as_ref().unwrap().label(),
        "Quit Google Chrome"
    );
}

#[test]
fn an_app_counts_the_cpu_of_the_services_it_uses_even_while_it_rests() {
    // Safari's web pages run in WebKit services outside its bundle, which
    // macOS holds Safari responsible for.
    let mut samples = calm();
    let web_content = |pid| Process {
        responsible_pid: Value::Available(500),
        ..process(pid, WEB_CONTENT, 80.0, GB)
    };
    run(
        &mut samples,
        0,
        &[
            process(500, SAFARI, 0.0, GB),
            web_content(501),
            web_content(502),
            process(300, MDS, 10.0, 50.0 * MB),
        ],
    );
    let monitor = monitor_with(samples);

    let finding = only_finding(&monitor);

    assert_eq!(finding.title, "Safari uses most of the CPU");
    assert_eq!(finding.top_users[0], evidence("Safari", "160.0%"));
}

#[test]
fn the_cpu_check_names_a_runaway_process_outside_any_app() {
    let mut samples = calm();
    let [chrome, chrome_helper] = chrome_app([20.0, 10.0], [GB, GB]);
    let node = process(700, "/opt/homebrew/bin/node", 100.0, 200.0 * MB);
    run(&mut samples, 0, &[chrome, chrome_helper, node.clone()]);
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.title, "node uses most of the CPU");
    assert_eq!(finding.level, Level::Yellow);
    assert_eq!(finding.since, samples[0].timestamp);
    assert_eq!(
        next_step(&finding),
        (&Subject::Process(node), ProcessAction::Quit)
    );
}

#[test]
fn slow_since_follows_the_app_that_uses_most_of_the_cpu_now() {
    let mut samples = calm();
    let [chrome, chrome_helper] = chrome_app([150.0, 100.0], [GB, GB]);
    run(&mut samples, 0, &[chrome, chrome_helper]);
    let [chrome, chrome_helper] = chrome_app([1.0, 1.0], [GB, GB]);
    run(
        &mut samples,
        30,
        &[chrome, chrome_helper, process(800, XCODE, 400.0, GB)],
    );
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.title, "Xcode uses most of the CPU");
    assert_eq!(finding.since, samples[30].timestamp);
}

#[test]
fn a_process_whose_cpu_use_is_unavailable_is_never_named() {
    let mut samples = calm();
    let window_server = Process {
        user: "_windowserver".into(),
        cpu_percent: Value::Unavailable(Unavailable::NeedsHelper),
        ..process(
            150,
            "/System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer",
            0.0,
            GB,
        )
    };
    run(
        &mut samples,
        0,
        &[
            window_server,
            process(700, "/opt/homebrew/bin/node", 150.0, GB),
        ],
    );
    let monitor = monitor_with(samples);

    assert_eq!(only_finding(&monitor).title, "node uses most of the CPU");
}

#[test]
fn a_process_without_a_pid_version_is_never_named() {
    let mut samples = calm();
    // Without its PID version, the busy Process of one Sample could be
    // another Process that got the same PID.
    let node = Process {
        pid_version: Value::Unavailable(Unavailable::NotRecorded),
        ..process(700, "/opt/homebrew/bin/node", 150.0, GB)
    };
    run(&mut samples, 0, &[node]);
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

#[test]
fn a_short_cpu_peak_is_not_a_finding() {
    let mut samples = cpu_at_limit();
    // 25 seconds at the limit, such as while a big App opens.
    samples.truncate(FIRST_AT_LIMIT + 25);
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

// The memory check.

/// The Processes of the memory tests: Google Chrome uses 3.5 GB, Xcode 2 GB,
/// java 1.25 GB, and none of them much CPU.
fn memory_users() -> Vec<Process> {
    let [chrome, chrome_helper] = chrome_app([1.0, 1.0], [GB, 2.5 * GB]);
    vec![
        process(300, MDS, 0.5, 100.0 * MB),
        chrome,
        chrome_helper,
        process(800, XCODE, 1.0, 2.0 * GB),
        process(900, "/usr/bin/java", 1.0, 1.25 * GB),
    ]
}

#[test]
fn the_memory_check_fires_on_high_memory_pressure_and_lists_the_top_memory_users() {
    let mut samples = calm();
    run(&mut samples, 0, &memory_users());
    set_pressure(&mut samples, 25, MemoryPressure::Warning);
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.check, Check::Memory);
    assert_eq!(finding.level, Level::Yellow);
    assert_eq!(finding.title, "Memory pressure is high");
    assert_eq!(finding.since, samples[25].timestamp);
    assert_eq!(
        finding.top_users,
        [
            evidence("Google Chrome", "3.5 GB"),
            evidence("Xcode", "2 GB"),
            evidence("java", "1.25 GB"),
        ]
    );
    assert_eq!(
        finding.evidence,
        [
            evidence("Memory pressure", "High"),
            evidence("Swap used", "0 bytes"),
            evidence("Swap added since the slowness started", "0 bytes"),
        ]
    );
    assert!(
        finding
            .explanation
            .contains("Google Chrome uses the most now"),
        "{}",
        finding.explanation
    );
    assert_eq!(finding.chart.metric, MemoryMetric::Pressure.metric());
    assert_eq!(
        finding.next_step.as_ref().unwrap().label(),
        "Quit Google Chrome"
    );
}

#[test]
fn very_high_memory_pressure_is_a_red_finding() {
    let mut samples = calm();
    run(&mut samples, 0, &memory_users());
    set_pressure(&mut samples, 25, MemoryPressure::Warning);
    set_pressure(&mut samples, 50, MemoryPressure::Critical);
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.level, Level::Red);
    assert_eq!(finding.title, "Memory pressure is very high");
    // The slowness started when the pressure first turned yellow.
    assert_eq!(finding.since, samples[25].timestamp);
}

#[test]
fn the_memory_check_fires_when_swap_keeps_growing() {
    let mut samples = calm();
    run(&mut samples, 0, &memory_users());
    // From Sample 20, macOS moves 25 MB more to swap each second.
    for (index, sample) in samples.iter_mut().enumerate().skip(20) {
        sample.memory.swap_used_bytes = Value::Available((index - 19) as f64 * 25.0 * MB);
    }
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.level, Level::Yellow);
    assert_eq!(finding.title, "Swap keeps growing");
    // Swap counts as growing once it has grown by 100 MB within a minute.
    assert_eq!(finding.since, samples[23].timestamp);
    assert_eq!(finding.chart.metric, MemoryMetric::SwapUsed.metric());
    assert_eq!(
        finding.evidence[1..],
        [
            evidence("Swap used", "1.22 GB"),
            evidence("Swap added since the slowness started", "1.12 GB"),
        ]
    );
}

#[test]
fn the_memory_check_stays_quiet_with_normal_pressure_and_swap_that_stays_put() {
    // Swap can stay used long after heavy work; only growth means the Mac
    // is short of memory now.
    let mut samples = calm();
    run(&mut samples, 0, &memory_users());
    for sample in &mut samples {
        sample.memory.swap_used_bytes = Value::Available(3.0 * GB);
    }
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

#[test]
fn unavailable_values_are_never_a_finding() {
    let mut samples = cpu_at_limit();
    for sample in &mut samples {
        sample.cpu.total_load_percent = Value::Unavailable(Unavailable::NotRecorded);
        sample.memory.pressure = Value::Unavailable(Unavailable::NotRecorded);
        sample.memory.swap_used_bytes = Value::Unavailable(Unavailable::NotRecorded);
    }
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

// Slow since.

#[test]
fn a_short_dip_does_not_move_slow_since() {
    let mut samples = cpu_at_limit();
    set_cpu_load(&mut samples, 40..45, 50.0);
    let monitor = monitor_with(samples.clone());

    assert_eq!(
        only_finding(&monitor).since,
        samples[FIRST_AT_LIMIT].timestamp
    );
}

#[test]
fn slowness_after_a_long_rest_starts_again() {
    let mut samples = cpu_at_limit();
    // 17 seconds of rest, then the CPU is at its limit again.
    set_cpu_load(&mut samples, 20..37, 20.0);
    let monitor = monitor_with(samples.clone());

    assert_eq!(only_finding(&monitor).since, samples[37].timestamp);
}

#[test]
fn a_finding_ends_once_the_slowness_has_stopped_for_15_seconds() {
    let mut samples = cpu_at_limit();
    set_cpu_load(&mut samples, 50..70, 5.0);

    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));
    let mut shown = Vec::new();
    for _ in 0..samples.len() {
        monitor.take_sample();
        shown.push(!monitor.diagnosis().is_empty());
    }

    // On from 30 seconds at the limit, through the first 15 seconds of rest.
    let first_shown = shown.iter().position(|&shown| shown).unwrap();
    let last_shown = shown.iter().rposition(|&shown| shown).unwrap();
    assert_eq!(first_shown, FIRST_AT_LIMIT + 30);
    assert!(shown[first_shown..=last_shown].iter().all(|&shown| shown));
    let rested = samples[last_shown + 1]
        .timestamp
        .duration_since(samples[49].timestamp);
    assert!(rested > Duration::from_secs(15), "{rested:?}");
    assert!(last_shown < 69);
}

#[test]
fn slow_since_reaches_back_at_most_10_minutes() {
    // 12.5 minutes at the limit, one Sample every 5 seconds.
    let at_limit = cpu_at_limit().remove(30);
    let samples: Vec<Sample> = (0..150)
        .map(|index| Sample {
            timestamp: Timestamp::from(
                UNIX_EPOCH
                    + Duration::from_millis(1_798_125_000_000)
                    + Duration::from_secs(index * 5),
            ),
            ..at_limit.clone()
        })
        .collect();
    let newest = samples[149].timestamp;
    let monitor = monitor_with(samples);

    let finding = only_finding(&monitor);

    assert_eq!(
        newest.duration_since(finding.since),
        Duration::from_secs(10 * 60)
    );
    assert_eq!(finding.chart.points.len(), 121);
    assert_eq!(monitor.diagnosis_covers(), Duration::from_secs(10 * 60));
}

// Ranking.

#[test]
fn a_red_finding_ranks_above_a_yellow_one() {
    let mut samples = calm();
    let [chrome, chrome_helper] = chrome_app([150.0, 100.0], [GB, 2.5 * GB]);
    run(&mut samples, 0, &[chrome, chrome_helper]);
    set_pressure(&mut samples, 30, MemoryPressure::Critical);
    let monitor = monitor_with(samples);

    let ranked: Vec<(Check, Level)> = monitor
        .diagnosis()
        .iter()
        .map(|finding| (finding.check, finding.level))
        .collect();

    // The CPU Finding started first, but slows the Mac less.
    assert_eq!(
        ranked,
        [(Check::Memory, Level::Red), (Check::Cpu, Level::Yellow)]
    );
}

#[test]
fn of_two_findings_with_the_same_level_the_older_one_ranks_first() {
    for (pressure_from, expected) in [
        (5, [Check::Memory, Check::Cpu]),
        (30, [Check::Cpu, Check::Memory]),
    ] {
        let mut samples = cpu_at_limit();
        set_pressure(&mut samples, pressure_from, MemoryPressure::Critical);
        let monitor = monitor_with(samples);

        let ranked: Vec<Check> = monitor
            .diagnosis()
            .iter()
            .map(|finding| finding.check)
            .collect();

        assert_eq!(ranked, expected, "pressure red from Sample {pressure_from}");
    }
}

// Next steps.

#[test]
fn nothing_runs_until_the_user_clicks_the_next_step() {
    let mut samples = calm();
    run(&mut samples, 0, &memory_users());
    set_pressure(&mut samples, 0, MemoryPressure::Critical);
    let mut monitor = monitor_with(samples);

    let finding = only_finding(&monitor);
    assert_eq!(monitor.platform().ran_actions(), []);
    assert_eq!(monitor.platform().quit_apps(), []);

    // The click: the next step goes through the same check as the action
    // bar, then to the Monitor.
    let (Subject::App(app), action) = next_step(&finding) else {
        panic!("the next step acts on Google Chrome");
    };
    let ActionCheck::RunsNow(request) = check_app_action(app, action) else {
        panic!("Quit runs at once, with no confirmation");
    };
    monitor.run_action(request);

    assert_eq!(
        monitor.platform().quit_apps(),
        [ActionTarget {
            pid: 600,
            pid_version: 10_600,
        }]
    );
}

#[test]
fn a_next_step_on_a_critical_process_is_blocked_like_anywhere_else() {
    let mut samples = calm();
    let kernel_task = Process {
        user: "root".into(),
        parent_pid: Value::Available(0),
        ..process(0, "kernel_task", 300.0, GB)
    };
    run(
        &mut samples,
        0,
        &[kernel_task, process(300, MDS, 2.0, 50.0 * MB)],
    );
    let monitor = monitor_with(samples);

    let finding = only_finding(&monitor);
    let (Subject::Process(process), action) = next_step(&finding) else {
        panic!("the next step acts on kernel_task");
    };

    assert!(matches!(
        check_action(process, action),
        ActionCheck::Blocked(_)
    ));
}

// Record mode.

#[test]
fn record_mode_saves_each_sample_as_the_platform_took_it() {
    let mut samples = calm();
    samples.truncate(3);
    run(&mut samples, 0, &memory_users());
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));
    let mut file = Vec::new();

    for _ in 0..samples.len() {
        monitor.take_sample();
        write_sample_line(&mut file, &monitor.newest_sample().unwrap()).unwrap();
    }

    assert_eq!(read_sample_file(&file[..]).unwrap(), samples);
}

#[test]
fn record_mode_has_nothing_to_save_before_the_first_sample() {
    let monitor = Monitor::new(FakePlatform::new(calm()));

    assert_eq!(monitor.newest_sample(), None);
}
