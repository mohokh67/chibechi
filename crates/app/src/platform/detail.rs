//! Reads the Process Detail of one Process, the one the user opened: itself
//! with the reads it shares with the Helper (`chibechi_helper::detail`), and
//! through the Helper, as root, what macOS hides from this app. Without the
//! Helper those fields stay "needs the Helper" (Limited Mode, ADR 0002).

use std::collections::HashMap;
use std::ffi::c_int;
use std::time::{Duration, Instant};

use chibechi_core::{
    ActionTarget, DetailFields, Environment, OpenFile, OpenFileKind, ProcessMemory, Thread,
    Unavailable, Value,
};
use chibechi_helper::Client;
use chibechi_helper::detail::{Detail, ThreadTime, read_detail};
use chibechi_helper::libproc::{is_own, pid_version};

/// Reads Process Detail. Between two reads of the same Process it keeps the
/// CPU time of each thread, to measure CPU use since then.
pub(super) struct DetailReader {
    /// The Process read last, when, and the CPU time of each of its threads
    /// then, in nanoseconds, by thread ID.
    previous: Option<(ActionTarget, Instant, HashMap<u64, u64>)>,
    /// Asks the Helper for the Process Detail that macOS hides from this app.
    helper: Client,
}

impl DetailReader {
    pub(super) fn new() -> Self {
        Self {
            previous: None,
            helper: Client::new(),
        }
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
        let now = Instant::now();
        let previous = self
            .previous
            .take()
            .filter(|(read, _, _)| *read == target)
            .map(|(_, then, cpu_times)| (now.duration_since(then), cpu_times));
        // The socket list of this app holds only its own user's sockets.
        let sockets_hidden = (!is_own(pid)).then_some(Unavailable::NeedsHelper);

        let mut read = fields(read_detail(pid), previous.as_ref(), &sockets_hidden);
        if read.0.needs_helper() {
            match self.helper.read_detail(pid, target.pid_version) {
                Ok(Some(detail)) => read = fields(detail, previous.as_ref(), &sockets_hidden),
                // The Helper saw another Process with the PID.
                Ok(None) => return None,
                // Limited Mode: the fields stay "needs the Helper".
                Err(_) => {}
            }
        }

        if !is_target() {
            return None;
        }
        let (fields, cpu_times) = read;
        self.previous = Some((target, now, cpu_times));
        Some(fields)
    }
}

/// What Process Detail shows of `detail`, with each thread's CPU use since
/// `previous` (how long ago, and the CPU time of each thread then), and the
/// CPU time of each thread now, by ID.
fn fields(
    detail: Detail,
    previous: Option<&(Duration, HashMap<u64, u64>)>,
    sockets_hidden: &Option<Unavailable>,
) -> (DetailFields, HashMap<u64, u64>) {
    let mut cpu_times = HashMap::new();
    let threads = match detail.threads {
        Value::Available(threads) => Value::Available(
            threads
                .into_iter()
                .map(|thread| {
                    cpu_times.insert(thread.id, thread.cpu_nanos);
                    self::thread(thread, previous)
                })
                .collect(),
        ),
        Value::Unavailable(reason) => Value::Unavailable(reason),
    };
    let (page_faults, context_switches) = match detail.counters {
        Value::Available(counters) => (
            Value::Available(f64::from(counters.page_faults)),
            Value::Available(f64::from(counters.context_switches)),
        ),
        Value::Unavailable(reason) => (
            Value::Unavailable(reason.clone()),
            Value::Unavailable(reason),
        ),
    };
    let memory = match detail.memory {
        Value::Available(sizes) => ProcessMemory {
            footprint_bytes: Value::Available(sizes.footprint as f64),
            resident_bytes: Value::Available(sizes.resident as f64),
            compressed_bytes: Value::Available(sizes.compressed as f64),
        },
        Value::Unavailable(reason) => ProcessMemory {
            footprint_bytes: Value::Unavailable(reason.clone()),
            resident_bytes: Value::Unavailable(reason.clone()),
            compressed_bytes: Value::Unavailable(reason),
        },
    };
    let fields = DetailFields {
        command_line: detail.command_line,
        environment: match detail.environment {
            Value::Available(variables) => Value::Available(Environment(variables)),
            Value::Unavailable(reason) => Value::Unavailable(reason),
        },
        threads,
        open_files: match detail.open_files {
            Value::Available(descriptors) => Value::Available(
                descriptors
                    .into_iter()
                    .map(|descriptor| OpenFile {
                        descriptor: descriptor.descriptor,
                        kind: file_kind(descriptor.kind),
                        path: descriptor.path,
                    })
                    .collect(),
            ),
            Value::Unavailable(reason) => Value::Unavailable(reason),
        },
        memory,
        page_faults,
        context_switches,
        sockets_hidden: sockets_hidden.clone(),
    };
    (fields, cpu_times)
}

/// `thread`, with its CPU use since `previous`.
fn thread(thread: ThreadTime, previous: Option<&(Duration, HashMap<u64, u64>)>) -> Thread {
    let cpu_percent = match previous {
        Some((elapsed, earlier)) if !elapsed.is_zero() => match earlier.get(&thread.id) {
            Some(&earlier) if thread.cpu_nanos >= earlier => Value::Available(
                (thread.cpu_nanos - earlier) as f64 / elapsed.as_nanos() as f64 * 100.0,
            ),
            _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
        },
        _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
    };
    Thread {
        id: thread.id,
        name: thread.name,
        cpu_percent,
    }
}

/// The kind of an open file, from its `PROX_FDTYPE_*` value.
fn file_kind(kind: u32) -> OpenFileKind {
    match kind as c_int {
        libc::PROX_FDTYPE_VNODE => OpenFileKind::File,
        libc::PROX_FDTYPE_SOCKET => OpenFileKind::Socket,
        libc::PROX_FDTYPE_PIPE => OpenFileKind::Pipe,
        libc::PROX_FDTYPE_KQUEUE => OpenFileKind::EventQueue,
        _ => OpenFileKind::Other,
    }
}
