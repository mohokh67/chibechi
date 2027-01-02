//! The version check: once a day, and when the user clicks "Check for
//! updates", ChiBeChi asks GitHub Releases for the newest release. It shows a
//! notice with a link when that is newer than the running version, and answers
//! the click. It never downloads or installs anything.

use std::fmt;
use std::io::{self, Read, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Settings, Timestamp};

/// Where the version check asks for the newest release, for the daily check
/// and for a check by hand.
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/mohokh67/chibechi/releases/latest";

/// The release pages on GitHub, one per tag.
const RELEASE_PAGE_URL: &str = "https://github.com/mohokh67/chibechi/releases/tag/";

/// How long the daily check waits after one check before the next.
pub const VERSION_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// What the version check remembers between launches: when it last asked
/// GitHub, and the newest release GitHub named.
///
/// A file holds it as JSON. A missing value reads as never checked.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VersionCheck {
    last_checked: Option<Timestamp>,
    /// The tag of the newest release, for example `v0.2.0`.
    newest_tag: Option<String>,
}

/// GitHub's answer to a request for the newest release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseResponse {
    /// The HTTP status code.
    pub status: u16,
    /// The HTTP body.
    pub body: Vec<u8>,
}

/// A release newer than the running version: what the notice and the answer to
/// a check by hand show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The release's version, for example `0.2.0`.
    pub version: String,
    /// The release's page on GitHub.
    pub url: String,
}

/// What the user reads after a click on "Check for updates".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckAnswer {
    /// No release is newer than the running version.
    LatestVersion,
    NewerRelease(Release),
    /// The check does not tell whether a newer release exists, and why.
    CouldNotCheck(String),
}

impl CheckAnswer {
    /// The answer in words.
    pub fn text(&self) -> String {
        match self {
            CheckAnswer::LatestVersion => "You have the latest version".to_owned(),
            CheckAnswer::NewerRelease(release) => format!("{} is available", release.version),
            CheckAnswer::CouldNotCheck(reason) => format!("Could not check: {reason}"),
        }
    }
}

/// Why a version check found no answer. The daily check tries again the next
/// day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionCheckError {
    /// The request got no answer, for example because the Mac is offline.
    NoAnswer(String),
    /// GitHub answered with an HTTP status other than 200 or 404.
    UnexpectedStatus(u16),
    /// GitHub's answer is not a release ChiBeChi can read.
    UnreadableRelease(String),
}

impl VersionCheckError {
    /// The error in a few words, without the details that [`Display`] adds:
    /// those are of any length, and come from macOS or from GitHub.
    ///
    /// [`Display`]: fmt::Display
    fn summary(&self) -> String {
        match self {
            VersionCheckError::NoAnswer(_) => "no answer from GitHub".to_owned(),
            VersionCheckError::UnexpectedStatus(status) => {
                format!("GitHub answered with HTTP status {status}")
            }
            VersionCheckError::UnreadableRelease(_) => {
                "GitHub's answer is not a release ChiBeChi can read".to_owned()
            }
        }
    }
}

impl fmt::Display for VersionCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.summary())?;
        match self {
            VersionCheckError::NoAnswer(details)
            | VersionCheckError::UnreadableRelease(details) => write!(f, " ({details})"),
            VersionCheckError::UnexpectedStatus(_) => Ok(()),
        }
    }
}

impl std::error::Error for VersionCheckError {}

impl VersionCheck {
    /// Whether ChiBeChi should ask GitHub for the newest release at `now`.
    ///
    /// Never while the check is off. Otherwise at once when ChiBeChi has not
    /// checked yet, and then [`VERSION_CHECK_INTERVAL`] after each check.
    pub fn is_due(&self, settings: &Settings, now: Timestamp) -> bool {
        settings.check_for_new_versions && self.is_out_of_date(now)
    }

    /// Whether the last check is too old to say what the newest release is at
    /// `now`, or there was none.
    pub fn is_out_of_date(&self, now: Timestamp) -> bool {
        self.last_checked.is_none_or(|last| {
            // A last check later than `now` means the clock moved back.
            last > now || now.duration_since(last) >= VERSION_CHECK_INTERVAL
        })
    }

