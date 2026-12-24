//! Reads every running Process from macOS with libproc.
//!
//! What macOS gives a normal app, checked on macOS 27.3: the PID list, the
//! short BSD info (name, user, parent) and the executable path for every
//! Process; resource usage and task info (CPU time, memory, threads) only
//! for the user's own Processes. For a Process of another user those calls
//! fail with EPERM, which ChiBeChi reports as "needs the Helper" (ADR 0002).

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int};
use std::io;
use std::mem::{self, size_of};
use std::path::Path;
use std::ptr;
use std::time::Instant;

use chibechi_core::{Process, Unavailable, Value, Volume};
use mach2::kern_return::KERN_SUCCESS;
use mach2::mach_time::{mach_timebase_info, mach_timebase_info_data_t};

/// Reads every running Process. Between Samples it keeps each Process's CPU
/// time, to measure CPU use since then, and the program names and user names
/// it already looked up.
pub(super) struct ProcessReader {
    /// Nanoseconds per tick of the Mach clock, the unit of CPU times (125/3
    /// on Apple Silicon, so ticks are not nanoseconds).
    nanos_per_tick: Result<f64, Unavailable>,
    /// When the previous Sample was read, and the CPU time of each Process
    /// measured then.
    previous: Option<(Instant, HashMap<Started, u64>)>,
    /// The program of each Process in the previous Sample, by PID.
    programs: HashMap<u32, Program>,
    /// User names, by user ID.
    users: HashMap<libc::uid_t, String>,
    /// The user ID ChiBeChi runs as. A Process of any other user is a
    /// Protected Process.
    own_uid: libc::uid_t,
}

/// One Process: its PID and when it started, in Mach ticks. A PID alone can
/// be given to a new Process once the old one ends.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Started {
    pid: u32,
    at: u64,
}

/// What a Process runs. It stays the same until the Process runs another
/// program (`exec`), which also changes its short name, so ChiBeChi looks it
/// up again only then.
struct Program {
    short_name: [c_char; libc::MAXCOMLEN],
    name: String,
    path: Value<String>,
    volume: Value<Volume>,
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
            previous: None,
            programs: HashMap::new(),
            users: HashMap::new(),
            // SAFETY: no preconditions; geteuid always succeeds.
            own_uid: unsafe { libc::geteuid() },
        }
    }

    /// Every running Process, or why macOS gave no list.
    pub(super) fn read(&mut self) -> Value<Vec<Process>> {
        let pids = match all_pids() {
            Ok(pids) => pids,
            Err(reason) => {
                self.previous = None;
                return Value::Unavailable(reason);
            }
        };
        let now = Instant::now();
        let mut cpu_times = HashMap::with_capacity(pids.len());
        let mut programs = HashMap::with_capacity(pids.len());
        let mut processes = Vec::with_capacity(pids.len());
        for pid in pids {
            // A Process with no short info has ended since the list was made.
            let Some(info) = short_info(pid) else {
                continue;
            };
            let program = match self.programs.remove(&pid) {
                Some(program) if program.short_name == info.pbsi_comm => program,
                _ => Program::look_up(pid, info.pbsi_comm),
            };
            let (cpu_percent, memory_bytes, threads) = match Usage::read(pid) {
                Ok(usage) => {
                    let started = Started {
                        pid,
                        at: usage.started_at,
                    };
                    cpu_times.insert(started, usage.cpu_ticks);
                    (
                        self.cpu_percent(started, usage.cpu_ticks, now),
                        Value::Available(usage.footprint_bytes as f64),
                        usage.threads,
                    )
                }
                Err(reason) => (
                    Value::Unavailable(reason.clone()),
                    Value::Unavailable(reason.clone()),
                    Value::Unavailable(reason),
                ),
            };
            processes.push(Process {
                pid,
                name: program.name.clone(),
                user: self.user_name(info.pbsi_uid),
                protected: Value::Available(info.pbsi_uid != self.own_uid),
                volume: program.volume.clone(),
                path: program.path.clone(),
                cpu_percent,
                memory_bytes,
                threads,
            });
            programs.insert(pid, program);
        }
        self.programs = programs;
        self.previous = Some((now, cpu_times));
        Value::Available(processes)
    }

    /// CPU use since the previous Sample, where 100 is one core busy.
    fn cpu_percent(&self, started: Started, cpu_ticks: u64, now: Instant) -> Value<f64> {
        let nanos_per_tick = match &self.nanos_per_tick {
            Ok(nanos_per_tick) => *nanos_per_tick,
            Err(reason) => return Value::Unavailable(reason.clone()),
        };
        let Some((then, cpu_times)) = &self.previous else {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        };
        let elapsed_nanos = now.duration_since(*then).as_nanos() as f64;
        match cpu_times.get(&started) {
            Some(&earlier) if cpu_ticks >= earlier && elapsed_nanos > 0.0 => {
                let busy_nanos = (cpu_ticks - earlier) as f64 * nanos_per_tick;
                Value::Available(busy_nanos / elapsed_nanos * 100.0)
            }
            _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
        }
    }

    fn user_name(&mut self, uid: libc::uid_t) -> String {
        self.users
            .entry(uid)
            .or_insert_with(|| look_up_user(uid))
            .clone()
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
            short_name,
            name,
            path,
            volume,
        }
    }
}

