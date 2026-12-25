//! Reads the CPU's counters from IOReport, a private macOS interface that
//! works without root: how long each cluster spent at each clock speed, and
//! the energy the CPU used where the Mac reports it.
//!
//! Which counters macOS gives depends on the Mac and the macOS version. On
//! an M6 with macOS 27.3, the "Energy Model" group has no CPU energy, so CPU
//! power is not reported there.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::Instant;

use chibechi_core::Unavailable;
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::dictionary::{
    CFDictionary, CFDictionaryCreateMutableCopy, CFDictionaryRef, CFMutableDictionaryRef,
};
use core_foundation::string::{CFString, CFStringRef};

use crate::platform::ioreport::states_since;

/// The IOReport group and subgroup with each cluster's time at each clock
/// speed.
const CPU_STATS: &str = "CPU Stats";
const CLUSTER_STATES: &str = "CPU Complex Performance States";
/// The IOReport group with energy counters.
const ENERGY_MODEL: &str = "Energy Model";

/// A subscription to the CPU's counters.
pub(super) struct Counters {
    subscription: CFType,
    /// The channels the subscription delivers.
    channels: CFType,
    /// The counters at the previous reading, and when it was.
    previous: Option<(Counts, Instant)>,
    /// The cluster channels, such as "EACC" and "PACC0", by name.
    clusters: Vec<String>,
    /// Whether the Mac reports the CPU's energy.
    cpu_energy: bool,
}

// SAFETY: the CF objects are owned by `Counters` alone (CF retain and release
// are thread-safe) and only used through `&mut self`, so from one thread at a
// time. The sampler moves the Platform to a background thread to sample.
unsafe impl Send for Counters {}

/// What the counters show since the previous reading.
pub(super) struct Change {
    pub seconds: f64,
    /// Each cluster channel's time in each state, by channel name: the state
    /// name ("IDLE", "V0P6", and so on) and its time in 24 MHz ticks.
    pub cluster_states: HashMap<String, Vec<(String, i64)>>,
    /// The energy all CPU cores used, in joules, or `None` when the Mac does
    /// not report it.
    pub cpu_joules: Option<f64>,
}

/// The counters at one reading, each counted since the Mac started.
struct Counts {
    /// Each cluster channel's time in each state, as in [`Change`].
    cluster_states: HashMap<String, Vec<(String, i64)>>,
    /// The energy all CPU cores used, in joules, or `None` when the Mac does
    /// not report it.
    cpu_joules: Option<f64>,
}

impl Counts {
    /// What changed from `earlier` to these counts, `seconds` later.
    fn since(&self, earlier: &Counts, seconds: f64) -> Change {
        Change {
            seconds,
            cluster_states: self
                .cluster_states
                .iter()
                .filter_map(|(name, now)| {
                    let then = earlier.cluster_states.get(name)?;
                    Some((name.clone(), states_since(now, then)?))
                })
                .collect(),
            cpu_joules: self
                .cpu_joules
                .zip(earlier.cpu_joules)
                .map(|(now, then)| now - then),
        }
    }
}

