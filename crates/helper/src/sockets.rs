//! Reads the socket list from the network statistics kernel control
//! (`com.apple.network.statistics`), where `nettop` and `netstat -anv` read
//! too: every TCP and UDP socket over IPv4 and IPv6, with the PID that holds
//! it, its bytes in and out, and when it opened. The app reads the sockets
//! of the user's own Processes with it, and the Helper, as root, those of
//! every user.
//!
//! macOS 27.3 shows an app that is not part of macOS only the sockets of its
//! own user here, and only its own sockets in the `pcblist` sysctls (even
//! `netstat` and `sysctl` see no more when the app starts them). The sockets
//! of other users need the Helper.
//!
//! macOS ships no header for the control: the messages and layouts below
//! come from XNU's `bsd/net/ntstat.h` and were checked on macOS 27.3. A
//! client asks once for every source of each provider. The kernel then
//! follows each socket as a source with an id that stays the same while the
//! socket is open, and answers each update request with one message per
//! source.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use chibechi_core::{PortList, Protocol, TcpState, Unavailable, port_list};
use serde::{Deserialize, Serialize};

use crate::libproc::{self, ProcessIdentity};

const CONTROL_NAME: &[u8] = b"com.apple.network.statistics";

/// Message types.
const SUCCESS: u32 = 0;
const ERROR: u32 = 1;
const ADD_ALL_SOURCES: u32 = 1002;
const GET_UPDATE: u32 = 1007;
const SOURCE_UPDATE: u32 = 10006;

/// The header flag that says more messages answer the request.
const CONTINUATION: u16 = 1 << 1;
/// The source id that stands for every source.
const ALL_SOURCES: u64 = u64::MAX;
/// No message when a source is added, and none when a source closes that
/// no update asked about.
const QUIET: u64 = 0x0010_0000 | 0x1000_0000;

const TCP_KERNEL: u32 = 2;
const TCP_USERLAND: u32 = 3;
const UDP_KERNEL: u32 = 4;
const UDP_USERLAND: u32 = 5;
/// TCP and UDP sockets of the kernel, and TCP and UDP flows of the network
/// stack that runs inside apps.
const PROVIDERS: [u32; 4] = [TCP_KERNEL, TCP_USERLAND, UDP_KERNEL, UDP_USERLAND];

/// `nstat_msg_hdr`: context (u64), type (u32), length (u16), flags (u16).
const HEADER_LEN: usize = 16;
/// In a source update: the source id, the counts, the provider, and then
/// the provider's descriptor.
const UPDATE_SOURCE_ID: usize = 16;
const UPDATE_BYTES_IN: usize = 40;
const UPDATE_BYTES_OUT: usize = 56;
/// The bytes over a cellular, Wi-Fi and wired network, which leave out data
/// that stays inside this Mac (loopback). The two counts above include it.
const UPDATE_NETWORK_BYTES_IN: [usize; 3] = [64, 80, 96];
const UPDATE_NETWORK_BYTES_OUT: [usize; 3] = [72, 88, 104];
const UPDATE_PROVIDER: usize = 144;
const UPDATE_DESCRIPTOR: usize = 152;
/// In each descriptor: the unique id (`upid`) of the Process that used the
/// socket last, the one its PID names.
const UNIQUE_ID: usize = 0;
/// In each descriptor: when the source opened and when the kernel wrote the
/// descriptor, in Mach ticks of `mach_continuous_time`.
const START_TIMESTAMP: usize = 16;
const TIMESTAMP: usize = 24;

/// Fields of `nstat_tcp_descriptor` and `nstat_udp_descriptor`.
struct Layout {
    local: usize,
    remote: usize,
    pid: usize,
    /// The TCP state, for TCP only.
    state: Option<usize>,
}

const TCP: Layout = Layout {
    local: 124,
    remote: 152,
    pid: 116,
    state: Some(76),
};
const UDP: Layout = Layout {
    local: 56,
    remote: 84,
    pid: 128,
    state: None,
};

