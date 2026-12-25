//! The network: what a Sample keeps about each Network Interface, the
//! Metrics of network speed and of the data moved since ChiBeChi started,
//! and the Monitor queries the Network page shows.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{
    Levels, Metric, Monitor, Platform, Point, QueryError, TimeRange, Unavailable, Unit, Value, WiFi,
};

/// The network at the moment of a Sample.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    /// Every Network Interface that is connected to a network, in the order
    /// macOS lists them. Loopback, which carries data between Processes
    /// inside this Mac, is left out.
    pub interfaces: Value<Vec<NetworkInterface>>,
    /// The Wi-Fi network the Mac uses, `None` when Wi-Fi is not in use.
    /// Read only while the Network page watches it
    /// ([`Monitor::watch_wifi`]). A Sample file never holds it, because its
    /// IP addresses and network name are personal data.
    #[serde(skip)]
    pub wifi: Value<Option<WiFi>>,
}

/// One Network Interface and its traffic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkInterface {
    /// The name macOS gives it, such as "en0", which no other interface has.
    pub id: String,
    /// The name the user knows it by, such as "Wi-Fi".
    pub name: String,
    pub kind: InterfaceKind,
    /// Bytes received since the interface started, as macOS counts them.
    #[serde(default)]
    pub received_bytes: Value<f64>,
    /// Bytes sent since the interface started, as macOS counts them.
    #[serde(default)]
    pub sent_bytes: Value<f64>,
    /// Bytes per second received since the previous Sample.
    #[serde(default)]
    pub download_bytes_per_second: Value<f64>,
    /// Bytes per second sent since the previous Sample.
    #[serde(default)]
    pub upload_bytes_per_second: Value<f64>,
}

/// What kind of Network Interface it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceKind {
    WiFi,
    Ethernet,
    /// A VPN. Its traffic also crosses the interface that carries it, such
    /// as Wi-Fi, so the Mac's totals leave it out.
    Vpn,
    /// Any other kind, such as Thunderbolt Bridge.
    Other,
}

/// How fast the Mac moves data over the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkSpeed {
    Download,
    Upload,
}

impl NetworkSpeed {
    /// Both speeds, in the order the Network page shows them.
    pub const ALL: [NetworkSpeed; 2] = [NetworkSpeed::Download, NetworkSpeed::Upload];

    /// What this speed means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            NetworkSpeed::Download => &DOWNLOAD_SPEED,
            NetworkSpeed::Upload => &UPLOAD_SPEED,
        }
    }

    fn value(self, interface: &NetworkInterface) -> &Value<f64> {
        match self {
            NetworkSpeed::Download => &interface.download_bytes_per_second,
            NetworkSpeed::Upload => &interface.upload_bytes_per_second,
        }
    }

    /// This speed for the whole Mac: the sum over every Network Interface
    /// except VPNs, whose traffic would count twice. It is unavailable while
    /// any interface's speed is, so a part is never shown as the whole.
    pub(crate) fn of_mac(self, network: &Network) -> Value<f64> {
        let interfaces = match &network.interfaces {
            Value::Available(interfaces) => interfaces,
            Value::Unavailable(reason) => return Value::Unavailable(reason.clone()),
        };
        let mut sum = 0.0;
        for interface in interfaces
            .iter()
            .filter(|interface| interface.kind != InterfaceKind::Vpn)
        {
            match self.value(interface) {
                Value::Available(speed) => sum += speed,
                Value::Unavailable(reason) => return Value::Unavailable(reason.clone()),
            }
        }
        Value::Available(sum)
    }
}

/// How much data the Mac moved over the network since ChiBeChi started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkTotal {
    Downloaded,
    Uploaded,
}

impl NetworkTotal {
    /// Both totals, in the order the Network page shows them.
    pub const ALL: [NetworkTotal; 2] = [NetworkTotal::Downloaded, NetworkTotal::Uploaded];

    /// What this total means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            NetworkTotal::Downloaded => &DOWNLOADED,
            NetworkTotal::Uploaded => &UPLOADED,
        }
    }

    fn of(self, moved: &Moved) -> f64 {
        match self {
            NetworkTotal::Downloaded => moved.received,
            NetworkTotal::Uploaded => moved.sent,
        }
    }

    fn counter(self, interface: &NetworkInterface) -> &Value<f64> {
        match self {
            NetworkTotal::Downloaded => &interface.received_bytes,
            NetworkTotal::Uploaded => &interface.sent_bytes,
        }
    }
}

