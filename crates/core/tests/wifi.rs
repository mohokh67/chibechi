//! The Network page's Wi-Fi section through the core API with a
//! FakePlatform: signal strength, noise, link speed, channel, IP addresses,
//! the network name and the Location permission it needs.
//!
//! The Samples are built here, never recorded: a Sample file never holds
//! Wi-Fi details, because the IP addresses and the network name are personal
//! data. The values are shaped like a reading on macOS 27.3 (Wi-Fi on en1,
//! channel 48 at 5 GHz and 80 MHz), with documentation addresses
//! (192.0.2.0/24 and 2001:db8::/32) instead of real ones.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Band, Channel, FakePlatform, Level, LocationPermission, Monitor, NameMissing, Network,
    NetworkName, Sample, SettingsPane, Timestamp, Unavailable, Value, WIFI_CHANNEL,
    WIFI_IP_ADDRESSES, WIFI_NETWORK_NAME, WiFi, WiFiMetric, read_sample_file, write_sample_line,
};

/// A Wi-Fi network as macOS gives it with `permission`: the network name
/// only when it is allowed.
fn wifi(permission: LocationPermission) -> WiFi {
    WiFi {
        interface_id: String::from("en1"),
        signal_dbm: Value::Available(-57.0),
        noise_dbm: Value::Available(-96.0),
        link_speed_mbps: Value::Available(1_200.0),
        channel: Value::Available(Channel {
            number: 48,
            band: Some(Band::Five),
            width_mhz: Some(80),
        }),
        ip_addresses: Value::Available(vec![
            "192.0.2.10".parse().unwrap(),
            "2001:db8::10".parse().unwrap(),
        ]),
        network_name: match permission {
            LocationPermission::Allowed => Value::Available(String::from("Home")),
            _ => Value::Unavailable(Unavailable::NeedsLocationPermission),
        },
        location_permission: permission,
    }
}

fn sample(seconds: u64, wifi: Value<Option<WiFi>>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
        cpu: Default::default(),
        gpu: Default::default(),
        disk: Default::default(),
        processes: Value::Available(Vec::new()),
        memory: Default::default(),
        network: Network {
            interfaces: Value::Available(Vec::new()),
            wifi,
        },
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Default::default(),
        sockets: Default::default(),
    }
}

/// `count` Samples, one each second, with the Wi-Fi network `wifi`.
fn samples(count: u64, wifi: &WiFi) -> Vec<Sample> {
    (1..=count)
        .map(|seconds| sample(seconds, Value::Available(Some(wifi.clone()))))
        .collect()
}

/// A Monitor that watches Wi-Fi, as the Network page does, after one Sample.
fn watching(samples: Vec<Sample>) -> Monitor<FakePlatform> {
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.watch_wifi(true);
    monitor.take_sample();
    monitor
}

#[test]
fn wifi_details_are_read_only_while_the_network_page_watches_them() {
    let home = wifi(LocationPermission::Allowed);
    let mut monitor = Monitor::new(FakePlatform::new(samples(4, &home)));

    monitor.take_sample();
    assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));

    monitor.watch_wifi(true);
    monitor.take_sample();
    assert_eq!(monitor.wifi(), Ok(Some(&home)));

    monitor.watch_wifi(false);
    assert_eq!(
        monitor.wifi(),
        Err(Unavailable::NeedsEarlierSample),
        "leaving the page forgets them at once"
    );
    assert_eq!(monitor.network_name(), None);
    monitor.take_sample();
    assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));
}

