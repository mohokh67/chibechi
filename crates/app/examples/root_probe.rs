//! Answers four questions about macOS that only root can answer, so a person
//! runs it by hand:
//!
//! 1. Does root see the network use of Protected Processes through the
//!    NetworkStatistics framework, without Apple's private entitlement
//!    (ADR 0005)?
//! 2. Does root see it through the network statistics kernel control too? This
//!    is the Helper's own read (`chibechi_helper::traffic::read_traffic`), so
//!    it checks that read without a signed Helper.
//! 3. Does root see the environment of Apple's own programs while System
//!    Integrity Protection (SIP) is on?
//! 4. Does root get the disk totals of Protected Processes? This is the
//!    Helper's own read too (`chibechi_helper::libproc::read_usage`).
//!
//! Build it as yourself, then run the program itself with sudo. Never use
//! `sudo cargo`: it leaves files of root in `target`.
//!
//! ```sh
//! cargo build -p chibechi --example root_probe
//! sudo target/debug/examples/root_probe
//! ```
//!
//! It takes about 15 seconds. Run it during a download, with `sudo` from your
//! own account. Without sudo it answers nothing.
//!
//! It only reads, and prints only counts and macOS's error texts: no address,
//! environment, user, program or command line.
//!
//! The network and disk parts read the same 10 seconds and count Processes in
//! three groups, by the user each Process runs as: root, you (the user who ran
//! sudo), and anyone else. For ChiBeChi running as you, the Protected
//! Processes are those of root and of anyone else, so only they answer the
//! questions. `Process::protected` cannot tell them apart here: it compares
//! with the user of this program, which is root under sudo.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::process::Command;
use std::thread;
use std::time::Duration;

use chibechi::platform::{MacPlatform, thread_cpu_time};
use chibechi_core::{Monitor, Process, Unavailable, UpdateRate, Value};
use chibechi_helper::detail::read_detail;
use chibechi_helper::libproc::{Usage, read_usage, short_info};
use chibechi_helper::traffic::{TrafficList, read_traffic};

/// How many times each part measures the network use, one per second.
const SAMPLES: u32 = 10;

const ROOT: u32 = 0;

fn main() {
    // SAFETY: no preconditions.
    let runs_as = unsafe { libc::geteuid() };
    let root = runs_as == ROOT;
    let user = if root { sudo_user() } else { Some(runs_as) };
    let sip_on = sip_is_on();
    println!("Runs as root: {}", yes_or_no(root));
    println!("Started with sudo: {}", yes_or_no(root && user.is_some()));
    println!("SIP fully on: {}", yes_or_no(sip_on));

    let mut monitor = Monitor::new(MacPlatform::new());
    let mut owners = Owners::new(user);
    monitor.take_sample();
    let usages_before = read_usages(&monitor);
    let (framework, control) = measure(&mut monitor, &mut owners);
    let disk = DiskUse::between(&usages_before, &read_usages(&monitor), &mut owners);

    println!("\n1. Network use through the NetworkStatistics framework, over {SAMPLES} s");
    framework.print();
    println!(
        "   (of {} Processes, only those that moved data count as seen here)",
        if root { "root's" } else { "your" }
    );
    println!("   Answer: {}", framework.answer(root, user));

    println!(
        "\n2. Network use through the kernel control, the Helper's own read, same {SAMPLES} s"
    );
    control.seen.print();
    println!(
        "   Protected Processes the framework saw move data: {}, of them seen here too: {}",
        framework.moved.protected().count(),
        framework
            .moved
            .protected()
            .filter(|process| control.seen.moved.contains(process))
            .count()
    );
    println!("   most sockets in one read: {}", control.most_sockets);
    println!(
        "   mean CPU time of one read: {:.2} ms",
        control.mean_cpu_time().as_secs_f64() * 1_000.0
    );
    println!("   Answer: {}", control.seen.answer(root, user));

    let (mut apple, mut other) = (Environments::default(), Environments::default());
    for process in monitor.processes().expect("macOS lists the Processes") {
        match process.is_system_process() {
            Value::Available(true) => apple.read(process.pid),
            Value::Available(false) => other.read(process.pid),
            Value::Unavailable(_) => {}
        }
    }
    println!("\n3. Environment of running programs");
    apple.print("Apple's own programs");
    other.print("other programs");
    println!("   Answer: {}", apple.answer(root, sip_on));

    println!("\n4. Disk totals through the Helper's own read, same {SAMPLES} s");
    disk.print();
    println!("   Answer: {}", disk.answer(root, user));
}

