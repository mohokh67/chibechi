//! The System Settings panes ChiBeChi can send the user to.

/// A System Settings pane ChiBeChi can open for the user. Each one has a
/// fixed address in this list, so ChiBeChi never opens an address made from
/// data it read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPane {
    /// Privacy & Security > Location Services, where the user turns
    /// Location Services on and allows Apps to use it.
    LocationServices,
    /// General > Storage: what takes up the disk, and ways to free space.
    Storage,
    /// Spotlight: which folders Spotlight leaves out of its search.
    Spotlight,
    /// Time Machine: backup progress, and skipping a backup.
    TimeMachine,
    /// General > Software Update: what macOS downloads and installs.
    SoftwareUpdate,
    /// General > Sharing > File Sharing (smbd).
    FileSharing,
    /// General > Sharing > Remote Login (sshd).
    RemoteLogin,
    /// General > Sharing > Screen Sharing.
    ScreenSharing,
    /// General > Sharing > Remote Apple Events.
    RemoteAppleEvents,
    /// General > Sharing > Printer Sharing.
    PrinterSharing,
    /// General > Sharing, for a service with no row of its own to point
    /// at, such as Internet Sharing.
    Sharing,
    /// General > Login Items & Extensions, where the user turns off what
    /// another App runs in the background.
    LoginItems,
}

impl SettingsPane {
    /// The pane's name, as System Settings shows it.
    pub fn name(self) -> &'static str {
        match self {
            SettingsPane::LocationServices => "Location Services",
            SettingsPane::Storage => "Storage",
            SettingsPane::Spotlight => "Spotlight",
            SettingsPane::TimeMachine => "Time Machine",
            SettingsPane::SoftwareUpdate => "Software Update",
            SettingsPane::FileSharing => "File Sharing",
            SettingsPane::RemoteLogin => "Remote Login",
            SettingsPane::ScreenSharing => "Screen Sharing",
            SettingsPane::RemoteAppleEvents => "Remote Apple Events",
            SettingsPane::PrinterSharing => "Printer Sharing",
            SettingsPane::Sharing => "Sharing",
            SettingsPane::LoginItems => "Login Items & Extensions",
        }
    }

    /// The address that opens the pane. Most are the bundle ID of the pane's
    /// System Settings extension (checked on macOS 27.3) after
    /// `x-apple.systempreferences:`. The Sharing rows use the
    /// `Services_*` anchors from the strings of the Sharing extension.
    pub fn url(self) -> &'static str {
        match self {
            SettingsPane::LocationServices => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices"
            }
            SettingsPane::Storage => "x-apple.systempreferences:com.apple.settings.Storage",
            SettingsPane::Spotlight => {
                "x-apple.systempreferences:com.apple.Spotlight-Settings.extension"
            }
            SettingsPane::TimeMachine => {
                "x-apple.systempreferences:com.apple.Time-Machine-Settings.extension"
            }
            SettingsPane::SoftwareUpdate => {
                "x-apple.systempreferences:com.apple.Software-Update-Settings.extension"
            }
            SettingsPane::FileSharing => {
                "x-apple.systempreferences:com.apple.preferences.sharing?Services_PersonalFileSharing"
            }
            SettingsPane::RemoteLogin => {
                "x-apple.systempreferences:com.apple.preferences.sharing?Services_RemoteLogin"
            }
            SettingsPane::ScreenSharing => {
                "x-apple.systempreferences:com.apple.preferences.sharing?Services_ScreenSharing"
            }
            SettingsPane::RemoteAppleEvents => {
                "x-apple.systempreferences:com.apple.preferences.sharing?Services_RemoteAppleEvent"
            }
            SettingsPane::PrinterSharing => {
                "x-apple.systempreferences:com.apple.preferences.sharing?Services_PrinterSharing"
            }
            SettingsPane::Sharing => "x-apple.systempreferences:com.apple.preferences.sharing",
            SettingsPane::LoginItems => {
                "x-apple.systempreferences:com.apple.LoginItems-Settings.extension"
            }
        }
    }
}
