//! Reads the CPU without root: each core's load (and from it the total and
//! the user/system split) from the kernel's tick counters, the load average,
//! and each cluster's clock speed and the CPU's power from IOReport.
//!
//! Cost per Sample on an M6, measured in a release build: 0.3 to 1.6 ms of
//! CPU time, almost all of it in IOReport (the tick counters take about
//! 15 µs). It depends on the speed of the core the sampling thread runs on.

mod ioreport;
mod topology;

use chibechi_core::{ClusterKind, Cpu, CpuCluster, CpuCore, LoadAverage, Unavailable, Value};
use mach2::kern_return::KERN_SUCCESS;
use mach2::port::mach_port_t;
use mach2::traps::mach_task_self;

use self::ioreport::{Change, Counters};
use self::topology::Cluster;

/// Reads the CPU. Between Samples it keeps the counters it read, to measure
/// what changed since then.
pub(super) struct CpuReader {
    /// The clusters and, for each one, its IOReport channel, read once.
    clusters: Result<Vec<(Cluster, Option<String>)>, Unavailable>,
    /// Each core's ticks from the previous Sample, in CPU number order.
    previous_ticks: Option<Vec<CoreTicks>>,
    /// The IOReport counters, or `None` when macOS gives none.
    counters: Option<Counters>,
}

impl CpuReader {
    pub(super) fn new() -> Self {
        let counters = Counters::new();
        let channels = counters.as_ref().map_or(&[][..], Counters::clusters);
        let clusters = topology::read().map(|clusters| match_channels(clusters, channels));
        Self {
            clusters,
            previous_ticks: None,
            counters,
        }
    }

    /// The CPU's metrics since the previous Sample.
    pub(super) fn read(&mut self, host: mach_port_t) -> Cpu {
        let ticks = self.tick_changes(host);
        let all = ticks.as_ref().map(|cores| {
            cores
                .iter()
                .fold(TickChange::default(), |all, core| all.add(core))
        });
        let share = |part: fn(&TickChange) -> f64| match &all {
            Ok(all) => all.percent(part(all)),
            Err(reason) => Value::Unavailable((*reason).clone()),
        };
        let change = match &mut self.counters {
            Some(counters) => counters.read(),
            // For example a virtual Mac, whose IOReport has no CPU counters.
            None => Err(Unavailable::NotReported),
        };

        Cpu {
            total_load_percent: share(TickChange::busy),
            user_load_percent: share(|change| change.user),
            system_load_percent: share(|change| change.system),
            load_average: load_average(),
            power_watts: power(&change),
            clusters: self.clusters(&ticks, &change),
        }
    }

    /// How each core's ticks changed since the previous Sample, in CPU number
    /// order.
    fn tick_changes(&mut self, host: mach_port_t) -> Result<Vec<TickChange>, Unavailable> {
        let ticks = match core_ticks(host) {
            Ok(ticks) => ticks,
            Err(reason) => {
                self.previous_ticks = None;
                return Err(reason);
            }
        };
        match self.previous_ticks.replace(ticks.clone()) {
            Some(previous) if previous.len() == ticks.len() => Ok(ticks
                .iter()
                .zip(&previous)
                .map(|(now, then)| now.since(then))
                .collect()),
            _ => Err(Unavailable::NeedsEarlierSample),
        }
    }

    fn clusters(
        &self,
        ticks: &Result<Vec<TickChange>, Unavailable>,
        change: &Result<Change, Unavailable>,
    ) -> Value<Vec<CpuCluster>> {
        let clusters = match &self.clusters {
            Ok(clusters) => clusters,
            Err(reason) => return Value::Unavailable(reason.clone()),
        };
        let core_load = |number: u32| match ticks {
            Ok(cores) => cores
                .get(number as usize)
                .map_or(Value::Unavailable(Unavailable::NotReported), |core| {
                    core.percent(core.busy())
                }),
            Err(reason) => Value::Unavailable(reason.clone()),
        };
        Value::Available(
            clusters
                .iter()
                .map(|(cluster, channel)| CpuCluster {
                    kind: cluster.kind,
                    cores: cluster
                        .cpus
                        .iter()
                        .map(|&number| CpuCore {
                            number,
                            load_percent: core_load(number),
                        })
                        .collect(),
                    clock_speed_mhz: clock_speed(cluster, channel.as_deref(), change),
                    top_clock_speed_mhz: top_clock_speed(cluster),
                })
                .collect(),
        )
    }
}

/// Pairs each cluster with its IOReport channel. IOReport names clusters by
/// kind and number ("EACC", "PACC0", "PACC1"), so the n-th efficiency
/// cluster gets the n-th channel that starts with "E", and the same for
/// performance clusters and "P". A cluster with no such channel gets `None`.
fn match_channels(clusters: Vec<Cluster>, channels: &[String]) -> Vec<(Cluster, Option<String>)> {
    let mut efficiency = channels.iter().filter(|name| name.starts_with('E'));
    let mut performance = channels.iter().filter(|name| name.starts_with('P'));
    clusters
        .into_iter()
        .map(|cluster| {
            let channel = match cluster.kind {
                ClusterKind::Efficiency => efficiency.next(),
                ClusterKind::Performance => performance.next(),
            };
            (cluster, channel.cloned())
        })
        .collect()
}

