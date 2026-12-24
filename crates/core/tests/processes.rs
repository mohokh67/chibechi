//! The Process table and the top Processes lists, through the core API with a
//! FakePlatform. The Samples are built here, shaped like the ones the real
//! Platform takes on macOS 27.3 without the Helper: Processes of other users
//! (Protected Processes) have a name, PID, user, path and GPU use, but no CPU,
//! memory or thread count.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Cpu, FakePlatform, Gpu, Monitor, Process, ProcessColumn, ProcessSort, Resource, Sample,
    SortOrder, Timestamp, Unavailable, Value, process_rows, top_processes,
};

/// A Process of the current user, with every value measured.
fn own_process(pid: u32, name: &str, cpu: f64, memory: f64, gpu: f64, threads: f64) -> Process {
    Process {
        pid,
        name: name.into(),
        user: "alice".into(),
        path: Value::Available(format!("/Applications/{name}.app/Contents/MacOS/{name}")),
        cpu_percent: Value::Available(cpu),
        memory_bytes: Value::Available(memory),
        gpu_percent: Value::Available(gpu),
        threads: Value::Available(threads),
    }
}

/// A Protected Process: macOS hides its CPU, memory and threads without the
/// Helper, but not its GPU use.
fn protected_process(pid: u32, name: &str, user: &str, path: &str, gpu: f64) -> Process {
    let hidden = || Value::Unavailable(Unavailable::NeedsHelper);
    Process {
        pid,
        name: name.into(),
        user: user.into(),
        path: Value::Available(path.into()),
        cpu_percent: hidden(),
        memory_bytes: hidden(),
        gpu_percent: Value::Available(gpu),
        threads: hidden(),
    }
}

fn sample(seconds: u64, processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
        cpu: Cpu::default(),
        gpu: Gpu::default(),
        processes: Value::Available(processes),
    }
}

/// The Processes of a Mac in Limited Mode: three of the user's own and three
/// Protected Processes, in the order the Platform lists them.
fn limited_mode_processes() -> Vec<Process> {
    vec![
        protected_process(1, "launchd", "root", "/sbin/launchd", 0.0),
        own_process(812, "Safari", 12.5, 450_000_000.0, 3.4, 14.0),
        protected_process(
            583,
            "WindowServer",
            "_windowserver",
            "/System/Library/PrivateFrameworks/SkyLight.framework/Versions/A/Resources/WindowServer",
            18.7,
        ),
        own_process(2048, "Terminal", 0.4, 95_000_000.0, 0.6, 8.0),
        own_process(4096, "cargo", 230.0, 1_500_000_000.0, 0.0, 24.0),
        protected_process(
            538,
            "mds",
            "root",
            "/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/Metadata.framework/Versions/A/Support/mds",
            0.0,
        ),
    ]
}

/// A Monitor that has taken one Sample with `processes`.
fn monitor_with(processes: Vec<Process>) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(FakePlatform::new(vec![sample(1, processes)]));
    monitor.take_sample();
    monitor
}

fn by(column: ProcessColumn, order: SortOrder) -> ProcessSort {
    ProcessSort { column, order }
}

fn pids(rows: &[&Process]) -> Vec<u32> {
    rows.iter().map(|process| process.pid).collect()
}

/// What the table shows in `column` for each row, as the user reads it.
fn column_text(rows: &[&Process], column: ProcessColumn) -> Vec<Value<String>> {
    rows.iter().map(|process| column.text(process)).collect()
}

#[test]
fn every_process_is_a_row_including_protected_processes() {
    let monitor = monitor_with(limited_mode_processes());

    let rows = process_rows(
        monitor.processes().unwrap(),
        "",
        by(ProcessColumn::Pid, SortOrder::Ascending),
    );

    assert_eq!(pids(&rows), [1, 538, 583, 812, 2048, 4096]);
    let launchd = rows[0];
    assert_eq!(
        ProcessColumn::ALL.map(|column| column.text(launchd)),
        [
            Value::Available("launchd".into()),
            Value::Unavailable(Unavailable::NeedsHelper),
            Value::Unavailable(Unavailable::NeedsHelper),
            Value::Available("0.0%".into()),
            Value::Unavailable(Unavailable::NeedsHelper),
            Value::Available("root".into()),
            Value::Available("1".into()),
            Value::Available("/sbin/launchd".into()),
        ]
    );
}

#[test]
fn a_measured_process_shows_every_column_like_activity_monitor() {
    let monitor = monitor_with(limited_mode_processes());
    let processes = monitor.processes().unwrap();
    let safari = processes.iter().find(|process| process.pid == 812).unwrap();

    assert_eq!(
        ProcessColumn::ALL.map(|column| column.text(safari)),
        [
            Value::Available("Safari".into()),
            Value::Available("12.5%".into()),
            Value::Available("429.2 MB".into()),
            Value::Available("3.4%".into()),
            Value::Available("14".into()),
            Value::Available("alice".into()),
            Value::Available("812".into()),
            Value::Available("/Applications/Safari.app/Contents/MacOS/Safari".into()),
        ]
    );
}

