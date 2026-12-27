//! Process Detail through the core API with a FakePlatform: the Process, its
//! parent/child tree, its Listening Ports and Connections, and the fields
//! the Platform reads for it, for the user's own Processes and for Protected
//! Processes in Limited Mode. The Samples, sockets and fields are built
//! here: a recorded environment could hold the user's passwords and keys,
//! and a recorded socket list shows where the Mac connects.

use std::net::SocketAddr;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionTarget, Cpu, DetailFields, Environment, Exposure, FakePlatform, Monitor, OpenFile,
    OpenFileKind, PROCESS_COMPRESSED_MEMORY, PROCESS_CONTEXT_SWITCHES, PROCESS_FOOTPRINT,
    PROCESS_PAGE_FAULTS, PROCESS_RESIDENT_MEMORY, Ports, Process, ProcessColumn, ProcessDetail,
    ProcessMemory, ProgramVolume, Protocol, Sample, Socket, SocketId, THREAD_CPU, TableRow,
    TcpState, Thread, Timestamp, Unavailable, Value,
};

/// A Process of the current user, started by the Process with PID `parent`.
fn process(pid: u32, name: &str, parent: u32) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: name.into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(format!("/usr/local/bin/{name}")),
        suspended: Value::Available(false),
        parent_pid: Value::Available(parent),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(
            UNIX_EPOCH + Duration::from_secs(pid.into()),
        )),
        cpu_percent: Value::Available(1.0),
        memory_bytes: Value::Available(1_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(3.0),
        // As the Platform gives them while no page shows per-Process
        // network use.
        download_bytes_per_second: Value::Unavailable(Unavailable::NotWatched),
        upload_bytes_per_second: Value::Unavailable(Unavailable::NotWatched),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// A value macOS hides without the Helper.
fn hidden<T>() -> Value<T> {
    Value::Unavailable(Unavailable::NeedsHelper)
}

/// `process` run by root, so macOS hides most of it without the Helper.
fn protected(process: Process) -> Process {
    Process {
        user: "root".into(),
        protected: Value::Available(true),
        responsible_pid: hidden(),
        started_at: hidden(),
        cpu_percent: hidden(),
        memory_bytes: hidden(),
        threads: hidden(),
        ..process
    }
}

/// A Mac with a build running in a Terminal window:
/// kernel_task > launchd > Terminal > zsh > cargo > (rustc > ld, build-script).
fn a_mac() -> Vec<Process> {
    vec![
        protected(process(0, "kernel_task", 0)),
        protected(process(1, "launchd", 0)),
        process(700, "Terminal", 1),
        process(710, "zsh", 700),
        process(720, "cargo", 710),
        process(731, "build-script", 720),
        process(730, "rustc", 720),
        process(740, "ld", 730),
    ]
}

fn find(processes: &[Process], pid: u32) -> Process {
    processes
        .iter()
        .find(|process| process.pid == pid)
        .unwrap()
        .clone()
}

fn target(process: &Process) -> ActionTarget {
    ActionTarget {
        pid: process.pid,
        pid_version: *process.pid_version.available().unwrap(),
    }
}

fn sample_at(seconds: u64, processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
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

/// A Sample of `a_mac()` taken while the socket list is read.
fn sample_with_sockets(seconds: u64, sockets: Value<Vec<Socket>>) -> Sample {
    Sample {
        sockets,
        ..sample_at(seconds, a_mac())
    }
}

/// A socket of `owner_pid` from `local`, connected to `remote` or not.
fn socket(
    number: u64,
    protocol: Protocol,
    local: &str,
    remote: Option<&str>,
    owner_pid: u32,
) -> Socket {
    let address = |text: &str| text.parse::<SocketAddr>().unwrap();
    Socket {
        id: SocketId {
            generation: 1,
            number,
        },
        protocol,
        local: address(local),
        remote: remote.map(address),
        owner_pid,
        owner_pid_version: Some(owner_pid + 10_000),
        bytes_in: Value::Available(4_000.0),
        bytes_out: Value::Available(1_000.0),
        opened_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
    }
}

const LISTEN: Protocol = Protocol::Tcp(TcpState::Listen);
const ESTABLISHED: Protocol = Protocol::Tcp(TcpState::Established);

/// cargo serves its docs on this Mac only, waits for UDP messages from the
/// network and downloads a crate; launchd and Terminal hold sockets too.
fn sockets() -> Vec<Socket> {
    vec![
        socket(1, LISTEN, "127.0.0.1:8080", None, 720),
        socket(2, Protocol::Udp, "0.0.0.0:5353", None, 720),
        socket(
            3,
            ESTABLISHED,
            "192.168.1.5:50000",
            Some("151.101.1.1:443"),
            720,
        ),
        socket(4, LISTEN, "0.0.0.0:22", None, 1),
        socket(
            5,
            ESTABLISHED,
            "192.168.1.5:50001",
            Some("17.253.1.1:443"),
            700,
        ),
    ]
}

/// The ports of `detail`'s network part, which must be available.
fn network(detail: &ProcessDetail) -> &Ports {
    detail
        .network
        .available()
        .unwrap_or_else(|| panic!("network: {:?}", detail.network))
}

/// The local port of each Listening Port, and the remote address of each
/// Connection.
fn port_numbers(ports: &Ports) -> (Vec<u16>, Vec<String>) {
    (
        ports.listening_ports.iter().map(|port| port.port).collect(),
        ports
            .connections
            .iter()
            .map(|connection| connection.remote.to_string())
            .collect(),
    )
}

/// A Monitor that has taken the first of `samples`.
fn monitor_with(platform: FakePlatform) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(platform);
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor
}

fn thread(id: u64, name: &str, cpu_percent: Value<f64>) -> Thread {
    Thread {
        id,
        name: name.into(),
        cpu_percent,
    }
}

/// What the real Platform reads for cargo, a Process of the current user.
fn cargo_fields() -> DetailFields {
    DetailFields {
        command_line: Value::Available(vec![
            "/usr/local/bin/cargo".into(),
            "build".into(),
            "--release".into(),
        ]),
        environment: Value::Available(Environment(vec![
            "HOME=/Users/alice".into(),
            "GITHUB_TOKEN=ghp_secret".into(),
        ])),
        threads: Value::Available(vec![
            thread(100, "main", Value::Available(1.5)),
            thread(101, "", Value::Unavailable(Unavailable::NeedsEarlierSample)),
            thread(102, "jobserver", Value::Available(12.5)),
            thread(103, "cpu-pool", Value::Available(1.5)),
        ]),
        open_files: Value::Available(vec![
            OpenFile {
                descriptor: 0,
                kind: OpenFileKind::File,
                path: Some("/dev/null".into()),
            },
            OpenFile {
                descriptor: 3,
                kind: OpenFileKind::Pipe,
                path: None,
            },
            OpenFile {
                descriptor: 4,
                kind: OpenFileKind::Socket,
                path: None,
            },
        ]),
        memory: ProcessMemory {
            footprint_bytes: Value::Available(1_000_000.0),
            resident_bytes: Value::Available(2_500_000.0),
            compressed_bytes: Value::Available(0.0),
        },
        page_faults: Value::Available(1_234_567.0),
        context_switches: Value::Available(89_012.0),
        sockets_hidden: None,
    }
}

/// Every field unavailable, as the real Platform reads a Protected Process
/// in Limited Mode.
fn hidden_fields() -> DetailFields {
    DetailFields {
        command_line: hidden(),
        environment: hidden(),
        threads: hidden(),
        open_files: hidden(),
        memory: ProcessMemory {
            footprint_bytes: hidden(),
            resident_bytes: hidden(),
            compressed_bytes: hidden(),
        },
        page_faults: hidden(),
        context_switches: hidden(),
        sockets_hidden: Some(Unavailable::NeedsHelper),
    }
}

/// A row as Process Detail's tree shows it, with the rows under it: "rustc
/// [ld]".
fn outline(rows: &[TableRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let name = ProcessColumn::Name
                .subject_text(&row.subject)
                .available()
                .unwrap()
                .clone();
            if row.children.is_empty() {
                name
            } else {
                format!("{name} [{}]", outline(&row.children).join(", "))
            }
        })
        .collect()
}

