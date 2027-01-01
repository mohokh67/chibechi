//! Ports: the Listening Ports and Connections in the socket list the
//! Platform reads, and who can reach each Listening Port.
//!
//! Ports data is live only: a Sample file never holds the socket list, and
//! the Monitor keeps it only for the newest Sample.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};

use serde::{Deserialize, Serialize};

use crate::labels::is_known_system_process;
use crate::launchd;
use crate::{
    ActionTarget, App, LaunchdDefinitions, LaunchdNextStep, LaunchdService, Process, Timestamp,
    Unavailable, Value, apps,
};

/// launchd's PID. macOS never gives it to another Process.
const LAUNCHD_PID: u32 = 1;

/// One TCP or UDP socket of the kernel's socket list, over IPv4 or IPv6.
/// The Ports queries make it a Listening Port, a Connection, or neither (a
/// socket that has no port yet, or that neither listens nor connects).
#[derive(Debug, Clone, PartialEq)]
pub struct Socket {
    /// Tells this socket apart from every other socket, and stays the same
    /// from Sample to Sample while it is open and the Platform keeps
    /// following it.
    pub id: SocketId,
    /// TCP, with its state, or UDP.
    pub protocol: Protocol,
    /// The address and port on this Mac. The unspecified address (0.0.0.0
    /// or ::) stands for every address of the Mac.
    pub local: SocketAddr,
    /// The address and port at the other end, or `None` when the socket is
    /// not connected to one.
    pub remote: Option<SocketAddr>,
    /// The PID of the Process that used the socket last, which holds it.
    pub owner_pid: u32,
    /// The PID version that PID had when the Platform read the socket, or
    /// `None` when macOS did not give it. Only the Process with this PID
    /// and PID version owns the socket (ADR 0004).
    pub owner_pid_version: Option<u32>,
    /// How many bytes came in through the socket since it opened.
    pub bytes_in: Value<f64>,
    /// How many bytes went out through the socket since it opened.
    pub bytes_out: Value<f64>,
    /// When the socket opened.
    pub opened_at: Value<Timestamp>,
}

/// The Platform's id for a socket. The Platform numbers sockets again each
/// time it starts to follow them (when the Ports page opens again), so the
/// number alone can come back for another socket; the generation never
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SocketId {
    /// Which time the Platform started to follow sockets, counted from 1.
    /// A socket of the Helper's list ([`HelperSockets`]) has generation 0:
    /// its number comes from what stays the same while it is open, so it is
    /// the same in every read.
    pub generation: u64,
    /// The socket's number within that generation.
    pub number: u64,
}

/// The socket list the Helper read as root: the sockets of every user's
/// Processes, which macOS hides from ChiBeChi. The Monitor takes from it
/// only the sockets of Protected Processes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HelperSockets {
    pub sockets: Vec<Socket>,
    /// Whether the Helper left sockets out, to keep its reply under its
    /// size limit.
    pub cut_short: bool,
}

/// How a socket sends data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// TCP, which sets up a connection before it sends data, in this state.
    Tcp(TcpState),
    /// UDP, which sends each message on its own, with no connection state.
    Udp,
}

impl Protocol {
    /// "TCP" or "UDP".
    pub fn name(self) -> &'static str {
        match self {
            Protocol::Tcp(_) => "TCP",
            Protocol::Udp => "UDP",
        }
    }
}

/// The state of a TCP connection, as the kernel names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TcpState {
    Closed,
    Listen,
    SynSent,
    SynReceived,
    Established,
    CloseWait,
    FinWait1,
    Closing,
    LastAck,
    FinWait2,
    TimeWait,
}

