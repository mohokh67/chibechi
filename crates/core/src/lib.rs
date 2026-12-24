//! The ChiBeChi core: the data model, the Platform trait and the queries the
//! UI shows. It has no UI and never calls macOS directly: everything from
//! macOS comes in through a [`Platform`].

mod cpu;
mod metric;
mod monitor;
mod platform;
mod process;
mod sample;

pub use cpu::{
    CLUSTER_LOAD, ClusterKind, CpuCluster, CpuCore, CpuDetail, LoadAverage, cluster_names,
};
pub use metric::{
    Level, Levels, Metric, PROCESS_CPU, PROCESS_MEMORY, PROCESS_THREADS, TOTAL_CPU, Unit,
};
pub use monitor::{LIVE_SPAN, Monitor, Point, QueryError, TimeRange};
pub use platform::{FakePlatform, Platform};
pub use process::{
    ProcessColumn, ProcessSort, Resource, SortOrder, TopProcesses, process_rows, top_processes,
};
pub use sample::{
    Cpu, Process, Sample, Timestamp, Unavailable, Value, read_sample_file, write_sample_line,
};
