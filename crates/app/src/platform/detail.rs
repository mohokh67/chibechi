//! Reads the Process Detail of one Process, the one the user opened, with
//! libproc, `sysctl` and Mach.
//!
//! What macOS gives a normal app, checked on macOS 27.3: for the user's own
//! Processes, the command line (`KERN_PROCARGS2`), every thread with its CPU
//! time, every open file, the memory breakdown (`TASK_VM_INFO` through
//! `task_name_for_pid`) and the counters (`PROC_PIDTASKINFO`). The
//! environment only of programs that do not ship with macOS: for Apple's own
//! programs, such as `/bin/zsh` or Finder, `KERN_PROCARGS2` leaves it out
//! while System Integrity Protection is on. With SIP off, as on GitHub's
//! macOS runners, it gives it, and ChiBeChi shows it.
//! For a Process of another user every read fails (EPERM from libproc,
//! EINVAL from `KERN_PROCARGS2`, KERN_FAILURE from `task_name_for_pid`), and
//! ChiBeChi reports "needs the Helper" (ADR 0002).

use std::collections::HashMap;
use std::ffi::{c_char, c_int};
use std::io;
use std::mem::{self, offset_of, size_of};
use std::ptr;
use std::time::{Duration, Instant};

use chibechi_core::{
    ActionTarget, DetailFields, Environment, OpenFile, OpenFileKind, ProcessMemory, Thread,
    Unavailable, Value,
};
use chibechi_helper::libproc::{os_error, pid_info, short_info};
use mach2::kern_return::{KERN_SUCCESS, kern_return_t};
use mach2::mach_port::mach_port_deallocate;
use mach2::message::mach_msg_type_number_t;
use mach2::port::{MACH_PORT_NULL, mach_port_name_t};
use mach2::task::task_info;
use mach2::task_info::{TASK_VM_INFO, task_vm_info};
use mach2::traps::mach_task_self;
use mach2::vm_types::natural_t;

use super::processes::{c_string, pid_version};

/// Reads Process Detail. Between two reads of the same Process it keeps the
/// CPU time of each thread, to measure CPU use since then.
pub(super) struct DetailReader {
    /// The Process read last, when, and the CPU time of each of its threads
    /// then, in nanoseconds, by thread ID.
    previous: Option<(ActionTarget, Instant, HashMap<u64, u64>)>,
}

impl DetailReader {
    pub(super) fn new() -> Self {
        Self { previous: None }
    }

    /// The fields of exactly the Process `target`, or `None` when its PID
    /// names another Process by now, or it runs another program.
    pub(super) fn read(&mut self, target: ActionTarget) -> Option<DetailFields> {
        let pid = target.pid;
        // Checked before and after the reads: if the PID went to another
        // Process, or the Process ran another program, in between, the
        // fields may not be its own.
        let is_target = || pid_version(pid) == Value::Available(target.pid_version);
        if !is_target() {
            self.previous = None;
            return None;
        }
        let own = is_own(pid);
        let now = Instant::now();
        let previous = self
            .previous
            .take()
            .filter(|(read, _, _)| *read == target)
            .map(|(_, then, cpu_times)| (now.duration_since(then), cpu_times));

        let (command_line, environment) = command_line(pid, own);
        let task = task_info_of(pid);
        let thread_count = task.as_ref().map_or(0, |info| info.pti_threadnum);
        let (threads, cpu_times) = threads(pid, thread_count, previous);
        let counter = |count: fn(&libc::proc_taskinfo) -> i32| match &task {
            // The kernel keeps them in 32 bits; read unsigned, they reach
            // twice as far before they wrap.
            Ok(info) => Value::Available(f64::from(count(info) as u32)),
            Err(reason) => Value::Unavailable(reason.clone()),
        };
        let fields = DetailFields {
            command_line,
            environment,
            threads,
            open_files: open_files(pid),
            memory: memory(pid, own),
            page_faults: counter(|info| info.pti_faults),
            context_switches: counter(|info| info.pti_csw),
        };

        if !is_target() {
            return None;
        }
        self.previous = Some((target, now, cpu_times));
        Some(fields)
    }
}

/// Whether the Process `pid` runs as the same user as ChiBeChi.
fn is_own(pid: u32) -> bool {
    // SAFETY: no preconditions.
    let user = unsafe { libc::geteuid() };
    short_info(pid).is_some_and(|info| info.pbsi_uid == user)
}

