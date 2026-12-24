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
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use chibechi_core::{Gpu, Unavailable, Value};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::data::CFData;
use core_foundation::dictionary::{
    CFDictionary, CFDictionaryCreateMutableCopy, CFDictionaryRef, CFMutableDictionary,
    CFMutableDictionaryRef,
};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use mach2::kern_return::{KERN_SUCCESS, kern_return_t};
use mach2::port::{MACH_PORT_NULL, mach_port_t};

/// Reads the GPU's load, clock speed and power. Between Samples it keeps the
/// counters of the previous one, since each value is a change since then.
pub(super) struct GpuReader {
    counters: Result<Counters, Unavailable>,
    /// The clock speed of each working performance state in MHz, slowest
    /// first, or why it is unknown.
    frequencies: Result<Vec<f64>, Unavailable>,
    /// The counters at the previous Sample, and when it was taken.
    previous: Option<(CFDictionary<CFString, CFType>, Instant)>,
}

// SAFETY: the CF objects are owned by `GpuReader` alone (CF retain and
// release are thread-safe) and only used through `&mut self`, so from one
// thread at a time. The sampler moves the Platform to a background thread to
// sample.
unsafe impl Send for GpuReader {}

/// A subscription to the GPU's IOReport channels.
struct Counters {
    subscription: CFType,
    /// The channels the subscription delivers.
    channels: CFType,
}

impl GpuReader {
    pub(super) fn new() -> Self {
        Self {
            counters: Counters::subscribe(),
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
        let Some(current) = counters.read() else {
            self.previous = None;
            return unavailable(&Unavailable::MacOsError("IOReport gave no counters".into()));
        };
        // The counters only count up, so every value needs two Samples.
        let Some((previous, then)) = self.previous.replace((current.clone(), now)) else {
            return unavailable(&Unavailable::NeedsEarlierSample);
        };
        let Some(change) = change(&previous, &current) else {
            return unavailable(&Unavailable::MacOsError("IOReport gave no change".into()));
        };
        let measured = Measurements::from(&change);
        Gpu {
            load_percent: measured.load_percent(),
            clock_mhz: measured.clock_mhz(&self.frequencies),
            power_watts: measured.power_watts(now.duration_since(then).as_secs_f64()),
        }
    }
}

impl Counters {
    fn subscribe() -> Result<Self, Unavailable> {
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
        // Keep only the channels ChiBeChi reads, so a Sample asks no other
        // driver (on an M6 the energy group also has 5 PCIe channels).
        let kept: Vec<CFType> = channels(&all)
            .into_iter()
            .filter(|&channel| Channel::of(channel).is_some())
            // SAFETY: each is a channel dictionary that `all` holds.
            .map(|channel| unsafe { CFType::wrap_under_get_rule(channel.cast()) })
            .collect();
        if kept.is_empty() {
            return Err(Unavailable::NotReported);
        }
        // SAFETY: each call gets valid CF objects, or null where the API
        // takes null. Every object a Create call returns is wrapped under the
        // Create rule, so it is released once.
        unsafe {
            let desired =
                CFDictionaryCreateMutableCopy(kCFAllocatorDefault, 0, all.as_concrete_TypeRef());
            if desired.is_null() {
                return Err(Unavailable::MacOsError("IOReport gave no channels".into()));
            }
            let mut desired: CFMutableDictionary<CFString, CFType> =
                CFMutableDictionary::wrap_under_create_rule(desired);
            desired.set(
                CFString::from_static_string(CHANNELS_KEY),
                CFArray::from_CFTypes(&kept).into_CFType(),
            );
            let mut subscribed: CFMutableDictionaryRef = null_mut();
            let subscription = IOReportCreateSubscription(
                null(),
                desired.as_concrete_TypeRef(),
                &mut subscribed,
                0,
                null(),
            );
            if subscription.is_null() || subscribed.is_null() {
                return Err(Unavailable::MacOsError(
                    "IOReport refused the subscription".into(),
                ));
            }
            Ok(Self {
                subscription: CFType::wrap_under_create_rule(subscription),
                // Retained here, so it lives as long as the subscription.
                channels: CFType::wrap_under_get_rule(subscribed.cast()),
            })
        }
    }

