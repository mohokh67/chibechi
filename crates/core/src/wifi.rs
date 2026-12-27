//! Wi-Fi: the details of the Wi-Fi network the Mac uses, what they mean in
//! plain words, and what the Network page's network-name section shows.
//!
//! Wi-Fi details are live only. The Platform reads them only while the
//! Network page watches them, a Sample file never holds them, and History
//! must never store them: the IP addresses and the network name are personal
//! data.

use std::net::IpAddr;

use crate::{
    Levels, Metric, Monitor, Network, Platform, SampleReader, SettingsPane, Unavailable, Unit,
    Value,
};

/// The Wi-Fi network the Mac is connected to.
#[derive(Debug, Clone, PartialEq)]
pub struct WiFi {
    /// The name macOS gives the Wi-Fi Network Interface, such as "en0".
    pub interface_id: String,
    /// How strong the network's signal is at this Mac, in dBm.
    pub signal_dbm: Value<f64>,
    /// How much radio noise there is on the channel, in dBm.
    pub noise_dbm: Value<f64>,
    /// How fast the Mac last sent data to the router, in megabits per
    /// second.
    pub link_speed_mbps: Value<f64>,
    pub channel: Value<Channel>,
    /// The Mac's IPv4 and IPv6 addresses on Wi-Fi, in the order macOS lists
    /// them, without the link-local IPv6 address (fe80::) that every
    /// interface has.
    pub ip_addresses: Value<Vec<IpAddr>>,
    /// The network's name (SSID). macOS gives it only to Apps that may use
    /// Location, so without Location permission it is
    /// [`Unavailable::NeedsLocationPermission`].
    pub network_name: Value<String>,
    /// Whether ChiBeChi may use Location, which the network name needs.
    pub location_permission: LocationPermission,
}

/// The radio channel a Wi-Fi network uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    pub number: u32,
    /// The band, or `None` when macOS does not say.
    pub band: Option<Band>,
    /// How wide the channel is in MHz, or `None` when macOS does not say.
    pub width_mhz: Option<u32>,
}

impl Channel {
    /// The channel as the Wi-Fi menu writes it: "48 (5 GHz, 80 MHz)".
    pub fn text(&self) -> String {
        let details: Vec<String> = self
            .band
            .map(|band| band.name().to_owned())
            .into_iter()
            .chain(self.width_mhz.map(|width| format!("{width} MHz")))
            .collect();
        if details.is_empty() {
            self.number.to_string()
        } else {
            format!("{} ({})", self.number, details.join(", "))
        }
    }
}

/// The group of radio frequencies a Wi-Fi channel is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Band {
    TwoPointFour,
    Five,
    Six,
}

impl Band {
    /// "2.4 GHz", "5 GHz" or "6 GHz".
    pub fn name(self) -> &'static str {
        match self {
            Band::TwoPointFour => "2.4 GHz",
            Band::Five => "5 GHz",
            Band::Six => "6 GHz",
        }
    }
}

/// Whether ChiBeChi may use Location, which macOS asks for before it gives
/// an App the Wi-Fi network name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocationPermission {
    /// The user was never asked.
    NotAsked,
    Allowed,
    /// The user said no.
    Denied,
    /// A profile or an administrator blocks it, so the user cannot allow
    /// it.
    Restricted,
    /// Location Services is turned off for the whole Mac.
    ServicesOff,
}

/// A Wi-Fi detail that is a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WiFiMetric {
    Signal,
    Noise,
    LinkSpeed,
}

impl WiFiMetric {
    /// Every Wi-Fi metric, in the order the Network page shows them.
    pub const ALL: [WiFiMetric; 3] = [WiFiMetric::Signal, WiFiMetric::Noise, WiFiMetric::LinkSpeed];