/// The arguments and the environment the Process started with.
fn command_line(pid: u32, own: bool) -> (Value<Vec<String>>, Value<Environment>) {
    let parsed = procargs(pid, own).and_then(|buffer| {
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
fn procargs(pid: u32, own: bool) -> Result<Vec<u8>, Unavailable> {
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
        return Err(procargs_error(own));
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
        return Err(procargs_error(own));
    }
    buffer.truncate(size);
    Ok(buffer)
}

/// Why `KERN_PROCARGS2` just failed. For another user's Process macOS
/// answers EINVAL, not EPERM.
fn procargs_error(own: bool) -> Unavailable {
    let error = io::Error::last_os_error();
    if !own && error.raw_os_error() == Some(libc::EINVAL) {
        Unavailable::NeedsHelper
    } else {
        Unavailable::MacOsError(format!("sysctl KERN_PROCARGS2: {error}"))
    }
}

/// The arguments and environment in a `KERN_PROCARGS2` buffer: the number of
/// arguments (a C int), the program's path, NULs up to the first argument,
/// the arguments, then the environment variables up to an empty string. Each
/// string ends with a NUL. For Apple's own programs, while SIP is on, the
/// buffer ends after the arguments: macOS leaves the environment out (checked
/// only without root).
fn parse_procargs(buffer: &[u8]) -> Option<(Value<Vec<String>>, Value<Environment>)> {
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
        Value::Unavailable(Unavailable::NeedsHelper)
    } else {
        Value::Available(Environment(
            strings.take_while(|string| !string.is_empty()).collect(),
        ))
    };
    Some((Value::Available(arguments), environment))
}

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

/// Every thread of the Process, with its CPU use since `previous` (how long
/// ago, and the CPU time of each thread then), and the CPU time of each
/// thread now, by ID. `thread_count` is about how many there are.
fn threads(
    pid: u32,
    thread_count: i32,
    previous: Option<(Duration, HashMap<u64, u64>)>,
) -> (Value<Vec<Thread>>, HashMap<u64, u64>) {
    let ids = match thread_ids(pid, thread_count) {
        Ok(ids) => ids,
        Err(reason) => return (Value::Unavailable(reason), HashMap::new()),
    };
    let mut cpu_times = HashMap::with_capacity(ids.len());
    let threads = ids
        .into_iter()
        .filter_map(|id| {
            // A thread that ended since the list was made has no info.
            let info = thread_info(pid, id)?;
            let cpu_nanos = info.pth_user_time + info.pth_system_time;
            cpu_times.insert(id, cpu_nanos);
            let cpu_percent = match &previous {
                Some((elapsed, earlier)) if !elapsed.is_zero() => match earlier.get(&id) {
                    Some(&earlier) if cpu_nanos >= earlier => Value::Available(
                        (cpu_nanos - earlier) as f64 / elapsed.as_nanos() as f64 * 100.0,
                    ),
                    _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
                },
                _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
            };
            Some(Thread {
                id,
                name: c_string(&info.pth_name),
                cpu_percent,
            })
        })
        .collect();
    (Value::Available(threads), cpu_times)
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
fn open_files(pid: u32) -> Value<Vec<OpenFile>> {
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
            .map(|descriptor| {
                let kind = match descriptor.proc_fdtype as c_int {
                    libc::PROX_FDTYPE_VNODE => OpenFileKind::File,
                    libc::PROX_FDTYPE_SOCKET => OpenFileKind::Socket,
                    libc::PROX_FDTYPE_PIPE => OpenFileKind::Pipe,
                    libc::PROX_FDTYPE_KQUEUE => OpenFileKind::EventQueue,
                    _ => OpenFileKind::Other,
                };
                OpenFile {
                    descriptor: descriptor.proc_fd,
                    kind,
                    path: (kind == OpenFileKind::File)
                        .then(|| file_path(pid, descriptor.proc_fd))
                        .flatten(),
                }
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
    /// Processes.
    fn task_name_for_pid(
        target_task: mach_port_name_t,
        pid: c_int,
        task_name: *mut mach_port_name_t,
    ) -> kern_return_t;
}

/// The footprint, resident and compressed memory of the Process. macOS gives
/// sizes only: no memory region map (ADR 0002).
fn memory(pid: u32, own: bool) -> ProcessMemory {
    match vm_info(pid, own) {
        Ok(info) => ProcessMemory {
            footprint_bytes: Value::Available(info.phys_footprint as f64),
            resident_bytes: Value::Available(info.resident_size as f64),
            compressed_bytes: Value::Available(info.compressed as f64),
        },
        Err(reason) => ProcessMemory {
            footprint_bytes: Value::Unavailable(reason.clone()),
            resident_bytes: Value::Unavailable(reason.clone()),
            compressed_bytes: Value::Unavailable(reason),
        },
    }
}

fn vm_info(pid: u32, own: bool) -> Result<task_vm_info, Unavailable> {
    let mut task = MACH_PORT_NULL;
    // SAFETY: `task` is a valid place for the name port.
    let result = unsafe { task_name_for_pid(mach_task_self(), pid as c_int, &mut task) };
    if result != KERN_SUCCESS {
        return Err(if own {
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
        Err(Unavailable::MacOsError(format!(
            "task_info returned {result}"
        )))
    } else if filled < offset_of!(task_vm_info, phys_footprint) + size_of::<u64>() {
        Err(Unavailable::MacOsError(format!(
            "task_info gave {filled} bytes"
        )))
    } else {
        Ok(info)
    }
}