/// One Network Interface of the newest Sample, with what it moved since
/// ChiBeChi started.
#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceTraffic<'a> {
    pub interface: &'a NetworkInterface,
    downloaded: Value<f64>,
    uploaded: Value<f64>,
}

impl InterfaceTraffic<'_> {
    /// This interface's `speed` since the previous Sample.
    pub fn speed(&self, speed: NetworkSpeed) -> &Value<f64> {
        speed.value(self.interface)
    }

    /// What this interface moved since ChiBeChi started.
    pub fn total(&self, total: NetworkTotal) -> &Value<f64> {
        match total {
            NetworkTotal::Downloaded => &self.downloaded,
            NetworkTotal::Uploaded => &self.uploaded,
        }
    }
}

impl<P: Platform> Monitor<P> {
    /// The Mac's `speed` over `range`, oldest point first: every Network
    /// Interface together, VPNs left out because their traffic also crosses
    /// the interface that carries them.
    pub fn network_speed(
        &self,
        speed: NetworkSpeed,
        range: TimeRange,
    ) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| speed.of_mac(&sample.network))
    }

    /// What the whole Mac moved since ChiBeChi started, VPN traffic counted
    /// once.
    pub fn network_total(&self, total: NetworkTotal) -> Value<f64> {
        let totals = &self.network_totals;
        match &totals.mac {
            Some(moved) => Value::Available(total.of(moved)),
            None => Value::Unavailable(totals.unknown.clone()),
        }
    }

    /// Each Network Interface of the newest Sample, with its speeds and what
    /// it moved since ChiBeChi started, or why they are unavailable.
    pub fn network_interfaces(&self) -> Result<Vec<InterfaceTraffic<'_>>, Unavailable> {
        let sample = self.newest().ok_or(Unavailable::NeedsEarlierSample)?;
        let interfaces = match &sample.network.interfaces {
            Value::Available(interfaces) => interfaces,
            Value::Unavailable(reason) => return Err(reason.clone()),
        };
        let totals = &self.network_totals;
        Ok(interfaces
            .iter()
            .map(|interface| InterfaceTraffic {
                interface,
                downloaded: totals.interface(interface, NetworkTotal::Downloaded),
                uploaded: totals.interface(interface, NetworkTotal::Uploaded),
            })
            .collect())
    }
}

/// What the whole Mac and each Network Interface moved since the first
/// Sample. The Monitor keeps it across Samples, because it reaches further
/// back than the Live range.
#[derive(Debug)]
pub(crate) struct NetworkTotals {
    /// What the whole Mac moved, VPNs left out, or `None` before the first
    /// Sample with Network Interfaces.
    mac: Option<Moved>,
    /// Why the totals are unknown while `mac` is `None`.
    unknown: Unavailable,
    /// What each Network Interface moved, by id.
    interfaces: HashMap<String, Moved>,
    /// The byte counters of each Network Interface in the last Sample that
    /// had it, by id.
    counters: HashMap<String, Moved>,
}

impl Default for NetworkTotals {
    fn default() -> Self {
        Self {
            mac: None,
            unknown: Unavailable::NeedsEarlierSample,
            interfaces: HashMap::new(),
            counters: HashMap::new(),
        }
    }
}

impl NetworkTotals {
    /// Adds what each Network Interface moved since it was last seen.
    pub(crate) fn add(&mut self, network: &Network) {
        let interfaces = match &network.interfaces {
            Value::Available(interfaces) => interfaces,
            Value::Unavailable(reason) => {
                // Once counting has started, the next Sample with interfaces
                // also counts this gap, because their counters run on.
                self.unknown = reason.clone();
                return;
            }
        };
        let mac = self.mac.get_or_insert_default();
        for interface in interfaces {
            let (Value::Available(received), Value::Available(sent)) =
                (&interface.received_bytes, &interface.sent_bytes)
            else {
                continue;
            };
            let counters = Moved {
                received: *received,
                sent: *sent,
            };
            // An interface seen for the first time only sets where its
            // counting starts: its bytes so far are from before.
            let moved = self
                .counters
                .insert(interface.id.clone(), counters)
                .map_or_else(Moved::default, |before| counters.since(before));
            self.interfaces
                .entry(interface.id.clone())
                .or_default()
                .add(moved);
            if interface.kind != InterfaceKind::Vpn {
                mac.add(moved);
            }
        }
    }