    /// The counters now, or `None` when IOReport gives none.
    fn read(&self) -> Option<CFDictionary<CFString, CFType>> {
        // SAFETY: the subscription and its channels are the pair that
        // IOReportCreateSubscription returned.
        let samples = unsafe {
            IOReportCreateSamples(
                self.subscription.as_CFTypeRef(),
                self.channels.as_CFTypeRef().cast_mut().cast(),
                null(),
            )
        };
        // SAFETY: IOReportCreateSamples follows the Create rule.
        (!samples.is_null()).then(|| unsafe { CFDictionary::wrap_under_create_rule(samples) })
    }
}

/// The IOReport channels of `group`, or of only its `subgroup`, or `None`
/// when this Mac has none.
fn channels_in_group(
    group: &'static str,
    subgroup: Option<&'static str>,
) -> Option<CFDictionary<CFString, CFType>> {
    let group = CFString::from_static_string(group);
    let subgroup = subgroup.map(CFString::from_static_string);
    // SAFETY: both names are CFStrings or null, and the result follows the
    // Copy rule.
    unsafe {
        let channels = IOReportCopyChannelsInGroup(
            group.as_concrete_TypeRef(),
            subgroup
                .as_ref()
                .map_or(null(), TCFType::as_concrete_TypeRef),
            0,
            0,
            0,
        );
        (!channels.is_null()).then(|| CFDictionary::wrap_under_create_rule(channels))
    }
}

/// The key of the channel list in IOReport's channel and sample dictionaries.
const CHANNELS_KEY: &str = "IOReportChannels";

/// The channel dictionaries in an IOReport channel or sample dictionary,
/// valid while it lives.
fn channels(dictionary: &CFDictionary<CFString, CFType>) -> Vec<CFDictionaryRef> {
    dictionary
        .find(CFString::from_static_string(CHANNELS_KEY))
        .and_then(|channels| channels.downcast::<CFArray>())
        .map(|channels| {
            channels
                .get_all_values()
                .into_iter()
                .map(|channel| channel.cast())
                .collect()
        })
        .unwrap_or_default()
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

/// How much each counter changed from `previous` to `current`.
fn change(
    previous: &CFDictionary<CFString, CFType>,
    current: &CFDictionary<CFString, CFType>,
) -> Option<CFDictionary<CFString, CFType>> {
    // SAFETY: both are samples of the same subscription.
    let change = unsafe {
        IOReportCreateSamplesDelta(
            previous.as_concrete_TypeRef(),
            current.as_concrete_TypeRef(),
            null(),
        )
    };
    // SAFETY: IOReportCreateSamplesDelta follows the Create rule.
    (!change.is_null()).then(|| unsafe { CFDictionary::wrap_under_create_rule(change) })
}

/// What the GPU channels measured between two Samples.
struct Measurements {
    /// The GPU's energy in joules, or `None` when it has no energy counter.
    energy_joules: Option<f64>,
    /// How long the GPU spent in each performance state, by state name, or
    /// `None` when it reports no states. Only the ratios count.
    states: Option<Vec<(String, i64)>>,
}

impl Measurements {
    fn from(change: &CFDictionary<CFString, CFType>) -> Self {
        let mut measured = Measurements {
            energy_joules: None,
            states: None,
        };
        for channel in channels(change) {
            // SAFETY: `channel` is a channel dictionary that `change` holds,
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

/// How long a GPU client's time must stay the same before ChiBeChi reads it
/// only once in that long. Most clients sit idle, and reading one costs about
/// as much as reading a Process, so this keeps a Sample cheap. A client that
/// wakes up shows its GPU use up to this late, as the average since its
/// previous read.
const IDLE_AFTER: Duration = Duration::from_secs(5);

/// Reads each Process's GPU time. Between Samples it keeps each GPU client's
/// time, to measure GPU use since then.
pub(super) struct GpuTimeReader {
    /// The GPU's accelerators (one on Apple Silicon), or why there are none.
    accelerators: Result<Vec<IoObject>, Unavailable>,
    /// When the previous Sample was taken, or `None` before the first.
    previous: Option<Instant>,
    /// Every client on the GPU at the previous Sample, by registry entry ID.
    clients: HashMap<u64, Client>,
}

/// One user client on the GPU.
struct Client {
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
    /// Whether to read the client at `now`: on every Sample while it is
    /// busy, and once in [`IDLE_AFTER`] while it is idle.
    fn due(&self, now: Instant) -> bool {
        now.duration_since(self.grew_at) < IDLE_AFTER
            || now.duration_since(self.read_at) >= IDLE_AFTER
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

/// Each Process's GPU use since the previous Sample, or why it is
/// unavailable.
pub(super) struct GpuTimes(Result<HashMap<u32, f64>, Unavailable>);

impl GpuTimes {
    /// The GPU use of `pid` in percent of the whole GPU. A Process with no
    /// GPU time since the previous Sample used none.
    pub(super) fn percent(&self, pid: u32) -> Value<f64> {
        match &self.0 {
            Ok(percents) => Value::Available(percents.get(&pid).copied().unwrap_or(0.0)),
            Err(reason) => Value::Unavailable(reason.clone()),
        }
    }
}

impl GpuTimeReader {
    pub(super) fn new() -> Self {
        Self {
            accelerators: accelerators(),
            previous: None,
            clients: HashMap::new(),
        }
    }

    /// Each Process's GPU use since the previous Sample.
    pub(super) fn read(&mut self) -> GpuTimes {
        let accelerators = match &self.accelerators {
            Ok(accelerators) => accelerators,
            Err(reason) => return GpuTimes(Err(reason.clone())),
        };
        let iterators: Vec<IoIterator> = match accelerators.iter().map(user_clients).collect() {
            Ok(iterators) => iterators,
            Err(reason) => return GpuTimes(Err(reason)),
        };
        let now = Instant::now();
        let mut clients = HashMap::with_capacity(self.clients.len());
        let mut percents: HashMap<u32, f64> = HashMap::new();
        for child in iterators.into_iter().flatten() {
            let Some(id) = child.entry_id() else {
                continue;
            };
            let (client, percent) = match self.clients.remove(&id) {
                Some(client) if !client.due(now) => (client, 0.0),
                Some(mut client) => {
                    let percent = client.update(child.gpu_nanos(), now);
                    (client, percent)
                }
                None => {
                    let gpu_nanos = child.gpu_nanos();
                    // A client opened since the previous Sample, so all its
                    // time is new.
                    let percent = self.previous.map_or(0.0, |previous| {
                        gpu_percent(gpu_nanos, now.duration_since(previous))
                    });
                    let client = Client {
                        pid: child.creator_pid(),
                        gpu_nanos,
                        read_at: now,
                        grew_at: now,
                    };
                    (client, percent)
                }
            };
            if percent > 0.0
                && let Some(pid) = client.pid
            {
                *percents.entry(pid).or_default() += percent;
            }
            clients.insert(id, client);
        }
        self.clients = clients;
        match self.previous.replace(now) {
            Some(_) => GpuTimes(Ok(percents)),
            None => GpuTimes(Err(Unavailable::NeedsEarlierSample)),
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

    /// The registry entry's ID, unique for as long as the Mac runs.
    fn entry_id(&self) -> Option<u64> {
        let mut id = 0;
        // SAFETY: `self.0` is a registry entry and `id` is writable.
        let result = unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) };
        (result == KERN_SUCCESS).then_some(id)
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
    fn IORegistryEntryGetRegistryEntryID(entry: mach_port_t, id: *mut u64) -> kern_return_t;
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
    fn IOReportCopyChannelsInGroup(
        group: CFStringRef,
        subgroup: CFStringRef,
        a: u64,
        b: u64,
        c: u64,
    ) -> CFDictionaryRef;
    /// Adds the channels of `more` to `channels`. Declared the same as in
    /// `cpu/ioreport.rs`, so the two extern blocks agree.
    fn IOReportMergeChannels(
        channels: CFMutableDictionaryRef,
        more: CFDictionaryRef,
        options: CFTypeRef,
    );
    fn IOReportCreateSubscription(
        allocator: *const c_void,
        desired: CFMutableDictionaryRef,
        subscribed: *mut CFMutableDictionaryRef,
        channel_id: u64,
        options: CFTypeRef,
    ) -> CFTypeRef;
    fn IOReportCreateSamples(
        subscription: CFTypeRef,
        channels: CFMutableDictionaryRef,
        options: CFTypeRef,
    ) -> CFDictionaryRef;
    fn IOReportCreateSamplesDelta(
        previous: CFDictionaryRef,
        current: CFDictionaryRef,
        options: CFTypeRef,
    ) -> CFDictionaryRef;
    fn IOReportChannelGetSubGroup(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetChannelName(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetUnitLabel(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportSimpleGetIntegerValue(channel: CFDictionaryRef, index: i32) -> i64;
    fn IOReportStateGetCount(channel: CFDictionaryRef) -> i32;
    fn IOReportStateGetNameForIndex(channel: CFDictionaryRef, index: i32) -> CFStringRef;
    fn IOReportStateGetResidency(channel: CFDictionaryRef, index: i32) -> i64;
}
