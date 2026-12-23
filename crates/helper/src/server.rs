//! The Helper's side of the XPC connection: it checks every caller's code
//! signature, then answers its requests.

use std::ffi::{CStr, CString};
use std::process;

use crate::config::HELPER_IDENTIFIER;
use crate::libproc;
use crate::protocol::{self, ProcessUsage, Reply, Request};
use crate::requirement::PeerRequirement;
use crate::xpc::{self, Connection, ConnectionRef, ErrorKind, Event};

/// The key of the request data in a message.
pub(crate) const REQUEST_KEY: &CStr = c"request";
/// The key of the reply data in a reply.
pub(crate) const REPLY_KEY: &CStr = c"reply";

/// Runs the Helper: answers the ChiBeChi app on the Helper's XPC service until
/// launchd stops it. Exits at once if this copy has no Team ID to check
/// callers against, or if launchd did not start it.
pub fn run() -> ! {
    let requirement = match PeerRequirement::chibechi_app() {
        Ok(requirement) => requirement,
        Err(error) => {
            eprintln!("chibechi-helper: {error}");
            process::exit(1);
        }
    };
    let name = CString::new(HELPER_IDENTIFIER).expect("the identifier has no NUL byte");
    let listener = Connection::listen_as(&name);
    // The listener fails only when launchd did not start this program for
    // the service, so there is nothing to answer.
    serve(listener.get(), requirement, || process::exit(1));
    xpc::run_forever()
}

/// Answers every caller on `listener` that meets `requirement`, and turns
/// away the rest. Calls `on_listener_error` when the listener fails.
pub(crate) fn serve(
    listener: ConnectionRef,
    requirement: PeerRequirement,
    on_listener_error: impl Fn() + Send + Sync + 'static,
) {
    listener.set_event_handler(move |event| match event {
        Event::Connection(caller) => accept(caller, &requirement),
        Event::Error(ErrorKind::Invalid) => on_listener_error(),
        Event::Message(_) | Event::Error(_) => {}
    });
    listener.resume();
}

/// Answers `caller` if it meets `requirement`. XPC checks the requirement on
/// every message, and the Helper closes the connection at the first message
/// that fails it.
fn accept(caller: ConnectionRef, requirement: &PeerRequirement) {
    // When XPC cannot set the requirement it checks nothing, so close the
    // connection instead of answering an unchecked caller.
    if caller.require(requirement).is_err() {
        caller.close();
        return;
    }
    caller.set_event_handler(move |event| match event {
        Event::Message(message) => {
            let request = message.data(REQUEST_KEY).unwrap_or_default();
            message.reply(REPLY_KEY, &answer(request));
        }
        // The caller failed the requirement, left, or macOS is shutting down.
        Event::Error(_) | Event::Connection(_) => caller.cancel(),
    });
    caller.resume();
}

/// The reply to the request `bytes`, which a caller that met the requirement
/// sent. The request is still checked: it is read-only work, and only on
/// valid PIDs.
pub(crate) fn answer(bytes: &[u8]) -> Vec<u8> {
    let reply = match protocol::decode_request(bytes) {
        Ok(Request::ReadUsage { pids }) => Reply::Usage(
            pids.into_iter()
                .map(|pid| ProcessUsage {
                    pid,
                    usage: libproc::read_usage(pid),
                })
                .collect(),
        ),
        Err(error) => Reply::Refused(error),
    };
    protocol::encode_reply(&reply)
}
