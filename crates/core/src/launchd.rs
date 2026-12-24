//! launchd services: the ports launchd's service definitions ask it to
//! listen on, and where the user turns each service off.
//!
//! launchd (PID 1) opens a port for a service and starts the service only
//! when someone connects, so the kernel names launchd as the port's owner.
//! The Platform reads the definitions offline; the core matches them to
//! Listening Ports and knows where System Settings turns each one off.
//!
//! The match is a likely guess, not a fact from the kernel: a job can also
//! be loaded from a definition outside the folders the Platform reads.

use crate::Protocol;

/// What the Platform found in launchd's service definitions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchdDefinitions {
    /// Every port a definition asks launchd to listen on.
    pub services: Vec<LaunchdService>,
    /// How many definitions, or folders of them, the Platform could not
    /// read in full (unreadable, too big, damaged, or with a socket it does
    /// not understand). Any one of them could ask for the same port as a
    /// definition that was read.
    pub skipped: usize,
}

impl LaunchdDefinitions {
    /// Whether the Platform read every definition in the folders it reads.
    pub fn is_complete(&self) -> bool {
        self.skipped == 0
    }
}

/// A port that one of launchd's service definitions asks launchd to listen
/// on for its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchdService {
    /// The service's label in its definition, such as "com.apple.smbd".
    pub label: String,
    pub port: u16,
    /// TCP, which listens, or UDP.
    pub protocol: Protocol,
    /// Whether the definition ships with macOS, not added by another App:
    /// the Platform found it under `/System/Library` on the sealed,
    /// read-only system volume. Never decided from what the file says.
    pub ships_with_macos: bool,
}

/// A pane of System Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsPane {
    /// Where the pane is, as the user finds it, such as "General > Sharing".
    pub place: &'static str,
    /// The `x-apple.systempreferences:` link that opens it. Always one of
    /// ChiBeChi's own fixed links, never made from a service definition.
    pub url: &'static str,
}

/// What the user can do about a port that launchd holds for a service,
/// instead of a Process Action on launchd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextStep {
    /// The step in plain words.
    pub text: String,
    /// The System Settings pane that turns the service off, if one does.
    pub settings_pane: Option<SettingsPane>,
}

const SHARING: &str = "General > Sharing";

/// The services of macOS that System Settings turns on and off: their
/// label, the name the user knows them by, and their pane.
const KNOWN_SERVICES: [(&str, &str, SettingsPane); 6] = [
    (
        "com.apple.smbd",
        "File Sharing",
        SettingsPane {
            place: SHARING,
            url: "x-apple.systempreferences:com.apple.preferences.sharing?Services_PersonalFileSharing",
        },
    ),
    (
        "com.openssh.sshd",
        "Remote Login",
        SettingsPane {
            place: SHARING,
            url: "x-apple.systempreferences:com.apple.preferences.sharing?Services_RemoteLogin",
        },
    ),
    (
        "com.apple.screensharing",
        "Screen Sharing",
        SettingsPane {
            place: SHARING,
            url: "x-apple.systempreferences:com.apple.preferences.sharing?Services_ScreenSharing",
        },
    ),
    (
        "com.apple.AEServer",
        "Remote Apple Events",
        SettingsPane {
            place: SHARING,
            url: "x-apple.systempreferences:com.apple.preferences.sharing?Services_RemoteAppleEvent",
        },
    ),
    (
        "org.cups.cups-lpd",
        "Printer Sharing",
        SettingsPane {
            place: SHARING,
            url: "x-apple.systempreferences:com.apple.preferences.sharing?Services_PrinterSharing",
        },
    ),
    (
        "com.apple.bootpd",
        "Internet Sharing",
        SettingsPane {
            place: SHARING,
            url: "x-apple.systempreferences:com.apple.preferences.sharing",
        },
    ),
];

/// Where the user turns off what another App runs in the background, its
/// launchd services included.
const LOGIN_ITEMS: SettingsPane = SettingsPane {
    place: "General > Login Items & Extensions",
    url: "x-apple.systempreferences:com.apple.LoginItems-Settings.extension",
};

