//! The ChiBeChi core: the data model, the Platform trait and the queries the
//! UI shows. It has no UI and never calls macOS directly: everything from
//! macOS comes in through a [`Platform`].

mod metric;
mod monitor;
mod platform;
mod sample;
mod settings;
mod version_check;

pub use metric::{Level, Levels, Metric, TOTAL_CPU, Unit};
pub use monitor::{LIVE_SPAN, Monitor, Point, QueryError, TimeRange};
pub use platform::{FakePlatform, Platform};
pub use sample::{Cpu, Sample, Timestamp, Unavailable, Value, read_sample_file, write_sample_line};
pub use settings::{Settings, UpdateRate, read_settings_file, write_settings_file};
pub use version_check::{
    LATEST_RELEASE_URL, Release, ReleaseResponse, VERSION_CHECK_INTERVAL, VersionCheck,
    VersionCheckError, read_version_check_file, write_version_check_file,
};
