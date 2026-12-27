//! Reads the GPU without root (checked on macOS 27.3):
//!
//! - [`GpuReader`]: load, clock speed and power from IOReport, a private
//!   macOS interface. Load is the share of time the GPU spent in a working
//!   performance state ("GPU Stats" > "GPU Performance States" > "GPUPH").
//!   Clock speed is the average frequency of those states, weighted by time,
//!   from the chip's frequency table in the device tree ("voltage-states9").
//!   Power is the "GPU Energy" counter ("Energy Model") over time.
//! - [`GpuTimeReader`]: each Process's GPU time from the IORegistry. A
//!   Process that uses the GPU opens user clients on the GPU's accelerator,
//!   and each client lists the Process that opened it and the GPU time of
//!   its work, for every Process, Protected Processes included.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::ptr::null;
use std::time::{Duration, Instant};

use chibechi_core::{Gpu, IDLE_READ_INTERVAL, Unavailable, Value, read_is_due};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::data::CFData;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use mach2::kern_return::{KERN_SUCCESS, kern_return_t};
use mach2::port::{MACH_PORT_NULL, mach_port_t};
use rustc_hash::FxHashMap;

use super::ioreport::{Subscription, channels, channels_in_group, states_since};

/// Reads the GPU's load, clock speed and power. Between Samples it keeps the
/// counters of the previous one, since each value is a change since then.
pub(super) struct GpuReader {
    counters: Result<Subscription, Unavailable>,
    /// The clock speed of each working performance state in MHz, slowest
    /// first, or why it is unknown.
    frequencies: Result<Vec<f64>, Unavailable>,
    /// The counters at the previous Sample, and when it was taken.
    previous: Option<(Measurements, Instant)>,
}

// SAFETY: the CF objects are owned by `GpuReader` alone (CF retain and
// release are thread-safe) and only used through `&mut self`, so from one
// thread at a time. The sampler moves the Platform to a background thread to
// sample.
unsafe impl Send for GpuReader {}

impl GpuReader {
    pub(super) fn new() -> Self {
        Self {
            counters: subscribe(),
            frequencies: gpu_frequencies(),
            previous: None,
        }
    }

    /// The GPU's load, clock speed and power since the previous Sample.
    pub(super) fn read(&mut self) -> Gpu {
        let counters = match &self.counters {
            Ok(counters) => counters,
            Err(reason) => return unavailable(reason),
        };
        let now = Instant::now();
        let Some(samples) = counters.read() else {
            self.previous = None;
            return unavailable(&Unavailable::MacOsError("IOReport gave no counters".into()));
        };
        let current = Measurements::from(&samples);
        let measured = self
            .previous
            .as_ref()
            .map(|(earlier, then)| (current.since(earlier), now.duration_since(*then)));
        self.previous = Some((current, now));
        // The counters only count up, so every value needs two Samples.
        let Some((measured, elapsed)) = measured else {
            return unavailable(&Unavailable::NeedsEarlierSample);
        };
        Gpu {
            load_percent: measured.load_percent(),
            clock_mhz: measured.clock_mhz(&self.frequencies),
            power_watts: measured.power_watts(elapsed.as_secs_f64()),
        }
    }
}

/// Subscribes to the GPU's IOReport channels: only those ChiBeChi reads.
fn subscribe() -> Result<Subscription, Unavailable> {
    let mut found = [
        ("Energy Model", None),
        ("GPU Stats", Some("GPU Performance States")),
    ]
    .into_iter()
    .filter_map(|(group, subgroup)| channels_in_group(group, subgroup));
    let Some(all) = found.next() else {
        return Err(Unavailable::NotReported);
    };
    // SAFETY: both are channel dictionaries from IOReport.
    unsafe {
        for more in found {
            IOReportMergeChannels(
                all.as_concrete_TypeRef().cast_mut(),
                more.as_concrete_TypeRef(),
                null(),
            );
        }
    }
    Subscription::new(&all, |channel| Channel::of(channel).is_some())
}

/// An IOReport channel ChiBeChi reads.
enum Channel {
    /// The GPU's energy counter. A chip with several GPU dies has one for
    /// each.
    Energy,
    /// How long the GPU spent in each performance state.
    States,
}

