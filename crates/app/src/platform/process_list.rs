//! The list of every running Process, from two calls that need no root: one
//! gives the PID, short name, user, parent, run state and start time of every
//! Process at once (`KERN_PROC_ALL`), and one gives the PIDs whose Process ran
//! another program or ended since the previous Sample (a kernel queue,
//! `EVFILT_PROC`).
//!
//! Every Sample makes the second call. While no page needs the newest list,
//! the first is made only once in [`IDLE_READ_INTERVAL`], so a new Process
//! shows up to that late, and so does a new parent, user or Suspended state.
//!
//! macOS changes a Process's PID version only when it starts and when it runs
//! another program (`exec`). So the PID version read for a watched Process
//! stays right until the kernel tells of a change, without asking again.
//! Asking for the short info and the PID version of each Process took one
//! call per Process, about twice the CPU cycles in all.

use std::ffi::{c_char, c_int};
use std::io;
use std::mem::{self, offset_of, size_of};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr;
use std::time::Instant;

use chibechi_core::{IDLE_READ_INTERVAL, Unavailable, read_is_due};
use rustc_hash::FxHashSet;

/// Lists every running Process, and tells which PIDs have changed hands or
/// program since the previous read.
pub(super) struct ProcessList {
    /// What the kernel fills, kept so that it is big enough at once for the
    /// next Sample.
    entries: Vec<KinfoProc>,
    /// How many of `entries` the newest list has.
    count: usize,
    /// Where the kernel tells of changes, or `None` when macOS gave no queue.
    changes: Option<OwnedFd>,
    /// The PIDs the kernel told of since the read before the newest one.
    changed: FxHashSet<u32>,
    /// When the newest list was made, or `None` when there is none.
    listed_at: Option<Instant>,
    /// When a Process Action was last sent ([`ProcessList::expect_changes`]).
    expecting_since: Option<Instant>,
}

/// One Process of the list.
#[derive(Clone, Copy)]
pub(super) struct Brief {
    pub(super) pid: u32,
    /// The short name, which changes when the Process runs another program.
    pub(super) short_name: [c_char; libc::MAXCOMLEN],
    pub(super) uid: libc::uid_t,
    pub(super) parent_pid: u32,
    pub(super) suspended: bool,
    /// When the Process started, in microseconds since the Unix epoch.
    pub(super) started_at: u64,
}

impl ProcessList {
    pub(super) fn new() -> Self {
        // SAFETY: no preconditions. The new descriptor is owned here alone.
        let changes = unsafe {
            let queue = libc::kqueue();
            (queue >= 0).then(|| OwnedFd::from_raw_fd(queue))
        };
        Self {
            // Too small, so the first list asks how much room it needs.
            entries: vec![KinfoProc::EMPTY],
            count: 0,
            changes,
            changed: FxHashSet::default(),
            listed_at: None,
            expecting_since: None,
        }
    }

    /// Reads the list, if it is due or `anew` asks for it, and then the
    /// changes, in that order: a change before the list was made is then
    /// always among the changes.
    pub(super) fn read(&mut self, anew: bool) -> Result<(), Unavailable> {
        let now = Instant::now();
        let stands = self
            .listed_at
            .is_some_and(|then| !read_is_due(now.duration_since(then), IDLE_READ_INTERVAL));
        let expecting = self
            .expecting_since
            .is_some_and(|then| now.duration_since(then) < IDLE_READ_INTERVAL);
        if anew || expecting || !stands {
            self.listed_at = None;
            self.count = self.fill()?;
            self.listed_at = Some(now);
        }
        self.read_changes();
        Ok(())
    }

    /// Makes a new list at every read for the next [`IDLE_READ_INTERVAL`],
    /// because a Process Action was just sent and a Process can take a moment
    /// to obey it.
    pub(super) fn expect_changes(&mut self) {
        self.expecting_since = Some(Instant::now());
    }

    /// The Processes of the newest list, newest first, without those that had
    /// ended and waited for their parent to notice. One that has ended since
    /// is still here, but [`ProcessList::may_have_changed`] tells of it.
    pub(super) fn processes(&self) -> impl Iterator<Item = Brief> {
        self.entries[..self.count]
            .iter()
            .filter(|entry| u32::from(entry.status) != libc::SZOMB)
            .map(Brief::from)
    }

