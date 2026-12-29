//! The libproc calls that the app makes for the user's own Processes and the
//! Helper makes, as root, for Protected Processes.
//!
//! For a Process of another user, `proc_pid_rusage`, `PROC_PIDTASKINFO` and
//! `proc_signal_with_audittoken` fail with EPERM unless the caller is root,
//! which ChiBeChi reports as "needs the Helper" (ADR 0002).

use std::ffi::{c_char, c_int, c_void};
use std::io;
use std::mem::{self, size_of};

use chibechi_core::{ActionTarget, Signal, Unavailable, Value};
use mach2::message::audit_token_t;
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
    /// Bytes it has read from and written to disk since it started.
    pub disk_read_bytes: u64,
    pub disk_written_bytes: u64,
    /// How many threads it runs.
    pub threads: Value<f64>,
}

/// What the Process `pid` uses, or why macOS did not say.
pub fn read_usage(pid: u32) -> Result<Usage, Unavailable> {
    let usage = resource_usage(pid)?;
    Ok(Usage {
        started_at: usage.ri_proc_start_abstime,
        cpu_ticks: usage.ri_user_time + usage.ri_system_time,
        footprint_bytes: usage.ri_phys_footprint,
        disk_read_bytes: usage.ri_diskio_bytesread,
        disk_written_bytes: usage.ri_diskio_byteswritten,
        threads: thread_count(pid),
    })
}

/// The resource usage of the Process `pid`: its CPU time, memory footprint
/// and disk totals, or why macOS did not say. Version 2 is the first one with
/// the disk totals.
pub fn resource_usage(pid: u32) -> Result<libc::rusage_info_v2, Unavailable> {
    // SAFETY: all zeros is a valid `rusage_info_v2`.
    let mut usage: libc::rusage_info_v2 = unsafe { mem::zeroed() };
    // SAFETY: `usage` is a `rusage_info_v2`, as RUSAGE_INFO_V2 expects.
    let result = unsafe {
        libc::proc_pid_rusage(pid as c_int, libc::RUSAGE_INFO_V2, (&raw mut usage).cast())
    };
    if result != 0 {
        return Err(os_error("proc_pid_rusage"));
    }
    Ok(usage)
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
    reason = "macOS fills every field; ChiBeChi reads only the unique id and PID version"
)]
struct UniqueIdentifierInfo {
    uuid: [u8; 16],
    unique_id: u64,
    parent_unique_id: u64,
    id_version: i32,
    reserved: [u32; 5],
}

/// Which Process has a PID now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessIdentity {
    /// The Process's unique id: macOS gives it to no other Process until
    /// the Mac restarts.
    pub unique_id: u64,
    pub pid_version: u32,
}

/// Which Process has `pid` now. One call reads both ids from one Process.
pub fn process_identity(pid: u32) -> Result<ProcessIdentity, Unavailable> {
    // SAFETY: all zeros is a valid `UniqueIdentifierInfo`.
    let mut info: UniqueIdentifierInfo = unsafe { mem::zeroed() };
    pid_info(pid, PROC_PIDUNIQIDENTIFIERINFO, &mut info)?;
    Ok(ProcessIdentity {
        unique_id: info.unique_id,
        // The kernel keeps it as a C int, but audit tokens carry it unsigned.
        pid_version: info.id_version as u32,
    })
}

/// The PID version: macOS changes it when it gives the PID to a new Process,
/// and when the Process runs another program (`exec`).
pub fn pid_version(pid: u32) -> Value<u32> {
    match process_identity(pid) {
        Ok(identity) => Value::Available(identity.pid_version),
        Err(reason) => Value::Unavailable(reason),
    }
}

unsafe extern "C" {
    /// Sends `sig` to the Process in `audittoken` if its PID and PID version
    /// still match. Returns 0, or an errno value.
    fn proc_signal_with_audittoken(audittoken: *mut audit_token_t, sig: c_int) -> c_int;
}

/// Where an audit token keeps the PID and the PID version (libbsm's
/// `audit_token_to_pid` and `audit_token_to_pidversion`). The kernel reads
/// only these two to find the Process.
const TOKEN_PID: usize = 5;
const TOKEN_PID_VERSION: usize = 7;

