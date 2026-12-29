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
//! usage as root. A value the Helper does not give (the responsible Process
//! and the start time) stays "needs the Helper" (Limited Mode, ADR 0002).
//!
//! Each call costs kernel time, so the reader makes as few as it can. One
//! call gives the short BSD info of every Process at once, and one tells which
//! PIDs have changed hands or program since the previous Sample
//! ([`ProcessList`]), so the PID version is up to date for every Process on
//! every Sample. Each of the user's own Processes then gets a call for its
//! task info (CPU time, threads), and one for the memory footprint and disk
//! totals only if it ran since the previous Sample. The Helper gets one
//! request for every other Process. A Process that is new or changed has its
//! PID version read before and after its other details.
//!
//! An own Process whose CPU time has not grown for [`IDLE_AFTER`] is idle: its
//! task info is read only once in [`IDLE_READ_INTERVAL`]. The Samples in
//! between keep the values of its newest read and say so
//! (`Process::idle_read_at`). The PID version a Process Action names it by is
//! up to date on every Sample. Its parent, user and Suspended state are as
//! new as the list ([`ProcessList`]).

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::{CString, c_char, c_int};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::ptr;
use std::time::{Duration, Instant, UNIX_EPOCH};

use chibechi_core::{
    DiskTotals, IDLE_AFTER, IDLE_READ_INTERVAL, Process, ProgramVolume, SYSTEM_FOLDERS, Timestamp,
    Unavailable, Value, read_is_due, shortest_gap,
};
use chibechi_helper::Client;
use chibechi_helper::libproc::{
    Usage, os_error, pid_info, pid_info_at_version, resource_usage, short_info,
};
pub(super) use chibechi_helper::libproc::{c_string, pid_version};
use mach2::kern_return::KERN_SUCCESS;
use mach2::mach_time::{mach_timebase_info, mach_timebase_info_data_t};
use rustc_hash::FxHashMap;

use super::gpu::GpuTimeReader;
use super::network::TrafficReader;
use super::process_list::{Brief, ProcessList, micros, short_name};

