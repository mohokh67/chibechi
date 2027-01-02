//! Settings through the core API: the appearance, the update rates on offer,
//! the version check, open at login, record mode and host-name switches, each
//! page's "Hide System Processes" toggle, the length of the top lists, ChiBeChi's
//! own icon, the Level colors and how they fill a chart, the answer to the
//! onboarding screen and the settings file that keeps the user's choices between
//! launches.

use std::time::Duration;

use chibechi_core::{
    Appearance, ChartFill, DockIcon, LevelColors, Settings, TopListLength, UpdateRate,
    read_settings_file, write_settings_file,
};

#[test]
fn chibechi_follows_the_macs_appearance_by_default() {
    assert_eq!(Settings::default().appearance, Appearance::System);
}

#[test]
fn the_settings_window_offers_system_light_and_dark() {
    assert_eq!(
        Appearance::ALL.map(|appearance| appearance.to_string()),
        ["System", "Light", "Dark"]
    );
}

#[test]
fn a_saved_appearance_reads_back_unchanged() {
    for appearance in Appearance::ALL {
        let settings = Settings {
            appearance,
            ..Settings::default()
        };
        let mut file = Vec::new();
        write_settings_file(&mut file, &settings).unwrap();

        assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
    }
}

#[test]
fn a_settings_file_from_before_the_appearance_follows_the_mac_and_keeps_its_choices() {
    let settings = read_settings_file(
        &br#"{"update_rate": "five_seconds", "open_at_login": true, "onboarding_seen": true}"#[..],
    )
    .unwrap();

    assert_eq!(
        settings,
        Settings {
            update_rate: UpdateRate::FiveSeconds,
            open_at_login: true,
            onboarding_seen: true,
            ..Settings::default()
        }
    );
    assert_eq!(settings.appearance, Appearance::System);
}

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
    assert!(read_settings_file(&b"{\"appearance\": \"sepia\"}"[..]).is_err());
    assert!(read_settings_file(&b"{\"top_list_length\": \"thousand\"}"[..]).is_err());
    assert!(read_settings_file(&b"{\"dock_icon\": \"pulse\"}"[..]).is_err());
    assert!(read_settings_file(&b"{\"level_colors\": \"mud\"}"[..]).is_err());
    assert!(read_settings_file(&b"{\"chart_fill\": \"dots\"}"[..]).is_err());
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
fn the_processes_page_shows_system_processes_by_default() {
    assert!(!Settings::default().processes_page_hides_system_processes);
}

#[test]
fn a_settings_file_from_before_the_hide_toggle_shows_system_processes() {
    let settings = read_settings_file(
        &br#"{"update_rate": "two_seconds", "check_for_new_versions": false}"#[..],
    )
    .unwrap();

    assert!(!settings.processes_page_hides_system_processes);
    assert!(!settings.check_for_new_versions);
}

#[test]
fn hiding_system_processes_is_remembered_after_saving() {
    let settings = Settings {
        processes_page_hides_system_processes: true,
        ..Settings::default()
    };
    let mut file = Vec::new();
    write_settings_file(&mut file, &settings).unwrap();

    assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
}

#[test]
fn the_ports_page_hides_system_processes_and_host_names_are_off_by_default() {
    let settings = Settings::default();

    assert!(settings.ports_page_hides_system_processes);
    assert!(!settings.look_up_host_names);
}

#[test]
fn a_settings_file_from_before_ports_hides_system_processes_and_looks_up_no_names() {
    let settings = read_settings_file(
        &br#"{"update_rate": "two_seconds", "processes_page_hides_system_processes": true}"#[..],
    )
    .unwrap();

    assert!(settings.ports_page_hides_system_processes);
    assert!(!settings.look_up_host_names);
    assert!(settings.processes_page_hides_system_processes);
}

