//! Ports through the core API with a FakePlatform: which sockets are
//! Listening Ports and which are Connections, their Exposure, their owner,
//! the search box, Process Actions on an owner, and that Ports data is live
//! only.

use std::net::SocketAddr;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionTarget, CONNECTION_BYTES_IN, Connection, Cpu, Exposure, FakePlatform,
    ListeningPort, Monitor, Ports, Process, ProcessAction, ProgramVolume, Protocol, Sample, Socket,
    SocketId, TcpState, Timestamp, Unavailable, Value, check_action, check_app_action,
    read_sample_file, write_sample_line,
};

const POSTGRES: &str = "/Applications/Postgres.app/Contents/Versions/16/bin/postgres";
const SAFARI: &str = "/Applications/Safari.app/Contents/MacOS/Safari";
const NODE: &str = "/opt/homebrew/bin/node";

/// A Process of the current user that macOS holds responsible for itself.
fn process(pid: u32, path: &str) -> Process {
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

fn postgres() -> Process {
    process(500, POSTGRES)
}

fn safari() -> Process {
    process(600, SAFARI)
}

fn node() -> Process {
    process(700, NODE)
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// The id of socket `number` of the first time the Platform followed sockets.
fn socket_id(number: u64) -> SocketId {
    SocketId {
        generation: 1,
        number,
    }
}

fn second(seconds: u64) -> Timestamp {
    Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds))
}

/// A socket of `owner_pid` on `local` that listens (TCP) or waits for
/// messages (UDP).
fn listening(id: u64, protocol: Protocol, local: &str, owner_pid: u32) -> Socket {
    Socket {
        id: socket_id(id),
        protocol,
        local: address(local),
        remote: None,
        owner_pid,
        owner_pid_version: Some(owner_pid + 10_000),
        bytes_in: Value::Available(0.0),
        bytes_out: Value::Available(0.0),
        opened_at: Value::Available(second(10)),
    }
}

/// A socket of `owner_pid` from `local` to `remote`.
fn connected(id: u64, protocol: Protocol, local: &str, remote: &str, owner_pid: u32) -> Socket {
    Socket {
        id: socket_id(id),
        protocol,
        local: address(local),
        remote: Some(address(remote)),
        owner_pid,
        owner_pid_version: Some(owner_pid + 10_000),
        bytes_in: Value::Available(12_345_678.0),
        bytes_out: Value::Available(2_000.0),
        opened_at: Value::Available(second(20)),
    }
}

const LISTEN: Protocol = Protocol::Tcp(TcpState::Listen);
const ESTABLISHED: Protocol = Protocol::Tcp(TcpState::Established);

fn sample(seconds: u64, processes: Vec<Process>, sockets: Value<Vec<Socket>>) -> Sample {
    Sample {
        timestamp: second(seconds),
        cpu: Cpu::default(),
        gpu: Default::default(),
        disk: Default::default(),
        processes: Value::Available(processes),
        memory: Default::default(),
        network: Default::default(),
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Default::default(),
        sockets,
    }
}

/// A Monitor that has taken one Sample with these Processes and sockets.
fn monitor_with(processes: Vec<Process>, sockets: Vec<Socket>) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(FakePlatform::new(vec![sample(
        1,
        processes,
        Value::Available(sockets),
    )]));
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor
}

fn ports(processes: Vec<Process>, sockets: Vec<Socket>) -> Ports {
    monitor_with(processes, sockets).ports().unwrap()
}

fn only_listening_port(ports: &Ports) -> &ListeningPort {
    assert_eq!(ports.listening_ports.len(), 1, "{ports:#?}");
    &ports.listening_ports[0]
}

fn only_connection(ports: &Ports) -> &Connection {
    assert_eq!(ports.connections.len(), 1, "{ports:#?}");
    &ports.connections[0]
}

#[test]
fn a_port_on_a_loopback_address_is_open_to_this_mac_only() {
    for local in [
        "127.0.0.1:5432",
        "127.0.0.2:5432",
        "[::1]:5432",
        "[::ffff:127.0.0.1]:5432",
    ] {
        let ports = ports(vec![postgres()], vec![listening(1, LISTEN, local, 500)]);
        let port = only_listening_port(&ports);
        assert_eq!(port.exposure, Exposure::ThisMacOnly, "{local}");
        assert_eq!(port.exposure.name(), "This Mac only");
    }
}

