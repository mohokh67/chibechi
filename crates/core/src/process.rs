//! Process queries: the rows of the Process table, and the top Processes by a
//! resource for the resource pages.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::time::Duration;

use crate::app::{app_bundles, app_name};
use crate::{
    Metric, PROCESS_CPU, PROCESS_DISK_READ, PROCESS_DISK_WRITE, PROCESS_DOWNLOAD, PROCESS_GPU,
    PROCESS_MEMORY, PROCESS_THREADS, PROCESS_UPLOAD, Process, Subject, Timestamp, Value,
};

/// How long ChiBeChi keeps a value that it reads less often than once a
/// Sample, to save CPU time: the values of an idle Process ([`IDLE_AFTER`]),
/// the GPU use of a Process that leaves the GPU idle for that long, the
/// Sensors while their page is closed
/// ([`Monitor::watch_sensors`](crate::Monitor::watch_sensors)), and the
/// Process list and all GPU use by Process while the Overview is open
/// ([`Monitor::watch_processes`](crate::Monitor::watch_processes)).
pub const IDLE_READ_INTERVAL: Duration = Duration::from_secs(5);

/// How long a Process's CPU time must stay the same before ChiBeChi reads its
/// CPU, memory, disk and thread values only once in [`IDLE_READ_INTERVAL`].
/// Most Processes sit idle, and reading one costs CPU time.
pub const IDLE_AFTER: Duration = Duration::from_secs(1);

impl Process {
    /// Whether the CPU, memory, disk and thread values were read for the
    /// Sample at `timestamp`, not kept from an earlier read of an idle
    /// Process ([`Process::idle_read_at`]).
    pub(crate) fn usage_read_for(&self, timestamp: Timestamp) -> bool {
        self.idle_read_at.is_none_or(|read_at| read_at == timestamp)
    }
}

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
    SystemProcess,
    ProtectedProcess,
    Path,
}

