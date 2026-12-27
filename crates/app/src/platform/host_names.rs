//! Host names for the remote addresses of Connections, looked up off the
//! main thread so a slow answer never holds up a Sample.
//!
//! Only while the user has host names on. Until they first turn them on, no
//! thread runs; while they are off, nothing is asked. A lookup asks macOS's
//! resolver, which can send a DNS query with the address. Names stay in
//! memory only, for a while, and are forgotten when host names turn off.

use std::collections::{HashMap, VecDeque};
use std::ffi::CStr;
use std::mem;
use std::net::IpAddr;
use std::os::raw::c_char;
use std::ptr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How many lookups run at once.
const WORKERS: usize = 2;

/// How long ChiBeChi waits for a name before it shows only the address.
const TIMEOUT: Duration = Duration::from_secs(5);

/// How long ChiBeChi keeps a name, or the lack of one, before it asks
/// again.
const KEEP_FOR: Duration = Duration::from_secs(10 * 60);

/// The most addresses ChiBeChi keeps names for.
const MAX_ADDRESSES: usize = 4096;

/// The longest host name DNS allows.
const MAX_NAME_BYTES: usize = 253;

/// Looks up host names in the background and keeps them for a while.
pub(super) struct HostNames {
    shared: Arc<Shared>,
    workers_started: bool,
}

struct Shared {
    state: Mutex<State>,
    /// Wakes a worker when there is an address to look up, or to stop.
    work: Condvar,
}

#[derive(Default)]
struct State {
    on: bool,
    /// Set when the Platform goes, so the workers stop.
    closed: bool,
    /// Addresses to look up, each with the time it was asked.
    queue: VecDeque<(IpAddr, Instant)>,
    lookups: HashMap<IpAddr, Lookup>,
}

enum Lookup {
    /// Asked at this time, with no answer yet.
    Asked(Instant),
    /// Answered at this time: the name, or `None` when the address has no
    /// name or no answer came in time.
    Answered(Option<String>, Instant),
}

impl State {
    /// Takes the next address to look up from the queue. One that waited
    /// past the timeout is dropped: its answer would come too late to show,
    /// so ChiBeChi sends no query for it.
    fn next_lookup(&mut self, now: Instant) -> Option<(IpAddr, Instant)> {
        while let Some((address, asked)) = self.queue.pop_front() {
            if now.duration_since(asked) < TIMEOUT {
                return Some((address, asked));
            }
        }
        None
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl HostNames {
    pub(super) fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State::default()),
                work: Condvar::new(),
            }),
            workers_started: false,
        }
    }

    /// Turns lookups on or off. Off forgets every name and drops every
    /// lookup not yet started.
    pub(super) fn look_up(&mut self, on: bool) {
        let mut state = self.shared.lock();
        state.on = on;
        if !on {
            state.queue.clear();
            state.lookups.clear();
        }
        drop(state);
        if on && !self.workers_started {
            self.workers_started = true;
            for _ in 0..WORKERS {
                let shared = Arc::clone(&self.shared);
                // Without the thread, names never come and addresses show.
                let _ = thread::Builder::new()
                    .name("host names".into())
                    .spawn(move || work(&shared));
            }
        }
    }

    /// The host name of `address` when it is known, or `None` while off,
    /// while its lookup runs, or when it has no name. An address not yet
    /// asked is queued for a lookup.
    pub(super) fn name(&mut self, address: IpAddr) -> Option<String> {
        let mut guard = self.shared.lock();
        let state = &mut *guard;
        if !state.on {
            return None;
        }
        let now = Instant::now();
        match state.lookups.get(&address) {
            Some(Lookup::Answered(name, at)) if now.duration_since(*at) < KEEP_FOR => {
                return name.clone();
            }
            Some(Lookup::Asked(at)) if now.duration_since(*at) < TIMEOUT => return None,
            Some(Lookup::Asked(_)) => {
                // No answer in time: show the address, and ask again later.
                state.lookups.insert(address, Lookup::Answered(None, now));
                return None;
            }
            _ => {}
        }
        if state.lookups.len() >= MAX_ADDRESSES {
            state.lookups.retain(|_, lookup| match lookup {
                Lookup::Asked(at) => now.duration_since(*at) < TIMEOUT,
                Lookup::Answered(_, at) => now.duration_since(*at) < KEEP_FOR,
            });
            if state.lookups.len() >= MAX_ADDRESSES {
                return None;
            }
        }
        state.lookups.insert(address, Lookup::Asked(now));
        state.queue.push_back((address, now));
        self.shared.work.notify_one();
        None
    }
}

impl Drop for HostNames {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.closed = true;
        state.queue.clear();
        drop(state);
        // A worker in the middle of a lookup stops once it ends.
        self.shared.work.notify_all();
    }
}

