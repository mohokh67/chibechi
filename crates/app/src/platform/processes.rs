//! Reads every running Process from macOS with libproc, its GPU use from the
//! IORegistry and, while a page shows it, its network use from
//! NetworkStatistics.
//!
//! What macOS gives a normal app, checked on macOS 27.3: the PID list, the
//! short BSD info (name, user, parent, run state), the PID version, the
//! executable path and GPU use for every Process; resource usage, task info
//! (CPU time, memory, disk I/O, threads), the responsible Process and the
//! start time only for the user's own Processes. For a Process of another
//! user those calls fail with EPERM, so ChiBeChi asks the Helper, which reads
//! usage as root. A value the Helper does not give (such as disk I/O, the
//! responsible Process or the start time) stays "needs the Helper" (Limited
//! Mode, ADR 0002).
//!
//! Each call costs kernel time, so the reader makes as few as it can. For a
//! Process known from the previous Sample it makes one call, which gives the
//! details only while the kernel finds the same PID version as then, so the
//! PID version is checked for every Process on every Sample. For each of the
//! user's own Processes that call gives the task and BSD info (name, user,
//! parent, run state, start time, CPU time, threads); a resource usage call
//! for the memory footprint and disk totals follows only if the Process ran
//! since the previous Sample. For every other Process the call gives only the
//! short BSD info, and the Helper gets one request for all of them. A Process
//! that is new or changed has its PID version read before and after its other
//! details.
//!
//! An own Process whose CPU time has not grown for [`IDLE_READ_INTERVAL`] is
//! idle: its task info is read only once in that time, and on the Samples in
//! between only its PID version and short BSD info. Those Samples keep
//! the values of its newest read and say so (`Process::idle_read_at`). So its
//! name, user, parent and Suspended state, and the PID version a Process
//! Action names it by, are read on every Sample.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::{CString, c_char, c_int};
use std::mem::{self, size_of};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::ptr;
use std::time::{Duration, Instant, UNIX_EPOCH};

use chibechi_core::{
    IDLE_READ_INTERVAL, Process, ProgramVolume, SYSTEM_FOLDERS, Timestamp, Unavailable, Value,
};
use chibechi_helper::Client;
use chibechi_helper::libproc::{Usage, os_error, pid_info, pid_info_at_version, short_info};
pub(super) use chibechi_helper::libproc::{c_string, pid_version};
use mach2::kern_return::KERN_SUCCESS;
use mach2::mach_time::{mach_timebase_info, mach_timebase_info_data_t};
use rustc_hash::FxHashMap;

use super::gpu::GpuTimeReader;
use super::network::TrafficReader;

/// Reads every running Process. Between Samples it remembers what it learned
/// about each Process (its program, user, CPU time, memory and disk totals),
/// to measure CPU and disk use since then and to skip calls whose answer
/// cannot have changed.
pub(super) struct ProcessReader {
    /// Each Process's GPU time, to measure GPU use since the previous Sample.
    gpu_times: GpuTimeReader,
    clock: CpuClock,
    /// What the newest Sample learned about each Process, by PID. Each Sample
    /// changes it in place: a new map would copy over 1,000 entries.
    known: FxHashMap<u32, Known>,
    /// User names, by user ID.
    users: HashMap<libc::uid_t, String>,
    /// The user ID ChiBeChi runs as. A Process of any other user is a
    /// Protected Process.
    own_uid: libc::uid_t,
    /// Asks the Helper for the usage of Protected Processes.
    helper: Client,
    /// What each Process moves over the network, while it is watched.
    traffic: TrafficReader,
}

/// What one Sample learned about one Process.
struct Known {
    /// The Sample's `now`, which tells the Processes that have ended since.
    seen_at: Instant,
    program: Program,
    /// The short name macOS gave, which changes when the Process runs
    /// another program.
    short_name: [c_char; libc::MAXCOMLEN],
    uid: libc::uid_t,
    user: String,
    /// What the Process had used, or why neither macOS nor the Helper said.
    usage: Result<Used, Unavailable>,
    /// Whether macOS refused this app the Process's task info, so only the
    /// Helper can read its usage.
    refused: bool,
}