#[test]
fn process_detail_shows_the_process_its_tree_and_what_the_platform_read() {
    let cargo = find(&a_mac(), 720);
    let platform =
        FakePlatform::new(vec![sample_at(0, a_mac())]).with_detail(target(&cargo), cargo_fields());
    let mut monitor = monitor_with(platform);

    let detail = monitor.process_detail(&cargo).unwrap();

    assert_eq!(detail.process, cargo);
    assert_eq!(
        outline(&detail.ancestors),
        ["kernel_task", "launchd", "Terminal", "zsh"]
    );
    assert_eq!(outline(&detail.children), ["rustc [ld]", "build-script"]);
    let fields = &detail.fields;
    assert_eq!(fields.command_line, cargo_fields().command_line);
    assert_eq!(
        fields.command_line_text(),
        Value::Available("/usr/local/bin/cargo build --release".into())
    );
    assert_eq!(fields.environment, cargo_fields().environment);
    assert_eq!(fields.open_files, cargo_fields().open_files);
    assert_eq!(fields.memory, cargo_fields().memory);
    assert!(!fields.needs_helper());
    // Only the Process the user opened is read, once per call.
    assert_eq!(monitor.platform().detail_reads(), [target(&cargo)]);
}

#[test]
fn threads_show_the_busiest_first_and_unmeasured_ones_last() {
    let cargo = find(&a_mac(), 720);
    let platform =
        FakePlatform::new(vec![sample_at(0, a_mac())]).with_detail(target(&cargo), cargo_fields());
    let mut monitor = monitor_with(platform);

    let detail = monitor.process_detail(&cargo).unwrap();

    let Value::Available(threads) = &detail.fields.threads else {
        panic!("the threads of an own Process are read");
    };
    // Equal CPU use keeps the order of the thread IDs.
    let ids: Vec<u64> = threads.iter().map(|thread| thread.id).collect();
    assert_eq!(ids, [102, 100, 103, 101]);
    assert_eq!(
        threads[3].cpu_percent,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
}

#[test]
fn counters_and_memory_sizes_read_like_activity_monitor() {
    let fields = cargo_fields();

    assert_eq!(PROCESS_PAGE_FAULTS.format(&fields.page_faults), "1,234,567");
    assert_eq!(
        PROCESS_CONTEXT_SWITCHES.format(&fields.context_switches),
        "89,012"
    );
    assert_eq!(
        PROCESS_FOOTPRINT.format(&fields.memory.footprint_bytes),
        "977 KB"
    );
    assert_eq!(
        PROCESS_RESIDENT_MEMORY.format(&fields.memory.resident_bytes),
        "2.4 MB"
    );
    // Measured as none, so it shows as zero, unlike an unavailable value.
    assert_eq!(
        PROCESS_COMPRESSED_MEMORY.format(&fields.memory.compressed_bytes),
        "Zero KB"
    );
}

#[test]
fn every_process_detail_metric_has_a_one_sentence_summary_and_a_longer_explanation() {
    for metric in [
        THREAD_CPU,
        PROCESS_FOOTPRINT,
        PROCESS_RESIDENT_MEMORY,
        PROCESS_COMPRESSED_MEMORY,
        PROCESS_PAGE_FAULTS,
        PROCESS_CONTEXT_SWITCHES,
    ] {
        let summary = metric.summary;
        assert!(summary.ends_with('.'), "{summary}");
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the hover tooltip is one sentence: {summary}"
        );
        assert!(metric.explanation.len() > summary.len(), "{}", metric.name);
        assert!(metric.levels.is_none(), "{} has no Levels", metric.name);
    }
}