/// The user who ran sudo, or `None` when root started this program itself.
fn sudo_user() -> Option<u32> {
    let uid = env::var("SUDO_UID").ok()?.parse().ok()?;
    (uid != ROOT).then_some(uid)
}

/// Reads the network use with both sources, right after each other, so they
/// see the same traffic.
fn measure(monitor: &mut Monitor<MacPlatform>, owners: &mut Owners) -> (NetworkUse, Control) {
    let (mut framework, mut control) = (NetworkUse::default(), Control::default());
    monitor.watch_process_traffic(true);
    // Both count from the second read on.
    monitor.take_sample();
    control.read(owners);
    for _ in 0..SAMPLES {
        thread::sleep(UpdateRate::OneSecond.interval());
        monitor.take_sample();
        for process in monitor.processes().expect("macOS lists the Processes") {
            framework.add_speeds(process, owners);
        }
        control.read(owners);
    }
    monitor.watch_process_traffic(false);
    (framework, control)
}

/// Whose a Process is.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    Root,
    /// The user who ran this program, before sudo.
    You,
    AnyoneElse,
}

/// Every [`Owner`], and how the output names their Processes.
const OWNERS: [(Owner, &str); 3] = [
    (Owner::Root, "root's Processes"),
    (Owner::You, "your Processes"),
    (Owner::AnyoneElse, "anyone else's Processes"),
];

/// A Process, by PID and PID version (ADR 0004).
type ProcessId = (u32, Option<u32>);

/// Finds whose each Process is, and remembers it.
struct Owners {
    user: Option<u32>,
    known: HashMap<ProcessId, Owner>,
}

impl Owners {
    fn new(user: Option<u32>) -> Self {
        Self {
            user,
            known: HashMap::new(),
        }
    }

    /// Whose `process` is, or `None` when it has ended.
    fn of(&mut self, process: ProcessId) -> Option<Owner> {
        if let Some(owner) = self.known.get(&process) {
            return Some(*owner);
        }
        let uid = short_info(process.0)?.pbsi_uid;
        let owner = if uid == ROOT {
            Owner::Root
        } else if Some(uid) == self.user {
            Owner::You
        } else {
            Owner::AnyoneElse
        };
        self.known.insert(process, owner);
        Some(owner)
    }
}

/// Processes, each with whose it is.
#[derive(Default)]
struct Processes(HashSet<(Owner, ProcessId)>);

impl Processes {
    fn count(&self, owner: Owner) -> usize {
        self.0.iter().filter(|(of, _)| *of == owner).count()
    }

    fn contains(&self, process: &(Owner, ProcessId)) -> bool {
        self.0.contains(process)
    }

    /// Those that are Protected Processes for ChiBeChi running as the user.
    fn protected(&self) -> impl Iterator<Item = &(Owner, ProcessId)> {
        self.0.iter().filter(|(owner, _)| *owner != Owner::You)
    }
}

/// Which Processes one source gave network use for.
#[derive(Default)]
struct NetworkUse {
    /// Those with a socket.
    with_sockets: Processes,
    moved: Processes,
    errors: BTreeMap<String, u32>,
}

impl NetworkUse {
    /// Adds the speeds the framework gave for `process`.
    fn add_speeds(&mut self, process: &Process, owners: &mut Owners) {
        let id = (process.pid, process.pid_version.available().copied());
        match (
            &process.download_bytes_per_second,
            &process.upload_bytes_per_second,
        ) {
            (Value::Available(download), Value::Available(upload)) => {
                let moved = download + upload > 0.0;
                // The reader gives a Process of this program's own user 0
                // when it has no socket, so 0 proves a socket only for the
                // Processes of others.
                let has_socket = moved || process.protected == Value::Available(true);
                self.add(id, has_socket, moved, owners);
            }
            (Value::Unavailable(Unavailable::MacOsError(error)), _) => {
                self.add_error(error.clone());
            }
            _ => {}
        }
    }