impl Known {
    /// Looks up the Process `pid`, which is new or changed since the previous
    /// Sample. `version_before` was read before `brief`.
    ///
    /// If the PID went to another Process, or the Process ran another
    /// program, after `version_before`, the details belong to that newer
    /// Process, so a Process Action with the older version reaches nothing.
    /// To mark that case, the version is read again after the details, and the
    /// two reads must agree.
    fn look_up(
        pid: u32,
        version_before: Value<u32>,
        brief: &Brief,
        users: &mut HashMap<libc::uid_t, String>,
        now: Instant,
    ) -> Self {
        let program = Program::look_up(pid, brief.short_name);
        Self {
            seen_at: now,
            program: Program {
                pid_version: same_version(version_before, pid_version(pid)),
                ..program
            },
            short_name: brief.short_name,
            uid: brief.uid,
            user: users
                .entry(brief.uid)
                .or_insert_with(|| look_up_user(brief.uid))
                .clone(),
            usage: Err(Unavailable::NeedsEarlierSample),
            refused: false,
        }
    }

    /// Whether the Process with the PID version `version` that `brief` tells
    /// of is this one, unchanged: the same PID version, short name and user.
    /// Then nothing needs looking up again, which saves calls for nearly
    /// every Process.
    fn is_unchanged(&self, version: &Value<u32>, brief: &Brief) -> bool {
        version.available().is_some()
            && self.program.pid_version == *version
            && self.short_name == brief.short_name
            && self.uid == brief.uid
    }

    /// Whether the newest read of the Process's usage can still stand at
    /// `now`: the Process is read less often and was read less than
    /// [`IDLE_READ_INTERVAL`] ago. It stands only while the Process keeps its
    /// PID version and user, so it is the same Process running the same
    /// program ([`read_known`] checks).
    fn resting(&self, now: Instant) -> bool {
        self.usage
            .as_ref()
            .is_ok_and(|used| used.read_less_often(now) && !used.due(now))
    }
}

/// What a Process had used at its newest read.
struct Used {
    /// When the Process started: in microseconds since the Unix epoch when
    /// this app read it, in Mach ticks since boot when the Helper did. A PID
    /// alone can be given to a new Process once the old one ends.
    started_at: u64,
    cpu_ticks: u64,
    /// Its resource usage at the newest read, or `None` when macOS refused
    /// it or the Helper read the usage.
    rusage: Option<Rusage>,
    threads: Value<f64>,
    /// When `cpu_ticks` was read.
    read_at: Instant,
    /// The timestamp of the Sample that read it.
    read_in: Timestamp,
    /// When `cpu_ticks` last grew, or when the Process was first read.
    grew_at: Instant,
}

impl Used {
    /// When the CPU time `cpu_ticks`, read at `now`, last grew, from the
    /// `earlier` read of the same Process.
    fn grew_at(earlier: Option<&Used>, cpu_ticks: u64, now: Instant) -> Instant {
        match earlier {
            Some(earlier) if earlier.cpu_ticks == cpu_ticks => earlier.grew_at,
            _ => now,
        }
    }

    /// Whether the Process is idle at `now`: its CPU time has not grown for
    /// [`IDLE_READ_INTERVAL`].
    fn idle(&self, now: Instant) -> bool {
        now.duration_since(self.grew_at) >= IDLE_READ_INTERVAL
    }

    /// Whether the Process is read only once in [`IDLE_READ_INTERVAL`] at
    /// `now`: it is idle, and this read has all a Sample keeps from it. The
    /// Helper's reads have no resource usage: it reads its Processes on
    /// every Sample.
    fn read_less_often(&self, now: Instant) -> bool {
        self.rusage.is_some() && self.idle(now)
    }

    /// What the Process uses at `now` while this read still stands: its CPU
    /// time had not grown at this read, so it used no CPU and moved no data
    /// then, and it keeps this read's footprint and threads.
    fn resting_values(&self, clock: &CpuClock, now: Instant) -> Values {
        Values {
            cpu_percent: clock.percent(Some(self), self.cpu_ticks, now),
            memory_bytes: self.rusage.map_or(
                Value::Unavailable(Unavailable::NeedsEarlierSample),
                |rusage| Value::Available(rusage.footprint_bytes as f64),
            ),
            disk_read: Value::Available(0.0),
            disk_write: Value::Available(0.0),
            threads: self.threads.clone(),
        }
    }

    /// Whether to read the Process at `now`: on every Sample while it is
    /// busy, and once in [`IDLE_READ_INTERVAL`] while it is idle.
    fn due(&self, now: Instant) -> bool {
        !self.idle(now) || now.duration_since(self.read_at) >= IDLE_READ_INTERVAL
    }
}

/// What one Sample learned of a Process's task info.
enum TaskInfo {
    /// Read at this Sample.
    Read(Task),
    /// Not read: the Process is idle and its newest read still stands
    /// ([`Known::resting`]).
    Resting,
    /// macOS refused it (`NeedsHelper`: only the Helper can read the
    /// usage), or failed.
    Missing(Unavailable),
}

