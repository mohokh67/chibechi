//! The Process table and the top Processes lists, through the core API with a
//! FakePlatform. The Samples are built here, shaped like the ones the real
//! Platform takes on macOS 27.3 without the Helper: Processes of other users
//! (Protected Processes) have a name, PID, user, path and GPU use, but no CPU,
//! memory, disk, network or thread count.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Cpu, Disk, FakePlatform, Gpu, Memory, Monitor, Network, Process, ProcessColumn, ProcessSort,
    ProgramVolume, Resource, Sample, SortOrder, Timestamp, Unavailable, Value, process_rows,
    top_processes,
};

/// A Process of the current user, with every value measured and no disk or
/// network use.
fn own_process(pid: u32, name: &str, cpu: f64, memory: f64, gpu: f64, threads: f64) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid + 100_000),
        name: name.into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(format!("/Applications/{name}.app/Contents/MacOS/{name}")),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(cpu),
        memory_bytes: Value::Available(memory),
        gpu_percent: Value::Available(gpu),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(threads),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// `process`, reading and writing `read` and `write` bytes per second.
fn using_disk(process: Process, read: f64, write: f64) -> Process {
    Process {
        disk_read_bytes_per_second: Value::Available(read),
        disk_write_bytes_per_second: Value::Available(write),
        ..process
    }
}

/// `process` with its network speeds, in bytes per second.
fn with_network(process: Process, download: f64, upload: f64) -> Process {
    Process {
        download_bytes_per_second: Value::Available(download),
        upload_bytes_per_second: Value::Available(upload),
        ..process
    }
}