/// A worker: looks up queued addresses until the Platform goes.
fn work(shared: &Shared) {
    let mut state = shared.lock();
    loop {
        if state.closed {
            return;
        }
        let Some((address, asked)) = state.next_lookup(Instant::now()) else {
            state = shared
                .work
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        drop(state);
        let name = resolve(address);
        state = shared.lock();
        // Keep the answer only while names are on and for the lookup asked,
        // not one the user turned off and on again since.
        let still_asked =
            matches!(state.lookups.get(&address), Some(Lookup::Asked(at)) if *at == asked);
        if state.on && still_asked {
            state
                .lookups
                .insert(address, Lookup::Answered(name, Instant::now()));
        }
    }
}

/// Asks macOS's resolver for the host name of `address`. Blocks until it
/// answers.
fn resolve(address: IpAddr) -> Option<String> {
    let mut host = [0 as c_char; libc::NI_MAXHOST as usize];
    let result = match address.to_canonical() {
        IpAddr::V4(address) => {
            // SAFETY: all zeros is a valid `sockaddr_in` to fill in.
            let mut socket: libc::sockaddr_in = unsafe { mem::zeroed() };
            socket.sin_len = mem::size_of::<libc::sockaddr_in>() as u8;
            socket.sin_family = libc::AF_INET as libc::sa_family_t;
            socket.sin_addr.s_addr = u32::from_ne_bytes(address.octets());
            // SAFETY: `socket` is a `sockaddr_in` of the length given, and
            // `host` has the length given.
            unsafe {
                libc::getnameinfo(
                    (&raw const socket).cast(),
                    socket.sin_len.into(),
                    host.as_mut_ptr(),
                    host.len() as libc::socklen_t,
                    ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        }
        IpAddr::V6(address) => {
            // SAFETY: all zeros is a valid `sockaddr_in6` to fill in.
            let mut socket: libc::sockaddr_in6 = unsafe { mem::zeroed() };
            socket.sin6_len = mem::size_of::<libc::sockaddr_in6>() as u8;
            socket.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            socket.sin6_addr.s6_addr = address.octets();
            // SAFETY: `socket` is a `sockaddr_in6` of the length given, and
            // `host` has the length given.
            unsafe {
                libc::getnameinfo(
                    (&raw const socket).cast(),
                    socket.sin6_len.into(),
                    host.as_mut_ptr(),
                    host.len() as libc::socklen_t,
                    ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        }
    };
    if result != 0 {
        return None;
    }
    // SAFETY: getnameinfo succeeded, so `host` holds a C string.
    let name = unsafe { CStr::from_ptr(host.as_ptr()) };
    plain_host_name(name.to_str().ok()?)
}

/// `name` as ChiBeChi shows it, or `None` when it is not a plain host name.
/// Whoever controls an address picks its name, so a name with other
/// characters, or one that reads as an address, is not shown.
fn plain_host_name(name: &str) -> Option<String> {
    let name = name.strip_suffix('.').unwrap_or(name);
    let plain = !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
        && name.parse::<IpAddr>().is_err();
    plain.then(|| name.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_host_name_is_shown() {
        assert_eq!(plain_host_name("dns.google."), Some("dns.google".into()));
        assert_eq!(
            plain_host_name("Server-1_a.Example.COM"),
            Some("server-1_a.example.com".into())
        );
        for name in [
            "",
            ".",
            "8.8.8.8",
            "::1",
            "bank.example\u{202e}moc",
            "evil.example\nok",
            "space name.example",
            "xn--bcher-kva.example/path",
            &"a".repeat(MAX_NAME_BYTES + 1),
        ] {
            assert_eq!(plain_host_name(name), None, "{name:?}");
        }
    }

    #[test]
    fn while_off_nothing_is_asked_and_no_thread_runs() {
        let mut names = HostNames::new();

        assert_eq!(names.name("8.8.8.8".parse().unwrap()), None);

        assert!(!names.workers_started);
        let state = names.shared.lock();
        assert!(state.queue.is_empty());
        assert!(state.lookups.is_empty());
    }

    #[test]
    fn a_lookup_that_timed_out_in_the_queue_never_runs() {
        let late = "192.0.2.1".parse().unwrap();
        let in_time = "192.0.2.2".parse().unwrap();
        let asked = Instant::now();
        let asked_later = asked + Duration::from_secs(1);
        let mut state = State {
            queue: [(late, asked), (in_time, asked_later)].into(),
            ..State::default()
        };

        let now = asked + TIMEOUT;

        assert_eq!(state.next_lookup(now), Some((in_time, asked_later)));
        assert_eq!(state.next_lookup(now), None);
    }
}
