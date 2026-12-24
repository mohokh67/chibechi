//! The ChiBeChi core: the data model, the Platform trait and the queries the
//! UI shows. It has no UI and never calls macOS directly: everything from
//! macOS comes in through a [`Platform`].

mod disk;
mod metric;
mod monitor;
mod platform;
mod process;
mod sample;

pub use disk::{Disk, DiskMetric, SPACE_USED, Ssd, SsdMetric, Volume};
pub use metric::{
    Level, Levels, Metric, PROCESS_CPU, PROCESS_DISK_READ, PROCESS_DISK_WRITE, PROCESS_MEMORY,
    PROCESS_THREADS, TOTAL_CPU, Unit,
};
pub use monitor::{LIVE_SPAN, Monitor, Point, QueryError, TimeRange};
pub use platform::{FakePlatform, Platform};
pub use process::{
    ProcessColumn, ProcessSort, Resource, SortOrder, TopProcesses, process_rows, top_processes,
};
pub use sample::{
    Cpu, Process, Sample, Timestamp, Unavailable, Value, read_sample_file, write_sample_line,
};
