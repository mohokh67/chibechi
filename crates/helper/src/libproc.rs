//! The libproc reads that the app makes for the user's own Processes and the
//! Helper makes, as root, for Protected Processes.
//!
//! For a Process of another user, `proc_pid_rusage` and `PROC_PIDTASKINFO`
//! fail with EPERM unless the caller is root, which ChiBeChi reports as
//! "needs the Helper" (ADR 0002).

use std::ffi::c_int;
use std::io;
use std::mem::{self, size_of};

use chibechi_core::{Unavailable, Value};
use serde::{Deserialize, Serialize};

/// What a Process uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    /// When the Process started, in Mach ticks since boot.
    pub started_at: u64,
    /// CPU time used since it started, user and system together, in Mach
    /// ticks.
    pub cpu_ticks: u64,
    /// Its memory footprint in bytes.
    pub footprint_bytes: u64,
    /// How many threads it runs.
    pub threads: Value<f64>,
}

/// The bytes a Process has read from and written to disk since it started.
/// Data macOS already held in memory does not count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiskTotals {
    pub read_bytes: u64,
    pub write_bytes: u64,
}

/// What the Process `pid` uses, or why macOS did not say.
pub fn read_usage(pid: u32) -> Result<Usage, Unavailable> {
    read_usage_and_disk(pid).map(|(usage, _)| usage)
}

/// What the Process `pid` uses and its disk totals, from the same call, or
/// why macOS did not say. The Helper's reply has no disk totals, so only the
/// app reads them, for the user's own Processes.
pub fn read_usage_and_disk(pid: u32) -> Result<(Usage, DiskTotals), Unavailable> {
    // SAFETY: all zeros is a valid `rusage_info_v2`.
    let mut usage: libc::rusage_info_v2 = unsafe { mem::zeroed() };
    // SAFETY: `usage` is a `rusage_info_v2`, as RUSAGE_INFO_V2 expects.
    let result = unsafe {
        libc::proc_pid_rusage(pid as c_int, libc::RUSAGE_INFO_V2, (&raw mut usage).cast())
    };
    if result != 0 {
        return Err(os_error("proc_pid_rusage"));
    }
    Ok((
        Usage {
            started_at: usage.ri_proc_start_abstime,
            cpu_ticks: usage.ri_user_time + usage.ri_system_time,
            footprint_bytes: usage.ri_phys_footprint,
            threads: thread_count(pid),
        },
        DiskTotals {
            read_bytes: usage.ri_diskio_bytesread,
            write_bytes: usage.ri_diskio_byteswritten,
        },
    ))
}

/// The short BSD info (name, user, parent) of the Process `pid`, which macOS
/// gives for every Process, or `None` when it has ended.
pub fn short_info(pid: u32) -> Option<libc::proc_bsdshortinfo> {
    // SAFETY: all zeros is a valid `proc_bsdshortinfo`.
    let mut info: libc::proc_bsdshortinfo = unsafe { mem::zeroed() };
    pid_info(pid, libc::PROC_PIDT_SHORTBSDINFO, &mut info)
        .ok()
        .map(|()| info)
}

fn thread_count(pid: u32) -> Value<f64> {
    // SAFETY: all zeros is a valid `proc_taskinfo`.
    let mut info: libc::proc_taskinfo = unsafe { mem::zeroed() };
    match pid_info(pid, libc::PROC_PIDTASKINFO, &mut info) {
        Ok(()) => Value::Available(f64::from(info.pti_threadnum)),
        Err(reason) => Value::Unavailable(reason),
    }
}

/// Fills `info` with the `flavor` of `proc_pidinfo`. `T` must be the struct
/// that `flavor` fills.
pub fn pid_info<T>(pid: u32, flavor: c_int, info: &mut T) -> Result<(), Unavailable> {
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

/// Why the libproc call `call` just failed. EPERM means macOS gives the value
/// only to root.
pub fn os_error(call: &str) -> Unavailable {
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::EPERM) {
        Unavailable::NeedsHelper
    } else {
        Unavailable::MacOsError(format!("{call}: {error}"))
    }
}
