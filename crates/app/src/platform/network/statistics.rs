//! The network use of each Process, from Apple's private NetworkStatistics
//! framework: the source `nettop` uses. It needs no root. But macOS 27.3
//! shows the sockets of other users only to Apple tools with the private
//! `com.apple.private.network.statistics` entitlement (`nettop` and
//! `netstat` have it), so ChiBeChi sees the sockets of the user's own
//! Processes only (ADR 0005).
//!
//! The framework is loaded when ChiBeChi starts, not linked, so a macOS
//! release without it makes these values unavailable instead of stopping
//! the app. Its calls and keys were checked on macOS 27.3.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::mem::{self, size_of};
use std::ptr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use block2::{Block, RcBlock};
use chibechi_core::{Unavailable, Value};
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFStringRef;
use rustc_hash::FxHashMap;

const FRAMEWORK_PATH: &CStr =
    c"/System/Library/PrivateFrameworks/NetworkStatistics.framework/NetworkStatistics";

/// How long a Sample waits for the framework to report every socket. It
/// takes about a millisecond.
const QUERY_TIMEOUT: Duration = Duration::from_millis(250);

/// A NetworkStatistics manager, which watches sockets.
type Manager = *mut c_void;
/// One socket a manager watches.
type Source = *mut c_void;
/// A dispatch queue.
type Queue = *mut c_void;

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> Queue;
    fn dispatch_release(object: *mut c_void);
}

/// Reads how fast each Process moved data over the network between Samples,
/// only while it is watched: the framework works on threads of its own (about
/// 2.4 ms of CPU time per Sample on a Mac with about 100 sockets).
pub(in crate::platform) struct TrafficReader {
    /// The manager while the speeds are watched, or why it could not start.
    /// `None` while they are not watched.
    watch: Option<Result<Watch, Unavailable>>,
    /// When the previous Sample was read.
    previous: Option<Instant>,
    own_uid: libc::uid_t,
}

/// The network speed of each Process since the previous Sample, or why it is
/// unknown.
pub(in crate::platform) struct ProcessTraffic {
    speeds: Result<FxHashMap<u32, Speeds>, Unavailable>,
    own_uid: libc::uid_t,
}

/// Bytes per second received and sent.
#[derive(Clone, Copy)]
struct Speeds {
    download: f64,
    upload: f64,
}

impl TrafficReader {
    pub(in crate::platform) fn new() -> Self {
        Self {
            watch: None,
            previous: None,
            // SAFETY: no preconditions.
            own_uid: unsafe { libc::getuid() },
        }
    }

    /// Whether [`TrafficReader::read`] reads the speeds. Turning it on starts
    /// a manager, so the first speeds come one Sample later; turning it off
    /// stops the manager and its work.
    pub(in crate::platform) fn watch(&mut self, watch: bool) {
        if watch == self.watch.is_some() {
            return;
        }
        self.watch = watch.then(Watch::start);
        self.previous = None;
    }

    /// The network speed of each Process since the previous call.
    pub(in crate::platform) fn read(&mut self) -> ProcessTraffic {
        let speeds = match &self.watch {
            Some(Ok(watch)) => speeds(watch, &mut self.previous),
            Some(Err(reason)) => Err(reason.clone()),
            None => Err(Unavailable::NotWatched),
        };
        ProcessTraffic {
            speeds,
            own_uid: self.own_uid,
        }
    }
}

/// What each Process moved since the previous successful query, as bytes per
/// second. A failed query keeps the bytes for the next one, which then
/// measures over the longer time.
fn speeds(
    watch: &Watch,
    previous: &mut Option<Instant>,
) -> Result<FxHashMap<u32, Speeds>, Unavailable> {
    let moved = watch.query()?;
    let now = Instant::now();
    let Some(then) = previous.replace(now) else {
        return Err(Unavailable::NeedsEarlierSample);
    };
    let seconds = now.duration_since(then).as_secs_f64();
    if seconds <= 0.0 {
        return Err(Unavailable::NeedsEarlierSample);
    }
    Ok(moved
        .into_iter()
        .map(|(pid, counts)| {
            let speeds = Speeds {
                download: counts.received as f64 / seconds,
                upload: counts.sent as f64 / seconds,
            };
            (pid, speeds)
        })
        .collect())
}

