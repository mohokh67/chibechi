//! Process queries: the rows of the Process table, and the top Processes by a
//! resource for the resource pages.

use std::cmp::Ordering;

use crate::{
    Metric, PROCESS_CPU, PROCESS_DISK_READ, PROCESS_DISK_WRITE, PROCESS_DOWNLOAD, PROCESS_GPU,
    PROCESS_MEMORY, PROCESS_THREADS, PROCESS_UPLOAD, Process, Value,
};

/// A column of the Process table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcessColumn {
    Name,
    Cpu,
    Memory,
    Gpu,
    DiskRead,
    DiskWrite,
    Download,
    Upload,
    Threads,
    User,
    Pid,
    Path,
}

impl ProcessColumn {
    /// Every column, in the order the table shows them.
    pub const ALL: [ProcessColumn; 12] = [
        ProcessColumn::Name,
        ProcessColumn::Cpu,
        ProcessColumn::Memory,
        ProcessColumn::Gpu,
        ProcessColumn::DiskRead,
        ProcessColumn::DiskWrite,
        ProcessColumn::Download,
        ProcessColumn::Upload,
        ProcessColumn::Threads,
        ProcessColumn::User,
        ProcessColumn::Pid,
        ProcessColumn::Path,
    ];

    /// The column's header.
    pub fn name(self) -> &'static str {
        match self {
            ProcessColumn::Name => "Name",
            ProcessColumn::Cpu => PROCESS_CPU.name,
            ProcessColumn::Memory => PROCESS_MEMORY.name,
            ProcessColumn::Gpu => PROCESS_GPU.name,
            ProcessColumn::DiskRead => PROCESS_DISK_READ.name,
            ProcessColumn::DiskWrite => PROCESS_DISK_WRITE.name,
            ProcessColumn::Download => PROCESS_DOWNLOAD.name,
            ProcessColumn::Upload => PROCESS_UPLOAD.name,
            ProcessColumn::Threads => PROCESS_THREADS.name,
            ProcessColumn::User => "User",
            ProcessColumn::Pid => "PID",
            ProcessColumn::Path => "Path",
        }
    }

    /// One plain-words sentence about the column, shown when the user hovers
    /// its header.
    pub fn summary(self) -> &'static str {
        match self {
            ProcessColumn::Name => "The name of the program this Process runs.",
            ProcessColumn::Cpu => PROCESS_CPU.summary,
            ProcessColumn::Memory => PROCESS_MEMORY.summary,
            ProcessColumn::Gpu => PROCESS_GPU.summary,
            ProcessColumn::DiskRead => PROCESS_DISK_READ.summary,
            ProcessColumn::DiskWrite => PROCESS_DISK_WRITE.summary,
            ProcessColumn::Download => PROCESS_DOWNLOAD.summary,
            ProcessColumn::Upload => PROCESS_UPLOAD.summary,
            ProcessColumn::Threads => PROCESS_THREADS.summary,
            ProcessColumn::User => {
                "The user account this Process runs as, such as yours, or root for parts of macOS."
            }
            ProcessColumn::Pid => {
                "The Process ID: a number macOS gives each running Process, which no other \
                 running Process has."
            }
            ProcessColumn::Path => "Where the program file of this Process is on disk.",
        }
    }

    /// What the column shows for `process`, as the user reads it ("12.3%",
    /// "976 KB", "root"), or why it is unavailable.
    pub fn text(self, process: &Process) -> Value<String> {
        match self {
            ProcessColumn::Name => Value::Available(process.name.clone()),
            ProcessColumn::Cpu => metric_text(&PROCESS_CPU, &process.cpu_percent),
            ProcessColumn::Memory => metric_text(&PROCESS_MEMORY, &process.memory_bytes),
            ProcessColumn::Gpu => metric_text(&PROCESS_GPU, &process.gpu_percent),
            ProcessColumn::DiskRead => {
                metric_text(&PROCESS_DISK_READ, &process.disk_read_bytes_per_second)
            }
            ProcessColumn::DiskWrite => {
                metric_text(&PROCESS_DISK_WRITE, &process.disk_write_bytes_per_second)
            }
            ProcessColumn::Download => {
                metric_text(&PROCESS_DOWNLOAD, &process.download_bytes_per_second)
            }
            ProcessColumn::Upload => metric_text(&PROCESS_UPLOAD, &process.upload_bytes_per_second),
            ProcessColumn::Threads => metric_text(&PROCESS_THREADS, &process.threads),
            ProcessColumn::User => Value::Available(process.user.clone()),
            ProcessColumn::Pid => Value::Available(process.pid.to_string()),
            ProcessColumn::Path => process.path.clone(),
        }
    }

    /// What `process` sorts by in this column, or `None` when its value is
    /// unavailable.
    fn sort_key(self, process: &Process) -> Option<SortKey<'_>> {
        let number = |value: &Value<f64>| value.available().map(|value| SortKey::Number(*value));
        match self {
            ProcessColumn::Name => Some(SortKey::Text(&process.name)),
            ProcessColumn::Cpu => number(&process.cpu_percent),
            ProcessColumn::Memory => number(&process.memory_bytes),
            ProcessColumn::Gpu => number(&process.gpu_percent),
            ProcessColumn::DiskRead => number(&process.disk_read_bytes_per_second),
            ProcessColumn::DiskWrite => number(&process.disk_write_bytes_per_second),
            ProcessColumn::Download => number(&process.download_bytes_per_second),
            ProcessColumn::Upload => number(&process.upload_bytes_per_second),
            ProcessColumn::Threads => number(&process.threads),
            ProcessColumn::User => Some(SortKey::Text(&process.user)),
            ProcessColumn::Pid => Some(SortKey::Number(f64::from(process.pid))),
            ProcessColumn::Path => process.path.available().map(|path| SortKey::Text(path)),
        }
    }
}

