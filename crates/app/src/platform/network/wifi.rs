//! Wi-Fi details from CoreWLAN, and Location permission from CoreLocation:
//! macOS gives the Wi-Fi network name (SSID) only to Apps that may use
//! Location.
//!
//! One reading takes about 6 ms, nearly all of it waiting for macOS's Wi-Fi
//! service (0.3 ms of CPU time in ChiBeChi, measured on macOS 27.3). So
//! ChiBeChi reads Wi-Fi only while the Network page watches it, and at most
//! once every [`REFRESH`].

use std::net::IpAddr;
use std::time::{Duration, Instant};

use chibechi_core::{Band, Channel, LocationPermission, Unavailable, Value, WiFi, read_is_due};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

#[link(name = "CoreWLAN", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreLocation", kind = "framework")]
unsafe extern "C" {}

/// How long a Wi-Fi reading stays the newest before it is read again.
const REFRESH: Duration = Duration::from_secs(3);

/// Reads Wi-Fi details while they are watched, and asks for Location
/// permission.
pub(super) struct WiFiReader {
    watching: bool,
    /// The newest reading, and when it was read.
    newest: Option<(Instant, Value<Option<WiFi>>)>,
    /// Made the first time Location permission is read.
    location: Option<LocationManager>,
}

impl WiFiReader {
    pub(super) fn new() -> Self {
        Self {
            watching: false,
            newest: None,
            location: None,
        }
    }

    /// Whether [`WiFiReader::read`] reads Wi-Fi. Turning it off forgets the
    /// newest reading.
    pub(super) fn watch(&mut self, watch: bool) {
        self.watching = watch;
        if !watch {
            self.newest = None;
        }
    }