impl Channel {
    /// Which channel `channel` is, or `None` for one ChiBeChi does not read.
    fn of(channel: CFDictionaryRef) -> Option<Channel> {
        // SAFETY: `channel` is a channel dictionary, and the getters follow
        // the Get rule.
        let (subgroup, name) = unsafe {
            (
                string(IOReportChannelGetSubGroup(channel)),
                string(IOReportChannelGetChannelName(channel)),
            )
        };
        if subgroup == "GPU Performance States" && name == "GPUPH" {
            Some(Channel::States)
        } else if name.ends_with("GPU Energy") {
            Some(Channel::Energy)
        } else {
            None
        }
    }
}

/// What the GPU channels counted: since the Mac started, in one Sample, or
/// between two ([`Measurements::since`]).
struct Measurements {
    /// The GPU's energy in joules, or `None` when it has no energy counter.
    energy_joules: Option<f64>,
    /// How long the GPU spent in each performance state, by state name, or
    /// `None` when it reports no states. Only the ratios count.
    states: Option<Vec<(String, i64)>>,
}

impl Measurements {
    fn from(samples: &CFDictionary<CFString, CFType>) -> Self {
        let mut measured = Measurements {
            energy_joules: None,
            states: None,
        };
        for channel in channels(samples) {
            // SAFETY: `channel` is a channel dictionary that `samples` holds,
            // the getters follow the Get rule, and each index stays below the
            // state count.
            unsafe {
                match Channel::of(channel) {
                    Some(Channel::States) => {
                        let states = (0..IOReportStateGetCount(channel))
                            .map(|index| {
                                (
                                    string(IOReportStateGetNameForIndex(channel, index)),
                                    IOReportStateGetResidency(channel, index),
                                )
                            })
                            .collect();
                        measured.states = Some(states);
                    }
                    Some(Channel::Energy) => {
                        let joules_per_count =
                            match string(IOReportChannelGetUnitLabel(channel)).as_str() {
                                "mJ" => 1e-3,
                                "uJ" | "µJ" => 1e-6,
                                "nJ" => 1e-9,
                                _ => continue,
                            };
                        let count = IOReportSimpleGetIntegerValue(channel, 0);
                        *measured.energy_joules.get_or_insert(0.0) +=
                            count as f64 * joules_per_count;
                    }
                    None => {}
                }
            }
        }
        measured
    }

    /// What the channels counted from `earlier` to these counts.
    fn since(&self, earlier: &Measurements) -> Measurements {
        Measurements {
            energy_joules: self
                .energy_joules
                .zip(earlier.energy_joules)
                .map(|(now, then)| now - then),
            states: self
                .states
                .as_ref()
                .zip(earlier.states.as_ref())
                .and_then(|(now, then)| states_since(now, then)),
        }
    }

    fn load_percent(&self) -> Value<f64> {
        let Some(states) = &self.states else {
            return Value::Unavailable(Unavailable::NotReported);
        };
        let total: i64 = states.iter().map(|(_, time)| time).sum();
        if total <= 0 {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        let working: i64 = working(states).map(|(_, time)| time).sum();
        Value::Available(working as f64 / total as f64 * 100.0)
    }

    /// The working states' frequencies, weighted by the time spent in each.
    fn clock_mhz(&self, frequencies: &Result<Vec<f64>, Unavailable>) -> Value<f64> {
        let Some(states) = &self.states else {
            return Value::Unavailable(Unavailable::NotReported);
        };
        let frequencies = match frequencies {
            Ok(frequencies) => frequencies,
            Err(reason) => return Value::Unavailable(reason.clone()),
        };
        // The channel can list more states than the chip uses (15 states
        // for 13 speeds on an M6), so only a state the GPU spent time in
        // needs a speed.
        let mut total = 0;
        let mut weighted = 0.0;
        for (index, (name, time)) in working(states).enumerate() {
            if *time <= 0 {
                continue;
            }
            let Some(mhz) = frequencies.get(index) else {
                return Value::Unavailable(Unavailable::MacOsError(format!(
                    "no clock speed for GPU performance state {name}"
                )));
            };
            total += time;
            weighted += *time as f64 * mhz;
        }
        if total == 0 {
            // Off the whole time.
            return Value::Available(0.0);
        }
        Value::Available(weighted / total as f64)
    }

    fn power_watts(&self, seconds: f64) -> Value<f64> {
        match self.energy_joules {
            None => Value::Unavailable(Unavailable::NotReported),
            Some(_) if seconds <= 0.0 => Value::Unavailable(Unavailable::NeedsEarlierSample),
            Some(joules) => Value::Available(joules / seconds),
        }
    }
}

/// The performance states in which the GPU works, slowest first: every
/// state but the resting ones.
fn working(states: &[(String, i64)]) -> impl Iterator<Item = &(String, i64)> {
    states
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "OFF" | "IDLE" | "DOWN"))
}

