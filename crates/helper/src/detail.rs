//! The Process Detail reads of one Process: the app makes them for the
//! user's own Processes, and the Helper makes them, as root, for Protected
//! Processes. Both get the same [`Detail`], the raw values macOS gives, and
//! the app turns it into what Process Detail shows.
//!
//! What macOS gives a normal app, checked on macOS 27.3: for the user's own
//! Processes, the command line (`KERN_PROCARGS2`), every thread with its CPU
//! time, every open file, the memory breakdown (`TASK_VM_INFO` through
//! `task_name_for_pid`) and the counters (`PROC_PIDTASKINFO`).
//!
//! `KERN_PROCARGS2` can leave the environment out, for root too, so the
//! Helper cannot give it either. A check as root, with System Integrity
//! Protection on, found it left out for all of Apple's own programs, such as
//! `/bin/zsh` or Finder, and for about half of the others, for an unknown
//! reason. With SIP off, as on GitHub's macOS runners, macOS gives it for
//! Apple's own programs, and ChiBeChi shows it.
//!
//! For a Process of another user every read fails (EPERM from libproc,
//! EINVAL from `KERN_PROCARGS2`, KERN_FAILURE from `task_name_for_pid`), and
//! ChiBeChi reports "needs the Helper" (ADR 0002).

use std::ffi::{c_char, c_int};
use std::fmt;
use std::io;
use std::mem::{self, offset_of, size_of};
use std::ptr;

use chibechi_core::{Unavailable, Value};
use mach2::kern_return::{KERN_SUCCESS, kern_return_t};
use mach2::mach_port::mach_port_deallocate;
use mach2::message::mach_msg_type_number_t;
use mach2::port::{MACH_PORT_NULL, mach_port_name_t};
use mach2::task::task_info;
use mach2::task_info::{TASK_VM_INFO, task_vm_info};
use mach2::traps::mach_task_self;
use mach2::vm_types::natural_t;
use serde::{Deserialize, Serialize};

use crate::libproc::{c_string, is_own, os_error, pid_info};

/// What Process Detail shows of one Process that no Sample holds, as macOS
/// gives it.
///
/// Nothing keeps it: the app reads it again for each Sample while the
/// Process Detail shows, and the Helper sends it once and forgets it. The
/// environment can hold passwords and keys, so the debug text gives only how
/// many variables there are.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detail {
    /// The program and its arguments, as the Process was started.
    pub command_line: Value<Vec<String>>,
    /// The environment variables the Process started with, each
    /// `NAME=value`.
    pub environment: Value<Vec<String>>,
    pub threads: Value<Vec<ThreadTime>>,
    /// Every file descriptor the Process has open, in order.
    pub open_files: Value<Vec<Descriptor>>,
    pub memory: Value<MemorySizes>,
    pub counters: Value<Counters>,
}

impl fmt::Debug for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let environment = match &self.environment {
            Value::Available(variables) => format!("{} variables", variables.len()),
            Value::Unavailable(reason) => format!("{reason:?}"),
        };
        f.debug_struct("Detail")
            .field("command_line", &self.command_line)
            .field("environment", &environment)
            .field("threads", &self.threads)
            .field("open_files", &self.open_files)
            .field("memory", &self.memory)
            .field("counters", &self.counters)
            .finish()
    }
}

/// One thread and the CPU time it used since it started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadTime {
    /// The ID macOS gives the thread, unique on this Mac until it restarts.
    pub id: u64,
    /// The name the program gave the thread, or "" when it has none.
    pub name: String,
    /// User and system CPU time together, in nanoseconds.
    pub cpu_nanos: u64,
}

/// One open file descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Descriptor {
    pub descriptor: i32,
    /// What it is: a `PROX_FDTYPE_*` value of `sys/proc_info.h`.
    pub kind: u32,
    /// Where it is on disk, for a file, folder or device, when macOS says.
    pub path: Option<String>,
}

/// The memory of a Process, in bytes, from `TASK_VM_INFO`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemorySizes {
    pub footprint: u64,
    pub resident: u64,
    pub compressed: u64,
}

/// Counters of a Process since it started, from `PROC_PIDTASKINFO`. The
/// kernel keeps them in 32 bits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counters {
    pub page_faults: u32,
    pub context_switches: u32,
}