/// What a Process uses, which macOS gives only for the user's own Processes.
struct Usage {
    started_at: u64,
    cpu_ticks: u64,
    footprint_bytes: u64,
    threads: Value<f64>,
}

impl Usage {
    fn read(pid: u32) -> Result<Self, Unavailable> {
        // SAFETY: all zeros is a valid `rusage_info_v0`.
        let mut usage: libc::rusage_info_v0 = unsafe { mem::zeroed() };
        // SAFETY: `usage` is a `rusage_info_v0`, as RUSAGE_INFO_V0 expects.
        let result = unsafe {
            libc::proc_pid_rusage(pid as c_int, libc::RUSAGE_INFO_V0, (&raw mut usage).cast())
        };
        if result != 0 {
            return Err(os_error("proc_pid_rusage"));
        }
        Ok(Self {
            started_at: usage.ri_proc_start_abstime,
            cpu_ticks: usage.ri_user_time + usage.ri_system_time,
            footprint_bytes: usage.ri_phys_footprint,
            threads: thread_count(pid),
        })
    }
}

fn thread_count(pid: u32) -> Value<f64> {
    // SAFETY: all zeros is a valid `proc_taskinfo`.
    let mut info: libc::proc_taskinfo = unsafe { mem::zeroed() };
    match pid_info(pid, libc::PROC_PIDTASKINFO, &mut info) {
        Ok(()) => Value::Available(f64::from(info.pti_threadnum)),
        Err(reason) => Value::Unavailable(reason),
    }
}

fn short_info(pid: u32) -> Option<libc::proc_bsdshortinfo> {
    // SAFETY: all zeros is a valid `proc_bsdshortinfo`.
    let mut info: libc::proc_bsdshortinfo = unsafe { mem::zeroed() };
    pid_info(pid, libc::PROC_PIDT_SHORTBSDINFO, &mut info)
        .ok()
        .map(|()| info)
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
/// so `statfs` reports this volume for them.
const PREBOOT: &str = "/System/Volumes/Preboot";

/// The only cryptexes that ship with macOS. Their folder,
/// `/System/Volumes/Preboot/Cryptexes`, is writable by every user, but
/// these two are root's and cannot be removed or renamed.
const CRYPTEXES: [&str; 2] = [
    "/System/Volumes/Preboot/Cryptexes/OS/",
    "/System/Volumes/Preboot/Cryptexes/App/",
];

/// The kind of volume that holds the program file at `path`, which must be
/// resolved, as [`executable_path`] gives it. The sealed system volume is
/// the read-only one mounted on `/`; firmlinked folders such as
/// `/usr/local` are on the data volume (checked on macOS 27.3).
fn program_volume(path: &str) -> Value<Volume> {
    let Ok(c_path) = CString::new(path) else {
        return Value::Unavailable(Unavailable::MacOsError("the path holds a NUL byte".into()));
    };
    // SAFETY: all zeros is a valid `statfs` to fill in.
    let mut info: libc::statfs = unsafe { mem::zeroed() };
    // SAFETY: `c_path` is a C string and `info` a `statfs` to fill in.
    if unsafe { libc::statfs(c_path.as_ptr(), &mut info) } != 0 {
        return Value::Unavailable(os_error("statfs"));
    }
    let mounted_on = c_string(&info.f_mntonname);
    let read_only = info.f_flags & libc::MNT_RDONLY as u32 != 0;
    Value::Available(if mounted_on == "/" && read_only {
        Volume::System
    } else if mounted_on == PREBOOT && CRYPTEXES.iter().any(|cryptex| path.starts_with(cryptex)) {
        Volume::Cryptex
    } else {
        Volume::Other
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
