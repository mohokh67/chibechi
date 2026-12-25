//! The version check through the core API: when ChiBeChi asks GitHub
//! Releases for the newest release, and what notice the user sees.
//!
//! GitHub's answers are canned here. `crates/app/tests/latest_release.rs`
//! checks the request itself against a local stub server.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chibechi_core::{
    Release, ReleaseResponse, Settings, Timestamp, VERSION_CHECK_INTERVAL, VersionCheck,
    VersionCheckError, read_version_check_file, write_version_check_file,
};

const LATEST_RELEASE: &str = include_str!("fixtures/latest_release.json");

/// A moment `seconds` after the first check in these tests.
fn at(seconds: u64) -> Timestamp {
    Timestamp::from(UNIX_EPOCH + Duration::from_secs(1_800_000_000 + seconds))
}

fn answer(status: u16, body: &str) -> Result<ReleaseResponse, String> {
    Ok(ReleaseResponse {
        status,
        body: body.as_bytes().to_vec(),
    })
}

/// GitHub's answer when the newest release has `tag`.
fn release_tagged(tag: &str) -> Result<ReleaseResponse, String> {
    answer(200, &LATEST_RELEASE.replace("v0.2.0", tag))
}

fn check_off() -> Settings {
    Settings {
        check_for_new_versions: false,
        ..Settings::default()
    }
}

#[test]
fn a_newer_release_shows_a_notice_with_a_link_to_it() {
    let mut check = VersionCheck::default();

    check
        .record(at(0), answer(200, LATEST_RELEASE))
        .expect("GitHub's release JSON reads");

    assert_eq!(
        check.notice(&Settings::default(), "0.1.0"),
        Some(Release {
            version: "0.2.0".to_owned(),
            url: "https://github.com/mohokh67/chibechi/releases/tag/v0.2.0".to_owned(),
        })
    );
}

#[test]
fn a_release_tag_without_a_v_also_shows_a_notice() {
    let mut check = VersionCheck::default();

    check.record(at(0), release_tagged("1.10.0")).unwrap();

    assert_eq!(
        check.notice(&Settings::default(), "1.9.3"),
        Some(Release {
            version: "1.10.0".to_owned(),
            url: "https://github.com/mohokh67/chibechi/releases/tag/1.10.0".to_owned(),
        })
    );
}

#[test]
fn the_running_version_or_an_older_release_shows_no_notice() {
    let mut check = VersionCheck::default();
    check.record(at(0), answer(200, LATEST_RELEASE)).unwrap();

    assert_eq!(check.notice(&Settings::default(), "0.2.0"), None);
    assert_eq!(check.notice(&Settings::default(), "0.10.0"), None);
    assert_eq!(check.notice(&Settings::default(), "1.0.0"), None);
}

#[test]
fn no_published_release_or_a_private_repository_is_no_notice_and_no_error() {
    let mut check = VersionCheck::default();

    let recorded = check.record(at(0), answer(404, r#"{"message": "Not Found"}"#));

    assert_eq!(recorded, Ok(()));
    assert_eq!(check.notice(&Settings::default(), "0.1.0"), None);
    assert!(!check.is_due(&Settings::default(), at(60)));
}

#[test]
fn an_answer_that_is_not_a_release_is_an_error_not_a_notice() {
    let answers = [
        answer(200, "not json"),
        answer(200, r#"{"name": "no tag"}"#),
        release_tagged("nightly"),
        release_tagged("v0.2"),
        release_tagged("v0.2.0-beta.1"),
        release_tagged("v+0.2.0"),
        answer(403, r#"{"message": "API rate limit exceeded"}"#),
        answer(500, ""),
    ];

    for response in answers {
        let mut check = VersionCheck::default();

        assert!(check.record(at(0), response).is_err());
        assert_eq!(check.notice(&Settings::default(), "0.0.1"), None);
    }
}

#[test]
fn a_failed_check_keeps_the_last_notice_and_waits_a_day() {
    let mut check = VersionCheck::default();
    check.record(at(0), answer(200, LATEST_RELEASE)).unwrap();
    let next_day = VERSION_CHECK_INTERVAL.as_secs();

    let recorded = check.record(at(next_day), Err("the Mac is offline".to_owned()));

    assert_eq!(
        recorded,
        Err(VersionCheckError::NoAnswer("the Mac is offline".to_owned()))
    );
    assert_eq!(
        check
            .notice(&Settings::default(), "0.1.0")
            .map(|r| r.version),
        Some("0.2.0".to_owned())
    );
    assert!(!check.is_due(&Settings::default(), at(next_day + 60 * 60)));
}

#[test]
fn a_404_after_a_release_clears_the_notice() {
    let mut check = VersionCheck::default();
    check.record(at(0), answer(200, LATEST_RELEASE)).unwrap();

    check
        .record(at(VERSION_CHECK_INTERVAL.as_secs()), answer(404, ""))
        .unwrap();

    assert_eq!(check.notice(&Settings::default(), "0.1.0"), None);
}

#[test]
fn the_first_check_is_due_at_once_then_once_a_day() {
    let settings = Settings::default();
    let mut check = VersionCheck::default();
    assert!(check.is_due(&settings, at(0)));

    check.record(at(0), answer(404, "")).unwrap();

    let a_day = VERSION_CHECK_INTERVAL.as_secs();
    assert!(!check.is_due(&settings, at(1)));
    assert!(!check.is_due(&settings, at(a_day - 1)));
    assert!(check.is_due(&settings, at(a_day)));
    assert!(check.is_due(&settings, at(3 * a_day)));
}

#[test]
fn a_check_is_due_when_the_clock_moved_back_before_the_last_check() {
    let mut check = VersionCheck::default();
    check.record(at(60), answer(404, "")).unwrap();

    assert!(check.is_due(&Settings::default(), at(0)));
}

#[test]
fn with_the_check_off_no_check_is_due_and_no_notice_shows() {
    let mut check = VersionCheck::default();
    assert!(!check.is_due(&check_off(), at(0)));

    check.record(at(0), answer(200, LATEST_RELEASE)).unwrap();

    assert!(!check.is_due(&check_off(), at(30 * VERSION_CHECK_INTERVAL.as_secs())));
    assert_eq!(check.notice(&check_off(), "0.1.0"), None);
}

#[test]
fn a_saved_version_check_reads_back_unchanged() {
    let mut check = VersionCheck::default();
    check.record(at(0), answer(200, LATEST_RELEASE)).unwrap();
    let mut file = Vec::new();

    write_version_check_file(&mut file, &check).unwrap();
    let read_back = read_version_check_file(&file[..]).unwrap();

    assert_eq!(read_back, check);
    assert!(!read_back.is_due(&Settings::default(), at(60)));
    assert!(read_back.notice(&Settings::default(), "0.1.0").is_some());
}

#[test]
fn an_empty_version_check_file_reads_as_never_checked() {
    let check = read_version_check_file(&b"{}"[..]).unwrap();

    assert!(check.is_due(&Settings::default(), Timestamp::from(SystemTime::now())));
    assert_eq!(check.notice(&Settings::default(), "0.1.0"), None);
}

#[test]
fn a_saved_tag_that_is_not_a_version_shows_no_notice() {
    let file = br#"{"newest_tag": "https://example.com/not-a-release"}"#;

    let check = read_version_check_file(&file[..]).unwrap();

    assert_eq!(check.notice(&Settings::default(), "0.1.0"), None);
}