    fn add(&mut self, process: ProcessId, has_socket: bool, moved: bool, owners: &mut Owners) {
        let Some(owner) = owners.of(process) else {
            return;
        };
        if has_socket {
            self.with_sockets.0.insert((owner, process));
        }
        if moved {
            self.moved.0.insert((owner, process));
        }
    }

    fn add_error(&mut self, error: String) {
        *self.errors.entry(error).or_default() += 1;
    }

    fn print(&self) {
        for (owner, whose) in OWNERS {
            println!(
                "   {whose}: {} seen with a socket, {} moved data",
                self.with_sockets.count(owner),
                self.moved.count(owner)
            );
        }
        print_errors(&self.errors);
    }

    /// Whether root gets the network use of Protected Processes, when `user`
    /// ran sudo.
    fn answer(&self, root: bool, user: Option<u32>) -> &'static str {
        if !root {
            NEEDS_ROOT
        } else if user.is_none() {
            NEEDS_SUDO
        } else if self.moved.protected().next().is_some() {
            "YES, root gets byte counts of Protected Processes."
        } else if self.with_sockets.protected().next().is_some() {
            "NOT CLEAR, root sees sockets of Protected Processes, but none moved data. Run it again."
        } else if !self.errors.is_empty() {
            "NOT CLEAR, macOS gave an error."
        } else {
            "NO, root sees no socket of a Protected Process."
        }
    }
}

/// What the Helper's own read gives for each Process, or why it gives nothing.
type Usages = HashMap<ProcessId, Result<Usage, Unavailable>>;

/// Reads the usage of each Process in the newest Sample of `monitor`.
fn read_usages(monitor: &Monitor<MacPlatform>) -> Usages {
    monitor
        .processes()
        .expect("macOS lists the Processes")
        .iter()
        .map(|process| {
            let id = (process.pid, process.pid_version.available().copied());
            (id, read_usage(process.pid))
        })
        .collect()
}

/// Which Processes the Helper's own read gave disk totals for.
#[derive(Default)]
struct DiskUse {
    given: Processes,
    /// Those with a total above 0.
    used: Processes,
    /// Those with a total that grew between the two reads.
    moved: Processes,
    errors: BTreeMap<String, u32>,
}

impl DiskUse {
    fn between(before: &Usages, after: &Usages, owners: &mut Owners) -> Self {
        let mut disk = Self::default();
        for (process, usage) in after {
            // A Process with no owner has ended.
            let Some(owner) = owners.of(*process) else {
                continue;
            };
            let usage = match usage {
                Ok(usage) => usage,
                Err(reason) => {
                    *disk.errors.entry(reason.to_string()).or_default() += 1;
                    continue;
                }
            };
            disk.given.0.insert((owner, *process));
            if usage.disk_read_bytes + usage.disk_written_bytes > 0 {
                disk.used.0.insert((owner, *process));
            }
            if let Some(Ok(earlier)) = before.get(process)
                && (usage.disk_read_bytes > earlier.disk_read_bytes
                    || usage.disk_written_bytes > earlier.disk_written_bytes)
            {
                disk.moved.0.insert((owner, *process));
            }
        }
        disk
    }

    fn print(&self) {
        for (owner, whose) in OWNERS {
            println!(
                "   {whose}: {} given, {} used the disk since they started, {} in this time",
                self.given.count(owner),
                self.used.count(owner),
                self.moved.count(owner)
            );
        }
        print_errors(&self.errors);
    }

    /// Whether root gets the disk totals of Protected Processes, when `user`
    /// ran sudo.
    fn answer(&self, root: bool, user: Option<u32>) -> &'static str {
        if !root {
            NEEDS_ROOT
        } else if user.is_none() {
            NEEDS_SUDO
        } else if self.moved.protected().next().is_some() {
            "YES, root gets the disk totals of Protected Processes, and they grow."
        } else if self.used.protected().next().is_some() {
            "NOT CLEAR, root gets totals of Protected Processes, but none grew. Run it again."
        } else if self.given.protected().next().is_some() {
            "NO, every total of a Protected Process is 0."
        } else {
            "NO, macOS gives root no usage of a Protected Process."
        }
    }
}