    /// Whether the Process that has `pid` may have changed since the read
    /// before the newest one: the kernel told so, or tells nothing at all.
    pub(super) fn may_have_changed(&self, pid: u32) -> bool {
        self.changes.is_none() || self.changed.contains(&pid)
    }

    /// Asks the kernel to tell when the Process that has `pid` now runs
    /// another program or ends. `false` when it will not: then nothing known
    /// of the Process stands without asking again. Watch a Process before
    /// reading its PID version, so no change comes in between.
    pub(super) fn watch(&self, pid: u32) -> bool {
        let Some(changes) = &self.changes else {
            return false;
        };
        let watch = libc::kevent {
            ident: pid as usize,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_EXEC | libc::NOTE_EXIT,
            data: 0,
            udata: ptr::null_mut(),
        };
        // SAFETY: one change to read, and no room for events.
        let result = unsafe {
            libc::kevent(
                changes.as_raw_fd(),
                &watch,
                1,
                ptr::null_mut(),
                0,
                ptr::null(),
            )
        };
        result == 0
    }

    /// Fills `entries` with every Process and gives how many there are.
    fn fill(&mut self) -> Result<usize, Unavailable> {
        loop {
            match list_processes(Some(&mut self.entries)) {
                Ok(count) => return Ok(count),
                Err(error) if error.raw_os_error() == Some(libc::ENOMEM) => {
                    let needed = list_processes(None).map_err(list_error)?;
                    if needed <= self.entries.len() {
                        // The buffer was big enough, so the kernel itself has
                        // no memory to spare.
                        return Err(list_error(error));
                    }
                    // Leave room for Processes that start before the next
                    // call.
                    self.entries.resize(needed + 256, KinfoProc::EMPTY);
                }
                Err(error) => return Err(list_error(error)),
            }
        }
    }

    /// Takes every change the kernel has to tell, without waiting for one.
    fn read_changes(&mut self) {
        self.changed.clear();
        let Some(changes) = &self.changes else {
            return;
        };
        let at_once = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        loop {
            // SAFETY: all zeros is a valid `kevent` to fill in.
            let mut events: [libc::kevent; 64] = unsafe { mem::zeroed() };
            // SAFETY: `events` has room for as many events as it says.
            let count = unsafe {
                libc::kevent(
                    changes.as_raw_fd(),
                    ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    events.len() as c_int,
                    &at_once,
                )
            };
            match usize::try_from(count) {
                Ok(count) => {
                    let pids = events[..count].iter().map(|event| event.ident as u32);
                    self.changed.extend(pids);
                    if count < events.len() {
                        return;
                    }
                }
                Err(_) if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    // Without a queue every Process counts as changed, so
                    // each one is asked again.
                    self.changes = None;
                    return;
                }
            }
        }
    }
}

impl From<&KinfoProc> for Brief {
    fn from(entry: &KinfoProc) -> Self {
        Self {
            pid: entry.pid as u32,
            short_name: short_name(&entry.short_name),
            uid: entry.uid,
            parent_pid: entry.parent_pid as u32,
            suspended: u32::from(entry.status) == libc::SSTOP,
            started_at: micros(
                entry.started_at.tv_sec as u64,
                entry.started_at.tv_usec as u64,
            ),
        }
    }
}

/// The short name in `chars` as every call gives it, so two of them compare:
/// at most 15 characters, and nothing after the closing NUL, where each call
/// leaves other bytes.
pub(super) fn short_name(chars: &[c_char]) -> [c_char; libc::MAXCOMLEN] {
    let mut name = [0; libc::MAXCOMLEN];
    let shown = chars.iter().take_while(|&&char| char != 0);
    for (to, from) in name[..libc::MAXCOMLEN - 1].iter_mut().zip(shown) {
        *to = *from;
    }
    name
}

/// A start time as macOS gives it, in microseconds.
pub(super) fn micros(seconds: u64, micros: u64) -> u64 {
    seconds * 1_000_000 + micros
}