/// A socket as one source update gives it, as raw values: the app makes a
/// core `Socket` of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Found {
    /// The source id its connection gave it, or, from [`read_sockets`], a
    /// number from what stays the same while the socket is open.
    pub id: u64,
    pub protocol: Protocol,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub pid: u32,
    /// The PID version of the Process that has `pid` right after the read,
    /// only when it is the very Process the kernel recorded for the socket
    /// (the same unique id). `None` when it is not, as when the PID went to
    /// a new Process, or when macOS did not say. The app gives the socket
    /// an owner only by PID and PID version (ADR 0004).
    pub pid_version: Option<u32>,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// When the socket opened, in ticks of `mach_continuous_time`, if the
    /// kernel says.
    pub start_ticks: Option<u64>,
    /// How long ago the socket opened, in Mach ticks, if the kernel knows.
    pub age_ticks: Option<u64>,
}

/// One source update.
pub(crate) struct Update {
    pub(crate) found: Found,
    /// The unique id of the Process the kernel recorded for the socket.
    unique_id: u64,
    /// The bytes the socket received and sent over the network since it
    /// opened, loopback left out.
    pub(crate) network_in: u64,
    pub(crate) network_out: u64,
}

impl Found {
    /// A number for the socket that every connection to the network
    /// statistics gives it the same: from its protocol, addresses, PID and
    /// open time, which stay the same while it is open. Each connection
    /// numbers its sources from 1 again, so a source id never could.
    pub(crate) fn lasting_id(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        (
            self.protocol.name(),
            self.local,
            self.remote,
            self.pid,
            self.start_ticks,
        )
            .hash(&mut hasher);
        hasher.finish()
    }

    /// The list of the Ports page the socket goes to, if any.
    pub fn port_list(&self) -> Option<PortList> {
        port_list(self.protocol, self.local, self.remote)
    }
}

/// Every socket the network statistics show this program, read over a
/// connection that closes again at once, so nothing is kept between two
/// reads and the kernel follows no socket after it. Each socket's id is
/// [`Found::lasting_id`], so it is the same in every read while the socket
/// is open. As root (the Helper) it is every user's sockets; as a user,
/// only that user's.
pub fn read_sockets() -> Result<Vec<Found>, Unavailable> {
    let mut sockets = NetworkStatistics::connect()?.sockets()?;
    for socket in &mut sockets {
        socket.id = socket.lasting_id();
    }
    Ok(sockets)
}

/// A connection to the network statistics. While it stays open, the
/// kernel keeps following each socket, and each socket keeps its source
/// id.
pub struct NetworkStatistics {
    socket: OwnedFd,
    buffer: Vec<u8>,
    /// The context of the last request. The kernel puts it in its answer.
    context: u64,
}

impl NetworkStatistics {
    /// Connects to the network statistics and asks for every TCP and UDP
    /// source.
    pub fn connect() -> Result<Self, Unavailable> {
        // SAFETY: no pointers; the result is checked.
        let fd = unsafe { libc::socket(libc::PF_SYSTEM, libc::SOCK_DGRAM, libc::SYSPROTO_CONTROL) };
        if fd < 0 {
            return Err(os_error("socket"));
        }
        // SAFETY: `fd` is a new descriptor that nothing else owns.
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };

        let mut info = libc::ctl_info {
            ctl_id: 0,
            ctl_name: [0; 96],
        };
        for (to, &from) in info.ctl_name.iter_mut().zip(CONTROL_NAME) {
            *to = from as libc::c_char;
        }
        // SAFETY: `info` is a valid `ctl_info` with a NUL-terminated name.
        if unsafe { libc::ioctl(fd, libc::CTLIOCGINFO, &mut info) } != 0 {
            return Err(os_error("ioctl CTLIOCGINFO"));
        }
        let address = libc::sockaddr_ctl {
            sc_len: mem::size_of::<libc::sockaddr_ctl>() as u8,
            sc_family: libc::AF_SYSTEM as u8,
            ss_sysaddr: libc::AF_SYS_CONTROL as u16,
            sc_id: info.ctl_id,
            sc_unit: 0,
            sc_reserved: [0; 5],
        };
        // SAFETY: `address` is a valid `sockaddr_ctl` of the given length.
        let result = unsafe {
            libc::connect(
                fd,
                (&raw const address).cast(),
                mem::size_of::<libc::sockaddr_ctl>() as libc::socklen_t,
            )
        };
        if result != 0 {
            return Err(os_error("connect to the network statistics"));
        }
        // Room for every answer to one update request, and a time limit so
        // a lost answer cannot stop sampling.
        let buffer_size: libc::c_int = 1 << 20;
        set_option(&socket, libc::SO_RCVBUF, &buffer_size)?;
        let timeout = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        set_option(&socket, libc::SO_RCVTIMEO, &timeout)?;

