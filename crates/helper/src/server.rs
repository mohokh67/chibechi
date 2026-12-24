//! The Helper's side of the XPC connection: it checks every caller's code
//! signature, then answers its requests.

use std::ffi::c_int;
use std::process;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chibechi_core::Value;

use crate::config::HELPER_IDENTIFIER;
use crate::protocol::{
    self, MAX_REPLY_BYTES, ProcessUsage, ProtocolError, REPLY_KEY, REQUEST_KEY, Reply, Request,
};
use crate::requirement::PeerRequirement;
use crate::xpc::{self, Connection, ConnectionRef, ErrorKind, Event};
use crate::{detail, libproc};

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
            message.reply(REPLY_KEY, &answer(request, caller.peer_user()));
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

/// The reply to the request `bytes`, which a caller that met the requirement
/// sent, running as the user `caller`. The request is still checked: it is
/// read-only work, and only on valid PIDs. A reply larger than the app reads
/// is refused instead.
fn answer(bytes: &[u8], caller: libc::uid_t) -> Vec<u8> {
    let reply = match protocol::decode_request(bytes) {
        Ok(Request::ReadUsage { pids }) => Reply::Usage(
            pids.into_iter()
                .map(|pid| ProcessUsage {
                    pid,
                    usage: libproc::read_usage(pid),
                })
                .collect(),
        ),
        Ok(Request::ReadDetail { pid, pid_version }) => read_detail(pid, pid_version, caller),
        Err(error) => Reply::Refused(error),
    };
    let bytes = protocol::encode_reply(&reply);
    if bytes.len() > MAX_REPLY_BYTES {
        return protocol::encode_reply(&Reply::Refused(ProtocolError::TooLarge {
            bytes: bytes.len(),
            limit: MAX_REPLY_BYTES,
        }));
    }
    bytes
}

/// The Process Detail of exactly the Process `pid` with `pid_version`, for
/// a caller running as the user `caller`. The PID version is checked before
/// and after the reads: if the PID went to another Process, or the Process
/// ran another program, in between, nothing read is sent.
fn read_detail(pid: u32, pid_version: u32, caller: libc::uid_t) -> Reply {
    let is_target = || libproc::pid_version(pid) == Value::Available(pid_version);
    let Some(info) = libproc::short_info(pid).filter(|_| is_target()) else {
        return Reply::Detail(None);
    };
    if !may_read_detail(caller, info.pbsi_uid) {
        return Reply::Refused(ProtocolError::NotYourProcess { pid });
    }
    let detail = detail::read_detail(pid);
    Reply::Detail(is_target().then_some(detail))
}

/// Whether the Helper gives a caller running as the user `caller` the
/// Process Detail of a Process of the user `owner`: of the caller's own
/// Processes, and of every Process to root and to admins, who could read it
/// with `sudo` anyway. Any user of this Mac can run ChiBeChi, and the
/// environment of another user's Process can hold that user's passwords and
/// keys.
pub fn may_read_detail(caller: libc::uid_t, owner: libc::uid_t) -> bool {
    caller == 0 || caller == owner || is_admin(caller)
}

/// The admin group, gid 80 on every Mac.
const ADMIN_GROUP: libc::gid_t = 80;

unsafe extern "C" {
    // From `membership.h` in libSystem. A UUID is 16 bytes.
    fn mbr_uid_to_uuid(uid: libc::uid_t, uuid: *mut u8) -> c_int;
    fn mbr_gid_to_uuid(gid: libc::gid_t, uuid: *mut u8) -> c_int;
    fn mbr_check_membership(user: *const u8, group: *const u8, is_member: *mut c_int) -> c_int;
}

/// Whether the user `user` is in the admin group, as Directory Services says.
fn is_admin(user: libc::uid_t) -> bool {
    let mut user_uuid = [0_u8; 16];
    let mut group_uuid = [0_u8; 16];
    let mut is_member: c_int = 0;
    // SAFETY: each UUID buffer has the 16 bytes the calls write, and
    // `is_member` is a valid place for the answer.
    let answered = unsafe {
        mbr_uid_to_uuid(user, user_uuid.as_mut_ptr()) == 0
            && mbr_gid_to_uuid(ADMIN_GROUP, group_uuid.as_mut_ptr()) == 0
            && mbr_check_membership(user_uuid.as_ptr(), group_uuid.as_ptr(), &mut is_member) == 0
    };
    answered && is_member == 1
}
