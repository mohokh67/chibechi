//! The small part of the XPC C API that ChiBeChi uses, behind safe types.
//!
//! XPC objects are thread-safe, and XPC copies each handler block it is
//! given, so handlers are plain `Fn` closures that may run on any thread.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::slice;

use block2::{Block, RcBlock};

use crate::requirement::PeerRequirement;

/// An `xpc_object_t`.
type RawObject = *mut c_void;

/// A global XPC object, such as a type or an error, known by its address.
#[repr(C)]
struct Global {
    _private: [u8; 0],
}

/// `XPC_CONNECTION_MACH_SERVICE_LISTENER`
const MACH_SERVICE_LISTENER: u64 = 1 << 0;
/// `XPC_CONNECTION_MACH_SERVICE_PRIVILEGED`: the service is a launch daemon.
const MACH_SERVICE_PRIVILEGED: u64 = 1 << 1;

unsafe extern "C" {
    static _xpc_type_connection: Global;
    static _xpc_type_dictionary: Global;
    static _xpc_type_error: Global;
    static _xpc_error_connection_invalid: Global;
    static _xpc_error_connection_interrupted: Global;
    static _xpc_error_peer_code_signing_requirement: Global;

    fn xpc_get_type(object: RawObject) -> *const Global;
    fn xpc_release(object: RawObject);

    fn xpc_connection_create_mach_service(
        name: *const c_char,
        queue: *mut c_void,
        flags: u64,
    ) -> RawObject;
    #[cfg(test)]
    fn xpc_connection_create(name: *const c_char, queue: *mut c_void) -> RawObject;
    #[cfg(test)]
    fn xpc_endpoint_create(connection: RawObject) -> RawObject;
    #[cfg(test)]
    fn xpc_connection_create_from_endpoint(endpoint: RawObject) -> RawObject;
    fn xpc_connection_set_peer_code_signing_requirement(
        connection: RawObject,
        requirement: *const c_char,
    ) -> c_int;
    fn xpc_connection_set_event_handler(connection: RawObject, handler: &Block<dyn Fn(RawObject)>);
    fn xpc_connection_get_euid(connection: RawObject) -> libc::uid_t;
    fn xpc_connection_resume(connection: RawObject);
    fn xpc_connection_cancel(connection: RawObject);
    fn xpc_connection_send_message(connection: RawObject, message: RawObject);
    fn xpc_connection_send_message_with_reply(
        connection: RawObject,
        message: RawObject,
        queue: *mut c_void,
        handler: &Block<dyn Fn(RawObject)>,
    );

    fn xpc_dictionary_create_empty() -> RawObject;
    fn xpc_dictionary_create_reply(original: RawObject) -> RawObject;
    fn xpc_dictionary_set_data(
        dictionary: RawObject,
        key: *const c_char,
        bytes: *const c_void,
        length: usize,
    );
    fn xpc_dictionary_get_data(
        dictionary: RawObject,
        key: *const c_char,
        length: *mut usize,
    ) -> *const c_void;
    fn xpc_dictionary_get_remote_connection(dictionary: RawObject) -> RawObject;

    fn dispatch_main() -> !;
}

/// What an event handler receives.
pub(crate) enum Event<'a> {
    /// A new caller, on a listener.
    Connection(ConnectionRef),
    /// A message, or the reply to one.
    Message(Message<'a>),
    Error(ErrorKind),
}

/// Why a connection failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorKind {
    /// The connection is closed for good: the service does not exist, or
    /// either end cancelled it.
    Invalid,
    /// The other end closed the connection, and may answer a new message.
    Interrupted,
    /// The other end does not meet the code-signing requirement.
    PeerForbidden,
    Other,
}

impl Event<'_> {
    /// # Safety
    ///
    /// `object` must be a valid XPC object for `'a`.
    unsafe fn of<'a>(object: RawObject) -> Event<'a> {
        // SAFETY: the caller passes a valid object; the globals are only
        // compared by address.
        unsafe {
            let kind = xpc_get_type(object);
            if kind == &raw const _xpc_type_connection {
                Event::Connection(ConnectionRef(object))
            } else if kind == &raw const _xpc_type_dictionary {
                Event::Message(Message(object, PhantomData))
            } else if kind == &raw const _xpc_type_error {
                let object = object.cast_const().cast::<Global>();
                Event::Error(if object == &raw const _xpc_error_connection_invalid {
                    ErrorKind::Invalid
                } else if object == &raw const _xpc_error_connection_interrupted {
                    ErrorKind::Interrupted
                } else if object == &raw const _xpc_error_peer_code_signing_requirement {
                    ErrorKind::PeerForbidden
                } else {
                    ErrorKind::Other
                })
            } else {
                Event::Error(ErrorKind::Other)
            }
        }
    }
}