        let mut client = Self {
            socket,
            // One datagram holds at most 4096 bytes of messages.
            buffer: vec![0; 64 * 1024],
            context: 0,
        };
        for provider in PROVIDERS {
            let mut request = client.header(ADD_ALL_SOURCES, 56, 0);
            request.extend_from_slice(&QUIET.to_ne_bytes());
            request.extend_from_slice(&0u64.to_ne_bytes()); // events
            request.extend_from_slice(&provider.to_ne_bytes());
            request.extend_from_slice(&0i32.to_ne_bytes()); // target PID
            request.extend_from_slice(&[0; 16]); // target UUID
            client.request(&request, |_| Ok(()))?;
        }
        Ok(client)
    }

    /// Every socket the network statistics follow, each with its source id
    /// and the PID version of its Process (see [`Found::pid_version`]).
    pub fn sockets(&mut self) -> Result<Vec<Found>, Unavailable> {
        let updates = self.updates()?;
        Ok(updates.into_iter().map(|update| update.found).collect())
    }

    /// The newest update of every socket the network statistics follow, each
    /// with the PID version of its Process.
    pub(crate) fn updates(&mut self) -> Result<Vec<Update>, Unavailable> {
        let mut updates = Vec::new();
        let mut request = self.header(GET_UPDATE, 24, CONTINUATION);
        request.extend_from_slice(&ALL_SOURCES.to_ne_bytes());
        // The kernel answers in parts; each repeat of the request with the
        // same context asks for the next part.
        while self.request(&request, |message| {
            if field::<u32>(message, 8) == Some(SOURCE_UPDATE) {
                updates.extend(socket(message)?);
            }
            Ok(())
        })? {}
        // One read per PID: many sockets share one.
        let mut holders = HashMap::new();
        for Update {
            found, unique_id, ..
        } in &mut updates
        {
            let holder = holders
                .entry(found.pid)
                .or_insert_with(|| libproc::process_identity(found.pid).ok());
            found.pid_version = owner_pid_version(*unique_id, holder.as_ref());
        }
        Ok(updates)
    }

    /// The header of a new request of `kind` that is `len` bytes long.
    fn header(&mut self, kind: u32, len: u16, flags: u16) -> Vec<u8> {
        self.context += 1;
        let mut header = Vec::with_capacity(usize::from(len));
        header.extend_from_slice(&self.context.to_ne_bytes());
        header.extend_from_slice(&kind.to_ne_bytes());
        header.extend_from_slice(&len.to_ne_bytes());
        header.extend_from_slice(&flags.to_ne_bytes());
        header
    }

    /// Sends `request` and gives each message before its answer to
    /// `on_message`. Returns whether more parts of the answer follow.
    fn request(
        &mut self,
        request: &[u8],
        mut on_message: impl FnMut(&[u8]) -> Result<(), Unavailable>,
    ) -> Result<bool, Unavailable> {
        let fd = self.socket.as_raw_fd();
        // SAFETY: `request` is valid for reads of its length.
        let sent = unsafe { libc::send(fd, request.as_ptr().cast(), request.len(), 0) };
        if sent != request.len() as isize {
            return Err(os_error("send to the network statistics"));
        }
        loop {
            // SAFETY: `buffer` is valid for writes of its length.
            let received =
                unsafe { libc::recv(fd, self.buffer.as_mut_ptr().cast(), self.buffer.len(), 0) };
            if received < 0 {
                return Err(os_error("recv from the network statistics"));
            }
            // One datagram can hold many messages, each with its length.
            let mut messages = &self.buffer[..received as usize];
            while !messages.is_empty() {
                let len = field::<u16>(messages, 12)
                    .map(usize::from)
                    .filter(|&len| (HEADER_LEN..=messages.len()).contains(&len))
                    .ok_or_else(layout_error)?;
                let (message, rest) = messages.split_at(len);
                messages = rest;
                let is_answer = field::<u64>(message, 0) == Some(self.context);
                match field::<u32>(message, 8) {
                    Some(SUCCESS) if is_answer => {
                        let flags = field::<u16>(message, 14).unwrap_or(0);
                        return Ok(flags & CONTINUATION != 0);
                    }
                    Some(ERROR) if is_answer => {
                        let error = field::<u32>(message, HEADER_LEN).unwrap_or(0);
                        return Err(Unavailable::MacOsError(format!(
                            "the network statistics refused a request: {}",
                            std::io::Error::from_raw_os_error(error as i32)
                        )));
                    }
                    _ => on_message(message)?,
                }
            }
        }
    }
}

