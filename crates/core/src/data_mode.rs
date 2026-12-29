//! The data mode: whether ChiBeChi has full data or runs in Limited Mode.

use crate::{Process, ProcessColumn, Unavailable, Value};

/// Whether ChiBeChi has full data or runs in Limited Mode.
///
/// It comes from the data itself, not from a setting: ChiBeChi asks the Helper
/// for the values macOS hides on every Sample, and each value the Helper did
/// not give stays "needs the Helper".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataMode {
    /// The Helper is in use and reads what it can of the data macOS hides. A
    /// value it does not give can still be unavailable.
    FullData,
    /// ChiBeChi runs without the Helper, so values that macOS shows only to
    /// admins are marked "needs the Helper".
    LimitedMode,
}

impl DataMode {
    /// The mode of a Sample with `processes`. It is full data only when the
    /// Sample has a Process list and no value in it needs the Helper. Without
    /// a list ChiBeChi cannot tell, so it does not claim full data.
    pub(crate) fn of(processes: &Value<Vec<Process>>) -> Self {
        match processes {
            Value::Available(processes) if !processes.iter().any(needs_helper) => {
                DataMode::FullData
            }
            _ => DataMode::LimitedMode,
        }
    }

    /// Whether a value unavailable for `reason` links to the Helper install
    /// step: only a value that needs the Helper, and only in Limited Mode.
    /// With the Helper in use, a value it does not give keeps its plain text,
    /// because installing the Helper again would not fill it.
    pub fn links_to_install(self, reason: &Unavailable) -> bool {
        self == DataMode::LimitedMode && *reason == Unavailable::NeedsHelper
    }

    /// Whether a value of `column` unavailable for `reason` links to the
    /// Helper install step: as [`DataMode::links_to_install`], and only when
    /// the Helper reads that column, so the link never promises a value the
    /// Helper does not give.
    pub fn column_links_to_install(self, column: ProcessColumn, reason: &Unavailable) -> bool {
        column.read_by_helper() && self.links_to_install(reason)
    }

    /// The name the mode indicator shows.
    pub fn name(self) -> &'static str {
        match self {
            DataMode::FullData => "Full data",
            DataMode::LimitedMode => "Limited Mode",
        }
    }

    /// One plain-words sentence about the mode, shown when the user hovers
    /// the mode indicator and on the onboarding screen.
    pub fn summary(self) -> &'static str {
        match self {
            DataMode::FullData => {
                "The Helper is in use: it reads the data that macOS hides about Protected \
                 Processes, as far as it can."
            }
            DataMode::LimitedMode => {
                "ChiBeChi runs without the Helper: it shows what macOS gives it and marks each \
                 value that macOS hides as \"needs the Helper\"."
            }
        }
    }
}

/// Whether macOS hid a value of `process` that the Helper gives every user.
/// Network use is not one: the Helper gives it only to an admin, so without
/// it ChiBeChi can still have the Helper in use.
fn needs_helper(process: &Process) -> bool {
    fn hidden<T>(value: &Value<T>) -> bool {
        matches!(value, Value::Unavailable(Unavailable::NeedsHelper))
    }
    hidden(&process.path)
        || hidden(&process.cpu_percent)
        || hidden(&process.memory_bytes)
        || hidden(&process.disk_read_bytes_per_second)
        || hidden(&process.disk_write_bytes_per_second)
        || hidden(&process.threads)
}