#[test]
fn a_protected_process_shows_what_macos_gives_and_marks_the_rest_needs_the_helper() {
    let launchd = find(&a_mac(), 1);
    let platform = FakePlatform::new(vec![sample_at(0, a_mac())])
        .with_detail(target(&launchd), hidden_fields());
    let mut monitor = monitor_with(platform);

    let detail = monitor.process_detail(&launchd).unwrap();

    // The Sample knows its name, user, path and tree without the Helper.
    assert_eq!(detail.process, launchd);
    assert_eq!(outline(&detail.ancestors), ["kernel_task"]);
    assert_eq!(
        outline(&detail.children),
        ["Terminal [zsh [cargo [rustc [ld], build-script]]]"]
    );
    // Every other field says why it is missing, and none reads as zero.
    let fields = &detail.fields;
    assert!(fields.needs_helper());
    assert_eq!(
        fields.command_line_text(),
        Value::Unavailable(Unavailable::NeedsHelper)
    );
    assert_eq!(
        fields.environment,
        Value::Unavailable(Unavailable::NeedsHelper)
    );
    assert_eq!(fields.threads, Value::Unavailable(Unavailable::NeedsHelper));
    assert_eq!(
        fields.open_files,
        Value::Unavailable(Unavailable::NeedsHelper)
    );
    for (metric, value) in [
        (&PROCESS_FOOTPRINT, &fields.memory.footprint_bytes),
        (&PROCESS_RESIDENT_MEMORY, &fields.memory.resident_bytes),
        (&PROCESS_COMPRESSED_MEMORY, &fields.memory.compressed_bytes),
        (&PROCESS_PAGE_FAULTS, &fields.page_faults),
        (&PROCESS_CONTEXT_SWITCHES, &fields.context_switches),
    ] {
        assert_eq!(metric.format(value), "Unavailable: needs the Helper");
    }
}