#[test]
fn hidden_values_show_as_unavailable_with_a_reason_never_as_zero() {
    let monitor = monitor_with(limited_mode_processes());
    let rows = process_rows(
        monitor.processes().unwrap(),
        "",
        by(ProcessColumn::Name, SortOrder::Ascending),
    );

    for process in rows.iter().filter(|process| process.user != "alice") {
        for column in [
            ProcessColumn::Cpu,
            ProcessColumn::Memory,
            ProcessColumn::Threads,
        ] {
            let Value::Unavailable(reason) = column.text(process) else {
                panic!("{} shows a {} value", process.name, column.name());
            };
            assert_eq!(reason.text(), "Unavailable: needs the Helper");
        }
    }
}

#[test]
fn sorting_by_a_metric_puts_unavailable_values_last_in_either_order() {
    let monitor = monitor_with(limited_mode_processes());
    let processes = monitor.processes().unwrap();

    let busiest_first = process_rows(processes, "", by(ProcessColumn::Cpu, SortOrder::Descending));
    let idlest_first = process_rows(processes, "", by(ProcessColumn::Cpu, SortOrder::Ascending));

    // The three Protected Processes have no CPU value, so they come last, in
    // PID order.
    assert_eq!(pids(&busiest_first), [4096, 812, 2048, 1, 538, 583]);
    assert_eq!(pids(&idlest_first), [2048, 812, 4096, 1, 538, 583]);
    assert_eq!(
        column_text(&busiest_first, ProcessColumn::Cpu)[..3],
        [
            Value::Available("230.0%".into()),
            Value::Available("12.5%".into()),
            Value::Available("0.4%".into()),
        ]
    );
}

#[test]
fn every_column_sorts_both_ways() {
    let monitor = monitor_with(limited_mode_processes());
    let processes = monitor.processes().unwrap();

    // Text sorts ignoring case. Equal values, such as two Processes of one
    // user, keep PID order both ways.
    for (column, ascending, descending) in [
        (
            ProcessColumn::Name,
            [4096, 1, 538, 812, 2048, 583],
            [583, 2048, 812, 538, 1, 4096],
        ),
        (
            ProcessColumn::Memory,
            [2048, 812, 4096, 1, 538, 583],
            [4096, 812, 2048, 1, 538, 583],
        ),
        (
            ProcessColumn::Gpu,
            [1, 538, 4096, 2048, 812, 583],
            [583, 812, 2048, 1, 538, 4096],
        ),
        (
            ProcessColumn::Threads,
            [2048, 812, 4096, 1, 538, 583],
            [4096, 812, 2048, 1, 538, 583],
        ),
        (
            ProcessColumn::User,
            [583, 812, 2048, 4096, 1, 538],
            [1, 538, 812, 2048, 4096, 583],
        ),
        (
            ProcessColumn::Pid,
            [1, 538, 583, 812, 2048, 4096],
            [4096, 2048, 812, 583, 538, 1],
        ),
        (
            ProcessColumn::Path,
            [4096, 812, 2048, 1, 538, 583],
            [583, 538, 1, 2048, 812, 4096],
        ),
    ] {
        let rows = process_rows(processes, "", by(column, SortOrder::Ascending));
        assert_eq!(pids(&rows), ascending, "{column:?} ascending");
        let rows = process_rows(processes, "", by(column, SortOrder::Descending));
        assert_eq!(pids(&rows), descending, "{column:?} descending");
    }
}

#[test]
fn search_matches_part_of_the_name_ignoring_case() {
    let monitor = monitor_with(limited_mode_processes());
    let processes = monitor.processes().unwrap();
    let sort = by(ProcessColumn::Pid, SortOrder::Ascending);

    assert_eq!(pids(&process_rows(processes, "SAF", sort)), [812]);
    assert_eq!(pids(&process_rows(processes, "  server ", sort)), [583]);
    assert_eq!(pids(&process_rows(processes, "ER", sort)), [583, 2048]);
    assert!(process_rows(processes, "Chrome", sort).is_empty());
}

#[test]
fn search_by_pid_finds_exactly_that_process() {
    let monitor = monitor_with(limited_mode_processes());
    let processes = monitor.processes().unwrap();
    let sort = by(ProcessColumn::Pid, SortOrder::Ascending);

    assert_eq!(pids(&process_rows(processes, "583", sort)), [583]);
    assert_eq!(pids(&process_rows(processes, "1", sort)), [1]);
    assert!(process_rows(processes, "99999", sort).is_empty());
}

#[test]
fn the_table_shows_the_processes_of_the_newest_sample() {
    let first = limited_mode_processes();
    let mut second = limited_mode_processes();
    second.retain(|process| process.name != "Terminal");
    second.push(own_process(5000, "Xcode", 40.0, 2_000_000_000.0, 1.2, 60.0));
    let mut monitor = Monitor::new(FakePlatform::new(vec![sample(1, first), sample(2, second)]));
    monitor.take_sample();
    monitor.take_sample();

    let rows = process_rows(
        monitor.processes().unwrap(),
        "",
        by(ProcessColumn::Pid, SortOrder::Ascending),
    );

    assert_eq!(pids(&rows), [1, 538, 583, 812, 4096, 5000]);
}