impl TcpState {
    /// The state's name, close to how `netstat` writes it, such as
    /// "Established".
    pub fn name(self) -> &'static str {
        match self {
            TcpState::Closed => "Closed",
            TcpState::Listen => "Listening",
            TcpState::SynSent => "SYN sent",
            TcpState::SynReceived => "SYN received",
            TcpState::Established => "Established",
            TcpState::CloseWait => "Close wait",
            TcpState::FinWait1 => "FIN wait 1",
            TcpState::Closing => "Closing",
            TcpState::LastAck => "Last ACK",
            TcpState::FinWait2 => "FIN wait 2",
            TcpState::TimeWait => "Time wait",
        }
    }

    /// What the state means, in plain words.
    pub fn summary(self) -> &'static str {
        match self {
            TcpState::Closed => "The connection is closed.",
            TcpState::Listen => "Waits for other programs or devices to connect.",
            TcpState::SynSent => "This Mac asked the other end to connect and waits for an answer.",
            TcpState::SynReceived => {
                "The other end asked to connect, and this Mac answered. It waits for the last step."
            }
            TcpState::Established => "Connected: both ends can send data.",
            TcpState::CloseWait => {
                "The other end closed its side. The Process on this Mac has not closed its side \
                 yet."
            }
            TcpState::FinWait1 => "This Mac closed its side and waits for the other end to agree.",
            TcpState::Closing => "Both ends close at the same time.",
            TcpState::LastAck => "Both ends closed. This Mac waits for the last answer.",
            TcpState::FinWait2 => "This Mac closed its side and waits for the other end to close.",
            TcpState::TimeWait => {
                "Closed. macOS keeps the port for a short time, so late data cannot reach a new \
                 connection."
            }
        }
    }
}

/// Who can reach a Listening Port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Exposure {
    /// Other devices can connect to it.
    OpenToNetwork,
    /// Only Processes on this Mac can connect to it.
    ThisMacOnly,
}

impl Exposure {
    /// Who can reach a Listening Port that listens on `address`: only this
    /// Mac when it is a loopback address, which never leaves the Mac. Every
    /// other address, the unspecified one (every address) included, is open
    /// to the network.
    fn of(address: IpAddr) -> Self {
        if address.to_canonical().is_loopback() {
            Exposure::ThisMacOnly
        } else {
            Exposure::OpenToNetwork
        }
    }

    /// "Open to network" or "This Mac only".
    pub fn name(self) -> &'static str {
        match self {
            Exposure::OpenToNetwork => "Open to network",
            Exposure::ThisMacOnly => "This Mac only",
        }
    }

    /// What it means, in plain words.
    pub fn summary(self) -> &'static str {
        match self {
            Exposure::OpenToNetwork => {
                "Other devices on your network, and maybe the internet, can connect to this port."
            }
            Exposure::ThisMacOnly => {
                "Only Apps and Processes on this Mac can connect to this port. It listens on a \
                 loopback address, which never leaves the Mac."
            }
        }
    }
}

/// The Process that holds a socket, and its App.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    /// The PID the kernel names as the holder.
    pub pid: u32,
    /// The Process with that PID and the socket's PID version in the same
    /// Sample, or `None` when no Process has both: it ended since, another
    /// Process got its PID, or macOS gave no PID version.
    pub process: Option<Process>,
    /// The App of the Process, or `None` when it belongs to no App.
    pub app: Option<App>,
}

impl Owner {
    /// Whether the owner is launchd, which holds ports for the services it
    /// starts on demand.
    pub fn is_launchd(&self) -> bool {
        self.pid == LAUNCHD_PID
    }

    /// Whether the owner's Process is known to be a System Process. An
    /// owner that ended, or whose label is unavailable, is not, so nothing
    /// hides on a guess.
    fn is_known_system_process(&self) -> bool {
        self.process.as_ref().is_some_and(is_known_system_process)
    }

    /// Whether `other` is the same Process (PID and PID version). An owner
    /// with no Process is never the same as another.
    fn is_same(&self, other: &Owner) -> bool {
        match (&self.process, &other.process) {
            (Some(process), Some(other)) => process.is_same_process(other),
            _ => false,
        }
    }
}

