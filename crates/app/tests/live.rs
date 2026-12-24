//! Live suite: the core API against the real Platform on this Mac.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use chibechi::platform::MacPlatform;
use chibechi_core::{
    InterfaceKind, LocationPermission, Monitor, NetworkName, NetworkSpeed, NetworkTotal, Process,
    TimeRange, Unavailable, Value,
};

#[test]
fn total_cpu_is_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // macOS adds CPU ticks in bursts, with gaps of up to about a second, so
    // a Sample right after another may have no ticks to measure yet.
    let percent = (0..30)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(100));
            monitor.take_sample();
            let points = monitor.total_cpu(TimeRange::Live).unwrap();
            points.last().unwrap().value.available().copied()
        })
        .expect("a later Sample measures total CPU load");

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    assert!(
        (0.0..=100.0).contains(&percent),
        "{percent}% is out of range"
    );
}

#[test]
fn every_running_process_appears_including_protected_processes() {
    let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let processes = monitor.processes().unwrap();
    let find = |pid: u32| -> &Process {
        processes
            .iter()
            .find(|process| process.pid == pid)
            .unwrap_or_else(|| panic!("PID {pid} is missing"))
    };

    let sleep = find(child.id());
    assert_eq!(sleep.name, "sleep");
    assert_eq!(sleep.path, Value::Available(String::from("/bin/sleep")));

    // This test's own Process is fully measured.
    let own = find(std::process::id());
    assert_eq!(own.user, sleep.user);
    let cpu = *own.cpu_percent.available().expect("own CPU is measured");
    assert!(cpu >= 0.0, "{cpu}%");
    assert!(*own.memory_bytes.available().expect("own memory") > 1_000_000.0);
    assert!(*own.threads.available().expect("own threads") >= 1.0);
    for value in [&own.download_bytes_per_second, &own.upload_bytes_per_second] {
        assert!(*value.available().expect("own network use is measured") >= 0.0);
    }

    // launchd is a Protected Process: its name, user and path are known, but
    // macOS hides its usage without the Helper.
    let launchd = find(1);
    assert_eq!(launchd.name, "launchd");
    assert_eq!(launchd.user, "root");
    assert_eq!(
        launchd.path,
        Value::Available(String::from("/sbin/launchd"))
    );
    for value in [
        &launchd.cpu_percent,
        &launchd.memory_bytes,
        &launchd.threads,
        &launchd.download_bytes_per_second,
        &launchd.upload_bytes_per_second,
    ] {
        assert_eq!(value, &Value::Unavailable(Unavailable::NeedsHelper));
    }

    // kernel_task has no executable file, so it is named by its short name.
    let kernel_task = find(0);
    assert_eq!(kernel_task.name, "kernel_task");
    assert_eq!(kernel_task.user, "root");

    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn connected_network_interfaces_show_their_speed_from_the_second_sample_without_loopback() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let interfaces = monitor.network_interfaces().unwrap();

    for traffic in &interfaces {
        let interface = traffic.interface;
        assert!(
            !interface.id.starts_with("lo"),
            "{} is loopback",
            interface.id
        );
        assert!(!interface.name.is_empty());
        for speed in NetworkSpeed::ALL {
            let value = traffic.speed(speed).available().copied();
            assert!(
                value.is_some_and(|value| value >= 0.0),
                "{}: {value:?}",
                interface.id
            );
        }
        for total in NetworkTotal::ALL {
            assert!(
                traffic.total(total).available().is_some(),
                "{}",
                interface.id
            );
        }
    }
    for total in NetworkTotal::ALL {
        assert!(monitor.network_total(total).available().is_some());
    }
}

