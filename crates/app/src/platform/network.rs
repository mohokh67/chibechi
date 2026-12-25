//! Reads the network: the traffic of each Network Interface from the
//! kernel's interface list (64-bit byte counters, readable without root),
//! and the name the user knows each interface by from SystemConfiguration.
//! The traffic of each Process comes from [`statistics`], and Wi-Fi details
//! from [`wifi`].

mod statistics;
mod wifi;

use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, c_int, c_void};
use std::io;
use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr;
use std::time::Instant;

use chibechi_core::{InterfaceKind, Network, NetworkInterface, Unavailable, Value};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::TCFType;
use core_foundation::string::{CFString, CFStringRef};

pub(super) use self::statistics::TrafficReader;
use self::wifi::WiFiReader;

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCNetworkInterfaceCopyAll() -> CFArrayRef;
    fn SCNetworkInterfaceGetBSDName(interface: *const c_void) -> CFStringRef;
    fn SCNetworkInterfaceGetInterfaceType(interface: *const c_void) -> CFStringRef;
    fn SCNetworkInterfaceGetLocalizedDisplayName(interface: *const c_void) -> CFStringRef;
    static kSCNetworkInterfaceTypeIEEE80211: CFStringRef;
    static kSCNetworkInterfaceTypeEthernet: CFStringRef;
}

/// Reads every Network Interface that is connected to a network. Between
/// Samples it keeps each interface's byte counters, to measure its speed
/// since then, and the names it already looked up.
pub(super) struct NetworkReader {
    /// The name and kind of each interface, by the name macOS gives it.
    known: HashMap<String, (String, InterfaceKind)>,
    /// When the previous Sample was read, and every interface's counters
    /// then.
    previous: Option<(Instant, HashMap<String, Counters>)>,
    wifi: WiFiReader,
}

/// The bytes an interface received and sent since it started.
#[derive(Clone, Copy)]
struct Counters {
    received: u64,
    sent: u64,
}

impl NetworkReader {
    pub(super) fn new() -> Self {
        Self {
            known: system_interfaces(),
            previous: None,
            wifi: WiFiReader::new(),
        }
    }

    pub(super) fn read(&mut self) -> Network {
        let addresses = interface_addresses();
        Network {
            interfaces: self.interfaces(&addresses),
            wifi: self.wifi.read(&addresses),
        }
    }

    /// Whether [`NetworkReader::read`] reads Wi-Fi details.
    pub(super) fn watch_wifi(&mut self, watch: bool) {
        self.wifi.watch(watch);
    }

    /// Asks macOS for Location permission, which the Wi-Fi network name
    /// needs.
    pub(super) fn request_location_permission(&mut self) {
        self.wifi.request_location_permission();
    }

    /// Every connected interface and its traffic. `addresses` are the IP
    /// addresses of every interface that is up, by interface name.
    fn interfaces(
        &mut self,
        addresses: &Result<Vec<(String, IpAddr)>, Unavailable>,
    ) -> Value<Vec<NetworkInterface>> {
        let addresses = addresses.as_ref().map_err(Unavailable::clone);
        let (addresses, counters) = match (addresses, interface_counters()) {
            (Ok(addresses), Ok(counters)) => (addresses, counters),
            (Err(reason), _) | (_, Err(reason)) => {
                self.previous = None;
                return Value::Unavailable(reason);
            }
        };
        // An interface with an address is on a network.
        let connected: HashSet<&str> = addresses.iter().map(|(id, _)| id.as_str()).collect();
        let now = Instant::now();
        let previous = self.previous.take();
        let seconds = previous
            .as_ref()
            .map(|(then, _)| now.duration_since(*then).as_secs_f64());

        let mut interfaces = Vec::new();
        for (id, counts) in &counters {
            if !connected.contains(id.as_str()) {
                continue;
            }
            let before = previous.as_ref().and_then(|(_, before)| before.get(id));
            let (name, kind) = self.name_and_kind(id);
            interfaces.push(NetworkInterface {
                id: id.clone(),
                name,
                kind,
                received_bytes: Value::Available(counts.received as f64),
                sent_bytes: Value::Available(counts.sent as f64),
                download_bytes_per_second: speed(
                    before.map(|before| before.received),
                    counts.received,
                    seconds,
                ),
                upload_bytes_per_second: speed(
                    before.map(|before| before.sent),
                    counts.sent,
                    seconds,
                ),
            });
        }
        self.previous = Some((now, counters.into_iter().collect()));
        Value::Available(interfaces)
    }

