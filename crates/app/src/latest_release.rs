//! The version check's request, for the daily check and for a check by hand.
//! Apart from host-name lookups, it is the only network request ChiBeChi makes.

use std::time::Duration;

use chibechi_core::ReleaseResponse;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// The longest a check may take before ChiBeChi gives up.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The most of GitHub's answer ChiBeChi reads. A release is a few kilobytes.
const MAX_BODY_BYTES: u64 = 1024 * 1024;

/// Asks `url` (in the app, `chibechi_core::LATEST_RELEASE_URL`) for the newest
/// release, and returns GitHub's answer, or why there was none.
///
/// The request is a plain GET with a fixed User-Agent and Accept header. It
/// carries nothing about the user or the Mac: no version, no ID, no cookie,
/// no token. It blocks until the answer arrives, so call it off the UI thread.
pub fn fetch(url: &str) -> Result<ReleaseResponse, String> {
    let agent: Agent = Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .timeout_global(Some(TIMEOUT))
        .user_agent("ChiBeChi")
        .accept("application/vnd.github+json")
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|error| error.to_string())?;
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    Ok(ReleaseResponse {
        status: response.status().as_u16(),
        body,
    })
}