    /// The Wi-Fi network while watched: the newest reading, read again when
    /// it is [`REFRESH`] old. `addresses` are the IP addresses of every
    /// interface, by interface name.
    pub(super) fn read(
        &mut self,
        addresses: &Result<Vec<(String, IpAddr)>, Unavailable>,
    ) -> Value<Option<WiFi>> {
        if !self.watching {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        if let Some((read_at, wifi)) = &self.newest
            && !read_is_due(read_at.elapsed(), REFRESH)
        {
            return wifi.clone();
        }
        // CoreWLAN gives some objects autoreleased, and Samples may be taken
        // on a thread with no pool of its own.
        let wifi = autoreleasepool(|_| self.read_now(addresses));
        self.newest = Some((Instant::now(), wifi.clone()));
        wifi
    }

    /// Asks macOS for Location permission. macOS shows its dialog only if
    /// the user was never asked.
    pub(super) fn request_location_permission(&mut self) {
        let manager = self.location_manager();
        // SAFETY: `manager` is a CLLocationManager, which has this method
        // since macOS 10.15.
        unsafe {
            let () = msg_send![&*manager.0, requestWhenInUseAuthorization];
        }
    }

    fn read_now(
        &mut self,
        addresses: &Result<Vec<(String, IpAddr)>, Unavailable>,
    ) -> Value<Option<WiFi>> {
        // SAFETY: ChiBeChi links CoreWLAN, so the class exists, and each
        // message below is a CoreWLAN method with the return type written
        // (NSInteger is `isize`, BOOL is `bool`).
        let interface: Option<Retained<AnyObject>> = unsafe {
            let client: Option<Retained<AnyObject>> =
                msg_send![class!(CWWiFiClient), sharedWiFiClient];
            match client {
                Some(client) => msg_send![&*client, interface],
                None => return os_error("CoreWLAN gave no Wi-Fi client"),
            }
        };
        // A Mac without Wi-Fi hardware has no Wi-Fi interface.
        let Some(interface) = interface else {
            return Value::Available(None);
        };
        // SAFETY: as above.
        let (powered, channel): (bool, Option<Retained<AnyObject>>) = unsafe {
            (
                msg_send![&*interface, powerOn],
                msg_send![&*interface, wlanChannel],
            )
        };
        // Wi-Fi is off, or on without a network: CoreWLAN gives a channel
        // only while the Mac takes part in a network.
        let (true, Some(channel)) = (powered, channel) else {
            return Value::Available(None);
        };
        // SAFETY: as above. `interfaceName` is an NSString.
        let Some(id) = (unsafe { ns_string(msg_send![&*interface, interfaceName]) }) else {
            return os_error("CoreWLAN gave no interface name");
        };
        // SAFETY: as above.
        let (signal, noise, link_speed): (isize, isize, f64) = unsafe {
            (
                msg_send![&*interface, rssiValue],
                msg_send![&*interface, noiseMeasurement],
                msg_send![&*interface, transmitRate],
            )
        };
        let location_permission = self.location_permission();
        let network_name = if location_permission == LocationPermission::Allowed {
            // SAFETY: as above. `ssid` is an NSString.
            match unsafe { ns_string(msg_send![&*interface, ssid]) } {
                Some(name) => Value::Available(name),
                None => os_error("CoreWLAN gave no network name"),
            }
        } else {
            Value::Unavailable(Unavailable::NeedsLocationPermission)
        };
        let ip_addresses = match addresses {
            Ok(addresses) => Value::Available(
                addresses
                    .iter()
                    .filter(|(name, _)| *name == id)
                    .map(|(_, ip)| *ip)
                    .collect(),
            ),
            Err(reason) => Value::Unavailable(reason.clone()),
        };

        Value::Available(Some(WiFi {
            interface_id: id,
            signal_dbm: measured(signal as f64),
            noise_dbm: measured(noise as f64),
            link_speed_mbps: measured(link_speed),
            // SAFETY: `channel` is a CWChannel.
            channel: unsafe { channel_of(&channel) },
            ip_addresses,
            network_name,
            location_permission,
        }))
    }

    /// Whether ChiBeChi may use Location. Reading it shows no dialog.
    fn location_permission(&mut self) -> LocationPermission {
        // SAFETY: ChiBeChi links CoreLocation, so the class exists, and
        // this class method returns a BOOL.
        let enabled: bool =
            unsafe { msg_send![class!(CLLocationManager), locationServicesEnabled] };
        if !enabled {
            return LocationPermission::ServicesOff;
        }
        let manager = self.location_manager();
        // SAFETY: `manager` is a CLLocationManager, whose
        // `authorizationStatus` (macOS 11) is a CLAuthorizationStatus, an
        // `int`.
        let status: i32 = unsafe { msg_send![&*manager.0, authorizationStatus] };
        match status {
            1 => LocationPermission::Restricted,
            2 => LocationPermission::Denied,
            // Authorized always, or when in use.
            3 | 4 => LocationPermission::Allowed,
            // Not determined, or a status newer than ChiBeChi.
            _ => LocationPermission::NotAsked,
        }
    }

    fn location_manager(&mut self) -> &LocationManager {
        self.location.get_or_insert_with(LocationManager::new)
    }
}

/// A CoreLocation manager. The reader keeps one, so a dialog it asked for
/// stays up until the user answers.
struct LocationManager(Retained<AnyObject>);

impl LocationManager {
    fn new() -> Self {
        // SAFETY: ChiBeChi links CoreLocation, so the class exists, and
        // `new` returns a CLLocationManager the caller owns.
        let manager: Retained<AnyObject> = unsafe { msg_send![class!(CLLocationManager), new] };
        Self(manager)
    }
}

// SAFETY: ChiBeChi sets no delegate, so CoreLocation never calls back on the
// thread that made the manager. ChiBeChi only reads its status and asks for
// permission, from one thread at a time (`WiFiReader` is not `Sync`). This
// lets a Sample be taken off the main thread.
unsafe impl Send for LocationManager {}

/// The channel of a CWChannel.
///
/// # Safety
///
/// `channel` must be a CWChannel.
unsafe fn channel_of(channel: &AnyObject) -> Value<Channel> {
    // SAFETY: the caller passes a CWChannel, whose number, band and width
    // are NSIntegers.
    let (number, band, width): (isize, isize, isize) = unsafe {
        (
            msg_send![channel, channelNumber],
            msg_send![channel, channelBand],
            msg_send![channel, channelWidth],
        )
    };
    let Some(number) = u32::try_from(number).ok().filter(|number| *number > 0) else {
        return os_error("CoreWLAN gave no channel number");
    };
    Value::Available(Channel {
        number,
        // CWChannelBand.
        band: match band {
            1 => Some(Band::TwoPointFour),
            2 => Some(Band::Five),
            3 => Some(Band::Six),
            _ => None,
        },
        // CWChannelWidth.
        width_mhz: match width {
            1 => Some(20),
            2 => Some(40),
            3 => Some(80),
            4 => Some(160),
            _ => None,
        },
    })
}

/// The text of an NSString, which is a CFString (toll-free bridged).
///
/// # Safety
///
/// `string` must be `None` or an NSString.
unsafe fn ns_string(string: Option<Retained<AnyObject>>) -> Option<String> {
    let string = string?;
    // SAFETY: the caller passes an NSString, which is a valid CFString.
    unsafe { super::string(Retained::as_ptr(&string).cast()) }
}

/// A CoreWLAN measurement. CoreWLAN gives 0 when it has none, which is no
/// real signal, noise or link speed.
fn measured(value: f64) -> Value<f64> {
    if value == 0.0 {
        os_error("CoreWLAN gave no reading")
    } else {
        Value::Available(value)
    }
}

fn os_error<T>(error: &str) -> Value<T> {
    Value::Unavailable(Unavailable::MacOsError(error.to_owned()))
}