/// Reads the Process Detail of the Process `pid`. The caller checks the PID
/// version before and after, because the PID may go to another Process in
/// between.
pub fn read_detail(pid: u32) -> Detail {
    // Root may read every Process, so a failure is then no reason to ask
    // for the Helper.
    // SAFETY: no preconditions.
    let full_rights = unsafe { libc::geteuid() } == 0 || is_own(pid);
    let (command_line, environment) = command_line(pid, full_rights);
    let task = task_info_of(pid);
    let thread_count = task.as_ref().map_or(0, |info| info.pti_threadnum);
    Detail {
        command_line,
        environment,
        threads: threads(pid, thread_count),
        open_files: open_files(pid),
        memory: memory(pid, full_rights),
        counters: match task {
            // Read unsigned, they reach twice as far before they wrap.
            Ok(info) => Value::Available(Counters {
                page_faults: info.pti_faults as u32,
                context_switches: info.pti_csw as u32,
            }),
            Err(reason) => Value::Unavailable(reason),
        },
    }
}

/// The arguments and the environment the Process started with.
fn command_line(pid: u32, full_rights: bool) -> (Strings, Strings) {
    let parsed = procargs(pid, full_rights).and_then(|buffer| {
        parse_procargs(&buffer)
            .ok_or_else(|| Unavailable::MacOsError("KERN_PROCARGS2 gave no arguments".into()))
    });
    match parsed {
        Ok(fields) => fields,
        Err(reason) => (
            Value::Unavailable(reason.clone()),
            Value::Unavailable(reason),
        ),
    }
}

/// What `KERN_PROCARGS2` gives for the Process `pid`.
fn procargs(pid: u32, full_rights: bool) -> Result<Vec<u8>, Unavailable> {
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as c_int];
    let mut size: libc::size_t = 0;
    // SAFETY: `name` has 3 entries; a null buffer asks only for the size.
    let result = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            3,
            ptr::null_mut(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return Err(procargs_error(full_rights));
    }
    let mut buffer = vec![0_u8; size];
    // SAFETY: `buffer` has `size` writable bytes.
    let result = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return Err(procargs_error(full_rights));
    }
    buffer.truncate(size);
    Ok(buffer)
}

/// Why `KERN_PROCARGS2` just failed. For another user's Process macOS
/// answers EINVAL, not EPERM.
fn procargs_error(full_rights: bool) -> Unavailable {
    let error = io::Error::last_os_error();
    if !full_rights && error.raw_os_error() == Some(libc::EINVAL) {
        Unavailable::NeedsHelper
    } else {
        Unavailable::MacOsError(format!("sysctl KERN_PROCARGS2: {error}"))
    }
}

/// The arguments and environment in a `KERN_PROCARGS2` buffer: the number of
/// arguments (a C int), the program's path, NULs up to the first argument,
/// the arguments, then the environment variables up to an empty string. Each
/// string ends with a NUL. When macOS leaves the environment out, the buffer
/// ends after the arguments. It does not say why, and root gets no more, so
/// the reason names no cause and never asks for the Helper.
fn parse_procargs(buffer: &[u8]) -> Option<(Strings, Strings)> {
    let (count, rest) = buffer.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let path_end = rest.iter().position(|&byte| byte == 0)?;
    let rest = &rest[path_end..];
    let first = rest
        .iter()
        .position(|&byte| byte != 0)
        .unwrap_or(rest.len());
    let mut strings = CStrings(&rest[first..]);
    let arguments = strings.by_ref().take(count).collect();
    let environment = if strings.0.is_empty() {
        Value::Unavailable(Unavailable::MacOsError(
            "KERN_PROCARGS2 gave no environment".into(),
        ))
    } else {
        Value::Available(strings.take_while(|string| !string.is_empty()).collect())
    };
    Some((Value::Available(arguments), environment))
}

/// The arguments or the environment variables of a Process.
type Strings = Value<Vec<String>>;

/// The NUL-terminated strings at the start of a buffer, in order.
struct CStrings<'a>(&'a [u8]);

impl Iterator for CStrings<'_> {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        if self.0.is_empty() {
            return None;
        }
        let end = self
            .0
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(self.0.len());
        let string = String::from_utf8_lossy(&self.0[..end]).into_owned();
        self.0 = self.0.get(end + 1..).unwrap_or_default();
        Some(string)
    }
}

