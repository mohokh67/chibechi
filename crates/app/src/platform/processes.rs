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
//! Each call costs kernel time, so the reader makes as few as it can. For
//! each of the user's own Processes it makes one task-and-BSD info call (name,
//! user, parent, run state, start time, CPU time, threads), plus a resource
//! usage call for the memory footprint and disk totals only if the Process
//! ran since the previous Sample. For every other Process it reads only the
//! short BSD info, and asks the Helper for all of them in one request. The
//! PID version is read for every Process on every Sample, and read again
//! after the other details only for a Process that looks new or changed.
//!
//! An own Process whose CPU time has not grown for [`IDLE_READ_INTERVAL`] is
//! idle: its task info is read only once in that time, and on the Samples in
//! between only its PID version and BSD info, in one call. Those Samples keep
//! the values of its newest read and say so (`Process::idle_read_at`). So its
//! name, user, parent and Suspended state, and the PID version a Process
//! Action names it by, are read on every Sample.

use std::collections::HashMap;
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
use chibechi_helper::libproc::{Usage, os_error, pid_info, short_info};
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
    /// Nanoseconds per tick of the Mach clock, the unit of CPU times (125/3
    /// on Apple Silicon, so ticks are not nanoseconds).
    nanos_per_tick: Result<f64, Unavailable>,
    /// What the previous Sample learned about each Process, by PID.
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
    /// The newest read of the Process's usage, when it can still stand at
    /// `now`: the Process is read less often and was read less than
    /// [`IDLE_READ_INTERVAL`] ago. It stands only while the Process keeps its
    /// PID version and user, so it is the same Process running the same
    /// program ([`read_info`] checks).
    fn resting(&self, now: Instant) -> Option<&Used> {
        let used = self.usage.as_ref().ok()?;
        (used.read_less_often(now) && !used.due(now)).then_some(used)
    }
}

/// What a Process had used at its newest read.
#[derive(Clone)]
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
    /// Not read: the Process is idle and its newest read, this one, still
    /// stands ([`Known::resting`]).
    Resting(Used),
    /// macOS refused it (`NeedsHelper`: only the Helper can read the
    /// usage), or failed.
    Missing(Unavailable),
}

/// A running Process, with what this app read about it, before the Helper
/// fills in what macOS refused.
struct Found {
    pid: u32,
    pid_version: Value<u32>,
    brief: Brief,
    program: Program,
    user: String,
    task: TaskInfo,
    /// What it had used by the previous Sample, if that was read.
    earlier: Option<Used>,
}

