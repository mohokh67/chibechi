//! Sensors and the battery through the core API, with a FakePlatform that
//! replays Samples recorded on a Mac mini (one fan, no battery) and fake
//! Samples of a Mac laptop.

use std::fs::File;
use std::io::BufReader;

use chibechi_core::{
    Battery, BatteryDetail, FakePlatform, Level, Metric, Monitor, Point, Sample, Sensor, TimeRange,
    Unavailable, Unit, Value, read_sample_file,
};

fn recorded_mac_mini() -> Monitor<FakePlatform> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sensors.jsonl");
    let samples = read_sample_file(BufReader::new(File::open(path).unwrap())).unwrap();
    let count = samples.len();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    for _ in 0..count {
        monitor.take_sample();
    }
    monitor
}

/// A Monitor that has taken one fake Sample per change, one second apart:
/// an empty Sample with that change made to it.
fn monitor_of(changes: Vec<fn(&mut Sample)>) -> Monitor<FakePlatform> {
    let count = changes.len();
    let samples = changes
        .into_iter()
        .enumerate()
        .map(|(second, change)| {
            let line = format!("{{\"timestamp\":{}}}", 1_797_978_728_000 + second * 1000);
            let mut sample = read_sample_file(line.as_bytes()).unwrap().remove(0);
            change(&mut sample);
            sample
        })
        .collect();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    for _ in 0..count {
        monitor.take_sample();
    }
    monitor
}

fn newest(points: Vec<Point>) -> Value<f64> {
    points.last().expect("at least one point").value.clone()
}

/// What the user reads for `sensor` now, and its Level.
fn sensor_now(monitor: &Monitor<FakePlatform>, sensor: Sensor) -> (String, Option<Level>) {
    let value = newest(monitor.sensor(sensor, TimeRange::Live).unwrap());
    (
        sensor.metric().format(&value),
        sensor.metric().level(&value),
    )
}

/// What the user reads for a battery detail now, and its Level name.
fn battery_now(monitor: &Monitor<FakePlatform>, detail: BatteryDetail) -> (String, Option<&str>) {
    let metric = detail.metric();
    let value = newest(monitor.battery(detail, TimeRange::Live).unwrap());
    let levels = metric.levels.expect("every battery detail has Levels");
    let level = metric.level(&value).map(|level| levels.name(level));
    (metric.format(&value), level)
}

fn laptop_on_battery(sample: &mut Sample) {
    sample.battery = Value::Available(Battery {
        charge_percent: Value::Available(87.0),
        health_percent: Value::Available(91.4),
        cycle_count: Value::Available(312.0),
        charger_watts: Value::Unavailable(Unavailable::NoCharger),
        time_left_minutes: Value::Available(205.2),
        temperature: Value::Available(30.6),
    });
}

fn laptop_on_charger(sample: &mut Sample) {
    sample.battery = Value::Available(Battery {
        charge_percent: Value::Available(15.0),
        health_percent: Value::Available(78.0),
        cycle_count: Value::Available(1024.0),
        charger_watts: Value::Available(96.0),
        time_left_minutes: Value::Unavailable(Unavailable::OnCharger),
        temperature: Value::Available(36.0),
    });
}

#[test]
fn a_mac_mini_shows_every_temperature_it_reports() {
    let monitor = recorded_mac_mini();

    for sensor in Sensor::TEMPERATURES {
        let (text, level) = sensor_now(&monitor, sensor);
        let celsius: f64 = text
            .strip_suffix("°C")
            .unwrap_or_else(|| panic!("{sensor:?} reads {text}"))
            .parse()
            .unwrap();
        assert!((20.0..60.0).contains(&celsius), "{sensor:?} reads {text}");
        assert_eq!(level, Some(Level::Green), "{sensor:?} reads {text}");
    }
}

#[test]
fn a_mac_mini_shows_its_one_fan() {
    let monitor = recorded_mac_mini();

    assert_eq!(monitor.fan_count(), Value::Available(1));
    let (text, level) = sensor_now(&monitor, Sensor::FanSpeed(0));
    let rpm: f64 = text
        .strip_suffix(" rpm")
        .unwrap_or_else(|| panic!("the fan reads {text}"))
        .replace(',', "")
        .parse()
        .unwrap();
    assert!((900.0..1500.0).contains(&rpm), "a resting fan reads {text}");
    assert_eq!(level, Some(Level::Green));
}