/// A port on this Mac where a Process waits for incoming connections.
#[derive(Debug, Clone, PartialEq)]
pub struct ListeningPort {
    /// The socket's id, the same in every Sample while it stays open.
    pub id: SocketId,
    pub port: u16,
    pub protocol: Protocol,
    /// The address on this Mac it listens on. The unspecified address
    /// (0.0.0.0 or ::) stands for every address of the Mac.
    pub address: IpAddr,
    pub exposure: Exposure,
    pub owner: Owner,
    /// When launchd is the owner, every service whose launchd definition
    /// asks for this port, each definition once. Usually one; with more,
    /// ChiBeChi cannot tell which service it is.
    pub launchd_services: Vec<LaunchdService>,
}

impl ListeningPort {
    /// The state the user reads: "Listening".
    pub fn state(&self) -> &'static str {
        TcpState::Listen.name()
    }

    /// The one service launchd holds the port for, or `None` when no
    /// definition asks for it, or definitions of more than one service do.
    pub fn launchd_service(&self) -> Option<&LaunchdService> {
        match &self.launchd_services[..] {
            [service] => Some(service),
            _ => None,
        }
    }

    /// Who holds the port when launchd holds it for a service: "launchd,
    /// for File Sharing (port 445)", or "launchd, for one of: A, B (port
    /// 445)" when more than one definition asks for it. `None` when no
    /// definition does.
    pub fn launchd_owner_text(&self) -> Option<String> {
        launchd::owner_text(&self.launchd_services)
    }

    /// What the user can do instead of a Process Action when launchd holds
    /// the port for a service, or `None` when no definition asks for it.
    pub fn launchd_next_step(&self) -> Option<LaunchdNextStep> {
        launchd::next_step(&self.launchd_services)
    }

    /// Whether the Listening Port matches what the user typed in the search
    /// box: the search is its port number, or its owner's Process or App
    /// name, or the name of a service launchd holds it for, contains it
    /// (ignoring case). An empty search matches every one.
    pub fn matches(&self, search: &str) -> bool {
        let services = self.launchd_services.iter().map(LaunchdService::name);
        Search::new(search).matches(&[self.port], &self.owner, services)
    }

    /// Whether "Hide System Processes" hides it. launchd is a System
    /// Process, but a port it holds for another App's service (a common way
    /// for unwanted software to stay running) must stay shown, and the
    /// service match is only a guess. So a port launchd holds hides only
    /// when it is open to this Mac only, every definition was read
    /// (`definitions_complete`), and only a definition that ships with macOS
    /// asks for it.
    fn is_hidden_with_system_processes(&self, definitions_complete: bool) -> bool {
        if self.owner.is_launchd() {
            definitions_complete
                && self.exposure == Exposure::ThisMacOnly
                && launchd::only_macos_asks(&self.launchd_services)
        } else {
            self.owner.is_known_system_process()
        }
    }

    /// Whether `other`, maybe from another Sample, is this very Listening
    /// Port: see [`Connection::is_same`].
    pub fn is_same(&self, other: &ListeningPort) -> bool {
        self.id == other.id
            && self.protocol == other.protocol
            && self.port == other.port
            && self.owner.is_same(&other.owner)
    }
}

/// One open network link between a local port of a Process and a remote
/// address.
#[derive(Debug, Clone, PartialEq)]
pub struct Connection {
    /// The socket's id, the same in every Sample while it stays open.
    pub id: SocketId,
    pub local_port: u16,
    pub protocol: Protocol,
    /// The address and port at the other end.
    pub remote: SocketAddr,
    /// The host name of the remote address, when the user turned host-name
    /// lookup on and the Platform has found it by now.
    pub remote_host_name: Option<String>,
    /// How many bytes came in since it opened.
    pub bytes_in: Value<f64>,
    /// How many bytes went out since it opened.
    pub bytes_out: Value<f64>,
    /// When it opened.
    pub open_since: Value<Timestamp>,
    pub owner: Owner,
}