#[test]
fn a_port_on_every_address_is_open_to_the_network() {
    for local in ["0.0.0.0:5432", "[::]:5432"] {
        let ports = ports(vec![postgres()], vec![listening(1, LISTEN, local, 500)]);
        let port = only_listening_port(&ports);
        assert_eq!(port.exposure, Exposure::OpenToNetwork, "{local}");
        assert_eq!(port.exposure.name(), "Open to network");
        assert!(port.address.is_unspecified());
    }
}

#[test]
fn a_port_on_a_lan_address_is_open_to_the_network() {
    for local in [
        "192.168.1.20:5432",
        "10.0.0.7:5432",
        "[fe80::1]:5432",
        "[fd00::5]:5432",
    ] {
        let ports = ports(vec![postgres()], vec![listening(1, LISTEN, local, 500)]);
        assert_eq!(
            only_listening_port(&ports).exposure,
            Exposure::OpenToNetwork,
            "{local}"
        );
    }
}

#[test]
fn a_listening_port_shows_its_port_protocol_state_and_owner_process_and_app() {
    let ports = ports(
        vec![postgres(), safari()],
        vec![listening(1, LISTEN, "127.0.0.1:5432", 500)],
    );
    let port = only_listening_port(&ports);
    assert_eq!(port.port, 5432);
    assert_eq!(port.protocol.name(), "TCP");
    assert_eq!(port.state(), "Listening");
    assert_eq!(port.owner.pid, 500);
    assert_eq!(port.owner.process, Some(postgres()));
    assert_eq!(
        port.owner.app.as_ref().map(|app| app.name.as_str()),
        Some("Postgres")
    );
}

#[test]
fn a_process_outside_any_app_owns_its_ports_with_no_app() {
    let ports = ports(
        vec![node()],
        vec![listening(1, LISTEN, "0.0.0.0:3000", 700)],
    );
    let owner = &only_listening_port(&ports).owner;
    assert_eq!(owner.process, Some(node()));
    assert_eq!(owner.app, None);
}

#[test]
fn a_socket_whose_process_ended_keeps_its_pid_with_no_process() {
    let ports = ports(vec![], vec![listening(1, LISTEN, "0.0.0.0:3000", 700)]);
    let owner = &only_listening_port(&ports).owner;
    assert_eq!(owner.pid, 700);
    assert_eq!(owner.process, None);
    assert_eq!(owner.app, None);
}

#[test]
fn a_udp_socket_with_no_remote_end_is_a_listening_port_and_with_one_is_a_connection() {
    let ports = ports(
        vec![node()],
        vec![
            listening(1, Protocol::Udp, "[::]:5353", 700),
            connected(2, Protocol::Udp, "192.168.1.20:61000", "1.1.1.1:443", 700),
        ],
    );
    let port = only_listening_port(&ports);
    assert_eq!(port.protocol, Protocol::Udp);
    assert_eq!(port.port, 5353);
    let connection = only_connection(&ports);
    assert_eq!(connection.protocol, Protocol::Udp);
    assert_eq!(connection.state(), "Connected");
}

#[test]
fn a_connection_shows_its_ports_remote_address_state_bytes_open_time_and_owner() {
    let ports = ports(
        vec![safari()],
        vec![connected(
            1,
            ESTABLISHED,
            "192.168.1.20:61000",
            "[2606:4700::1111]:443",
            600,
        )],
    );
    let connection = only_connection(&ports);
    assert_eq!(connection.local_port, 61000);
    assert_eq!(connection.remote, address("[2606:4700::1111]:443"));
    assert_eq!(connection.remote.to_string(), "[2606:4700::1111]:443");
    assert_eq!(connection.state(), "Established");
    assert_eq!(CONNECTION_BYTES_IN.format(&connection.bytes_in), "12.3 MB");
    assert_eq!(connection.bytes_out, Value::Available(2_000.0));
    assert_eq!(connection.open_since, Value::Available(second(20)));
    assert_eq!(connection.owner.process, Some(safari()));
}

#[test]
fn a_closing_tcp_socket_is_a_connection_in_its_state() {
    let ports = ports(
        vec![node()],
        vec![connected(
            1,
            Protocol::Tcp(TcpState::TimeWait),
            "127.0.0.1:61000",
            "127.0.0.1:3000",
            700,
        )],
    );
    assert_eq!(only_connection(&ports).state(), "Time wait");
}

