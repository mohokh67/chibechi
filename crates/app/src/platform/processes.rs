//! Reads every running Process from macOS with libproc.
//!
//! What macOS gives a normal app, checked on macOS 27.3: the PID list, the
//! short BSD info (name, user, parent, run state), the PID version and the
//! executable path for every Process; resource usage, task info (CPU time,
//! memory, threads), the responsible Process and the start time only for the
//! user's own Processes. For a Process of another user those calls fail with
//! EPERM, so ChiBeChi asks the Helper for the usage, which it reads as root.
//! A value the Helper does not give stays "needs the Helper" (Limited Mode,
//! ADR 0002).

use std::collections::HashMap;
use std::ffi::{c_char, c_int};
use std::mem::{self, size_of};
use std::path::Path;
use std::ptr;
use std::time::{Duration, Instant, UNIX_EPOCH};

use chibechi_core::{Process, Timestamp, Unavailable, Value};
use chibechi_helper::Client;
use chibechi_helper::libproc::{Usage, os_error, pid_info, read_usage, short_info};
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
    /// Asks the Helper for the usage of Protected Processes.
    helper: Client,
}

/// One Process: its PID and when it started, in Mach ticks. A PID alone can
/// be given to a new Process once the old one ends.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Started {
    pid: u32,
    at: u64,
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
    /// macOS sets it when the Process starts, so it is read once too.
    responsible_pid: Value<u32>,
    /// The same for the whole life of the Process, so it is read once too.
    started_at: Value<Timestamp>,
}

/// A running Process, with what macOS gives this app about it.
struct Found {
    pid: u32,
    pid_version: Value<u32>,
    info: libc::proc_bsdshortinfo,
    program: Program,
    usage: Result<Usage, Unavailable>,
}

impl ProcessReader {
    pub(super) fn new() -> Self {
        Self {
            nanos_per_tick: nanos_per_tick(),
            previous: None,
            programs: HashMap::new(),
            users: HashMap::new(),
            helper: Client::new(),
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
        let mut found = Vec::with_capacity(pids.len());
        for pid in pids {
            // Read before and after the other details. If the PID went to a
            // new Process, or the Process ran another program, in between,
            // the two reads differ.
            let version_before = pid_version(pid);
            // A Process with no short info has ended since the list was made.
            let Some(info) = short_info(pid) else {
                continue;
            };
            let mut program = match self.programs.remove(&pid) {
                Some(program)
                    if version_before
                        .available()
                        .is_some_and(|&version| program.pid_version == Some(version)) =>
                {
                    program
                }
                _ => Program::look_up(pid, info.pbsi_comm),
            };
            let usage = read_usage(pid);
            // Read on every Sample, never cached: a Process Action names its
            // Process with it.
            let pid_version = same_version(version_before, pid_version(pid));
            program.pid_version = pid_version.available().copied();
            found.push(Found {
                pid,
                pid_version,
                info,
                program,
                usage,
            });
        }
        self.ask_helper(&mut found);

        let mut cpu_times = HashMap::with_capacity(found.len());
        let mut programs = HashMap::with_capacity(found.len());
        let mut processes = Vec::with_capacity(found.len());
        for Found {
            pid,
            pid_version,
            info,
            program,
            usage,
        } in found
        {
            let (cpu_percent, memory_bytes, threads) = match usage {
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
                pid_version,
                name: program.name.clone(),
                user: self.user_name(info.pbsi_uid),
                path: program.path.clone(),
                suspended: Value::Available(info.pbsi_status == libc::SSTOP),
                parent_pid: Value::Available(info.pbsi_ppid),
                responsible_pid: program.responsible_pid.clone(),
                started_at: program.started_at.clone(),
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

    /// Fills in, from the Helper, the usage that macOS hides from this app.
    /// When the Helper does not answer, that usage stays "needs the Helper"
    /// (Limited Mode).
    fn ask_helper(&mut self, found: &mut [Found]) {
        let needs_helper = |found: &Found| matches!(found.usage, Err(Unavailable::NeedsHelper));
        let protected: Vec<u32> = found
            .iter()
            .filter(|found| needs_helper(found))
            .map(|found| found.pid)
            .collect();
        if protected.is_empty() {
            return;
        }
        let Ok(mut usages) = self.helper.read_usage(&protected) else {
            return;
        };
        for found in found.iter_mut().filter(|found| needs_helper(found)) {
            if let Some(usage) = usages.remove(&found.pid) {
                found.usage = usage;
            }
        }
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
        Self {
            pid_version: None,
            name,
            path,
            responsible_pid: responsible_pid(pid),
            started_at: start_time(pid),
        }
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
pub(super) fn c_string(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&char| char != 0)
        .map(|&char| char as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}