impl ProcessTraffic {
    /// The download and upload speed of the Process `pid`, run by the user
    /// `uid`, in bytes per second.
    pub(in crate::platform) fn speeds(
        &self,
        pid: u32,
        uid: libc::uid_t,
    ) -> (Value<f64>, Value<f64>) {
        let protected = uid != self.own_uid;
        match &self.speeds {
            Ok(speeds) => match speeds.get(&pid) {
                Some(speeds) => (
                    Value::Available(speeds.download),
                    Value::Available(speeds.upload),
                ),
                // macOS hides the sockets of other users' Processes.
                None if protected => needs_helper(),
                // An own Process that moved nothing.
                None => (Value::Available(0.0), Value::Available(0.0)),
            },
            // While nothing is watched, nothing is read for any Process.
            Err(reason) if protected && *reason != Unavailable::NotWatched => needs_helper(),
            Err(reason) => (
                Value::Unavailable(reason.clone()),
                Value::Unavailable(reason.clone()),
            ),
        }
    }
}

fn needs_helper() -> (Value<f64>, Value<f64>) {
    (
        Value::Unavailable(Unavailable::NeedsHelper),
        Value::Unavailable(Unavailable::NeedsHelper),
    )
}

/// A manager that watches every TCP and UDP socket macOS shows ChiBeChi, and
/// what they moved. The framework calls back on the manager's own dispatch
/// queue, never on the thread that takes Samples.
struct Watch {
    framework: &'static Framework,
    queue: Queue,
    manager: Manager,
    traffic: Arc<Mutex<Traffic>>,
}

impl Watch {
    fn start() -> Result<Self, Unavailable> {
        let framework = Framework::get()?;
        // SAFETY: a valid label and no attributes make a serial queue,
        // released in `drop`.
        let queue =
            unsafe { dispatch_queue_create(c"ChiBeChi network statistics".as_ptr(), ptr::null()) };
        if queue.is_null() {
            return Err(Unavailable::MacOsError(String::from(
                "dispatch_queue_create failed",
            )));
        }
        let traffic = Arc::new(Mutex::new(Traffic::default()));
        let added = RcBlock::new({
            let traffic = Arc::clone(&traffic);
            move |source: Source, _: *mut c_void| watch_source(framework, source, &traffic)
        });
        // SAFETY: a null allocator is the default one, `queue` is valid, and
        // the framework keeps its own copy of the block.
        let manager = unsafe { (framework.manager_create)(ptr::null(), queue, &added) };
        if manager.is_null() {
            // SAFETY: `queue` was created above and is released once.
            unsafe { dispatch_release(queue) };
            return Err(Unavailable::MacOsError(String::from(
                "NStatManagerCreate failed",
            )));
        }
        // The kernel now reports every socket that is open, then each new
        // one as it opens. No filter: every interface, every socket.
        // SAFETY: `manager` is valid.
        unsafe {
            (framework.add_all_tcp)(manager, 0, 0);
            (framework.add_all_udp)(manager, 0, 0);
        }
        Ok(Self {
            framework,
            queue,
            manager,
            traffic,
        })
    }

    /// Asks for the counts of every socket, and returns what each Process
    /// moved since the previous query.
    fn query(&self) -> Result<HashMap<u32, Counts>, Unavailable> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let done = RcBlock::new({
            let traffic = Arc::clone(&self.traffic);
            move || {
                lock(&traffic).started = true;
                // The receiver is gone if this query timed out.
                let _ = sender.try_send(());
            }
        });
        // SAFETY: `manager` is valid, and the framework keeps its own copy
        // of the block until it calls it.
        unsafe { (self.framework.query_all_sources)(self.manager, &done) };
        receiver.recv_timeout(QUERY_TIMEOUT).map_err(|_| {
            Unavailable::MacOsError(String::from("NetworkStatistics did not answer in time"))
        })?;
        Ok(mem::take(&mut lock(&self.traffic).moved))
    }
}

// SAFETY: the dispatch queue is thread-safe, and the manager does its work on
// that queue, whichever thread calls it. `Watch` is not `Sync`, so only one
// thread calls it at a time. This lets a Sample be taken off the main thread.
unsafe impl Send for Watch {}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: `manager` and `queue` were created in `start` and are
        // destroyed once, the manager first because it uses the queue.
        unsafe {
            (self.framework.manager_destroy)(self.manager);
            dispatch_release(self.queue);
        }
    }
}

