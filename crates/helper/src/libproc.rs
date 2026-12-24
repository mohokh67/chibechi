//! The libproc reads that the app makes for the user's own Processes and the
//! Helper makes, as root, for Protected Processes.
//!
//! For a Process of another user, `proc_pid_rusage` and `PROC_PIDTASKINFO`
//! fail with EPERM unless the caller is root, which ChiBeChi reports as
//! "needs the Helper" (ADR 0002).

use std::ffi::{c_char, c_int};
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

/// What the Process `pid` uses, or why macOS did not say.
pub fn read_usage(pid: u32) -> Result<Usage, Unavailable> {
    // SAFETY: all zeros is a valid `rusage_info_v0`.
    let mut usage: libc::rusage_info_v0 = unsafe { mem::zeroed() };
    // SAFETY: `usage` is a `rusage_info_v0`, as RUSAGE_INFO_V0 expects.
    let result = unsafe {
        libc::proc_pid_rusage(pid as c_int, libc::RUSAGE_INFO_V0, (&raw mut usage).cast())
    };
    if result != 0 {
        return Err(os_error("proc_pid_rusage"));
    }
    Ok(Usage {
        started_at: usage.ri_proc_start_abstime,
        cpu_ticks: usage.ri_user_time + usage.ri_system_time,
        footprint_bytes: usage.ri_phys_footprint,
        threads: thread_count(pid),
    })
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

/// Whether the Process `pid` runs as the same user as this program.
pub fn is_own(pid: u32) -> bool {
    // SAFETY: no preconditions.
    let user = unsafe { libc::geteuid() };
    short_info(pid).is_some_and(|info| info.pbsi_uid == user)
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
pub fn pid_version(pid: u32) -> Value<u32> {
    // SAFETY: all zeros is a valid `UniqueIdentifierInfo`.
    let mut info: UniqueIdentifierInfo = unsafe { mem::zeroed() };
    match pid_info(pid, PROC_PIDUNIQIDENTIFIERINFO, &mut info) {
        // The kernel keeps it as a C int, but audit tokens carry it unsigned.
        Ok(()) => Value::Available(info.id_version as u32),
        Err(reason) => Value::Unavailable(reason),
    }
}

/// The text of a fixed-size C string, which may lack its closing NUL.
pub fn c_string(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&char| char != 0)
        .map(|&char| char as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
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
