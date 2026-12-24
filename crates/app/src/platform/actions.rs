//! Runs Process Actions by sending Unix signals, and asks Apps to quit the
//! way Cmd-Q does.
//!
//! Each signal names its Process by PID and PID version together, in an
//! audit token, and the kernel checks both as it delivers the signal
//! (`proc_signal_with_audittoken` in `libproc.h`). If the PID belongs to
//! another Process by now, or the Process runs another program, the PID
//! version differs and the kernel sends nothing (ESRCH). So a stale or
//! reused PID is never signalled. Checked on macOS 27.3.

use std::ffi::c_int;
use std::io;

use chibechi_core::{ActionError, ActionTarget, ProcessAction, Signal, Value};
use chibechi_helper::libproc::pid_version;
use mach2::message::audit_token_t;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;

unsafe extern "C" {
    /// Sends `sig` to the Process in `audittoken` if its PID and PID version
    /// still match. Returns 0, or an errno value.
    fn proc_signal_with_audittoken(audittoken: *mut audit_token_t, sig: c_int) -> c_int;
}

/// Where an audit token keeps the PID and the PID version (libbsm's
/// `audit_token_to_pid` and `audit_token_to_pidversion`). The kernel reads
/// only these two to find the Process.
const TOKEN_PID: usize = 5;
const TOKEN_PID_VERSION: usize = 7;

/// Sends the signal of `action` to exactly the Process `target`.
pub(super) fn run(target: ActionTarget, action: ProcessAction) -> Result<(), ActionError> {
    let mut token = audit_token_t { val: [0; 8] };
    token.val[TOKEN_PID] = target.pid;
    token.val[TOKEN_PID_VERSION] = target.pid_version;
    // SAFETY: `token` is a valid audit token for the call to read.
    let error = unsafe { proc_signal_with_audittoken(&mut token, number(action.signal())) };
    match error {
        0 => Ok(()),
        libc::ESRCH => Err(ActionError::Ended),
        libc::EPERM => Err(ActionError::NeedsHelper),
        error => Err(ActionError::MacOsError(
            io::Error::from_raw_os_error(error).to_string(),
        )),
    }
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

/// The number macOS gives `signal`.
fn number(signal: Signal) -> c_int {
    match signal {
        Signal::SIGHUP => libc::SIGHUP,
        Signal::SIGINT => libc::SIGINT,
        Signal::SIGQUIT => libc::SIGQUIT,
        Signal::SIGILL => libc::SIGILL,
        Signal::SIGTRAP => libc::SIGTRAP,
        Signal::SIGABRT => libc::SIGABRT,
        Signal::SIGEMT => libc::SIGEMT,
        Signal::SIGFPE => libc::SIGFPE,
        Signal::SIGKILL => libc::SIGKILL,
        Signal::SIGBUS => libc::SIGBUS,
        Signal::SIGSEGV => libc::SIGSEGV,
        Signal::SIGSYS => libc::SIGSYS,
        Signal::SIGPIPE => libc::SIGPIPE,
        Signal::SIGALRM => libc::SIGALRM,
        Signal::SIGTERM => libc::SIGTERM,
        Signal::SIGURG => libc::SIGURG,
        Signal::SIGSTOP => libc::SIGSTOP,
        Signal::SIGTSTP => libc::SIGTSTP,
        Signal::SIGCONT => libc::SIGCONT,
        Signal::SIGCHLD => libc::SIGCHLD,
        Signal::SIGTTIN => libc::SIGTTIN,
        Signal::SIGTTOU => libc::SIGTTOU,
        Signal::SIGIO => libc::SIGIO,
        Signal::SIGXCPU => libc::SIGXCPU,
        Signal::SIGXFSZ => libc::SIGXFSZ,
        Signal::SIGVTALRM => libc::SIGVTALRM,
        Signal::SIGPROF => libc::SIGPROF,
        Signal::SIGWINCH => libc::SIGWINCH,
        Signal::SIGINFO => libc::SIGINFO,
        Signal::SIGUSR1 => libc::SIGUSR1,
        Signal::SIGUSR2 => libc::SIGUSR2,
    }
}