/// Starts counting what a socket the manager reports moves. Runs on the
/// manager's queue.
fn watch_source(framework: &'static Framework, source: Source, traffic: &Arc<Mutex<Traffic>>) {
    // The framework gives each open socket its own source, so its address
    // tells sockets apart until the socket closes.
    let key = source as usize;
    lock(traffic).add(key);
    let counts = RcBlock::new({
        let traffic = Arc::clone(traffic);
        move |counts: *const c_void| {
            // SAFETY: the framework calls this block with a CFDictionary.
            if let Some(reading) = unsafe { Reading::read(counts, &framework.keys) } {
                lock(&traffic).count(key, reading);
            }
        }
    });
    let removed = RcBlock::new({
        let traffic = Arc::clone(traffic);
        move || lock(&traffic).remove(key)
    });
    // SAFETY: `source` is the live source the framework just reported, and
    // it keeps its own copies of the blocks. Asking for the description
    // makes the framework learn the socket's owner, which later reports
    // then carry.
    unsafe {
        (framework.set_counts_block)(source, &counts);
        (framework.set_removed_block)(source, &removed);
        (framework.query_description)(source);
    }
}

/// Locks `traffic`, even if a callback panicked while holding it: each
/// change leaves it whole.
fn lock(traffic: &Mutex<Traffic>) -> MutexGuard<'_, Traffic> {
    traffic.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the watched sockets moved, kept between queries.
#[derive(Default)]
struct Traffic {
    /// Whether the first query is done.
    started: bool,
    /// The counts of each socket at its last report, by source. `None` for
    /// a socket that was open before the first query and has not reported
    /// yet.
    sources: HashMap<usize, Option<Counts>>,
    /// Bytes each Process moved since the previous query, by PID.
    moved: HashMap<u32, Counts>,
}

impl Traffic {
    fn add(&mut self, source: usize) {
        // A socket that opens after the first query moved all of its bytes
        // since then. One that was already open moved most of them before
        // ChiBeChi started watching, so its first report only sets where its
        // counting starts.
        let counted = self.started.then(Counts::default);
        self.sources.insert(source, counted);
    }

    /// Adds what a socket moved since its last report. The framework also
    /// reports a socket once more as it closes, so a socket that opens and
    /// closes between two Samples still counts.
    fn count(&mut self, source: usize, reading: Reading) {
        // A report before the socket's description arrived has PID 0, so
        // its owner is unknown yet. The next report counts its bytes.
        if reading.pid == 0 {
            return;
        }
        let counted = self.sources.entry(source).or_insert(None);
        let before = counted.replace(reading.counts).unwrap_or(reading.counts);
        let moved = self.moved.entry(reading.pid).or_default();
        moved.received += reading.counts.received.saturating_sub(before.received);
        moved.sent += reading.counts.sent.saturating_sub(before.sent);
    }

    fn remove(&mut self, source: usize) {
        self.sources.remove(&source);
    }
}

/// Bytes received and sent over the network.
#[derive(Clone, Copy, Default)]
struct Counts {
    received: u64,
    sent: u64,
}

/// One report of a socket: its owner and its byte counts so far.
struct Reading {
    pid: u32,
    counts: Counts,
}

impl Reading {
    /// The reading in a counts dictionary, or `None` when it lacks a value.
    ///
    /// # Safety
    ///
    /// `dictionary` must be null or a valid CFDictionary.
    unsafe fn read(dictionary: *const c_void, keys: &Keys) -> Option<Self> {
        if dictionary.is_null() {
            return None;
        }
        // SAFETY: the caller passes a valid CFDictionary (get rule).
        let dictionary: CFDictionary =
            unsafe { CFDictionary::wrap_under_get_rule(dictionary.cast()) };
        let value = |key: CFStringRef| {
            dictionary
                .find(key.cast::<c_void>())
                // SAFETY: the dictionary's values are CF objects (get rule).
                .map(|value| unsafe { CFType::wrap_under_get_rule(*value) })
        };
        let number = |key| value(key)?.downcast::<CFNumber>()?.to_i64();
        let bytes = |keys: &[CFStringRef; 3]| {
            let bytes: i64 = keys.iter().map(|key| number(*key)).sum::<Option<i64>>()?;
            u64::try_from(bytes).ok()
        };
        Some(Self {
            pid: u32::try_from(number(keys.pid)?).ok()?,
            counts: Counts {
                received: bytes(&keys.received)?,
                sent: bytes(&keys.sent)?,
            },
        })
    }
}

