//! The Ports page beyond the plain lists, through the core API with a
//! FakePlatform: the service launchd holds a port for and where System
//! Settings turns it off, hiding the ports of System Processes with a chip
//! that counts them, and host names for remote addresses, which the Monitor
//! never asks for while the user has them off.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, Connection, Cpu, FakePlatform, HiddenPorts, LaunchdDefinitions, LaunchdService,
    ListeningPort, Monitor, Ports, Process, ProcessAction, ProgramVolume, Protocol, Sample, Socket,
    SocketId, TcpState, Timestamp, Unavailable, Value, check_action,
};

const LISTEN: Protocol = Protocol::Tcp(TcpState::Listen);
const ESTABLISHED: Protocol = Protocol::Tcp(TcpState::Established);

/// A Process of the current user that runs the program at `path`, on
/// `volume`.
fn process(pid: u32, path: &str, volume: ProgramVolume) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: path.rsplit('/').next().unwrap().into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(volume),
        path: Value::Available(path.into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(1.0),
        memory_bytes: Value::Available(1_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(2.0),
        // As the Platform gives them while no page shows per-Process
        // network use.
        download_bytes_per_second: Value::Unavailable(Unavailable::NotWatched),
        upload_bytes_per_second: Value::Unavailable(Unavailable::NotWatched),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

fn launchd() -> Process {
    Process {
        user: "root".into(),
        protected: Value::Available(true),
        ..process(1, "/sbin/launchd", ProgramVolume::System)
    }
}

/// rapportd: a System Process that the user runs.
fn rapportd() -> Process {
    process(400, "/usr/libexec/rapportd", ProgramVolume::System)
}

fn postgres() -> Process {
    process(
        500,
        "/Applications/Postgres.app/Contents/Versions/16/bin/postgres",
        ProgramVolume::Other,
    )
}

fn node() -> Process {
    process(700, "/opt/homebrew/bin/node", ProgramVolume::Other)
}

fn every_process() -> Vec<Process> {
    vec![launchd(), rapportd(), postgres(), node()]
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

fn socket(id: u64, protocol: Protocol, local: &str, remote: Option<&str>, owner: u32) -> Socket {
    Socket {
        id: SocketId {
            generation: 1,
            number: id,
        },
        protocol,
        local: address(local),
        remote: remote.map(address),
        owner_pid: owner,
        owner_pid_version: Some(owner + 10_000),
        bytes_in: Value::Available(0.0),
        bytes_out: Value::Available(0.0),
        opened_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
    }
}

fn listening(id: u64, protocol: Protocol, local: &str, owner: u32) -> Socket {
    socket(id, protocol, local, None, owner)
}

fn connected(id: u64, local: &str, remote: &str, owner: u32) -> Socket {
    socket(id, ESTABLISHED, local, Some(remote), owner)
}

/// What launchd's own definitions on macOS 27.3 ask for: File Sharing
/// (`com.apple.smbd`, service name "microsoft-ds") and NetBIOS names.
fn macos_service(label: &str, port: u16, protocol: Protocol) -> LaunchdService {
    LaunchdService {
        label: label.into(),
        port,
        protocol,
        ships_with_macos: true,
    }
}

fn file_sharing() -> LaunchdService {
    macos_service("com.apple.smbd", 445, LISTEN)
}

/// `count` Samples with the same Processes and sockets, one second apart.
fn samples(count: u64, processes: Vec<Process>, sockets: Vec<Socket>) -> Vec<Sample> {
    (1..=count)
        .map(|seconds| Sample {
            timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
            cpu: Cpu::default(),
            processes: Value::Available(processes.clone()),
            sockets: Value::Available(sockets.clone()),
            gpu: Default::default(),
            disk: Default::default(),
            memory: Default::default(),
            network: Default::default(),
            sensors: Default::default(),
            battery: Default::default(),
            thermal_state: Default::default(),
        })
        .collect()
}

/// A Monitor watching Ports that has taken one Sample.
fn watching(platform: FakePlatform) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(platform);
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor
}

/// A read of every definition, which found `services`.
fn complete(services: Vec<LaunchdService>) -> LaunchdDefinitions {
    LaunchdDefinitions {
        services,
        skipped: 0,
    }
}

/// The Ports of one Sample, with launchd's definitions as `definitions`.
fn ports_with_definitions(definitions: LaunchdDefinitions, sockets: Vec<Socket>) -> Ports {
    let platform = FakePlatform::new(samples(1, every_process(), sockets))
        .with_launchd_definitions(definitions);
    watching(platform).ports().unwrap()
}

/// The Ports of one Sample, after a complete read of launchd's definitions
/// found `services`.
fn ports_with(services: Vec<LaunchdService>, sockets: Vec<Socket>) -> Ports {
    ports_with_definitions(complete(services), sockets)
}

#[test]
fn a_port_launchd_holds_names_the_service_its_definition_asks_for() {
    let ports = ports_with(
        vec![
            file_sharing(),
            macos_service("com.apple.netbiosd", 137, Protocol::Udp),
        ],
        vec![
            listening(1, LISTEN, "0.0.0.0:445", 1),
            listening(2, Protocol::Udp, "0.0.0.0:137", 1),
        ],
    );

    // By port number.
    let [netbios, smb] = &ports.listening_ports[..] else {
        panic!("{ports:#?}");
    };
    assert_eq!(smb.launchd_service().unwrap().name(), "File Sharing");
    // "Likely": the kernel does not say which definition launchd used.
    assert_eq!(
        smb.launchd_owner_text().unwrap(),
        "launchd, likely for File Sharing (port 445)"
    );
    // A service macOS gives no name to the user shows its label.
    assert_eq!(
        netbios.launchd_owner_text().unwrap(),
        "launchd, likely for com.apple.netbiosd (port 137)"
    );
    // The owner is still launchd itself.
    assert_eq!(smb.owner.process, Some(launchd()));
}

#[test]
fn a_service_must_match_the_port_and_its_protocol_and_be_held_by_launchd() {
    let ports = ports_with(
        vec![file_sharing()],
        vec![
            // UDP 445 is not the TCP port the definition asks for.
            listening(1, Protocol::Udp, "0.0.0.0:445", 1),
            // Another Process that holds TCP 445 is no launchd service.
            listening(2, LISTEN, "127.0.0.1:445", 700),
        ],
    );

    for port in &ports.listening_ports {
        assert!(port.launchd_services.is_empty(), "{port:#?}");
        assert_eq!(port.launchd_owner_text(), None);
        assert_eq!(port.launchd_next_step(), None);
    }
}

/// File Sharing's TCP 445 as two definitions ask for it.
fn port_445_with(services: Vec<LaunchdService>) -> ListeningPort {
    let ports = ports_with(services, vec![listening(1, LISTEN, "0.0.0.0:445", 1)]);
    ports.listening_ports.into_iter().next().unwrap()
}

#[test]
fn a_port_two_definitions_ask_for_names_both_labels_and_claims_no_macos_name() {
    let impostor = LaunchdService {
        label: "com.example.smb".into(),
        ships_with_macos: false,
        ..file_sharing()
    };

    let port = port_445_with(vec![file_sharing(), impostor]);

    assert_eq!(port.launchd_service(), None);
    assert_eq!(
        port.launchd_owner_text().unwrap(),
        "launchd, likely for one of: com.apple.smbd, com.example.smb (port 445)"
    );
    let step = port.launchd_next_step().unwrap();
    assert_eq!(
        step.text,
        "More than one service definition asks for this port: com.apple.smbd, com.example.smb. \
         ChiBeChi cannot tell which one launchd holds it for."
    );
    assert_eq!(step.settings_pane, None);
}

#[test]
fn the_same_label_from_macos_and_from_another_place_is_unclear_too() {
    let copy = LaunchdService {
        ships_with_macos: false,
        ..file_sharing()
    };

    let port = port_445_with(vec![file_sharing(), copy]);

    assert_eq!(port.launchd_service(), None);
    assert_eq!(port.launchd_next_step().unwrap().settings_pane, None);
}

#[test]
fn one_definition_that_asks_for_the_port_more_than_once_is_still_one_service() {
    // Such as one socket for IPv4 and one for IPv6.
    let port = port_445_with(vec![file_sharing(), file_sharing()]);

    assert_eq!(port.launchd_service(), Some(&file_sharing()));
    assert_eq!(
        port.launchd_owner_text().unwrap(),
        "launchd, likely for File Sharing (port 445)"
    );
}

#[test]
fn a_launchd_port_points_to_the_sharing_pane_that_turns_its_service_off() {
    let cases = [
        (
            "com.apple.smbd",
            445,
            "File Sharing",
            "x-apple.systempreferences:com.apple.preferences.sharing?Services_PersonalFileSharing",
        ),
        (
            "com.openssh.sshd",
            22,
            "Remote Login",
            "x-apple.systempreferences:com.apple.preferences.sharing?Services_RemoteLogin",
        ),
        (
            "com.apple.screensharing",
            5900,
            "Screen Sharing",
            "x-apple.systempreferences:com.apple.preferences.sharing?Services_ScreenSharing",
        ),
        (
            "com.apple.AEServer",
            3031,
            "Remote Apple Events",
            "x-apple.systempreferences:com.apple.preferences.sharing?Services_RemoteAppleEvent",
        ),
        (
            "org.cups.cups-lpd",
            515,
            "Printer Sharing",
            "x-apple.systempreferences:com.apple.preferences.sharing?Services_PrinterSharing",
        ),
    ];
    for (label, port, name, url) in cases {
        let step = macos_service(label, port, LISTEN).next_step();

        assert_eq!(
            step.text,
            format!(
                "This port is likely for {name}. To close it, turn off {name} in System Settings \
                 > General > Sharing."
            )
        );
        assert_eq!(
            step.settings_pane.map(|pane| pane.url()),
            Some(url),
            "{label}"
        );
    }
}

#[test]
fn a_launchd_port_of_another_apps_service_points_to_login_items() {
    let docker = LaunchdService {
        label: "com.docker.socket".into(),
        port: 2375,
        protocol: LISTEN,
        ships_with_macos: false,
    };

    let step = docker.next_step();

    assert_eq!(
        docker.owner_text(),
        "launchd, likely for com.docker.socket (port 2375)"
    );
    assert_eq!(
        step.text,
        "This port is likely for com.docker.socket, which another App added. To close it, turn \
         that App off under Allow in the Background in System Settings > General > Login Items \
         & Extensions."
    );
    assert_eq!(
        step.settings_pane.map(|pane| pane.url()),
        Some("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
    );
}

#[test]
fn a_definition_outside_macos_cannot_borrow_the_name_or_pane_of_a_macos_service() {
    let impostor = LaunchdService {
        ships_with_macos: false,
        ..file_sharing()
    };

    assert_eq!(impostor.name(), "com.apple.smbd");
    assert_eq!(
        impostor.next_step().settings_pane.map(|pane| pane.url()),
        Some("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
    );
}

#[test]
fn a_macos_service_that_system_settings_cannot_turn_off_says_so_with_no_link() {
    let tftp = macos_service("com.apple.tftpd", 69, Protocol::Udp);

    let step = tftp.next_step();

    assert_eq!(
        step.text,
        "This port is likely for com.apple.tftpd, which is part of macOS. System Settings has no \
         switch for it."
    );
    assert_eq!(step.settings_pane, None);
}

#[test]
fn every_process_action_on_a_launchd_service_port_stays_blocked() {
    let ports = ports_with(
        vec![file_sharing()],
        vec![listening(1, LISTEN, "0.0.0.0:445", 1)],
    );
    let owner = ports.listening_ports[0].owner.process.as_ref().unwrap();

    assert!(ports.listening_ports[0].owner.is_launchd());
    for action in [ProcessAction::Quit, ProcessAction::ForceKill] {
        assert!(matches!(
            check_action(owner, action),
            ActionCheck::Blocked(_)
        ));
    }
}

#[test]
fn a_search_for_the_service_name_finds_the_port_launchd_holds_for_it() {
    let ports = ports_with(
        vec![file_sharing()],
        vec![
            listening(1, LISTEN, "0.0.0.0:445", 1),
            listening(2, LISTEN, "0.0.0.0:3000", 700),
        ],
    );

    let rows = ports.listening_port_rows("file sharing", false);

    assert_eq!(rows.shown.len(), 1);
    assert_eq!(rows.shown[0].port, 445);
}

/// One Sample per entry of `sockets`, one second apart, with every
/// Process.
fn samples_of(sockets: Vec<Vec<Socket>>) -> Vec<Sample> {
    sockets
        .into_iter()
        .zip(1..)
        .map(|(sockets, seconds)| Sample {
            timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
            cpu: Cpu::default(),
            processes: Value::Available(every_process()),
            sockets: Value::Available(sockets),
            gpu: Default::default(),
            disk: Default::default(),
            memory: Default::default(),
            network: Default::default(),
            sensors: Default::default(),
            battery: Default::default(),
            thermal_state: Default::default(),
        })
        .collect()
}

#[test]
fn launchd_definitions_are_read_when_launchd_holds_a_new_port_not_on_every_sample() {
    let smb = || listening(1, LISTEN, "0.0.0.0:445", 1);
    let ssh = || listening(2, LISTEN, "0.0.0.0:22", 1);
    let platform = FakePlatform::new(samples_of(vec![
        vec![smb()],
        vec![smb()],
        vec![smb()],
        vec![smb()],
        vec![smb(), ssh()],
        vec![smb()],
    ]))
    .with_launchd_definitions(complete(vec![file_sharing()]));
    let mut monitor = Monitor::new(platform);
    // Ports does not show yet.
    monitor.take_sample();
    assert_eq!(monitor.platform().launchd_definition_reads(), 0);

    monitor.watch_ports(true);
    monitor.take_sample();
    monitor.take_sample();
    assert_eq!(monitor.platform().launchd_definition_reads(), 1);
    assert!(
        monitor.ports().unwrap().listening_ports[0]
            .launchd_service()
            .is_some()
    );

    // The user leaves Ports and comes back: a definition may have changed.
    monitor.watch_ports(false);
    monitor.watch_ports(true);
    monitor.take_sample();
    assert_eq!(monitor.platform().launchd_definition_reads(), 2);

    // launchd starts to hold port 22.
    monitor.take_sample();
    assert_eq!(monitor.platform().launchd_definition_reads(), 3);
    // A port that goes away needs no new read.
    monitor.take_sample();
    assert_eq!(monitor.platform().launchd_definition_reads(), 3);
}

#[test]
fn without_a_port_held_by_launchd_no_definition_is_read() {
    let platform = FakePlatform::new(samples(
        3,
        every_process(),
        vec![listening(1, LISTEN, "0.0.0.0:3000", 700)],
    ))
    .with_launchd_definitions(complete(vec![file_sharing()]));
    let mut monitor = Monitor::new(platform);
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor.take_sample();
    monitor.take_sample();

    assert_eq!(monitor.platform().launchd_definition_reads(), 0);
}

#[test]
fn a_new_launchd_socket_on_a_port_it_already_holds_is_read_again() {
    let ipv4 = || listening(1, LISTEN, "127.0.0.1:8021", 1);
    // Same port and protocol, another address.
    let ipv6 = || listening(2, LISTEN, "[::1]:8021", 1);
    let platform = FakePlatform::new(samples_of(vec![vec![ipv4()], vec![ipv4(), ipv6()]]))
        .with_launchd_definitions(complete(vec![ftp_proxy()]));
    let mut monitor = Monitor::new(platform);
    monitor.watch_ports(true);

    monitor.take_sample();
    assert_eq!(monitor.platform().launchd_definition_reads(), 1);
    monitor.take_sample();
    assert_eq!(monitor.platform().launchd_definition_reads(), 2);
}

#[test]
fn while_a_read_runs_no_launchd_port_hides_on_the_older_definitions() {
    let proxy = || listening(1, LISTEN, "127.0.0.1:8021", 1);
    let other = || listening(2, LISTEN, "127.0.0.1:9000", 1);
    let platform = FakePlatform::new(samples_of(vec![
        vec![proxy()],
        vec![proxy()],
        vec![proxy(), other()],
        vec![proxy(), other()],
    ]))
    .with_launchd_definitions(complete(vec![ftp_proxy()]))
    // Each read ends one Sample after it starts.
    .with_slow_launchd_reads(1);
    let mut monitor = Monitor::new(platform);
    monitor.watch_ports(true);
    let shown = |monitor: &Monitor<FakePlatform>| {
        let ports = monitor.ports().unwrap();
        ports_of(&ports.listening_port_rows("", true).shown)
    };

    // The first read runs.
    monitor.take_sample();
    assert_eq!(shown(&monitor), [8021]);
    // It ended: only macOS's FTP proxy asks for 8021, on loopback.
    monitor.take_sample();
    assert_eq!(shown(&monitor), Vec::<u16>::new());
    // launchd holds a new socket, so a new read runs, and the older
    // definitions might miss whatever launchd holds now.
    monitor.take_sample();
    assert_eq!(shown(&monitor), [8021, 9000]);
    monitor.take_sample();
    assert_eq!(shown(&monitor), [9000]);
    assert_eq!(monitor.platform().launchd_definition_reads(), 2);
}

/// macOS's FTP proxy, which listens on loopback only.
fn ftp_proxy() -> LaunchdService {
    macos_service("com.apple.ftp-proxy", 8021, LISTEN)
}

/// Every kind of Listening Port: launchd's File Sharing (open to the
/// network) and FTP proxy (loopback), rapportd on every address and on
/// loopback, Postgres on loopback and node on every address.
fn mixed_listening_ports() -> Ports {
    ports_with(
        vec![file_sharing(), ftp_proxy()],
        vec![
            listening(1, LISTEN, "0.0.0.0:445", 1),
            listening(2, LISTEN, "127.0.0.1:8021", 1),
            listening(3, LISTEN, "[::]:49152", 400),
            listening(4, Protocol::Udp, "127.0.0.1:5000", 400),
            listening(5, LISTEN, "127.0.0.1:5432", 500),
            listening(6, LISTEN, "0.0.0.0:3000", 700),
        ],
    )
}

fn ports_of(rows: &[&ListeningPort]) -> Vec<u16> {
    rows.iter().map(|port| port.port).collect()
}

#[test]
fn hiding_system_processes_leaves_out_their_ports_and_the_chip_counts_them() {
    let ports = mixed_listening_ports();

    let rows = ports.listening_port_rows("", true);

    // launchd's 445 is open to the network, so it stays.
    assert_eq!(ports_of(&rows.shown), [445, 3000, 5432]);
    // rapportd's 49152 is open to the network.
    assert_eq!(
        rows.hidden,
        HiddenPorts {
            count: 3,
            open_to_network: 1,
        }
    );
}

#[test]
fn with_hiding_off_every_port_shows_and_nothing_is_hidden() {
    let ports = mixed_listening_ports();

    let rows = ports.listening_port_rows("", false);

    assert_eq!(ports_of(&rows.shown), [445, 3000, 5000, 5432, 8021, 49152]);
    assert_eq!(rows.hidden, HiddenPorts::default());
}

#[test]
fn the_chip_counts_only_the_hidden_ports_that_match_the_search() {
    let ports = mixed_listening_ports();

    let rows = ports.listening_port_rows("49152", true);

    assert!(rows.shown.is_empty());
    assert_eq!(
        rows.hidden,
        HiddenPorts {
            count: 1,
            open_to_network: 1,
        }
    );
}

#[test]
fn a_loopback_launchd_port_only_a_macos_definition_asks_for_is_hidden() {
    let ports = ports_with(
        vec![ftp_proxy()],
        vec![listening(1, LISTEN, "127.0.0.1:8021", 1)],
    );

    let rows = ports.listening_port_rows("", true);

    assert!(rows.shown.is_empty());
    assert_eq!(
        rows.hidden,
        HiddenPorts {
            count: 1,
            open_to_network: 0,
        }
    );
}

#[test]
fn a_launchd_port_open_to_the_network_is_never_hidden_even_for_a_macos_service() {
    // A job loaded from a definition ChiBeChi cannot see could hold it.
    let ports = ports_with(
        vec![file_sharing()],
        vec![listening(1, LISTEN, "0.0.0.0:445", 1)],
    );

    let rows = ports.listening_port_rows("", true);

    assert_eq!(ports_of(&rows.shown), [445]);
    assert_eq!(rows.hidden, HiddenPorts::default());
}

#[test]
fn after_an_incomplete_read_no_launchd_port_is_hidden() {
    // One definition could not be read, and could ask for the same port.
    let definitions = LaunchdDefinitions {
        services: vec![ftp_proxy()],
        skipped: 1,
    };
    let ports =
        ports_with_definitions(definitions, vec![listening(1, LISTEN, "127.0.0.1:8021", 1)]);

    let rows = ports.listening_port_rows("", true);

    assert_eq!(ports_of(&rows.shown), [8021]);
    assert_eq!(rows.hidden, HiddenPorts::default());
    // The likely service still shows.
    assert_eq!(
        rows.shown[0].launchd_owner_text().unwrap(),
        "launchd, likely for com.apple.ftp-proxy (port 8021)"
    );
}

#[test]
fn a_launchd_port_stays_shown_unless_only_a_macos_definition_asks_for_it() {
    let docker = LaunchdService {
        label: "com.docker.socket".into(),
        port: 2375,
        protocol: LISTEN,
        ships_with_macos: false,
    };
    let impostor = LaunchdService {
        label: "com.example.vnc".into(),
        ships_with_macos: false,
        ..macos_service("com.apple.screensharing", 5900, LISTEN)
    };
    let ports = ports_with(
        vec![
            file_sharing(),
            docker,
            macos_service("com.apple.screensharing", 5900, LISTEN),
            impostor,
        ],
        // All on loopback, so only the definitions decide.
        vec![
            // Only macOS's File Sharing asks for 445: hidden.
            listening(1, LISTEN, "127.0.0.1:445", 1),
            // Another App's service.
            listening(2, LISTEN, "127.0.0.1:2375", 1),
            // Two definitions, one from another App.
            listening(3, LISTEN, "127.0.0.1:5900", 1),
            // No definition asks for it.
            listening(4, LISTEN, "127.0.0.1:6000", 1),
        ],
    );

    let rows = ports.listening_port_rows("", true);

    assert_eq!(ports_of(&rows.shown), [2375, 5900, 6000]);
    assert_eq!(
        rows.hidden,
        HiddenPorts {
            count: 1,
            open_to_network: 0,
        }
    );
}

#[test]
fn a_connection_launchd_holds_is_never_hidden() {
    let ports = ports_with(
        vec![],
        vec![connected(1, "192.168.1.20:61000", "17.253.1.1:443", 1)],
    );

    let rows = ports.connection_rows("", true);

    assert_eq!(rows.shown.len(), 1);
    assert_eq!(rows.hidden, HiddenPorts::default());
}

#[test]
fn a_port_whose_owner_ended_or_has_no_label_is_never_hidden_on_a_guess() {
    let no_volume = Process {
        volume: Value::Unavailable(Unavailable::NeedsHelper),
        ..process(800, "/usr/sbin/mystery", ProgramVolume::System)
    };
    let platform = FakePlatform::new(samples(
        1,
        vec![no_volume],
        vec![
            listening(1, LISTEN, "0.0.0.0:7000", 800),
            // PID 900 ended since the socket list was read.
            listening(2, LISTEN, "0.0.0.0:8000", 900),
        ],
    ));

    let rows = watching(platform)
        .ports()
        .unwrap()
        .listening_port_rows("", true)
        .shown
        .len();

    assert_eq!(rows, 2);
}

#[test]
fn connections_of_system_processes_are_hidden_too_and_never_count_as_open() {
    let ports = ports_with(
        vec![],
        vec![
            connected(1, "192.168.1.20:61000", "17.253.1.1:443", 400),
            connected(2, "192.168.1.20:61001", "1.1.1.1:443", 700),
        ],
    );

    let rows = ports.connection_rows("", true);

    assert_eq!(rows.shown.len(), 1);
    assert_eq!(rows.shown[0].owner.pid, 700);
    assert_eq!(
        rows.hidden,
        HiddenPorts {
            count: 1,
            open_to_network: 0,
        }
    );
}

fn google() -> IpAddr {
    "8.8.8.8".parse().unwrap()
}

/// A Platform with Connections to 8.8.8.8 and 1.1.1.1, where 8.8.8.8 is
/// named dns.google.
fn platform_with_connections(count: u64) -> FakePlatform {
    FakePlatform::new(samples(
        count,
        every_process(),
        vec![
            listening(1, LISTEN, "0.0.0.0:3000", 700),
            connected(2, "192.168.1.20:61000", "8.8.8.8:443", 700),
            connected(3, "192.168.1.20:61001", "8.8.8.8:853", 700),
            connected(4, "192.168.1.20:61002", "1.1.1.1:443", 700),
        ],
    ))
    .with_host_names(HashMap::from([(google(), "dns.google".to_owned())]))
}

#[test]
fn with_host_names_off_by_default_chibechi_never_asks_for_one() {
    let mut monitor = watching(platform_with_connections(3));
    monitor.take_sample();
    monitor.take_sample();

    let ports = monitor.ports().unwrap();

    assert!(monitor.platform().host_name_lookups().is_empty());
    let to_google = &ports.connections[1];
    assert_eq!(to_google.remote_host_name, None);
    assert_eq!(to_google.remote_host_name_text(), None);
    assert_eq!(to_google.remote_full_text(), "8.8.8.8:443");
}

#[test]
fn with_host_names_on_connections_show_the_name_and_keep_the_address() {
    let mut monitor = Monitor::new(platform_with_connections(1));
    monitor.look_up_host_names(true);
    monitor.watch_ports(true);
    monitor.take_sample();

    let ports = monitor.ports().unwrap();
    let texts: Vec<String> = ports
        .connections
        .iter()
        .map(|connection| connection.remote_full_text())
        .collect();

    assert_eq!(
        texts,
        [
            "1.1.1.1:443",
            "8.8.8.8:443 (dns.google)",
            "8.8.8.8:853 (dns.google)"
        ]
    );
    // One lookup per remote address, and none for a Listening Port.
    let mut asked = monitor.platform().host_name_lookups().to_vec();
    asked.sort();
    assert_eq!(asked, ["1.1.1.1".parse::<IpAddr>().unwrap(), google()]);
}

#[test]
fn turning_host_names_off_forgets_them_at_once_and_stops_every_lookup() {
    let mut monitor = Monitor::new(platform_with_connections(3));
    monitor.look_up_host_names(true);
    monitor.watch_ports(true);
    monitor.take_sample();
    let asked = monitor.platform().host_name_lookups().len();

    monitor.look_up_host_names(false);
    assert!(
        monitor
            .ports()
            .unwrap()
            .connections
            .iter()
            .all(|connection| connection.remote_host_name.is_none())
    );
    monitor.take_sample();
    monitor.take_sample();

    assert_eq!(monitor.platform().host_name_lookups().len(), asked);
}

#[test]
fn host_names_are_never_asked_while_ports_do_not_show() {
    let mut monitor = Monitor::new(platform_with_connections(3));
    monitor.look_up_host_names(true);
    // The FakePlatform replays its sockets even while Ports does not show.
    monitor.take_sample();
    monitor.watch_ports(true);
    monitor.watch_ports(false);
    monitor.take_sample();

    assert!(monitor.platform().host_name_lookups().is_empty());
}

/// The Connection to 8.8.8.8:443 when its host name is `name`.
fn connection_named(name: &str) -> Connection {
    let platform = FakePlatform::new(samples(
        1,
        every_process(),
        vec![connected(1, "192.168.1.20:61000", "8.8.8.8:443", 700)],
    ))
    .with_host_names(HashMap::from([(google(), name.to_owned())]));
    let mut monitor = Monitor::new(platform);
    monitor.look_up_host_names(true);
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor.ports().unwrap().connections.remove(0)
}

#[test]
fn a_long_host_name_is_cut_from_the_left_and_whole_in_the_tooltip_after_the_address() {
    // Its start imitates another address and a known domain. Cut from the
    // right, the cell would show "1.1.1.1.secure-login.paypal…".
    let name = "1.1.1.1.secure-login.paypal.com.attacker-domain.example";

    let connection = connection_named(name);

    // The end, which only the domain owner controls, stays.
    assert_eq!(
        connection.remote_host_name_text().unwrap(),
        "…pal.com.attacker-domain.example"
    );
    assert_eq!(
        connection.remote_full_text(),
        format!("8.8.8.8:443 ({name})")
    );
}

#[test]
fn control_and_direction_characters_never_reach_the_host_name_text() {
    // U+202E turns the text after it right to left: "elgoog.snd" would
    // read "dns.google".
    let connection = connection_named("evil\u{202E}elgoog.snd\u{200B}\n.example");

    assert_eq!(
        connection.remote_host_name_text().unwrap(),
        "evilelgoog.snd.example"
    );
    assert_eq!(
        connection.remote_full_text(),
        "8.8.8.8:443 (evilelgoog.snd.example)"
    );
}

#[test]
fn a_host_name_of_only_hidden_characters_shows_the_address_alone() {
    let connection = connection_named("\u{202E}\u{2066}");

    assert_eq!(connection.remote_host_name_text(), None);
    assert_eq!(connection.remote_full_text(), "8.8.8.8:443");
}