fn set_option<T>(socket: &OwnedFd, option: libc::c_int, value: &T) -> Result<(), Unavailable> {
    // SAFETY: `value` is valid for reads of its size.
    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            option,
            (value as *const T).cast(),
            mem::size_of::<T>() as libc::socklen_t,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(os_error("setsockopt"))
    }
}

/// The PID version of `holder`, the Process that has a socket's PID now,
/// when it is the Process the kernel recorded for the socket with
/// `unique_id`. Else `None`: the PID went to another Process since, or
/// macOS did not say, so the socket gets no owner rather than the wrong one.
fn owner_pid_version(unique_id: u64, holder: Option<&ProcessIdentity>) -> Option<u32> {
    holder
        .filter(|holder| unique_id != 0 && holder.unique_id == unique_id)
        .map(|holder| holder.pid_version)
}

/// What a source update says, or `None` when its socket has no local address.
fn socket(update: &[u8]) -> Result<Option<Update>, Unavailable> {
    let layout = match field::<u32>(update, UPDATE_PROVIDER) {
        Some(TCP_KERNEL | TCP_USERLAND) => &TCP,
        Some(UDP_KERNEL | UDP_USERLAND) => &UDP,
        _ => return Ok(None),
    };
    let descriptor = update.get(UPDATE_DESCRIPTOR..).ok_or_else(layout_error)?;
    let protocol = match layout.state {
        Some(offset) => Protocol::Tcp(
            field::<u32>(descriptor, offset)
                .and_then(tcp_state)
                .ok_or_else(layout_error)?,
        ),
        None => Protocol::Udp,
    };
    let Some(local) = socket_address(descriptor, layout.local)? else {
        return Ok(None);
    };
    let start = field::<u64>(descriptor, START_TIMESTAMP).ok_or_else(layout_error)?;
    let start_ticks = (start != 0).then_some(start);
    let now = field::<u64>(descriptor, TIMESTAMP).ok_or_else(layout_error)?;
    let unique_id = field::<u64>(descriptor, UNIQUE_ID).ok_or_else(layout_error)?;
    let found = Found {
        id: field(update, UPDATE_SOURCE_ID).ok_or_else(layout_error)?,
        protocol,
        local,
        remote: socket_address(descriptor, layout.remote)?
            .filter(|remote| remote.port() != 0 || !remote.ip().is_unspecified()),
        pid: field(descriptor, layout.pid).ok_or_else(layout_error)?,
        // `NetworkStatistics::updates` sets it from `unique_id`.
        pid_version: None,
        bytes_in: field(update, UPDATE_BYTES_IN).ok_or_else(layout_error)?,
        bytes_out: field(update, UPDATE_BYTES_OUT).ok_or_else(layout_error)?,
        start_ticks,
        age_ticks: start_ticks.and_then(|start| now.checked_sub(start)),
    };
    Ok(Some(Update {
        found,
        unique_id,
        network_in: total(update, UPDATE_NETWORK_BYTES_IN)?,
        network_out: total(update, UPDATE_NETWORK_BYTES_OUT)?,
    }))
}

/// The sum of the counts at `offsets` in a source update.
fn total(update: &[u8], offsets: [usize; 3]) -> Result<u64, Unavailable> {
    offsets.iter().try_fold(0u64, |total, &offset| {
        let count = field::<u64>(update, offset).ok_or_else(layout_error)?;
        Ok(total.saturating_add(count))
    })
}

