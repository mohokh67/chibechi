//! The ChiBeChi core: the data model, the Platform trait and the queries the
//! UI shows. It has no UI and never calls macOS directly: everything from
//! macOS comes in through a [`Platform`].

mod monitor;
mod platform;
mod sample;

pub use monitor::{LIVE_SPAN, Monitor, Point, QueryError, TimeRange};
pub use platform::{FakePlatform, Platform};
pub use sample::{Cpu, Sample, Timestamp, Unavailable, Value, read_sample_file, write_sample_line};
