//! The ChiBeChi core: the data model, the Platform trait and the queries the
//! UI shows. It has no UI and never calls macOS directly: everything from
//! macOS comes in through a [`Platform`].

mod action;
mod app;
mod cpu;
mod data_mode;
mod diagnosis;
mod disk;
mod gpu;
mod history;
mod labels;
mod launchd;
mod memory;
mod metric;
mod monitor;
mod network;
mod overview;
mod platform;
mod ports;
mod process;
mod process_detail;
mod process_view;
mod protected_traffic;
mod sample;
mod sample_times;
mod sampling;
mod sensor;
mod settings;
mod system_settings;
mod thermal;
mod version_check;
mod watches;
mod wifi;

pub use action::{
    ActionCheck, ActionError, ActionReport, ActionRequest, ActionResult, ActionTarget,
    Confirmation, ProcessAction, QUIT_WAIT, Signal, check_action, check_app_action,
    is_critical_pid,
};
pub use app::{App, Subject, app_bundles_of, apps};
pub use cpu::{
    CLUSTER_LOAD, ClusterKind, CpuCluster, CpuCore, CpuDetail, LoadAverage, cluster_names,
};
pub use data_mode::DataMode;
pub use diagnosis::{Chart, Check, DIAGNOSIS_SPAN, Evidence, Finding, NextStep, TopUser};
pub use disk::{Disk, DiskMetric, DiskTotals, SPACE_USED, Ssd, SsdMetric, Volume};
pub use gpu::{Gpu, GpuMetric};
pub use history::{HISTORY_SIZE_CAP, History, HistoryError, HistoryReader, SavedFinding};
pub use labels::{ProgramVolume, SYSTEM_FOLDERS, without_system_processes};
pub use launchd::{LaunchdDefinitions, LaunchdNextStep, LaunchdService};
pub use memory::{Memory, MemoryMetric, MemoryPressure};
pub use metric::{
    CONNECTION_BYTES_IN, CONNECTION_BYTES_OUT, Level, Levels, Metric, PROCESS_COMPRESSED_MEMORY,
    PROCESS_CONTEXT_SWITCHES, PROCESS_CPU, PROCESS_DISK_READ, PROCESS_DISK_WRITE, PROCESS_DOWNLOAD,
    PROCESS_FOOTPRINT, PROCESS_GPU, PROCESS_MEMORY, PROCESS_PAGE_FAULTS, PROCESS_RESIDENT_MEMORY,
    PROCESS_THREADS, PROCESS_UPLOAD, THREAD_CPU, TOTAL_CPU, Unit,
};
pub use monitor::{LIVE_SPAN, Monitor, Point, QueryError, RANGE_POINTS, TimeRange};
pub use network::{
    InterfaceKind, InterfaceTraffic, Network, NetworkInterface, NetworkSpeed, NetworkTotal,
};
pub use overview::{SavedOverview, Tile, TileValue};
pub use platform::{FakePlatform, FakeReader, Platform, SampleReader};
pub use ports::{
    Connection, Exposure, HelperSockets, HiddenPorts, ListeningPort, Owner, PortList, PortRows,
    Ports, Protocol, Socket, SocketId, TcpState, port_list,
};
pub use process::{
    IDLE_AFTER, IDLE_READ_INTERVAL, ProcessColumn, ProcessSort, Resource, SortOrder, TopProcesses,
    process_rows, top_processes,
};
pub use process_detail::{
    DetailFields, Environment, OpenFile, OpenFileKind, ProcessDetail, ProcessMemory, Thread,
};
pub use process_view::{ProcessView, TableRow, process_table};
pub use protected_traffic::{HelperTraffic, SocketTraffic};
pub use sample::{
    Cpu, Process, Sample, Timestamp, Unavailable, Value, read_sample_file, write_sample_line,
};
pub use sample_times::{SampleTimes, read_is_due, shortest_gap};
pub use sampling::SharedMonitor;
pub use sensor::{Battery, BatteryDetail, Sensor, Sensors};
pub use settings::{
    Appearance, ChartFill, DockIcon, LevelColors, Settings, TopListLength, UpdateRate,
    read_settings_file, write_settings_file,
};
pub use system_settings::SettingsPane;
pub use thermal::{THERMAL_STATE, ThermalState};
pub use version_check::{
    CheckAnswer, LATEST_RELEASE_URL, Release, ReleaseResponse, VERSION_CHECK_INTERVAL,
    VersionCheck, VersionCheckError, read_version_check_file, write_version_check_file,
};
pub use watches::{CLOSED_INTERVAL, OnShow, Watches};
pub use wifi::{
    Band, Channel, Field, LocationPermission, NameMissing, NetworkName, WIFI_CHANNEL,
    WIFI_IP_ADDRESSES, WIFI_NETWORK_NAME, WiFi, WiFiMetric,
};
