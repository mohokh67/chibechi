//! Reads the network: the traffic of each Network Interface from the
//! kernel's interface list (64-bit byte counters, readable without root),
//! and the name the user knows each interface by from SystemConfiguration.
//! The traffic of each Process comes from [`statistics`], and Wi-Fi details
//! from [`wifi`].

mod statistics;
mod wifi;

use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_void};
use std::io;
use std::mem::size_of;
use std::net::{IpAddr, Ipv6Addr};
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
    /// Holds the kernel's interface list, kept so that it is big enough at
    /// once for the next Sample.
    list: Vec<u8>,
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
            list: vec![0; LIST_BYTES],
            wifi: WiFiReader::new(),
        }
    }

    pub(super) fn read(&mut self) -> Network {
        let (counters, addresses) = match interface_list(&mut self.list) {
            Ok(list) => (Ok(list.counters), Ok(list.addresses)),
            Err(reason) => (Err(reason.clone()), Err(reason)),
        };
        Network {
            interfaces: self.interfaces(counters, &addresses),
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

    /// Every connected interface and its traffic. `counters` are those of
    /// every interface and `addresses` the IP addresses of every interface
    /// that is up, by interface name.
    fn interfaces(
        &mut self,
        counters: Result<Vec<(String, Counters)>, Unavailable>,
        addresses: &Result<Vec<(String, IpAddr)>, Unavailable>,
    ) -> Value<Vec<NetworkInterface>> {
        let addresses = addresses.as_ref().map_err(Unavailable::clone);
        let (addresses, counters) = match (addresses, counters) {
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

/// What the kernel's interface list says, in the order macOS lists it.
struct InterfaceList {
    /// The byte counters of every interface.
    counters: Vec<(String, Counters)>,
    /// The addresses on a network of every interface that is up: IPv4, and
    /// IPv6 other than the link-local address (fe80::) every interface has.
    /// Loopback is left out. So an unplugged Ethernet port, Wi-Fi that is off
    /// and the idle tunnels macOS keeps for its own services have none.
    addresses: Vec<(String, IpAddr)>,
}

/// The first size of the buffer for the interface list, about twice what
/// a Mac with 25 interfaces needs.
const LIST_BYTES: usize = 16 * 1024;

/// Reads the kernel's interface list into `buffer`: `NET_RT_IFLIST2`, with the
/// 64-bit counters that `netstat -ib` shows. `getifaddrs` reads the same list
/// for its addresses, so one call here gives both.
fn interface_list(buffer: &mut Vec<u8>) -> Result<InterfaceList, Unavailable> {
    let length = loop {
        match read_interface_list(buffer.as_mut_ptr().cast(), buffer.len()) {
            Ok(length) => break length,
            // Either the list grew past the buffer, or the kernel has no
            // memory to spare: then a bigger buffer does not help.
            Err(error) if error.raw_os_error() == Some(libc::ENOMEM) => {
                let needed = read_interface_list(ptr::null_mut(), 0).map_err(list_error)?;
                if needed <= buffer.len() {
                    return Err(list_error(error));
                }
                // Leave room for an interface that appears before the next
                // call.
                buffer.resize(needed + 4096, 0);
            }
            Err(error) => return Err(list_error(error)),
        }
    };

    // The list is a run of messages, each starting with its length (u16),
    // version and type. An interface's message is followed by one for each of
    // its addresses.
    let mut list = InterfaceList {
        counters: Vec::new(),
        addresses: Vec::new(),
    };
    let mut on_network = false;
    let mut rest = &buffer[..length];
    while let [low, high, _, kind, ..] = *rest {
        let length = usize::from(u16::from_ne_bytes([low, high]));
        if length < 4 || length > rest.len() {
            break;
        }
        let (message, next) = rest.split_at(length);
        rest = next;
        match c_int::from(kind) {
            libc::RTM_IFINFO2 if length >= size_of::<libc::if_msghdr2>() => {
                // SAFETY: `message` holds a whole `if_msghdr2`, and
                // `read_unaligned` copes with any alignment.
                let header =
                    unsafe { ptr::read_unaligned(message.as_ptr().cast::<libc::if_msghdr2>()) };
                let name = link_name(&message[size_of::<libc::if_msghdr2>()..]);
                on_network = name.is_some()
                    && header.ifm_flags & (libc::IFF_UP | libc::IFF_LOOPBACK) == libc::IFF_UP;
                if let Some(name) = name {
                    list.counters.push((
                        name,
                        Counters {
                            received: header.ifm_data.ifi_ibytes,
                            sent: header.ifm_data.ifi_obytes,
                        },
                    ));
                }
            }
            libc::RTM_NEWADDR if on_network => {
                if let (Some((name, _)), Some(ip)) = (list.counters.last(), address(message)) {
                    list.addresses.push((name.clone(), ip));
                }
            }
            _ => {}
        }
    }
    Ok(list)
}

/// Fills `length` bytes at `buffer` with the interface list and gives how many
/// it took, or with a null `buffer` how many it needs. ENOMEM when `length` is
/// too short.
fn read_interface_list(buffer: *mut c_void, mut length: usize) -> io::Result<usize> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    // SAFETY: `buffer` is null or has `length` writable bytes.
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buffer,
            &mut length,
            ptr::null_mut(),
            0,
        )
    };
    if result == 0 {
        Ok(length)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The address on a network in an interface's address message (`ifa_msghdr`),
/// or `None` for another kind and for a link-local one.
fn address(message: &[u8]) -> Option<IpAddr> {
    if message.len() < size_of::<libc::ifa_msghdr>() {
        return None;
    }
    // SAFETY: `message` holds a whole `ifa_msghdr`, and `read_unaligned` copes
    // with any alignment.
    let header = unsafe { ptr::read_unaligned(message.as_ptr().cast::<libc::ifa_msghdr>()) };
    // One sockaddr for each bit set in `ifam_addrs`, lowest first, each padded
    // to 4 bytes. An empty one takes 4 bytes too.
    let mut rest = &message[size_of::<libc::ifa_msghdr>()..];
    for kind in 0..libc::RTAX_IFA {
        if header.ifam_addrs & (1 << kind) != 0 {
            let length = usize::from(*rest.first()?).next_multiple_of(4).max(4);
            rest = rest.get(length..)?;
        }
    }
    if header.ifam_addrs & (1 << libc::RTAX_IFA) == 0 {
        return None;
    }
    match c_int::from(*rest.get(1)?) {
        // In a `sockaddr_in` the address is at 4, in a `sockaddr_in6` at 8.
        libc::AF_INET => {
            let ip: [u8; 4] = rest.get(4..8)?.try_into().ok()?;
            Some(IpAddr::from(ip))
        }
        libc::AF_INET6 => {
            let ip: [u8; 16] = rest.get(8..24)?.try_into().ok()?;
            let ip = Ipv6Addr::from(ip);
            (!ip.is_unicast_link_local()).then_some(IpAddr::V6(ip))
        }
        _ => None,
    }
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

/// Why the interface list could not be read.
fn list_error(error: io::Error) -> Unavailable {
    Unavailable::MacOsError(format!("sysctl NET_RT_IFLIST2: {error}"))
}

#[cfg(test)]
mod tests {
    use std::ffi::CStr;
    use std::net::Ipv4Addr;

    use super::*;

    // `address` reads raw kernel messages, so check it against `getifaddrs`,
    // which reads the same list. The live suite sees only that an interface
    // is connected, not its addresses.
    #[test]
    fn the_interface_list_has_the_addresses_getifaddrs_gives() {
        let mut expected = Vec::new();
        let mut entries = ptr::null_mut();
        // SAFETY: `entries` is a valid place for the list. It is read while it
        // lives, and each `ifa_addr` is a sockaddr of the family it names.
        unsafe {
            assert_eq!(libc::getifaddrs(&mut entries), 0);
            let mut entry = entries;
            while let Some(address) = entry.as_ref() {
                entry = address.ifa_next;
                let flags = address.ifa_flags as c_int;
                if flags & (libc::IFF_UP | libc::IFF_LOOPBACK) != libc::IFF_UP
                    || address.ifa_addr.is_null()
                {
                    continue;
                }
                let ip = match c_int::from((*address.ifa_addr).sa_family) {
                    libc::AF_INET => {
                        let ip = &*address.ifa_addr.cast::<libc::sockaddr_in>();
                        IpAddr::V4(Ipv4Addr::from(u32::from_be(ip.sin_addr.s_addr)))
                    }
                    libc::AF_INET6 => {
                        let ip = &*address.ifa_addr.cast::<libc::sockaddr_in6>();
                        IpAddr::from(ip.sin6_addr.s6_addr)
                    }
                    _ => continue,
                };
                if !matches!(ip, IpAddr::V6(ip) if ip.is_unicast_link_local()) {
                    let name = CStr::from_ptr(address.ifa_name);
                    expected.push((name.to_string_lossy().into_owned(), ip));
                }
            }
            libc::freeifaddrs(entries);
        }

        // A buffer that is too short grows.
        let mut buffer = vec![0; 8];
        let list = interface_list(&mut buffer).unwrap();
        // Not printed on a failure: the addresses are the user's own.
        assert!(list.addresses == expected);
    }
}
