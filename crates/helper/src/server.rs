//! The Helper's side of the XPC connection: it checks every caller's code
//! signature, then answers its requests.

use std::process;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chibechi_core::{ActionError, ActionTarget, ProcessAction};

use crate::admin;
use crate::config::HELPER_IDENTIFIER;
use crate::libproc;
use crate::protocol::{self, ProcessUsage, ProtocolError, REPLY_KEY, REQUEST_KEY, Reply, Request};
use crate::requirement::PeerRequirement;
use crate::xpc::{self, Connection, ConnectionRef, ErrorKind, Event};

/// Runs the Helper: answers the ChiBeChi app on the Helper's XPC service.
/// Exits when the last caller leaves, so the Helper runs only while ChiBeChi
/// does and an updated Helper starts fresh; launchd starts it again for the
/// next caller. Exits at once if this copy has no Team ID to check callers
/// against, or if launchd did not start it.
pub fn run() -> ! {
    let requirement = match PeerRequirement::chibechi_app() {
        Ok(requirement) => requirement,
        Err(error) => {
            eprintln!("chibechi-helper: {error}");
            process::exit(1);
        }
    };
    let listener = Connection::listen_as(HELPER_IDENTIFIER);
    serve(listener.get(), requirement, || process::exit(0));
    xpc::run_forever()
}

/// Answers every caller on `listener` that meets `requirement`, and turns
/// away the rest. Calls `on_idle` when the last caller leaves, or when the
/// listener fails, which happens only when launchd did not start this
/// program for the service.
pub(crate) fn serve(
    listener: ConnectionRef,
    requirement: PeerRequirement,
    on_idle: impl Fn() + Send + Sync + 'static,
) {
    let on_idle: Arc<dyn Fn() + Send + Sync> = Arc::new(on_idle);
    let callers = Arc::new(AtomicUsize::new(0));
    listener.set_event_handler(move |event| match event {
        Event::Connection(caller) => accept(caller, &requirement, &callers, &on_idle),
        Event::Error(ErrorKind::Invalid) => on_idle(),
        Event::Message(_) | Event::Error(_) => {}
    });
    listener.resume();
}

/// Answers `caller` if it meets `requirement`. XPC checks the requirement on
/// every message, and the Helper closes the connection at the first message
/// that fails it. `callers` counts the callers being answered.
fn accept(
    caller: ConnectionRef,
    requirement: &PeerRequirement,
    callers: &Arc<AtomicUsize>,
    on_idle: &Arc<dyn Fn() + Send + Sync>,
) {
    // When XPC cannot set the requirement it checks nothing, so close the
    // connection instead of answering an unchecked caller.
    if caller.require(requirement).is_err() {
        caller.close();
        return;
    }
    callers.fetch_add(1, Ordering::SeqCst);
    let callers = Arc::clone(callers);
    let on_idle = Arc::clone(on_idle);
    caller.set_event_handler(move |event| match event {
        Event::Message(message) => {
            let request = message.data(REQUEST_KEY).unwrap_or_default();
            message.reply(REPLY_KEY, &answer(request, caller.peer_euid()));
        }
        // The connection's last event: it is closed for good.
        Event::Error(ErrorKind::Invalid) => {
            if callers.fetch_sub(1, Ordering::SeqCst) == 1 {
                on_idle();
            }
        }
        // The caller failed the requirement, or macOS is shutting down.
        Event::Error(_) | Event::Connection(_) => caller.cancel(),
    });
    caller.resume();
}

/// The reply to the request `bytes`, which a caller that met the code-signing
/// requirement sent, running as the user `caller_uid`. The request is still
/// checked ([`protocol::decode_request`]): data reads only on valid PIDs, and
/// one of the five Process Actions, never on a Critical Process, and only
/// for an admin.
pub fn answer(bytes: &[u8], caller_uid: u32) -> Vec<u8> {
    let reply = match protocol::decode_request(bytes) {
        Ok(Request::ReadUsage { pids }) => Reply::Usage(
            pids.into_iter()
                .map(|pid| ProcessUsage {
                    pid,
                    usage: libproc::read_usage(pid),
                })
                .collect(),
        ),
        Ok(Request::RunAction {
            pid,
            pid_version,
            action,
        }) => run_action(ActionTarget { pid, pid_version }, action, caller_uid),
        Err(error) => Reply::Refused(error),
    };
    protocol::encode_reply(&reply)
}

/// Runs `action` on exactly the Process `target`, with the Helper's root
/// rights, if the user `caller_uid` is an admin.
fn run_action(target: ActionTarget, action: ProcessAction, caller_uid: u32) -> Reply {
    if !admin::is_admin(caller_uid) {
        return Reply::Refused(ProtocolError::NotAdmin { uid: caller_uid });
    }
    Reply::Action(
        libproc::send_signal(target, action.signal()).map_err(|error| match error.raw_os_error() {
            Some(libc::ESRCH) => ActionError::Ended,
            _ => ActionError::MacOsError(error.to_string()),
        }),
    )
}