impl Connection {
    /// The state the user reads: the TCP state, such as "Established", or
    /// "Connected" for UDP.
    pub fn state(&self) -> &'static str {
        match self.protocol {
            Protocol::Tcp(state) => state.name(),
            Protocol::Udp => "Connected",
        }
    }

    /// Whether the Connection matches what the user typed in the search
    /// box: the search is its local or remote port number, or its owner's
    /// Process or App name contains it (ignoring case). An empty search
    /// matches every one.
    pub fn matches(&self, search: &str) -> bool {
        Search::new(search).matches(&[self.local_port, self.remote.port()], &self.owner, [])
    }

    /// Whether "Hide System Processes" hides it: when a System Process
    /// holds it, except launchd, which can hold sockets for another App's
    /// service.
    fn is_hidden_with_system_processes(&self) -> bool {
        !self.owner.is_launchd() && self.owner.is_known_system_process()
    }

    /// The host name as a table cell shows it, after the address and in an
    /// element of its own. Whoever controls an address picks its name, so
    /// it loses control and direction characters, and a long one is cut
    /// from the left, keeping the domain at its end: "…attacker.example".
    pub fn remote_host_name_text(&self) -> Option<String> {
        self.clean_remote_host_name()
            .map(|name| shorten_from_left(&name))
    }

    /// The address and port, then the whole cleaned host name when there is
    /// one, such as "8.8.8.8:443 (dns.google)": the tooltip of the cell and
    /// what a screen reader reads.
    pub fn remote_full_text(&self) -> String {
        match self.clean_remote_host_name() {
            Some(name) => format!("{} ({name})", self.remote),
            None => self.remote.to_string(),
        }
    }

    /// The host name without control or direction characters, or `None`
    /// when none is left.
    fn clean_remote_host_name(&self) -> Option<String> {
        let name: String = self
            .remote_host_name
            .as_deref()?
            .chars()
            .filter(|&char| !is_hidden_char(char))
            .collect();
        (!name.is_empty()).then_some(name)
    }

    /// Whether `other`, maybe from another Sample, is this very Connection:
    /// the same socket id, protocol and local port, held by the same Process
    /// (PID and PID version). A row keeps its selection only then, so a
    /// Process Action from it never reaches the owner of another socket.
    /// The TCP state may differ: a Connection changes state as it closes.
    pub fn is_same(&self, other: &Connection) -> bool {
        self.id == other.id
            && self.protocol.name() == other.protocol.name()
            && self.local_port == other.local_port
            && self.owner.is_same(&other.owner)
    }
}

/// The Listening Ports and Connections of one Sample.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ports {
    /// Every Listening Port, by port number.
    pub listening_ports: Vec<ListeningPort>,
    /// Every Connection, grouped by owner.
    pub connections: Vec<Connection>,
    /// Why the lists leave out the ports of Protected Processes, or `None`
    /// when they hold them from the Helper's socket list. The reasons are
    /// those of [`SampleReader::helper_sockets`](crate::SampleReader::helper_sockets).
    pub protected_ports_hidden: Option<Unavailable>,
    /// Whether the Helper cut its socket list short, so ports of Protected
    /// Processes may be missing.
    pub cut_short: bool,
    /// Whether launchd's service definitions may miss a port: the Platform
    /// skipped a definition it could not read, or a newer read has not
    /// ended yet.
    launchd_definitions_incomplete: bool,
}