/// The cluster's average clock speed while its cores ran, in MHz: each
/// clock speed weighted by the time the cluster spent at it.
fn clock_speed(
    cluster: &Cluster,
    channel: Option<&str>,
    change: &Result<Change, Unavailable>,
) -> Value<f64> {
    let change = match change {
        Ok(change) => change,
        Err(reason) => return Value::Unavailable(reason.clone()),
    };
    let (Some(speeds), Some(states)) = (
        &cluster.clock_speeds_mhz,
        channel.and_then(|channel| change.cluster_states.get(channel)),
    ) else {
        return Value::Unavailable(Unavailable::NotReported);
    };
    // Every state but the resting ones is a clock speed, slowest first.
    let times: Vec<i64> = states
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "IDLE" | "DOWN" | "OFF"))
        .map(|&(_, time)| time)
        .collect();
    if times.len() != speeds.len() {
        return Value::Unavailable(Unavailable::MacOsError(format!(
            "IOReport lists {} clock speeds for this cluster, the IORegistry {}",
            times.len(),
            speeds.len()
        )));
    }
    let running: i64 = times.iter().sum();
    if running <= 0 {
        return Value::Unavailable(Unavailable::Resting);
    }
    let weighted: f64 = times
        .iter()
        .zip(speeds)
        .map(|(&time, speed)| time as f64 * speed)
        .sum();
    Value::Available(weighted / running as f64)
}

fn top_clock_speed(cluster: &Cluster) -> Value<f64> {
    cluster
        .clock_speeds_mhz
        .as_ref()
        .and_then(|speeds| speeds.iter().copied().reduce(f64::max))
        .map_or(
            Value::Unavailable(Unavailable::NotReported),
            Value::Available,
        )
}

/// The CPU's average power since the previous Sample, in watts.
fn power(change: &Result<Change, Unavailable>) -> Value<f64> {
    match change {
        Ok(Change {
            cpu_joules: Some(joules),
            seconds,
            ..
        }) if *seconds > 0.0 => Value::Available(joules / seconds),
        Ok(Change {
            cpu_joules: None, ..
        }) => Value::Unavailable(Unavailable::NotReported),
        Ok(_) => Value::Unavailable(Unavailable::NeedsEarlierSample),
        Err(reason) => Value::Unavailable(reason.clone()),
    }
}

fn load_average() -> Value<LoadAverage> {
    let mut loads = [0.0; 3];
    // SAFETY: `loads` has room for the 3 values asked for.
    let count = unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) };
    if count != 3 {
        return Value::Unavailable(Unavailable::MacOsError(format!(
            "getloadavg gave {count} of 3 values"
        )));
    }
    let [one_minute, five_minutes, fifteen_minutes] = loads;
    Value::Available(LoadAverage {
        one_minute,
        five_minutes,
        fifteen_minutes,
    })
}

/// Time one core has spent in each CPU state since boot, in ticks, indexed
/// by `libc::CPU_STATE_*`.
#[derive(Clone, Copy)]
struct CoreTicks([libc::c_uint; libc::CPU_STATE_MAX as usize]);

impl CoreTicks {
    fn since(self, earlier: &CoreTicks) -> TickChange {
        // Each counter is 32-bit and wraps, so subtract with wrapping.
        let delta = |state: libc::c_int| {
            f64::from(self.0[state as usize].wrapping_sub(earlier.0[state as usize]))
        };
        TickChange {
            // Activity Monitor and top count "nice" time as user time.
            user: delta(libc::CPU_STATE_USER) + delta(libc::CPU_STATE_NICE),
            system: delta(libc::CPU_STATE_SYSTEM),
            idle: delta(libc::CPU_STATE_IDLE),
        }
    }
}

/// How many ticks one core (or all cores together) spent in each state
/// between two Samples.
#[derive(Default)]
struct TickChange {
    user: f64,
    system: f64,
    idle: f64,
}

impl TickChange {
    fn add(self, other: &TickChange) -> TickChange {
        TickChange {
            user: self.user + other.user,
            system: self.system + other.system,
            idle: self.idle + other.idle,
        }
    }

    fn busy(&self) -> f64 {
        self.user + self.system
    }

    /// `ticks` as a percent of all ticks. Unavailable when no tick passed:
    /// macOS adds ticks in bursts, up to about 0.9 s apart.
    fn percent(&self, ticks: f64) -> Value<f64> {
        let total = self.busy() + self.idle;
        if total == 0.0 {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        Value::Available(ticks / total * 100.0)
    }
}

/// Each core's ticks, in CPU number order.
fn core_ticks(host: mach_port_t) -> Result<Vec<CoreTicks>, Unavailable> {
    let mut count: libc::natural_t = 0;
    let mut info: libc::processor_info_array_t = std::ptr::null_mut();
    let mut info_count: libc::mach_msg_type_number_t = 0;
    // SAFETY: the out pointers are valid. On success macOS gives `info` as
    // newly allocated memory of `info_count` integers, freed below.
    let result = unsafe {
        libc::host_processor_info(
            host,
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut count,
            &mut info,
            &mut info_count,
        )
    };
    if result != KERN_SUCCESS {
        return Err(Unavailable::MacOsError(format!(
            "host_processor_info returned {result}"
        )));
    }
    let states = libc::CPU_STATE_MAX as usize;
    // SAFETY: `info` holds `count` `processor_cpu_load_info` records of
    // `CPU_STATE_MAX` integers each, within its `info_count` integers.
    let ticks =
        unsafe { std::slice::from_raw_parts(info.cast::<libc::c_uint>(), info_count as usize) }
            .chunks_exact(states)
            .take(count as usize)
            .map(|core| CoreTicks(core.try_into().expect("a chunk has CPU_STATE_MAX ticks")))
            .collect();
    // SAFETY: `info` is the allocation macOS gave above, freed once.
    unsafe {
        libc::vm_deallocate(
            mach_task_self(),
            info as libc::vm_address_t,
            info_count as usize * size_of::<libc::integer_t>(),
        )
    };
    Ok(ticks)
}