impl LaunchdService {
    /// The name the user knows the service by, such as "File Sharing", or
    /// its label when ChiBeChi knows no such name.
    pub fn name(&self) -> &str {
        self.known().map_or(&self.label, |(_, name, _)| name)
    }

    /// Who holds the port, as the Ports page shows it: "launchd, likely for
    /// File Sharing (port 445)". "Likely", because the match is a guess.
    pub fn owner_text(&self) -> String {
        format!("launchd, likely for {} (port {})", self.name(), self.port)
    }

    /// How the user closes the port: through the System Settings pane that
    /// turns the service off, when there is one.
    pub fn next_step(&self) -> NextStep {
        if let Some((_, name, pane)) = self.known() {
            return NextStep {
                text: format!(
                    "This port is likely for {name}. To close it, turn off {name} in System \
                     Settings > {}.",
                    pane.place
                ),
                settings_pane: Some(*pane),
            };
        }
        if self.ships_with_macos {
            return NextStep {
                text: format!(
                    "This port is likely for {}, which is part of macOS. System Settings has \
                     no switch for it.",
                    self.label
                ),
                settings_pane: None,
            };
        }
        NextStep {
            text: format!(
                "This port is likely for {}, which another App added. To close it, turn that \
                 App off under Allow in the Background in System Settings > {}.",
                self.label, LOGIN_ITEMS.place
            ),
            settings_pane: Some(LOGIN_ITEMS),
        }
    }

    /// Whether this is the same definition: the same label, from the same
    /// kind of place.
    fn is_same_definition(&self, other: &LaunchdService) -> bool {
        self.label == other.label && self.ships_with_macos == other.ships_with_macos
    }

    /// The service's entry in [`KNOWN_SERVICES`]. Only a definition that
    /// ships with macOS can claim one: another App could reuse the label.
    fn known(&self) -> Option<&'static (&'static str, &'static str, SettingsPane)> {
        KNOWN_SERVICES
            .iter()
            .find(|(label, _, _)| self.ships_with_macos && *label == self.label)
    }
}

/// The services whose definitions ask for one port: each definition once,
/// in the order of `matching`.
pub(crate) fn distinct(matching: impl Iterator<Item = LaunchdService>) -> Vec<LaunchdService> {
    let mut services: Vec<LaunchdService> = Vec::new();
    for service in matching {
        if !services
            .iter()
            .any(|seen| seen.is_same_definition(&service))
        {
            services.push(service);
        }
    }
    services
}

/// Who holds a port that launchd holds for `services`, or `None` when no
/// definition asks for it. When more than one does, ChiBeChi cannot tell
/// which service it is, so it names them all by label and claims no name.
pub(crate) fn owner_text(services: &[LaunchdService]) -> Option<String> {
    match services {
        [] => None,
        [service] => Some(service.owner_text()),
        [first, ..] => Some(format!(
            "launchd, likely for one of: {} (port {})",
            labels(services),
            first.port
        )),
    }
}

/// How the user closes a port that launchd holds for `services`, or
/// `None` when no definition asks for it. When more than one does, no link:
/// ChiBeChi cannot tell which pane turns the port's service off.
pub(crate) fn next_step(services: &[LaunchdService]) -> Option<NextStep> {
    match services {
        [] => None,
        [service] => Some(service.next_step()),
        _ => Some(NextStep {
            text: format!(
                "More than one service definition asks for this port: {}. ChiBeChi cannot tell \
                 which one launchd holds it for.",
                labels(services)
            ),
            settings_pane: None,
        }),
    }
}

/// Whether only a definition that ships with macOS asks for a port that
/// launchd holds for `services`: exactly one does, and it ships with macOS.
/// Another App's service, an unclear one or none is not.
pub(crate) fn only_macos_asks(services: &[LaunchdService]) -> bool {
    matches!(services, [service] if service.ships_with_macos)
}

fn labels(services: &[LaunchdService]) -> String {
    services
        .iter()
        .map(|service| service.label.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}
