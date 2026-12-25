//! The System Process label, and the "Hide System Processes" filter. The
//! Protected Process label comes from the Platform, in `Process::protected`.

use serde::{Deserialize, Serialize};

use crate::{Process, Value};

/// The kind of volume that holds a program file, as the Platform finds it
/// from the file system, not from the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramVolume {
    /// The sealed, read-only system volume that macOS starts from.
    System,
    /// A cryptex of macOS: a sealed, read-only part that macOS updates on
    /// its own, such as Safari and WebKit.
    Cryptex,
    /// Any other volume, such as the writable data volume with the user's
    /// files and Apps. macOS links a few folders under `/System` and `/usr`
    /// to it, such as `/usr/local` and `/usr/libexec/cups`.
    Other,
}

/// The folders where the programs that ship with macOS live: the only
/// folders of the sealed system volume that hold programs. macOS links every
/// other top folder, such as `/Applications`, `/Library` and `/Users`, to
/// other volumes.
pub const SYSTEM_FOLDERS: [&str; 4] = ["/System/", "/usr/", "/bin/", "/sbin/"];

/// Folders inside [`SYSTEM_FOLDERS`] that are always on the writable data
/// volume: other programs install into `/usr/local`, and
/// `/System/Volumes/Data` is the data volume itself. Checked as well as the
/// volume, as a second guard.
const DATA_FOLDERS: [&str; 2] = ["/usr/local/", "/System/Volumes/Data/"];

impl Process {
    /// Whether this is a System Process: its program lives under `/System`,
    /// `/usr`, `/bin` or `/sbin`, on the read-only system volume or in a
    /// cryptex of macOS. The volume decides, because some folders under
    /// `/System` and `/usr`, such as `/usr/local`, are on the writable data
    /// volume, where any program could hide.
    ///
    /// Unavailable when the path is, or when the program is under those
    /// folders and its volume is unavailable: never a guess.
    pub fn is_system_process(&self) -> Value<bool> {
        let path = match &self.path {
            Value::Available(path) => path,
            Value::Unavailable(reason) => return Value::Unavailable(reason.clone()),
        };
        let under = |folder: &&str| path.starts_with(folder);
        if !SYSTEM_FOLDERS.iter().any(under) || DATA_FOLDERS.iter().any(under) {
            return Value::Available(false);
        }
        match &self.volume {
            Value::Available(volume) => Value::Available(matches!(
                volume,
                ProgramVolume::System | ProgramVolume::Cryptex
            )),
            Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
        }
    }
}

/// The Processes that stay shown while "Hide System Processes" is on: every
/// one that is not a System Process. A Process whose label is unavailable
/// stays, so nothing is hidden on a guess.
pub fn without_system_processes<'a>(
    processes: impl IntoIterator<Item = &'a Process>,
) -> Vec<&'a Process> {
    processes
        .into_iter()
        .filter(|process| !is_known_system_process(process))
        .collect()
}

/// Whether "Hide System Processes" hides `process`: only when it is known to
/// be a System Process.
pub(crate) fn is_known_system_process(process: &Process) -> bool {
    process.is_system_process() == Value::Available(true)
}
