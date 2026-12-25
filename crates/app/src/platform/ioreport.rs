//! Reads the chip's energy counters from IOReport, a private macOS interface
//! that works without root, and turns them into power in watts.
//!
//! Which counters macOS gives depends on the Mac and the macOS version. A
//! part with no counter reads as not reported.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::Instant;

use chibechi_core::{Unavailable, Value};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::dictionary::{
    CFDictionary, CFDictionaryCreateMutableCopy, CFDictionaryRef, CFMutableDictionaryRef,
};
use core_foundation::string::{CFString, CFStringRef};

/// The power the CPU, GPU and memory used since the previous reading.
pub struct ChipPower {
    pub cpu: Value<f64>,
    pub gpu: Value<f64>,
    pub memory: Value<f64>,
}

/// A subscription to the chip's energy counters.
pub struct EnergyCounters {
    subscription: CFType,
    /// The channels the subscription delivers.
    channels: CFType,
    /// The counters at the previous reading, and when it was.
    previous: Option<(CFDictionary<CFString, CFType>, Instant)>,
}

// SAFETY: the CF objects are owned by `EnergyCounters` alone (CF retain and
// release are thread-safe) and only used through `&mut self`, so from one
// thread at a time. The sampler moves the Platform to a background thread to
// sample.
unsafe impl Send for EnergyCounters {}

impl EnergyCounters {
    /// Subscribes to the energy counters. `None` when macOS gives none.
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
            let all = CFType::wrap_under_create_rule(all.cast());
            let desired =
                CFDictionaryCreateMutableCopy(kCFAllocatorDefault, 0, all.as_CFTypeRef().cast());
            if desired.is_null() {
                return None;
            }
            let desired = CFType::wrap_under_create_rule(desired.cast());
            let mut subscribed: CFMutableDictionaryRef = null_mut();
            let subscription = IOReportCreateSubscription(
                null(),
                desired.as_CFTypeRef().cast_mut().cast(),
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

    /// The average power of each part since the previous reading.
    pub fn read(&mut self) -> ChipPower {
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
            let error =
                || Value::Unavailable(Unavailable::MacOsError("IOReport gave no Sample".into()));
            return ChipPower {
                cpu: error(),
                gpu: error(),
                memory: error(),
            };
        }
        // SAFETY: IOReportCreateSamples follows the Create rule.
        let current = unsafe { CFDictionary::wrap_under_create_rule(current) };

        let Some((previous, then)) = self.previous.replace((current.clone(), now)) else {
            // The counters only count up, so power needs two readings.
            return energy(&current).map(|_| Value::Unavailable(Unavailable::NeedsEarlierSample));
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
            return energy(&current).map(|_| {
                Value::Unavailable(Unavailable::MacOsError("IOReport gave no change".into()))
            });
        }
        // SAFETY: IOReportCreateSamplesDelta follows the Create rule.
        let delta = unsafe { CFDictionary::wrap_under_create_rule(delta) };
        let seconds = now.duration_since(then).as_secs_f64();
        energy(&delta).map(|joules| {
            if seconds > 0.0 {
                Value::Available(joules / seconds)
            } else {
                Value::Unavailable(Unavailable::NeedsEarlierSample)
            }
        })
    }
}

/// Energy per part in joules, from a Sample or a change between two.
/// A part without a counter stays `None`.
struct PartEnergy {
    cpu: Option<f64>,
    gpu: Option<f64>,
    memory: Option<f64>,
}

impl PartEnergy {
    /// Turns each part's energy into a value; a part with no counter reads as
    /// not reported.
    fn map(self, value: impl Fn(f64) -> Value<f64>) -> ChipPower {
        let part = |joules: Option<f64>| {
            joules.map_or(Value::Unavailable(Unavailable::NotReported), &value)
        };
        ChipPower {
            cpu: part(self.cpu),
            gpu: part(self.gpu),
            memory: part(self.memory),
        }
    }
}

fn energy(samples: &CFDictionary<CFString, CFType>) -> PartEnergy {
    let mut energy = PartEnergy {
        cpu: None,
        gpu: None,
        memory: None,
    };
    let channels = samples
        .find(CFString::from_static_string("IOReportChannels"))
        .and_then(|channels| channels.downcast::<CFArray>());
    for channel in channels
        .iter()
        .flat_map(|channels| channels.get_all_values())
    {
        let channel: CFDictionaryRef = channel.cast();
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
        // Bigger chips split a part into several channels, such as
        // "DIE_0_CPU Energy" and "DIE_1_CPU Energy", so add them up.
        let part = if name.ends_with("CPU Energy") {
            &mut energy.cpu
        } else if name.ends_with("GPU Energy") {
            &mut energy.gpu
        } else if name.starts_with("DRAM") {
            &mut energy.memory
        } else {
            continue;
        };
        *part.get_or_insert(0.0) += count as f64 * joules_per_count;
    }
    energy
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