#[test]
fn the_wifi_section_shows_signal_noise_link_speed_channel_and_ip_addresses() {
    let monitor = watching(samples(1, &wifi(LocationPermission::NotAsked)));

    let wifi = monitor.wifi().unwrap().expect("Wi-Fi is in use");

    let shown: Vec<_> = WiFiMetric::ALL
        .iter()
        .map(|metric| {
            let value = metric.value(wifi);
            (
                metric.metric().name,
                metric.metric().format(value),
                metric.metric().level(value),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (
                "Signal strength",
                String::from("-57 dBm"),
                Some(Level::Green)
            ),
            ("Noise", String::from("-96 dBm"), Some(Level::Green)),
            ("Link speed", String::from("1,200 Mbps"), None),
        ]
    );
    assert_eq!(
        wifi.channel.available().unwrap().text(),
        "48 (5 GHz, 80 MHz)"
    );
    let addresses: Vec<String> = wifi
        .ip_addresses
        .available()
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(addresses, ["192.0.2.10", "2001:db8::10"]);
}

#[test]
fn the_wifi_section_is_hidden_when_wifi_is_not_in_use() {
    let monitor = watching(vec![sample(1, Value::Available(None))]);

    assert_eq!(monitor.wifi(), Ok(None));
    assert_eq!(monitor.network_name(), None);
}

#[test]
fn location_permission_is_asked_only_when_the_user_opens_the_network_name_section() {
    let not_asked = wifi(LocationPermission::NotAsked);
    let mut all = samples(4, &not_asked);
    all.push(sample(
        5,
        Value::Available(Some(wifi(LocationPermission::Allowed))),
    ));
    let mut monitor = watching(all);
    monitor.take_sample();
    monitor.take_sample();

    assert_eq!(monitor.platform().location_requests(), 0);
    assert_eq!(
        monitor.network_name(),
        Some(NetworkName::Closed {
            asks_permission: true
        })
    );

    monitor.show_network_name(true);
    assert_eq!(monitor.platform().location_requests(), 1);
    assert_eq!(
        monitor.network_name(),
        Some(NetworkName::Missing(NameMissing::Asked))
    );

    // While the user has not answered, ChiBeChi does not ask again: not on
    // a new Sample, and not when the section opens again.
    monitor.take_sample();
    monitor.show_network_name(false);
    assert_eq!(
        monitor.network_name(),
        Some(NetworkName::Closed {
            asks_permission: false
        })
    );
    monitor.show_network_name(true);
    assert_eq!(monitor.platform().location_requests(), 1);

    // The user allowed it.
    monitor.take_sample();
    assert_eq!(monitor.network_name(), Some(NetworkName::Shown("Home")));
    assert_eq!(monitor.platform().location_requests(), 1);
}

#[test]
fn a_closed_network_name_section_never_shows_the_name_even_when_allowed() {
    let monitor = watching(samples(1, &wifi(LocationPermission::Allowed)));

    assert_eq!(
        monitor.network_name(),
        Some(NetworkName::Closed {
            asks_permission: false
        })
    );
}

#[test]
fn a_denied_permission_explains_why_the_name_is_missing_and_links_to_location_services() {
    let mut monitor = watching(samples(1, &wifi(LocationPermission::Denied)));

    monitor.show_network_name(true);

    assert_eq!(monitor.platform().location_requests(), 0);
    let Some(NetworkName::Missing(missing)) = monitor.network_name() else {
        panic!("the name is missing");
    };
    assert_eq!(missing, NameMissing::Denied);
    let explanation = missing.explanation();
    assert!(
        explanation.contains("only to Apps that may use Location"),
        "{explanation}"
    );
    assert!(explanation.contains("System Settings"), "{explanation}");
    assert_eq!(
        missing.settings_pane(),
        Some(SettingsPane::LocationServices)
    );
}

#[test]
fn with_location_services_off_or_restricted_the_section_says_so_and_asks_nothing() {
    for (permission, missing, pane) in [
        (
            LocationPermission::ServicesOff,
            NameMissing::LocationServicesOff,
            Some(SettingsPane::LocationServices),
        ),
        (
            LocationPermission::Restricted,
            NameMissing::Restricted,
            None,
        ),
    ] {
        let mut monitor = watching(samples(1, &wifi(permission)));

        monitor.show_network_name(true);

        assert_eq!(monitor.platform().location_requests(), 0, "{permission:?}");
        assert_eq!(
            monitor.network_name(),
            Some(NetworkName::Missing(missing.clone()))
        );
        assert_eq!(missing.settings_pane(), pane, "{permission:?}");
        assert!(
            missing.explanation().contains("Location"),
            "{}",
            missing.explanation()
        );
    }
}

#[test]
fn an_allowed_name_that_macos_does_not_give_shows_the_reason() {
    let reason = Unavailable::MacOsError(String::from("CoreWLAN gave no network name"));
    let wifi = WiFi {
        network_name: Value::Unavailable(reason.clone()),
        ..wifi(LocationPermission::Allowed)
    };
    let mut monitor = watching(samples(1, &wifi));

    monitor.show_network_name(true);

    let missing = NameMissing::Unavailable(reason.clone());
    assert_eq!(
        monitor.network_name(),
        Some(NetworkName::Missing(missing.clone()))
    );
    assert_eq!(missing.explanation(), reason.text());
    assert_eq!(missing.settings_pane(), None);
}

#[test]
fn the_location_services_link_is_a_fixed_system_settings_address() {
    let pane = SettingsPane::LocationServices;

    assert_eq!(pane.name(), "Location Services");
    assert_eq!(
        pane.url(),
        "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices"
    );
}

#[test]
fn signal_and_noise_tooltips_say_what_a_good_and_a_bad_value_is() {
    let signal = WiFiMetric::Signal.metric();
    let noise = WiFiMetric::Noise.metric();

    assert!(signal.summary.contains("-67 dBm or more is good"));
    assert!(signal.summary.contains("below -80 dBm"));
    assert!(noise.summary.contains("under -85 dBm is quiet"));
    assert!(noise.summary.contains("-75 dBm or more"));
    let legend = |metric: &chibechi_core::Metric| metric.legend().unwrap().map(|(_, text)| text);
    assert_eq!(
        legend(signal),
        [
            "Good: -67 dBm or more",
            "Weak: -80 dBm to -67 dBm",
            "Very weak: under -80 dBm"
        ]
    );
    assert_eq!(
        legend(noise),
        [
            "Quiet: under -85 dBm",
            "Noisy: -85 dBm to -75 dBm",
            "Very noisy: -75 dBm or more"
        ]
    );
}

#[test]
fn a_weaker_signal_and_more_noise_get_worse_levels() {
    let signal = WiFiMetric::Signal.metric();
    for (dbm, level) in [
        (-40.0, Level::Green),
        (-67.0, Level::Green),
        (-67.5, Level::Yellow),
        (-80.0, Level::Yellow),
        (-81.0, Level::Red),
    ] {
        assert_eq!(signal.level(&Value::Available(dbm)), Some(level), "{dbm}");
    }
    let noise = WiFiMetric::Noise.metric();
    for (dbm, level) in [
        (-96.0, Level::Green),
        (-85.0, Level::Yellow),
        (-76.0, Level::Yellow),
        (-75.0, Level::Red),
    ] {
        assert_eq!(noise.level(&Value::Available(dbm)), Some(level), "{dbm}");
    }
}

#[test]
fn an_unavailable_wifi_value_reads_as_unavailable_with_its_reason_not_zero() {
    let reason = Unavailable::MacOsError(String::from("CoreWLAN gave no reading"));
    for metric in WiFiMetric::ALL.map(WiFiMetric::metric) {
        let value = Value::Unavailable(reason.clone());
        assert_eq!(metric.format(&value), reason.text(), "{}", metric.name);
        assert_eq!(metric.level(&value), None);
    }
    assert_eq!(
        Unavailable::NeedsLocationPermission.text(),
        "Unavailable: needs Location permission"
    );
}

#[test]
fn a_channel_leaves_out_what_macos_does_not_say() {
    let channel = |band, width_mhz| Channel {
        number: 11,
        band,
        width_mhz,
    };

    assert_eq!(channel(None, None).text(), "11");
    assert_eq!(
        channel(Some(Band::TwoPointFour), None).text(),
        "11 (2.4 GHz)"
    );
    assert_eq!(channel(None, Some(20)).text(), "11 (20 MHz)");
    assert_eq!(
        channel(Some(Band::Six), Some(160)).text(),
        "11 (6 GHz, 160 MHz)"
    );
}

#[test]
fn a_sample_file_never_holds_wifi_details() {
    let saved = sample(1, Value::Available(Some(wifi(LocationPermission::Allowed))));
    let mut file = Vec::new();

    write_sample_line(&mut file, &saved).unwrap();

    let text = String::from_utf8(file.clone()).unwrap();
    for personal in ["192.0.2.10", "2001:db8::10", "Home", "en1"] {
        assert!(!text.contains(personal), "{personal} was saved: {text}");
    }
    let read = read_sample_file(&file[..]).unwrap();
    assert_eq!(
        read[0].network.wifi,
        Value::Unavailable(Unavailable::NotRecorded)
    );
}

#[test]
fn every_wifi_metric_and_field_has_a_one_sentence_summary_and_a_longer_explanation() {
    let metrics = WiFiMetric::ALL.map(|metric| {
        let metric = metric.metric();
        (metric.name, metric.summary, metric.explanation)
    });
    let fields = [WIFI_CHANNEL, WIFI_IP_ADDRESSES, WIFI_NETWORK_NAME]
        .map(|field| (field.name, field.summary, field.explanation));
    for (name, summary, explanation) in metrics.into_iter().chain(fields) {
        assert!(summary.ends_with('.'), "{summary}");
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the hover tooltip is one sentence: {summary}"
        );
        assert!(explanation.len() > summary.len(), "{name}");
    }
}
