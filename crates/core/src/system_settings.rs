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
        }
    }

    /// The address that opens the pane. Most are the bundle ID of the pane's
    /// System Settings extension (checked on macOS 27.3) after
    /// `x-apple.systempreferences:`.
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
        }
    }
}