impl Ports {
    /// The Listening Ports and Connections of `sockets`, each with the
    /// owner it has among `processes`. A Listening Port of launchd gets
    /// every service of `definitions` on its port and protocol, and a
    /// Connection the name its remote address has in `host_names`.
    /// `definitions_current` is false while a newer read of the definitions
    /// runs.
    pub(crate) fn of(
        sockets: &[Socket],
        processes: &[Process],
        definitions: &LaunchdDefinitions,
        definitions_current: bool,
        host_names: &HashMap<IpAddr, String>,
    ) -> Self {
        let apps = apps(processes);
        let app_by_pid: HashMap<u32, &App> = apps
            .iter()
            .flat_map(|app| app.processes.iter().map(move |process| (process.pid, app)))
            .collect();
        // PIDs are unique within one Sample.
        let process_by_pid: HashMap<u32, &Process> = processes
            .iter()
            .map(|process| (process.pid, process))
            .collect();
        let owner = |socket: &Socket| {
            let process = process_by_pid
                .get(&socket.owner_pid)
                .filter(|process| socket.is_held_by(process));
            Owner {
                pid: socket.owner_pid,
                process: process.map(|&process| process.clone()),
                app: process
                    .and_then(|_| app_by_pid.get(&socket.owner_pid))
                    .map(|&app| app.clone()),
            }
        };

        let launchd_services = |socket: &Socket| {
            let port = socket.local.port();
            launchd::distinct(
                definitions
                    .services
                    .iter()
                    .filter(|service| service.port == port && service.protocol == socket.protocol)
                    .cloned(),
            )
        };

        let mut ports = Ports {
            launchd_definitions_incomplete: !(definitions_current && definitions.is_complete()),
            ..Ports::default()
        };
        for socket in sockets {
            match socket.kind() {
                Some(Kind::Listening) => {
                    let owner = owner(socket);
                    ports.listening_ports.push(ListeningPort {
                        id: socket.id,
                        port: socket.local.port(),
                        protocol: socket.protocol,
                        address: socket.local.ip(),
                        exposure: Exposure::of(socket.local.ip()),
                        launchd_services: if owner.is_launchd() {
                            launchd_services(socket)
                        } else {
                            Vec::new()
                        },
                        owner,
                    });
                }
                Some(Kind::Connection(remote)) => ports.connections.push(Connection {
                    id: socket.id,
                    local_port: socket.local.port(),
                    protocol: socket.protocol,
                    remote,
                    remote_host_name: host_names.get(&remote.ip()).cloned(),
                    bytes_in: socket.bytes_in.clone(),
                    bytes_out: socket.bytes_out.clone(),
                    open_since: socket.opened_at.clone(),
                    owner: owner(socket),
                }),
                None => {}
            }
        }
        // Each order is the same from Sample to Sample, so rows stay put.
        ports.listening_ports.sort_by(|a, b| {
            (a.port, a.protocol.name(), a.address, a.id).cmp(&(
                b.port,
                b.protocol.name(),
                b.address,
                b.id,
            ))
        });
        ports.connections.sort_by_cached_key(|connection| {
            (
                owner_name(&connection.owner).to_lowercase(),
                connection.owner.pid,
                connection.remote,
                connection.local_port,
                connection.id,
            )
        });
        ports
    }

    /// The Listening Ports and Connections that exactly `process` holds:
    /// the same PID and PID version, so the sockets of a later Process that
    /// got its PID are never among them.
    pub(crate) fn held_by(self, process: &Process) -> Self {
        let held = |owner: &Owner| {
            owner
                .process
                .as_ref()
                .is_some_and(|owner| owner.is_same_process(process))
        };
        Ports {
            listening_ports: self
                .listening_ports
                .into_iter()
                .filter(|port| held(&port.owner))
                .collect(),
            connections: self
                .connections
                .into_iter()
                .filter(|connection| held(&connection.owner))
                .collect(),
            ..self
        }
    }