/// What a Sample says a Process uses.
struct Values {
    cpu_percent: Value<f64>,
    memory_bytes: Value<f64>,
    disk_read: Value<f64>,
    disk_write: Value<f64>,
    threads: Value<f64>,
}

impl Values {
    /// Every value unavailable for `reason`.
    fn unavailable(reason: &Unavailable) -> Self {
        let value = || Value::Unavailable(reason.clone());
        Self {
            cpu_percent: value(),
            memory_bytes: value(),
            disk_read: value(),
            disk_write: value(),
            threads: value(),
        }
    }
}

/// A Process's memory footprint and the bytes it has read from and written
/// to disk since it started, from one `proc_pid_rusage` call.
#[derive(Clone, Copy)]
struct Rusage {
    footprint_bytes: u64,
    disk_read_bytes: u64,
    disk_write_bytes: u64,
    /// When it was read.
    read_at: Instant,
}

/// What a Process runs. It stays the same until the Process runs another
/// program (`exec`), which changes its PID version, so ChiBeChi looks it up
/// again only then. A short name is no key: two programs can share its 16
/// characters.
struct Program {
    /// The PID version the program was read under, or why ChiBeChi could not
    /// be sure which Process it read.
    pid_version: Value<u32>,
    name: String,
    path: Value<String>,
    volume: Value<ProgramVolume>,
    /// macOS sets it when the Process starts, so it is read once too.
    responsible_pid: Value<u32>,
    /// The same for the whole life of the Process, so it is read once too.
    started_at: Value<Timestamp>,
}

impl ProcessReader {
    pub(super) fn new() -> Self {
        Self {
            gpu_times: GpuTimeReader::new(),
            clock: CpuClock {
                nanos_per_tick: nanos_per_tick(),
            },
            known: FxHashMap::default(),
            users: HashMap::new(),
            // SAFETY: no preconditions; geteuid always succeeds.
            own_uid: unsafe { libc::geteuid() },
            helper: Client::new(),
            traffic: TrafficReader::new(),
        }
    }

    /// Every running Process, or why macOS gave no list, for the Sample at
    /// `timestamp`.
    pub(super) fn read(&mut self, timestamp: Timestamp) -> Value<Vec<Process>> {
        let pids = match all_pids() {
            Ok(pids) => pids,
            Err(reason) => return Value::Unavailable(reason),
        };
        let now = Instant::now();
        let gpu_times = self.gpu_times.read();
        let traffic = self.traffic.read();
        let mut processes = Vec::with_capacity(pids.len());
        // The places in `processes` of those whose usage macOS refused this
        // app, so the Helper may read it.
        let mut refused = Vec::new();
        for pid in pids {
            let entry = self.known.entry(pid);
            let earlier = match &entry {
                Entry::Occupied(known) => Some(known.get()),
                Entry::Vacant(_) => None,
            };
            // A Process with no info has ended since the list was made.
            let Some((version, brief, task)) = read_info(pid, earlier, now) else {
                continue;
            };
            let known = match entry {
                Entry::Occupied(known) if known.get().is_unchanged(&version, &brief) => {
                    known.into_mut()
                }
                entry => {
                    let looked_up = Known::look_up(pid, version, &brief, &mut self.users, now);
                    match entry {
                        // A changed Process may still be the one measured
                        // before: `Used::started_at` tells.
                        Entry::Occupied(known) => {
                            let known = known.into_mut();
                            let earlier = mem::replace(known, looked_up);
                            known.usage = earlier.usage;
                            known
                        }
                        Entry::Vacant(unknown) => unknown.insert(looked_up),
                    }
                }
            };
            known.seen_at = now;
            known.refused = matches!(task, TaskInfo::Missing(Unavailable::NeedsHelper));
            let values = match (task, &known.usage) {
                (TaskInfo::Read(task), _) => {
                    let (values, used) =
                        task.measure(pid, known.usage.as_ref().ok(), &self.clock, now, timestamp);
                    known.usage = Ok(used);
                    values
                }
                (TaskInfo::Resting, Ok(used)) => used.resting_values(&self.clock, now),
                (TaskInfo::Resting, Err(reason)) => Values::unavailable(reason),
                (TaskInfo::Missing(reason), _) => {
                    let values = Values::unavailable(&reason);
                    if known.refused {
                        refused.push(processes.len());
                    } else {
                        known.usage = Err(reason);
                    }
                    values
                }
            };
            let idle_read_at = match &known.usage {
                Ok(used) if used.read_less_often(now) => Some(used.read_in),
                _ => None,
            };
            let (download, upload) = traffic.speeds(pid, brief.uid);
            let program = &known.program;
            processes.push(Process {
                pid,
                pid_version: program.pid_version.clone(),
                name: program.name.clone(),
                user: known.user.clone(),
                protected: Value::Available(brief.uid != self.own_uid),
                volume: program.volume.clone(),
                path: program.path.clone(),
                suspended: Value::Available(brief.suspended),
                parent_pid: Value::Available(brief.parent_pid),
                responsible_pid: program.responsible_pid.clone(),
                started_at: program.started_at.clone(),
                cpu_percent: values.cpu_percent,
                memory_bytes: values.memory_bytes,
                gpu_percent: gpu_times.percent(pid),
                disk_read_bytes_per_second: values.disk_read,
                disk_write_bytes_per_second: values.disk_write,
                threads: values.threads,
                download_bytes_per_second: download,
                upload_bytes_per_second: upload,
                idle_read_at,
                gpu_idle: gpu_times.idle(pid),
            });
        }
        if self.known.len() != processes.len() {
            self.known.retain(|_, known| known.seen_at == now);
        }
        self.read_through_helper(&mut processes, &refused, now, timestamp);
        Value::Available(processes)
    }

