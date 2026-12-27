//! The Overview through the core API, with a FakePlatform: the values each
//! tile shows and the plain-sentence summary of the Mac now. Samples are
//! built here from an empty Sample, so each test sets only what it is about;
//! everything else reads as not recorded.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    FakePlatform, InterfaceKind, MemoryPressure, Monitor, Network, NetworkInterface, Process,
    ProgramVolume, Sample, Tile, Timestamp, Unavailable, Value, read_sample_file,
};

const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const CHROME_HELPER: &str = "/Applications/Google Chrome.app/Contents/Frameworks/\
                             Google Chrome Framework.framework/Versions/1/Helpers/\
                             Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
const SAFARI: &str = "/Applications/Safari.app/Contents/MacOS/Safari";
const PYTHON: &str = "/opt/homebrew/bin/python3";
const WINDOW_SERVER: &str =
    "/System/Library/PrivateFrameworks/SkyLight.framework/Versions/A/Resources/WindowServer";

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// A Monitor that has taken one Sample: an empty Sample with `change` made
/// to it.
fn monitor_after(change: impl FnOnce(&mut Sample)) -> Monitor<FakePlatform> {
    let mut sample = read_sample_file(&b"{\"timestamp\":1798125121253}"[..])
        .unwrap()
        .remove(0);
    change(&mut sample);
    let mut monitor = Monitor::new(FakePlatform::new(vec![sample]));
    monitor.take_sample();
    monitor
}

/// A Mac with 32 GB of memory where nothing happens: every part idle,
/// memory pressure normal, a cool chip and no Processes.
fn calm(sample: &mut Sample) {
    sample.cpu.total_load_percent = Value::Available(4.0);
    sample.memory.physical_bytes = Value::Available(32.0 * GB);
    sample.memory.app_bytes = Value::Available(8.0 * GB);
    sample.memory.wired_bytes = Value::Available(3.0 * GB);
    sample.memory.compressed_bytes = Value::Available(1.0 * GB);
    sample.memory.pressure = Value::Available(MemoryPressure::Normal);
    sample.gpu.load_percent = Value::Available(1.0);
    sample.disk.read_bytes_per_second = Value::Available(200_000.0);
    sample.disk.write_bytes_per_second = Value::Available(300_000.0);
    sample.network = wifi(20_000.0, 5_000.0);
    sample.sensors.chip_temperature = Value::Available(45.0);
    sample.sensors.system_power = Value::Available(6.5);
    sample.processes = Value::Available(Vec::new());
}

/// A network of one Wi-Fi interface with these speeds, in bytes per second.
fn wifi(download: f64, upload: f64) -> Network {
    Network {
        interfaces: Value::Available(vec![NetworkInterface {
            id: "en0".into(),
            name: "Wi-Fi".into(),
            kind: InterfaceKind::WiFi,
            received_bytes: Value::Available(1e9),
            sent_bytes: Value::Available(1e8),
            download_bytes_per_second: Value::Available(download),
            upload_bytes_per_second: Value::Available(upload),
        }]),
        ..Default::default()
    }
}