    /// The Listening Ports that match `search` (see
    /// [`ListeningPort::matches`]), less those of System Processes while
    /// `hide_system_processes` is on, and what that hides.
    pub fn listening_port_rows(
        &self,
        search: &str,
        hide_system_processes: bool,
    ) -> PortRows<'_, ListeningPort> {
        PortRows::of(
            self.listening_ports
                .iter()
                .filter(|port| port.matches(search)),
            |port| port.is_hidden_with_system_processes(!self.launchd_definitions_incomplete),
            |port| port.exposure == Exposure::OpenToNetwork,
            hide_system_processes,
        )
    }

    /// The Connections that match `search` (see [`Connection::matches`]),
    /// less those of System Processes while `hide_system_processes` is on,
    /// and what that hides.
    pub fn connection_rows(
        &self,
        search: &str,
        hide_system_processes: bool,
    ) -> PortRows<'_, Connection> {
        PortRows::of(
            self.connections
                .iter()
                .filter(|connection| connection.matches(search)),
            Connection::is_hidden_with_system_processes,
            |_| false,
            hide_system_processes,
        )
    }
}

/// The rows of one list of the Ports page, and what "Hide System
/// Processes" hides from it.
#[derive(Debug, Clone, PartialEq)]
pub struct PortRows<'a, T> {
    /// The rows that stay shown, in the order of [`Ports`].
    pub shown: Vec<&'a T>,
    pub hidden: HiddenPorts,
}

/// What "Hide System Processes" hides from a list of the Ports page, so
/// nothing disappears without notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HiddenPorts {
    /// How many rows it hides.
    pub count: usize,
    /// How many of them are Listening Ports open to the network.
    pub open_to_network: usize,
}

impl<'a, T> PortRows<'a, T> {
    fn of(
        rows: impl Iterator<Item = &'a T>,
        is_system_process_port: impl Fn(&T) -> bool,
        open_to_network: impl Fn(&T) -> bool,
        hide_system_processes: bool,
    ) -> Self {
        let mut port_rows = PortRows {
            shown: Vec::new(),
            hidden: HiddenPorts::default(),
        };
        for row in rows {
            if hide_system_processes && is_system_process_port(row) {
                port_rows.hidden.count += 1;
                port_rows.hidden.open_to_network += usize::from(open_to_network(row));
            } else {
                port_rows.shown.push(row);
            }
        }
        port_rows
    }
}

/// A list of the Ports page, in the order the page shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PortList {
    ListeningPorts,
    Connections,
}

/// The list a socket with this protocol, local address and remote end goes
/// to: Listening Ports (TCP Listen, or UDP with no remote end), Connections
/// (any other socket with a remote end), or neither (`None`): a socket with
/// no port yet, or a TCP socket that neither listens nor connects.
pub fn port_list(
    protocol: Protocol,
    local: SocketAddr,
    remote: Option<SocketAddr>,
) -> Option<PortList> {
    if local.port() == 0 {
        return None;
    }
    match (protocol, remote) {
        (Protocol::Tcp(TcpState::Listen), _) | (Protocol::Udp, None) => {
            Some(PortList::ListeningPorts)
        }
        (_, Some(_)) => Some(PortList::Connections),
        (Protocol::Tcp(_), None) => None,
    }
}

/// What the Ports queries make of a socket.
enum Kind {
    Listening,
    Connection(SocketAddr),
}

impl Socket {
    /// A Listening Port, a Connection, or neither (see [`port_list`]).
    fn kind(&self) -> Option<Kind> {
        match port_list(self.protocol, self.local, self.remote)? {
            PortList::ListeningPorts => Some(Kind::Listening),
            PortList::Connections => self.remote.map(Kind::Connection),
        }
    }

    /// Whether exactly `process` holds the socket: the same PID and PID
    /// version, as [`Process::is_same_process`] asks. Without a PID version
    /// ChiBeChi cannot be sure, so the answer is no.
    fn is_held_by(&self, process: &Process) -> bool {
        self.owner_pid_version.is_some_and(|pid_version| {
            ActionTarget::of(process)
                == Some(ActionTarget {
                    pid: self.owner_pid,
                    pid_version,
                })
        })
    }
}