impl Counters {
    /// Subscribes to the counters. `None` when macOS gives no cluster
    /// counters.
    pub(super) fn new() -> Option<Self> {
        // SAFETY: each call gets valid CF objects or null where the API takes
        // null. Every object returned by a Create or Copy call is wrapped
        // under the Create rule, so it is released once.
        unsafe {
            let states = copy_channels(CPU_STATS, Some(CLUSTER_STATES))?;
            let mut clusters: Vec<String> = channels(&states)
                .into_iter()
                // "EACC_CPM" and the like are the clusters' power managers.
                .map(|channel| string(IOReportChannelGetChannelName(channel)))
                .filter(|name| !name.contains("CPM"))
                .collect();
            clusters.sort();
            if clusters.is_empty() {
                return None;
            }
            let desired =
                CFDictionaryCreateMutableCopy(kCFAllocatorDefault, 0, states.as_concrete_TypeRef());
            if desired.is_null() {
                return None;
            }
            let desired = CFType::wrap_under_create_rule(desired.cast());
            // Only subscribe to the energy group when it has the CPU's energy,
            // so a Mac without it pays nothing for it.
            let energy = copy_channels(ENERGY_MODEL, None).filter(|energy| {
                channels(energy)
                    .into_iter()
                    .any(|channel| is_cpu_energy(&string(IOReportChannelGetChannelName(channel))))
            });
            if let Some(energy) = &energy {
                IOReportMergeChannels(
                    desired.as_CFTypeRef().cast_mut().cast(),
                    energy.as_concrete_TypeRef(),
                    null(),
                );
            }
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
                clusters,
                cpu_energy: energy.is_some(),
            })
        }
    }

    /// The names of the cluster channels, such as "EACC" and "PACC0", sorted.
    pub(super) fn clusters(&self) -> &[String] {
        &self.clusters
    }

    /// What changed since the previous reading. The counters only count up,
    /// so the first reading has nothing to compare with.
    pub(super) fn read(&mut self) -> Result<Change, Unavailable> {
        let now = Instant::now();
        // SAFETY: the subscription and its channels are the pair that
        // IOReportCreateSubscription returned.
        let samples = unsafe {
            IOReportCreateSamples(
                self.subscription.as_CFTypeRef(),
                self.channels.as_CFTypeRef().cast_mut().cast(),
                null(),
            )
        };
        if samples.is_null() {
            self.previous = None;
            return Err(Unavailable::MacOsError("IOReport gave no Sample".into()));
        }
        // SAFETY: IOReportCreateSamples follows the Create rule.
        let samples = unsafe { CFDictionary::wrap_under_create_rule(samples) };
        let counts = self.parse(&samples);
        let change = self
            .previous
            .as_ref()
            .map(|(earlier, then)| counts.since(earlier, now.duration_since(*then).as_secs_f64()));
        self.previous = Some((counts, now));
        change.ok_or(Unavailable::NeedsEarlierSample)
    }

    fn parse(&self, samples: &CFDictionary<CFString, CFType>) -> Counts {
        let mut cluster_states = HashMap::new();
        let mut cpu_joules = None;
        for channel in channels(samples) {
            // SAFETY: `channel` is a channel dictionary of an IOReport Sample,
            // and every getter follows the Get rule.
            unsafe {
                let name = string(IOReportChannelGetChannelName(channel));
                let group = string(IOReportChannelGetGroup(channel));
                if group == CPU_STATS && self.clusters.contains(&name) {
                    let states = (0..IOReportStateGetCount(channel))
                        .map(|index| {
                            (
                                string(IOReportStateGetNameForIndex(channel, index)),
                                IOReportStateGetResidency(channel, index),
                            )
                        })
                        .collect();
                    cluster_states.insert(name, states);
                } else if group == ENERGY_MODEL && self.cpu_energy && is_cpu_energy(&name) {
                    let joules_per_count =
                        match string(IOReportChannelGetUnitLabel(channel)).as_str() {
                            "mJ" => 1e-3,
                            "uJ" | "µJ" => 1e-6,
                            "nJ" => 1e-9,
                            _ => continue,
                        };
                    // Bigger chips split the CPU into several channels, such
                    // as "DIE_0_CPU Energy" and "DIE_1_CPU Energy".
                    *cpu_joules.get_or_insert(0.0) +=
                        IOReportSimpleGetIntegerValue(channel, 0) as f64 * joules_per_count;
                }
            }
        }
        Counts {
            cluster_states,
            cpu_joules,
        }
    }
}

fn is_cpu_energy(channel: &str) -> bool {
    channel.ends_with("CPU Energy")
}

/// The channels of `group` (and `subgroup`), or `None` when macOS has none.
fn copy_channels(group: &str, subgroup: Option<&str>) -> Option<CFDictionary<CFString, CFType>> {
    let group = CFString::new(group);
    let subgroup = subgroup.map(CFString::new);
    let subgroup = subgroup
        .as_ref()
        .map_or(null(), |subgroup| subgroup.as_concrete_TypeRef());
    // SAFETY: valid CFStrings or null; the result follows the Copy rule.
    unsafe {
        let channels = IOReportCopyChannelsInGroup(group.as_concrete_TypeRef(), subgroup, 0, 0, 0);
        (!channels.is_null()).then(|| CFDictionary::wrap_under_create_rule(channels))
    }
}

/// The channel dictionaries in a channel list or a Sample.
fn channels(dictionary: &CFDictionary<CFString, CFType>) -> Vec<CFDictionaryRef> {
    dictionary
        .find(CFString::from_static_string("IOReportChannels"))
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
    fn IOReportMergeChannels(a: CFMutableDictionaryRef, b: CFDictionaryRef, nil: CFTypeRef);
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
    fn IOReportChannelGetGroup(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetChannelName(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetUnitLabel(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportSimpleGetIntegerValue(channel: CFDictionaryRef, index: i32) -> i64;
    fn IOReportStateGetCount(channel: CFDictionaryRef) -> i32;
    fn IOReportStateGetNameForIndex(channel: CFDictionaryRef, index: i32) -> CFStringRef;
    fn IOReportStateGetResidency(channel: CFDictionaryRef, index: i32) -> i64;
}
