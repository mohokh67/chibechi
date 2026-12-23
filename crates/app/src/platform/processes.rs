//! Reads every running Process from macOS with libproc.
//!
//! What macOS gives a normal app, checked on macOS 27.3: the PID list, the
//! short BSD info (name, user, parent) and the executable path for every
//! Process; resource usage and task info (CPU time, memory, threads) only
//! for the user's own Processes. For a Process of another user those calls
//! fail with EPERM, which ChiBeChi reports as "needs the Helper" (ADR 0002).
//!
//! Each call costs kernel time, so the reader makes as few as it can. For
//! each of the user's own Processes it makes one task-and-BSD info call (name,
//! user, start time, CPU time, threads), plus a resource usage call for the
//! memory footprint only if the Process ran since the previous Sample. For
//! every other Process it reads only the short BSD info.

use std::collections::HashMap;
use std::ffi::{c_char, c_int};
use std::io;
use std::mem::{self, size_of};
use std::path::Path;
use std::ptr;
use std::time::Instant;

use chibechi_core::{Process, Unavailable, Value};
use mach2::kern_return::KERN_SUCCESS;
use mach2::mach_time::{mach_timebase_info, mach_timebase_info_data_t};

/// Reads every running Process. Between Samples it remembers what it learned
/// about each Process (its program, user, CPU time and memory), to measure CPU
/// use since then and to skip calls whose answer cannot have changed.
pub(super) struct ProcessReader {
    /// Nanoseconds per tick of the Mach clock, the unit of CPU times (125/3
    /// on Apple Silicon, so ticks are not nanoseconds).
    nanos_per_tick: Result<f64, Unavailable>,
    /// When the previous Sample was read.
    previous_read: Option<Instant>,
    /// What the previous Sample learned about each Process, by PID.
    known: HashMap<u32, Known>,
    /// User names, by user ID.
    users: HashMap<libc::uid_t, String>,
}

/// What one Sample learned about one Process.
struct Known {
    program: Program,
    uid: libc::uid_t,
    user: String,
    /// What the Process had used, or why macOS refused to say.
    usage: Result<Used, Unavailable>,
}

/// What a Process had used by one Sample.
struct Used {
    /// When the Process started, in microseconds since the Unix epoch. A PID
    /// alone can be given to a new Process once the old one ends.
    started_at: u64,
    cpu_ticks: u64,
    memory_bytes: Value<f64>,
}

