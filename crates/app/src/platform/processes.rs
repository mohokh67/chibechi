//! Reads every running Process from macOS with libproc.
//!
//! What macOS gives a normal app, checked on macOS 27.3: the PID list, the
//! short BSD info (name, user, parent) and the executable path for every
//! Process; resource usage and task info (CPU time, memory, threads) only
//! for the user's own Processes. For a Process of another user those calls
//! fail with EPERM, so ChiBeChi asks the Helper, which reads them as root. A
//! value the Helper does not give stays "needs the Helper" (Limited Mode,
//! ADR 0002).

use std::collections::HashMap;
use std::ffi::{c_char, c_int};
use std::mem::{self, size_of};
use std::path::Path;
use std::ptr;
use std::time::Instant;

use chibechi_core::{Process, Unavailable, Value};
use chibechi_helper::Client;
use chibechi_helper::libproc::{Usage, os_error, read_usage, short_info};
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
/// program (`exec`), which also changes its short name, so ChiBeChi looks it
/// up again only then.
struct Program {
    short_name: [c_char; libc::MAXCOMLEN],
    name: String,
    path: Value<String>,
}

/// A running Process, with what macOS gives this app about it.
struct Found {
    pid: u32,
    uid: libc::uid_t,
    program: Program,
    usage: Result<Usage, Unavailable>,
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
            // A Process with no short info has ended since the list was made.
            let Some(info) = short_info(pid) else {
                continue;
            };
            let program = match self.programs.remove(&pid) {
                Some(program) if program.short_name == info.pbsi_comm => program,
                _ => Program::look_up(pid, info.pbsi_comm),
            };
            found.push(Found {
                pid,
                uid: info.pbsi_uid,
                program,
                usage: read_usage(pid),
            });
        }
        let mut from_helper = self.read_protected(&found);

        let mut cpu_times = HashMap::with_capacity(found.len());
        let mut programs = HashMap::with_capacity(found.len());
        let mut processes = Vec::with_capacity(found.len());
        for Found {
            pid,
            uid,
            program,
            usage,
        } in found
        {
            let usage = match usage {
                Err(Unavailable::NeedsHelper) => from_helper
                    .remove(&pid)
                    .unwrap_or(Err(Unavailable::NeedsHelper)),
                usage => usage,
            };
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
                name: program.name.clone(),
                user: self.user_name(uid),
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

    /// The usage of each Process in `found` that macOS hides from this app,
    /// as the Helper read it. Empty when the Helper does not answer, which
    /// leaves ChiBeChi in Limited Mode.
    fn read_protected(&mut self, found: &[Found]) -> HashMap<u32, Result<Usage, Unavailable>> {
        let protected: Vec<u32> = found
            .iter()
            .filter(|found| matches!(found.usage, Err(Unavailable::NeedsHelper)))
            .map(|found| found.pid)
            .collect();
        if protected.is_empty() {
            return HashMap::new();
        }
        self.helper.read_usage(&protected).unwrap_or_default()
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
        Self {
            short_name,
            name,
            path,
        }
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