    /// Whether [`ProcessReader::read`] reads each Process's network use.
    pub(super) fn watch_traffic(&mut self, watch: bool) {
        self.traffic.watch(watch);
    }

    /// Asks the Helper for the usage that macOS refused this app, for the
    /// Processes at the places `refused` in `processes`, and fills it in. A
    /// Process the Helper does not answer for keeps "needs the Helper"
    /// (Limited Mode).
    fn read_through_helper(
        &mut self,
        processes: &mut [Process],
        refused: &[usize],
        now: Instant,
        timestamp: Timestamp,
    ) {
        let pids: Vec<u32> = refused.iter().map(|&at| processes[at].pid).collect();
        let mut usages = if pids.is_empty() {
            HashMap::new()
        } else {
            self.helper.read_usage(&pids).unwrap_or_default()
        };
        for &at in refused {
            let process = &mut processes[at];
            let Some(known) = self.known.get_mut(&process.pid) else {
                continue;
            };
            let values = match usages.remove(&process.pid) {
                Some(Ok(usage)) => {
                    let earlier = known.usage.as_ref().ok();
                    let (values, used) =
                        measure_helper(usage, earlier, &self.clock, now, timestamp);
                    known.usage = Ok(used);
                    values
                }
                Some(Err(reason)) => {
                    let values = Values::unavailable(&reason);
                    known.usage = Err(reason);
                    values
                }
                None => {
                    known.usage = Err(Unavailable::NeedsHelper);
                    continue;
                }
            };
            process.cpu_percent = values.cpu_percent;
            process.memory_bytes = values.memory_bytes;
            process.disk_read_bytes_per_second = values.disk_read;
            process.disk_write_bytes_per_second = values.disk_write;
            process.threads = values.threads;
        }
    }
}

/// The clock of the CPU times macOS gives.
struct CpuClock {
    /// Nanoseconds per tick of the Mach clock, the unit of CPU times (125/3
    /// on Apple Silicon, so ticks are not nanoseconds).
    nanos_per_tick: Result<f64, Unavailable>,
}