/// The calls and dictionary keys of NetworkStatistics that ChiBeChi uses.
struct Framework {
    manager_create:
        unsafe extern "C" fn(*const c_void, Queue, &Block<dyn Fn(Source, *mut c_void)>) -> Manager,
    manager_destroy: unsafe extern "C" fn(Manager),
    add_all_tcp: unsafe extern "C" fn(Manager, u64, u64) -> c_int,
    add_all_udp: unsafe extern "C" fn(Manager, u64, u64) -> c_int,
    query_all_sources: unsafe extern "C" fn(Manager, &Block<dyn Fn()>) -> c_int,
    set_counts_block: unsafe extern "C" fn(Source, &Block<dyn Fn(*const c_void)>),
    set_removed_block: unsafe extern "C" fn(Source, &Block<dyn Fn()>),
    query_description: unsafe extern "C" fn(Source),
    keys: Keys,
}

/// The dictionary keys of a socket's report.
struct Keys {
    /// "processID": the PID of the Process that owns the socket.
    pid: CFStringRef,
    /// "rxWiFiBytes", "rxWiredBytes" and "rxCellularBytes": the bytes
    /// received over each kind of network. Loopback is none of them, so data
    /// between Processes inside this Mac never counts, even for a socket
    /// whose description is out of date. A VPN counts as the Wi-Fi or
    /// Ethernet interface that carries it. ("rxBytes" counts loopback too.)
    received: [CFStringRef; 3],
    /// "txWiFiBytes", "txWiredBytes" and "txCellularBytes".
    sent: [CFStringRef; 3],
}

// SAFETY: the keys are constant CFStrings, which never change and are safe
// to read from any thread.
unsafe impl Send for Keys {}
// SAFETY: as above.
unsafe impl Sync for Keys {}

impl Framework {
    /// The framework, loaded once, or why it cannot be.
    fn get() -> Result<&'static Framework, Unavailable> {
        static FRAMEWORK: OnceLock<Result<Framework, String>> = OnceLock::new();
        FRAMEWORK
            .get_or_init(Framework::load)
            .as_ref()
            .map_err(|error| Unavailable::MacOsError(error.clone()))
    }

    fn load() -> Result<Self, String> {
        // SAFETY: a valid path. The library stays loaded for the life of the
        // app.
        let library = unsafe { libc::dlopen(FRAMEWORK_PATH.as_ptr(), libc::RTLD_LAZY) };
        if library.is_null() {
            return Err(String::from("the NetworkStatistics framework is missing"));
        }
        // SAFETY: each symbol has the type written here: the function
        // signatures and key names that `nettop` uses on macOS 27.3.
        unsafe {
            let key = |name: &CStr| symbol::<*const CFStringRef>(library, name).map(|key| *key);
            Ok(Self {
                manager_create: symbol(library, c"NStatManagerCreate")?,
                manager_destroy: symbol(library, c"NStatManagerDestroy")?,
                add_all_tcp: symbol(library, c"NStatManagerAddAllTCPWithFilter")?,
                add_all_udp: symbol(library, c"NStatManagerAddAllUDPWithFilter")?,
                query_all_sources: symbol(library, c"NStatManagerQueryAllSources")?,
                set_counts_block: symbol(library, c"NStatSourceSetCountsBlock")?,
                set_removed_block: symbol(library, c"NStatSourceSetRemovedBlock")?,
                query_description: symbol(library, c"NStatSourceQueryDescription")?,
                keys: Keys {
                    pid: key(c"kNStatSrcKeyPID")?,
                    received: [
                        key(c"kNStatSrcKeyRxWiFiBytes")?,
                        key(c"kNStatSrcKeyRxWiredBytes")?,
                        key(c"kNStatSrcKeyRxCellularBytes")?,
                    ],
                    sent: [
                        key(c"kNStatSrcKeyTxWiFiBytes")?,
                        key(c"kNStatSrcKeyTxWiredBytes")?,
                        key(c"kNStatSrcKeyTxCellularBytes")?,
                    ],
                },
            })
        }
    }
}

/// The symbol `name` of `library` as a `T`: a function pointer, or a pointer
/// to a constant.
///
/// # Safety
///
/// `T` must be a pointer type that matches what the symbol is.
unsafe fn symbol<T: Copy>(library: *mut c_void, name: &CStr) -> Result<T, String> {
    const { assert!(size_of::<T>() == size_of::<*mut c_void>()) };
    // SAFETY: `library` is a loaded library and `name` a C string.
    let address = unsafe { libc::dlsym(library, name.as_ptr()) };
    if address.is_null() {
        return Err(format!(
            "NetworkStatistics has no {}",
            name.to_string_lossy()
        ));
    }
    // SAFETY: the caller picks the `T` that the symbol is, and it has a
    // pointer's size.
    Ok(unsafe { mem::transmute_copy::<*mut c_void, T>(&address) })
}
