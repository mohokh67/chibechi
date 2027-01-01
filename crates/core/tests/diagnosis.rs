//! Diagnosis through the core API, with a FakePlatform that replays Samples
//! recorded on an Apple Silicon Mac with 12 cores and 32 GB of memory, one per
//! second, without their Processes:
//!
//! - `diagnosis_calm.jsonl`: 70 Samples of the Mac at rest.
//! - `diagnosis_cpu_at_limit.jsonl`: 70 Samples. From Sample 16, a busy loop
//!   runs on every core; the CPU is at 100% from Sample 17.
//! - `diagnosis_rest.jsonl`: 70 Samples of the Mac at rest, with the GPU, the
//!   disk and the thermal state too. The GPU load stays below 50%, the
//!   startup volume is 78% used and macOS says the thermal state is nominal.
//! - `diagnosis_heavy.jsonl`: 70 Samples. From Sample 15,
//!   `scripts/heavy-work.swift` runs a busy loop on every core and keeps the
//!   GPU busy; both are at their limit from Sample 16. The performance cluster
//!   runs at its top speed at first, then slower as the chip warms: below 90%
//!   of its top speed from Sample 31, 78% at the end. macOS says the thermal
//!   state is nominal all the time.
//!
//! macOS reports yellow or red memory pressure, and swap grows, only while
//! the Mac is really short of memory, and it reports a serious or critical
//! thermal state only after long heavy work in a warm place. Neither can be
//! recorded on demand, so those tests change the recorded values to what
//! macOS reports then. The Processes are built here, so no private data from
//! the Mac is in the fixtures.

use std::fs::File;
use std::io::BufReader;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionTarget, Check, DiskMetric, Evidence, FakePlatform, Finding, GpuMetric,
    Level, MemoryMetric, MemoryPressure, Monitor, NextStep, Process, ProcessAction, ProgramVolume,
    SPACE_USED, Sample, SettingsPane, Subject, THERMAL_STATE, TOTAL_CPU, ThermalState, Timestamp,
    TopUser, Unavailable, Value, check_app_action, read_sample_file, write_sample_line,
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
const WINDOW_SERVER: &str =
    "/System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer";
const GAME: &str = "/Applications/Game.app/Contents/MacOS/Game";
const RSYNC: &str = "/opt/homebrew/bin/rsync";
/// Where Spotlight's programs are on macOS 27.3.
const SPOTLIGHT: &str = "/System/Library/Frameworks/CoreServices.framework/Versions/A/\
                         Frameworks/Metadata.framework/Versions/A/Support";
const BACKUPD: &str = "/System/Library/CoreServices/TimeMachine/backupd";
const SOFTWAREUPDATED: &str = "/System/Library/PrivateFrameworks/\
                               MobileSoftwareUpdate.framework/Support/softwareupdated";
const PHOTOANALYSISD: &str = "/System/Library/PrivateFrameworks/PhotoAnalysis.framework/\
                              Versions/A/Support/photoanalysisd";

const GB: f64 = 1024.0 * 1024.0 * 1024.0;
const MB: f64 = 1024.0 * 1024.0;

/// The first Sample of `diagnosis_cpu_at_limit.jsonl` at 100% CPU.
const FIRST_AT_LIMIT: usize = 17;

/// The first Sample of `diagnosis_heavy.jsonl` with the GPU at its limit.
const FIRST_GPU_AT_LIMIT: usize = 16;

/// The first Sample of `diagnosis_heavy.jsonl` with the performance cluster
/// below 90% of its top speed.
const FIRST_HELD_BACK: usize = 31;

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

fn rest() -> Vec<Sample> {
    recorded("diagnosis_rest.jsonl")
}

fn heavy() -> Vec<Sample> {
    recorded("diagnosis_heavy.jsonl")
}