/// A Protected Process: macOS hides its CPU, memory, disk use, network and
/// threads without the Helper, but not its GPU use. Each one here is also a
/// System Process.
fn protected_process(pid: u32, name: &str, user: &str, path: &str, gpu: f64) -> Process {
    let hidden = || Value::Unavailable(Unavailable::NeedsHelper);
    Process {
        pid,
        pid_version: Value::Available(pid + 100_000),
        name: name.into(),
        user: user.into(),
        protected: Value::Available(true),
        volume: Value::Available(ProgramVolume::System),
        path: Value::Available(path.into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Unavailable(Unavailable::NeedsHelper),
        started_at: Value::Unavailable(Unavailable::NeedsHelper),
        cpu_percent: hidden(),
        memory_bytes: hidden(),
        gpu_percent: Value::Available(gpu),
        disk_read_bytes_per_second: hidden(),
        disk_write_bytes_per_second: hidden(),
        threads: hidden(),
        download_bytes_per_second: hidden(),
        upload_bytes_per_second: hidden(),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

fn sample(seconds: u64, processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
        cpu: Cpu::default(),
        gpu: Gpu::default(),
        disk: Disk::default(),
        processes: Value::Available(processes),
        memory: Memory::default(),
        network: Network::default(),
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Value::default(),
        sockets: Value::default(),
    }
}

/// The Processes of a Mac in Limited Mode: three of the user's own and three
/// Protected Processes, in the order the Platform lists them.
fn limited_mode_processes() -> Vec<Process> {
    vec![
        protected_process(1, "launchd", "root", "/sbin/launchd", 0.0),
        using_disk(
            with_network(
                own_process(812, "Safari", 12.5, 450_000_000.0, 3.4, 14.0),
                2_500_000.0,
                40_000.0,
            ),
            2_500_000.0,
            900_000.0,
        ),
        protected_process(
            583,
            "WindowServer",
            "_windowserver",
            "/System/Library/PrivateFrameworks/SkyLight.framework/Versions/A/Resources/WindowServer",
            18.7,
        ),
        using_disk(
            own_process(2048, "Terminal", 0.4, 95_000_000.0, 0.6, 8.0),
            0.0,
            1_200_000.0,
        ),
        using_disk(
            with_network(
                own_process(4096, "cargo", 230.0, 1_500_000_000.0, 0.0, 24.0),
                120_000.0,
                900_000.0,
            ),
            48_000_000.0,
            310_500_000.0,
        ),
        protected_process(
            538,
            "mds",
            "root",
            "/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/Metadata.framework/Versions/A/Support/mds",
            0.0,
        ),
    ]
}

/// A Monitor that has taken one Sample with `processes`, with their network
/// use watched, as the Process table and the Network page do.
fn monitor_with(processes: Vec<Process>) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(FakePlatform::new(vec![sample(1, processes)]));
    monitor.watch_process_traffic(true);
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
            Value::Unavailable(Unavailable::NeedsHelper),
            Value::Unavailable(Unavailable::NeedsHelper),
            Value::Unavailable(Unavailable::NeedsHelper),
            Value::Unavailable(Unavailable::NeedsHelper),
            Value::Available("root".into()),
            Value::Available("1".into()),
            Value::Available("Yes".into()),
            Value::Available("Yes".into()),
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
            Value::Available("2.5 MB/s".into()),
            Value::Available("900 KB/s".into()),
            Value::Available("2.5 MB/s".into()),
            Value::Available("40 KB/s".into()),
            Value::Available("14".into()),
            Value::Available("alice".into()),
            Value::Available("812".into()),
            Value::Available("No".into()),
            Value::Available("No".into()),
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
            ProcessColumn::DiskRead,
            ProcessColumn::DiskWrite,
            ProcessColumn::Download,
            ProcessColumn::Upload,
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
fn values_kept_from_an_idle_processs_earlier_read_carry_a_note_never_pass_as_fresh() {
    let busy = own_process(812, "Safari", 12.5, 450_000_000.0, 3.4, 14.0);
    let idle = Process {
        idle_read_at: Some(Timestamp::from(UNIX_EPOCH)),
        ..own_process(2048, "Notes", 0.0, 120_000_000.0, 0.0, 6.0)
    };

    for column in ProcessColumn::ALL {
        let read_less_often = matches!(
            column,
            ProcessColumn::Cpu
                | ProcessColumn::Memory
                | ProcessColumn::DiskRead
                | ProcessColumn::DiskWrite
                | ProcessColumn::Threads
        );
        let note = column.idle_note(std::slice::from_ref(&idle));
        assert_eq!(note.is_some(), read_less_often, "{}", column.name());
        assert_eq!(column.idle_note(std::slice::from_ref(&busy)), None);
        // An App row adds its Processes up, so one idle Process is enough.
        assert_eq!(column.idle_note(&[busy.clone(), idle.clone()]), note);
    }
    let note = ProcessColumn::Cpu.idle_note(&[idle]).unwrap();
    assert!(note.contains("up to 5 seconds old"), "{note}");
    // A top list notes its values by the resource's column.
    assert_eq!(Resource::Memory.column(), ProcessColumn::Memory);
}

#[test]
fn gpu_use_of_a_process_that_leaves_the_gpu_idle_carries_a_note_never_passes_as_fresh() {
    let busy = own_process(812, "Safari", 12.5, 450_000_000.0, 3.4, 14.0);
    // It uses the CPU, so only its GPU use is read less often.
    let gpu_read_less_often = Process {
        gpu_read_less_often: true,
        ..own_process(2048, "Notes", 1.0, 120_000_000.0, 0.0, 6.0)
    };

    for column in ProcessColumn::ALL {
        let note = column.idle_note(std::slice::from_ref(&gpu_read_less_often));
        assert_eq!(
            note.is_some(),
            column == ProcessColumn::Gpu,
            "{}",
            column.name()
        );
        assert_eq!(
            column.idle_note(&[busy.clone(), gpu_read_less_often.clone()]),
            note
        );
    }
    assert_eq!(ProcessColumn::Gpu.idle_note(&[busy]), None);
    let note = ProcessColumn::Gpu
        .idle_note(&[gpu_read_less_often])
        .unwrap();
    assert!(note.contains("whose GPU time has not grown"), "{note}");
    assert!(note.contains("up to 5 seconds old"), "{note}");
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
            ProcessColumn::DiskRead,
            [2048, 812, 4096, 1, 538, 583],
            [4096, 812, 2048, 1, 538, 583],
        ),
        (
            ProcessColumn::DiskWrite,
            [812, 2048, 4096, 1, 538, 583],
            [4096, 2048, 812, 1, 538, 583],
        ),
        (
            ProcessColumn::Download,
            [2048, 4096, 812, 1, 538, 583],
            [812, 4096, 2048, 1, 538, 583],
        ),
        (
            ProcessColumn::Upload,
            [2048, 812, 4096, 1, 538, 583],
            [4096, 812, 2048, 1, 538, 583],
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
fn top_processes_with_equal_use_rank_by_pid_whatever_their_order() {
    let template = limited_mode_processes()
        .into_iter()
        .find(|process| process.pid == 812)
        .unwrap();
    // 40 Processes in a mixed order that all use the same, so the last ones
    // shown tie with the first ones left out.
    let processes: Vec<_> = (0..40)
        .map(|index| Process {
            pid: 100 + index * 7 % 40,
            ..template.clone()
        })
        .collect();

    for count in [0, 1, 5, 39, 40, 41] {
        let top = top_processes(&processes, Resource::Cpu, count);

        let expected: Vec<u32> = (100..140).take(count).collect();
        assert_eq!(pids(&top.processes), expected, "{count}");
    }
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
fn top_processes_by_network_rank_own_processes_and_leave_protected_processes_unranked() {
    let monitor = monitor_with(limited_mode_processes());
    let processes = monitor.processes().unwrap();

    for (resource, ranked, speeds) in [
        (
            Resource::Download,
            [812, 4096, 2048],
            ["2.5 MB/s", "120 KB/s", "0 bytes/s"],
        ),
        (
            Resource::Upload,
            [4096, 812, 2048],
            ["900 KB/s", "40 KB/s", "0 bytes/s"],
        ),
    ] {
        let top = top_processes(processes, resource, 5);

        assert_eq!(pids(&top.processes), ranked, "{resource:?}");
        assert_eq!(
            top.processes
                .iter()
                .map(|process| resource.metric().format(resource.value(process)))
                .collect::<Vec<_>>(),
            speeds,
            "{resource:?}"
        );
        // The Protected Processes are counted as unranked instead of shown
        // with 0 bytes/s.
        assert_eq!(top.unranked, 3, "{resource:?}");
    }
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