/// Wraps `handler` in a block that XPC can call with each object.
fn block(handler: impl Fn(Event<'_>) + Send + Sync + 'static) -> RcBlock<dyn Fn(RawObject)> {
    RcBlock::new(move |object: RawObject| {
        // SAFETY: XPC calls a handler with an object that stays valid until
        // the handler returns.
        handler(unsafe { Event::of(object) })
    })
}

/// A connection that ChiBeChi created. Dropping it cancels it.
pub(crate) struct Connection(NonNull<c_void>);

// SAFETY: XPC connections may be used from any thread.
unsafe impl Send for Connection {}

impl Connection {
    /// The listener of the launchd service `name`, which only a program
    /// launchd started for that service can be.
    pub(crate) fn listen_as(name: &str) -> Self {
        Self::mach_service(name, MACH_SERVICE_LISTENER)
    }

    /// A connection to the launch daemon service `name`.
    pub(crate) fn to_daemon(name: &str) -> Self {
        Self::mach_service(name, MACH_SERVICE_PRIVILEGED)
    }

    fn mach_service(name: &str, flags: u64) -> Self {
        let name = CString::new(name).expect("a service name has no NUL byte");
        // SAFETY: `name` is a C string; a null queue picks the default one.
        Self::owned(unsafe {
            xpc_connection_create_mach_service(name.as_ptr(), ptr::null_mut(), flags)
        })
    }

    /// A listener with no service name, which only this process can reach,
    /// through [`Connection::to_listener`].
    #[cfg(test)]
    pub(crate) fn anonymous_listener() -> Self {
        // SAFETY: a null name makes an anonymous listener; a null queue picks
        // the default one.
        Self::owned(unsafe { xpc_connection_create(ptr::null(), ptr::null_mut()) })
    }

    /// A connection to `listener`, in this process.
    #[cfg(test)]
    pub(crate) fn to_listener(listener: &Connection) -> Self {
        // SAFETY: `listener` is a valid listener; the endpoint is released
        // once the connection is made from it.
        unsafe {
            let endpoint = xpc_endpoint_create(listener.get().0);
            let connection = xpc_connection_create_from_endpoint(endpoint);
            xpc_release(endpoint);
            Self::owned(connection)
        }
    }

    fn owned(object: RawObject) -> Self {
        Self(NonNull::new(object).expect("XPC returns a connection or aborts"))
    }

    pub(crate) fn get(&self) -> ConnectionRef {
        ConnectionRef(self.0.as_ptr())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: the connection is owned, and released only here.
        unsafe {
            xpc_connection_cancel(self.0.as_ptr());
            xpc_release(self.0.as_ptr());
        }
    }
}

/// A connection that is valid while ChiBeChi uses it: one it owns, or a
/// caller's connection, which XPC keeps alive until it is cancelled.
#[derive(Clone, Copy)]
pub(crate) struct ConnectionRef(RawObject);

// SAFETY: XPC connections may be used from any thread.
unsafe impl Send for ConnectionRef {}
// SAFETY: as above.
unsafe impl Sync for ConnectionRef {}

impl ConnectionRef {
    /// Makes XPC check every message from the other end against
    /// `requirement`. Call it once, before [`ConnectionRef::resume`].
    ///
    /// On an error, such as a requirement XPC cannot parse, XPC checks
    /// nothing at all, so the caller must not use the connection.
    pub(crate) fn require(self, requirement: &PeerRequirement) -> Result<(), c_int> {
        // SAFETY: the connection is valid, the requirement is a C string.
        match unsafe {
            xpc_connection_set_peer_code_signing_requirement(
                self.0,
                requirement.as_c_str().as_ptr(),
            )
        } {
            0 => Ok(()),
            error => Err(error),
        }
    }

    /// Calls `handler` with every event of the connection. Call it before
    /// [`ConnectionRef::resume`].
    pub(crate) fn set_event_handler(self, handler: impl Fn(Event<'_>) + Send + Sync + 'static) {
        // SAFETY: the connection is valid; XPC copies the block.
        unsafe { xpc_connection_set_event_handler(self.0, &block(handler)) }
    }

    pub(crate) fn resume(self) {
        // SAFETY: the connection is valid.
        unsafe { xpc_connection_resume(self.0) }
    }

    pub(crate) fn cancel(self) {
        // SAFETY: the connection is valid; cancelling twice does nothing.
        unsafe { xpc_connection_cancel(self.0) }
    }

    /// The user the program at the other end runs as, which the kernel
    /// gives XPC with each message: the other end cannot choose it.
    pub(crate) fn peer_user(self) -> libc::uid_t {
        // SAFETY: the connection is valid.
        unsafe { xpc_connection_get_euid(self.0) }
    }

    /// Closes a connection that is not resumed yet, without delivering any
    /// message: cancelled before it resumes, it gets only its final error.
    pub(crate) fn close(self) {
        self.set_event_handler(|_| {});
        self.cancel();
        self.resume();
    }

    /// Sends `message`, then calls `handler` once with the reply or the
    /// error that came instead.
    pub(crate) fn send_with_reply(
        self,
        message: &Dictionary,
        handler: impl Fn(Event<'_>) + Send + Sync + 'static,
    ) {
        // SAFETY: the connection and the message are valid; a null queue is
        // the connection's own; XPC copies the block.
        unsafe {
            xpc_connection_send_message_with_reply(
                self.0,
                message.0.as_ptr(),
                ptr::null_mut(),
                &block(handler),
            );
        }
    }
}

/// A dictionary that ChiBeChi created, to send.
pub(crate) struct Dictionary(NonNull<c_void>);

impl Dictionary {
    /// A dictionary that holds only `bytes`, under `key`.
    pub(crate) fn with_data(key: &CStr, bytes: &[u8]) -> Self {
        // SAFETY: XPC copies `bytes` and `key` into the new dictionary.
        unsafe {
            let dictionary = NonNull::new(xpc_dictionary_create_empty())
                .expect("XPC returns a dictionary or aborts");
            xpc_dictionary_set_data(
                dictionary.as_ptr(),
                key.as_ptr(),
                bytes.as_ptr().cast(),
                bytes.len(),
            );
            Self(dictionary)
        }
    }
}

impl Drop for Dictionary {
    fn drop(&mut self) {
        // SAFETY: the dictionary is owned, and released only here.
        unsafe { xpc_release(self.0.as_ptr()) }
    }
}

/// A dictionary that XPC delivered, valid while the handler runs.
pub(crate) struct Message<'a>(RawObject, PhantomData<&'a ()>);

impl<'a> Message<'a> {
    /// The data under `key`, or `None` when there is no data under it.
    pub(crate) fn data(&self, key: &CStr) -> Option<&'a [u8]> {
        let mut length = 0;
        // SAFETY: the message is a valid dictionary and `key` a C string.
        let bytes = unsafe { xpc_dictionary_get_data(self.0, key.as_ptr(), &mut length) };
        if bytes.is_null() {
            return None;
        }
        // SAFETY: XPC gives `length` bytes at `bytes`, owned by the message.
        Some(unsafe { slice::from_raw_parts(bytes.cast(), length) })
    }

    /// Answers the message with `bytes` under `key`, if its sender waits for
    /// a reply.
    pub(crate) fn reply(&self, key: &CStr, bytes: &[u8]) {
        // SAFETY: the message is a valid dictionary. A reply dictionary is
        // null when the sender waits for none; otherwise it is owned here and
        // released after XPC sends it to the connection the message came on.
        unsafe {
            let reply = xpc_dictionary_create_reply(self.0);
            if reply.is_null() {
                return;
            }
            xpc_dictionary_set_data(reply, key.as_ptr(), bytes.as_ptr().cast(), bytes.len());
            xpc_connection_send_message(xpc_dictionary_get_remote_connection(self.0), reply);
            xpc_release(reply);
        }
    }
}

/// Runs the dispatch queues, which call the XPC handlers, until the program
/// exits.
pub(crate) fn run_forever() -> ! {
    // SAFETY: called once, from the main thread.
    unsafe { dispatch_main() }
}