impl CpuClock {
    /// CPU use since the `earlier` read of the same Process (the previous
    /// Sample, unless the Process was idle), where 100 is one core busy.
    fn percent(&self, earlier: Option<&Used>, cpu_ticks: u64, now: Instant) -> Value<f64> {
        let nanos_per_tick = match &self.nanos_per_tick {
            Ok(nanos_per_tick) => *nanos_per_tick,
            Err(reason) => return Value::Unavailable(reason.clone()),
        };
        let Some(earlier) = earlier else {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        };
        let elapsed_nanos = now.duration_since(earlier.read_at).as_nanos() as f64;
        if cpu_ticks < earlier.cpu_ticks || elapsed_nanos <= 0.0 {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        let busy_nanos = (cpu_ticks - earlier.cpu_ticks) as f64 * nanos_per_tick;
        Value::Available(busy_nanos / elapsed_nanos * 100.0)
    }
}

/// What the Helper's `usage` of a Process says it uses, measured since the
/// `earlier` read, and what to remember of it.
fn measure_helper(
    usage: Usage,
    earlier: Option<&Used>,
    clock: &CpuClock,
    now: Instant,
    timestamp: Timestamp,
) -> (Values, Used) {
    let earlier = earlier.filter(|used| used.started_at == usage.started_at);
    let values = Values {
        cpu_percent: clock.percent(earlier, usage.cpu_ticks, now),
        memory_bytes: Value::Available(usage.footprint_bytes as f64),
        // The Helper's reply has no disk totals.
        disk_read: Value::Unavailable(Unavailable::NeedsHelper),
        disk_write: Value::Unavailable(Unavailable::NeedsHelper),
        threads: usage.threads.clone(),
    };
    let used = Used {
        started_at: usage.started_at,
        cpu_ticks: usage.cpu_ticks,
        rusage: None,
        threads: usage.threads,
        read_at: now,
        read_in: timestamp,
        grew_at: Used::grew_at(earlier, usage.cpu_ticks, now),
    };
    (values, used)
}

/// The PID version, short name and user of the Process `pid`, and what this
/// Sample learns of its task info, or `None` when the Process has ended.
///
/// The PID version is checked or read on every Sample, never assumed: a
/// Process Action names its Process with it.
fn read_info(
    pid: u32,
    earlier: Option<&Known>,
    now: Instant,
) -> Option<(Value<u32>, Brief, TaskInfo)> {
    earlier
        .and_then(|earlier| read_known(pid, earlier, now))
        .or_else(|| read_new(pid))
}

/// [`read_info`] in one call, for a Process known from the previous Sample:
/// the kernel gives the details only while the PID version is still the
/// `earlier` one. `None` when it is not, when the Process has ended, or when
/// its user changed, so [`read_new`] must look.
///
/// macOS refuses task info by user. So when it refused this Process in the
/// previous Sample and the Process still runs as the same user, ChiBeChi does
/// not ask again. While the Process rests (at `now`), its task info is not
/// read either.
fn read_known(pid: u32, earlier: &Known, now: Instant) -> Option<(Value<u32>, Brief, TaskInfo)> {
    let version = *earlier.program.pid_version.available()?;
    let unread = if earlier.refused {
        Some(TaskInfo::Missing(Unavailable::NeedsHelper))
    } else {
        earlier.resting(now).then_some(TaskInfo::Resting)
    };
    let (brief, task) = match unread {
        Some(unread) => {
            // SAFETY: all zeros is a valid `proc_bsdshortinfo`.
            let mut info: libc::proc_bsdshortinfo = unsafe { mem::zeroed() };
            pid_info_at_version(pid, version, libc::PROC_PIDT_SHORTBSDINFO, &mut info).ok()?;
            (Brief::from(info), unread)
        }
        None => {
            // SAFETY: all zeros is a valid `proc_taskallinfo`.
            let mut info: libc::proc_taskallinfo = unsafe { mem::zeroed() };
            pid_info_at_version(pid, version, libc::PROC_PIDTASKALLINFO, &mut info).ok()?;
            (Brief::from(info.pbsd), TaskInfo::Read(Task::from(info)))
        }
    };
    (brief.uid == earlier.uid).then_some((Value::Available(version), brief, task))
}

/// [`read_info`] for a Process that is new, or changed since the previous
/// Sample. The PID version is read before the other details, so it is never
/// newer than them.
fn read_new(pid: u32) -> Option<(Value<u32>, Brief, TaskInfo)> {
    let version = pid_version(pid);
    // SAFETY: all zeros is a valid `proc_taskallinfo`.
    let mut info: libc::proc_taskallinfo = unsafe { mem::zeroed() };
    match pid_info(pid, libc::PROC_PIDTASKALLINFO, &mut info) {
        Ok(()) => Some((
            version,
            Brief::from(info.pbsd),
            TaskInfo::Read(Task::from(info)),
        )),
        Err(reason) => Some((
            version,
            Brief::from(short_info(pid)?),
            TaskInfo::Missing(reason),
        )),
    }
}

/// Nanoseconds per tick of the Mach clock (125/3 on Apple Silicon, so ticks
/// are not nanoseconds).
pub(super) fn nanos_per_tick() -> Result<f64, Unavailable> {
    let mut timebase = mach_timebase_info_data_t::default();
    // SAFETY: `timebase` is a valid `mach_timebase_info` to fill in.
    let result = unsafe { mach_timebase_info(&mut timebase) };
    if result == KERN_SUCCESS && timebase.denom != 0 {
        Ok(f64::from(timebase.numer) / f64::from(timebase.denom))
    } else {
        Err(Unavailable::MacOsError(format!(
            "mach_timebase_info returned {result}"
        )))
    }
}

impl Program {
    fn look_up(pid: u32, short_name: [c_char; libc::MAXCOMLEN]) -> Self {
        let path = executable_path(pid);
        // The short name is cut at 15 characters, so the file name is better.
        let name = match &path {
            Value::Available(path) => Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            Value::Unavailable(_) => None,
        }
        .unwrap_or_else(|| c_string(&short_name));
        let volume = match &path {
            Value::Available(path) => program_volume(path),
            Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
        };
        Self {
            pid_version: Value::Unavailable(Unavailable::NeedsEarlierSample),
            name,
            path,
            volume,
            responsible_pid: responsible_pid(pid),
            started_at: start_time(pid),
        }
    }
}

/// The short name of a Process, the user it runs as, its parent and whether
/// it is Suspended, which macOS gives for every Process.
struct Brief {
    short_name: [c_char; libc::MAXCOMLEN],
    uid: libc::uid_t,
    parent_pid: u32,
    suspended: bool,
}

impl From<libc::proc_bsdshortinfo> for Brief {
    fn from(info: libc::proc_bsdshortinfo) -> Self {
        Self {
            short_name: info.pbsi_comm,
            uid: info.pbsi_uid,
            parent_pid: info.pbsi_ppid,
            suspended: info.pbsi_status == libc::SSTOP,
        }
    }
}

impl From<libc::proc_bsdinfo> for Brief {
    fn from(info: libc::proc_bsdinfo) -> Self {
        Self {
            short_name: info.pbi_comm,
            uid: info.pbi_uid,
            parent_pid: info.pbi_ppid,
            suspended: info.pbi_status == libc::SSTOP,
        }
    }
}

/// What the task info of a Process says, which macOS gives only for the
/// user's own Processes.
struct Task {
    /// When the Process started, in microseconds since the Unix epoch.
    started_at: u64,
    cpu_ticks: u64,
    threads: f64,
}

impl Task {
    /// What this read of the Process `pid` says it uses, measured since the
    /// `earlier` read, and what to remember of it.
    fn measure(
        &self,
        pid: u32,
        earlier: Option<&Used>,
        clock: &CpuClock,
        now: Instant,
        timestamp: Timestamp,
    ) -> (Values, Used) {
        let earlier = earlier.filter(|used| used.started_at == self.started_at);
        let earlier_rusage = earlier.and_then(|used| used.rusage);
        let (rusage, disk_read, disk_write) = match (earlier, earlier_rusage) {
            // A Process's own memory and disk use change only while it runs,
            // so one that used no CPU since the previous Sample keeps its
            // footprint and moved no data, without a new call. (Checked on
            // macOS 27.3: over one second, none of ~630 Processes that used
            // no CPU changed footprint.)
            (Some(earlier), Some(rusage)) if earlier.cpu_ticks == self.cpu_ticks => {
                (Ok(rusage), Value::Available(0.0), Value::Available(0.0))
            }
            _ => match Rusage::read(pid, now) {
                Ok(rusage) => (
                    Ok(rusage),
                    rusage.per_second(earlier_rusage, |r| r.disk_read_bytes),
                    rusage.per_second(earlier_rusage, |r| r.disk_write_bytes),
                ),
                Err(reason) => (
                    Err(reason.clone()),
                    Value::Unavailable(reason.clone()),
                    Value::Unavailable(reason),
                ),
            },
        };
        let values = Values {
            cpu_percent: clock.percent(earlier, self.cpu_ticks, now),
            memory_bytes: match &rusage {
                Ok(rusage) => Value::Available(rusage.footprint_bytes as f64),
                Err(reason) => Value::Unavailable(reason.clone()),
            },
            disk_read,
            disk_write,
            threads: Value::Available(self.threads),
        };
        let used = Used {
            started_at: self.started_at,
            cpu_ticks: self.cpu_ticks,
            rusage: rusage.ok(),
            threads: Value::Available(self.threads),
            read_at: now,
            read_in: timestamp,
            grew_at: Used::grew_at(earlier, self.cpu_ticks, now),
        };
        (values, used)
    }
}

impl From<libc::proc_taskallinfo> for Task {
    fn from(info: libc::proc_taskallinfo) -> Self {
        Self {
            started_at: info.pbsd.pbi_start_tvsec * 1_000_000 + info.pbsd.pbi_start_tvusec,
            cpu_ticks: info.ptinfo.pti_total_user + info.ptinfo.pti_total_system,
            threads: f64::from(info.ptinfo.pti_threadnum),
        }
    }
}

impl Rusage {
    /// Reads the resource usage of `pid` at `now`: its memory footprint (the
    /// memory only this Process uses, compressed memory included, as in
    /// Activity Monitor's Memory column) and its disk totals.
    fn read(pid: u32, now: Instant) -> Result<Self, Unavailable> {
        // SAFETY: all zeros is a valid `rusage_info_v2`.
        let mut usage: libc::rusage_info_v2 = unsafe { mem::zeroed() };
        // SAFETY: `usage` is a `rusage_info_v2`, as RUSAGE_INFO_V2 expects.
        let result = unsafe {
            libc::proc_pid_rusage(pid as c_int, libc::RUSAGE_INFO_V2, (&raw mut usage).cast())
        };
        if result != 0 {
            return Err(os_error("proc_pid_rusage"));
        }
        Ok(Self {
            footprint_bytes: usage.ri_phys_footprint,
            disk_read_bytes: usage.ri_diskio_bytesread,
            disk_write_bytes: usage.ri_diskio_byteswritten,
            read_at: now,
        })
    }

