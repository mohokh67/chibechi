//! Process Detail: the deep view of one Process. The newest Sample gives the
//! Process and its parent/child tree; the Platform reads the rest, only for
//! the one Process whose Process Detail is open.

use std::cmp::Ordering;
use std::fmt;

use crate::{
    Ports, Process, ProcessColumn, ProcessSort, ProcessView, SortOrder, Subject, TableRow,
    Unavailable, Value, process_table,
};

/// Everything ChiBeChi shows about one Process.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessDetail {
    /// The Process as the newest Sample saw it.
    pub process: Process,
    /// The bundle path of the App the Process belongs to, if any.
    pub app_bundle: Option<String>,
    /// The Processes that lead to it in the parent/child tree: the first one
    /// (usually launchd) first, the Process that started it last. Each row
    /// has no rows under it.
    pub ancestors: Vec<TableRow>,
    /// The Processes it started, each with the Processes they started, by
    /// PID.
    pub children: Vec<TableRow>,
    /// What the Platform read about it just now.
    pub fields: DetailFields,
    /// The Listening Ports and Connections the Process holds in the newest
    /// Sample, or why they are unavailable: the Samples read the socket list
    /// only while Ports or this part of Process Detail shows
    /// ([`Monitor::watch_ports`](crate::Monitor::watch_ports)), and the
    /// Platform may see the sockets of this Process only through the Helper
    /// ([`DetailFields::sockets_hidden`]).
    pub network: Value<Ports>,
}

impl ProcessDetail {
    /// The detail of `process`, one of `processes` (the newest Sample), with
    /// the `fields` the Platform read for it and the `ports` of the newest
    /// Sample. Its threads are put busiest first.
    pub(crate) fn new(
        processes: &[Process],
        process: &Process,
        mut fields: DetailFields,
        ports: Result<Ports, Unavailable>,
    ) -> Self {
        if let Value::Available(threads) = &mut fields.threads {
            threads.sort_by(Thread::busiest_first);
        }
        let Family {
            app_bundle,
            ancestors,
            children,
        } = family(processes, process);
        // The Helper's socket list holds the sockets the Platform's own
        // read leaves out. Without the list, the Ports know why, unless they
        // never asked the Helper.
        if let (Some(hidden), Ok(ports)) = (&mut fields.sockets_hidden, &ports) {
            match &ports.protected_ports_hidden {
                None => fields.sockets_hidden = None,
                Some(Unavailable::NeedsEarlierSample) => {}
                Some(reason) => *hidden = reason.clone(),
            }
        }
        let network = match (&fields.sockets_hidden, ports) {
            (_, Err(reason)) => Value::Unavailable(reason),
            (Some(reason), Ok(_)) => Value::Unavailable(reason.clone()),
            (None, Ok(ports)) => Value::Available(ports.held_by(process)),
        };
        Self {
            process: process.clone(),
            app_bundle,
            ancestors,
            children,
            fields,
            network,
        }
    }
}

/// What the Platform reads for Process Detail, which no Sample holds.
///
/// macOS gives these fields only for the user's own Processes. For a
/// Protected Process in Limited Mode each one is
/// [`Unavailable::NeedsHelper`]. None of it is saved anywhere: the
/// environment can hold passwords and keys.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DetailFields {
    /// The program and its arguments, as the Process was started, such as
    /// `["/bin/zsh", "-l"]`.
    pub command_line: Value<Vec<String>>,
    /// The environment variables the Process started with.
    pub environment: Value<Environment>,
    /// Every thread of the Process.
    pub threads: Value<Vec<Thread>>,
    /// Every file, folder, pipe or socket the Process has open, by
    /// descriptor.
    pub open_files: Value<Vec<OpenFile>>,
    pub memory: ProcessMemory,
    /// How many page faults the Process had since it started.
    pub page_faults: Value<f64>,
    /// How many context switches the Process had since it started.
    pub context_switches: Value<f64>,
    /// Why the socket list of the Samples leaves out the sockets of this
    /// Process, or `None` when it holds them. macOS gives a normal app only
    /// the sockets of its own user's Processes (ADR 0006), so for a
    /// Protected Process the Platform says [`Unavailable::NeedsHelper`].
    /// [`ProcessDetail`] clears it while the socket list holds the Helper's,
    /// and else puts there why the Helper gave none.
    pub sockets_hidden: Option<Unavailable>,
}