#[test]
fn own_process_upload_counts_what_it_sends_to_the_network_but_not_loopback() {
    const LOOPBACK_BYTES: usize = 1_000_000;
    const NETWORK_BYTES: usize = 64_000;
    let started = Instant::now();
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();

    // 1 MB to another socket of this Process, over loopback.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    let writer = thread::spawn(move || client.write_all(&vec![0; LOOPBACK_BYTES]).unwrap());
    let mut received = Vec::new();
    server.read_to_end(&mut received).unwrap();
    writer.join().unwrap();
    assert_eq!(received.len(), LOOPBACK_BYTES);
    // 64 KB over the network, to TEST-NET-1 (RFC 5737), which no host
    // answers. It fails on a Mac with no network.
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    let sent_to_network =
        (0..NETWORK_BYTES / 8_000).all(|_| udp.send_to(&[0; 8_000], "192.0.2.1:9").is_ok());
    thread::sleep(Duration::from_millis(300));
    // A Sample can be taken on another thread, as a background sampler does.
    let monitor = thread::spawn(move || {
        monitor.take_sample();
        monitor
    })
    .join()
    .unwrap();
    let elapsed = started.elapsed().as_secs_f64();

    let processes = monitor.processes().unwrap();
    let own = processes
        .iter()
        .find(|process| process.pid == std::process::id())
        .unwrap();
    let upload = *own.upload_bytes_per_second.available().unwrap();
    // The speed is over the time between the two Samples, which is shorter
    // than `elapsed`, so this is the most it can have counted.
    let counted = upload * elapsed;
    assert!(
        counted < LOOPBACK_BYTES as f64,
        "loopback was counted: {counted}"
    );
    if sent_to_network {
        assert!(counted >= NETWORK_BYTES as f64, "{counted} bytes counted");
    }
}

/// Reads Wi-Fi but never opens the network-name section, so it only reads
/// whether ChiBeChi may use Location and never asks: macOS shows no dialog.
/// The messages never print the Wi-Fi details, which hold personal data.
#[test]
fn wifi_details_are_read_only_while_watched_and_the_name_waits_for_location_permission() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));

    monitor.watch_wifi(true);
    monitor.take_sample();
    let Some(wifi) = monitor.wifi().unwrap().cloned() else {
        // Wi-Fi is off or not connected on this Mac: the section is hidden.
        assert_eq!(monitor.network_name(), None);
        return;
    };

    let signal = *wifi.signal_dbm.available().expect("signal strength");
    assert!((-120.0..0.0).contains(&signal), "{signal} dBm");
    if let Some(noise) = wifi.noise_dbm.available() {
        assert!((-130.0..0.0).contains(noise), "{noise} dBm");
    }
    if let Some(speed) = wifi.link_speed_mbps.available() {
        assert!(*speed > 0.0, "{speed} Mbps");
    }
    assert!(wifi.channel.available().expect("channel").number > 0);
    let interfaces = monitor.network_interfaces().unwrap();
    if let Some(traffic) = interfaces
        .iter()
        .find(|traffic| traffic.interface.id == wifi.interface_id)
    {
        assert_eq!(traffic.interface.kind, InterfaceKind::WiFi);
        let addresses = wifi.ip_addresses.available().expect("IP addresses");
        assert!(
            !addresses.is_empty(),
            "a connected interface has an address"
        );
        assert!(addresses.iter().all(|ip| !ip.is_loopback()));
    }
    if wifi.location_permission != LocationPermission::Allowed {
        assert_eq!(
            wifi.network_name,
            Value::Unavailable(Unavailable::NeedsLocationPermission)
        );
    }
    assert!(
        matches!(monitor.network_name(), Some(NetworkName::Closed { .. })),
        "the section stays closed until the user opens it"
    );

    // Read at most every few seconds: a Sample right after shows the same
    // reading.
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();
    assert!(
        monitor.wifi().unwrap() == Some(&wifi),
        "read again too soon"
    );

    monitor.watch_wifi(false);
    monitor.take_sample();
    assert_eq!(monitor.wifi(), Err(Unavailable::NeedsEarlierSample));
}