/// The most characters of a host name a table cell shows.
const MAX_HOST_NAME_CHARS: usize = 32;

/// `name` cut to [`MAX_HOST_NAME_CHARS`] from the left, so its end, the
/// part a domain owner cannot fake, stays: "…ample.com".
fn shorten_from_left(name: &str) -> String {
    let count = name.chars().count();
    if count <= MAX_HOST_NAME_CHARS {
        return name.to_owned();
    }
    let kept: String = name
        .chars()
        .skip(count - (MAX_HOST_NAME_CHARS - 1))
        .collect();
    format!("…{kept}")
}

/// Whether `char` is a control character, or an invisible one that can
/// change the direction or look of the text around it.
fn is_hidden_char(char: char) -> bool {
    char.is_control()
        || matches!(
            char,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

/// Adds to `own`, the socket list the Platform read itself, the sockets of
/// Protected Processes from `helper`, the Helper's list of every user's
/// sockets. The sockets of each PID come from one list only: the PID of a
/// Protected Process from the Helper's, every other PID (own, ended, or
/// with an unknown label) from the Platform's own. So no socket comes
/// twice, though the two lists number their sockets apart. This picks a
/// list, not an owner: [`Ports::of`] still checks the PID version, so a
/// socket of a later Process that got the PID has no owner.
pub(crate) fn add_helper_sockets(
    own: &mut Vec<Socket>,
    helper: Vec<Socket>,
    processes: &[Process],
) {
    let protected: HashSet<u32> = processes
        .iter()
        .filter(|process| process.is_protected())
        .map(|process| process.pid)
        .collect();
    own.retain(|socket| !protected.contains(&socket.owner_pid));
    own.extend(
        helper
            .into_iter()
            .filter(|socket| protected.contains(&socket.owner_pid)),
    );
}

/// Each Listening Port launchd holds among `sockets`, by its socket id,
/// protocol and full local address, so a new socket on a port launchd
/// already listens on counts as new too.
pub(crate) fn launchd_listening_sockets(
    sockets: &[Socket],
) -> impl Iterator<Item = (SocketId, Protocol, SocketAddr)> + '_ {
    sockets
        .iter()
        .filter(|socket| socket.owner_pid == LAUNCHD_PID)
        .filter(|socket| matches!(socket.kind(), Some(Kind::Listening)))
        .map(|socket| (socket.id, socket.protocol, socket.local))
}

/// The remote address of each Connection among `sockets`: the addresses
/// whose host names the Ports page can show.
pub(crate) fn remote_addresses(sockets: &[Socket]) -> impl Iterator<Item = IpAddr> + '_ {
    sockets.iter().filter_map(|socket| match socket.kind() {
        Some(Kind::Connection(remote)) => Some(remote.ip()),
        _ => None,
    })
}

/// The name the owner sorts by: its App's, else its Process's.
fn owner_name(owner: &Owner) -> &str {
    match (&owner.app, &owner.process) {
        (Some(app), _) => &app.name,
        (None, Some(process)) => &process.name,
        (None, None) => "",
    }
}

/// What the user typed in the Ports search box.
struct Search {
    text: String,
    port: Option<u16>,
}

impl Search {
    fn new(search: &str) -> Self {
        let search = search.trim();
        Self {
            text: search.to_lowercase(),
            port: search.parse().ok(),
        }
    }

    /// Whether the search is one of `ports`, or the owner's Process or App
    /// name, or one of the `services` names, contains it.
    fn matches<'a>(
        &self,
        ports: &[u16],
        owner: &Owner,
        services: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        let contains = |name: &str| name.to_lowercase().contains(&self.text);
        self.text.is_empty()
            || self.port.is_some_and(|port| ports.contains(&port))
            || owner.process.as_ref().is_some_and(|p| contains(&p.name))
            || owner.app.as_ref().is_some_and(|app| contains(&app.name))
            || services.into_iter().any(contains)
    }
}
