//! Apps: a `.app` bundle plus every Process it launched, and which App each
//! Process belongs to.

use std::collections::HashMap;

use rustc_hash::FxHashMap;

use crate::{Process, Value};

/// One App: a `.app` bundle plus every Process it launched, such as helpers
/// and XPC services.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// The bundle's name without ".app", such as "Google Chrome".
    pub name: String,
    /// Where the bundle is, such as "/Applications/Google Chrome.app".
    pub bundle_path: String,
    /// Every Process of the App, in the order of the Sample.
    pub processes: Vec<Process>,
}

impl App {
    /// Whether `other`, maybe from another Sample, is this App: the same
    /// bundle. Its Processes may differ, as they start and end.
    pub fn is_same_app(&self, other: &App) -> bool {
        self.bundle_path == other.bundle_path
    }

    /// The Processes of the App that macOS holds responsible for
    /// themselves: the App itself, which Quit asks to quit the way Cmd-Q
    /// does. Its helpers and XPC services end with it. Usually there is one.
    pub(crate) fn main_processes(&self) -> impl Iterator<Item = &Process> {
        self.processes
            .iter()
            .filter(|process| process.responsible_pid == Value::Available(process.pid))
    }

    /// The total of `value` over every Process of the App. A total that
    /// leaves a Process out would look smaller than the real use, so one
    /// unavailable value makes the total unavailable, for the same reason.
    pub(crate) fn total(&self, value: impl Fn(&Process) -> &Value<f64>) -> Value<f64> {
        let mut total = 0.0;
        for process in &self.processes {
            match value(process) {
                Value::Available(value) => total += value,
                Value::Unavailable(reason) => return Value::Unavailable(reason.clone()),
            }
        }
        Value::Available(total)
    }

    /// Whether every Process of the App has a label, such as "System
    /// Process". One known No makes it No; otherwise an unknown label makes
    /// it unknown, because that Process could be either.
    pub(crate) fn all(&self, label: impl Fn(&Process) -> Value<bool>) -> Value<bool> {
        combine_labels(self.processes.iter().map(label), false)
    }

    /// Whether any Process of the App has a label, such as "Protected
    /// Process". One known Yes makes it Yes; otherwise an unknown label makes
    /// it unknown, because that Process could be either.
    pub(crate) fn any(&self, label: impl Fn(&Process) -> Value<bool>) -> Value<bool> {
        combine_labels(self.processes.iter().map(label), true)
    }

    /// The user accounts its Processes run as, A to Z, such as "alice, root".
    pub(crate) fn users(&self) -> String {
        user_list(self.processes.iter())
    }
}

/// `deciding` as soon as one of `labels` is known to be `deciding`, else
/// the first reason a label is unknown, else the opposite of `deciding`.
fn combine_labels(labels: impl Iterator<Item = Value<bool>>, deciding: bool) -> Value<bool> {
    let mut unknown = None;
    for label in labels {
        match label {
            Value::Available(label) if label == deciding => return Value::Available(deciding),
            Value::Available(_) => {}
            Value::Unavailable(reason) => {
                unknown.get_or_insert(reason);
            }
        }
    }
    unknown.map_or(Value::Available(!deciding), Value::Unavailable)
}

/// The user accounts `processes` run as, A to Z, each once, such as "alice,
/// root".
pub(crate) fn user_list<'a>(processes: impl Iterator<Item = &'a Process>) -> String {
    let mut users: Vec<&str> = processes.map(|process| process.user.as_str()).collect();
    users.sort_unstable();
    users.dedup();
    users.join(", ")
}

/// One App or one Process: what a row of the Process table shows, and what a
/// Process Action is for.
#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "most rows are Processes, so boxing them would only add an allocation per row"
)]
pub enum Subject {
    App(App),
    Process(Process),
}

impl Subject {
    /// Whether `other`, maybe from another Sample, is the same App or the
    /// same Process. A Process is the same only with the same PID and PID
    /// version.
    pub fn is_same(&self, other: &Subject) -> bool {
        match (self, other) {
            (Subject::App(a), Subject::App(b)) => a.is_same_app(b),
            (Subject::Process(a), Subject::Process(b)) => a.is_same_process(b),
            _ => false,
        }
    }

    /// The one Process, or every Process of the App.
    pub fn processes(&self) -> &[Process] {
        match self {
            Subject::App(app) => &app.processes,
            Subject::Process(process) => std::slice::from_ref(process),
        }
    }
}