/// The `sockaddr_in` or `sockaddr_in6` at `offset`, or `None` when it is
/// empty. An IPv4 address that an IPv6 socket uses comes out as IPv4, and
/// a link-local IPv6 address loses the interface number the kernel may keep
/// inside it (bytes 2 and 3, zero on the wire).
fn socket_address(descriptor: &[u8], offset: usize) -> Result<Option<SocketAddr>, Unavailable> {
    let bytes = descriptor
        .get(offset..offset + 28)
        .ok_or_else(layout_error)?;
    let ip = match i32::from(bytes[1]) {
        0 => return Ok(None),
        libc::AF_INET => IpAddr::from(field::<[u8; 4]>(bytes, 4).ok_or_else(layout_error)?),
        libc::AF_INET6 => {
            let mut segments =
                Ipv6Addr::from(field::<[u8; 16]>(bytes, 8).ok_or_else(layout_error)?).segments();
            if segments[0] & 0xffc0 == 0xfe80 {
                segments[1] = 0;
            }
            Ipv6Addr::from(segments).to_canonical()
        }
        _ => return Err(layout_error()),
    };
    let port = field::<[u8; 2]>(bytes, 2).ok_or_else(layout_error)?;
    Ok(Some(SocketAddr::new(ip, u16::from_be_bytes(port))))
}

/// The TCP state numbered `state` (`TCPS_*` in `netinet/tcp_fsm.h`).
fn tcp_state(state: u32) -> Option<TcpState> {
    Some(match state {
        0 => TcpState::Closed,
        1 => TcpState::Listen,
        2 => TcpState::SynSent,
        3 => TcpState::SynReceived,
        4 => TcpState::Established,
        5 => TcpState::CloseWait,
        6 => TcpState::FinWait1,
        7 => TcpState::Closing,
        8 => TcpState::LastAck,
        9 => TcpState::FinWait2,
        10 => TcpState::TimeWait,
        _ => return None,
    })
}

/// A value in a buffer macOS filled, in this Mac's byte order.
trait Field: Sized {
    fn from_bytes(bytes: &[u8]) -> Option<Self>;
}

macro_rules! number_field {
    ($($number:ty),*) => {$(
        impl Field for $number {
            fn from_bytes(bytes: &[u8]) -> Option<Self> {
                Some(<$number>::from_ne_bytes(bytes.get(..size_of::<$number>())?.try_into().ok()?))
            }
        }
    )*};
}
number_field!(u16, u32, u64);

impl<const N: usize> Field for [u8; N] {
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.get(..N)?.try_into().ok()
    }
}

/// The value at `offset` in `bytes`, or `None` when `bytes` is too short.
fn field<T: Field>(bytes: &[u8], offset: usize) -> Option<T> {
    bytes.get(offset..).and_then(T::from_bytes)
}

/// The network statistics gave data laid out in a way this version of
/// ChiBeChi does not know: a macOS update changed it.
fn layout_error() -> Unavailable {
    Unavailable::MacOsError(String::from(
        "the network statistics have a layout this version of ChiBeChi does not know",
    ))
}

fn os_error(call: &str) -> Unavailable {
    Unavailable::MacOsError(format!("{call}: {}", std::io::Error::last_os_error()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOLDER: ProcessIdentity = ProcessIdentity {
        unique_id: 7_001,
        pid_version: 42,
    };

    #[test]
    fn a_socket_gets_the_pid_version_only_of_the_process_the_kernel_recorded() {
        assert_eq!(owner_pid_version(7_001, Some(&HOLDER)), Some(42));
    }

    #[test]
    fn a_socket_of_a_process_whose_pid_went_to_another_gets_no_pid_version() {
        // The kernel recorded another Process for the socket than the one
        // that has its PID now.
        assert_eq!(owner_pid_version(6_999, Some(&HOLDER)), None);
    }

    #[test]
    fn without_both_unique_ids_a_socket_gets_no_pid_version() {
        assert_eq!(owner_pid_version(0, Some(&HOLDER)), None);
        assert_eq!(owner_pid_version(7_001, None), None);
    }
}