fn task_info_of(pid: u32) -> Result<libc::proc_taskinfo, Unavailable> {
    // SAFETY: all zeros is a valid `proc_taskinfo`.
    let mut info: libc::proc_taskinfo = unsafe { mem::zeroed() };
    pid_info(pid, libc::PROC_PIDTASKINFO, &mut info).map(|()| info)
}

/// `PROC_PIDLISTTHREADIDS` from XNU's private `sys/proc_info_private.h`: the
/// ID of every thread, as `u64`s. The public `PROC_PIDLISTTHREADS` gives
/// handles instead, which a new thread can get again.
const PROC_PIDLISTTHREADIDS: c_int = 28;
const PROC_PIDTHREADID64INFO: c_int = 15;

/// Every thread of the Process, with the CPU time it used. `thread_count` is
/// about how many there are.
fn threads(pid: u32, thread_count: i32) -> Value<Vec<ThreadTime>> {
    let ids = match thread_ids(pid, thread_count) {
        Ok(ids) => ids,
        Err(reason) => return Value::Unavailable(reason),
    };
    Value::Available(
        ids.into_iter()
            .filter_map(|id| {
                // A thread that ended since the list was made has no info.
                let info = thread_info(pid, id)?;
                Some(ThreadTime {
                    id,
                    name: c_string(&info.pth_name),
                    cpu_nanos: info.pth_user_time + info.pth_system_time,
                })
            })
            .collect(),
    )
}

fn thread_ids(pid: u32, thread_count: i32) -> Result<Vec<u64>, Unavailable> {
    // Room for threads that start while the list is made.
    let mut ids = vec![0_u64; usize::try_from(thread_count).unwrap_or(0) + 64];
    let size = (ids.len() * size_of::<u64>()) as c_int;
    // SAFETY: `ids` has `size` writable bytes.
    let written = unsafe {
        libc::proc_pidinfo(
            pid as c_int,
            PROC_PIDLISTTHREADIDS,
            0,
            ids.as_mut_ptr().cast(),
            size,
        )
    };
    if written <= 0 {
        return Err(os_error("proc_pidinfo"));
    }
    ids.truncate(written as usize / size_of::<u64>());
    Ok(ids)
}

fn thread_info(pid: u32, id: u64) -> Option<libc::proc_threadinfo> {
    // SAFETY: all zeros is a valid `proc_threadinfo`.
    let mut info: libc::proc_threadinfo = unsafe { mem::zeroed() };
    let size = size_of::<libc::proc_threadinfo>() as c_int;
    // SAFETY: `info` has `size` writable bytes, the struct this flavor fills.
    let written = unsafe {
        libc::proc_pidinfo(
            pid as c_int,
            PROC_PIDTHREADID64INFO,
            id,
            (&raw mut info).cast(),
            size,
        )
    };
    (written == size).then_some(info)
}

/// Every file descriptor the Process has open, in order.
fn open_files(pid: u32) -> Value<Vec<Descriptor>> {
    // SAFETY: a null buffer asks only for the size the list needs.
    let size =
        unsafe { libc::proc_pidinfo(pid as c_int, libc::PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
    if size <= 0 {
        return Value::Unavailable(os_error("proc_pidinfo"));
    }
    // SAFETY: all zeros is a valid `proc_fdinfo`.
    let empty: libc::proc_fdinfo = unsafe { mem::zeroed() };
    let mut descriptors = vec![empty; size as usize / size_of::<libc::proc_fdinfo>()];
    // SAFETY: `descriptors` has `size` writable bytes, at most.
    let written = unsafe {
        libc::proc_pidinfo(
            pid as c_int,
            libc::PROC_PIDLISTFDS,
            0,
            descriptors.as_mut_ptr().cast(),
            (descriptors.len() * size_of::<libc::proc_fdinfo>()) as c_int,
        )
    };
    if written <= 0 {
        return Value::Unavailable(os_error("proc_pidinfo"));
    }
    descriptors.truncate(written as usize / size_of::<libc::proc_fdinfo>());
    Value::Available(
        descriptors
            .into_iter()
            .map(|descriptor| Descriptor {
                descriptor: descriptor.proc_fd,
                kind: descriptor.proc_fdtype,
                path: (descriptor.proc_fdtype as c_int == libc::PROX_FDTYPE_VNODE)
                    .then(|| file_path(pid, descriptor.proc_fd))
                    .flatten(),
            })
            .collect(),
    )
}

/// `struct proc_fileinfo` from `sys/proc_info.h`.
#[repr(C)]
#[allow(
    dead_code,
    reason = "macOS fills every field; ChiBeChi reads only the path"
)]
struct FileInfo {
    open_flags: u32,
    status: u32,
    offset: libc::off_t,
    kind: i32,
    guard_flags: u32,
}