    /// How much the total that `count` picks grew each second since the
    /// `earlier` read of the same Process.
    fn per_second(self, earlier: Option<Rusage>, count: impl Fn(&Rusage) -> u64) -> Value<f64> {
        let Some(earlier) = earlier else {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        };
        let seconds = self.read_at.duration_since(earlier.read_at).as_secs_f64();
        let (current, then) = (count(&self), count(&earlier));
        if current < then || seconds <= 0.0 {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        Value::Available((current - then) as f64 / seconds)
    }
}

/// The PID version, when the reads `before` and `after` a Process's other
/// details agree, so every detail belongs to that one Process. Otherwise a
/// Process Action cannot name it until the next Sample.
fn same_version(before: Value<u32>, after: Value<u32>) -> Value<u32> {
    match (before, after) {
        (Value::Available(before), Value::Available(after)) if before == after => {
            Value::Available(before)
        }
        (Value::Unavailable(reason), _) | (_, Value::Unavailable(reason)) => {
            Value::Unavailable(reason)
        }
        _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
    }
}

unsafe extern "C" {
    /// The PID of the Process that macOS holds responsible for `pid`, or -1
    /// with `errno` set. Private, in libSystem; Activity Monitor uses it too.
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

/// The PID of the Process that macOS holds responsible for `pid`: the App
/// that started it or asked for it, or `pid` itself.
fn responsible_pid(pid: u32) -> Value<u32> {
    // SAFETY: no preconditions; it only reads the PID.
    let responsible = unsafe { responsibility_get_pid_responsible_for_pid(pid as libc::pid_t) };
    match u32::try_from(responsible) {
        Ok(responsible) => Value::Available(responsible),
        Err(_) => Value::Unavailable(os_error("responsibility_get_pid_responsible_for_pid")),
    }
}

/// When the Process started. `exec` keeps it, unlike the PID version
/// (checked on macOS 27.3).
fn start_time(pid: u32) -> Value<Timestamp> {
    // SAFETY: all zeros is a valid `proc_bsdinfo`.
    let mut info: libc::proc_bsdinfo = unsafe { mem::zeroed() };
    match pid_info(pid, libc::PROC_PIDTBSDINFO, &mut info) {
        Ok(()) => Value::Available(Timestamp::from(
            UNIX_EPOCH
                + Duration::from_secs(info.pbi_start_tvsec)
                + Duration::from_micros(info.pbi_start_tvusec),
        )),
        Err(reason) => Value::Unavailable(reason),
    }
}

/// The path of the program file that `pid` runs, from the file itself, not
/// from how the program was started: macOS has already followed symlinks,
/// `..`, letter case and firmlinks (checked on macOS 27.3).
fn executable_path(pid: u32) -> Value<String> {
    let mut buffer = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buffer` has `buffer.len()` writable bytes.
    let length = unsafe {
        libc::proc_pidpath(
            pid as c_int,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if length <= 0 {
        return Value::Unavailable(os_error("proc_pidpath"));
    }
    buffer.truncate(length as usize);
    Value::Available(String::from_utf8_lossy(&buffer).into_owned())
}

/// Where macOS mounts the Preboot volume. Its cryptexes are grafted into it,
/// so `fstatfs` reports this volume for them.
const PREBOOT: &str = "/System/Volumes/Preboot";

/// The only cryptexes that ship with macOS. Their folder,
/// `/System/Volumes/Preboot/Cryptexes`, is writable by every user, but
/// these two are root's and cannot be removed or renamed.
const CRYPTEXES: [&str; 2] = [
    "/System/Volumes/Preboot/Cryptexes/OS/",
    "/System/Volumes/Preboot/Cryptexes/App/",
];

/// The kind of volume that holds the program file at `path`, as
/// [`executable_path`] gives it. The sealed system volume is the read-only
/// one mounted on `/`; firmlinked folders such as `/usr/local` are on the
/// data volume (checked on macOS 27.3).
fn program_volume(path: &str) -> Value<ProgramVolume> {
    // Not opening files elsewhere also keeps a slow network volume from
    // holding up the Sample.
    if !SYSTEM_FOLDERS.iter().any(|folder| path.starts_with(folder)) {
        return Value::Available(ProgramVolume::Other);
    }
    let Ok(c_path) = CString::new(path) else {
        return Value::Unavailable(Unavailable::MacOsError("the path holds a NUL byte".into()));
    };
    // The file is opened, failing on a symlink anywhere in the path, and its
    // volume read from the open file. So a symlink to /sbin swapped in after
    // proc_pidpath cannot lend another file the system volume. O_NONBLOCK
    // keeps a named pipe swapped in from blocking the open.
    // SAFETY: `c_path` is a C string.
    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Value::Unavailable(os_error("open"));
    }
    // SAFETY: `fd` was just opened here and nothing else owns it, so the
    // `OwnedFd` closes it once.
    let file = unsafe { OwnedFd::from_raw_fd(fd) };
    volume_of(&file, path)
}

/// The kind of volume that holds the open `file`, which was opened at
/// `path`. The volume comes from the open file, never from the path alone.
pub(super) fn volume_of(file: &impl AsRawFd, path: &str) -> Value<ProgramVolume> {
    // SAFETY: all zeros is a valid `statfs` to fill in.
    let mut info: libc::statfs = unsafe { mem::zeroed() };
    // SAFETY: `file` is an open descriptor and `info` a `statfs` to fill in.
    if unsafe { libc::fstatfs(file.as_raw_fd(), &mut info) } != 0 {
        return Value::Unavailable(os_error("fstatfs"));
    }
    let mounted_on = c_string(&info.f_mntonname);
    let read_only = info.f_flags & libc::MNT_RDONLY as u32 != 0;
    Value::Available(if mounted_on == "/" && read_only {
        ProgramVolume::System
    } else if mounted_on == PREBOOT && CRYPTEXES.iter().any(|cryptex| path.starts_with(cryptex)) {
        ProgramVolume::Cryptex
    } else {
        ProgramVolume::Other
    })
}

/// The PID of every running Process.
fn all_pids() -> Result<Vec<u32>, Unavailable> {
    // SAFETY: a null buffer asks only for the number of Processes.
    let count = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
    if count <= 0 {
        return Err(os_error("proc_listallpids"));
    }
    // Leave room for Processes that start before the second call.
    let mut pids = vec![0 as c_int; count as usize + 256];
    let size = (pids.len() * size_of::<c_int>()) as c_int;
    // SAFETY: `pids` has `size` writable bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    if count <= 0 {
        return Err(os_error("proc_listallpids"));
    }
    pids.truncate(count as usize);
    Ok(pids.into_iter().map(|pid| pid as u32).collect())
}

fn look_up_user(uid: libc::uid_t) -> String {
    // SAFETY: all zeros is a valid `passwd` to fill in.
    let mut entry: libc::passwd = unsafe { mem::zeroed() };
    let mut buffer = [0 as c_char; 4096];
    let mut found = ptr::null_mut();
    // SAFETY: `entry`, `buffer` (with its length) and `found` are valid for
    // getpwuid_r to write.
    let result = unsafe {
        libc::getpwuid_r(
            uid,
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if result != 0 || found.is_null() || entry.pw_name.is_null() {
        // A user ID with no account, as `ps` shows it.
        return uid.to_string();
    }
    // SAFETY: getpwuid_r succeeded, so `pw_name` is a C string in `buffer`.
    unsafe { std::ffi::CStr::from_ptr(entry.pw_name) }
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A test cannot put a symlink under /usr, and macOS resolves the path of
    // a running Process, so the live suite never reaches this guard. vi is a
    // symlink to vim that ships with macOS.
    #[test]
    fn a_symlink_on_the_system_volume_has_no_volume_not_the_target_volume() {
        assert_eq!(
            program_volume("/usr/bin/vim"),
            Value::Available(ProgramVolume::System)
        );
        assert!(matches!(
            program_volume("/usr/bin/vi"),
            Value::Unavailable(Unavailable::MacOsError(_))
        ));
    }
}