#[test]
fn each_page_remembers_its_own_hide_toggle_and_host_names_stay_on_after_saving() {
    let settings = Settings {
        processes_page_hides_system_processes: true,
        ports_page_hides_system_processes: false,
        look_up_host_names: true,
        ..Settings::default()
    };
    let mut file = Vec::new();
    write_settings_file(&mut file, &settings).unwrap();

    assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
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
fn open_at_login_is_off_by_default_and_in_older_files() {
    assert!(!Settings::default().open_at_login);
    assert!(
        !read_settings_file(&br#"{"update_rate": "two_seconds"}"#[..])
            .unwrap()
            .open_at_login
    );
}

#[test]
fn open_at_login_turned_on_stays_on_after_saving() {
    let settings = Settings {
        open_at_login: true,
        ..Settings::default()
    };
    let mut file = Vec::new();
    write_settings_file(&mut file, &settings).unwrap();

    assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
}

#[test]
fn record_mode_is_off_by_default_and_in_older_files() {
    assert!(!Settings::default().record_samples);
    assert!(
        !read_settings_file(&br#"{"open_at_login": true}"#[..])
            .unwrap()
            .record_samples
    );
}

#[test]
fn record_mode_turned_on_stays_on_after_saving() {
    let settings = Settings {
        record_samples: true,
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

#[test]
fn a_top_list_shows_5_processes_by_default_and_10_or_20_on_request() {
    assert_eq!(Settings::default().top_list_length.rows(), 5);
    assert_eq!(TopListLength::ALL.map(TopListLength::rows), [5, 10, 20]);
}

#[test]
fn a_saved_top_list_length_reads_back_unchanged() {
    for top_list_length in TopListLength::ALL {
        let settings = Settings {
            top_list_length,
            ..Settings::default()
        };
        let mut file = Vec::new();
        write_settings_file(&mut file, &settings).unwrap();

        assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
    }
}

#[test]
fn a_settings_file_from_before_the_top_list_length_reads_as_5_and_keeps_its_choices() {
    let settings = read_settings_file(
        &br#"{"update_rate": "five_seconds", "appearance": "dark", "onboarding_seen": true}"#[..],
    )
    .unwrap();

    assert_eq!(
        settings,
        Settings {
            update_rate: UpdateRate::FiveSeconds,
            appearance: Appearance::Dark,
            onboarding_seen: true,
            ..Settings::default()
        }
    );
    assert_eq!(settings.top_list_length.rows(), 5);
}

#[test]
fn the_icon_is_che_by_default_with_what_and_curious_on_request() {
    assert_eq!(Settings::default().dock_icon, DockIcon::Che);
    assert_eq!(
        DockIcon::ALL.map(|icon| icon.to_string()),
        ["Che", "What?", "Curious"]
    );
}

#[test]
fn a_saved_icon_reads_back_unchanged() {
    for dock_icon in DockIcon::ALL {
        let settings = Settings {
            dock_icon,
            ..Settings::default()
        };
        let mut file = Vec::new();
        write_settings_file(&mut file, &settings).unwrap();

        assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
    }
}

#[test]
fn a_settings_file_from_before_the_icon_choice_reads_as_che_and_keeps_its_choices() {
    let settings = read_settings_file(
        &br#"{"update_rate": "five_seconds", "appearance": "dark", "onboarding_seen": true}"#[..],
    )
    .unwrap();

    assert_eq!(
        settings,
        Settings {
            update_rate: UpdateRate::FiveSeconds,
            appearance: Appearance::Dark,
            onboarding_seen: true,
            ..Settings::default()
        }
    );
    assert_eq!(settings.dock_icon, DockIcon::Che);
}

#[test]
fn the_settings_window_offers_six_level_colors_and_four_chart_fills() {
    assert_eq!(
        LevelColors::ALL.map(|colors| colors.to_string()),
        [
            "Classic",
            "Bold",
            "Traffic light",
            "Neon",
            "Sunset",
            "Candy"
        ]
    );
    assert_eq!(
        ChartFill::ALL.map(|fill| fill.to_string()),
        [
            "Strip only",
            "Bands",
            "Under the line",
            "Bands and under the line"
        ]
    );
}

#[test]
fn saved_level_colors_and_chart_fills_read_back_unchanged() {
    for level_colors in LevelColors::ALL {
        for chart_fill in ChartFill::ALL {
            let settings = Settings {
                level_colors,
                chart_fill,
                ..Settings::default()
            };
            let mut file = Vec::new();
            write_settings_file(&mut file, &settings).unwrap();

            assert_eq!(read_settings_file(&file[..]).unwrap(), settings);
        }
    }
}

#[test]
fn a_settings_file_from_before_the_level_colors_keeps_the_look_and_its_choices() {
    let settings = read_settings_file(
        &br#"{"update_rate": "five_seconds", "appearance": "dark", "dock_icon": "what"}"#[..],
    )
    .unwrap();

    assert_eq!(
        settings,
        Settings {
            update_rate: UpdateRate::FiveSeconds,
            appearance: Appearance::Dark,
            dock_icon: DockIcon::What,
            ..Settings::default()
        }
    );
    assert_eq!(settings.level_colors, LevelColors::Classic);
    assert_eq!(settings.chart_fill, ChartFill::StripOnly);
}