    /// What this metric means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            WiFiMetric::Signal => &WIFI_SIGNAL,
            WiFiMetric::Noise => &WIFI_NOISE,
            WiFiMetric::LinkSpeed => &WIFI_LINK_SPEED,
        }
    }

    /// This metric's value for `wifi`.
    pub fn value(self, wifi: &WiFi) -> &Value<f64> {
        match self {
            WiFiMetric::Signal => &wifi.signal_dbm,
            WiFiMetric::Noise => &wifi.noise_dbm,
            WiFiMetric::LinkSpeed => &wifi.link_speed_mbps,
        }
    }
}

/// A value written as text, such as the Wi-Fi channel: its name and what it
/// means in plain words. A number with a unit is a [`Metric`] instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    /// The field's name, such as "Channel".
    pub name: &'static str,
    /// One plain-words sentence, shown when the user hovers the field.
    pub summary: &'static str,
    /// A longer plain-words explanation, shown when the user clicks "?".
    pub explanation: &'static str,
}

/// The Wi-Fi channel, band and width.
pub const WIFI_CHANNEL: Field = Field {
    name: "Channel",
    summary: "The radio channel the Wi-Fi network uses, with its band and how wide it is.",
    explanation: "Wi-Fi sends data on a channel, a slice of radio frequencies. The band is the \
        group of frequencies: 2.4 GHz reaches further and goes through walls better, while 5 GHz \
        and 6 GHz are faster but reach less far. The width, from 20 MHz to 160 MHz or more, is how \
        much of the band the channel uses: a wider channel carries more data. Nearby networks on \
        the same channel take turns with yours, which can make all of them slower.",
};

/// The Mac's IP addresses on Wi-Fi.
pub const WIFI_IP_ADDRESSES: Field = Field {
    name: "IP addresses",
    summary: "The addresses this Mac has on the Wi-Fi network, which other devices use to reach \
        it.",
    explanation: "An IP address is how devices on a network find each other. An IPv4 address is \
        four numbers with dots between them, and an IPv6 address is longer, with colons. Most home \
        networks give the Mac a private address, which only devices on the same network can \
        reach. ChiBeChi reads the addresses only while this page is open, and never saves them.",
};

/// The Wi-Fi network name (SSID).
pub const WIFI_NETWORK_NAME: Field = Field {
    name: "Network name",
    summary: "The name of the Wi-Fi network this Mac is connected to, also called its SSID.",
    explanation: "This is the name you pick when you join a Wi-Fi network. macOS gives an App the \
        network name only if you allow it to use Location, because the names of nearby networks \
        can show where you are. ChiBeChi asks for Location permission only when you open this \
        section, uses it only to read the network name, and never saves the name.",
};

/// What the network-name section shows.
#[derive(Debug, Clone, PartialEq)]
pub enum NetworkName<'a> {
    /// The section is closed, and the name is not shown. `asks_permission`
    /// is whether opening it asks macOS for Location permission.
    Closed { asks_permission: bool },
    /// The section is open and shows the network's name.
    Shown(&'a str),
    /// The section is open, and the name is missing for this reason.
    Missing(NameMissing),
}

/// Why the network name is missing.
#[derive(Debug, Clone, PartialEq)]
pub enum NameMissing {
    /// ChiBeChi asked for Location permission, and the user has not answered
    /// yet.
    Asked,
    /// The user did not allow ChiBeChi to use Location.
    Denied,
    /// A profile or an administrator blocks Location permission.
    Restricted,
    /// Location Services is turned off for the whole Mac.
    LocationServicesOff,
    /// ChiBeChi may use Location, but macOS did not give the name.
    Unavailable(Unavailable),
}