#[test]
fn one_hidden_field_is_enough_to_say_the_helper_is_needed() {
    let fields = DetailFields {
        open_files: Value::Unavailable(Unavailable::NeedsHelper),
        ..cargo_fields()
    };

    assert!(fields.needs_helper());
}

#[test]
fn an_environment_macos_leaves_out_does_not_ask_for_the_helper() {
    // As the real Platform reads a program of macOS, with and without the
    // Helper.
    let left_out = Unavailable::MacOsError("KERN_PROCARGS2 gave no environment".into());
    let fields = DetailFields {
        environment: Value::Unavailable(left_out.clone()),
        ..cargo_fields()
    };

    assert_eq!(
        left_out.text(),
        "Unavailable: macOS did not give this value (KERN_PROCARGS2 gave no environment)"
    );
    // So Process Detail shows no link to the install step.
    assert!(!fields.needs_helper());
}

#[test]
fn fields_the_platform_has_none_for_are_unavailable_not_zero() {
    let zsh = find(&a_mac(), 710);
    let mut monitor = monitor_with(FakePlatform::new(vec![sample_at(0, a_mac())]));

    let detail = monitor.process_detail(&zsh).unwrap();

    assert_eq!(detail.fields, DetailFields::default());
    assert_eq!(
        detail.fields.page_faults,
        Value::Unavailable(Unavailable::NotRecorded)
    );
    assert_eq!(
        PROCESS_FOOTPRINT.format(&detail.fields.memory.footprint_bytes),
        "Unavailable: not saved in this Sample"
    );
    assert!(!detail.fields.needs_helper());
}

#[test]
fn process_detail_never_shows_a_later_process_that_got_the_same_pid() {
    let cargo = find(&a_mac(), 720);
    // cargo ends, and a new Process gets its PID.
    let mut later = a_mac();
    later[4] = Process {
        name: "swift".into(),
        pid_version: Value::Available(99_999),
        ..cargo.clone()
    };
    let swift = later[4].clone();
    let platform = FakePlatform::new(vec![sample_at(0, a_mac()), sample_at(1, later)])
        .with_detail(target(&cargo), cargo_fields())
        .with_detail(target(&swift), cargo_fields());
    let mut monitor = monitor_with(platform);
    assert!(monitor.process_detail(&cargo).is_some());

    monitor.take_sample();

    assert_eq!(monitor.process_detail(&cargo), None);
    assert_eq!(monitor.platform().detail_reads(), [target(&cargo)]);
}

