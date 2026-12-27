//! Answers two questions about macOS that only root can answer, so a person
//! runs it by hand:
//!
//! 1. Does root see the network use of other users' Processes through the
//!    NetworkStatistics framework, without Apple's private entitlement
//!    (ADR 0005)?
//! 2. Does root see the environment of Apple's own programs while System
//!    Integrity Protection (SIP) is on?
//!
//! Build it as yourself, then run the program itself with sudo. Never use
//! `sudo cargo`: it leaves files of root in `target`.
//!
//! ```sh
//! cargo build -p chibechi --example root_probe
//! sudo target/debug/examples/root_probe
//! ```
//!
//! It only reads, and prints only counts and macOS's error texts: no address,
//! environment, user, program or command line. Run it during a download. Run
//! it without sudo first: that answers nothing, but its count of own Processes
//! that moved data says how many root should see as another user's.

use std::collections::{BTreeMap, HashSet};
use std::process::Command;
use std::thread;

use chibechi::platform::MacPlatform;
use chibechi_core::{Monitor, Process, Unavailable, UpdateRate, Value};
use chibechi_helper::detail::read_detail;

/// How many Samples measure the network use, one per second.
const SAMPLES: u32 = 10;

fn main() {
    // SAFETY: no preconditions.
    let root = unsafe { libc::geteuid() } == 0;
    let sip_on = sip_is_on();
    println!("Runs as root: {}", yes_or_no(root));
    println!("SIP fully on: {}", yes_or_no(sip_on));

    let mut monitor = Monitor::new(MacPlatform::new());
    let network = NetworkUse::measure(&mut monitor);
    println!("\n1. Network use through NetworkStatistics, over {SAMPLES} s");
    println!(
        "   own Processes that moved data: {}",
        network.own_moved.len()
    );
    println!(
        "   other users' Processes with byte counts: {}",
        network.others_counted.len()
    );
    println!(
        "   other users' Processes that moved data: {}",
        network.others_moved.len()
    );
    print_errors(&network.errors);
    println!("   Answer: {}", network.answer(root));

    let (mut apple, mut other) = (Environments::default(), Environments::default());
    for process in monitor.processes().expect("macOS lists the Processes") {
        match process.is_system_process() {
            Value::Available(true) => apple.read(process.pid),
            Value::Available(false) => other.read(process.pid),
            Value::Unavailable(_) => {}
        }
    }
    println!("\n2. Environment of running programs");
    apple.print("Apple's own programs");
    other.print("other programs");
    println!("   Answer: {}", apple.answer(root, sip_on));
}

/// Which Processes the framework gave network use for, by PID.
#[derive(Default)]
struct NetworkUse {
    own_moved: HashSet<u32>,
    others_counted: HashSet<u32>,
    others_moved: HashSet<u32>,
    errors: BTreeMap<String, u32>,
}

impl NetworkUse {
    fn measure(monitor: &mut Monitor<MacPlatform>) -> Self {
        monitor.watch_process_traffic(true);
        // Speeds come from the second Sample on.
        monitor.take_sample();
        let mut network = Self::default();
        for _ in 0..SAMPLES {
            thread::sleep(UpdateRate::OneSecond.interval());
            monitor.take_sample();
            for process in monitor.processes().expect("macOS lists the Processes") {
                network.add(process);
            }
        }
        monitor.watch_process_traffic(false);
        network
    }

    fn add(&mut self, process: &Process) {
        let other_user = process.protected == Value::Available(true);
        match (
            &process.download_bytes_per_second,
            &process.upload_bytes_per_second,
        ) {
            (Value::Available(download), Value::Available(upload)) => {
                let moved = if other_user {
                    self.others_counted.insert(process.pid);
                    &mut self.others_moved
                } else {
                    &mut self.own_moved
                };
                if download + upload > 0.0 {
                    moved.insert(process.pid);
                }
            }
            (Value::Unavailable(Unavailable::MacOsError(error)), _) => {
                *self.errors.entry(error.clone()).or_default() += 1;
            }
            _ => {}
        }
    }

    fn answer(&self, root: bool) -> &'static str {
        if !root {
            NEEDS_ROOT
        } else if !self.others_moved.is_empty() {
            "YES, root gets other users' byte counts."
        } else if !self.others_counted.is_empty() {
            "NOT CLEAR, root gets other users' sockets, but none moved data. Run it again during a download."
        } else if !self.errors.is_empty() {
            "NOT CLEAR, the framework failed."
        } else {
            "NO, root gets no other user's sockets."
        }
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
