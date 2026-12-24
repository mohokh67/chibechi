//! The code-signing requirement each end of the XPC connection checks the
//! other end against.

use std::ffi::{CStr, CString};
use std::fmt;

use crate::config::{APP_IDENTIFIER, HELPER_IDENTIFIER, TEAM_ID};

/// A code-signing requirement, in Apple's requirement language, that the
/// program at the other end of an XPC connection must meet. XPC checks it on
/// every message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRequirement(CString);

impl PeerRequirement {
    /// Programs that Apple's certificate authority lets the team `team_id`
    /// sign, with the code-signing identifier `identifier`.
    pub fn signed_by(team_id: &str, identifier: &str) -> Result<Self, RequirementError> {
        if !is_team_id(team_id) {
            return Err(RequirementError::BadTeamId(team_id.to_owned()));
        }
        if !is_identifier(identifier) {
            return Err(RequirementError::BadIdentifier(identifier.to_owned()));
        }
        // Both values are checked above, so neither can contain a quote or
        // anything else that changes the meaning of the requirement.
        let text = format!(
            "anchor apple generic and identifier \"{identifier}\" \
             and certificate leaf[subject.OU] = \"{team_id}\""
        );
        Ok(Self(
            CString::new(text).expect("checked values contain no NUL byte"),
        ))
    }

    /// The ChiBeChi app, which the Helper requires of every caller.
    pub fn chibechi_app() -> Result<Self, RequirementError> {
        Self::signed_by(TEAM_ID.ok_or(RequirementError::NoTeamId)?, APP_IDENTIFIER)
    }

    /// The Helper, which the app requires of the service it asks.
    pub fn chibechi_helper() -> Result<Self, RequirementError> {
        Self::signed_by(
            TEAM_ID.ok_or(RequirementError::NoTeamId)?,
            HELPER_IDENTIFIER,
        )
    }

    /// The requirement in Apple's requirement language.
    pub fn text(&self) -> &str {
        self.0.to_str().expect("built from a String")
    }

    pub(crate) fn as_c_str(&self) -> &CStr {
        &self.0
    }

    /// Any requirement text, for tests that need a requirement this test
    /// program meets, or one XPC rejects.
    #[cfg(test)]
    pub(crate) fn from_text(text: &str) -> Self {
        Self(CString::new(text).unwrap())
    }
}

/// Why ChiBeChi has no requirement to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequirementError {
    /// ChiBeChi was built without `CHIBECHI_TEAM_ID`.
    NoTeamId,
    /// A Team ID is 10 capital letters and digits.
    BadTeamId(String),
    /// A code-signing identifier is letters, digits, dots and hyphens.
    BadIdentifier(String),
}

impl fmt::Display for RequirementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequirementError::NoTeamId => f.write_str(
                "this copy of ChiBeChi was built without a Team ID (CHIBECHI_TEAM_ID), \
                 so it cannot use the Helper",
            ),
            RequirementError::BadTeamId(team_id) => write!(
                f,
                "{team_id:?} is not a Team ID: it must be 10 capital letters and digits"
            ),
            RequirementError::BadIdentifier(identifier) => write!(
                f,
                "{identifier:?} is not a code-signing identifier: it must be letters, digits, \
                 dots and hyphens"
            ),
        }
    }
}

impl std::error::Error for RequirementError {}

fn is_team_id(text: &str) -> bool {
    text.len() == 10
        && text
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// A reverse-DNS identifier such as `io.github.mohokh67.chibechi`.
fn is_identifier(text: &str) -> bool {
    (1..=255).contains(&text.len())
        && text.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}
