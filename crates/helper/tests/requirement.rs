//! The code-signing requirement the app and the Helper check each other
//! against.

use chibechi_helper::config::{APP_IDENTIFIER, HELPER_IDENTIFIER, TEAM_ID};
use chibechi_helper::{PeerRequirement, RequirementError};

#[test]
fn requires_an_apple_signature_from_the_team_with_the_identifier() {
    let requirement =
        PeerRequirement::signed_by("ABCDE12345", "io.github.mohokh67.chibechi").unwrap();

    assert_eq!(
        requirement.text(),
        "anchor apple generic and identifier \"io.github.mohokh67.chibechi\" \
         and certificate leaf[subject.OU] = \"ABCDE12345\""
    );
}

#[test]
fn a_team_id_is_ten_capital_letters_and_digits() {
    for team_id in [
        "",
        "ABCDE1234",
        "ABCDE123456",
        "abcde12345",
        "ABCDE 1234",
        "ABCDE\"1234",
        "ABCDÉ1234",
    ] {
        assert_eq!(
            PeerRequirement::signed_by(team_id, APP_IDENTIFIER),
            Err(RequirementError::BadTeamId(team_id.to_owned())),
            "{team_id:?}"
        );
    }
}

#[test]
fn an_identifier_is_letters_digits_dots_and_hyphens() {
    for identifier in [
        "",
        ".chibechi",
        "chibechi.",
        "io..chibechi",
        "io.chibechi\" or anchor apple",
        "io.chibechi helper",
        "io.chibechi_helper",
    ] {
        assert_eq!(
            PeerRequirement::signed_by("ABCDE12345", identifier),
            Err(RequirementError::BadIdentifier(identifier.to_owned())),
            "{identifier:?}"
        );
    }
    assert!(PeerRequirement::signed_by("ABCDE12345", "io.github.mohokh67.chibechi-beta").is_ok());
}

#[test]
fn the_app_and_the_helper_each_require_the_other_signed_by_the_team_id_of_the_build() {
    match TEAM_ID {
        Some(team_id) => {
            assert_eq!(
                PeerRequirement::chibechi_app(),
                PeerRequirement::signed_by(team_id, APP_IDENTIFIER)
            );
            assert_eq!(
                PeerRequirement::chibechi_helper(),
                PeerRequirement::signed_by(team_id, HELPER_IDENTIFIER)
            );
        }
        // A build without a Team ID trusts nobody.
        None => {
            assert_eq!(
                PeerRequirement::chibechi_app(),
                Err(RequirementError::NoTeamId)
            );
            assert_eq!(
                PeerRequirement::chibechi_helper(),
                Err(RequirementError::NoTeamId)
            );
        }
    }
}
