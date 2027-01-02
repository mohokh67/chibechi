//! The scripts that decide what a merge into main publishes, and what may get
//! into the Homebrew cask. These tests run them in a folder of their own, with
//! fake `gh`, `codesign` and `xcrun` programs, so nothing reaches GitHub or
//! Apple.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::{env, fs};

use serde_json::{Value, json};

const COMMIT: &str = "1111111111111111111111111111111111111111";
const OTHER_COMMIT: &str = "2222222222222222222222222222222222222222";
const NOTHING: &str = "publish=false\ncask=false\n";

/// A folder with a copy of one script and the fake programs it finds first.
struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let folder =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("release-scripts-{name}"));
        // A run that was killed leaves its folder.
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("scripts")).unwrap();
        fs::create_dir(folder.join("bin")).unwrap();
        Self(folder)
    }

    /// Puts a shell script in the place of a program. It runs in the folder.
    fn fake(&self, program: &str, script: &str) {
        let path = self.0.join("bin").join(program);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn run(&self, script: &str, arguments: &[&str]) -> Output {
        self.run_for_team("ABCDE12345", script, arguments)
    }

    fn run_for_team(&self, team: &str, script: &str, arguments: &[&str]) -> Output {
        let copy = self.0.join("scripts").join(script);
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts")
            .join(script);
        fs::copy(source, &copy).unwrap();
        let path = env::var("PATH").unwrap();
        Command::new(&copy)
            .args(arguments)
            .current_dir(&self.0)
            .env("PATH", format!("{}:{path}", self.0.join("bin").display()))
            .env("CHIBECHI_TEAM_ID", team)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn errors(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// What `release-plan.sh` says about `version` when GitHub answers `state`, or
/// nothing.
fn plan(name: &str, version: &str, state: Option<Value>) -> Output {
    let sandbox = Sandbox::new(name);
    sandbox.fake("gh", "exec cat state.json");
    fs::write(
        sandbox.0.join("Cargo.toml"),
        format!("[workspace.package]\nversion = \"{version}\"\n\n[dependencies]\n"),
    )
    .unwrap();
    if let Some(state) = state {
        fs::write(sandbox.0.join("state.json"), state.to_string()).unwrap();
    }
    sandbox.run("release-plan.sh", &[COMMIT])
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
    let errors = errors(output);
    assert!(output.status.success(), "{errors}");
    assert!(text.ends_with(expected), "{text}{errors}");
}

/// The script failed, said why, and gave no answer that a job could use.
#[track_caller]
fn assert_stops(output: &Output, reason: &str) {
    let errors = errors(output);
    assert!(!output.status.success());
    assert!(errors.contains(reason), "{errors}");
    assert!(output.stdout.is_empty());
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
    let state = state(
        "v0.2.0",
        published("aa"),
        Some(OTHER_COMMIT),
        &cask("0.1.0", "aa"),
    );

    assert_plan(
        &plan("old-cask", "0.2.0", Some(state)),
        "publish=false\ncask=true\n",
    );
}

#[test]
fn a_cask_with_another_checksum_for_the_same_version_stops_the_release() {
    for (name, release) in [
        ("other-image", published("aa")),
        ("cask-first", Value::Null),
    ] {
        let state = state("v0.2.0", release, None, &cask("0.2.0", "bb"));

        assert_stops(&plan(name, "0.2.0", Some(state)), "the cask has version");
    }
}

#[test]
fn a_run_that_left_a_draft_is_done_again() {
    let draft = json!({ "isDraft": true, "releaseAssets": { "nodes": [] } });
    let state = state("v0.1.0", draft, None, &cask("0.1.0", "aa"));

    assert_plan(
        &plan("draft", "0.2.0", Some(state)),
        "publish=true\ncask=true\n",
    );
}

#[test]
fn a_release_without_the_disk_image_stops_the_release() {
    let release = json!({ "isDraft": false, "releaseAssets": { "nodes": [] } });
    let state = state("v0.2.0", release, Some(COMMIT), &cask("0.1.0", "aa"));

    assert_stops(&plan("no-image", "0.2.0", Some(state)), "has no disk image");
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

    assert_stops(&plan("other-tag", "0.2.0", Some(state)), "tag v0.2.0 is on");
}

#[test]
fn a_state_that_cannot_be_read_is_an_error() {
    assert_stops(&plan("no-answer", "0.2.0", None), "state.json");
}

#[test]
fn a_version_that_is_no_version_is_an_error() {
    let output = plan("bad-version", "0.2.0; echo hello", Some(json!({})));

    assert_stops(&output, "the version in Cargo.toml");
}

/// What `check-dmg.sh` says about a disk image that holds "image", when
/// `codesign` and `stapler` end with these statuses.
fn check_image(name: &str, checksum: &str, codesign: u8, stapler: u8) -> Output {
    let sandbox = Sandbox::new(name);
    fs::write(sandbox.0.join("ChiBeChi-0.2.0.dmg"), "image").unwrap();
    // The signature must be for this version and this team.
    sandbox.fake(
        "codesign",
        &format!(
            "case \"$*\" in\n\
             *'identifier \"ChiBeChi-0.2.0\"'*'[subject.OU] = \"ABCDE12345\"'*) exit {codesign} ;;\n\
             *) exit 9 ;;\nesac"
        ),
    );
    sandbox.fake("xcrun", &format!("exit {stapler}"));
    sandbox.run("check-dmg.sh", &["ChiBeChi-0.2.0.dmg", "0.2.0", checksum])
}

/// The SHA-256 of "image".
const IMAGE: &str = "6105d6cc76af400325e94d588ce511be5bfdbb73b437dc51eca43917d7a43e3d";

#[test]
fn the_cask_takes_only_the_disk_image_that_was_signed() {
    let same = check_image("same-image", IMAGE, 0, 0);
    assert!(same.status.success(), "{}", errors(&same));

    let swapped = check_image("swapped-image", &IMAGE.replace('6', "7"), 0, 0);
    assert_stops(&swapped, "is not the disk image that was signed");
}

#[test]
fn an_image_of_an_earlier_run_needs_a_signature_and_a_notarization_ticket() {
    let good = check_image("good-image", "", 0, 0);
    assert!(good.status.success(), "{}", errors(&good));

    assert_stops(&check_image("not-signed", "", 1, 0), "is not signed as");
    assert_stops(
        &check_image("no-ticket", "", 0, 1),
        "no notarization ticket",
    );
}

#[test]
fn a_malformed_team_id_never_gets_into_a_code_signing_requirement() {
    let sandbox = Sandbox::new("team-id");
    fs::write(sandbox.0.join("ChiBeChi-0.2.0.dmg"), "image").unwrap();
    for program in ["codesign", "xcrun", "cargo"] {
        sandbox.fake(program, "touch was-used");
    }

    for team in [
        "ABCDE1234",
        "ABCDE123456",
        "abcde12345",
        "ABCDE1234\"",
        "ABCDE1234\n",
        "ABCDE12345\nABCDE12345",
        "X\" or true",
    ] {
        for (script, arguments) in [
            ("check-dmg.sh", ["ChiBeChi-0.2.0.dmg", "0.2.0"]),
            ("bundle-app.sh", ["--build-only", "dist"]),
        ] {
            let output = sandbox.run_for_team(team, script, &arguments);
            assert_stops(&output, "is not a Team ID");
        }
    }
    assert!(!sandbox.0.join("was-used").exists());
}

/// Runs `publish-release.sh` for version 0.2.0. The fake `gh` has a draft of it
/// or no release, and answers with `changes` as the list of changes, or fails.
/// Gives what the script said, each `gh` command, and the notes it passed on.
fn publish(name: &str, draft: bool, changes: Option<&str>) -> (Output, String, String) {
    let sandbox = Sandbox::new(name);
    fs::create_dir(sandbox.0.join("packaging")).unwrap();
    fs::write(sandbox.0.join("packaging/release-notes.md"), INSTALL).unwrap();
    if let Some(changes) = changes {
        fs::write(sandbox.0.join("changes.md"), changes).unwrap();
    }
    sandbox.fake(
        "gh",
        &format!(
            "echo \"$*\" >>commands\n\
             case \"$1 $2\" in\n\
             'api repos/mohokh67/chibechi/releases/generate-notes') exec cat changes.md ;;\n\
             'release view') exit {} ;;\n\
             'release create' | 'release edit') exec cat >>notes.md ;;\nesac",
            u8::from(!draft)
        ),
    );
    let output = sandbox.run(
        "publish-release.sh",
        &["0.2.0", "ChiBeChi-0.2.0.dmg", COMMIT, "false"],
    );
    let read = |file: &str| fs::read_to_string(sandbox.0.join(file)).unwrap_or_default();
    (output, read("commands"), read("notes.md"))
}

/// The text at the top of each release page.
const INSTALL: &str = include_str!("../../../packaging/release-notes.md");
const CHANGES: &str = "## What's Changed\n* feat: one\n* fix: two\n\n\n**Full Changelog**: v0.2.0";

#[test]
fn a_release_page_has_the_install_text_once_above_the_whole_list_of_changes() {
    let list = format!(
        "api repos/mohokh67/chibechi/releases/generate-notes \
         -f tag_name=v0.2.0 -f target_commitish={COMMIT} --jq .body\n\
         release view v0.2.0 --repo mohokh67/chibechi\n"
    );
    let new = format!(
        "release create v0.2.0 ChiBeChi-0.2.0.dmg --repo mohokh67/chibechi --target {COMMIT} \
         --title ChiBeChi 0.2.0 --notes-file - --prerelease=false\n"
    );
    // The notes take the place of those that the stopped run wrote.
    let finished = format!(
        "release upload v0.2.0 ChiBeChi-0.2.0.dmg --repo mohokh67/chibechi --clobber\n\
         release edit v0.2.0 --repo mohokh67/chibechi --target {COMMIT} \
         --notes-file - --prerelease=false --draft=false\n"
    );

    for (name, draft, publishing) in [("new-page", false, new), ("draft-page", true, finished)] {
        let (output, commands, notes) = publish(name, draft, Some(CHANGES));

        assert!(output.status.success(), "{}", errors(&output));
        assert_eq!(commands, format!("{list}{publishing}"));
        assert_eq!(notes, format!("{INSTALL}\n{CHANGES}\n"));
    }
}

#[test]
fn a_release_without_its_list_of_changes_is_not_published() {
    for (name, draft) in [("no-list", false), ("no-list-draft", true)] {
        let (output, commands, _) = publish(name, draft, None);

        assert_stops(&output, "changes.md");
        assert!(!commands.contains("release "), "{commands}");
    }
}

#[test]
fn the_install_text_has_the_update_then_the_install_command_of_the_readme_then_the_disk_image() {
    let readme = include_str!("../../../README.md");
    let install = (readme.lines())
        .find(|line| line.starts_with("brew install "))
        .unwrap();
    let parts = [
        "```sh\nbrew update\nbrew upgrade --cask chibechi\n```",
        &format!("```sh\n{install}\n```"),
        "download the disk image",
    ];

    let places = parts.map(|part| INSTALL.find(part).expect(part));

    assert!(places.is_sorted(), "{places:?}");
}

/// A repository where `writer` can write, next to the owner. Nothing but the
/// environment is set up, with these protection rules. The fake `gh` keeps the
/// settings that the script sends for the environment in `sent.json`, and the
/// ruleset for main in `ruleset.json`.
fn repository(name: &str, writer: Option<&str>, protection_rules: Value) -> Sandbox {
    let sandbox = Sandbox::new(name);
    let person = |login: &str| json!({ "login": login, "permissions": { "push": true } });
    let people: Vec<_> = ["mohokh67"].into_iter().chain(writer).map(person).collect();
    let environment = json!({ "name": "release", "protection_rules": protection_rules });
    let answers = json!({
        "repos/mohokh67/chibechi": { "permissions": { "admin": true } },
        "repos/mohokh67/chibechi/collaborators": people,
        "repos/mohokh67/chibechi/invitations": [],
        "repos/mohokh67/chibechi/rulesets": [],
        "repos/mohokh67/chibechi/environments": { "environments": [environment] },
        "repos/mohokh67/chibechi/environments/release/deployment-branch-policies":
            { "branch_policies": [] },
    });
    fs::write(sandbox.0.join("answers.json"), answers.to_string()).unwrap();
    // gh api [--paginate] <path> --jq <filter>, for the paths above, and
    // gh api --method <method> <path>, which changes nothing.
    sandbox.fake(
        "gh",
        "[ \"$1\" = api ] || exit 1\nshift\n[ \"$1\" != --paginate ] || shift\n\
         case \"$*\" in\n\
         '--method PUT repos/mohokh67/chibechi/environments/release '*) cat >sent.json; exit ;;\n\
         '--method POST repos/mohokh67/chibechi/rulesets '*) cat >ruleset.json; exit ;;\n\
         --method*) exit ;;\nesac\n\
         jq -e --arg path \"$1\" '.[$path]' answers.json | jq -r \"$3\"",
    );
    sandbox
}

fn setup_check(name: &str, writer: Option<&str>, protection_rules: Value) -> Output {
    repository(name, writer, protection_rules).run("setup-release.sh", &["--check"])
}

#[test]
fn the_setup_keeps_the_guards_of_the_environment() {
    let guards = json!([
        { "type": "wait_timer", "wait_timer": 30 },
        {
            "type": "required_reviewers",
            "prevent_self_review": true,
            "reviewers": [{ "type": "User", "reviewer": { "login": "mohokh67", "id": 7 } }],
        },
    ]);
    let branches = json!({ "protected_branches": false, "custom_branch_policies": true });

    for (name, rules, wait, prevent_self_review, reviewers) in [
        (
            "guards",
            guards,
            30,
            true,
            json!([{ "type": "User", "id": 7 }]),
        ),
        ("no-guards", json!([]), 0, false, json!([])),
    ] {
        let sandbox = repository(name, None, rules);
        // No input: it skips the steps that ask for a value.
        sandbox.run("setup-release.sh", &[]);

        let sent = fs::read(sandbox.0.join("sent.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&sent).unwrap(),
            json!({
                "wait_timer": wait,
                "prevent_self_review": prevent_self_review,
                "reviewers": reviewers,
                "deployment_branch_policy": branches,
            })
        );
    }
}

#[test]
fn the_setup_requires_the_ci_check_and_then_finds_it_set_up() {
    let sandbox = repository("ruleset", None, json!([]));
    let line = "main takes changes only through a pull request with a green \"ci\" check";

    let output = sandbox.run("setup-release.sh", &["--check"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains(&format!("MISSING  {line}")));

    sandbox.run("setup-release.sh", &[]);
    let read = |file: &str| -> Value {
        serde_json::from_slice(&fs::read(sandbox.0.join(file)).unwrap()).unwrap()
    };
    let ruleset = read("ruleset.json");
    let checks: Vec<_> = (ruleset["rules"].as_array().unwrap().iter())
        .filter(|rule| rule["type"] == "required_status_checks")
        .map(|rule| &rule["parameters"]["required_status_checks"])
        .collect();
    assert_eq!(
        checks,
        [&json!([{ "context": "ci", "integration_id": 15368 }])]
    );

    // GitHub now answers with what the script sent.
    let mut answers = read("answers.json");
    answers["repos/mohokh67/chibechi/rulesets"] = json!([{ "id": 1, "name": "Protect main" }]);
    answers["repos/mohokh67/chibechi/rulesets/1"] = ruleset;
    fs::write(sandbox.0.join("answers.json"), answers.to_string()).unwrap();

    let output = sandbox.run("setup-release.sh", &["--check"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains(&format!("ok       {line}")));
}

#[test]
fn the_setup_stops_when_somebody_else_can_merge_with_no_reviewer() {
    let alone = setup_check("alone", None, json!([]));
    assert_eq!(errors(&alone), "");

    let two = setup_check("two-writers", Some("somebody"), json!([]));
    assert_stops(&two, "  somebody\nFirst turn on required reviewers");

    let reviewed = setup_check(
        "reviewed",
        Some("somebody"),
        json!([{ "type": "required_reviewers" }]),
    );
    assert_eq!(errors(&reviewed), "");
}
