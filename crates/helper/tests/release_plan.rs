//! `scripts/release-plan.sh` decides what a merge into main publishes. These
//! tests run it in a folder of their own, with a `gh` that answers from a file
//! and never reaches GitHub.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, fs};

use serde_json::{Value, json};

const COMMIT: &str = "1111111111111111111111111111111111111111";
const OTHER_COMMIT: &str = "2222222222222222222222222222222222222222";
const NOTHING: &str = "publish=false\ncask=false\n";

/// A folder with the script, a `Cargo.toml` with `version` and a `gh` that
/// answers `state`, or fails when there is none.
fn plan(name: &str, version: &str, state: Option<Value>) -> Output {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("release-plan-{name}"));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("scripts")).unwrap();
    fs::create_dir(folder.join("bin")).unwrap();

    let script = folder.join("scripts/release-plan.sh");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release-plan.sh");
    fs::copy(source, &script).unwrap();
    fs::write(
        folder.join("Cargo.toml"),
        format!("[workspace.package]\nversion = \"{version}\"\n\n[dependencies]\n"),
    )
    .unwrap();
    let gh = folder.join("bin/gh");
    fs::write(
        &gh,
        "#!/bin/sh\nexec cat \"$(dirname \"$0\")/state.json\"\n",
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
    if let Some(state) = state {
        fs::write(folder.join("bin/state.json"), state.to_string()).unwrap();
    }

    let path = format!(
        "{}:{}",
        folder.join("bin").display(),
        env::var("PATH").unwrap()
    );
    let output = Command::new(&script)
        .arg(COMMIT)
        .env("PATH", path)
        .output()
        .unwrap();
    fs::remove_dir_all(&folder).unwrap();
    output
}

/// GitHub's answer: the latest release, the release of the asked version, the
/// commit of its tag, and the cask.
fn state(latest: &str, release: Value, tag: Option<&str>, cask: &str) -> Value {
    json!({ "data": {
        "app": {
            "latestRelease": { "tagName": latest },
            "release": release,
            "ref": tag.map(|commit| json!({ "target": { "oid": commit } })),
        },
        "tap": { "object": { "text": cask } },
    }})
}

fn published(sha256: &str) -> Value {
    let asset = json!({ "digest": format!("sha256:{sha256}") });
    json!({ "isDraft": false, "releaseAssets": { "nodes": [asset] } })
}

fn cask(version: &str, sha256: &str) -> String {
    format!("cask \"chibechi\" do\n  version \"{version}\"\n  sha256 \"{sha256}\"\nend\n")
}

#[track_caller]
fn assert_plan(output: &Output, expected: &str) {
    let text = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    assert!(text.ends_with(expected), "{text}{errors}");
}

#[test]
fn a_raised_version_is_published_with_its_cask() {
    let state = state("v0.9.0", Value::Null, None, &cask("0.9.0", "aa"));

    let output = plan("raised", "0.10.0", Some(state));

    assert_plan(
        &output,
        "version=0.10.0\nprerelease=false\npublish=true\ncask=true\n",
    );
}

#[test]
fn a_released_version_changes_nothing() {
    let state = state(
        "v0.2.0",
        published("aa"),
        Some(OTHER_COMMIT),
        &cask("0.2.0", "aa"),
    );

    assert_plan(&plan("released", "0.2.0", Some(state)), NOTHING);
}

#[test]
fn a_release_without_its_cask_gets_only_the_cask() {
    for (name, cask) in [
        ("old-cask", cask("0.1.0", "aa")),
        ("other-image", cask("0.2.0", "bb")),
    ] {
        let state = state("v0.2.0", published("aa"), Some(OTHER_COMMIT), &cask);

        assert_plan(
            &plan(name, "0.2.0", Some(state)),
            "publish=false\ncask=true\n",
        );
    }
}

#[test]
fn a_run_that_left_a_draft_or_a_release_without_the_disk_image_is_done_again() {
    for (name, is_draft, tag) in [("draft", true, None), ("no-image", false, Some(COMMIT))] {
        let release = json!({ "isDraft": is_draft, "releaseAssets": { "nodes": [] } });
        let state = state("v0.1.0", release, tag, &cask("0.1.0", "aa"));

        assert_plan(
            &plan(name, "0.2.0", Some(state)),
            "publish=true\ncask=true\n",
        );
    }
}

#[test]
fn a_prerelease_is_published_without_a_cask() {
    let old_cask = cask("0.1.0", "aa");
    let new = state("v0.1.0", Value::Null, None, &old_cask);
    let released = state("v0.1.0", published("bb"), Some(OTHER_COMMIT), &old_cask);

    assert_plan(
        &plan("beta", "0.2.0-beta.1", Some(new)),
        "prerelease=true\npublish=true\ncask=false\n",
    );
    assert_plan(
        &plan("beta-released", "0.2.0-beta.1", Some(released)),
        NOTHING,
    );
}

#[test]
fn a_version_older_than_the_latest_release_changes_nothing() {
    let newest = cask("0.10.0", "aa");
    let never_released = state("v0.10.0", Value::Null, None, &newest);
    let released = state("v0.10.0", published("bb"), Some(OTHER_COMMIT), &newest);

    for (name, version, state) in [
        ("older", "0.9.0", &never_released),
        ("older-beta", "0.10.0-beta.1", &never_released),
        ("older-released", "0.9.0", &released),
    ] {
        assert_plan(&plan(name, version, Some(state.clone())), NOTHING);
    }
}

#[test]
fn a_tag_on_another_commit_stops_the_release() {
    let state = state(
        "v0.1.0",
        Value::Null,
        Some(OTHER_COMMIT),
        &cask("0.1.0", "aa"),
    );

    let output = plan("other-tag", "0.2.0", Some(state));

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn a_state_that_cannot_be_read_is_an_error() {
    let output = plan("no-answer", "0.2.0", None);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn a_version_that_is_no_version_is_an_error() {
    let output = plan("bad-version", "0.2.0; echo hello", Some(json!({})));

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