impl DetailFields {
    /// Whether macOS hides any of the fields from ChiBeChi until the Helper
    /// is installed. The sockets are left out: whether the Helper gives them
    /// is known only while the network part reads them, and the user
    /// already has the Helper when it refuses a user who is not an admin.
    pub fn needs_helper(&self) -> bool {
        [
            reason(&self.command_line),
            reason(&self.environment),
            reason(&self.threads),
            reason(&self.open_files),
            reason(&self.memory.footprint_bytes),
            reason(&self.memory.resident_bytes),
            reason(&self.memory.compressed_bytes),
            reason(&self.page_faults),
            reason(&self.context_switches),
        ]
        .into_iter()
        .any(|reason| reason == Some(&Unavailable::NeedsHelper))
    }

    /// The command line on one line, quoted so that a shell reads back
    /// exactly the same arguments, such as `open -a 'Google Chrome'`. A
    /// Process chooses its own arguments, so if the user copies the line into
    /// Terminal, no argument can run another command, and no control
    /// character reaches the screen raw.
    pub fn command_line_text(&self) -> Value<String> {
        match &self.command_line {
            Value::Available(arguments) => Value::Available(
                arguments
                    .iter()
                    .enumerate()
                    .map(|(index, argument)| quoted(argument, index == 0))
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
        }
    }
}

fn reason<T>(value: &Value<T>) -> Option<&Unavailable> {
    match value {
        Value::Available(_) => None,
        Value::Unavailable(reason) => Some(reason),
    }
}

/// `argument` written so that a shell reads it back as one argument, with
/// no other meaning.
///
/// Only an argument made of letters, digits and `_ - . / : , + @ %` stays
/// bare, and `=` too, after the first character of any word but the
/// `first` one: bash reads `NAME=value` there as a variable to set, and zsh
/// reads `=name` as the path of a program. Any other argument is in single
/// quotes (`'\''` for a quote in it), or in `$'...'` with each control
/// character written as the escapes of its UTF-8 bytes, such as `$'\x1b'`
/// for ESC.
fn quoted(argument: &str, first: bool) -> String {
    let bare = !argument.is_empty()
        && argument.char_indices().all(|(index, char)| {
            char.is_ascii_alphanumeric()
                || "_-./:,+@%".contains(char)
                || (char == '=' && index > 0 && !first)
        });
    if bare {
        return argument.to_owned();
    }
    if !argument.chars().any(is_hidden) {
        return format!("'{}'", argument.replace('\'', r"'\''"));
    }
    let mut text = String::from("$'");
    for char in argument.chars() {
        match char {
            '\\' => text.push_str(r"\\"),
            // Byte by byte, which the bash 3.2 of macOS reads too. A raw
            // quote or `!` here would let the history expansion of an
            // interactive bash, which does not know `$'...'`, change the
            // line.
            char if is_hidden(char) || char == '\'' || char == '!' => {
                for byte in char.encode_utf8(&mut [0; 4]).bytes() {
                    text.push_str(&format!(r"\x{byte:02x}"));
                }
            }
            char => text.push(char),
        }
    }
    text.push('\'');
    text
}

/// Whether `char` would change the screen instead of showing on it: a
/// control character, such as ESC, or a mark that turns the direction of
/// the text around.
fn is_hidden(char: char) -> bool {
    char.is_control()
        || matches!(
            char,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// The environment variables of a Process, each written `NAME=value`.
///
/// A value can be a password or a key, so the debug text of an `Environment`
/// gives only how many variables it has: a log line or a failed test never
/// shows one.
#[derive(Clone, PartialEq, Default)]
pub struct Environment(pub Vec<String>);

impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Environment({} variables)", self.0.len())
    }
}

/// One thread: one line of work inside a Process.
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    /// The ID macOS gives the thread. No other thread on this Mac has it
    /// until the Mac restarts.
    pub id: u64,
    /// The name the program gave the thread, such as
    /// "com.apple.main-thread", or "" when it has none.
    pub name: String,
    /// CPU use since the previous read, where 100 is one core busy all the
    /// time.
    pub cpu_percent: Value<f64>,
}