/// Every GPU value unavailable for `reason`.
fn unavailable(reason: &Unavailable) -> Gpu {
    let value = || Value::Unavailable(reason.clone());
    Gpu {
        load_percent: value(),
        clock_mhz: value(),
        power_watts: value(),
    }
}

/// The clock speed of each working GPU performance state in MHz, slowest
/// first, from the chip's table in the device tree. Each table entry is a
/// little-endian frequency and voltage, 4 bytes each; resting states have
/// frequency 0.
fn gpu_frequencies() -> Result<Vec<f64>, Unavailable> {
    let key = CFString::from_static_string("voltage-states9");
    // SAFETY: the root entry is released by `IoObject`, and the search
    // result follows the Create rule.
    let table = unsafe {
        let root = IoObject(IORegistryGetRootEntry(MACH_PORT_NULL));
        let table = IORegistryEntrySearchCFProperty(
            root.0,
            c"IODeviceTree".as_ptr(),
            key.as_concrete_TypeRef(),
            null(),
            K_IO_REGISTRY_ITERATE_RECURSIVELY,
        );
        if table.is_null() {
            return Err(Unavailable::NotReported);
        }
        CFType::wrap_under_create_rule(table)
    };
    let table = table
        .downcast::<CFData>()
        .ok_or_else(|| Unavailable::MacOsError("the GPU frequency table is not data".into()))?;
    Ok(table
        .bytes()
        .as_chunks::<8>()
        .0
        .iter()
        .map(|entry| u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]))
        .filter(|&frequency| frequency > 0)
        // Tables seen so far are in Hz. A GPU never works under 10 MHz, so
        // a smaller number is in kHz, as in newer chips' CPU tables.
        .map(|frequency| {
            let frequency = f64::from(frequency);
            if frequency >= 10e6 {
                frequency / 1e6
            } else {
                frequency / 1e3
            }
        })
        .collect())
}

/// Reads each Process's GPU time. Between Samples it keeps each GPU client's
/// time, to measure GPU use since then.
///
/// A client whose time has not grown for [`IDLE_READ_INTERVAL`] is read only
/// once in that long: most clients sit idle, and reading one costs more than
/// reading a Process. When it wakes up, its GPU use shows up to that late, as
/// the average since its previous read, so its Process says so
/// ([`GpuTimes::read_less_often`]).
///
/// Until a page asks for the newest ([`GpuTimeReader::watch`]), all of it is
/// read only once in that long, because finding the clients costs CPU time
/// too.
pub(super) struct GpuTimeReader {
    /// The GPU's accelerators (one on Apple Silicon), or why there are none.
    accelerators: Result<Vec<IoObject>, Unavailable>,
    /// Whether every Sample reads the clients.
    watched: bool,
    /// When the clients were last read, or `None` before the first read.
    previous: Option<Instant>,
    /// Every client on the GPU at the previous read, by the port name of its
    /// registry entry. Mach gives a task one name per object while it holds a
    /// right to it, and each client holds its entry, so the next read's
    /// iterator gives the same name for it without an extra call.
    clients: HashMap<mach_port_t, Client>,
    /// What the newest read measured.
    newest: GpuTimes,
}

/// One user client on the GPU.
struct Client {
    /// Its registry entry, held so that its port name stays the same.
    entry: IoObject,
    /// The Process that opened the client, or `None` for a child of the
    /// accelerator that names no Process.
    pid: Option<u32>,
    /// The GPU time of all the client's work so far, in nanoseconds.
    gpu_nanos: u64,
    /// When `gpu_nanos` was read.
    read_at: Instant,
    /// When `gpu_nanos` last grew, or when the client was first seen.
    grew_at: Instant,
}

