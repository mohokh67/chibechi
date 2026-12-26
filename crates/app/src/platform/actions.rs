//! Runs Process Actions by sending Unix signals, and asks Apps to quit the
//! way Cmd-Q does.
//!
//! Each signal names its Process by PID and PID version together, so a stale
//! or reused PID is never signalled ([`send_signal`], which the Helper uses
//! too).

use chibechi_core::{ActionError, ActionTarget, ProcessAction, Value};
use chibechi_helper::libproc::send_signal;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;

use super::processes::pid_version;

/// Sends the signal of `action` to exactly the Process `target`.
pub(super) fn run(target: ActionTarget, action: ProcessAction) -> Result<(), ActionError> {
    send_signal(target, action.signal()).map_err(|error| match error.raw_os_error() {
        Some(libc::ESRCH) => ActionError::Ended,
        Some(libc::EPERM) => ActionError::NeedsHelper,
        _ => ActionError::MacOsError(error.to_string()),
    })
}

/// Asks the App whose own Process is `target` to quit, the way Cmd-Q does:
/// `NSRunningApplication` sends it the quit Apple event, so it can ask to
/// save work and end its helpers. macOS needs no permission for it (checked
/// on macOS 27.3). A Process that macOS does not run as an App, such as a
/// background program inside a bundle, cannot get Cmd-Q, so it gets SIGTERM,
/// as Quit on a Process does.
pub(super) fn quit_app(target: ActionTarget) -> Result<(), ActionError> {
    autoreleasepool(|_| {
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(
            target.pid as libc::pid_t,
        ) else {
            return run(target, ProcessAction::Quit);
        };
        // The App object names the App that had the PID when it was made.
        // The Process the user saw had the PID since before then, so if the
        // PID still has its PID version, the object names that Process.
        if pid_version(target.pid) != Value::Available(target.pid_version) || app.isTerminated() {
            return Err(ActionError::Ended);
        }
        if app.terminate() {
            Ok(())
        } else {
            Err(ActionError::MacOsError(
                "the App did not take the request to quit".into(),
            ))
        }
    })
}