    /// Records a check made at `now`, with GitHub's answer or why there was none.
    ///
    /// Every check counts, even a failed one and one by hand, so the daily
    /// check asks at most once a day. A failed check keeps the release from
    /// the last good one. A 404 means GitHub shows no release (none is
    /// published, or the repository is private), so there is nothing to show,
    /// and it is not an error.
    pub fn record(
        &mut self,
        now: Timestamp,
        response: Result<ReleaseResponse, String>,
    ) -> Result<(), VersionCheckError> {
        self.last_checked = Some(now);
        let response = response.map_err(VersionCheckError::NoAnswer)?;
        match response.status {
            200 => {
                let release: GitHubRelease = serde_json::from_slice(&response.body)
                    .map_err(|error| VersionCheckError::UnreadableRelease(error.to_string()))?;
                if Version::parse(&release.tag_name).is_none() {
                    return Err(VersionCheckError::UnreadableRelease(format!(
                        "the tag {:?} is not a version",
                        release.tag_name
                    )));
                }
                self.newest_tag = Some(release.tag_name);
                Ok(())
            }
            404 => {
                self.newest_tag = None;
                Ok(())
            }
            status => Err(VersionCheckError::UnexpectedStatus(status)),
        }
    }

    /// The release to show in a notice: the newest release, when it is newer
    /// than `running_version`. None while the check is off.
    pub fn notice(&self, settings: &Settings, running_version: &str) -> Option<Release> {
        if !settings.check_for_new_versions {
            return None;
        }
        self.newer_release(running_version)
    }

    /// The answer to a check by hand in `running_version`, from what
    /// [`record`](Self::record) gave for it. It does not depend on the
    /// Settings, because the user asked.
    ///
    /// A 404 is no error, and a failed check keeps the release from the last
    /// good one, but neither tells whether a newer release exists now.
    pub fn answer(
        &self,
        recorded: &Result<(), VersionCheckError>,
        running_version: &str,
    ) -> CheckAnswer {
        if let Err(error) = recorded {
            return CheckAnswer::CouldNotCheck(error.summary());
        }
        if self.newest_tag.is_none() {
            return CheckAnswer::CouldNotCheck("GitHub shows no release".to_owned());
        }
        if Version::parse(running_version).is_none() {
            return CheckAnswer::CouldNotCheck(format!(
                "this build's version, {running_version}, is not a release"
            ));
        }
        self.newer_release(running_version)
            .map_or(CheckAnswer::LatestVersion, CheckAnswer::NewerRelease)
    }

    /// The newest release, when it is newer than `running_version`.
    fn newer_release(&self, running_version: &str) -> Option<Release> {
        let tag = self.newest_tag.as_deref()?;
        let newest = Version::parse(tag)?;
        (newest > Version::parse(running_version)?).then(|| Release {
            version: newest.to_string(),
            // Safe in a URL: a tag that parses as a version holds only
            // digits, dots and a leading "v".
            url: format!("{RELEASE_PAGE_URL}{tag}"),
        })
    }
}

/// The part of GitHub's release JSON that ChiBeChi reads.
#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
}

/// A release version: `MAJOR.MINOR.PATCH`, with an optional leading `v`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version([u64; 3]);

impl Version {
    fn parse(text: &str) -> Option<Version> {
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut version = [0; 3];
        for number in &mut version {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            *number = part.parse().ok()?;
        }
        parts.next().is_none().then_some(Version(version))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// Reads a version check file. A value missing from the file reads as never checked.
pub fn read_version_check_file(reader: impl Read) -> io::Result<VersionCheck> {
    Ok(serde_json::from_reader(reader)?)
}

/// Writes a version check file.
pub fn write_version_check_file(writer: impl Write, check: &VersionCheck) -> io::Result<()> {
    Ok(serde_json::to_writer_pretty(writer, check)?)
}
