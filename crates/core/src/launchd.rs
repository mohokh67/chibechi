//! launchd services: the ports launchd's service definitions ask it to
//! listen on, and where the user turns each service off.
//!
//! launchd (PID 1) opens a port for a service and starts the service only
//! when someone connects, so the kernel names launchd as the port's owner.
//! The Platform reads the definitions offline; the core matches them to
//! Listening Ports and knows where System Settings turns each one off.

use crate::Protocol;

/// A port that one of launchd's service definitions asks launchd to listen
/// on for its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchdService {
    /// The service's label in its definition, such as "com.apple.smbd".
    pub label: String,
    pub port: u16,
    /// TCP, which listens, or UDP.
    pub protocol: Protocol,
    /// Whether the definition ships with macOS (it is under
    /// `/System/Library`), not added by another App.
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

    /// Who holds the port, as the Ports page shows it: "launchd, for File
    /// Sharing (port 445)".
    pub fn owner_text(&self) -> String {
        format!("launchd, for {} (port {})", self.name(), self.port)
    }

    /// How the user closes the port: through the System Settings pane that
    /// turns the service off, when there is one.
    pub fn next_step(&self) -> NextStep {
        if let Some((_, name, pane)) = self.known() {
            return NextStep {
                text: format!(
                    "To close this port, turn off {name} in System Settings > {}.",
                    pane.place
                ),
                settings_pane: Some(*pane),
            };
        }
        if self.ships_with_macos {
            return NextStep {
                text: format!(
                    "{} is part of macOS, and System Settings has no switch for it.",
                    self.label
                ),
                settings_pane: None,
            };
        }
        NextStep {
            text: format!(
                "Another App added {}. To close this port, turn that App off under Allow in \
                 the Background in System Settings > {}.",
                self.label, LOGIN_ITEMS.place
            ),
            settings_pane: Some(LOGIN_ITEMS),
        }
    }

    /// The service's entry in [`KNOWN_SERVICES`]. Only a definition that
    /// ships with macOS can claim one: another App could reuse the label.
    fn known(&self) -> Option<&'static (&'static str, &'static str, SettingsPane)> {
        KNOWN_SERVICES
            .iter()
            .find(|(label, _, _)| self.ships_with_macos && *label == self.label)
    }
}