impl ProcessColumn {
    /// Every column, in the order the table shows them.
    pub const ALL: [ProcessColumn; 14] = [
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
        ProcessColumn::SystemProcess,
        ProcessColumn::ProtectedProcess,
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
            ProcessColumn::SystemProcess => "System Process",
            ProcessColumn::ProtectedProcess => "Protected Process",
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
            ProcessColumn::SystemProcess => {
                "Yes when this Process runs a program that ships with macOS itself, from the \
                 part of the disk that macOS keeps read-only."
            }
            ProcessColumn::ProtectedProcess => {
                "Yes when another user, such as root or a system account, runs this Process, \
                 so seeing all its numbers or acting on it needs admin rights."
            }
            ProcessColumn::Path => "Where the program file of this Process is on disk.",
        }
    }

    /// Whether the Helper reads this column for a Protected Process. It does
    /// not read disk use, so that stays "needs the Helper" with it in use
    /// too.
    pub fn read_by_helper(self) -> bool {
        matches!(
            self,
            ProcessColumn::Cpu
                | ProcessColumn::Memory
                | ProcessColumn::Download
                | ProcessColumn::Upload
                | ProcessColumn::Threads
                | ProcessColumn::Path
        )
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
            ProcessColumn::SystemProcess => label_text(&process.is_system_process()),
            ProcessColumn::ProtectedProcess => label_text(&process.protected),
            ProcessColumn::Path => process.path.clone(),
        }
    }

    /// The note a value of this column shows when it counts `processes` (one
    /// Process, every Process of an App, or all of them) and can be up to
    /// [`IDLE_READ_INTERVAL`] old, because one of them is read less often
    /// ([`Process::idle_read_at`], or [`Process::gpu_read_less_often`] for GPU
    /// use).
    /// `None` when the value is from the newest Sample.
    pub fn idle_note(self, processes: &[Process]) -> Option<String> {
        let seconds = IDLE_READ_INTERVAL.as_secs();
        let (read_less_often, which) = match self {
            ProcessColumn::Cpu
            | ProcessColumn::Memory
            | ProcessColumn::DiskRead
            | ProcessColumn::DiskWrite
            | ProcessColumn::Threads => (
                processes.iter().any(|p| p.idle_read_at.is_some()),
                String::from("a Process that uses no CPU"),
            ),
            ProcessColumn::Gpu => (
                processes.iter().any(|p| p.gpu_read_less_often),
                format!(
                    "a Process whose GPU time has not grown for {seconds} seconds, and every \
                     Process while the Overview is open,"
                ),
            ),
            _ => return None,
        };
        read_less_often.then(|| {
            format!(
                "Counts a Process read less often: ChiBeChi reads {which} only once every \
                 {seconds} seconds, to save CPU time, so this can be up to {seconds} seconds old."
            )
        })
    }

    /// What the column shows for the row of `subject`: for a Process, as
    /// [`ProcessColumn::text`]; for an App, the totals of its Processes, the
    /// users they run as and where its bundle is. An App has no PID of its
    /// own.
    pub fn subject_text(self, subject: &Subject) -> Value<String> {
        let app = match subject {
            Subject::App(app) => app,
            Subject::Process(process) => return self.text(process),
        };
        match self {
            ProcessColumn::Name => Value::Available(app.name.clone()),
            ProcessColumn::Cpu => metric_text(&PROCESS_CPU, &app.total(|p| &p.cpu_percent)),
            ProcessColumn::Memory => metric_text(&PROCESS_MEMORY, &app.total(|p| &p.memory_bytes)),
            ProcessColumn::Gpu => metric_text(&PROCESS_GPU, &app.total(|p| &p.gpu_percent)),
            ProcessColumn::DiskRead => metric_text(
                &PROCESS_DISK_READ,
                &app.total(|p| &p.disk_read_bytes_per_second),
            ),
            ProcessColumn::DiskWrite => metric_text(
                &PROCESS_DISK_WRITE,
                &app.total(|p| &p.disk_write_bytes_per_second),
            ),
            ProcessColumn::Download => metric_text(
                &PROCESS_DOWNLOAD,
                &app.total(|p| &p.download_bytes_per_second),
            ),
            ProcessColumn::Upload => {
                metric_text(&PROCESS_UPLOAD, &app.total(|p| &p.upload_bytes_per_second))
            }
            ProcessColumn::Threads => metric_text(&PROCESS_THREADS, &app.total(|p| &p.threads)),
            ProcessColumn::User => Value::Available(app.users()),
            ProcessColumn::Pid => Value::Available(String::new()),
            ProcessColumn::SystemProcess => label_text(&app.all(Process::is_system_process)),
            ProcessColumn::ProtectedProcess => label_text(&app.any(|p| p.protected.clone())),
            ProcessColumn::Path => Value::Available(app.bundle_path.clone()),
        }
    }

    /// What `process` sorts by in this column, or `None` when its value is
    /// unavailable.
    fn sort_key(self, process: &Process) -> Option<SortKey<'_>> {
        let number = |value: &Value<f64>| value.available().map(|value| SortKey::Number(*value));
        match self {
            ProcessColumn::Name => Some(SortKey::Text(Cow::Borrowed(&process.name))),
            ProcessColumn::Cpu => number(&process.cpu_percent),
            ProcessColumn::Memory => number(&process.memory_bytes),
            ProcessColumn::Gpu => number(&process.gpu_percent),
            ProcessColumn::DiskRead => number(&process.disk_read_bytes_per_second),
            ProcessColumn::DiskWrite => number(&process.disk_write_bytes_per_second),
            ProcessColumn::Download => number(&process.download_bytes_per_second),
            ProcessColumn::Upload => number(&process.upload_bytes_per_second),
            ProcessColumn::Threads => number(&process.threads),
            ProcessColumn::User => Some(SortKey::Text(Cow::Borrowed(&process.user))),
            ProcessColumn::Pid => Some(SortKey::Number(f64::from(process.pid))),
            ProcessColumn::SystemProcess => label_key(&process.is_system_process()),
            ProcessColumn::ProtectedProcess => label_key(&process.protected),
            ProcessColumn::Path => process
                .path
                .available()
                .map(|path| SortKey::Text(Cow::Borrowed(path))),
        }
    }

    /// What the row of `subject` sorts by in this column, or `None` when its
    /// value is unavailable. An App sorts by its totals, and by its lowest
    /// PID in the PID column.
    fn subject_sort_key(self, subject: &Subject) -> Option<SortKey<'_>> {
        let app = match subject {
            Subject::App(app) => app,
            Subject::Process(process) => return self.sort_key(process),
        };
        let number = |total: Value<f64>| total.available().map(|total| SortKey::Number(*total));
        match self {
            ProcessColumn::Name => Some(SortKey::Text(Cow::Borrowed(&app.name))),
            ProcessColumn::Cpu => number(app.total(|p| &p.cpu_percent)),
            ProcessColumn::Memory => number(app.total(|p| &p.memory_bytes)),
            ProcessColumn::Gpu => number(app.total(|p| &p.gpu_percent)),
            ProcessColumn::DiskRead => number(app.total(|p| &p.disk_read_bytes_per_second)),
            ProcessColumn::DiskWrite => number(app.total(|p| &p.disk_write_bytes_per_second)),
            ProcessColumn::Download => number(app.total(|p| &p.download_bytes_per_second)),
            ProcessColumn::Upload => number(app.total(|p| &p.upload_bytes_per_second)),
            ProcessColumn::Threads => number(app.total(|p| &p.threads)),
            ProcessColumn::User => Some(SortKey::Text(Cow::Owned(app.users()))),
            ProcessColumn::Pid => Some(SortKey::Number(f64::from(lowest_pid(subject)))),
            ProcessColumn::SystemProcess => label_key(&app.all(Process::is_system_process)),
            ProcessColumn::ProtectedProcess => label_key(&app.any(|p| p.protected.clone())),
            ProcessColumn::Path => Some(SortKey::Text(Cow::Borrowed(&app.bundle_path))),
        }
    }
}