/// The Helper's own read, run here by this program.
#[derive(Default)]
struct Control {
    seen: NetworkUse,
    previous: Option<TrafficList>,
    most_sockets: usize,
    reads: u32,
    cpu_time: Duration,
}

impl Control {
    /// Reads the byte counts once, and adds the Processes whose sockets moved
    /// data since the previous read.
    fn read(&mut self, owners: &mut Owners) {
        let started = thread_cpu_time();
        let result = read_traffic();
        self.cpu_time += thread_cpu_time().saturating_sub(started);
        self.reads += 1;
        let list = match result {
            Ok(list) => list,
            Err(reason) => {
                self.seen.add_error(reason.to_string());
                self.previous = None;
                return;
            }
        };
        self.most_sockets = self.most_sockets.max(list.sockets.len());
        if let Some(previous) = &self.previous {
            let before: HashMap<u64, (u64, u64)> = previous
                .sockets
                .iter()
                .map(|socket| (socket.id, (socket.received, socket.sent)))
                .collect();
            for socket in &list.sockets {
                let moved = match before.get(&socket.id) {
                    Some((received, sent)) => socket.received > *received || socket.sent > *sent,
                    // Nobody knows when an older socket moved its bytes.
                    None => {
                        socket.start_ticks > previous.read_at_ticks
                            && socket.received + socket.sent > 0
                    }
                };
                let process = (socket.pid, Some(socket.pid_version));
                self.seen.add(process, true, moved, owners);
            }
        }
        self.previous = Some(list);
    }

    fn mean_cpu_time(&self) -> Duration {
        self.cpu_time / self.reads.max(1)
    }
}

/// How many Processes macOS gave the environment of.
#[derive(Default)]
struct Environments {
    given: u32,
    /// macOS gave the command line, with no environment after it.
    left_out: u32,
    errors: BTreeMap<String, u32>,
}

impl Environments {
    /// Reads the environment of the Process `pid` and keeps only whether
    /// macOS gave it.
    fn read(&mut self, pid: u32) {
        let detail = read_detail(pid);
        match (detail.command_line, detail.environment) {
            (_, Value::Available(_)) => self.given += 1,
            (Value::Available(_), _) => self.left_out += 1,
            (_, Value::Unavailable(reason)) => {
                *self.errors.entry(reason.to_string()).or_default() += 1;
            }
        }
    }

    fn print(&self, programs: &str) {
        println!(
            "   {programs}: given for {}, left out for {}",
            self.given, self.left_out
        );
        print_errors(&self.errors);
    }

    fn answer(&self, root: bool, sip_on: bool) -> &'static str {
        if !root {
            NEEDS_ROOT
        } else if !sip_on {
            "NOT CLEAR, SIP is not fully on."
        } else if self.given == 0 && self.left_out == 0 {
            "NOT CLEAR, every read failed."
        } else if self.given == 0 {
            "NO, macOS leaves it out for root too."
        } else if self.left_out == 0 {
            "YES, root gets it."
        } else {
            "FOR SOME, root gets it only for a part of them."
        }
    }
}

const NEEDS_ROOT: &str = "UNKNOWN, this needs root. Run the program again with sudo.";
const NEEDS_SUDO: &str =
    "NOT CLEAR, root started this itself. Run it with sudo from your own account.";

/// Whether macOS says that System Integrity Protection is fully on.
fn sip_is_on() -> bool {
    let status = Command::new("/usr/bin/csrutil")
        .arg("status")
        .output()
        .expect("csrutil ships with macOS");
    String::from_utf8_lossy(&status.stdout).contains("status: enabled.")
}

fn yes_or_no(answer: bool) -> &'static str {
    if answer { "yes" } else { "no" }
}

fn print_errors(errors: &BTreeMap<String, u32>) {
    for (error, times) in errors {
        println!("   not read, {times} times: {error}");
    }
}
