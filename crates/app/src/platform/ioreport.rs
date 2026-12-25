//! Reads the memory's energy counters from IOReport, a private macOS
//! interface that works without root, and turns them into power in watts.
//!
//! Which counters macOS gives depends on the Mac and the macOS version. A Mac
//! with no memory counter reads as not reported. The CPU and GPU energy
//! counters of the same group are read by the CPU and GPU readers, so each
//! counter is read once per Sample.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::Instant;

use chibechi_core::{Unavailable, Value};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::dictionary::{
    CFDictionary, CFDictionaryCreateMutableCopy, CFDictionaryRef, CFMutableDictionary,
    CFMutableDictionaryRef,
};
use core_foundation::string::{CFString, CFStringRef};

/// The key of the channel list in IOReport's channel and sample dictionaries.
const CHANNELS_KEY: &str = "IOReportChannels";

/// A subscription to the memory's energy counters.
pub struct MemoryEnergy {
    subscription: CFType,
    /// The channels the subscription delivers.
    channels: CFType,
    /// The counters at the previous reading, and when it was.
    previous: Option<(CFDictionary<CFString, CFType>, Instant)>,
}

// SAFETY: the CF objects are owned by `MemoryEnergy` alone (CF retain and
// release are thread-safe) and only used through `&mut self`, so from one
// thread at a time. The sampler moves the Platform to a background thread to
// sample.
unsafe impl Send for MemoryEnergy {}

impl MemoryEnergy {
    /// Subscribes to the memory's energy counters. `None` when macOS gives
    /// none, so a Mac without them pays nothing for them. On an M6 with
    /// macOS 27.3 the "Energy Model" group has none, only GPU energy and
    /// five PCIe channels of other drivers, which made the group cost about
    /// 2 ms of CPU per Sample.
    pub fn new() -> Option<Self> {
        let group = CFString::from_static_string("Energy Model");
        // SAFETY: each call gets valid CF objects or null where the API takes
        // null. Every object returned by a Create or Copy call is wrapped
        // under the Create rule, so it is released once.
        unsafe {
            let all = IOReportCopyChannelsInGroup(group.as_concrete_TypeRef(), null(), 0, 0, 0);
            if all.is_null() {
                return None;
            }
            let all: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(all);
            let kept: Vec<CFType> = channels(&all)
                .into_iter()
                .filter(|&channel| is_memory(&string(IOReportChannelGetChannelName(channel))))
                .map(|channel| CFType::wrap_under_get_rule(channel.cast()))
                .collect();
            if kept.is_empty() {
                return None;
            }
            let desired =
                CFDictionaryCreateMutableCopy(kCFAllocatorDefault, 0, all.as_concrete_TypeRef());
            if desired.is_null() {
                return None;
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
                return None;
            }
            Some(Self {
                subscription: CFType::wrap_under_create_rule(subscription),
                // Retained here, so it lives as long as the subscription.
                channels: CFType::wrap_under_get_rule(subscribed.cast()),
                previous: None,
            })
        }
    }

    /// The memory's average power since the previous reading.
    pub fn read(&mut self) -> Value<f64> {
        let now = Instant::now();
        // SAFETY: the subscription and its channels are the pair that
        // IOReportCreateSubscription returned.
        let current = unsafe {
            IOReportCreateSamples(
                self.subscription.as_CFTypeRef(),
                self.channels.as_CFTypeRef().cast_mut().cast(),
                null(),
            )
        };
        if current.is_null() {
            self.previous = None;
            return Value::Unavailable(Unavailable::MacOsError("IOReport gave no Sample".into()));
        }
        // SAFETY: IOReportCreateSamples follows the Create rule.
        let current = unsafe { CFDictionary::wrap_under_create_rule(current) };

        let Some((previous, then)) = self.previous.replace((current.clone(), now)) else {
            // The counters only count up, so power needs two readings.
            return energy(&current).map_or(Value::Unavailable(Unavailable::NotReported), |_| {
                Value::Unavailable(Unavailable::NeedsEarlierSample)
            });
        };
        // SAFETY: both are Samples of the same subscription.
        let delta = unsafe {
            IOReportCreateSamplesDelta(
                previous.as_concrete_TypeRef(),
                current.as_concrete_TypeRef(),
                null(),
            )
        };
        if delta.is_null() {
            return Value::Unavailable(Unavailable::MacOsError("IOReport gave no change".into()));
        }
        // SAFETY: IOReportCreateSamplesDelta follows the Create rule.
        let delta = unsafe { CFDictionary::wrap_under_create_rule(delta) };
        let seconds = now.duration_since(then).as_secs_f64();
        match energy(&delta) {
            None => Value::Unavailable(Unavailable::NotReported),
            Some(_) if seconds <= 0.0 => Value::Unavailable(Unavailable::NeedsEarlierSample),
            Some(joules) => Value::Available(joules / seconds),
        }
    }
}

/// Whether the channel named `name` counts the memory's energy.
fn is_memory(name: &str) -> bool {
    name.starts_with("DRAM")
}

/// The memory's energy in joules, from a Sample or a change between two, or
/// `None` when it has no counter. A Mac can split it into several channels,
/// so they are added up.
fn energy(samples: &CFDictionary<CFString, CFType>) -> Option<f64> {
    let mut joules = None;
    for channel in channels(samples) {
        // SAFETY: each array item is a channel dictionary, and both getters
        // follow the Get rule.
        let (name, unit, count) = unsafe {
            (
                string(IOReportChannelGetChannelName(channel)),
                string(IOReportChannelGetUnitLabel(channel)),
                IOReportSimpleGetIntegerValue(channel, 0),
            )
        };
        let joules_per_count = match unit.as_str() {
            "mJ" => 1e-3,
            "uJ" | "µJ" => 1e-6,
            "nJ" => 1e-9,
            _ => continue,
        };
        if is_memory(&name) {
            *joules.get_or_insert(0.0) += count as f64 * joules_per_count;
        }
    }
    joules
}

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

fn string(string: CFStringRef) -> String {
    if string.is_null() {
        return String::new();
    }
    // SAFETY: a non-null CFString that follows the Get rule.
    unsafe { CFString::wrap_under_get_rule(string) }.to_string()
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
    fn IOReportChannelGetChannelName(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetUnitLabel(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportSimpleGetIntegerValue(channel: CFDictionaryRef, index: i32) -> i64;
}