    /// The name the user knows the interface `id` by, and its kind.
    fn name_and_kind(&mut self, id: &str) -> (String, InterfaceKind) {
        if let Some(known) = self.known.get(id) {
            return known.clone();
        }
        let known = if is_vpn(id) {
            (String::from("VPN"), InterfaceKind::Vpn)
        } else {
            // Hardware added since ChiBeChi started, such as a USB Ethernet
            // adapter. An interface macOS does not list there keeps its
            // own name, so the lookup runs once per interface.
            self.known.extend(system_interfaces());
            self.known
                .get(id)
                .cloned()
                .unwrap_or_else(|| (id.to_owned(), InterfaceKind::Other))
        };
        self.known.insert(id.to_owned(), known.clone());
        known
    }
}

/// Bytes per second from the counter value `before` to `now` over `seconds`.
/// With no earlier value there is nothing to compare with yet, and neither
/// is there for a counter that went down, because its interface restarted.
fn speed(before: Option<u64>, now: u64, seconds: Option<f64>) -> Value<f64> {
    match (before, seconds) {
        (Some(before), Some(seconds)) if now >= before && seconds > 0.0 => {
            Value::Available((now - before) as f64 / seconds)
        }
        _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
    }
}

/// Whether the interface `id` is a VPN: macOS names VPN interfaces "utun"
/// (WireGuard, Tailscale and most VPN Apps), "ipsec" or "ppp", plus a
/// number.
fn is_vpn(id: &str) -> bool {
    ["utun", "ipsec", "ppp"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

/// The addresses on a network of every interface that is up, with the
/// interface's name, in the order macOS lists them: IPv4, and IPv6 other than
/// the link-local address (fe80::) every interface has. Loopback is left out.
/// So an unplugged Ethernet port, Wi-Fi that is off and the idle tunnels
/// macOS keeps for its own services have none.
fn interface_addresses() -> Result<Vec<(String, IpAddr)>, Unavailable> {
    let mut list = ptr::null_mut();
    // SAFETY: `list` is a valid place for the list, freed below.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return Err(os_error("getifaddrs"));
    }
    let mut addresses = Vec::new();
    let mut entry = list;
    while !entry.is_null() {
        // SAFETY: `entry` is a node of the list getifaddrs gave.
        let address = unsafe { &*entry };
        entry = address.ifa_next;
        let flags = address.ifa_flags as c_int;
        if flags & libc::IFF_UP == 0
            || flags & libc::IFF_LOOPBACK != 0
            || address.ifa_addr.is_null()
        {
            continue;
        }
        // SAFETY: `ifa_addr` points to a sockaddr of the family it names.
        let ip = match c_int::from(unsafe { (*address.ifa_addr).sa_family }) {
            libc::AF_INET => {
                // SAFETY: an AF_INET address is a `sockaddr_in`.
                let ip = unsafe { &*address.ifa_addr.cast::<libc::sockaddr_in>() }
                    .sin_addr
                    .s_addr;
                IpAddr::V4(Ipv4Addr::from(u32::from_be(ip)))
            }
            libc::AF_INET6 => {
                // SAFETY: an AF_INET6 address is a `sockaddr_in6`.
                let ip = unsafe { &*address.ifa_addr.cast::<libc::sockaddr_in6>() }
                    .sin6_addr
                    .s6_addr;
                let ip = Ipv6Addr::from(ip);
                if ip.is_unicast_link_local() {
                    continue;
                }
                IpAddr::V6(ip)
            }
            _ => continue,
        };
        // SAFETY: `ifa_name` is a C string in the list.
        let name = unsafe { CStr::from_ptr(address.ifa_name) };
        addresses.push((name.to_string_lossy().into_owned(), ip));
    }
    // SAFETY: `list` came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(list) };
    Ok(addresses)
}

/// The byte counters of every interface, in the order macOS lists them, from
/// the kernel's interface list (`NET_RT_IFLIST2`, the 64-bit counters that
/// `netstat -ib` shows).
fn interface_counters() -> Result<Vec<(String, Counters)>, Unavailable> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let mut length = 0;
    // SAFETY: a null buffer asks only for the size of the list.
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            ptr::null_mut(),
            &mut length,
            ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return Err(os_error("sysctl NET_RT_IFLIST2"));
    }
    // Leave room for an interface that appears before the second call.
    length += 4096;
    let mut buffer = vec![0_u8; length];
    // SAFETY: `buffer` has `length` writable bytes.
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buffer.as_mut_ptr().cast(),
            &mut length,
            ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return Err(os_error("sysctl NET_RT_IFLIST2"));
    }
    buffer.truncate(length);

    // The list is a run of messages, each starting with its length (u16),
    // version and type. An interface's message is followed by messages for
    // each of its addresses, which are skipped.
    let mut counters = Vec::new();
    let mut rest = &buffer[..];
    while let [low, high, _, kind, ..] = *rest {
        let length = usize::from(u16::from_ne_bytes([low, high]));
        if length < 4 || length > rest.len() {
            break;
        }
        let (message, next) = rest.split_at(length);
        rest = next;
        if c_int::from(kind) != libc::RTM_IFINFO2 || length < size_of::<libc::if_msghdr2>() {
            continue;
        }
        // SAFETY: `message` holds a whole `if_msghdr2`, and `read_unaligned`
        // copes with any alignment.
        let header = unsafe { ptr::read_unaligned(message.as_ptr().cast::<libc::if_msghdr2>()) };
        if let Some(name) = link_name(&message[size_of::<libc::if_msghdr2>()..]) {
            counters.push((
                name,
                Counters {
                    received: header.ifm_data.ifi_ibytes,
                    sent: header.ifm_data.ifi_obytes,
                },
            ));
        }
    }
    Ok(counters)
}