#[test]
fn a_socket_with_no_port_yet_and_a_tcp_socket_that_neither_listens_nor_connects_are_left_out() {
    let ports = ports(
        vec![node()],
        vec![
            listening(1, Protocol::Udp, "0.0.0.0:0", 700),
            listening(2, Protocol::Tcp(TcpState::Closed), "0.0.0.0:4000", 700),
        ],
    );
    assert!(ports.listening_ports.is_empty(), "{ports:#?}");
    assert!(ports.connections.is_empty(), "{ports:#?}");
}

#[test]
fn an_unavailable_value_stays_unavailable_and_never_reads_as_zero() {
    let mut socket = connected(1, ESTABLISHED, "192.168.1.20:61000", "1.1.1.1:443", 600);
    socket.bytes_in = Value::Unavailable(Unavailable::NeedsHelper);
    socket.opened_at = Value::Unavailable(Unavailable::NeedsHelper);
    let ports = ports(vec![safari()], vec![socket]);
    let connection = only_connection(&ports);
    assert_eq!(
        CONNECTION_BYTES_IN.format(&connection.bytes_in),
        "Unavailable: needs the Helper"
    );
    assert_eq!(
        connection.open_since,
        Value::Unavailable(Unavailable::NeedsHelper)
    );
}

#[test]
fn typing_a_port_number_shows_its_owner_at_once() {
    let ports = ports(
        vec![postgres(), safari(), node()],
        vec![
            listening(1, LISTEN, "127.0.0.1:5432", 500),
            listening(2, LISTEN, "0.0.0.0:3000", 700),
            listening(3, LISTEN, "0.0.0.0:54321", 700),
            connected(4, ESTABLISHED, "192.168.1.20:61000", "1.1.1.1:443", 600),
            connected(5, ESTABLISHED, "127.0.0.1:61001", "127.0.0.1:5432", 600),
        ],
    );
    let found: Vec<_> = ports
        .listening_ports
        .iter()
        .filter(|port| port.matches(" 5432 "))
        .collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].owner.process, Some(postgres()));

    // A Connection matches by its local or its remote port.
    let connections = |search| {
        ports
            .connections
            .iter()
            .filter(|connection| connection.matches(search))
            .map(|connection| connection.id.number)
            .collect::<Vec<_>>()
    };
    assert_eq!(connections("5432"), [5]);
    assert_eq!(connections("61000"), [4]);
    assert_eq!(connections("443"), [4]);
}

#[test]
fn the_search_also_finds_the_owner_process_or_app_by_name_ignoring_case() {
    let ports = ports(
        vec![postgres(), node()],
        vec![
            listening(1, LISTEN, "127.0.0.1:5432", 500),
            listening(2, LISTEN, "0.0.0.0:3000", 700),
        ],
    );
    let found = |search| {
        ports
            .listening_ports
            .iter()
            .filter(|port| port.matches(search))
            .map(|port| port.port)
            .collect::<Vec<_>>()
    };
    assert_eq!(found("POSTGRES"), [5432]);
    assert_eq!(found("node"), [3000]);
    assert_eq!(found(""), [3000, 5432]);
}

#[test]
fn listening_ports_come_by_port_number_and_connections_by_owner() {
    let ports = ports(
        vec![postgres(), safari(), node()],
        vec![
            listening(1, LISTEN, "127.0.0.1:5432", 500),
            listening(2, LISTEN, "0.0.0.0:3000", 700),
            connected(3, ESTABLISHED, "192.168.1.20:61000", "1.1.1.1:443", 600),
            connected(4, ESTABLISHED, "127.0.0.1:61001", "127.0.0.1:5432", 700),
        ],
    );
    let listening: Vec<_> = ports.listening_ports.iter().map(|port| port.port).collect();
    assert_eq!(listening, [3000, 5432]);
    let owners: Vec<_> = ports
        .connections
        .iter()
        .map(|connection| connection.owner.pid)
        .collect();
    // node, then Safari.
    assert_eq!(owners, [700, 600]);
}