impl Thread {
    /// The busiest thread first. A thread whose CPU use is unavailable comes
    /// after every thread whose use is known, because it is unknown, not
    /// small. Equal threads keep the order of their IDs.
    fn busiest_first(a: &Thread, b: &Thread) -> Ordering {
        match (a.cpu_percent.available(), b.cpu_percent.available()) {
            (Some(a), Some(b)) => b.total_cmp(a),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
        .then(a.id.cmp(&b.id))
    }
}

/// One thing a Process has open.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenFile {
    /// The number the Process uses for it, its file descriptor, such as 1
    /// for its output.
    pub descriptor: i32,
    pub kind: OpenFileKind,
    /// Where it is on disk, for a file, folder or device, when macOS says.
    pub path: Option<String>,
}

/// What kind of thing an open file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenFileKind {
    /// A file, folder or device on disk.
    File,
    /// A socket: a Listening Port, one end of a Connection, or a local link
    /// to another Process.
    Socket,
    /// A pipe: a one-way link to another Process, such as the output of one
    /// command into the next.
    Pipe,
    /// A queue where macOS tells the Process about events it waits for.
    EventQueue,
    /// Anything else, such as shared memory.
    Other,
}

impl OpenFileKind {
    /// The kind's name, as Process Detail shows it.
    pub fn name(self) -> &'static str {
        match self {
            OpenFileKind::File => "File",
            OpenFileKind::Socket => "Socket",
            OpenFileKind::Pipe => "Pipe",
            OpenFileKind::EventQueue => "Event queue",
            OpenFileKind::Other => "Other",
        }
    }
}

/// How much memory a Process uses, in bytes, in three ways.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProcessMemory {
    /// The memory only this Process uses, compressed memory included, as in
    /// the Memory column.
    pub footprint_bytes: Value<f64>,
    /// The memory of the Process that is in RAM now, memory it shares with
    /// other Processes included.
    pub resident_bytes: Value<f64>,
    /// The memory of the Process that macOS has compressed.
    pub compressed_bytes: Value<f64>,
}

/// The order of the rows under a Process.
const BY_PID: ProcessSort = ProcessSort {
    column: ProcessColumn::Pid,
    order: SortOrder::Ascending,
};

/// Where a Process is in the parent/child tree.
#[derive(Default)]
struct Family {
    /// The App of the Process.
    app_bundle: Option<String>,
    /// The rows of the Processes that lead to it, the first one first, with
    /// no rows under them.
    ancestors: Vec<TableRow>,
    /// The rows of the Processes under it.
    children: Vec<TableRow>,
}

/// Where `process` is in the parent/child tree of `processes`.
fn family(processes: &[Process], process: &Process) -> Family {
    let mut ancestors = Vec::new();
    let mut rows = process_table(processes, ProcessView::Tree, "", BY_PID);
    while let Some(index) = rows.iter().position(|row| leads_to(row, process)) {
        let mut row = rows.swap_remove(index);
        let children = std::mem::take(&mut row.children);
        if is_row_of(&row, process) {
            return Family {
                app_bundle: row.app_bundle,
                ancestors,
                children,
            };
        }
        ancestors.push(row);
        rows = children;
    }
    Family::default()
}

/// Whether `row` is the row of `process`.
fn is_row_of(row: &TableRow, process: &Process) -> bool {
    matches!(&row.subject, Subject::Process(found) if found.is_same_process(process))
}

/// Whether `row` is the row of `process`, or has it under it.
fn leads_to(row: &TableRow, process: &Process) -> bool {
    is_row_of(row, process) || row.children.iter().any(|child| leads_to(child, process))
}