/// Reads every running Process. Between Samples it remembers what it learned
/// about each Process (its program, user, CPU time, memory and disk totals),
/// to measure CPU and disk use since then and to skip calls whose answer
/// cannot have changed.
pub(super) struct ProcessReader {
    list: ProcessList,
    /// Whether every Sample lists the Processes anew ([`ProcessReader::watch`]).
    watched: bool,
    /// Each Process's GPU time, to measure GPU use since its previous read.
    gpu_times: GpuTimeReader,
    clock: CpuClock,
    /// What the newest Sample learned about each Process, by PID. Each Sample
    /// changes it in place: a new map would copy over 1,000 entries.
    known: FxHashMap<u32, Known>,
    /// The list of an earlier Sample and the number of the read that made it.
    /// The next list takes over its rows, which saves copying the name, user
    /// and path of every Process on every Sample.
    spare: (Vec<Process>, u64),
    /// How many lists this reader has made, which numbers each read.
    reads: u64,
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
    /// The number of the read ([`ProcessReader::reads`]) that looked up the
    /// program and user.
    looked_up_in: u64,
    program: Program,
    /// The short name macOS gave, which changes when the Process runs
    /// another program.
    short_name: [c_char; libc::MAXCOMLEN],
    uid: libc::uid_t,
    /// When it started, as in [`Brief`]. A PID alone can be given to a new
    /// Process once the old one ends.
    started_at: u64,
    user: String,
    /// Whether the kernel tells when the Process changes, so its PID version
    /// stands until then ([`ProcessList::watch`]).
    watched: bool,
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
        read: u64,
    ) -> Self {
        let program = Program::look_up(pid, brief.short_name);
        Self {
            seen_at: now,
            looked_up_in: read,
            program: Program {
                pid_version: same_version(version_before, pid_version(pid)),
                ..program
            },
            short_name: brief.short_name,
            uid: brief.uid,
            started_at: brief.started_at,
            watched: false,
            user: users
                .entry(brief.uid)
                .or_insert_with(|| look_up_user(brief.uid))
                .clone(),
            usage: Err(Unavailable::NeedsEarlierSample),
            refused: false,
        }
    }

    /// A row with what stays the same until the Process is looked up again.
    /// `own_uid` is the user ChiBeChi runs as. The rest is not read yet.
    fn row(&self, pid: u32, own_uid: libc::uid_t) -> Process {
        let program = &self.program;
        Process {
            pid,
            pid_version: program.pid_version.clone(),
            name: program.name.clone(),
            user: self.user.clone(),
            protected: Value::Available(self.uid != own_uid),
            volume: program.volume.clone(),
            path: program.path.clone(),
            suspended: Value::default(),
            parent_pid: Value::default(),
            responsible_pid: program.responsible_pid.clone(),
            started_at: program.started_at.clone(),
            cpu_percent: Value::default(),
            memory_bytes: Value::default(),
            gpu_percent: Value::default(),
            disk_read_bytes_per_second: Value::default(),
            disk_write_bytes_per_second: Value::default(),
            threads: Value::default(),
            download_bytes_per_second: Value::default(),
            upload_bytes_per_second: Value::default(),
            idle_read_at: None,
            gpu_read_less_often: false,
        }
    }

    /// Whether the Process with the PID version `version` that `brief` tells
    /// of is this one, unchanged: the same PID version, short name and user.
    /// Then nothing needs looking up again, which saves calls for nearly
    /// every Process.
    fn is_unchanged(&self, version: &Value<u32>, brief: &Brief) -> bool {
        version.available().is_some() && self.program.pid_version == *version && self.is_as(brief)
    }

    /// Whether `brief` tells of the same short name, user and start time.
    fn is_as(&self, brief: &Brief) -> bool {
        self.short_name == brief.short_name
            && self.uid == brief.uid
            && self.started_at == brief.started_at
    }

    /// Whether the newest read of the Process's usage can still stand at
    /// `now`: the Process is read less often and was read less than
    /// [`IDLE_READ_INTERVAL`] ago. It stands only while it is the same
    /// Process running the same program ([`read_info`] checks).
    fn resting(&self, now: Instant) -> bool {
        self.read_less_often().is_some_and(|used| !used.due(now))
    }

    /// The newest read of the Process's usage, if the Process is read only
    /// once in [`IDLE_READ_INTERVAL`]: it is idle, and that read has all a
    /// Sample keeps from it. The Helper reads its Processes on every Sample.
    fn read_less_often(&self) -> Option<&Used> {
        self.usage
            .as_ref()
            .ok()
            .filter(|used| !self.refused && used.rusage.is_some() && used.idle())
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
    /// it.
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

    /// Whether the Process is idle: this read found that its CPU time had not
    /// grown for [`IDLE_AFTER`]. Time that passed since this read does not
    /// count, because the Process may have worked in it.
    fn idle(&self) -> bool {
        self.read_at.duration_since(self.grew_at) >= shortest_gap(IDLE_AFTER)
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
        !self.idle() || read_is_due(now.duration_since(self.read_at), IDLE_READ_INTERVAL)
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

/// A Process's memory footprint and disk totals, from one `proc_pid_rusage`
/// call of this app or the Helper.
#[derive(Clone, Copy)]
struct Rusage {
    footprint_bytes: u64,
    disk: DiskTotals,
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
            list: ProcessList::new(),
            watched: false,
            gpu_times: GpuTimeReader::new(),
            clock: CpuClock {
                nanos_per_tick: nanos_per_tick(),
            },
            known: FxHashMap::default(),
            spare: (Vec::new(), 0),
            reads: 0,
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
        if let Err(reason) = self.list.read(self.watched) {
            return Value::Unavailable(reason);
        }
        self.reads += 1;
        let now = Instant::now();
        let gpu_times = self.gpu_times.read(self.reads);
        let traffic = self.traffic.read();
        let (spare, spare_read) = mem::take(&mut self.spare);
        let mut spare = spare.into_iter();
        let mut processes = Vec::with_capacity(self.known.len());
        // The places in `processes` of those whose usage macOS refused this
        // app, so the Helper may read it.
        let mut refused = Vec::new();
        for listed in self.list.processes() {
            let pid = listed.pid;
            let entry = self.known.entry(pid);
            let earlier = match &entry {
                Entry::Occupied(known) => Some(known.get()),
                Entry::Vacant(_) => None,
            };
            // A Process with no info has ended since the list was made.
            let Some(Info {
                version,
                brief,
                task,
                watched,
            }) = read_info(&self.list, listed, earlier, now)
            else {
                continue;
            };
            let known = match entry {
                Entry::Occupied(known) if known.get().is_unchanged(&version, &brief) => {
                    known.into_mut()
                }
                entry => {
                    let users = &mut self.users;
                    let looked_up = Known::look_up(pid, version, &brief, users, now, self.reads);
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
            known.watched = watched;
            known.refused = matches!(task, TaskInfo::Missing(Unavailable::NeedsHelper));
            // A Process looked up before the spare list was made has a row in
            // it that is still right. Both lists have the same order, so the
            // rows passed over are of Processes that ended or changed.
            let mut row = (known.looked_up_in <= spare_read)
                .then(|| spare.find(|row| row.pid == pid))
                .flatten()
                .filter(|row| row.pid_version == known.program.pid_version)
                .unwrap_or_else(|| known.row(pid, self.own_uid));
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
            let idle_read_at = known.read_less_often().map(|used| used.read_in);
            let (download, upload) = traffic.speeds(pid, brief.uid);
            row.suspended = Value::Available(brief.suspended);
            row.parent_pid = Value::Available(brief.parent_pid);
            row.cpu_percent = values.cpu_percent;
            row.memory_bytes = values.memory_bytes;
            row.gpu_percent = gpu_times.percent(pid, known.looked_up_in);
            row.disk_read_bytes_per_second = values.disk_read;
            row.disk_write_bytes_per_second = values.disk_write;
            row.threads = values.threads;
            row.download_bytes_per_second = download;
            row.upload_bytes_per_second = upload;
            row.idle_read_at = idle_read_at;
            row.gpu_read_less_often = gpu_times.read_less_often(pid);
            processes.push(row);
        }
        if self.known.len() != processes.len() {
            self.known.retain(|_, known| known.seen_at == now);
        }
        self.read_through_helper(&mut processes, &refused, now, timestamp);
        Value::Available(processes)
    }

    /// Takes back the list of the read before the newest one, for its rows.
    pub(super) fn reuse(&mut self, processes: Vec<Process>) {
        self.spare = (processes, self.reads.saturating_sub(1));
    }

    /// Whether every [`ProcessReader::read`] lists the Processes and reads
    /// their GPU use anew.
    pub(super) fn watch(&mut self, watch: bool) {
        self.watched = watch;
        self.gpu_times.watch(watch);
    }

    /// Has the next reads show what a Process Action that was just sent does
    /// ([`ProcessList::expect_changes`]).
    pub(super) fn expect_changes(&mut self) {
        self.list.expect_changes();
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
    let disk = DiskTotals {
        read_bytes: usage.disk_read_bytes,
        written_bytes: usage.disk_written_bytes,
        at: now,
    };
    let earlier_rusage = earlier.and_then(|used| used.rusage);
    let (disk_read, disk_write) = disk.speeds_since(earlier_rusage.map(|r| r.disk));
    let values = Values {
        cpu_percent: clock.percent(earlier, usage.cpu_ticks, now),
        memory_bytes: Value::Available(usage.footprint_bytes as f64),
        disk_read,
        disk_write,
        threads: usage.threads.clone(),
    };
    let used = Used {
        started_at: usage.started_at,
        cpu_ticks: usage.cpu_ticks,
        rusage: Some(Rusage {
            footprint_bytes: usage.footprint_bytes,
            disk,
        }),
        threads: usage.threads,
        read_at: now,
        read_in: timestamp,
        grew_at: Used::grew_at(earlier, usage.cpu_ticks, now),
    };
    (values, used)
}

/// What this Sample learned of one Process.
struct Info {
    version: Value<u32>,
    brief: Brief,
    task: TaskInfo,
    /// As [`Known::watched`].
    watched: bool,
}

/// What this Sample learns of the `listed` Process, or `None` when it has
/// ended.
///
/// A Process Action names its Process with the PID version, so that is never
/// assumed: it stands only while the kernel tells of no change.
fn read_info(
    list: &ProcessList,
    listed: Brief,
    earlier: Option<&Known>,
    now: Instant,
) -> Option<Info> {
    earlier
        .filter(|known| known.watched && !list.may_have_changed(listed.pid) && known.is_as(&listed))
        .and_then(|known| read_known(listed, known, now))
        .or_else(|| {
            let watched = list.watch(listed.pid);
            read_new(listed, watched)
        })
}

/// [`read_info`] for a Process that has not changed since the `earlier`
/// Sample. `None` when it has since the list was made, so [`read_new`] must
/// look.
///
/// macOS refuses task info by user. So when it refused this Process in the
/// previous Sample, ChiBeChi does not ask again. While the Process rests (at
/// `now`), its task info is not read either.
fn read_known(listed: Brief, earlier: &Known, now: Instant) -> Option<Info> {
    let version = *earlier.program.pid_version.available()?;
    let task = if earlier.refused {
        TaskInfo::Missing(Unavailable::NeedsHelper)
    } else if earlier.resting(now) {
        TaskInfo::Resting
    } else {
        // SAFETY: all zeros is a valid `proc_taskinfo`.
        let mut info: libc::proc_taskinfo = unsafe { mem::zeroed() };
        pid_info_at_version(listed.pid, version, libc::PROC_PIDTASKINFO, &mut info).ok()?;
        TaskInfo::Read(Task::new(listed.started_at, &info))
    };
    Some(Info {
        version: Value::Available(version),
        brief: listed,
        task,
        watched: true,
    })
}

/// [`read_info`] for a Process that is new, or changed since the previous
/// Sample. The PID version is read before the other details, so it is never
/// newer than them.
fn read_new(listed: Brief, watched: bool) -> Option<Info> {
    let pid = listed.pid;
    let version = pid_version(pid);
    // SAFETY: all zeros is a valid `proc_taskallinfo`.
    let mut info: libc::proc_taskallinfo = unsafe { mem::zeroed() };
    let (brief, task) = match pid_info(pid, libc::PROC_PIDTASKALLINFO, &mut info) {
        Ok(()) => {
            let brief = Brief {
                pid,
                short_name: short_name(&info.pbsd.pbi_comm),
                uid: info.pbsd.pbi_uid,
                parent_pid: info.pbsd.pbi_ppid,
                suspended: info.pbsd.pbi_status == libc::SSTOP,
                started_at: micros(info.pbsd.pbi_start_tvsec, info.pbsd.pbi_start_tvusec),
            };
            let task = Task::new(brief.started_at, &info.ptinfo);
            (brief, TaskInfo::Read(task))
        }
        Err(reason) => {
            let info = short_info(pid)?;
            let brief = Brief {
                pid,
                short_name: short_name(&info.pbsi_comm),
                uid: info.pbsi_uid,
                parent_pid: info.pbsi_ppid,
                suspended: info.pbsi_status == libc::SSTOP,
                // The short info has none. When the PID went to another
                // Process since the list was made, the next list differs, so
                // the Process is looked at again.
                started_at: listed.started_at,
            };
            (brief, TaskInfo::Missing(reason))
        }
    };
    Some(Info {
        version,
        brief,
        task,
        watched,
    })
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

/// What the task info of a Process says, which macOS gives only for the
/// user's own Processes.
struct Task {
    /// When the Process started, in microseconds since the Unix epoch.
    started_at: u64,
    cpu_ticks: u64,
    threads: f64,
}

impl Task {
    fn new(started_at: u64, info: &libc::proc_taskinfo) -> Self {
        Self {
            started_at,
            cpu_ticks: info.pti_total_user + info.pti_total_system,
            threads: f64::from(info.pti_threadnum),
        }
    }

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
                Ok(rusage) => {
                    let (read, write) = rusage.disk.speeds_since(earlier_rusage.map(|r| r.disk));
                    (Ok(rusage), read, write)
                }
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

impl Rusage {
    /// Reads the resource usage of `pid` at `now`: its memory footprint (the
    /// memory only this Process uses, compressed memory included, as in
    /// Activity Monitor's Memory column) and its disk totals.
    fn read(pid: u32, now: Instant) -> Result<Self, Unavailable> {
        let usage = resource_usage(pid)?;
        Ok(Self {
            footprint_bytes: usage.ri_phys_footprint,
            disk: DiskTotals {
                read_bytes: usage.ri_diskio_bytesread,
                written_bytes: usage.ri_diskio_byteswritten,
                at: now,
            },
        })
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

    const CLOCK: CpuClock = CpuClock {
        nanos_per_tick: Ok(1.0),
    };

    /// What the Helper read of a Process that started at `started_at`, that
    /// has used no CPU since, and has read and written these bytes.
    fn helper_usage(started_at: u64, read: u64, written: u64) -> Usage {
        Usage {
            started_at,
            cpu_ticks: 500,
            footprint_bytes: 1_000_000,
            disk_read_bytes: read,
            disk_written_bytes: written,
            threads: Value::Available(3.0),
        }
    }

    /// The disk speeds the Helper's `second` read gives, 2 seconds after its
    /// `first`, and what is kept of the second.
    fn helper_disk_speeds(first: Usage, second: Usage) -> ((Value<f64>, Value<f64>), Used) {
        let now = Instant::now();
        let in_sample = Timestamp::from(UNIX_EPOCH);
        let (values, used) = measure_helper(first, None, &CLOCK, now, in_sample);
        // One read gives a total, never a speed.
        let unmeasured = Value::Unavailable(Unavailable::NeedsEarlierSample);
        assert_eq!(values.disk_read, unmeasured);
        assert_eq!(values.disk_write, unmeasured);
        let later = now + Duration::from_secs(2);
        let (values, used) = measure_helper(second, Some(&used), &CLOCK, later, in_sample);
        ((values.disk_read, values.disk_write), used)
    }

    #[test]
    fn two_reads_of_the_helper_give_the_disk_speeds_of_the_same_process_only() {
        let first = || helper_usage(7, 1_000, 50_000);

        let (speeds, _) = helper_disk_speeds(first(), helper_usage(7, 5_000, 250_000));
        assert_eq!(
            speeds,
            (Value::Available(2_000.0), Value::Available(100_000.0))
        );

        // The PID went to a Process that started later.
        let (speeds, _) = helper_disk_speeds(first(), helper_usage(8, 5_000, 250_000));
        let unmeasured = || Value::Unavailable(Unavailable::NeedsEarlierSample);
        assert_eq!(speeds, (unmeasured(), unmeasured()));
    }

    #[test]
    fn only_a_process_the_app_reads_itself_is_read_less_often_while_idle() {
        let pid = std::process::id();
        let brief = Brief {
            pid,
            short_name: [0; libc::MAXCOMLEN],
            uid: 0,
            parent_pid: 1,
            suspended: false,
            started_at: 0,
        };
        let (_, idle) = helper_disk_speeds(helper_usage(7, 0, 0), helper_usage(7, 0, 0));
        assert!(idle.idle());
        let now = Instant::now();
        let mut known = Known::look_up(pid, pid_version(pid), &brief, &mut HashMap::new(), now, 1);
        known.usage = Ok(idle);

        // macOS refused it to the app, so the Helper reads it on every Sample.
        known.refused = true;
        assert!(known.read_less_often().is_none());
        known.refused = false;
        assert!(known.read_less_often().is_some());
    }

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
