//! Installs and removes the Helper: a launch daemon that ChiBeChi registers
//! with SMAppService from inside ChiBeChi.app (ADR 0002). macOS runs it only
//! after an admin allows it in System Settings.

use chibechi_helper::PeerRequirement;
use chibechi_helper::config::HELPER_IDENTIFIER;
use objc2::rc::Retained;
use objc2_foundation::NSString;
use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// Where the Helper stands after the user asked to install it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    /// macOS runs the Helper.
    Running,
    /// macOS waits for an admin to allow the Helper in System Settings, which
    /// ChiBeChi opened.
    NeedsApproval,
}

/// Registers the Helper with macOS, or says why it could not.
pub fn install() -> Result<Installed, String> {
    // A Helper that this copy cannot check would never be asked anything.
    PeerRequirement::chibechi_helper().map_err(|error| error.to_string())?;
    let service = daemon();
    // SAFETY: ServiceManagement calls on a valid service, on the main thread.
    unsafe {
        let registered = service.registerAndReturnError();
        match service.status() {
            SMAppServiceStatus::Enabled => Ok(Installed::Running),
            SMAppServiceStatus::RequiresApproval => {
                SMAppService::openSystemSettingsLoginItems();
                Ok(Installed::NeedsApproval)
            }
            SMAppServiceStatus::NotFound => Err(String::from(
                "macOS did not find the Helper inside ChiBeChi. Install it from ChiBeChi.app.",
            )),
            _ => Err(match registered {
                Err(error) => error.localizedDescription().to_string(),
                Ok(()) => String::from("macOS did not register the Helper."),
            }),
        }
    }
}

/// Unregisters the Helper, which also stops it, or says why it could not.
pub fn uninstall() -> Result<(), String> {
    let service = daemon();
    // SAFETY: as in `install`.
    unsafe {
        if service.status() == SMAppServiceStatus::NotRegistered {
            return Ok(());
        }
        service
            .unregisterAndReturnError()
            .map_err(|error| error.localizedDescription().to_string())
    }
}

/// The Helper's launch daemon, from its property list in
/// `ChiBeChi.app/Contents/Library/LaunchDaemons`.
fn daemon() -> Retained<SMAppService> {
    let plist_name = NSString::from_str(&format!("{HELPER_IDENTIFIER}.plist"));
    // SAFETY: a ServiceManagement call with a valid string.
    unsafe { SMAppService::daemonServiceWithPlistName(&plist_name) }
}