#[test]
fn process_detail_of_a_process_that_ended_reads_nothing() {
    let rustc = find(&a_mac(), 730);
    let ended: Vec<Process> = a_mac()
        .into_iter()
        .filter(|process| process.pid != 730)
        .collect();
    let mut monitor = monitor_with(FakePlatform::new(vec![
        sample_at(0, a_mac()),
        sample_at(1, ended),
    ]));
    monitor.take_sample();

    assert_eq!(monitor.process_detail(&rustc), None);
    assert!(monitor.platform().detail_reads().is_empty());
}

#[test]
fn process_detail_needs_the_pid_version_to_be_sure_of_the_process() {
    let mut processes = a_mac();
    processes[4].pid_version = Value::Unavailable(Unavailable::NeedsEarlierSample);
    let cargo = processes[4].clone();
    let mut monitor = monitor_with(FakePlatform::new(vec![sample_at(0, processes)]));

    assert_eq!(monitor.process_detail(&cargo), None);
    assert!(monitor.platform().detail_reads().is_empty());
}

#[test]
fn process_detail_gives_the_app_of_each_process_in_the_tree() {
    let terminal_app = "/System/Applications/Utilities/Terminal.app";
    let processes: Vec<Process> = a_mac()
        .into_iter()
        .map(|process| match process.pid {
            700 => Process {
                path: Value::Available(format!("{terminal_app}/Contents/MacOS/Terminal")),
                ..process
            },
            710..=740 => Process {
                responsible_pid: Value::Available(700),
                ..process
            },
            _ => process,
        })
        .collect();
    let zsh = find(&processes, 710);
    let mut monitor = monitor_with(FakePlatform::new(vec![sample_at(0, processes)]));

    let detail = monitor.process_detail(&zsh).unwrap();

    let bundles = |rows: &[TableRow]| -> Vec<Option<String>> {
        rows.iter().map(|row| row.app_bundle.clone()).collect()
    };
    let terminal = Some(String::from(terminal_app));
    assert_eq!(detail.app_bundle, terminal);
    assert_eq!(bundles(&detail.ancestors), [None, None, terminal.clone()]);
    assert_eq!(bundles(&detail.children), [terminal]);
}

#[test]
fn the_tree_of_a_process_that_started_nothing_has_no_children() {
    let ld = find(&a_mac(), 740);
    let mut monitor = monitor_with(FakePlatform::new(vec![sample_at(0, a_mac())]));

    let ProcessDetail {
        ancestors,
        children,
        ..
    } = monitor.process_detail(&ld).unwrap();

    assert_eq!(
        outline(&ancestors),
        [
            "kernel_task",
            "launchd",
            "Terminal",
            "zsh",
            "cargo",
            "rustc"
        ]
    );
    assert!(children.is_empty());
}

#[test]
fn the_command_line_quotes_arguments_a_shell_would_split() {
    let fields = DetailFields {
        command_line: Value::Available(vec![
            "open".into(),
            "-a".into(),
            "Google Chrome".into(),
            String::new(),
            "it's".into(),
        ]),
        ..DetailFields::default()
    };

    assert_eq!(
        fields.command_line_text(),
        Value::Available(r"open -a 'Google Chrome' '' 'it'\''s'".into())
    );
}

/// The command line of a Process started with `arguments`, as Process
/// Detail shows it.
fn command_line_text(arguments: &[&str]) -> String {
    let fields = DetailFields {
        command_line: Value::Available(arguments.iter().map(|&argument| argument.into()).collect()),
        ..DetailFields::default()
    };
    fields.command_line_text().available().unwrap().clone()
}

#[test]
fn plain_arguments_stay_bare_on_the_command_line() {
    assert_eq!(
        command_line_text(&[
            "/usr/bin/ssh",
            "-p",
            "2222",
            "user@host.example:22",
            "--level=3",
            "a,b+c%d_e",
        ]),
        "/usr/bin/ssh -p 2222 user@host.example:22 --level=3 a,b+c%d_e"
    );
}

