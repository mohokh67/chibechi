//! The ChiBeChi core: the data model, the Platform trait and the queries the
//! UI shows. It has no UI and never calls macOS directly: everything from
//! macOS comes in through a [`Platform`].

mod action;
mod app;
mod metric;
mod monitor;
mod platform;
mod ports;
mod process;
mod process_detail;
mod process_view;
mod sample;

pub use action::{
    ActionCheck, ActionError, ActionReport, ActionRequest, ActionResult, ActionTarget,
    Confirmation, ProcessAction, QUIT_WAIT, Signal, check_action, check_app_action,
    is_critical_pid,
};
pub use app::{App, Subject, apps};
pub use metric::{
    CONNECTION_BYTES_IN, CONNECTION_BYTES_OUT, Level, Levels, Metric, PROCESS_COMPRESSED_MEMORY,
    PROCESS_CONTEXT_SWITCHES, PROCESS_CPU, PROCESS_FOOTPRINT, PROCESS_MEMORY, PROCESS_PAGE_FAULTS,
    PROCESS_RESIDENT_MEMORY, PROCESS_THREADS, THREAD_CPU, TOTAL_CPU, Unit,
};
pub use monitor::{LIVE_SPAN, Monitor, Point, QueryError, TimeRange};
pub use platform::{FakePlatform, Platform};
pub use ports::{
    Connection, Exposure, ListeningPort, Owner, Ports, Protocol, Socket, SocketId, TcpState,
};
pub use process::{
    ProcessColumn, ProcessSort, Resource, SortOrder, TopProcesses, process_rows, top_processes,
};
pub use process_detail::{
    DetailFields, Environment, OpenFile, OpenFileKind, ProcessDetail, ProcessMemory, Thread,
};
pub use process_view::{ProcessView, TableRow, process_table};
pub use sample::{
    Cpu, Process, Sample, Timestamp, Unavailable, Value, read_sample_file, write_sample_line,
};