/// A metric value as the user reads it, or why it is unavailable.
fn metric_text(metric: &Metric, value: &Value<f64>) -> Value<String> {
    match value {
        Value::Available(_) => Value::Available(metric.format(value)),
        Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
    }
}

enum SortKey<'a> {
    Text(&'a str),
    Number(f64),
}

impl SortKey<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (SortKey::Text(a), SortKey::Text(b)) => a
                .chars()
                .flat_map(char::to_lowercase)
                .cmp(b.chars().flat_map(char::to_lowercase)),
            (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(b),
            // One column always gives one kind of key.
            _ => Ordering::Equal,
        }
    }
}

/// Which way a column sorts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortOrder {
    /// Smallest first, or A to Z.
    Ascending,
    /// Largest first, or Z to A.
    Descending,
}

/// The column the Process table sorts by, and which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProcessSort {
    pub column: ProcessColumn,
    pub order: SortOrder,
}

impl ProcessSort {
    /// Orders `a` and `b`. An unavailable value comes after every value that
    /// is available, in either order, because it is unknown, not small. Equal
    /// values keep a steady order by PID, so rows do not jump between Samples.
    fn cmp(self, a: &Process, b: &Process) -> Ordering {
        let by_column = match (self.column.sort_key(a), self.column.sort_key(b)) {
            (Some(a), Some(b)) => match self.order {
                SortOrder::Ascending => a.cmp(&b),
                SortOrder::Descending => b.cmp(&a),
            },
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        by_column.then(a.pid.cmp(&b.pid))
    }
}

/// The rows of the flat Process table: the `processes` that match `search`,
/// sorted by `sort`.
///
/// A Process matches when its name contains `search` (ignoring case), or
/// when `search` is its PID. An empty `search` matches every Process.
pub fn process_rows<'a>(
    processes: &'a [Process],
    search: &str,
    sort: ProcessSort,
) -> Vec<&'a Process> {
    let search = search.trim();
    let pid: Option<u32> = search.parse().ok();
    let name_part = search.to_lowercase();
    let mut rows: Vec<&Process> = processes
        .iter()
        .filter(|process| {
            search.is_empty()
                || Some(process.pid) == pid
                || process.name.to_lowercase().contains(&name_part)
        })
        .collect();
    rows.sort_by(|a, b| sort.cmp(a, b));
    rows
}

/// A resource a Process uses, which the resource pages rank Processes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resource {
    Cpu,
    Memory,
    Gpu,
    DiskRead,
    DiskWrite,
    Download,
    Upload,
}

impl Resource {
    /// The Metric of one Process's use of this resource.
    pub fn metric(self) -> &'static Metric {
        match self {
            Resource::Cpu => &PROCESS_CPU,
            Resource::Memory => &PROCESS_MEMORY,
            Resource::Gpu => &PROCESS_GPU,
            Resource::DiskRead => &PROCESS_DISK_READ,
            Resource::DiskWrite => &PROCESS_DISK_WRITE,
            Resource::Download => &PROCESS_DOWNLOAD,
            Resource::Upload => &PROCESS_UPLOAD,
        }
    }

    /// How much of this resource `process` uses.
    pub fn value(self, process: &Process) -> &Value<f64> {
        match self {
            Resource::Cpu => &process.cpu_percent,
            Resource::Memory => &process.memory_bytes,
            Resource::Gpu => &process.gpu_percent,
            Resource::DiskRead => &process.disk_read_bytes_per_second,
            Resource::DiskWrite => &process.disk_write_bytes_per_second,
            Resource::Download => &process.download_bytes_per_second,
            Resource::Upload => &process.upload_bytes_per_second,
        }
    }

    fn column(self) -> ProcessColumn {
        match self {
            Resource::Cpu => ProcessColumn::Cpu,
            Resource::Memory => ProcessColumn::Memory,
            Resource::Gpu => ProcessColumn::Gpu,
            Resource::DiskRead => ProcessColumn::DiskRead,
            Resource::DiskWrite => ProcessColumn::DiskWrite,
            Resource::Download => ProcessColumn::Download,
            Resource::Upload => ProcessColumn::Upload,
        }
    }
}

/// The Processes that use the most of a resource.
#[derive(Debug, Clone, PartialEq)]
pub struct TopProcesses<'a> {
    /// The Processes that use the most, the largest user first.
    pub processes: Vec<&'a Process>,
    /// How many Processes are left out because their use of the resource is
    /// unavailable, so they cannot be ranked.
    pub unranked: usize,
}

/// The `count` Processes among `processes` that use the most of `resource`.
/// A Process whose use is unavailable is never ranked as if it used 0; it is
/// counted in [`TopProcesses::unranked`] instead.
pub fn top_processes(processes: &[Process], resource: Resource, count: usize) -> TopProcesses<'_> {
    let mut ranked: Vec<&Process> = processes
        .iter()
        .filter(|process| resource.value(process).available().is_some())
        .collect();
    let unranked = processes.len() - ranked.len();
    let sort = ProcessSort {
        column: resource.column(),
        order: SortOrder::Descending,
    };
    ranked.sort_by(|a, b| sort.cmp(a, b));
    ranked.truncate(count);
    TopProcesses {
        processes: ranked,
        unranked,
    }
}