impl NameMissing {
    /// Why the name is missing, and what the user can do, in plain words.
    pub fn explanation(&self) -> String {
        let text = match self {
            NameMissing::Asked => {
                "ChiBeChi asked macOS for Location permission. Answer the macOS dialog to see the \
                 network name. If no dialog came up, allow ChiBeChi in System Settings."
            }
            NameMissing::Denied => {
                "macOS gives the network name only to Apps that may use Location, because the \
                 names of nearby networks can show where you are. ChiBeChi is not allowed to use \
                 Location. To see the name, turn on ChiBeChi in Location Services in System \
                 Settings."
            }
            NameMissing::Restricted => {
                "macOS gives the network name only to Apps that may use Location, and a profile \
                 or an administrator of this Mac blocks Location permission. So ChiBeChi cannot \
                 show the name."
            }
            NameMissing::LocationServicesOff => {
                "macOS gives the network name only to Apps that may use Location, and Location \
                 Services is turned off for this Mac. To see the name, turn on Location Services \
                 in System Settings, then allow ChiBeChi."
            }
            NameMissing::Unavailable(reason) => return reason.text(),
        };
        text.to_owned()
    }

    /// The System Settings pane where the user can allow what is missing,
    /// or `None` when the user cannot change it there.
    pub fn settings_pane(&self) -> Option<SettingsPane> {
        match self {
            NameMissing::Asked | NameMissing::Denied | NameMissing::LocationServicesOff => {
                Some(SettingsPane::LocationServices)
            }
            NameMissing::Restricted | NameMissing::Unavailable(_) => None,
        }
    }
}

impl<P: Platform> Monitor<P> {
    /// Whether the next Samples read Wi-Fi details for [`Monitor::wifi`].
    /// The UI turns it on only while it shows the Network page, because
    /// reading them costs CPU time. Turning it off forgets them at once.
    pub fn watch_wifi(&mut self, watch: bool) {
        self.change_readers(move |readers| readers.sample_reader.watch_wifi(watch));
        if !watch {
            self.wifi.reading = Value::Unavailable(Unavailable::NeedsEarlierSample);
            self.while_reading.wifi_closed = true;
        }
    }

    /// The Wi-Fi network of the newest Sample, `None` when Wi-Fi is not in
    /// use (turned off or not connected to a network), or why it is
    /// unavailable.
    pub fn wifi(&self) -> Result<Option<&WiFi>, Unavailable> {
        match &self.wifi.reading {
            Value::Available(wifi) => Ok(wifi.as_ref()),
            Value::Unavailable(reason) => Err(reason.clone()),
        }
    }

    /// Opens (`true`) or closes the network-name section, because the user
    /// clicked it. While it is open and the user was never asked, ChiBeChi
    /// asks macOS for Location permission, once.
    pub fn show_network_name(&mut self, show: bool) {
        self.wifi.name_shown = show;
        if self.wifi.must_ask() {
            self.change_readers(|readers| readers.sample_reader.request_location_permission());
        }
    }

    /// What the network-name section shows, or `None` when there is no
    /// Wi-Fi network to name.
    pub fn network_name(&self) -> Option<NetworkName<'_>> {
        let state = &self.wifi;
        let Value::Available(Some(wifi)) = &state.reading else {
            return None;
        };
        let permission = wifi.location_permission;
        if !state.name_shown {
            return Some(NetworkName::Closed {
                asks_permission: permission == LocationPermission::NotAsked && !state.asked,
            });
        }
        let missing = match permission {
            LocationPermission::Allowed => match &wifi.network_name {
                Value::Available(name) => return Some(NetworkName::Shown(name)),
                Value::Unavailable(reason) => NameMissing::Unavailable(reason.clone()),
            },
            LocationPermission::NotAsked => NameMissing::Asked,
            LocationPermission::Denied => NameMissing::Denied,
            LocationPermission::Restricted => NameMissing::Restricted,
            LocationPermission::ServicesOff => NameMissing::LocationServicesOff,
        };
        Some(NetworkName::Missing(missing))
    }
}

/// The newest Wi-Fi details and the network-name section, kept in the
/// Monitor across Samples.
#[derive(Debug)]
pub(crate) struct WiFiState {
    /// The Wi-Fi network of the newest Sample, or why it is unknown.
    reading: Value<Option<WiFi>>,
    /// Whether the user opened the network-name section.
    name_shown: bool,
    /// Whether ChiBeChi asked for Location permission since it started.
    asked: bool,
}