/// The interface name in the link address (`sockaddr_dl`) that follows an
/// interface's message: `sdl_nlen` bytes at the start of `sdl_data`.
fn link_name(address: &[u8]) -> Option<String> {
    let [_, family, _, _, _, name_length, _, _, ref data @ ..] = *address else {
        return None;
    };
    if c_int::from(family) != libc::AF_LINK {
        return None;
    }
    let name = data.get(..usize::from(name_length))?;
    Some(String::from_utf8_lossy(name).into_owned())
}

/// The name and kind System Settings shows for each hardware interface,
/// such as "Wi-Fi" for en1, by the name macOS gives it.
fn system_interfaces() -> HashMap<String, (String, InterfaceKind)> {
    // SAFETY: no preconditions.
    let array = unsafe { SCNetworkInterfaceCopyAll() };
    if array.is_null() {
        return HashMap::new();
    }
    // SAFETY: a non-null array we own (create rule), released by the wrapper.
    let array: CFArray = unsafe { CFArray::wrap_under_create_rule(array) };
    // SAFETY: the type names are constant CFStrings.
    let (wifi, ethernet) = unsafe {
        (
            string(kSCNetworkInterfaceTypeIEEE80211),
            string(kSCNetworkInterfaceTypeEthernet),
        )
    };
    array
        .iter()
        .filter_map(|interface| {
            let interface = *interface;
            // SAFETY: each item is an SCNetworkInterface, and its getters
            // follow the get rule.
            let (id, name, kind) = unsafe {
                (
                    string(SCNetworkInterfaceGetBSDName(interface))?,
                    string(SCNetworkInterfaceGetLocalizedDisplayName(interface)),
                    string(SCNetworkInterfaceGetInterfaceType(interface)),
                )
            };
            let kind = match kind {
                Some(kind) if Some(&kind) == wifi.as_ref() => InterfaceKind::WiFi,
                Some(kind) if Some(&kind) == ethernet.as_ref() => InterfaceKind::Ethernet,
                _ => InterfaceKind::Other,
            };
            Some((id.clone(), (name.unwrap_or(id), kind)))
        })
        .collect()
}

/// The text of a CFString that is null or valid.
///
/// # Safety
///
/// `string` must be null or a valid CFString.
unsafe fn string(string: CFStringRef) -> Option<String> {
    (!string.is_null()).then(|| unsafe { CFString::wrap_under_get_rule(string) }.to_string())
}

/// Why the call `call` just failed.
fn os_error(call: &str) -> Unavailable {
    Unavailable::MacOsError(format!("{call}: {}", io::Error::last_os_error()))
}