impl Client {
    /// Whether the client's time has not grown for [`IDLE_READ_INTERVAL`] at
    /// `now`.
    fn idle(&self, now: Instant) -> bool {
        now.duration_since(self.grew_at) >= IDLE_READ_INTERVAL
    }

    /// Whether to read the client at `now`: on every Sample while it is
    /// busy, and once in [`IDLE_READ_INTERVAL`] while it is idle.
    fn due(&self, now: Instant) -> bool {
        !self.idle(now) || read_is_due(now.duration_since(self.read_at), IDLE_READ_INTERVAL)
    }

    /// Takes the client's GPU time `gpu_nanos`, read at `now`, and gives its
    /// GPU use since the previous read in percent.
    fn update(&mut self, gpu_nanos: u64, now: Instant) -> f64 {
        // The time drops when one of the client's command queues ends, so it
        // never counts as less than none.
        let grown = gpu_nanos.saturating_sub(self.gpu_nanos);
        let percent = gpu_percent(grown, now.duration_since(self.read_at));
        if grown > 0 {
            self.grew_at = now;
        }
        self.gpu_nanos = gpu_nanos;
        self.read_at = now;
        percent
    }
}

/// `gpu_nanos` of GPU time in `elapsed`, in percent of the whole GPU.
fn gpu_percent(gpu_nanos: u64, elapsed: Duration) -> f64 {
    let elapsed = elapsed.as_nanos() as f64;
    if elapsed > 0.0 {
        gpu_nanos as f64 / elapsed * 100.0
    } else {
        0.0
    }
}

/// The GPU use of each Process, from one read of the clients.
pub(super) struct GpuTimes {
    /// The use since the read before, of each Process that has a client on
    /// the GPU, or why it is unavailable.
    uses: Result<FxHashMap<u32, GpuUse>, Unavailable>,
    /// The number of the Process read it was made for.
    read_in: u64,
    /// Whether Samples keep it for up to [`IDLE_READ_INTERVAL`].
    kept: bool,
}

/// What the clients of one Process used, all together.
#[derive(Default)]
struct GpuUse {
    /// In percent of the whole GPU.
    percent: f64,
    /// Whether one of them is idle, so read less often.
    idle: bool,
}

impl GpuTimes {
    /// The GPU use in percent of the whole GPU of the Process `pid`, which
    /// was looked up in the Process read `looked_up_in`. A Process with no
    /// GPU time since the read before used none, and so did one that came
    /// after this read: what its PID used then was another Process's.
    pub(super) fn percent(&self, pid: u32, looked_up_in: u64) -> Value<f64> {
        match &self.uses {
            Ok(uses) => Value::Available(
                uses.get(&pid)
                    .filter(|_| looked_up_in <= self.read_in)
                    .map_or(0.0, |used| used.percent),
            ),
            Err(reason) => Value::Unavailable(reason.clone()),
        }
    }

    /// Whether the GPU use of `pid`, or a part of it, is read less often
    /// ([`Process::gpu_read_less_often`](chibechi_core::Process::gpu_read_less_often)).
    pub(super) fn read_less_often(&self, pid: u32) -> bool {
        self.uses
            .as_ref()
            .is_ok_and(|uses| self.kept || uses.get(&pid).is_some_and(|used| used.idle))
    }
}

impl GpuTimeReader {
    pub(super) fn new() -> Self {
        Self {
            accelerators: accelerators(),
            watched: false,
            previous: None,
            clients: HashMap::new(),
            newest: GpuTimes {
                uses: Err(Unavailable::NeedsEarlierSample),
                read_in: 0,
                kept: false,
            },
        }
    }

    /// Whether every Sample reads the clients.
    pub(super) fn watch(&mut self, watch: bool) {
        self.watched = watch;
    }

    /// Each Process's GPU use for the Process read number `read`: measured
    /// now, or kept from an earlier read.
    pub(super) fn read(&mut self, read: u64) -> &GpuTimes {
        let now = Instant::now();
        let stands = self.newest.uses.is_ok()
            && self.previous.is_some_and(|previous| {
                !read_is_due(now.duration_since(previous), IDLE_READ_INTERVAL)
            });
        if self.watched || !stands {
            self.newest.uses = self.measure(now);
            self.newest.read_in = read;
        }
        self.newest.kept = !self.watched;
        &self.newest
    }