impl Default for WiFiState {
    fn default() -> Self {
        Self {
            reading: Value::Unavailable(Unavailable::NeedsEarlierSample),
            name_shown: false,
            asked: false,
        }
    }
}

impl WiFiState {
    /// Takes the Wi-Fi details out of the newest Sample's `network`: no
    /// older Sample keeps them.
    pub(crate) fn take(&mut self, network: &mut Network) {
        self.reading = std::mem::take(&mut network.wifi);
    }

    /// Whether to ask for Location permission now: the network-name section
    /// is open, the user was never asked, and this did not say so before.
    pub(crate) fn must_ask(&mut self) -> bool {
        let never_asked = matches!(
            &self.reading,
            Value::Available(Some(wifi)) if wifi.location_permission == LocationPermission::NotAsked
        );
        let must_ask = self.name_shown && never_asked && !self.asked;
        self.asked |= must_ask;
        must_ask
    }
}

/// How strong the Wi-Fi signal is.
const WIFI_SIGNAL: Metric = Metric {
    name: "Signal strength",
    summary: "How strong the Wi-Fi signal is at this Mac: -67 dBm or more is good, and below -80 \
        dBm the connection gets slow and can drop.",
    explanation: "Signal strength (RSSI) is how strong the router's radio signal is when it \
        reaches this Mac. It is measured in dBm, a number below 0: the closer to 0, the stronger \
        the signal. -50 dBm or more is excellent, and down to -67 dBm is good for video calls and \
        streaming. Between -67 and -80 dBm, web pages still load, but calls and videos can \
        stutter. Below -80 dBm, the connection is slow and can drop. Walls, floors and distance \
        make the signal weaker, so moving closer to the router helps.",
    unit: Unit::Dbm,
    levels: Some(Levels {
        yellow_from: -67.0,
        red_from: -80.0,
        green_name: "Good",
        yellow_name: "Weak",
        red_name: "Very weak",
    }),
};

/// How much radio noise there is on the Wi-Fi channel.
const WIFI_NOISE: Metric = Metric {
    name: "Noise",
    summary: "How much other radio activity reaches this Mac on the Wi-Fi channel: under -85 dBm \
        is quiet, and -75 dBm or more can drown out the signal.",
    explanation: "Noise is radio activity on the Wi-Fi channel that does not come from your \
        network, such as other networks, Bluetooth devices, cordless phones and microwave ovens. \
        Like signal strength it is measured in dBm, a number below 0, but for noise lower is \
        better: a quiet channel is about -90 dBm or lower. What matters most is the gap between \
        signal and noise. With a signal of -60 dBm and noise of -90 dBm, the gap is 30 dB, which \
        is good. When the gap is less than about 20 dB, data must often be sent again and the \
        connection gets slow. Moving the router to another channel can help.",
    unit: Unit::Dbm,
    levels: Some(Levels {
        yellow_from: -85.0,
        red_from: -75.0,
        green_name: "Quiet",
        yellow_name: "Noisy",
        red_name: "Very noisy",
    }),
};

/// How fast the Mac last sent data to the Wi-Fi router.
const WIFI_LINK_SPEED: Metric = Metric {
    name: "Link speed",
    summary: "How fast this Mac last sent data to the Wi-Fi router over the radio link, in \
        megabits each second.",
    explanation: "Link speed is the speed of the radio link between this Mac and the Wi-Fi \
        router, which the Wi-Fi menu calls Tx Rate. It is not the speed of your internet \
        connection, which is often much lower. A strong signal to a new router gives hundreds or \
        thousands of megabits each second. The link speed goes down when the signal is weak or the \
        channel is noisy, and it can also drop for a moment while the Mac sends nothing. Divide it \
        by 8 for megabytes: 800 Mbps is at most about 100 MB each second.",
    unit: Unit::Mbps,
    levels: None,
};
