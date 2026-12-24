//! The data mode: whether ChiBeChi has full data or runs in Limited Mode.

use crate::{Process, Unavailable, Value};

/// Whether ChiBeChi has full data or runs in Limited Mode.
///
/// It comes from the data itself, not from a setting: ChiBeChi asks the Helper
/// for the values macOS hides on every Sample, and each value the Helper did
/// not give stays "needs the Helper".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataMode {
    /// The Helper reads what macOS hides, so no value is missing.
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
                "The Helper reads the data that macOS hides about Protected Processes, so no \
                 value is missing."
            }
            DataMode::LimitedMode => {
                "ChiBeChi runs without the Helper: it shows what macOS gives it and marks each \
                 value that macOS hides as \"needs the Helper\"."
            }
        }
    }
}

/// Whether macOS hid a value of `process` that the Helper reads.
fn needs_helper(process: &Process) -> bool {
    fn hidden<T>(value: &Value<T>) -> bool {
        matches!(value, Value::Unavailable(Unavailable::NeedsHelper))
    }
    hidden(&process.path)
        || hidden(&process.cpu_percent)
        || hidden(&process.memory_bytes)
        || hidden(&process.threads)
}
