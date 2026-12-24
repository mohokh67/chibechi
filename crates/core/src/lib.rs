//! The ChiBeChi core: the data model, the Platform trait and the queries the
//! UI shows. It has no UI and never calls macOS directly: everything from
//! macOS comes in through a [`Platform`].

mod metric;
mod monitor;
mod network;
mod platform;
mod process;
mod sample;
mod system_settings;
mod wifi;

pub use metric::{
    Level, Levels, Metric, PROCESS_CPU, PROCESS_DOWNLOAD, PROCESS_MEMORY, PROCESS_THREADS,
    PROCESS_UPLOAD, TOTAL_CPU, Unit,
};
pub use monitor::{LIVE_SPAN, Monitor, Point, QueryError, TimeRange};
pub use network::{
    InterfaceKind, InterfaceTraffic, Network, NetworkInterface, NetworkSpeed, NetworkTotal,
};
pub use platform::{FakePlatform, Platform};
pub use process::{
    ProcessColumn, ProcessSort, Resource, SortOrder, TopProcesses, process_rows, top_processes,
};
pub use sample::{
    Cpu, Process, Sample, Timestamp, Unavailable, Value, read_sample_file, write_sample_line,
};
pub use system_settings::SettingsPane;
pub use wifi::{
    Band, Channel, Field, LocationPermission, NameMissing, NetworkName, WIFI_CHANNEL,
    WIFI_IP_ADDRESSES, WIFI_NETWORK_NAME, WiFi, WiFiMetric,
};
