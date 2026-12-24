//! The System Settings panes ChiBeChi can send the user to.

/// A System Settings pane ChiBeChi can open for the user. Each one has a
/// fixed address in this list, so ChiBeChi never opens an address made from
/// data it read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPane {
    /// Privacy & Security > Location Services, where the user turns
    /// Location Services on and allows Apps to use it.
    LocationServices,
}

impl SettingsPane {
    /// The pane's name, as System Settings shows it.
    pub fn name(self) -> &'static str {
        match self {
            SettingsPane::LocationServices => "Location Services",
        }
    }

    /// The address that opens the pane.
    pub fn url(self) -> &'static str {
        match self {
            SettingsPane::LocationServices => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices"
            }
        }
    }
}
