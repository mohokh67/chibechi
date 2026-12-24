//! Settings through the core API: the update rates on offer, the version
//! check switch, the answer to the onboarding screen and the settings file
//! that keeps the user's choices between launches.

use std::time::Duration;

use chibechi_core::{Settings, UpdateRate, read_settings_file, write_settings_file};

#[test]
fn the_update_rate_is_1_second_by_default() {
    let settings = Settings::default();

    assert_eq!(settings.update_rate, UpdateRate::OneSecond);
    assert_eq!(settings.update_rate.interval(), Duration::from_secs(1));
}

#[test]
fn the_settings_window_offers_0_5_1_2_and_5_seconds() {
    let offered: Vec<(Duration, String)> = UpdateRate::ALL
        .iter()
        .map(|rate| (rate.interval(), rate.to_string()))
        .collect();

    assert_eq!(
        offered,
        [
            (Duration::from_millis(500), "Every 0.5 seconds".to_owned()),
            (Duration::from_secs(1), "Every 1 second".to_owned()),
            (Duration::from_secs(2), "Every 2 seconds".to_owned()),
            (Duration::from_secs(5), "Every 5 seconds".to_owned()),
        ]
    );
}

#[test]
fn a_saved_update_rate_reads_back_unchanged() {
    for update_rate in UpdateRate::ALL {
        let settings = Settings {
            update_rate,
            ..Settings::default()
        };
        let mut file = Vec::new();
        write_settings_file(&mut file, &settings).unwrap();

        assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
    }
}

#[test]
fn a_settings_file_without_an_update_rate_reads_as_1_second() {
    let settings = read_settings_file(&b"{}"[..]).unwrap();

    assert_eq!(settings.update_rate, UpdateRate::OneSecond);
}

#[test]
fn a_damaged_settings_file_is_an_error_not_a_guess() {
    assert!(read_settings_file(&b"{\"update_rate\": \"often\"}"[..]).is_err());
    assert!(read_settings_file(&b"not json"[..]).is_err());
}

#[test]
fn the_version_check_is_on_by_default() {
    assert!(Settings::default().check_for_new_versions);
}

#[test]
fn a_settings_file_without_the_version_check_reads_as_on() {
    let settings = read_settings_file(&br#"{"update_rate": "two_seconds"}"#[..]).unwrap();

    assert!(settings.check_for_new_versions);
    assert_eq!(settings.update_rate, UpdateRate::TwoSeconds);
}

#[test]
fn a_version_check_turned_off_stays_off_after_saving() {
    let settings = Settings {
        check_for_new_versions: false,
        ..Settings::default()
    };
    let mut file = Vec::new();
    write_settings_file(&mut file, &settings).unwrap();

    assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
}

#[test]
fn the_onboarding_screen_is_not_answered_on_first_launch() {
    assert!(!Settings::default().onboarding_seen);
}

#[test]
fn a_settings_file_from_before_the_onboarding_screen_shows_it_once() {
    let settings = read_settings_file(
        &br#"{"update_rate": "five_seconds", "check_for_new_versions": false}"#[..],
    )
    .unwrap();

    assert!(!settings.onboarding_seen);
    assert_eq!(settings.update_rate, UpdateRate::FiveSeconds);
    assert!(!settings.check_for_new_versions);
}

#[test]
fn an_answered_onboarding_screen_stays_answered_after_saving() {
    let settings = Settings {
        onboarding_seen: true,
        ..Settings::default()
    };
    let mut file = Vec::new();
    write_settings_file(&mut file, &settings).unwrap();

    assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
}