#[test]
fn gpu_and_whole_mac_power_are_shown_over_time() {
    let monitor = recorded_mac_mini();

    let gpu = monitor.sensor(Sensor::GpuPower, TimeRange::Live).unwrap();
    assert_eq!(
        gpu[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    for point in &gpu[1..] {
        let text = Sensor::GpuPower.metric().format(&point.value);
        assert!(text.ends_with(" W"), "{text}");
    }
    for point in monitor
        .sensor(Sensor::SystemPower, TimeRange::Live)
        .unwrap()
    {
        let watts = *point
            .value
            .available()
            .expect("whole-Mac power is measured");
        assert!(watts > 0.5 && watts < 100.0, "{watts} W");
    }
}

#[test]
fn power_this_mac_does_not_report_reads_unavailable_not_zero() {
    let monitor = recorded_mac_mini();

    for sensor in [Sensor::CpuPower, Sensor::MemoryPower] {
        for point in monitor.sensor(sensor, TimeRange::Live).unwrap() {
            assert_eq!(
                sensor.metric().format(&point.value),
                "Unavailable: this Mac does not report it"
            );
            assert_eq!(sensor.metric().level(&point.value), None);
        }
    }
}

#[test]
fn a_mac_without_a_battery_says_so_for_every_battery_detail() {
    let monitor = recorded_mac_mini();

    for detail in BatteryDetail::ALL {
        for point in monitor.battery(detail, TimeRange::Live).unwrap() {
            assert_eq!(point.value, Value::Unavailable(Unavailable::NoBattery));
            assert_eq!(
                detail.metric().format(&point.value),
                "Unavailable: this Mac has no battery"
            );
        }
    }
}

#[test]
fn a_laptop_on_battery_shows_its_battery_like_macos() {
    let monitor = monitor_of(vec![laptop_on_battery]);

    assert_eq!(
        battery_now(&monitor, BatteryDetail::Charge),
        ("87%".into(), Some("Good"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::Health),
        ("91%".into(), Some("Normal"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::CycleCount),
        ("312".into(), Some("Normal"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::TimeLeft),
        ("3:25".into(), Some("Plenty"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::Temperature),
        ("31°C".into(), Some("Normal"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::ChargerPower),
        ("Unavailable: no charger is connected".into(), None)
    );
}

#[test]
fn a_laptop_on_its_charger_shows_the_charger_and_no_time_left() {
    let monitor = monitor_of(vec![laptop_on_battery, laptop_on_charger]);

    assert_eq!(
        battery_now(&monitor, BatteryDetail::ChargerPower),
        ("96.0 W".into(), Some("Normal"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::TimeLeft),
        (
            "Unavailable: the Mac is running on its charger".into(),
            None
        )
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::Charge),
        ("15%".into(), Some("Low"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::Health),
        ("78%".into(), Some("Service recommended"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::CycleCount),
        ("1,024".into(), Some("Past its rated life"))
    );
    assert_eq!(
        battery_now(&monitor, BatteryDetail::Temperature).1,
        Some("Warm")
    );
}

#[test]
fn battery_time_left_waits_for_the_macos_estimate() {
    let monitor = monitor_of(vec![|sample| {
        sample.battery = Value::Available(Battery {
            time_left_minutes: Value::Unavailable(Unavailable::Estimating),
            ..Battery::default()
        });
    }]);

    assert_eq!(
        battery_now(&monitor, BatteryDetail::TimeLeft),
        ("Unavailable: macOS is still estimating it".into(), None)
    );
}

#[test]
fn battery_charge_gets_worse_as_it_gets_lower() {
    let charge = BatteryDetail::Charge.metric();
    for (percent, level) in [
        (100.0, Level::Green),
        (20.0, Level::Green),
        (19.9, Level::Yellow),
        (10.0, Level::Yellow),
        (9.9, Level::Red),
        (0.0, Level::Red),
    ] {
        assert_eq!(
            charge.level(&Value::Available(percent)),
            Some(level),
            "{percent}%"
        );
    }
    assert_eq!(
        charge.legend(),
        Some([
            (Level::Green, String::from("Good: 20% or more")),
            (Level::Yellow, String::from("Low: 10% to 20%")),
            (Level::Red, String::from("Very low: under 10%")),
        ])
    );
}

#[test]
fn chip_temperature_turns_warm_at_80_and_hot_at_95_degrees() {
    let chip = Sensor::ChipTemperature.metric();
    for (celsius, level) in [
        (79.9, Level::Green),
        (80.0, Level::Yellow),
        (94.9, Level::Yellow),
        (95.0, Level::Red),
    ] {
        assert_eq!(
            chip.level(&Value::Available(celsius)),
            Some(level),
            "{celsius}°C"
        );
    }
    assert_eq!(
        chip.legend(),
        Some([
            (Level::Green, String::from("Normal: under 80°C")),
            (Level::Yellow, String::from("Warm: 80°C to 95°C")),
            (Level::Red, String::from("Hot: 95°C or more")),
        ])
    );
}

#[test]
fn power_time_and_count_legends_read_in_their_units() {
    let legend = |metric: &Metric| metric.legend().expect("the metric has Levels");
    assert_eq!(
        legend(Sensor::SystemPower.metric())[2].1,
        "Very heavy: 70 W or more"
    );
    assert_eq!(
        legend(BatteryDetail::TimeLeft.metric())[2].1,
        "Very low: under 0:15"
    );
    assert_eq!(
        legend(Sensor::FanSpeed(0).metric())[1].1,
        "Audible: 3,000 rpm to 4,500 rpm"
    );
}

#[test]
fn sensor_units_read_like_macos() {
    for (unit, value, text) in [
        (Unit::Celsius, 44.6, "45°C"),
        (Unit::Rpm, 999.0, "999 rpm"),
        (Unit::Rpm, 1234.4, "1,234 rpm"),
        (Unit::Watts { full_scale: 40 }, 0.0, "0.0 W"),
        (Unit::Watts { full_scale: 40 }, 4.25, "4.2 W"),
        (Unit::WholePercent, 99.6, "100%"),
        (Unit::Count, 0.0, "0"),
        (Unit::Count, 1_234_567.0, "1,234,567"),
        (Unit::Minutes, 5.0, "0:05"),
        (Unit::Minutes, 600.0, "10:00"),
    ] {
        let metric = Metric {
            unit,
            ..*Sensor::ChipTemperature.metric()
        };
        assert_eq!(metric.format(&Value::Available(value)), text, "{unit:?}");
    }
    assert_eq!(Unit::Watts { full_scale: 40 }.full_scale(), Some(40.0));
    assert_eq!(Unit::Watts { full_scale: 40 }.format_scale(20.0), "20 W");
}

#[test]
fn a_mac_without_fans_has_no_fan_speeds() {
    let monitor = monitor_of(vec![|sample| {
        sample.sensors.fan_speeds = Value::Available(Vec::new());
    }]);

    assert_eq!(monitor.fan_count(), Value::Available(0));
}

#[test]
fn a_mac_with_two_fans_shows_each_one() {
    let monitor = monitor_of(vec![|sample| {
        sample.sensors.fan_speeds = Value::Available(vec![1200.0, 4600.0]);
    }]);

    assert_eq!(monitor.fan_count(), Value::Available(2));
    assert_eq!(
        sensor_now(&monitor, Sensor::FanSpeed(0)),
        ("1,200 rpm".into(), Some(Level::Green))
    );
    assert_eq!(
        sensor_now(&monitor, Sensor::FanSpeed(1)),
        ("4,600 rpm".into(), Some(Level::Red))
    );
}

#[test]
fn samples_saved_before_sensors_show_them_as_not_recorded() {
    let monitor = monitor_of(vec![|_| {}]);

    assert_eq!(
        monitor.fan_count(),
        Value::Unavailable(Unavailable::NotRecorded)
    );
    for sensor in Sensor::TEMPERATURES.into_iter().chain(Sensor::POWER) {
        assert_eq!(
            sensor_now(&monitor, sensor).0,
            "Unavailable: not saved in this Sample"
        );
    }
    assert_eq!(
        battery_now(&monitor, BatteryDetail::Charge).0,
        "Unavailable: not saved in this Sample"
    );
    assert_eq!(
        monitor
            .sensor(Sensor::FanSpeed(0), TimeRange::Live)
            .unwrap()[0]
            .value,
        Value::Unavailable(Unavailable::NotRecorded)
    );
}

#[test]
fn every_sensor_and_battery_detail_explains_itself_in_plain_words() {
    let metrics: Vec<_> = Sensor::TEMPERATURES
        .into_iter()
        .chain([Sensor::FanSpeed(0)])
        .chain(Sensor::POWER)
        .map(Sensor::metric)
        .chain(BatteryDetail::ALL.map(BatteryDetail::metric))
        .collect();

    for metric in &metrics {
        let summary = metric.summary;
        assert!(summary.ends_with('.'), "{summary}");
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the hover tooltip is one sentence: {summary}"
        );
        assert!(metric.explanation.len() > summary.len(), "{}", metric.name);
    }
    let mut names: Vec<_> = metrics.iter().map(|metric| metric.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), metrics.len(), "each card needs its own name");
}