/// The PID that orders equal rows: a Process's own, or the lowest of an
/// App's Processes.
fn lowest_pid(subject: &Subject) -> u32 {
    subject
        .processes()
        .iter()
        .map(|process| process.pid)
        .min()
        .unwrap_or(0)
}

/// A label as a table cell shows it: "Yes" or "No".
fn yes_no(label: bool) -> &'static str {
    if label { "Yes" } else { "No" }
}

/// A label as the user reads it, or why it is unavailable.
fn label_text(label: &Value<bool>) -> Value<String> {
    match label {
        Value::Available(label) => Value::Available(yes_no(*label).to_owned()),
        Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
    }
}

/// What a label sorts by, or `None` when it is unavailable.
fn label_key(label: &Value<bool>) -> Option<SortKey<'static>> {
    label
        .available()
        .map(|label| SortKey::Text(Cow::Borrowed(yes_no(*label))))
}

/// A metric value as the user reads it, or why it is unavailable.
fn metric_text(metric: &Metric, value: &Value<f64>) -> Value<String> {
    match value {
        Value::Available(_) => Value::Available(metric.format(value)),
        Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
    }
}

enum SortKey<'a> {
    Text(Cow<'a, str>),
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
    pub(crate) fn cmp(self, a: &Process, b: &Process) -> Ordering {
        self.cmp_keys(self.column.sort_key(a), self.column.sort_key(b))
            .then(a.pid.cmp(&b.pid))
    }

    /// Orders the rows of `a` and `b`, App rows and Process rows alike, the
    /// same way as [`ProcessSort::cmp`].
    pub(crate) fn cmp_subjects(self, a: &Subject, b: &Subject) -> Ordering {
        self.cmp_keys(
            self.column.subject_sort_key(a),
            self.column.subject_sort_key(b),
        )
        .then(lowest_pid(a).cmp(&lowest_pid(b)))
    }

    fn cmp_keys(self, a: Option<SortKey<'_>>, b: Option<SortKey<'_>>) -> Ordering {
        match (a, b) {
            (Some(a), Some(b)) => match self.order {
                SortOrder::Ascending => a.cmp(&b),
                SortOrder::Descending => b.cmp(&a),
            },
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
}

/// What the user typed in the search box.
pub(crate) struct Search {
    text: String,
    pid: Option<u32>,
}

impl Search {
    pub(crate) fn new(search: &str) -> Self {
        let search = search.trim();
        Self {
            text: search.to_lowercase(),
            pid: search.parse().ok(),
        }
    }

    /// Whether `process`, which belongs to the App with `bundle_path` if
    /// any, matches: its name or its App's name contains the search
    /// (ignoring case), or the search is its PID. An empty search matches
    /// every Process.
    pub(crate) fn matches(&self, process: &Process, bundle_path: Option<&str>) -> bool {
        let contains = |name: &str| name.to_lowercase().contains(&self.text);
        self.text.is_empty()
            || Some(process.pid) == self.pid
            || contains(&process.name)
            || bundle_path.is_some_and(|bundle_path| contains(app_name(bundle_path)))
    }
}

/// The rows of the flat Process table: the `processes` that match `search`,
/// sorted by `sort`.
///
/// A Process matches when its name or its App's name contains `search`
/// (ignoring case), or when `search` is its PID. An empty `search` matches
/// every Process.
pub fn process_rows<'a>(
    processes: &'a [Process],
    search: &str,
    sort: ProcessSort,
) -> Vec<&'a Process> {
    rows_with_apps(processes, search, sort)
        .into_iter()
        .map(|(process, _)| process)
        .collect()
}

/// The rows of [`process_rows`], each with the bundle path of the App its
/// Process belongs to, if any.
pub(crate) fn rows_with_apps<'a>(
    processes: &'a [Process],
    search: &str,
    sort: ProcessSort,
) -> Vec<(&'a Process, Option<&'a str>)> {
    let search = Search::new(search);
    let mut rows: Vec<(&Process, Option<&str>)> = processes
        .iter()
        .zip(app_bundles(processes))
        .filter(|(process, bundle_path)| search.matches(process, *bundle_path))
        .collect();
    rows.sort_by(|(a, _), (b, _)| sort.cmp(a, b));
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
    /// Every resource.
    pub const ALL: [Resource; 2] = [Resource::Cpu, Resource::Memory];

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

    /// The Process table's column for this resource.
    pub fn column(self) -> ProcessColumn {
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
    // Put the top ones first and sort only them: a page asks for 5 of about
    // 1,000 Processes on each Sample.
    if count < ranked.len() {
        ranked.select_nth_unstable_by(count, |a, b| sort.cmp(a, b));
        ranked.truncate(count);
    }
    ranked.sort_unstable_by(|a, b| sort.cmp(a, b));
    TopProcesses {
        processes: ranked,
        unranked,
    }
}