impl Found {
    /// Whether macOS refused its task info to this app, so the Helper may
    /// read its usage.
    fn refused(&self) -> bool {
        matches!(self.task, TaskInfo::Missing(Unavailable::NeedsHelper))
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
    /// The PID version the program was read under, or `None` when ChiBeChi
    /// could not be sure which Process it read.
    pid_version: Option<u32>,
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
        let mut timebase = mach_timebase_info_data_t::default();
        // SAFETY: `timebase` is a valid `mach_timebase_info` to fill in.
        let result = unsafe { mach_timebase_info(&mut timebase) };
        let nanos_per_tick = if result == KERN_SUCCESS && timebase.denom != 0 {
            Ok(f64::from(timebase.numer) / f64::from(timebase.denom))
        } else {
            Err(Unavailable::MacOsError(format!(
                "mach_timebase_info returned {result}"
            )))
        };
        Self {
            gpu_times: GpuTimeReader::new(),
            nanos_per_tick,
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
        let mut found = Vec::with_capacity(pids.len());
        for pid in pids {
            let earlier = self.known.remove(&pid);
            // A Process with no info has ended since the list was made.
            let Some((version_before, brief, task)) = read_info(pid, earlier.as_ref(), now) else {
                continue;
            };
            let (program, user, earlier_used, same_short_name) = match earlier {
                Some(earlier) => (
                    Some(earlier.program).filter(|program| {
                        version_before
                            .available()
                            .is_some_and(|&version| program.pid_version == Some(version))
                    }),
                    (earlier.uid == brief.uid).then_some(earlier.user),
                    earlier.usage.ok(),
                    earlier.short_name == brief.short_name,
                ),
                None => (None, None, None, false),
            };
            // If the PID went to a new Process, or the Process ran another
            // program, after `version_before`, the details belong to that
            // newer Process, so a Process Action with the older version
            // reaches nothing. To mark that case, the version is read again
            // and the two reads must agree, unless the Process looks the
            // same as at the previous Sample: same PID version, short name
            // and user. That saves a call for nearly every Process.
            let unchanged = program.is_some() && user.is_some() && same_short_name;
            let mut program = program.unwrap_or_else(|| Program::look_up(pid, brief.short_name));
            let user = user.unwrap_or_else(|| self.user_name(brief.uid));
            let pid_version = if unchanged {
                version_before
            } else {
                same_version(version_before, pid_version(pid))
            };
            program.pid_version = pid_version.available().copied();
            found.push(Found {
                pid,
                pid_version,
                brief,
                program,
                user,
                task,
                earlier: earlier_used,
            });
        }
        let mut helper_usages = self.ask_helper(&found);

        let mut known = FxHashMap::with_capacity_and_hasher(found.len(), Default::default());
        let mut processes = Vec::with_capacity(found.len());
        for found in found {
            let refused = found.refused();
            let Found {
                pid,
                pid_version,
                brief,
                program,
                user,
                task,
                earlier: earlier_used,
            } = found;
            let (cpu_percent, memory_bytes, disk_read, disk_write, threads, usage) = match task {
                TaskInfo::Read(task) => {
                    let earlier = earlier_used.filter(|used| used.started_at == task.started_at);
                    let cpu_percent = self.cpu_percent(earlier.as_ref(), task.cpu_ticks, now);
                    let earlier_rusage = earlier.as_ref().and_then(|used| used.rusage);
                    let (rusage, disk_read, disk_write) = match (&earlier, earlier_rusage) {
                        // A Process's own memory and disk use change only
                        // while it runs, so one that used no CPU since the
                        // previous Sample keeps its footprint and moved no
                        // data, without a new call. (Checked on macOS 27.3:
                        // over one second, none of ~630 Processes that used no
                        // CPU changed footprint.)
                        (Some(earlier), Some(rusage)) if earlier.cpu_ticks == task.cpu_ticks => {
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
                    let memory_bytes = match &rusage {
                        Ok(rusage) => Value::Available(rusage.footprint_bytes as f64),
                        Err(reason) => Value::Unavailable(reason.clone()),
                    };
                    let used = Used {
                        started_at: task.started_at,
                        cpu_ticks: task.cpu_ticks,
                        rusage: rusage.ok(),
                        threads: Value::Available(task.threads),
                        read_at: now,
                        read_in: timestamp,
                        grew_at: Used::grew_at(earlier.as_ref(), task.cpu_ticks, now),
                    };
                    (
                        cpu_percent,
                        memory_bytes,
                        disk_read,
                        disk_write,
                        Value::Available(task.threads),
                        Ok(used),
                    )
                }
                // Its CPU time had not grown at its newest read, so it used
                // no CPU and moved no data then, and it keeps that read's
                // footprint and threads.
                TaskInfo::Resting(used) => (
                    self.cpu_percent(Some(&used), used.cpu_ticks, now),
                    used.rusage.map_or(
                        Value::Unavailable(Unavailable::NeedsEarlierSample),
                        |rusage| Value::Available(rusage.footprint_bytes as f64),
                    ),
                    Value::Available(0.0),
                    Value::Available(0.0),
                    used.threads.clone(),
                    Ok(used),
                ),
                TaskInfo::Missing(reason) => {
                    match helper_usages.remove(&pid).unwrap_or(Err(reason)) {
                        Ok(usage) => {
                            let earlier =
                                earlier_used.filter(|used| used.started_at == usage.started_at);
                            let cpu_percent =
                                self.cpu_percent(earlier.as_ref(), usage.cpu_ticks, now);
                            let used = Used {
                                started_at: usage.started_at,
                                cpu_ticks: usage.cpu_ticks,
                                rusage: None,
                                threads: usage.threads.clone(),
                                read_at: now,
                                read_in: timestamp,
                                grew_at: Used::grew_at(earlier.as_ref(), usage.cpu_ticks, now),
                            };
                            (
                                cpu_percent,
                                Value::Available(usage.footprint_bytes as f64),
                                // The Helper's reply has no disk totals.
                                Value::Unavailable(Unavailable::NeedsHelper),
                                Value::Unavailable(Unavailable::NeedsHelper),
                                usage.threads,
                                Ok(used),
                            )
                        }
                        Err(reason) => (
                            Value::Unavailable(reason.clone()),
                            Value::Unavailable(reason.clone()),
                            Value::Unavailable(reason.clone()),
                            Value::Unavailable(reason.clone()),
                            Value::Unavailable(reason.clone()),
                            Err(reason),
                        ),
                    }
                }
            };
            let idle_read_at = match &usage {
                Ok(used) if used.read_less_often(now) => Some(used.read_in),
                _ => None,
            };
            let (download, upload) = traffic.speeds(pid, brief.uid);
            processes.push(Process {
                pid,
                pid_version,
                name: program.name.clone(),
                user: user.clone(),
                protected: Value::Available(brief.uid != self.own_uid),
                volume: program.volume.clone(),
                path: program.path.clone(),
                suspended: Value::Available(brief.suspended),
                parent_pid: Value::Available(brief.parent_pid),
                responsible_pid: program.responsible_pid.clone(),
                started_at: program.started_at.clone(),
                cpu_percent,
                memory_bytes,
                gpu_percent: gpu_times.percent(pid),
                disk_read_bytes_per_second: disk_read,
                disk_write_bytes_per_second: disk_write,
                threads,
                download_bytes_per_second: download,
                upload_bytes_per_second: upload,
                idle_read_at,
            });
            known.insert(
                pid,
                Known {
                    program,
                    short_name: brief.short_name,
                    uid: brief.uid,
                    user,
                    usage,
                    refused,
                },
            );
        }
        self.known = known;
        Value::Available(processes)
    }

    /// Whether [`ProcessReader::read`] reads each Process's network use.
    pub(super) fn watch_traffic(&mut self, watch: bool) {
        self.traffic.watch(watch);
    }

    /// Asks the Helper for the usage that macOS refused this app, for each
    /// Process in `found` that needs it. Empty when the Helper does not
    /// answer, so that usage stays "needs the Helper" (Limited Mode).
    fn ask_helper(&mut self, found: &[Found]) -> HashMap<u32, Result<Usage, Unavailable>> {
        let protected: Vec<u32> = found
            .iter()
            .filter(|found| found.refused())
            .map(|found| found.pid)
            .collect();
        if protected.is_empty() {
            return HashMap::new();
        }
        self.helper.read_usage(&protected).unwrap_or_default()
    }

    /// CPU use since the `earlier` read of the same Process (the previous
    /// Sample, unless the Process was idle), where 100 is one core busy.
    fn cpu_percent(&self, earlier: Option<&Used>, cpu_ticks: u64, now: Instant) -> Value<f64> {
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

    fn user_name(&mut self, uid: libc::uid_t) -> String {
        self.users
            .entry(uid)
            .or_insert_with(|| look_up_user(uid))
            .clone()
    }
}

/// The PID version, short name and user of the Process `pid`, and what this
/// Sample learns of its task info, or `None` when the Process has ended.
///
/// The PID version is read on every Sample, never cached, before the other
/// details or in the same call: a Process Action names its Process with it.
///
/// While the Process rests (`earlier`, at `now`), one call reads its PID
/// version and BSD info; when its PID version and user still match, its task
/// info is not read. macOS refuses task info by user. So when it refused
/// this Process in the previous Sample and the Process still runs as the
/// same user, ChiBeChi does not ask again.
fn read_info(
    pid: u32,
    earlier: Option<&Known>,
    now: Instant,
) -> Option<(Value<u32>, Brief, TaskInfo)> {
    if let Some(earlier) = earlier
        && let Some(used) = earlier.resting(now)
        && let Some((version, brief)) = Brief::read_with_version(pid)
        && earlier.program.pid_version == Some(version)
        && brief.uid == earlier.uid
    {
        return Some((
            Value::Available(version),
            brief,
            TaskInfo::Resting(used.clone()),
        ));
    }
    let version = pid_version(pid);
    if let Some(earlier) = earlier
        && earlier.refused
    {
        let brief = Brief::read(pid)?;
        if brief.uid == earlier.uid {
            return Some((version, brief, TaskInfo::Missing(Unavailable::NeedsHelper)));
        }
    }
    // SAFETY: all zeros is a valid `proc_taskallinfo`.
    let mut info: libc::proc_taskallinfo = unsafe { mem::zeroed() };
    match pid_info(pid, libc::PROC_PIDTASKALLINFO, &mut info) {
        Ok(()) => Some((
            version,
            Brief {
                short_name: info.pbsd.pbi_comm,
                uid: info.pbsd.pbi_uid,
                parent_pid: info.pbsd.pbi_ppid,
                suspended: info.pbsd.pbi_status == libc::SSTOP,
            },
            TaskInfo::Read(Task {
                started_at: info.pbsd.pbi_start_tvsec * 1_000_000 + info.pbsd.pbi_start_tvusec,
                cpu_ticks: info.ptinfo.pti_total_user + info.ptinfo.pti_total_system,
                threads: f64::from(info.ptinfo.pti_threadnum),
            }),
        )),
        Err(reason) => Some((version, Brief::read(pid)?, TaskInfo::Missing(reason))),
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
            pid_version: None,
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

impl Brief {
    /// Reads the short BSD info, or `None` when the Process has ended.
    fn read(pid: u32) -> Option<Self> {
        short_info(pid).map(|info| Self {
            short_name: info.pbsi_comm,
            uid: info.pbsi_uid,
            parent_pid: info.pbsi_ppid,
            suspended: info.pbsi_status == libc::SSTOP,
        })
    }

    /// Reads the PID version and the BSD info in one call, or `None` when
    /// the Process has ended or runs as another user: macOS gives this only
    /// for the user's own Processes.
    fn read_with_version(pid: u32) -> Option<(u32, Self)> {
        // SAFETY: all zeros is a valid `BsdInfoWithUniqueId`.
        let mut info: BsdInfoWithUniqueId = unsafe { mem::zeroed() };
        pid_info(pid, PROC_PIDT_BSDINFOWITHUNIQID, &mut info).ok()?;
        Some((
            // As in `pid_version`.
            info.unique.id_version as u32,
            Self {
                short_name: info.bsd.pbi_comm,
                uid: info.bsd.pbi_uid,
                parent_pid: info.bsd.pbi_ppid,
                suspended: info.bsd.pbi_status == libc::SSTOP,
            },
        ))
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

/// `PROC_PIDUNIQIDENTIFIERINFO` and its `struct proc_uniqidentifierinfo`,
/// from XNU's private `sys/proc_info_private.h`. macOS gives it for every
/// Process without root.
const PROC_PIDUNIQIDENTIFIERINFO: c_int = 17;

#[repr(C)]
#[allow(
    dead_code,
    reason = "macOS fills every field; ChiBeChi reads only the PID version"
)]
struct UniqueIdentifierInfo {
    uuid: [u8; 16],
    unique_id: u64,
    parent_unique_id: u64,
    id_version: i32,
    reserved: [u32; 5],
}

/// `PROC_PIDT_BSDINFOWITHUNIQID`, from the same private header: the BSD info
/// and the unique identifiers in one call. macOS gives it only for the
/// user's own Processes.
const PROC_PIDT_BSDINFOWITHUNIQID: c_int = 18;

#[repr(C)]
struct BsdInfoWithUniqueId {
    bsd: libc::proc_bsdinfo,
    unique: UniqueIdentifierInfo,
}

/// The PID version: macOS changes it when it gives the PID to a new Process,
/// and when the Process runs another program (`exec`).
pub(super) fn pid_version(pid: u32) -> Value<u32> {
    // SAFETY: all zeros is a valid `UniqueIdentifierInfo`.
    let mut info: UniqueIdentifierInfo = unsafe { mem::zeroed() };
    match pid_info(pid, PROC_PIDUNIQIDENTIFIERINFO, &mut info) {
        // The kernel keeps it as a C int, but audit tokens carry it unsigned.
        Ok(()) => Value::Available(info.id_version as u32),
        Err(reason) => Value::Unavailable(reason),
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

/// The text of a fixed-size C string, which may lack its closing NUL.
pub(super) fn c_string(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&char| char != 0)
        .map(|&char| char as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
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