    /// What `interface` moved since ChiBeChi started, or why it is unknown.
    fn interface(&self, interface: &NetworkInterface, total: NetworkTotal) -> Value<f64> {
        if let Value::Unavailable(reason) = total.counter(interface) {
            return Value::Unavailable(reason.clone());
        }
        match self.interfaces.get(&interface.id) {
            Some(moved) => Value::Available(total.of(moved)),
            None => Value::Unavailable(Unavailable::NeedsEarlierSample),
        }
    }
}

/// Bytes received and sent.
#[derive(Debug, Clone, Copy, Default)]
struct Moved {
    received: f64,
    sent: f64,
}

impl Moved {
    /// What moved from the counters `before` to the counters `self`. A
    /// counter that went down started again from 0 when its interface
    /// restarted, so all of it is new.
    fn since(self, before: Moved) -> Moved {
        let since = |now: f64, before: f64| if now >= before { now - before } else { now };
        Moved {
            received: since(self.received, before.received),
            sent: since(self.sent, before.sent),
        }
    }

    fn add(&mut self, moved: Moved) {
        self.received += moved.received;
        self.sent += moved.sent;
    }
}

/// How fast the Mac receives data.
const DOWNLOAD_SPEED: Metric = Metric {
    name: "Download speed",
    summary: "How fast this Mac receives data from the network right now, in bytes each second.",
    explanation: "Web pages, videos, updates and synced files all arrive over the network. \
        Download speed is how much data came in during the last second, over Wi-Fi, Ethernet \
        and every other Network Interface together. A VPN is left out of this total, because \
        its data also crosses the Wi-Fi or Ethernet interface that carries it and would count \
        twice. A video stream takes a few megabytes each second, and big downloads can take \
        much more. A high speed while you download something is normal. If it stays high while \
        you do nothing, look for the Process that downloads the most.",
    unit: Unit::FileSizePerSecond,
    levels: Some(Levels {
        yellow_from: 1_000_000.0,
        red_from: 10_000_000.0,
        green_name: "Light",
        yellow_name: "Busy",
        red_name: "Very busy",
    }),
};

/// How fast the Mac sends data.
const UPLOAD_SPEED: Metric = Metric {
    name: "Upload speed",
    summary: "How fast this Mac sends data to the network right now, in bytes each second.",
    explanation: "Data leaves this Mac when you send a message, join a video call, or when Apps \
        sync files or back up to the cloud. Upload speed is how much data went out during the \
        last second, over every Network Interface together, VPNs left out because their data \
        would count twice. Many home networks upload much more slowly than they download, so a \
        high upload speed that stays can make the whole network feel slow.",
    unit: Unit::FileSizePerSecond,
    levels: Some(Levels {
        yellow_from: 500_000.0,
        red_from: 5_000_000.0,
        green_name: "Light",
        yellow_name: "Busy",
        red_name: "Very busy",
    }),
};

/// How much data the Mac received since ChiBeChi started.
const DOWNLOADED: Metric = Metric {
    name: "Downloaded",
    summary: "How much data this Mac received from the network since ChiBeChi started.",
    explanation: "This adds up all the data that arrived over the network since ChiBeChi \
        started, with VPN data counted once. It matters most on a network with a data limit, \
        such as an iPhone hotspot or a mobile plan, where every gigabyte counts. Video, updates \
        and photo syncing can easily take a few gigabytes in a day.",
    unit: Unit::FileSize,
    levels: Some(Levels {
        yellow_from: 1_000_000_000.0,
        red_from: 10_000_000_000.0,
        green_name: "Light",
        yellow_name: "Heavy",
        red_name: "Very heavy",
    }),
};

/// How much data the Mac sent since ChiBeChi started.
const UPLOADED: Metric = Metric {
    name: "Uploaded",
    summary: "How much data this Mac sent to the network since ChiBeChi started.",
    explanation: "This adds up all the data that left over the network since ChiBeChi started, \
        with VPN data counted once. It matters most on a network with a data limit, such as an \
        iPhone hotspot or a mobile plan. Cloud backups, photo syncing and video calls send the \
        most.",
    unit: Unit::FileSize,
    levels: Some(Levels {
        yellow_from: 1_000_000_000.0,
        red_from: 10_000_000_000.0,
        green_name: "Light",
        yellow_name: "Heavy",
        red_name: "Very heavy",
    }),
};