    /// Each Process's GPU use from the previous read to `now`.
    fn measure(&mut self, now: Instant) -> Result<FxHashMap<u32, GpuUse>, Unavailable> {
        let accelerators = self.accelerators.as_ref().map_err(Clone::clone)?;
        let iterators: Vec<IoIterator> = accelerators
            .iter()
            .map(user_clients)
            .collect::<Result<_, _>>()?;
        let mut clients = HashMap::with_capacity(self.clients.len());
        let mut uses: FxHashMap<u32, GpuUse> = FxHashMap::default();
        for child in iterators.into_iter().flatten() {
            // For a known client, `child` is a second right to the entry the
            // client holds, released at the end of this loop.
            let (client, percent) = match self.clients.remove(&child.0) {
                Some(client) if self.watched && !client.due(now) => (client, 0.0),
                Some(mut client) => {
                    let percent = client.update(client.entry.gpu_nanos(), now);
                    (client, percent)
                }
                None => {
                    let gpu_nanos = child.gpu_nanos();
                    // A client opened since the previous read, so all its
                    // time is new.
                    let percent = self.previous.map_or(0.0, |previous| {
                        gpu_percent(gpu_nanos, now.duration_since(previous))
                    });
                    let client = Client {
                        pid: child.creator_pid(),
                        entry: child,
                        gpu_nanos,
                        read_at: now,
                        grew_at: now,
                    };
                    (client, percent)
                }
            };
            if let Some(pid) = client.pid {
                let used = uses.entry(pid).or_default();
                used.percent += percent;
                used.idle |= client.idle(now);
            }
            clients.insert(client.entry.0, client);
        }
        self.clients = clients;
        match self.previous.replace(now) {
            Some(_) => Ok(uses),
            None => Err(Unavailable::NeedsEarlierSample),
        }
    }
}

/// Every GPU accelerator, or `NotReported` when this Mac has none.
fn accelerators() -> Result<Vec<IoObject>, Unavailable> {
    let mut iterator = MACH_PORT_NULL;
    // SAFETY: IOServiceGetMatchingServices consumes the matching dictionary.
    let result = unsafe {
        IOServiceGetMatchingServices(
            MACH_PORT_NULL,
            IOServiceMatching(c"IOAccelerator".as_ptr()),
            &mut iterator,
        )
    };
    if result != KERN_SUCCESS {
        return Err(Unavailable::MacOsError(format!(
            "IOServiceGetMatchingServices returned {result}"
        )));
    }
    let accelerators: Vec<IoObject> = IoIterator(IoObject(iterator)).collect();
    if accelerators.is_empty() {
        return Err(Unavailable::NotReported);
    }
    Ok(accelerators)
}

/// The user clients of `accelerator`: its children.
fn user_clients(accelerator: &IoObject) -> Result<IoIterator, Unavailable> {
    let mut iterator = MACH_PORT_NULL;
    // SAFETY: `accelerator` is a live registry entry.
    let result = unsafe {
        IORegistryEntryGetChildIterator(accelerator.0, c"IOService".as_ptr(), &mut iterator)
    };
    if result != KERN_SUCCESS {
        return Err(Unavailable::MacOsError(format!(
            "IORegistryEntryGetChildIterator returned {result}"
        )));
    }
    Ok(IoIterator(IoObject(iterator)))
}

/// An IOKit object (a registry entry or an iterator), released on drop.
struct IoObject(mach_port_t);

impl Drop for IoObject {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an IOKit object this value owns.
        unsafe { IOObjectRelease(self.0) };
    }
}

/// An IOKit iterator, which owns each object it gives.
struct IoIterator(IoObject);

impl Iterator for IoIterator {
    type Item = IoObject;

    fn next(&mut self) -> Option<IoObject> {
        // SAFETY: `self.0` is an IOKit iterator.
        let item = unsafe { IOIteratorNext(self.0.0) };
        (item != MACH_PORT_NULL).then(|| IoObject(item))
    }
}