/// A Monitor that has taken every one of `samples`.
fn monitor_with(samples: Vec<Sample>) -> Monitor<FakePlatform> {
    let count = samples.len();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    // So next steps hold each Process as built here, network values too.
    monitor.watch_process_traffic(true);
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

/// The only Finding of `check` in `monitor`'s Diagnosis.
fn finding_of(monitor: &Monitor<FakePlatform>, check: Check) -> Finding {
    let mut findings: Vec<Finding> = monitor
        .diagnosis()
        .into_iter()
        .filter(|finding| finding.check == check)
        .collect();
    assert_eq!(findings.len(), 1, "{findings:#?}");
    findings.remove(0)
}

/// The check of each Finding in `monitor`'s Diagnosis, in rank order.
fn checks(monitor: &Monitor<FakePlatform>) -> Vec<Check> {
    monitor
        .diagnosis()
        .iter()
        .map(|finding| finding.check)
        .collect()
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
        idle_read_at: None,
        gpu_read_less_often: false,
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

fn set_thermal_state(samples: &mut [Sample], from: usize, state: Value<ThermalState>) {
    for sample in &mut samples[from..] {
        sample.thermal_state = state.clone();
    }
}

/// Makes `free` of each volume free, from 0 to 1.
fn set_free_space(samples: &mut [Sample], free: f64) {
    for sample in samples {
        let Value::Available(volumes) = &mut sample.disk.volumes else {
            panic!("the fixture has its volumes");
        };
        for volume in volumes {
            volume.free_bytes = volume.total_bytes * free;
        }
    }
}

/// A Process that reads `read` and writes `write` bytes each second, with a
/// little CPU.
fn disk_user(pid: u32, path: &str, read: f64, write: f64) -> Process {
    Process {
        disk_read_bytes_per_second: Value::Available(read),
        disk_write_bytes_per_second: Value::Available(write),
        ..process(pid, path, 5.0, 100.0 * MB)
    }
}

/// A Process of Spotlight's `program`, using `cpu` percent.
fn spotlight(pid: u32, program: &str, cpu: f64) -> Process {
    process(pid, &format!("{SPOTLIGHT}/{program}"), cpu, 100.0 * MB)
}

fn evidence(label: &str, value: &str) -> Evidence {
    Evidence {
        label: label.into(),
        value: value.into(),
    }
}

/// The App in /Applications named `name`, as a top user.
fn top_app(name: &str, value: &str) -> TopUser {
    TopUser {
        app_bundle: Some(format!("/Applications/{name}.app")),
        ..top_process(name, value)
    }
}

/// A Process of no App, as a top user.
fn top_process(name: &str, value: &str) -> TopUser {
    TopUser {
        name: name.into(),
        app_bundle: None,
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
        other => panic!("the next step is a Process Action: {other:?}"),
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
    assert_eq!(finding.app_bundle, None);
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
            top_process("ffmpeg", "1000.0%"),
            top_app("Google Chrome", "80.0%"),
            top_process("mds", "5.0%"),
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
    assert_eq!(
        finding.app_bundle.as_deref(),
        Some("/Applications/Google Chrome.app")
    );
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
    assert_eq!(finding.top_users[0], top_app("Safari", "160.0%"));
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
            top_app("Google Chrome", "3.5 GB"),
            top_app("Xcode", "2 GB"),
            top_process("java", "1.25 GB"),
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
fn a_finding_that_counts_a_process_read_less_often_says_so() {
    let mut samples = calm();
    run(&mut samples, 0, &memory_users());
    set_pressure(&mut samples, 25, MemoryPressure::Warning);
    assert_eq!(only_finding(&monitor_with(samples.clone())).idle_note, None);

    // Xcode rests: its values are from a read a few Samples ago.
    let mut processes = memory_users();
    processes[3].idle_read_at = Some(samples[60].timestamp);
    run(&mut samples, 60, &processes);
    let finding = only_finding(&monitor_with(samples));

    assert!(
        finding
            .idle_note
            .as_ref()
            .is_some_and(|note| note.contains("up to 5 seconds old")),
        "{:?}",
        finding.idle_note
    );
    // The numbers stay the same: only the note tells their age.
    assert_eq!(finding.top_users[1], top_app("Xcode", "2 GB"));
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

/// A Sample `spacing` milliseconds after the one before for each of `loads`,
/// total CPU load in percent.
fn loads_apart(spacing: u64, loads: &[f64]) -> Vec<Sample> {
    let recorded = cpu_at_limit().remove(30);
    let start = UNIX_EPOCH + Duration::from_secs(1_798_125_000);
    (0..)
        .zip(loads)
        .map(|(index, &load)| {
            let mut sample = recorded.clone();
            sample.timestamp = Timestamp::from(start + Duration::from_millis(index * spacing));
            sample.cpu.total_load_percent = Value::Available(load);
            sample
        })
        .collect()
}

/// Whether the Diagnosis has a Finding after each of `samples`.
fn shown_after_each(samples: &[Sample]) -> Vec<bool> {
    let mut monitor = Monitor::new(FakePlatform::new(samples.to_vec()));
    samples
        .iter()
        .map(|_| {
            monitor.take_sample();
            !monitor.diagnosis().is_empty()
        })
        .collect()
}

#[test]
fn with_samples_5_seconds_apart_a_cause_must_last_30_seconds_and_ends_after_15() {
    // At the limit from 0 to 40 s, then at rest.
    let mut loads = vec![100.0; 9];
    loads.extend([5.0; 6]);
    let samples = loads_apart(5_000, &loads);

    let shown: Vec<usize> = shown_after_each(&samples)
        .iter()
        .enumerate()
        .filter_map(|(index, &shown)| shown.then_some(index * 5))
        .collect();

    assert_eq!(shown, [30, 35, 40, 45, 50, 55]);
}

#[test]
fn with_samples_5_seconds_apart_only_a_dip_of_more_than_15_seconds_moves_slow_since() {
    // On a Mac the Samples come up to 5.4 seconds apart: 2 Samples of rest are
    // then more than 15 seconds between two at the limit.
    for (spacing, low, moves) in [
        (5_000, 1, false),
        (5_000, 2, false),
        (5_000, 3, true),
        (5_350, 1, false),
        (5_350, 2, true),
    ] {
        let mut loads = vec![100.0; 8];
        loads.extend(vec![20.0; low]);
        loads.extend([100.0; 8]);
        let samples = loads_apart(spacing, &loads);
        let since = if moves { 8 + low } else { 0 };
        let monitor = monitor_with(samples.clone());

        assert_eq!(
            only_finding(&monitor).since,
            samples[since].timestamp,
            "{low} Samples of rest, {spacing} ms apart"
        );
    }
}

#[test]
fn a_cause_that_lasts_while_the_window_closes_and_opens_counts_its_whole_time() {
    // At the limit all the time: 10 s with the window open, 15 s closed, then
    // open again.
    let mut samples = loads_apart(1_000, &[100.0; 36]);
    let mut second = 0;
    samples.retain(|_| {
        let taken = !(10..25).contains(&second) || second % 5 == 0;
        second += 1;
        taken
    });
    let first = samples[0].timestamp;

    let shown = shown_after_each(&samples);

    let first_shown = shown.iter().position(|&shown| shown).unwrap();
    assert_eq!(
        samples[first_shown].timestamp.duration_since(first),
        Duration::from_secs(30)
    );
    assert!(shown[first_shown..].iter().all(|&shown| shown));
    assert_eq!(only_finding(&monitor_with(samples)).since, first);
}

#[test]
fn swap_that_grows_is_found_with_samples_5_seconds_apart() {
    let mut samples = loads_apart(5_000, &[5.0; 14]);
    // 25 MB more each second, as in the test with a Sample each second.
    for (index, sample) in samples.iter_mut().enumerate() {
        sample.memory.swap_used_bytes = Value::Available(index as f64 * 5.0 * 25.0 * MB);
    }
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.title, "Swap keeps growing");
    // The first Sample 100 MB or more above the first.
    assert_eq!(finding.since, samples[1].timestamp);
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

/// kernel_task, a Critical Process, using `cpu` percent and `memory` bytes.
fn kernel_task(cpu: f64, memory: f64) -> Process {
    Process {
        user: "root".into(),
        parent_pid: Value::Available(0),
        ..process(0, "kernel_task", cpu, memory)
    }
}

/// Checks that `finding` names kernel_task and says that it cannot be quit,
/// with no advice and no button to quit it.
fn assert_says_kernel_task_cannot_be_quit(finding: &Finding) {
    const CANNOT_QUIT: &str =
        "This Process is a part of macOS that must keep running, so you cannot quit it.";
    let explanation = &finding.explanation;
    assert!(explanation.contains("kernel_task"), "{explanation}");
    assert!(explanation.contains(CANNOT_QUIT), "{explanation}");
    assert!(
        !explanation.replace(CANNOT_QUIT, "").contains("quit it"),
        "{explanation}"
    );
    assert_eq!(finding.next_step, None, "{:?}", finding.check);
}

#[test]
fn a_critical_process_that_uses_most_of_the_cpu_is_named_but_never_to_quit() {
    let mut samples = calm();
    run(
        &mut samples,
        0,
        &[kernel_task(300.0, GB), process(300, MDS, 2.0, 50.0 * MB)],
    );

    let finding = only_finding(&monitor_with(samples));

    assert_eq!(finding.title, "kernel_task uses most of the CPU");
    assert_says_kernel_task_cannot_be_quit(&finding);
}

#[test]
fn every_check_that_names_a_critical_process_says_it_cannot_be_quit() {
    let mut samples = heavy();
    let busy = Process {
        disk_write_bytes_per_second: Value::Available(150.0 * MB),
        ..kernel_task(900.0, 8.0 * GB)
    };
    let [chrome, chrome_helper] = chrome_app([50.0, 50.0], [GB, GB]);
    run(&mut samples, 0, &[busy, chrome, chrome_helper]);
    set_pressure(&mut samples, 0, MemoryPressure::Warning);
    set_thermal_state(&mut samples, 0, Value::Available(ThermalState::Serious));
    let monitor = monitor_with(samples);

    for check in [Check::Cpu, Check::Memory, Check::Disk, Check::Heat] {
        assert_says_kernel_task_cannot_be_quit(&finding_of(&monitor, check));
    }
}

#[test]
fn the_gpu_check_never_names_a_critical_process() {
    let mut samples = heavy();
    let kernel_task = Process {
        gpu_percent: Value::Available(70.0),
        ..kernel_task(5.0, GB)
    };
    let game = Process {
        gpu_percent: Value::Available(25.0),
        ..process(800, GAME, 90.0, 2.0 * GB)
    };
    run(&mut samples, 0, &[kernel_task, game]);

    let finding = finding_of(&monitor_with(samples), Check::Gpu);

    assert_eq!(finding.next_step.as_ref().unwrap().label(), "Quit Game");
}

// The GPU check.

#[test]
fn the_gpu_check_fires_when_the_gpu_stays_at_its_limit_and_names_an_app_to_quit() {
    let mut samples = heavy();
    let window_server = Process {
        user: "_windowserver".into(),
        gpu_percent: Value::Available(70.0),
        ..process(150, WINDOW_SERVER, 20.0, GB)
    };
    let game = Process {
        gpu_percent: Value::Available(25.0),
        ..process(800, GAME, 90.0, 2.0 * GB)
    };
    run(&mut samples, 0, &[window_server, game]);
    let monitor = monitor_with(samples.clone());

    let finding = finding_of(&monitor, Check::Gpu);

    assert_eq!(finding.level, Level::Red);
    assert_eq!(finding.title, "The GPU is at its limit");
    assert_eq!(finding.since, samples[FIRST_GPU_AT_LIMIT].timestamp);
    assert_eq!(
        finding.evidence,
        [
            evidence("GPU load", "95.5% (At its limit)"),
            evidence("Game's GPU use", "25.0%"),
        ]
    );
    assert_eq!(
        finding.top_users,
        [
            top_process("WindowServer", "70.0%"),
            top_app("Game", "25.0%"),
        ]
    );
    assert_eq!(finding.chart.metric, GpuMetric::Load.metric());
    // WindowServer draws the screen for every App: quitting it would log
    // the user out, so the next step names the busiest App instead.
    assert_eq!(finding.next_step.as_ref().unwrap().label(), "Quit Game");
    assert_eq!(finding.idle_note, None);
}

#[test]
fn the_gpu_check_says_when_a_process_is_read_less_often() {
    let mut samples = heavy();
    let idle = Process {
        gpu_read_less_often: true,
        ..process(900, "/Applications/Notes.app/Contents/MacOS/Notes", 0.0, GB)
    };
    run(&mut samples, 0, &[idle]);

    let finding = finding_of(&monitor_with(samples), Check::Gpu);

    let note = finding.idle_note.unwrap();
    assert!(note.contains("whose GPU time has not grown"), "{note}");
}

#[test]
fn a_short_gpu_peak_is_not_a_finding() {
    let mut samples = heavy();
    samples.truncate(FIRST_GPU_AT_LIMIT + 25);
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

// The disk check.

#[test]
fn the_disk_check_fires_when_the_startup_volume_is_almost_full() {
    let mut samples = rest();
    set_free_space(&mut samples, 0.05);
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.check, Check::Disk);
    assert_eq!(finding.level, Level::Red);
    assert_eq!(finding.title, "Macintosh HD is almost full");
    assert_eq!(finding.since, samples[0].timestamp);
    assert_eq!(
        finding.evidence,
        [
            evidence("Space used", "95% (Almost full)"),
            evidence("Macintosh HD", "469.62 GB used of 494.33 GB, 24.72 GB free"),
        ]
    );
    assert_eq!(finding.chart.metric, &SPACE_USED);
    let next_step = finding.next_step.unwrap();
    assert_eq!(next_step, NextStep::OpenSettings(SettingsPane::Storage));
    assert_eq!(next_step.label(), "Open Storage settings");
}

#[test]
fn the_disk_check_stays_quiet_while_more_than_10_percent_is_free() {
    // As recorded, 78% used; then 89% used, which is yellow.
    for free in [None, Some(0.11)] {
        let mut samples = rest();
        if let Some(free) = free {
            set_free_space(&mut samples, free);
        }
        let monitor = monitor_with(samples);

        assert_eq!(monitor.diagnosis(), [], "free: {free:?}");
    }
}

#[test]
fn the_disk_check_fires_when_one_process_keeps_the_disk_busy() {
    let mut samples = rest();
    let rsync = |write| disk_user(700, RSYNC, 2.0 * MB, write);
    let tar = disk_user(701, "/usr/bin/tar", 3.0 * MB, 0.0);
    run(&mut samples, 0, &[rsync(MB), tar.clone()]);
    run(&mut samples, 20, &[rsync(150.0 * MB), tar]);
    let monitor = monitor_with(samples.clone());

    let finding = only_finding(&monitor);

    assert_eq!(finding.check, Check::Disk);
    assert_eq!(finding.level, Level::Yellow);
    assert_eq!(finding.title, "rsync uses the disk heavily");
    assert_eq!(finding.since, samples[20].timestamp);
    assert_eq!(
        finding.evidence[..2],
        [
            evidence("rsync reads", "2.1 MB/s"),
            evidence("rsync writes", "157.3 MB/s"),
        ]
    );
    assert_eq!(finding.evidence[2].label, "Disk read speed");
    assert_eq!(finding.evidence[3].label, "Disk write speed");
    assert_eq!(
        finding.top_users,
        [
            top_process("rsync", "159.4 MB/s"),
            top_process("tar", "3.1 MB/s"),
        ]
    );
    assert_eq!(finding.chart.metric, DiskMetric::WriteSpeed.metric());
    assert_eq!(
        next_step(&finding),
        (&Subject::Process(rsync(150.0 * MB)), ProcessAction::Quit)
    );
}

#[test]
fn a_disk_finding_gives_the_app_of_the_process_it_names() {
    let mut samples = rest();
    let writer = Process {
        responsible_pid: Value::Available(500),
        ..disk_user(501, WEB_CONTENT, 0.0, 150.0 * MB)
    };
    run(&mut samples, 0, &[process(500, SAFARI, 0.0, GB), writer]);
    let monitor = monitor_with(samples);

    let finding = only_finding(&monitor);

    let safari = Some(String::from("/Applications/Safari.app"));
    assert_eq!(
        finding.title,
        "com.apple.WebKit.WebContent uses the disk heavily"
    );
    assert_eq!(finding.app_bundle, safari);
    assert_eq!(finding.top_users[0].app_bundle, safari);
}

#[test]
fn very_heavy_disk_use_is_a_red_finding() {
    let mut samples = rest();
    run(&mut samples, 0, &[disk_user(700, RSYNC, 1.2 * GB, 0.0)]);
    let monitor = monitor_with(samples);

    let finding = only_finding(&monitor);

    assert_eq!(finding.level, Level::Red);
    assert_eq!(finding.chart.metric, DiskMetric::ReadSpeed.metric());
}

#[test]
fn the_disk_check_stays_quiet_when_processes_use_the_disk_lightly() {
    let mut samples = rest();
    let hidden = Process {
        user: "root".into(),
        disk_read_bytes_per_second: Value::Unavailable(Unavailable::NeedsHelper),
        disk_write_bytes_per_second: Value::Unavailable(Unavailable::NeedsHelper),
        ..process(90, "/usr/libexec/hidden", 1.0, MB)
    };
    run(
        &mut samples,
        0,
        &[disk_user(700, RSYNC, 20.0 * MB, 30.0 * MB), hidden],
    );
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

#[test]
fn a_disk_user_without_a_pid_version_is_never_named() {
    let mut samples = rest();
    let rsync = Process {
        pid_version: Value::Unavailable(Unavailable::NotRecorded),
        ..disk_user(700, RSYNC, 2.0 * MB, 150.0 * MB)
    };
    run(&mut samples, 0, &[rsync]);
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

// The thermal check.

#[test]
fn the_heat_check_fires_when_macos_says_the_mac_is_hot_and_holds_the_clock_back() {
    let mut samples = heavy();
    set_thermal_state(&mut samples, 20, Value::Available(ThermalState::Serious));
    run(
        &mut samples,
        0,
        &[process(500, "/opt/homebrew/bin/ffmpeg", 1000.0, GB)],
    );
    let monitor = monitor_with(samples.clone());

    let finding = finding_of(&monitor, Check::Heat);

    assert_eq!(finding.level, Level::Yellow);
    assert_eq!(finding.title, "The Mac is hot and slows down");
    // Hot from Sample 20, but held back below its top speed only later.
    assert_eq!(finding.since, samples[FIRST_HELD_BACK].timestamp);
    assert_eq!(
        finding.evidence,
        [
            evidence("Thermal state", "Hot"),
            evidence(
                "Performance cluster clock speed",
                "3.75 GHz (top speed 4.79 GHz)"
            ),
            evidence("Total CPU load", "100.0% (At its limit)"),
        ]
    );
    assert!(
        finding.explanation.contains("ffmpeg uses the most CPU now"),
        "{}",
        finding.explanation
    );
    assert_eq!(finding.top_users, [top_process("ffmpeg", "1000.0%")]);
    assert_eq!(finding.chart.metric, &THERMAL_STATE);
    assert_eq!(finding.next_step.as_ref().unwrap().label(), "Quit ffmpeg");
}

#[test]
fn the_heat_check_is_red_when_macos_says_the_mac_is_too_hot() {
    let mut samples = heavy();
    set_thermal_state(&mut samples, 20, Value::Available(ThermalState::Serious));
    set_thermal_state(&mut samples, 50, Value::Available(ThermalState::Critical));
    let monitor = monitor_with(samples.clone());

    let finding = finding_of(&monitor, Check::Heat);

    assert_eq!(finding.level, Level::Red);
    assert_eq!(finding.title, "The Mac is too hot and slows down a lot");
    assert_eq!(finding.since, samples[FIRST_HELD_BACK].timestamp);
    assert_eq!(finding.evidence[0], evidence("Thermal state", "Too hot"));
}

#[test]
fn the_heat_check_never_fires_on_a_slower_clock_alone() {
    // As recorded, the clock speed drops to 78% of the top speed under heavy
    // work while macOS says the thermal state is nominal.
    for thermal_state in [
        None,
        Some(Value::Available(ThermalState::Fair)),
        Some(Value::Unavailable(Unavailable::NotRecorded)),
    ] {
        let mut samples = heavy();
        if let Some(thermal_state) = &thermal_state {
            set_thermal_state(&mut samples, 0, thermal_state.clone());
        }
        let monitor = monitor_with(samples);

        assert_eq!(
            checks(&monitor),
            [Check::Cpu, Check::Gpu],
            "thermal state: {thermal_state:?}"
        );
    }
}

#[test]
fn the_heat_check_stays_quiet_when_the_mac_is_hot_but_rests() {
    // At rest, the cores run slowly because they have little to do.
    let mut samples = rest();
    set_thermal_state(&mut samples, 0, Value::Available(ThermalState::Critical));
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

// The background-job check.

#[test]
fn the_background_job_check_names_spotlight_and_says_the_slowness_is_temporary() {
    let mut samples = rest();
    run(
        &mut samples,
        0,
        &[
            spotlight(300, "mds", 2.0),
            spotlight(301, "mds_stores", 3.0),
        ],
    );
    let indexing = [
        spotlight(300, "mds", 10.0),
        spotlight(301, "mds_stores", 150.0),
        Process {
            disk_write_bytes_per_second: Value::Available(5.0 * MB),
            ..spotlight(302, "mdworker_shared", 30.0)
        },
    ];
    run(&mut samples, 20, &indexing);
    let monitor = monitor_with(samples.clone());

    // mds_stores uses most of the CPU, but the CPU check leaves it to this
    // check: it needs no quitting.
    let finding = only_finding(&monitor);

    assert_eq!(finding.check, Check::BackgroundJob);
    assert_eq!(finding.level, Level::Yellow);
    assert_eq!(finding.title, "Spotlight is indexing files");
    assert_eq!(finding.since, samples[20].timestamp);
    assert!(
        finding.explanation.contains("the slowness is temporary"),
        "{}",
        finding.explanation
    );
    assert_eq!(
        finding.evidence[..2],
        [
            evidence("Spotlight's CPU use", "190.0%"),
            evidence("Spotlight's disk use", "5.2 MB/s"),
        ]
    );
    assert_eq!(finding.evidence[2].label, "Total CPU load");
    assert_eq!(finding.chart.metric, &TOTAL_CPU);
    assert_eq!(
        finding.next_step,
        Some(NextStep::OpenSettings(SettingsPane::Spotlight))
    );
}

#[test]
fn the_background_job_check_names_each_busy_job() {
    let mut samples = rest();
    run(
        &mut samples,
        0,
        &[
            process(400, BACKUPD, 70.0, 100.0 * MB),
            disk_user(401, SOFTWAREUPDATED, 40.0 * MB, 0.0),
            process(402, PHOTOANALYSISD, 80.0, 500.0 * MB),
        ],
    );
    let monitor = monitor_with(samples);

    let findings = monitor.diagnosis();

    let jobs: Vec<(&str, Option<NextStep>)> = findings
        .iter()
        .map(|finding| (finding.title.as_str(), finding.next_step.clone()))
        .collect();
    assert_eq!(
        jobs,
        [
            (
                "Time Machine is backing up",
                Some(NextStep::OpenSettings(SettingsPane::TimeMachine))
            ),
            (
                "macOS is preparing a software update",
                Some(NextStep::OpenSettings(SettingsPane::SoftwareUpdate))
            ),
            ("macOS is analyzing photos and videos", None),
        ]
    );
    for finding in &findings {
        assert_eq!(finding.check, Check::BackgroundJob);
        assert!(finding.explanation.contains("temporary"), "{finding:#?}");
    }
}

#[test]
fn a_program_is_a_background_job_only_on_the_system_volume() {
    // Any program can take a job's name. Only macOS puts programs on the
    // sealed system volume; /usr/local and /System/Volumes/Data are not on it.
    let mut samples = rest();
    run(
        &mut samples,
        0,
        &[
            process(500, "/usr/local/bin/mds", 80.0, MB),
            process(501, "/Users/alice/bin/backupd", 80.0, MB),
            process(502, "/System/Volumes/Data/tmp/mdworker", 80.0, MB),
            process(503, "/opt/homebrew/bin/softwareupdated", 80.0, MB),
            process(504, "photoanalysisd", 80.0, MB),
        ],
    );
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

#[test]
fn the_background_job_check_stays_quiet_while_the_jobs_rest() {
    let mut samples = rest();
    let hidden = |pid, path| Process {
        user: "root".into(),
        cpu_percent: Value::Unavailable(Unavailable::NeedsHelper),
        disk_read_bytes_per_second: Value::Unavailable(Unavailable::NeedsHelper),
        disk_write_bytes_per_second: Value::Unavailable(Unavailable::NeedsHelper),
        ..process(pid, path, 0.0, MB)
    };
    run(
        &mut samples,
        0,
        &[
            spotlight(300, "mds", 5.0),
            spotlight(301, "mds_stores", 20.0),
            Process {
                disk_write_bytes_per_second: Value::Available(2.0 * MB),
                ..spotlight(302, "mdworker_shared", 10.0)
            },
            hidden(400, BACKUPD),
            hidden(401, SOFTWAREUPDATED),
        ],
    );
    let monitor = monitor_with(samples);

    assert_eq!(monitor.diagnosis(), []);
}

#[test]
fn a_background_job_that_keeps_the_disk_busy_is_not_a_disk_hog() {
    let mut samples = rest();
    run(
        &mut samples,
        0,
        &[Process {
            disk_write_bytes_per_second: Value::Available(200.0 * MB),
            ..spotlight(301, "mds_stores", 10.0)
        }],
    );
    let monitor = monitor_with(samples);

    assert_eq!(checks(&monitor), [Check::BackgroundJob]);
}

#[test]
fn every_settings_pane_opens_a_fixed_system_settings_url() {
    for (pane, url) in [
        (
            SettingsPane::Storage,
            "x-apple.systempreferences:com.apple.settings.Storage",
        ),
        (
            SettingsPane::Spotlight,
            "x-apple.systempreferences:com.apple.Spotlight-Settings.extension",
        ),
        (
            SettingsPane::TimeMachine,
            "x-apple.systempreferences:com.apple.Time-Machine-Settings.extension",
        ),
        (
            SettingsPane::SoftwareUpdate,
            "x-apple.systempreferences:com.apple.Software-Update-Settings.extension",
        ),
    ] {
        assert_eq!(pane.url(), url);
    }
}

// Record mode.

#[test]
fn record_mode_saves_each_sample_as_the_platform_took_it() {
    let mut samples = calm();
    samples.truncate(3);
    run(&mut samples, 0, &memory_users());
    let mut monitor = Monitor::new(FakePlatform::new(samples.clone()));
    // Unwatched, each Process's network values would be saved as
    // unavailable, as they were taken.
    monitor.watch_process_traffic(true);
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