#[test]
fn before_the_first_sample_the_process_list_is_not_measured_yet() {
    let monitor = Monitor::new(FakePlatform::new(Vec::new()));

    assert_eq!(monitor.processes(), Err(Unavailable::NeedsEarlierSample));
}

#[test]
fn a_sample_saved_without_processes_shows_them_as_not_recorded() {
    let samples = chibechi_core::read_sample_file(&b"{\"timestamp\":1797845392180}\n"[..]).unwrap();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();

    assert_eq!(monitor.processes(), Err(Unavailable::NotRecorded));
}

#[test]
fn a_sample_with_processes_reads_back_unchanged() {
    let saved = sample(1, limited_mode_processes());
    let mut file = Vec::new();
    chibechi_core::write_sample_line(&mut file, &saved).unwrap();

    assert_eq!(chibechi_core::read_sample_file(&file[..]).unwrap(), [saved]);
}

#[test]
fn top_processes_by_cpu_rank_the_busiest_first() {
    let monitor = monitor_with(limited_mode_processes());

    let top = top_processes(monitor.processes().unwrap(), Resource::Cpu, 2);

    assert_eq!(pids(&top.processes), [4096, 812]);
    assert_eq!(
        top.processes
            .iter()
            .map(|process| Resource::Cpu.metric().format(Resource::Cpu.value(process)))
            .collect::<Vec<_>>(),
        ["230.0%", "12.5%"]
    );
}

#[test]
fn top_processes_never_rank_an_unavailable_value_as_zero() {
    let monitor = monitor_with(limited_mode_processes());

    let top = top_processes(monitor.processes().unwrap(), Resource::Memory, 5);

    // Only the three measured Processes are ranked; the three Protected
    // Processes are counted as unranked instead of shown with 0 bytes.
    assert_eq!(pids(&top.processes), [4096, 812, 2048]);
    assert_eq!(top.unranked, 3);
}

#[test]
fn top_processes_on_the_first_sample_rank_nothing_until_cpu_is_measured() {
    let mut processes = limited_mode_processes();
    for process in &mut processes {
        if process.user == "alice" {
            process.cpu_percent = Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
    }
    let monitor = monitor_with(processes);

    let top = top_processes(monitor.processes().unwrap(), Resource::Cpu, 5);

    assert!(top.processes.is_empty());
    assert_eq!(top.unranked, 6);
}

#[test]
fn the_gpu_column_is_filled_for_protected_processes_without_the_helper() {
    let monitor = monitor_with(limited_mode_processes());
    let rows = process_rows(
        monitor.processes().unwrap(),
        "",
        by(ProcessColumn::Gpu, SortOrder::Descending),
    );

    let window_server = rows[0];
    assert_eq!(window_server.name, "WindowServer");
    assert_eq!(
        ProcessColumn::Gpu.text(window_server),
        Value::Available("18.7%".into())
    );
    assert_eq!(
        ProcessColumn::Cpu.text(window_server),
        Value::Unavailable(Unavailable::NeedsHelper)
    );
    assert!(
        rows.iter()
            .all(|process| ProcessColumn::Gpu.text(process).available().is_some()),
        "every Process has a GPU value"
    );
}

#[test]
fn top_processes_by_gpu_rank_protected_processes_too() {
    let monitor = monitor_with(limited_mode_processes());

    let top = top_processes(monitor.processes().unwrap(), Resource::Gpu, 3);

    assert_eq!(pids(&top.processes), [583, 812, 2048]);
    assert_eq!(top.unranked, 0);
    assert_eq!(
        top.processes
            .iter()
            .map(|process| Resource::Gpu.metric().format(Resource::Gpu.value(process)))
            .collect::<Vec<_>>(),
        ["18.7%", "3.4%", "0.6%"]
    );
}

#[test]
fn on_the_first_sample_gpu_use_is_not_measured_yet_not_zero() {
    let mut processes = limited_mode_processes();
    for process in &mut processes {
        process.gpu_percent = Value::Unavailable(Unavailable::NeedsEarlierSample);
    }
    let monitor = monitor_with(processes);
    let processes = monitor.processes().unwrap();

    let top = top_processes(processes, Resource::Gpu, 5);

    assert!(top.processes.is_empty());
    assert_eq!(top.unranked, 6);
    assert_eq!(
        ProcessColumn::Gpu.text(&processes[0]),
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
}

#[test]
fn every_column_header_has_a_one_sentence_plain_words_tooltip() {
    for column in ProcessColumn::ALL {
        let summary = column.summary();
        assert!(summary.ends_with('.'), "{}: {summary}", column.name());
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the header tooltip of {} is one sentence: {summary}",
            column.name()
        );
    }
}