impl IoObject {
    /// A property of this registry entry, or `None` when it has none.
    fn property(&self, key: &'static str) -> Option<CFType> {
        let key = CFString::from_static_string(key);
        // SAFETY: `self.0` is a registry entry, and the property follows the
        // Create rule.
        unsafe {
            let value =
                IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), null(), 0);
            (!value.is_null()).then(|| CFType::wrap_under_create_rule(value))
        }
    }

    /// The GPU time of all of a client's work so far, in nanoseconds: the
    /// sum of each of its command queues ("AppUsage" > "accumulatedGPUTime").
    /// 0 for a client that has not used the GPU or is not a GPU client.
    fn gpu_nanos(&self) -> u64 {
        let Some(usage) = self
            .property("AppUsage")
            .and_then(|usage| usage.downcast::<CFArray>())
        else {
            return 0;
        };
        let time = CFString::from_static_string("accumulatedGPUTime");
        usage
            .get_all_values()
            .into_iter()
            .filter_map(|queue| {
                // SAFETY: each item of AppUsage is a dictionary, retained by
                // the array while it lives.
                let queue: CFDictionary<CFString, CFType> =
                    unsafe { CFDictionary::wrap_under_get_rule(queue.cast()) };
                queue
                    .find(&time)
                    .and_then(|nanos| nanos.downcast::<CFNumber>())
                    .and_then(|nanos| nanos.to_i64())
            })
            .map(|nanos| u64::try_from(nanos).unwrap_or(0))
            .sum()
    }

    /// The PID of the Process that opened this client, from its creator,
    /// such as "pid 583, WindowServer".
    fn creator_pid(&self) -> Option<u32> {
        let creator = self
            .property("IOUserClientCreator")?
            .downcast::<CFString>()?;
        let creator = creator.to_string();
        let (pid, _name) = creator.strip_prefix("pid ")?.split_once(',')?;
        pid.parse().ok()
    }
}

fn string(string: CFStringRef) -> String {
    if string.is_null() {
        return String::new();
    }
    // SAFETY: a non-null CFString that follows the Get rule.
    unsafe { CFString::wrap_under_get_rule(string) }.to_string()
}

/// Search the children of the children too.
const K_IO_REGISTRY_ITERATE_RECURSIVELY: u32 = 1;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    /// Consumes `matching`.
    fn IOServiceGetMatchingServices(
        main_port: mach_port_t,
        matching: *mut c_void,
        existing: *mut mach_port_t,
    ) -> kern_return_t;
    fn IOIteratorNext(iterator: mach_port_t) -> mach_port_t;
    fn IORegistryGetRootEntry(main_port: mach_port_t) -> mach_port_t;
    fn IORegistryEntryGetChildIterator(
        entry: mach_port_t,
        plane: *const c_char,
        iterator: *mut mach_port_t,
    ) -> kern_return_t;
    /// Follows the Create rule.
    fn IORegistryEntryCreateCFProperty(
        entry: mach_port_t,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
    /// Follows the Create rule.
    fn IORegistryEntrySearchCFProperty(
        entry: mach_port_t,
        plane: *const c_char,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
    fn IOObjectRelease(object: mach_port_t) -> kern_return_t;
}

#[link(name = "IOReport", kind = "dylib")]
unsafe extern "C" {
    /// Adds the channels of `more` to `channels`. Declared the same as in
    /// `cpu/ioreport.rs`, so the two extern blocks agree.
    fn IOReportMergeChannels(
        channels: CFMutableDictionaryRef,
        more: CFDictionaryRef,
        options: CFTypeRef,
    );
    fn IOReportChannelGetSubGroup(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetChannelName(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetUnitLabel(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportSimpleGetIntegerValue(channel: CFDictionaryRef, index: i32) -> i64;
    fn IOReportStateGetCount(channel: CFDictionaryRef) -> i32;
    fn IOReportStateGetNameForIndex(channel: CFDictionaryRef, index: i32) -> CFStringRef;
    fn IOReportStateGetResidency(channel: CFDictionaryRef, index: i32) -> i64;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_never_gets_the_gpu_use_that_its_pid_had_before_it() {
        let used = GpuUse {
            percent: 40.0,
            idle: false,
        };
        let kept = GpuTimes {
            uses: Ok(FxHashMap::from_iter([(812, used)])),
            read_in: 5,
            kept: true,
        };

        assert_eq!(kept.percent(812, 5), Value::Available(40.0));
        // Another Process got the PID, or another program runs in it, after
        // the read. Its value says that it can be old.
        assert_eq!(kept.percent(812, 6), Value::Available(0.0));
        assert!(kept.read_less_often(812));
        assert!(kept.read_less_often(4000));
    }
}