#[test]
fn no_argument_on_the_command_line_can_run_another_command_in_a_shell() {
    for (argument, shown) in [
        ("a;rm -rf ~", "'a;rm -rf ~'"),
        ("$(reboot)", "'$(reboot)'"),
        ("`reboot`", "'`reboot`'"),
        ("a&b", "'a&b'"),
        ("a|b", "'a|b'"),
        ("*", "'*'"),
        ("~", "'~'"),
        ("#comment", "'#comment'"),
        (">out", "'>out'"),
        ("<in", "'<in'"),
        ("!!", "'!!'"),
        ("", "''"),
    ] {
        assert_eq!(
            command_line_text(&["program", argument]),
            format!("program {shown}"),
            "{argument}"
        );
    }
}

#[test]
fn a_first_word_with_an_equals_sign_is_quoted_so_a_shell_runs_it() {
    // Bare, a shell would set a variable named PATH instead.
    assert_eq!(
        command_line_text(&["PATH=/tmp/evil", "--level=3"]),
        "'PATH=/tmp/evil' --level=3"
    );
}

#[test]
fn a_word_that_starts_with_an_equals_sign_is_quoted() {
    // Bare, zsh would put the path of the program `ls` in its place.
    assert_eq!(command_line_text(&["program", "=ls"]), "program '=ls'");
}

#[test]
fn control_characters_on_the_command_line_show_as_escapes() {
    assert_eq!(
        command_line_text(&["program", "\u{1b}[2Jgone", "a\nb", "it's\\"]),
        r"program $'\x1b[2Jgone' $'a\x0ab' 'it'\''s\'"
    );
    // A mark that turns the text around would hide what follows it.
    assert_eq!(
        command_line_text(&["program", "safe\u{202e}txt.exe", "a\u{61c}b"]),
        r"program $'safe\xe2\x80\xaetxt.exe' $'a\xd8\x9cb'"
    );
    assert_eq!(
        command_line_text(&["program", "'\u{7}\\"]),
        r"program $'\x27\x07\\'"
    );
}

#[test]
fn escaped_arguments_hold_no_raw_quote_or_exclamation_mark_for_history_expansion() {
    // The history expansion of an interactive bash 3.2 does not know
    // `$'...'`: a raw `'` would end the quotes early for it, and the `!#`
    // after it would put the line typed so far in its place.
    let shown = command_line_text(&["program", "it's\u{1b}!#"]);

    assert_eq!(shown, r"program $'it\x27s\x1b\x21#'");
    let inside = &shown["program $'".len()..shown.len() - 1];
    assert!(!inside.contains(['\'', '!']), "{inside}");
}

#[test]
fn environment_values_never_show_in_debug_text() {
    let cargo = find(&a_mac(), 720);
    let platform =
        FakePlatform::new(vec![sample_at(0, a_mac())]).with_detail(target(&cargo), cargo_fields());
    let mut monitor = monitor_with(platform);

    let text = format!("{:?}", monitor.process_detail(&cargo).unwrap());

    assert!(!text.contains("ghp_secret"), "{text}");
    assert!(text.contains("Environment(2 variables)"), "{text}");
}

#[test]
fn process_detail_shows_the_listening_ports_with_exposure_and_connections_of_the_process_only() {
    let cargo = find(&a_mac(), 720);
    let platform = FakePlatform::new(vec![sample_with_sockets(0, Value::Available(sockets()))])
        .with_detail(target(&cargo), cargo_fields());
    let mut monitor = Monitor::new(platform);
    monitor.watch_ports(true);
    monitor.take_sample();

    let detail = monitor.process_detail(&cargo).unwrap();

    let ports = network(&detail);
    // launchd's port 22 and Terminal's Connection belong to other Processes.
    assert_eq!(
        port_numbers(ports),
        (vec![5353, 8080], vec!["151.101.1.1:443".into()])
    );
    let exposure: Vec<Exposure> = ports
        .listening_ports
        .iter()
        .map(|port| port.exposure)
        .collect();
    assert_eq!(exposure, [Exposure::OpenToNetwork, Exposure::ThisMacOnly]);
    assert_eq!(ports.listening_ports[0].protocol, Protocol::Udp);
    let connection = &ports.connections[0];
    assert_eq!(connection.state(), "Established");
    assert_eq!(connection.local_port, 50000);
    assert_eq!(connection.bytes_in, Value::Available(4_000.0));
    for owner in ports
        .listening_ports
        .iter()
        .map(|port| &port.owner)
        .chain(ports.connections.iter().map(|connection| &connection.owner))
    {
        assert!(owner.process.as_ref().unwrap().is_same_process(&cargo));
    }
}