/// A Process of the current user that macOS holds responsible for itself,
/// using `cpu` percent and `memory` bytes.
fn process(pid: u32, path: &str, cpu: f64, memory: f64) -> Process {
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: path.rsplit('/').next().unwrap().into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(path.into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: Value::Available(Timestamp::from(
            UNIX_EPOCH + Duration::from_secs(pid.into()),
        )),
        cpu_percent: Value::Available(cpu),
        memory_bytes: Value::Available(memory),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(8.0),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// Google Chrome (its own Process and a helper, which count together) and
/// Safari, using these amounts of CPU and memory.
fn browsers(chrome: [(f64, f64); 2], safari: (f64, f64)) -> Vec<Process> {
    vec![
        process(600, CHROME, chrome[0].0, chrome[0].1),
        Process {
            responsible_pid: Value::Available(600),
            ..process(601, CHROME_HELPER, chrome[1].0, chrome[1].1)
        },
        process(700, SAFARI, safari.0, safari.1),
    ]
}

/// What each tile shows, as the user reads it: the metric's name and value.
fn tiles(monitor: &Monitor<FakePlatform>) -> Vec<(&'static str, Vec<(&'static str, String)>)> {
    Tile::ALL
        .into_iter()
        .map(|tile| {
            let values = monitor
                .tile(tile)
                .into_iter()
                .map(|shown| (shown.metric.name, shown.metric.format(&shown.value)))
                .collect();
            (tile.name(), values)
        })
        .collect()
}

#[test]
fn each_tile_shows_the_main_values_of_its_part_of_the_mac() {
    let monitor = monitor_after(calm);

    assert_eq!(
        tiles(&monitor),
        [
            ("CPU", vec![("Total CPU load", "4.0%".into())]),
            (
                "Memory",
                vec![
                    ("Memory pressure", "Normal".into()),
                    ("Memory used", "12.00 GB".into()),
                ]
            ),
            ("GPU", vec![("GPU load", "1.0%".into())]),
            (
                "Disk",
                vec![
                    ("Disk read speed", "200 KB/s".into()),
                    ("Disk write speed", "300 KB/s".into()),
                ]
            ),
            (
                "Network",
                vec![
                    ("Download speed", "20 KB/s".into()),
                    ("Upload speed", "5 KB/s".into()),
                ]
            ),
            (
                "Sensors",
                vec![
                    ("Chip temperature", "45°C".into()),
                    ("Whole Mac power", "6.5 W".into()),
                ]
            ),
        ]
    );
}

#[test]
fn before_the_first_sample_tiles_are_unavailable_not_zero() {
    let monitor = Monitor::new(FakePlatform::new(Vec::new()));

    for tile in Tile::ALL {
        for shown in monitor.tile(tile) {
            assert_eq!(
                shown.value,
                Value::Unavailable(Unavailable::NeedsEarlierSample),
                "{}",
                shown.metric.name
            );
        }
    }
    assert_eq!(monitor.summary(), "ChiBeChi has not taken a Sample yet.");
}

#[test]
fn a_calm_mac_says_every_part_is_idle() {
    let monitor = monitor_after(calm);

    assert_eq!(
        monitor.summary(),
        "The CPU, GPU, disk and network are idle."
    );
}

#[test]
fn the_summary_names_the_app_that_uses_the_most_cpu_and_its_part_of_memory() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.cpu.total_load_percent = Value::Available(72.0);
        sample.memory.pressure = Value::Available(MemoryPressure::Warning);
        // Google Chrome: 150% + 30% CPU and 10 + 2.16 GB, 38% of 32 GB.
        // Safari uses more CPU than either Chrome Process alone.
        sample.processes = Value::Available(browsers(
            [(150.0, 10.0 * GB), (30.0, 2.16 * GB)],
            (160.0, 1.0 * GB),
        ));
    });

    assert_eq!(
        monitor.summary(),
        "The CPU is busy (72.0%). Google Chrome uses the most CPU. Memory pressure is high. \
         Google Chrome uses 38% of memory. The GPU, disk and network are idle."
    );
}

#[test]
fn a_memory_share_that_counts_a_process_read_less_often_says_so() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.memory.pressure = Value::Available(MemoryPressure::Warning);
        let mut processes = browsers([(0.0, 10.0 * GB), (0.0, 2.16 * GB)], (0.0, 1.0 * GB));
        // The Chrome helper is idle: its memory is from a read 3 s earlier.
        processes[1].idle_read_at = Some(Timestamp::from(
            UNIX_EPOCH + Duration::from_millis(1798125118253),
        ));
        sample.processes = Value::Available(processes);
    });

    assert_eq!(
        monitor.summary(),
        "Memory pressure is high. Google Chrome uses 38% of memory. Counts a Process read less \
         often: ChiBeChi reads a Process that uses no CPU only once every 5 seconds, to save \
         CPU time, so this can be up to 5 seconds old. The CPU, GPU, disk and network are idle."
    );
}

#[test]
fn sensors_read_less_often_say_so_on_their_tile_and_in_the_summary() {
    let hot = |sample: &mut Sample| {
        calm(sample);
        sample.sensors.chip_temperature = Value::Available(99.0);
    };
    let fresh = monitor_after(hot);
    let kept = monitor_after(|sample| {
        hot(sample);
        sample.sensors.slow_read_at = Some(Timestamp::from(
            UNIX_EPOCH + Duration::from_millis(1798125118253),
        ));
    });

    assert_eq!(fresh.tile_note(Tile::Sensors), None);
    assert!(fresh.summary().contains(" (99°C)."), "{}", fresh.summary());
    for tile in Tile::ALL {
        let note = kept.tile_note(tile);
        assert_eq!(note.is_some(), tile == Tile::Sensors, "{tile:?}: {note:?}");
    }
    assert_eq!(
        kept.tile_note(Tile::Sensors).unwrap(),
        "Read every 5 seconds while the Sensors page is closed, to save CPU time."
    );
    assert!(
        kept.summary().contains(" (99°C, up to 5 seconds old)."),
        "{}",
        kept.summary()
    );
}

#[test]
fn the_biggest_memory_user_is_named_only_while_memory_pressure_is_high() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        // Google Chrome uses 38% of 32 GB, but memory pressure is normal.
        sample.processes = Value::Available(browsers(
            [(0.5, 10.0 * GB), (0.1, 2.16 * GB)],
            (0.2, 1.0 * GB),
        ));
    });

    assert_eq!(
        monitor.summary(),
        "The CPU, GPU, disk and network are idle."
    );
}

#[test]
fn in_limited_mode_the_cpu_user_is_named_among_the_processes_chibechi_can_read() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.cpu.total_load_percent = Value::Available(25.0);
        sample.processes = Value::Available(vec![
            process(900, PYTHON, 40.0, 0.2 * GB),
            // Without the Helper, macOS hides the CPU use of other users'
            // Processes, and WindowServer may use more than python3.
            Process {
                user: "_windowserver".into(),
                cpu_percent: Value::Unavailable(Unavailable::NeedsHelper),
                ..process(150, WINDOW_SERVER, 0.0, 0.5 * GB)
            },
        ]);
    });

    assert_eq!(
        monitor.summary(),
        "Of the Processes ChiBeChi can read, python3 uses the most CPU. The GPU, disk and \
         network are idle."
    );
}