/// `struct vnode_fdinfowithpath`, which `PROC_PIDFDVNODEPATHINFO` fills.
#[repr(C)]
#[allow(
    dead_code,
    reason = "macOS fills every field; ChiBeChi reads only the path"
)]
struct FileInfoWithPath {
    file: FileInfo,
    vnode: libc::vnode_info_path,
}

// The size of the C struct on macOS 27.3.
const _: () = assert!(size_of::<FileInfoWithPath>() == 1200);

const PROC_PIDFDVNODEPATHINFO: c_int = 2;

/// Where the file, folder or device open as `descriptor` is, if macOS says.
fn file_path(pid: u32, descriptor: i32) -> Option<String> {
    // SAFETY: all zeros is a valid `FileInfoWithPath`.
    let mut info: FileInfoWithPath = unsafe { mem::zeroed() };
    let size = size_of::<FileInfoWithPath>() as c_int;
    // SAFETY: `info` has `size` writable bytes, the struct this flavor fills.
    let written = unsafe {
        libc::proc_pidfdinfo(
            pid as c_int,
            descriptor,
            PROC_PIDFDVNODEPATHINFO,
            (&raw mut info).cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    let path: &[c_char] = info.vnode.vip_path.as_flattened();
    Some(c_string(path)).filter(|path| !path.is_empty())
}

unsafe extern "C" {
    /// A name port for the task of `pid`: enough to read its sizes, not to
    /// change it or read its memory. macOS gives it only for the caller's own
    /// Processes, unless the caller is root.
    fn task_name_for_pid(
        target_task: mach_port_name_t,
        pid: c_int,
        task_name: *mut mach_port_name_t,
    ) -> kern_return_t;
}

/// The footprint, resident and compressed memory of the Process. macOS gives
/// sizes only: no memory region map (ADR 0002).
fn memory(pid: u32, full_rights: bool) -> Value<MemorySizes> {
    let mut task = MACH_PORT_NULL;
    // SAFETY: `task` is a valid place for the name port.
    let result = unsafe { task_name_for_pid(mach_task_self(), pid as c_int, &mut task) };
    if result != KERN_SUCCESS {
        return Value::Unavailable(if full_rights {
            Unavailable::MacOsError(format!("task_name_for_pid returned {result}"))
        } else {
            Unavailable::NeedsHelper
        });
    }
    let mut info = task_vm_info::default();
    let mut count = (size_of::<task_vm_info>() / size_of::<natural_t>()) as mach_msg_type_number_t;
    // SAFETY: `info` is a `task_vm_info` and `count` its size in `natural_t`
    // units, as TASK_VM_INFO expects.
    let result = unsafe { task_info(task, TASK_VM_INFO, (&raw mut info).cast(), &mut count) };
    // SAFETY: `task` is the send right taken above, released once here.
    unsafe { mach_port_deallocate(mach_task_self(), task) };
    // An older macOS fills fewer fields; the footprint is the last one read.
    let filled = count as usize * size_of::<natural_t>();
    if result != KERN_SUCCESS {
        Value::Unavailable(Unavailable::MacOsError(format!(
            "task_info returned {result}"
        )))
    } else if filled < offset_of!(task_vm_info, phys_footprint) + size_of::<u64>() {
        Value::Unavailable(Unavailable::MacOsError(format!(
            "task_info gave {filled} bytes"
        )))
    } else {
        Value::Available(MemorySizes {
            footprint: info.phys_footprint,
            resident: info.resident_size,
            compressed: info.compressed,
        })
    }
}
