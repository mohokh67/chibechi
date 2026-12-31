//! The property lists that `scripts/bundle-app.sh` puts in ChiBeChi.app name
//! the same app and Helper as `config.rs`, which the code-signing checks use,
//! and an icon that is there.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use chibechi_helper::config::{APP_IDENTIFIER, HELPER_IDENTIFIER};
use serde_json::{Value, json};

fn bundle_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bundle")
}

/// A property list in `bundle/`, as JSON.
fn property_list(name: &str) -> Value {
    let path = bundle_folder().join(name);
    let output = Command::new("plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&path)
        .output()
        .expect("plutil runs");
    assert!(output.status.success(), "{}", path.display());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn the_app_bundle_has_the_app_identifier() {
    let info = property_list("Info.plist");

    assert_eq!(info["CFBundleIdentifier"], APP_IDENTIFIER);
    assert_eq!(info["CFBundleExecutable"], "chibechi");
}

#[test]
fn the_icon_the_app_bundle_names_is_an_icon_file() {
    let info = property_list("Info.plist");
    let name = info["CFBundleIconFile"].as_str().expect("an icon file");

    // macOS shows a blank icon, with no error, when the file is not there.
    let icon = fs::read(bundle_folder().join(name)).expect(name);
    assert!(icon.starts_with(b"icns"), "{name} is not an icon file");
}

#[test]
fn the_helper_launch_daemon_is_the_helper_service_of_the_app() {
    let daemon = property_list("helper-launchd.plist");

    assert_eq!(daemon["Label"], HELPER_IDENTIFIER);
    assert_eq!(daemon["MachServices"], json!({ HELPER_IDENTIFIER: true }));
    assert_eq!(
        daemon["AssociatedBundleIdentifiers"],
        json!([APP_IDENTIFIER])
    );
    assert_eq!(daemon["BundleProgram"], "Contents/MacOS/chibechi-helper");
    // Only the keys above: no KeepAlive, no RunAtLoad, no log files.
    assert_eq!(daemon.as_object().unwrap().len(), 4);
}