#[test]
fn a_cpu_in_normal_use_names_its_biggest_user_without_a_level() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.cpu.total_load_percent = Value::Available(25.0);
        sample.processes = Value::Available(vec![
            process(900, PYTHON, 99.5, 0.2 * GB),
            process(700, SAFARI, 12.0, 1.0 * GB),
        ]);
    });

    // python3 belongs to no App, so it goes by its Process name.
    assert_eq!(
        monitor.summary(),
        "python3 uses the most CPU. The GPU, disk and network are idle."
    );
}

#[test]
fn an_app_with_a_small_part_of_memory_is_not_named() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.memory.pressure = Value::Available(MemoryPressure::Warning);
        // 3 GB is 9% of 32 GB.
        sample.processes = Value::Available(browsers(
            [(0.5, 2.0 * GB), (0.1, 1.0 * GB)],
            (0.2, 1.0 * GB),
        ));
    });

    assert_eq!(
        monitor.summary(),
        "Memory pressure is high. The CPU, GPU, disk and network are idle."
    );
}

#[test]
fn busy_parts_say_their_level_and_values() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.cpu.total_load_percent = Value::Available(97.3);
        sample.memory.pressure = Value::Available(MemoryPressure::Warning);
        sample.gpu.load_percent = Value::Available(95.0);
        sample.disk.read_bytes_per_second = Value::Available(150_000_000.0);
        sample.disk.write_bytes_per_second = Value::Available(2_000_000.0);
        sample.network = wifi(12_000_000.0, 50_000.0);
        sample.sensors.chip_temperature = Value::Available(97.0);
    });

    assert_eq!(
        monitor.summary(),
        "The CPU is at its limit (97.3%). Memory pressure is high. The GPU is at its limit \
         (95.0%). The disk is busy (reading 150 MB/s, writing 2 MB/s). The network is very busy \
         (downloading 12 MB/s, uploading 50 KB/s). The chip is hot (97°C)."
    );
}

#[test]
fn parts_in_normal_use_are_left_out() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.gpu.load_percent = Value::Available(30.0);
        sample.disk.write_bytes_per_second = Value::Available(5_000_000.0);
        sample.network = wifi(400_000.0, 20_000.0);
        sample.memory.pressure = Value::Available(MemoryPressure::Normal);
        sample.sensors.chip_temperature = Value::Available(70.0);
    });

    assert_eq!(monitor.summary(), "The CPU is idle.");
}

#[test]
fn a_mac_in_normal_use_says_nothing_stands_out() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.cpu.total_load_percent = Value::Available(30.0);
        sample.gpu.load_percent = Value::Available(30.0);
        sample.disk.write_bytes_per_second = Value::Available(5_000_000.0);
        sample.network = wifi(400_000.0, 20_000.0);
    });

    assert_eq!(monitor.summary(), "Nothing stands out right now.");
}

#[test]
fn an_unavailable_value_is_never_summarized_as_zero() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        // A virtual Mac: no GPU counters, and the first Sample has no speeds.
        sample.cpu.total_load_percent = Value::Unavailable(Unavailable::NeedsEarlierSample);
        sample.gpu.load_percent = Value::Unavailable(Unavailable::NotReported);
        sample.disk.read_bytes_per_second = Value::Unavailable(Unavailable::NeedsEarlierSample);
        sample.network.interfaces = Value::Unavailable(Unavailable::NotReported);
        sample.sensors.chip_temperature = Value::Unavailable(Unavailable::NotReported);
        sample.memory.pressure = Value::Unavailable(Unavailable::NotReported);
    });

    // Nothing is called idle: an unavailable speed is not a speed of 0. Nor
    // does a Mac that is not measured read as a calm one.
    assert_eq!(
        monitor.summary(),
        "ChiBeChi has not measured the CPU, GPU, disk or network yet."
    );
    assert_eq!(
        tiles(&monitor)[2],
        (
            "GPU",
            vec![(
                "GPU load",
                "Unavailable: this Mac does not report it".into()
            )]
        )
    );
}

#[test]
fn an_app_whose_memory_use_is_hidden_is_never_named() {
    let monitor = monitor_after(|sample| {
        calm(sample);
        sample.memory.pressure = Value::Available(MemoryPressure::Warning);
        let mut processes = browsers([(1.0, 20.0 * GB), (0.5, 1.0 * GB)], (0.2, 0.5 * GB));
        // macOS hides the memory of one Chrome Process, so Chrome's total is
        // unknown, and a smaller total would look like all of it.
        processes[1].memory_bytes = Value::Unavailable(Unavailable::NeedsHelper);
        sample.processes = Value::Available(processes);
    });

    assert_eq!(
        monitor.summary(),
        "Memory pressure is high. The CPU, GPU, disk and network are idle."
    );
}