#[test]
fn quit_and_force_kill_of_an_owner_use_the_normal_confirmations_and_name_its_pid_version() {
    let mut monitor = monitor_with(
        vec![postgres()],
        vec![listening(1, LISTEN, "0.0.0.0:5432", 500)],
    );
    let owner = monitor.ports().unwrap().listening_ports[0].owner.clone();
    let process = owner.process.unwrap();

    let ActionCheck::NeedsConfirmation(confirmation) =
        check_action(&process, ProcessAction::ForceKill)
    else {
        panic!("Force Kill must ask for confirmation");
    };
    assert_eq!(confirmation.question(), "Force Kill postgres (PID 500)?");
    // Nothing runs before the user confirms.
    assert!(monitor.platform().ran_actions().is_empty());
    monitor.run_action(confirmation.confirm());
    assert_eq!(
        monitor.platform().ran_actions(),
        [(
            ActionTarget {
                pid: 500,
                pid_version: 10_500
            },
            ProcessAction::ForceKill
        )]
    );

    let ActionCheck::RunsNow(quit) = check_app_action(&owner.app.unwrap(), ProcessAction::Quit)
    else {
        panic!("Quit of an App runs at once");
    };
    monitor.run_action(quit);
    assert_eq!(
        monitor.platform().quit_apps(),
        [ActionTarget {
            pid: 500,
            pid_version: 10_500
        }]
    );
}

#[test]
fn every_process_action_on_a_port_of_launchd_is_blocked() {
    let launchd = process(1, "/sbin/launchd");
    let ports = ports(
        vec![launchd.clone()],
        vec![listening(1, LISTEN, "0.0.0.0:445", 1)],
    );
    let owner = only_listening_port(&ports).owner.process.as_ref().unwrap();
    for action in [ProcessAction::Quit, ProcessAction::ForceKill] {
        assert!(matches!(
            check_action(owner, action),
            ActionCheck::Blocked(_)
        ));
    }
}

#[test]
fn ports_are_unavailable_until_the_first_sample_and_show_why_macos_gave_no_list() {
    let mut monitor = Monitor::new(FakePlatform::new(vec![sample(
        1,
        vec![node()],
        Value::Unavailable(Unavailable::MacOsError("connect: Permission denied".into())),
    )]));
    monitor.watch_ports(true);
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
    monitor.take_sample();
    assert_eq!(
        monitor.ports(),
        Err(Unavailable::MacOsError("connect: Permission denied".into()))
    );
}

#[test]
fn ports_show_only_the_newest_sample() {
    let mut monitor = Monitor::new(FakePlatform::new(vec![
        sample(
            1,
            vec![node()],
            Value::Available(vec![listening(1, LISTEN, "0.0.0.0:3000", 700)]),
        ),
        sample(
            2,
            vec![node()],
            Value::Available(vec![listening(2, LISTEN, "0.0.0.0:4000", 700)]),
        ),
    ]));
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor.take_sample();
    let ports = monitor.ports().unwrap();
    assert_eq!(only_listening_port(&ports).port, 4000);
}

#[test]
fn leaving_ports_forgets_the_list_and_a_reused_socket_id_is_never_the_same_port() {
    let mut node_again = node();
    node_again.pid_version = Value::Available(99_999);
    let mut monitor = Monitor::new(FakePlatform::new(vec![
        sample(
            1,
            vec![node()],
            Value::Available(vec![listening(1, LISTEN, "0.0.0.0:3000", 700)]),
        ),
        // After the user comes back, the Platform numbers sockets from 1
        // again. Number 1 is now another socket: of another Process, or of a
        // new Process that got the same PID.
        sample(
            2,
            vec![postgres(), node_again],
            Value::Available(vec![
                listening(1, LISTEN, "127.0.0.1:5432", 500),
                listening(1, LISTEN, "0.0.0.0:3000", 700),
            ]),
        ),
    ]));
    monitor.watch_ports(true);
    monitor.take_sample();
    let before = only_listening_port(&monitor.ports().unwrap()).clone();
    assert!(before.is_same(&before));

    monitor.watch_ports(false);
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));

    monitor.watch_ports(true);
    monitor.take_sample();
    let after = monitor.ports().unwrap();
    for port in &after.listening_ports {
        assert_eq!(port.id, before.id);
        assert!(!port.is_same(&before), "{port:#?}");
    }
}

#[test]
fn a_sample_file_never_holds_the_socket_list() {
    let sample = sample(
        1,
        vec![node()],
        Value::Available(vec![connected(
            1,
            ESTABLISHED,
            "192.168.1.20:61000",
            "1.1.1.1:443",
            700,
        )]),
    );
    let mut file = Vec::new();
    write_sample_line(&mut file, &sample).unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("1.1.1.1"));
    let read = read_sample_file(file.as_slice()).unwrap();
    assert_eq!(
        read[0].sockets,
        Value::Unavailable(Unavailable::NotRecorded)
    );
}