#[test]
fn the_network_section_follows_each_sample_live() {
    let cargo = find(&a_mac(), 720);
    // The download ends and cargo opens a Connection to another server.
    let mut later = sockets();
    later.retain(|socket| socket.id.number != 3);
    later.push(socket(
        6,
        ESTABLISHED,
        "192.168.1.5:50002",
        Some("[2a04:4e42::1]:443"),
        720,
    ));
    let platform = FakePlatform::new(vec![
        sample_with_sockets(0, Value::Available(sockets())),
        sample_with_sockets(1, Value::Available(later)),
    ]);
    let mut monitor = monitor_with(platform);
    let first = monitor.process_detail(&cargo).unwrap();

    monitor.take_sample();
    let second = monitor.process_detail(&cargo).unwrap();

    assert_eq!(port_numbers(network(&first)).1, ["151.101.1.1:443"]);
    assert_eq!(port_numbers(network(&second)).1, ["[2a04:4e42::1]:443"]);
    assert_eq!(port_numbers(network(&second)).0, [5353, 8080]);
}

#[test]
fn a_process_with_no_sockets_shows_empty_lists_not_an_error() {
    let ld = find(&a_mac(), 740);
    let mut monitor = monitor_with(FakePlatform::new(vec![sample_with_sockets(
        0,
        Value::Available(sockets()),
    )]));

    let detail = monitor.process_detail(&ld).unwrap();

    assert_eq!(port_numbers(network(&detail)), (vec![], vec![]));
}

#[test]
fn without_the_socket_list_the_network_section_says_why() {
    let cargo = find(&a_mac(), 720);
    let refused = Unavailable::MacOsError("connect: Operation not permitted".into());
    for reason in [Unavailable::NeedsEarlierSample, refused] {
        let mut monitor = monitor_with(FakePlatform::new(vec![sample_with_sockets(
            0,
            Value::Unavailable(reason.clone()),
        )]));

        let detail = monitor.process_detail(&cargo).unwrap();

        assert_eq!(detail.network, Value::Unavailable(reason));
    }
}

#[test]
fn leaving_the_network_section_forgets_the_socket_list_at_once() {
    let cargo = find(&a_mac(), 720);
    let mut monitor = monitor_with(FakePlatform::new(vec![sample_with_sockets(
        0,
        Value::Available(sockets()),
    )]));
    assert!(
        monitor
            .process_detail(&cargo)
            .unwrap()
            .network
            .available()
            .is_some()
    );

    monitor.watch_ports(false);

    assert_eq!(
        monitor.process_detail(&cargo).unwrap().network,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
}

#[test]
fn the_network_section_of_a_protected_process_needs_the_helper() {
    let launchd = find(&a_mac(), 1);
    let platform = FakePlatform::new(vec![sample_with_sockets(0, Value::Available(sockets()))])
        .with_detail(target(&launchd), hidden_fields());
    let mut monitor = monitor_with(platform);

    let detail = monitor.process_detail(&launchd).unwrap();

    // The socket list leaves out other users' sockets, so an empty list
    // would be wrong: the Platform says why it cannot list them.
    assert_eq!(detail.network, Value::Unavailable(Unavailable::NeedsHelper));
}

#[test]
fn hidden_sockets_alone_do_not_ask_for_the_helper() {
    // Whether the Helper gives the sockets shows only once the network
    // section reads them (it refuses a user who is not an admin), so the
    // hidden sockets alone never ask the user to install it.
    let fields = DetailFields {
        sockets_hidden: Some(Unavailable::NeedsHelper),
        ..cargo_fields()
    };

    assert!(!fields.needs_helper());
}