/// What a Process runs. It stays the same until the Process runs another
/// program (`exec`), which also changes its short name, so ChiBeChi looks it
/// up again only then.
struct Program {
    short_name: [c_char; libc::MAXCOMLEN],
    name: String,
    path: Value<String>,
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
            nanos_per_tick,
            previous_read: None,
            known: HashMap::new(),
            users: HashMap::new(),
        }
    }

    /// Every running Process, or why macOS gave no list.
    pub(super) fn read(&mut self) -> Value<Vec<Process>> {
        let pids = match all_pids() {
            Ok(pids) => pids,
            Err(reason) => {
                self.previous_read = None;
                return Value::Unavailable(reason);
            }
        };
        let now = Instant::now();
        let mut known = HashMap::with_capacity(pids.len());
        let mut processes = Vec::with_capacity(pids.len());
        for pid in pids {
            let earlier = self.known.remove(&pid);
            // A Process with no info has ended since the list was made.
            let Some((brief, task)) = read_info(pid, earlier.as_ref()) else {
                continue;
            };
            let (program, user, earlier_used) = match earlier {
                Some(earlier) => (
                    Some(earlier.program).filter(|program| program.short_name == brief.short_name),
                    (earlier.uid == brief.uid).then_some(earlier.user),
                    earlier.usage.ok(),
                ),
                None => (None, None, None),
            };
            let program = program.unwrap_or_else(|| Program::look_up(pid, brief.short_name));
            let user = user.unwrap_or_else(|| self.user_name(brief.uid));
            let (cpu_percent, memory_bytes, threads, usage) = match task {
                Ok(task) => {
                    let earlier = earlier_used.filter(|used| used.started_at == task.started_at);
                    let cpu_percent = self.cpu_percent(earlier.as_ref(), task.cpu_ticks, now);
                    let memory_bytes = match earlier {
                        // A Process's own memory changes only while it runs,
                        // so one that used no CPU since the previous Sample
                        // keeps its footprint, without a new call. (Checked on
                        // macOS 27.3: over one second, none of ~630 Processes
                        // that used no CPU changed footprint.)
                        Some(earlier)
                            if earlier.cpu_ticks == task.cpu_ticks
                                && earlier.memory_bytes.available().is_some() =>
                        {
                            earlier.memory_bytes
                        }
                        _ => footprint(pid),
                    };
                    let used = Used {
                        started_at: task.started_at,
                        cpu_ticks: task.cpu_ticks,
                        memory_bytes: memory_bytes.clone(),
                    };
                    (
                        cpu_percent,
                        memory_bytes,
                        Value::Available(task.threads),
                        Ok(used),
                    )
                }
                Err(reason) => (
                    Value::Unavailable(reason.clone()),
                    Value::Unavailable(reason.clone()),
                    Value::Unavailable(reason.clone()),
                    Err(reason),
                ),
            };
            processes.push(Process {
                pid,
                name: program.name.clone(),
                user: user.clone(),
                path: program.path.clone(),
                cpu_percent,
                memory_bytes,
                threads,
            });
            known.insert(
                pid,
                Known {
                    program,
                    uid: brief.uid,
                    user,
                    usage,
                },
            );
        }
        self.known = known;
        self.previous_read = Some(now);
        Value::Available(processes)
    }

    /// CPU use since the previous Sample, where 100 is one core busy.
    fn cpu_percent(&self, earlier: Option<&Used>, cpu_ticks: u64, now: Instant) -> Value<f64> {
        let nanos_per_tick = match &self.nanos_per_tick {
            Ok(nanos_per_tick) => *nanos_per_tick,
            Err(reason) => return Value::Unavailable(reason.clone()),
        };
        let (Some(then), Some(earlier)) = (self.previous_read, earlier) else {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        };
        let elapsed_nanos = now.duration_since(then).as_nanos() as f64;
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

/// The short name and user of the Process `pid`, and its task info or why
/// macOS refused it, or `None` when the Process has ended.
///
/// macOS refuses task info by user. So when it refused this Process in the
/// previous Sample (`earlier`) and the Process still runs as the same user,
/// ChiBeChi does not ask again.
fn read_info(pid: u32, earlier: Option<&Known>) -> Option<(Brief, Result<Task, Unavailable>)> {
    if let Some(earlier) = earlier
        && earlier.usage.as_ref().err() == Some(&Unavailable::NeedsHelper)
    {
        let brief = Brief::read(pid)?;
        if brief.uid == earlier.uid {
            return Some((brief, Err(Unavailable::NeedsHelper)));
        }
    }
    // SAFETY: all zeros is a valid `proc_taskallinfo`.
    let mut info: libc::proc_taskallinfo = unsafe { mem::zeroed() };
    match pid_info(pid, libc::PROC_PIDTASKALLINFO, &mut info) {
        Ok(()) => Some((
            Brief {
                short_name: info.pbsd.pbi_comm,
                uid: info.pbsd.pbi_uid,
            },
            Ok(Task {
                started_at: info.pbsd.pbi_start_tvsec * 1_000_000 + info.pbsd.pbi_start_tvusec,
                cpu_ticks: info.ptinfo.pti_total_user + info.ptinfo.pti_total_system,
                threads: f64::from(info.ptinfo.pti_threadnum),
            }),
        )),
        Err(reason) => Some((Brief::read(pid)?, Err(reason))),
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
        Self {
            short_name,
            name,
            path,
        }
    }
}

/// The short name of a Process and the user it runs as, which macOS gives
/// for every Process.
struct Brief {
    short_name: [c_char; libc::MAXCOMLEN],
    uid: libc::uid_t,
}

impl Brief {
    /// Reads the short BSD info, or `None` when the Process has ended.
    fn read(pid: u32) -> Option<Self> {
        // SAFETY: all zeros is a valid `proc_bsdshortinfo`.
        let mut info: libc::proc_bsdshortinfo = unsafe { mem::zeroed() };
        pid_info(pid, libc::PROC_PIDT_SHORTBSDINFO, &mut info)
            .ok()
            .map(|()| Self {
                short_name: info.pbsi_comm,
                uid: info.pbsi_uid,
            })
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

/// The memory footprint of `pid`: the memory only this Process uses,
/// compressed memory included, as in Activity Monitor's Memory column.
fn footprint(pid: u32) -> Value<f64> {
    // SAFETY: all zeros is a valid `rusage_info_v0`.
    let mut usage: libc::rusage_info_v0 = unsafe { mem::zeroed() };
    // SAFETY: `usage` is a `rusage_info_v0`, as RUSAGE_INFO_V0 expects.
    let result = unsafe {
        libc::proc_pid_rusage(pid as c_int, libc::RUSAGE_INFO_V0, (&raw mut usage).cast())
    };
    if result != 0 {
        return Value::Unavailable(os_error("proc_pid_rusage"));
    }
    Value::Available(usage.ri_phys_footprint as f64)
}

/// Fills `info` with the `flavor` of `proc_pidinfo`. `T` must be the struct
/// that `flavor` fills.
fn pid_info<T>(pid: u32, flavor: c_int, info: &mut T) -> Result<(), Unavailable> {
    let size = size_of::<T>() as c_int;
    // SAFETY: `info` points to `size` writable bytes, and the caller picks
    // the `T` that `flavor` fills.
    let written =
        unsafe { libc::proc_pidinfo(pid as c_int, flavor, 0, (info as *mut T).cast(), size) };
    match written {
        written if written == size => Ok(()),
        written if written <= 0 => Err(os_error("proc_pidinfo")),
        written => Err(Unavailable::MacOsError(format!(
            "proc_pidinfo gave {written} of {size} bytes"
        ))),
    }
}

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
fn c_string(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&char| char != 0)
        .map(|&char| char as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Why the libproc call `call` just failed. EPERM means macOS gives the value
/// only to root.
fn os_error(call: &str) -> Unavailable {
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EPERM) {
        Unavailable::NeedsHelper
    } else {
        Unavailable::MacOsError(format!("{call}: {error}"))
    }
}