/// `struct kinfo_proc` of macOS's `sys/sysctl.h`, which the libc crate does
/// not have. Only the fields ChiBeChi reads have names.
#[repr(C)]
#[derive(Clone, Copy)]
struct KinfoProc {
    /// `kp_proc.p_starttime`
    started_at: libc::timeval,
    _a: [u8; 20],
    /// `kp_proc.p_stat`
    status: u8,
    _b: [u8; 3],
    /// `kp_proc.p_pid`
    pid: i32,
    _c: [u8; 199],
    /// `kp_proc.p_comm`
    short_name: [c_char; libc::MAXCOMLEN + 1],
    _d: [u8; 160],
    /// `kp_eproc.e_ucred.cr_uid`: the effective user.
    uid: libc::uid_t,
    _e: [u8; 136],
    /// `kp_eproc.e_ppid`
    parent_pid: i32,
    _f: [u8; 84],
}

const _: () = assert!(
    size_of::<KinfoProc>() == 648
        && offset_of!(KinfoProc, status) == 36
        && offset_of!(KinfoProc, pid) == 40
        && offset_of!(KinfoProc, short_name) == 243
        && offset_of!(KinfoProc, uid) == 420
        && offset_of!(KinfoProc, parent_pid) == 560
);

impl KinfoProc {
    // SAFETY: plain data, so all zeros is a valid value.
    const EMPTY: Self = unsafe { mem::zeroed() };
}

/// Fills `entries` with every Process and gives how many it filled, or with no
/// `entries` how many it needs room for. ENOMEM when `entries` is too short.
fn list_processes(entries: Option<&mut [KinfoProc]>) -> io::Result<usize> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL];
    let mut size = entries.as_deref().map_or(0, size_of_val);
    let entries = entries.map_or(ptr::null_mut(), <[KinfoProc]>::as_mut_ptr);
    // SAFETY: `entries` is null or has `size` writable bytes, and any bytes
    // the kernel writes make a valid `KinfoProc`.
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            entries.cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if result == 0 {
        Ok(size / size_of::<KinfoProc>())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Why the list could not be read.
fn list_error(error: io::Error) -> Unavailable {
    Unavailable::MacOsError(format!("sysctl KERN_PROC_ALL: {error}"))
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, Stdio};

    use chibechi_helper::libproc::short_info;

    use super::*;

    #[test]
    fn the_list_agrees_with_what_macos_says_of_one_process() {
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut list = ProcessList::new();
        list.read(false).unwrap();
        // This process, launchd (of another user) and a child.
        for pid in [std::process::id(), 1, child.id()] {
            let listed = list.processes().find(|brief| brief.pid == pid).unwrap();
            let info = short_info(pid).unwrap();
            assert_eq!(listed.short_name, short_name(&info.pbsi_comm));
            assert_eq!(listed.uid, info.pbsi_uid);
            assert_eq!(listed.parent_pid, info.pbsi_ppid);
            assert!(!listed.suspended);
            assert!(listed.started_at > 0);
        }
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn the_kernel_tells_when_a_watched_process_ends() {
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut list = ProcessList::new();
        assert!(list.watch(child.id()));
        assert!(list.watch(1), "a Process of another user needs no root");
        list.read(true).unwrap();
        assert!(!list.may_have_changed(1));

        child.kill().unwrap();
        child.wait().unwrap();
        // The list stands, and the kernel tells all the same.
        list.read(false).unwrap();
        assert!(list.may_have_changed(child.id()));
        assert!(!list.may_have_changed(1));
        assert!(!list.watch(child.id()), "it has ended");
    }

    #[test]
    fn a_list_stands_until_a_page_or_a_process_action_needs_a_new_one() {
        let cat = || {
            Command::new("/bin/cat")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap()
        };
        let has = |list: &ProcessList, child: &Child| {
            list.processes().any(|brief| brief.pid == child.id())
        };
        let mut list = ProcessList::new();
        list.read(false).unwrap();

        let mut first = cat();
        list.read(false).unwrap();
        assert!(!has(&list, &first));
        list.read(true).unwrap();
        assert!(has(&list, &first));

        let mut second = cat();
        list.expect_changes();
        list.read(false).unwrap();
        assert!(has(&list, &second));

        for child in [&mut first, &mut second] {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }
}
