//! The ports of Protected Processes through the core API with a
//! FakePlatform: the Helper's socket list adds them to the Platform's own,
//! each socket once, with Exposure, labels and the hiding rules of every
//! other row; in Limited Mode, or when the Helper refuses, the Ports and
//! Process Detail say why they are missing instead of showing an empty
//! list; and the Monitor asks the Helper only while those ports show.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionTarget, Cpu, DetailFields, Exposure, FakePlatform, HelperSockets, LaunchdDefinitions,
    LaunchdService, ListeningPort, Monitor, Owner, Ports, Process, ProgramVolume, Protocol, Sample,
    Socket, SocketId, TcpState, Timestamp, Unavailable, Value,
};

const LISTEN: Protocol = Protocol::Tcp(TcpState::Listen);
const ESTABLISHED: Protocol = Protocol::Tcp(TcpState::Established);

const LAUNCHD: u32 = 1;
const MDNS_RESPONDER: u32 = 300;
const VPN_HELPER: u32 = 400;
const POSTGRES: u32 = 500;

/// A Process that runs the program at `path`, on `volume`, as `user`.
fn process(pid: u32, path: &str, volume: ProgramVolume, user: &str) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: path.rsplit('/').next().unwrap().into(),
        user: user.into(),
        protected: Value::Available(user != "alice"),
        volume: Value::Available(volume),
        path: Value::Available(path.into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(LAUNCHD),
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

/// launchd, mDNSResponder (a System Process of a system account), a VPN
/// helper that runs as root but does not ship with macOS, and postgres,
/// a Process of the user.
fn every_process() -> Vec<Process> {
    vec![
        process(LAUNCHD, "/sbin/launchd", ProgramVolume::System, "root"),
        process(
            MDNS_RESPONDER,
            "/usr/sbin/mDNSResponder",
            ProgramVolume::System,
            "_mdnsresponder",
        ),
        process(
            VPN_HELPER,
            "/Library/PrivilegedHelperTools/com.example.vpn.helper",
            ProgramVolume::Other,
            "root",
        ),
        process(
            POSTGRES,
            "/Applications/Postgres.app/Contents/Versions/16/bin/postgres",
            ProgramVolume::Other,
            "alice",
        ),
    ]
}

fn find(pid: u32) -> Process {
    every_process()
        .into_iter()
        .find(|process| process.pid == pid)
        .unwrap()
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

fn socket(
    id: SocketId,
    protocol: Protocol,
    local: &str,
    remote: Option<&str>,
    owner: u32,
) -> Socket {
    Socket {
        id,
        protocol,
        local: address(local),
        remote: remote.map(address),
        owner_pid: owner,
        owner_pid_version: Some(owner + 10_000),
        bytes_in: Value::Available(4_000.0),
        bytes_out: Value::Available(1_000.0),
        opened_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
    }
}

/// The id of socket `number` of the Platform's own read.
fn own(number: u64) -> SocketId {
    SocketId {
        generation: 1,
        number,
    }
}

/// The id of a socket of the Helper's list.
fn helpers(number: u64) -> SocketId {
    SocketId {
        generation: 0,
        number,
    }
}

/// The user's own sockets, as the Platform reads them itself: postgres on
/// this Mac only, and a socket the kernel names mDNSResponder as the last
/// user of, which the Helper's list holds too.
fn own_sockets() -> Vec<Socket> {
    vec![
        socket(own(1), LISTEN, "127.0.0.1:5432", None, POSTGRES),
        socket(own(2), Protocol::Udp, "0.0.0.0:5353", None, MDNS_RESPONDER),
    ]
}

/// Every user's sockets, as the Helper reads them as root, with its own
/// numbers: postgres again, and the sockets of Protected Processes.
fn every_users_sockets() -> Vec<Socket> {
    vec![
        socket(helpers(901), LISTEN, "127.0.0.1:5432", None, POSTGRES),
        socket(
            helpers(902),
            Protocol::Udp,
            "0.0.0.0:5353",
            None,
            MDNS_RESPONDER,
        ),
        socket(helpers(903), LISTEN, "0.0.0.0:8443", None, VPN_HELPER),
        socket(
            helpers(904),
            ESTABLISHED,
            "192.168.1.5:50000",
            Some("203.0.113.5:443"),
            VPN_HELPER,
        ),
        socket(helpers(905), LISTEN, "127.0.0.1:445", None, LAUNCHD),
    ]
}

fn helper_list(cut_short: bool) -> Value<HelperSockets> {
    Value::Available(HelperSockets {
        sockets: every_users_sockets(),
        cut_short,
    })
}

/// File Sharing, which launchd's own definitions on macOS 27.3 ask for.
fn file_sharing() -> LaunchdDefinitions {
    LaunchdDefinitions {
        services: vec![LaunchdService {
            label: "com.apple.smbd".into(),
            port: 445,
            protocol: LISTEN,
            ships_with_macos: true,
        }],
        skipped: 0,
    }
}

fn samples(count: u64) -> Vec<Sample> {
    (1..=count)
        .map(|seconds| Sample {
            timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
            cpu: Cpu::default(),
            processes: Value::Available(every_process()),
            sockets: Value::Available(own_sockets()),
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

/// A Monitor that shows the ports of Protected Processes, as the Ports page
/// does, and has taken one Sample.
fn watching(platform: FakePlatform) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(platform);
    monitor.watch_ports(true);
    monitor.watch_protected_ports(true);
    monitor.take_sample();
    monitor
}

/// The Ports of one Sample, with the Helper's answer as `helper`.
fn ports_with(helper: Value<HelperSockets>) -> Ports {
    let platform = FakePlatform::new(samples(1))
        .with_helper_sockets(helper)
        .with_launchd_definitions(file_sharing());
    watching(platform).ports().unwrap()
}

/// The port number and owner PID of each Listening Port.
fn listening(ports: &Ports) -> Vec<(u16, u32)> {
    ports
        .listening_ports
        .iter()
        .map(|port| (port.port, port.owner.pid))
        .collect()
}

#[test]
fn with_the_helper_the_ports_of_protected_processes_appear_with_exposure_and_labels() {
    let ports = ports_with(helper_list(false));

    assert_eq!(ports.protected_ports_hidden, None);
    assert!(!ports.cut_short);
    assert_eq!(
        listening(&ports),
        [
            (445, LAUNCHD),
            (5353, MDNS_RESPONDER),
            (5432, POSTGRES),
            (8443, VPN_HELPER)
        ]
    );
    let [smb, mdns, _, vpn] = &ports.listening_ports[..] else {
        panic!("{ports:#?}");
    };
    assert_eq!(vpn.exposure, Exposure::OpenToNetwork);
    assert_eq!(smb.exposure, Exposure::ThisMacOnly);
    let label = |port: &ListeningPort| {
        let owner = port.owner.process.as_ref().unwrap();
        (owner.protected.clone(), owner.is_system_process())
    };
    assert_eq!(
        label(mdns),
        (Value::Available(true), Value::Available(true))
    );
    assert_eq!(
        label(vpn),
        (Value::Available(true), Value::Available(false))
    );
    // launchd's own sockets come only through the Helper, so a service row
    // can appear.
    assert_eq!(
        smb.launchd_owner_text().unwrap(),
        "launchd, likely for File Sharing (port 445)"
    );
    let [connection] = &ports.connections[..] else {
        panic!("{ports:#?}");
    };
    assert_eq!(connection.remote, address("203.0.113.5:443"));
    assert_eq!(connection.owner.process, Some(find(VPN_HELPER)));
    assert_eq!(connection.bytes_in, Value::Available(4_000.0));
}

#[test]
fn each_socket_comes_once_from_the_list_of_its_owners_process() {
    let ports = ports_with(helper_list(false));

    let ids: Vec<SocketId> = ports
        .listening_ports
        .iter()
        .map(|port| port.id)
        .chain(ports.connections.iter().map(|connection| connection.id))
        .collect();
    assert_eq!(
        ids.iter().collect::<HashSet<_>>().len(),
        ids.len(),
        "{ids:?}"
    );
    let id_of = |pid: u32| {
        ports
            .listening_ports
            .iter()
            .find(|port| port.owner.pid == pid)
            .unwrap()
            .id
    };
    // The user's own Process keeps the row of the Platform's own read, and
    // a Protected Process gets the Helper's, though both lists hold each.
    assert_eq!(id_of(POSTGRES), own(1));
    assert_eq!(id_of(MDNS_RESPONDER), helpers(902));
}

#[test]
fn a_socket_of_a_reused_pid_never_shows_under_the_process_that_has_the_pid_now() {
    // By the Sample, the VPN helper the Helper's list names had ended, and a
    // new Process had its PID with a new PID version. macOS gave no PID
    // version with mDNSResponder's socket.
    let mut processes = every_process();
    let new_vpn = processes
        .iter_mut()
        .find(|process| process.pid == VPN_HELPER)
        .unwrap();
    new_vpn.pid_version = Value::Available(99_999);
    let new_vpn = new_vpn.clone();
    let sample = Sample {
        processes: Value::Available(processes),
        ..samples(1).remove(0)
    };
    let mut sockets = every_users_sockets();
    for socket in &mut sockets {
        if socket.owner_pid == MDNS_RESPONDER {
            socket.owner_pid_version = None;
        }
    }
    let platform = FakePlatform::new(vec![sample])
        .with_helper_sockets(Value::Available(HelperSockets {
            sockets,
            cut_short: false,
        }))
        .with_detail(target(&new_vpn), vpn_helper_fields());
    let mut monitor = watching(platform);

    let ports = monitor.ports().unwrap();

    // The rows stay, with the PID the kernel named, but no Process or App.
    assert_eq!(
        listening(&ports),
        [
            (445, LAUNCHD),
            (5353, MDNS_RESPONDER),
            (5432, POSTGRES),
            (8443, VPN_HELPER)
        ]
    );
    let unknown: Vec<&Owner> = ports
        .listening_ports
        .iter()
        .map(|port| &port.owner)
        .chain(ports.connections.iter().map(|connection| &connection.owner))
        .filter(|owner| [VPN_HELPER, MDNS_RESPONDER].contains(&owner.pid))
        .collect();
    assert_eq!(unknown.len(), 3);
    for owner in unknown {
        assert_eq!((&owner.process, &owner.app), (&None, &None), "{owner:#?}");
    }
    // The new Process's network section holds none of them.
    let detail = monitor.process_detail(&new_vpn).unwrap();
    let network = detail
        .network
        .available()
        .unwrap_or_else(|| panic!("network: {:?}", detail.network));
    assert!(network.listening_ports.is_empty(), "{network:#?}");
    assert!(network.connections.is_empty(), "{network:#?}");
}

#[test]
fn hide_system_processes_hides_the_helpers_rows_by_the_same_rules() {
    let ports = ports_with(helper_list(false));

    let rows = ports.listening_port_rows("", true);

    let shown: Vec<u32> = rows.shown.iter().map(|port| port.owner.pid).collect();
    assert_eq!(shown, [POSTGRES, VPN_HELPER]);
    // mDNSResponder is a System Process, and launchd holds 445 on this Mac
    // only for a service that ships with macOS.
    assert_eq!(rows.hidden.count, 2);
    assert_eq!(rows.hidden.open_to_network, 1);
    // A search finds a Protected Process's port too.
    let found: Vec<u16> = ports
        .listening_port_rows("8443", true)
        .shown
        .iter()
        .map(|port| port.port)
        .collect();
    assert_eq!(found, [8443]);
}

#[test]
fn the_ports_say_why_protected_ones_are_missing() {
    // No Helper answers, the Helper refuses a user who is not an admin, or
    // macOS gave even the Helper no list.
    let no_list = Unavailable::MacOsError("connect to the network statistics: busy".into());
    for (platform, reason) in [
        (FakePlatform::new(samples(1)), Unavailable::NeedsHelper),
        (
            FakePlatform::new(samples(1))
                .with_helper_sockets(Value::Unavailable(Unavailable::NeedsAdmin)),
            Unavailable::NeedsAdmin,
        ),
        (
            FakePlatform::new(samples(1)).with_helper_sockets(Value::Unavailable(no_list.clone())),
            no_list,
        ),
    ] {
        let ports = watching(platform).ports().unwrap();

        assert_eq!(ports.protected_ports_hidden, Some(reason));
        // The Platform's own read stays as it was.
        assert_eq!(
            listening(&ports),
            [(5353, MDNS_RESPONDER), (5432, POSTGRES)]
        );
        assert!(ports.connections.is_empty());
    }
}

#[test]
fn a_list_the_helper_cut_short_says_so() {
    let ports = ports_with(helper_list(true));

    assert!(ports.cut_short);
    assert_eq!(ports.protected_ports_hidden, None);
    assert!(ports.listening_ports.iter().any(|port| port.port == 8443));
}

#[test]
fn the_helper_is_asked_only_while_the_ports_of_protected_processes_show() {
    let platform = FakePlatform::new(samples(4)).with_helper_sockets(helper_list(false));
    let mut monitor = Monitor::new(platform);

    // Another page.
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_socket_reads(), 0);

    // The network part of the user's own Process.
    monitor.watch_ports(true);
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_socket_reads(), 0);
    let ports = monitor.ports().unwrap();
    assert_eq!(
        ports.protected_ports_hidden,
        Some(Unavailable::NeedsEarlierSample)
    );
    assert!(!listening(&ports).contains(&(8443, VPN_HELPER)));

    // The Ports page, or the network part of a Protected Process.
    monitor.watch_protected_ports(true);
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_socket_reads(), 1);
    assert!(listening(&monitor.ports().unwrap()).contains(&(8443, VPN_HELPER)));

    // Back on another page.
    monitor.watch_ports(false);
    monitor.take_sample();
    assert_eq!(monitor.platform().helper_socket_reads(), 1);
}

fn target(process: &Process) -> ActionTarget {
    ActionTarget {
        pid: process.pid,
        pid_version: *process.pid_version.available().unwrap(),
    }
}

/// What the real Platform reads for the VPN helper: its sockets are not in
/// the Platform's own socket list.
fn vpn_helper_fields() -> DetailFields {
    DetailFields {
        sockets_hidden: Some(Unavailable::NeedsHelper),
        ..DetailFields::default()
    }
}

#[test]
fn the_network_section_of_a_protected_process_fills_in_through_the_helper() {
    let vpn = find(VPN_HELPER);
    let platform = FakePlatform::new(samples(1))
        .with_helper_sockets(helper_list(false))
        .with_detail(target(&vpn), vpn_helper_fields());
    let mut monitor = watching(platform);

    let detail = monitor.process_detail(&vpn).unwrap();

    assert_eq!(detail.fields.sockets_hidden, None);
    let ports = detail
        .network
        .available()
        .unwrap_or_else(|| panic!("network: {:?}", detail.network));
    assert_eq!(listening(ports), [(8443, VPN_HELPER)]);
    assert_eq!(ports.connections.len(), 1);
    assert_eq!(ports.connections[0].remote, address("203.0.113.5:443"));
}

#[test]
fn in_limited_mode_the_network_section_of_a_protected_process_needs_the_helper() {
    let vpn = find(VPN_HELPER);
    let platform = FakePlatform::new(samples(1)).with_detail(target(&vpn), vpn_helper_fields());
    let mut monitor = watching(platform);

    let detail = monitor.process_detail(&vpn).unwrap();

    // An empty list would say the VPN helper has no ports.
    assert_eq!(detail.fields.sockets_hidden, Some(Unavailable::NeedsHelper));
    assert_eq!(detail.network, Value::Unavailable(Unavailable::NeedsHelper));
}

#[test]
fn the_network_section_gives_the_reason_the_helper_gave_no_list() {
    let vpn = find(VPN_HELPER);
    let no_list = Unavailable::MacOsError("connect to the network statistics: busy".into());
    for reason in [Unavailable::NeedsAdmin, no_list] {
        let platform = FakePlatform::new(samples(1))
            .with_helper_sockets(Value::Unavailable(reason.clone()))
            .with_detail(target(&vpn), vpn_helper_fields());
        let mut monitor = watching(platform);

        let detail = monitor.process_detail(&vpn).unwrap();

        assert_eq!(detail.fields.sockets_hidden, Some(reason.clone()));
        assert_eq!(detail.network, Value::Unavailable(reason));
    }
}