/// Sends `signal` to exactly the Process `target`.
///
/// The signal names its Process by PID and PID version together, in an
/// audit token, and the kernel checks both as it delivers the signal
/// (`proc_signal_with_audittoken` in `libproc.h`, ADR 0004). If the PID
/// belongs to another Process by now, or the Process runs another program,
/// the PID version differs and the kernel sends nothing: the error is ESRCH.
/// For another user's Process it is EPERM, unless the caller is root.
/// Checked on macOS 27.3.
pub fn send_signal(target: ActionTarget, signal: Signal) -> io::Result<()> {
    let mut token = audit_token_t { val: [0; 8] };
    token.val[TOKEN_PID] = target.pid;
    token.val[TOKEN_PID_VERSION] = target.pid_version;
    // SAFETY: `token` is a valid audit token for the call to read.
    match unsafe { proc_signal_with_audittoken(&mut token, number(signal)) } {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

/// The number macOS gives `signal`.
fn number(signal: Signal) -> c_int {
    match signal {
        Signal::SIGHUP => libc::SIGHUP,
        Signal::SIGINT => libc::SIGINT,
        Signal::SIGQUIT => libc::SIGQUIT,
        Signal::SIGILL => libc::SIGILL,
        Signal::SIGTRAP => libc::SIGTRAP,
        Signal::SIGABRT => libc::SIGABRT,
        Signal::SIGEMT => libc::SIGEMT,
        Signal::SIGFPE => libc::SIGFPE,
        Signal::SIGKILL => libc::SIGKILL,
        Signal::SIGBUS => libc::SIGBUS,
        Signal::SIGSEGV => libc::SIGSEGV,
        Signal::SIGSYS => libc::SIGSYS,
        Signal::SIGPIPE => libc::SIGPIPE,
        Signal::SIGALRM => libc::SIGALRM,
        Signal::SIGTERM => libc::SIGTERM,
        Signal::SIGURG => libc::SIGURG,
        Signal::SIGSTOP => libc::SIGSTOP,
        Signal::SIGTSTP => libc::SIGTSTP,
        Signal::SIGCONT => libc::SIGCONT,
        Signal::SIGCHLD => libc::SIGCHLD,
        Signal::SIGTTIN => libc::SIGTTIN,
        Signal::SIGTTOU => libc::SIGTTOU,
        Signal::SIGIO => libc::SIGIO,
        Signal::SIGXCPU => libc::SIGXCPU,
        Signal::SIGXFSZ => libc::SIGXFSZ,
        Signal::SIGVTALRM => libc::SIGVTALRM,
        Signal::SIGPROF => libc::SIGPROF,
        Signal::SIGWINCH => libc::SIGWINCH,
        Signal::SIGINFO => libc::SIGINFO,
        Signal::SIGUSR1 => libc::SIGUSR1,
        Signal::SIGUSR2 => libc::SIGUSR2,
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
    filled(written, size)
}

unsafe extern "C" {
    /// The system call behind `proc_pidinfo` that also takes what to compare
    /// (libsystem_kernel; `proc_pidpath_audittoken` in `libproc.h` uses it).
    fn __proc_info_extended_id(
        call: i32,
        pid: i32,
        flavor: u32,
        flags: u32,
        extended_id: u64,
        argument: u64,
        buffer: *mut c_void,
        size: i32,
    ) -> c_int;
}

/// `PROC_INFO_CALL_PIDINFO`: the call `proc_pidinfo` makes.
const CALL_PID_INFO: i32 = 2;
/// `PIF_COMPARE_IDVERSION`: `extended_id` is a PID version to compare.
const COMPARE_PID_VERSION: u32 = 1;

/// Like [`pid_info`], but only while the Process `pid` has the PID version
/// `pid_version`: the kernel compares it now, before it fills `info`. So one
/// call reads the info and shows that the PID version has not changed. An
/// error when another Process has the PID, when the Process runs another
/// program, or when it has ended (ESRCH for all three). Checked without root,
/// for every user's Processes, on macOS 27.3.
pub fn pid_info_at_version<T>(
    pid: u32,
    pid_version: u32,
    flavor: c_int,
    info: &mut T,
) -> Result<(), Unavailable> {
    let size = size_of::<T>() as c_int;
    // SAFETY: as in `pid_info`.
    let written = unsafe {
        __proc_info_extended_id(
            CALL_PID_INFO,
            pid as i32,
            flavor as u32,
            COMPARE_PID_VERSION,
            u64::from(pid_version),
            0,
            (info as *mut T).cast(),
            size,
        )
    };
    filled(written, size)
}

/// Whether a call that `written` bytes came from filled all `size` of them.
fn filled(written: c_int, size: c_int) -> Result<(), Unavailable> {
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
