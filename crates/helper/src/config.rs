//! Who the app and the Helper trust: the one place for ChiBeChi's code-signing
//! identity. `bundle/Info.plist` and `bundle/helper-launchd.plist` repeat these
//! identifiers, and a test checks that they agree.

/// The ChiBeChi app's bundle identifier, which is also its code-signing
/// identifier. The Helper answers only a program signed with this identifier.
pub const APP_IDENTIFIER: &str = "io.github.mohokh67.chibechi";

/// The Helper's code-signing identifier, launchd label and XPC service name.
/// The app talks only to a service signed with this identifier.
pub const HELPER_IDENTIFIER: &str = "io.github.mohokh67.chibechi.helper";

/// The Apple Developer Team ID that signs both the app and the Helper, set when
/// ChiBeChi is built: `CHIBECHI_TEAM_ID=ABCDE12345 cargo build`.
///
/// Without it, the Helper refuses to start and the app does not ask it for
/// anything, so a build without a Team ID always runs in Limited Mode.
pub const TEAM_ID: Option<&str> = option_env!("CHIBECHI_TEAM_ID");