/// Every App among `processes`, in the order the Sample lists their first
/// Process. A Process that belongs to no App is in none of them.
pub fn apps(processes: &[Process]) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    let mut index_by_bundle: HashMap<&str, usize> = HashMap::new();
    for (process, bundle_path) in processes.iter().zip(app_bundles(processes)) {
        let Some(bundle_path) = bundle_path else {
            continue;
        };
        let index = *index_by_bundle.entry(bundle_path).or_insert_with(|| {
            apps.push(App {
                name: app_name(bundle_path).to_owned(),
                bundle_path: bundle_path.to_owned(),
                processes: Vec::new(),
            });
            apps.len() - 1
        });
        apps[index].processes.push(process.clone());
    }
    apps
}

/// For each of `processes`, the bundle path of the App it belongs to, or
/// `None` when it belongs to no App, as [`app_bundle`] tells.
pub(crate) fn app_bundles(processes: &[Process]) -> Vec<Option<&str>> {
    let by_pid: FxHashMap<u32, &Process> = processes
        .iter()
        .map(|process| (process.pid, process))
        .collect();
    processes
        .iter()
        .map(|process| app_bundle(process, &by_pid))
        .collect()
}

/// Each of `chosen`, some of the Processes of one Sample, with the bundle path
/// of the App it belongs to, as [`app_bundles`] tells. Only the Processes of
/// `all`, the whole Sample, that macOS holds responsible for `chosen` are
/// looked up, so the rest of the Sample costs nothing. The Diagnosis asks on
/// every Sample, so the pairs come one by one, with no list made of them.
pub(crate) fn app_bundles_of<'a>(
    chosen: Vec<&'a Process>,
    all: &'a [Process],
) -> impl Iterator<Item = (&'a Process, Option<&'a str>)> {
    let mut responsible: Vec<u32> = chosen
        .iter()
        .filter_map(|process| process.responsible_pid.available().copied())
        .collect();
    responsible.sort_unstable();
    responsible.dedup();
    let by_pid: FxHashMap<u32, &Process> = all
        .iter()
        .filter(|process| responsible.binary_search(&process.pid).is_ok())
        .map(|process| (process.pid, process))
        .collect();
    chosen
        .into_iter()
        .map(move |process| (process, app_bundle(process, &by_pid)))
}

/// The bundle path of the App `process` belongs to, or `None` when it
/// belongs to no App. `by_pid` holds the Processes of the same Sample by
/// PID; only the one macOS holds responsible for `process` is needed.
///
/// A Process belongs to the App that macOS holds responsible for it. When
/// macOS gives no answer, or names a Process outside any `.app` bundle, it
/// belongs to the `.app` bundle that holds its own program file. A Process
/// with neither belongs to no App.
fn app_bundle<'a>(process: &'a Process, by_pid: &FxHashMap<u32, &'a Process>) -> Option<&'a str> {
    responsible(process, by_pid)
        .and_then(bundle_path)
        .or_else(|| bundle_path(process))
}

/// The App's name: its bundle's file name without ".app".
pub(crate) fn app_name(bundle_path: &str) -> &str {
    let file_name = bundle_path.rsplit('/').next().unwrap_or(bundle_path);
    file_name.strip_suffix(".app").unwrap_or(file_name)
}

/// The other Process of the same Sample that macOS holds responsible for
/// `process`, if there is one.
///
/// macOS keeps the responsible PID after that Process ends, and may give
/// the PID to a new Process. The responsible Process always started before
/// `process`, so a Process with that PID that started later is a new one.
/// The start time decides, not the PID version: the PID version rises again
/// when `process` runs another program, so it could look newer than the new
/// Process. When either start time is unknown, ChiBeChi cannot tell, so it
/// names no responsible Process.
fn responsible<'a>(process: &Process, by_pid: &FxHashMap<u32, &'a Process>) -> Option<&'a Process> {
    let pid = *process.responsible_pid.available()?;
    if pid == process.pid {
        return None;
    }
    let responsible = by_pid.get(&pid)?;
    let started_first = responsible.started_at.available()? <= process.started_at.available()?;
    started_first.then_some(*responsible)
}

/// The outermost `.app` bundle that holds the program file of `process`. A
/// helper inside a bundle that is inside another bundle belongs to the
/// outer one.
fn bundle_path(process: &Process) -> Option<&str> {
    let path = process.path.available()?;
    let end = path.find(".app/")? + ".app".len();
    Some(&path[..end])
}
