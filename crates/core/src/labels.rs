//! The System Process label, and the "Hide System Processes" filter. The
//! Protected Process label comes from the Platform, in `Process::protected`.

use crate::{Process, Unavailable, Value};

/// The folders of the read-only system volume, where the programs that ship
/// with macOS live.
const SYSTEM_FOLDERS: [&str; 4] = ["/System/", "/usr/", "/bin/", "/sbin/"];

/// Folders inside [`SYSTEM_FOLDERS`] that are on the writable data volume:
/// other programs install into `/usr/local`, and `/System/Volumes/Data` is
/// the data volume itself.
const DATA_FOLDERS: [&str; 2] = ["/usr/local/", "/System/Volumes/Data/"];

impl Process {
    /// Whether this is a System Process: its program lives on the read-only
    /// system volume, under `/System`, `/usr` (but not `/usr/local`), `/bin`
    /// or `/sbin`. Unavailable when the path is, never a guess.
    ///
    /// The path must be resolved, as macOS gives it for a running program:
    /// symlinks, `..` and letter case already followed to the real file. So
    /// a program started as `/usr/bin/../../Users/alice/tool` is not a System
    /// Process, and a path with `..` left in it gives no label at all.
    pub fn is_system_process(&self) -> Value<bool> {
        let path = match &self.path {
            Value::Available(path) => path,
            Value::Unavailable(reason) => return Value::Unavailable(reason.clone()),
        };
        if !is_resolved(path) {
            return Value::Unavailable(Unavailable::MacOsError(
                "the program path is not resolved".into(),
            ));
        }
        let under = |folder: &&str| path.starts_with(folder);
        Value::Available(SYSTEM_FOLDERS.iter().any(under) && !DATA_FOLDERS.iter().any(under))
    }
}

/// Whether `path` starts at `/` and has no empty, `.` or `..` parts, as a
/// resolved path has.
fn is_resolved(path: &str) -> bool {
    path.strip_prefix('/')
        .is_some_and(|rest| rest.split('/').all(|part| !matches!(part, "" | "." | "..")))
}

/// The Processes that stay shown while "Hide System Processes" is on: every
/// one that is not a System Process. A Process whose label is unavailable
/// stays, so nothing is hidden on a guess.
pub fn without_system_processes<'a>(
    processes: impl IntoIterator<Item = &'a Process>,
) -> Vec<&'a Process> {
    processes
        .into_iter()
        .filter(|process| process.is_system_process() != Value::Available(true))
        .collect()
}
