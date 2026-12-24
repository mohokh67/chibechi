//! Live suite: the core API against the real Platform on this Mac.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime};

use chibechi::platform::MacPlatform;
use chibechi_core::{
    ActionCheck, ActionError, ActionResult, ActionTarget, App, Environment, Exposure,
    LaunchdService, ListeningPort, Monitor, OpenFileKind, Platform, Ports, Process, ProcessAction,
    ProcessColumn, ProcessSort, ProcessView, Protocol, Signal, SortOrder, Subject, TableRow,
    TcpState, TimeRange, Unavailable, Value, Volume, apps, check_action, check_app_action,
    process_table,
};

#[test]
fn total_cpu_is_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    // macOS adds CPU ticks in bursts, with gaps of up to about a second, so
    // a Sample right after another may have no ticks to measure yet.
    let percent = (0..30)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(100));
            monitor.take_sample();
            let points = monitor.total_cpu(TimeRange::Live).unwrap();
            points.last().unwrap().value.available().copied()
        })
        .expect("a later Sample measures total CPU load");

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    assert!(
        (0.0..=100.0).contains(&percent),
        "{percent}% is out of range"
    );
}

#[test]
fn every_running_process_appears_including_protected_processes() {
    let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let processes = monitor.processes().unwrap();
    let find = |pid: u32| -> &Process {
        processes
            .iter()
            .find(|process| process.pid == pid)
            .unwrap_or_else(|| panic!("PID {pid} is missing"))
    };

    let sleep = find(child.id());
    assert_eq!(sleep.name, "sleep");
    assert_eq!(sleep.path, Value::Available(String::from("/bin/sleep")));

    // This test's own Process is fully measured.
    let own = find(std::process::id());
    assert_eq!(own.user, sleep.user);
    assert_eq!(own.protected, Value::Available(false));
    assert_eq!(sleep.protected, Value::Available(false));
    let cpu = *own.cpu_percent.available().expect("own CPU is measured");
    assert!(cpu >= 0.0, "{cpu}%");
    assert!(*own.memory_bytes.available().expect("own memory") > 1_000_000.0);
    assert!(*own.threads.available().expect("own threads") >= 1.0);

    // launchd is a Protected Process: its name, user and path are known, but
    // macOS hides its usage without the Helper.
    let launchd = find(1);
    assert_eq!(launchd.name, "launchd");
    assert_eq!(launchd.user, "root");
    assert_eq!(launchd.protected, Value::Available(true));
    assert_eq!(
        launchd.path,
        Value::Available(String::from("/sbin/launchd"))
    );
    for value in [
        &launchd.cpu_percent,
        &launchd.memory_bytes,
        &launchd.threads,
    ] {
        assert_eq!(value, &Value::Unavailable(Unavailable::NeedsHelper));
    }

    // kernel_task has no executable file, so it is named by its short name.
    let kernel_task = find(0);
    assert_eq!(kernel_task.name, "kernel_task");
    assert_eq!(kernel_task.user, "root");

    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn without_the_helper_a_protected_process_needs_it_for_every_process_action() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    let processes = monitor.processes().unwrap();
    // A plain cargo build has no Team ID, so it never asks the Helper: this
    // is Limited Mode. The checks only say what would happen; nothing is sent.
    let root = processes
        .iter()
        .find(|process| process.pid > 1 && process.user == "root")
        .expect("a Process other than launchd runs as root");
    assert_eq!(root.protected, Value::Available(true));

    for action in [
        ProcessAction::Quit,
        ProcessAction::ForceKill,
        ProcessAction::Suspend,
        ProcessAction::Resume,
        ProcessAction::SendSignal(Signal::SIGHUP),
    ] {
        let ActionCheck::NeedsHelper(reason) = check_action(root, action) else {
            panic!(
                "{} on {} does not need the Helper",
                action.name(),
                root.name
            );
        };
        assert!(reason.contains("Limited Mode"), "{reason}");
    }
    let launchd = processes.iter().find(|process| process.pid == 1).unwrap();
    assert!(matches!(
        check_action(launchd, ProcessAction::Suspend),
        ActionCheck::Blocked(_)
    ));
}

/// A CUPS filter that ships with macOS, in a folder on the data volume.
const CUPS_FILTER: &str = "/usr/libexec/cups/filter/gziptoany";

#[test]
fn labels_follow_the_real_program_file_and_its_user() {
    // A copy of sleep outside the system volume, started through a path
    // that begins with /usr. macOS runs a copied system program only after
    // it is signed again.
    let folder = std::env::temp_dir().join(format!("chibechi-labels-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let copy = folder.join("sleep");
    signed_copy("/bin/sleep", &copy);
    let disguised = format!("/usr/bin/../..{}", copy.display());
    let copied_sleep = Child::start(Command::new(&disguised).arg("30"));
    let system_sleep = Child::start(Command::new("/bin/sleep").arg("30"));
    // A CUPS filter: macOS links /usr/libexec/cups to the writable data
    // volume. With no file named, it waits for its input.
    let cups_filter = Child::start(
        Command::new(CUPS_FILTER)
            .args(["1", "alice", "title", "1", ""])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );

    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    let processes = monitor.processes().unwrap();
    let find = |pid: u32| -> &Process {
        processes
            .iter()
            .find(|process| process.pid == pid)
            .unwrap_or_else(|| panic!("PID {pid} is missing"))
    };
    let labels = |process: &Process| (process.is_system_process(), process.protected.clone());
    let yes = || Value::Available(true);
    let no = || Value::Available(false);

    // macOS gives the real place of the copy, so ".." cannot fake a System
    // Process.
    let copied = find(copied_sleep.pid());
    let real_path = std::fs::canonicalize(&copy).unwrap();
    assert_eq!(
        copied.path,
        Value::Available(real_path.to_string_lossy().into_owned())
    );
    assert_eq!(labels(copied), (no(), no()));
    // The same program in /bin is a System Process run by this user.
    assert_eq!(labels(find(system_sleep.pid())), (yes(), no()));
    // launchd ships with macOS and runs as root.
    let launchd = find(1);
    assert_eq!(launchd.volume, Value::Available(Volume::System));
    assert_eq!(labels(launchd), (yes(), yes()));
    // A program under /usr on the data volume is not a System Process.
    let cups = find(cups_filter.pid());
    assert_eq!(cups.path, Value::Available(CUPS_FILTER.to_owned()));
    assert_eq!(cups.volume, Value::Available(Volume::Other));
    assert_eq!(labels(cups), (no(), no()));
    // This test's own program, built by cargo, is neither.
    assert_eq!(labels(find(std::process::id())), (no(), no()));
    // Safari and WebKit run from cryptexes of macOS, when they run at all.
    let in_cryptex = |path: &String| {
        ["OS", "App"].iter().any(|cryptex| {
            path.starts_with(&format!("/System/Volumes/Preboot/Cryptexes/{cryptex}/"))
        })
    };
    for process in processes
        .iter()
        .filter(|process| process.path.available().is_some_and(in_cryptex))
    {
        assert_eq!(
            process.volume,
            Value::Available(Volume::Cryptex),
            "{process:?}"
        );
        assert_eq!(process.is_system_process(), yes(), "{process:?}");
    }

    drop((copied_sleep, system_sleep, cups_filter));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_program_swapped_for_a_symlink_to_launchd_is_never_a_system_process() {
    let folder = std::env::temp_dir().join(format!("chibechi-symlink-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("program");
    signed_copy("/bin/dash", &program);
    // The program says when it runs, then waits for a line that never comes.
    let mut child = Child::start(
        Command::new(&program)
            .args(["-c", "echo running; read line"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    );
    let mut running = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut running)
        .unwrap();
    // macOS still reads the file while the program starts, so only now does
    // the file make way for a symlink to launchd's.
    std::fs::remove_file(&program).unwrap();
    std::os::unix::fs::symlink("/sbin/launchd", &program).unwrap();

    let mut monitor = Monitor::new(MacPlatform::new());
    let process = wait_for(&mut monitor, child.pid(), |_| true);

    assert_ne!(
        process.volume,
        Value::Available(Volume::System),
        "{process:?}"
    );
    assert_ne!(
        process.is_system_process(),
        Value::Available(true),
        "{process:?}"
    );
    drop(child);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A child Process this test starts. It is the only kind of Process the live
/// tests act on. Dropping it ends it, even when a test fails half way.
struct Child(std::process::Child);

impl Child {
    fn start(command: &mut Command) -> Self {
        Self(command.spawn().unwrap())
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    /// Waits for the child to end, and returns the signal that ended it.
    fn ending_signal(&mut self) -> Option<i32> {
        self.0.wait().unwrap().signal()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Takes Samples until the Process with `pid` matches `condition`, and
/// returns it as the newest Sample shows it.
fn wait_for(
    monitor: &mut Monitor<MacPlatform>,
    pid: u32,
    condition: impl Fn(&Process) -> bool,
) -> Process {
    for _ in 0..100 {
        monitor.take_sample();
        let found = monitor
            .processes()
            .unwrap()
            .iter()
            .find(|process| process.pid == pid && condition(process));
        if let Some(process) = found {
            return process.clone();
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("PID {pid} never reached the expected state");
}

fn run(
    monitor: &mut Monitor<MacPlatform>,
    process: &Process,
    action: ProcessAction,
) -> ActionResult {
    let request = match check_action(process, action) {
        ActionCheck::RunsNow(request) => request,
        ActionCheck::NeedsConfirmation(confirmation) => confirmation.confirm(),
        ActionCheck::NeedsHelper(reason) | ActionCheck::Blocked(reason) => {
            panic!("{} does not run: {reason}", action.name())
        }
    };
    monitor.run_action(request).result.clone()
}

#[test]
fn a_child_process_is_suspended_resumed_and_force_killed() {
    let mut child = Child::start(Command::new("/bin/sleep").arg("60"));
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());

    let sleep = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(sleep.name, "sleep");
    assert!(sleep.pid_version.available().is_some());
    assert_eq!(sleep.suspended, Value::Available(false));

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::Suspend),
        ActionResult::Done
    );
    let sleep = wait_for(&mut monitor, pid, |process| {
        process.suspended == Value::Available(true)
    });

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::Resume),
        ActionResult::Done
    );
    let sleep = wait_for(&mut monitor, pid, |process| {
        process.suspended == Value::Available(false)
    });

    assert!(matches!(
        check_action(&sleep, ProcessAction::ForceKill),
        ActionCheck::NeedsConfirmation(_)
    ));
    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::ForceKill),
        ActionResult::Done
    );
    assert_eq!(child.ending_signal(), Some(libc::SIGKILL));
    monitor.take_sample();
    assert!(
        !monitor
            .processes()
            .unwrap()
            .iter()
            .any(|process| process.pid == pid && process.pid_version == sleep.pid_version),
        "the Force Killed Process is gone"
    );
}

#[test]
fn quit_sends_sigterm_and_its_result_follows_the_process() {
    let mut child = Child::start(Command::new("/bin/sleep").arg("60"));
    let mut monitor = Monitor::new(MacPlatform::new());
    let sleep = wait_for(&mut monitor, child.pid(), |_| true);

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::Quit),
        ActionResult::Waiting
    );
    assert_eq!(child.ending_signal(), Some(libc::SIGTERM));
    monitor.take_sample();

    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Done);
}

#[test]
fn send_signal_sends_the_signal_the_user_picks() {
    for (signal, number) in [
        (Signal::SIGHUP, libc::SIGHUP),
        (Signal::SIGINT, libc::SIGINT),
        (Signal::SIGALRM, libc::SIGALRM),
        (Signal::SIGUSR1, libc::SIGUSR1),
        (Signal::SIGUSR2, libc::SIGUSR2),
    ] {
        let mut child = Child::start(Command::new("/bin/sleep").arg("60"));
        let mut monitor = Monitor::new(MacPlatform::new());
        let sleep = wait_for(&mut monitor, child.pid(), |_| true);

        assert_eq!(
            run(&mut monitor, &sleep, ProcessAction::SendSignal(signal)),
            ActionResult::Done
        );

        assert_eq!(child.ending_signal(), Some(number), "{}", signal.name());
    }
}

#[test]
fn a_process_action_never_reaches_a_process_once_it_runs_another_program() {
    // The child waits for a line, then runs another program in the same PID.
    let mut child = Child::start(
        Command::new("/bin/sh")
            .args(["-c", "read line; exec /bin/sleep 60"])
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let shell = wait_for(&mut monitor, pid, |_| true);

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let sleep = wait_for(&mut monitor, pid, |process| process.name == "sleep");
    assert_ne!(sleep.pid_version, shell.pid_version);

    // The user acts on the row they saw before the exec.
    assert_eq!(
        run(&mut monitor, &shell, ProcessAction::ForceKill),
        ActionResult::Failed(ActionError::Ended)
    );
    thread::sleep(Duration::from_millis(100));
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the child still runs"
    );

    assert_eq!(
        run(&mut monitor, &sleep, ProcessAction::ForceKill),
        ActionResult::Done
    );
    assert_eq!(child.ending_signal(), Some(libc::SIGKILL));
}

/// The row of the Process with `pid`, at any depth of `rows`.
fn find_row(rows: &[TableRow], pid: u32) -> Option<&TableRow> {
    rows.iter().find_map(|row| match &row.subject {
        Subject::Process(process) if process.pid == pid => Some(row),
        _ => find_row(&row.children, pid),
    })
}

#[test]
fn a_child_process_is_under_this_test_in_the_tree_and_keeps_its_start_time() {
    // The child waits for a line, then runs another program in the same PID.
    let mut child = Child::start(
        Command::new("/bin/sh")
            .args(["-c", "read line; exec /bin/sleep 60"])
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let shell = wait_for(&mut monitor, pid, |_| true);
    let processes = monitor.processes().unwrap();
    let own = processes
        .iter()
        .find(|process| process.pid == std::process::id())
        .unwrap();

    assert_eq!(shell.parent_pid, Value::Available(std::process::id()));
    // A child belongs to the same App as the Process that started it.
    assert!(own.responsible_pid.available().is_some());
    assert_eq!(shell.responsible_pid, own.responsible_pid);
    let started = *shell.started_at.available().expect("a child's start time");
    assert!(*own.started_at.available().expect("own start time") <= started);

    let by_pid = ProcessSort {
        column: ProcessColumn::Pid,
        order: SortOrder::Ascending,
    };
    let rows = process_table(processes, ProcessView::Tree, &pid.to_string(), by_pid);
    let own_row = find_row(&rows, std::process::id()).expect("this test leads to its child");
    assert!(find_row(&own_row.children, pid).is_some());

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let sleep = wait_for(&mut monitor, pid, |process| process.name == "sleep");
    assert_ne!(sleep.pid_version, shell.pid_version);
    assert_eq!(sleep.started_at, shell.started_at);
}

/// An App this test builds and opens: an AppleScript App that stays open
/// until it is asked to quit, and then leaves a file named `quit-asked` in
/// its folder. A signal ends it without that file. Dropping it ends it, even
/// when a test fails half way, and deletes it.
struct TestApp {
    folder: PathBuf,
    bundle_path: String,
}

impl TestApp {
    fn open(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("chibechi-live-app-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // The path macOS gives, without links such as /var to /private/var.
        let folder = folder.canonicalize().unwrap();
        let bundle = folder.join(format!("{name}.app"));
        let touch = format!(
            "do shell script \"touch \" & quoted form of \"{}\"",
            folder.join("quit-asked").display()
        );
        let built = Command::new("/usr/bin/osacompile")
            .arg("-s")
            .arg("-o")
            .arg(&bundle)
            .args(["-e", "on idle", "-e", "return 1", "-e", "end idle"])
            .args([
                "-e",
                "on quit",
                "-e",
                &touch,
                "-e",
                "continue quit",
                "-e",
                "end quit",
            ])
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let opened = Command::new("/usr/bin/open")
            .args(["-g", "-n"])
            .arg(&bundle)
            .status()
            .unwrap();
        assert!(opened.success());
        Self {
            folder,
            bundle_path: bundle.to_string_lossy().into_owned(),
        }
    }

    /// Takes Samples until the App runs, and returns it as the newest Sample
    /// shows it.
    fn wait_until_it_runs(&self, monitor: &mut Monitor<MacPlatform>) -> App {
        for _ in 0..250 {
            monitor.take_sample();
            let found = apps(monitor.processes().unwrap())
                .into_iter()
                .find(|app| app.bundle_path == self.bundle_path);
            if let Some(app) = found {
                return app;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("{} never ran", self.bundle_path);
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        // Only this test's App runs from this folder.
        let _ = Command::new("/usr/bin/pkill")
            .args(["-KILL", "-f"])
            .arg(&self.bundle_path)
            .status();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn quit_on_an_app_asks_it_to_quit_like_cmd_q() {
    let test_app = TestApp::open("ChiBeChi Quit Test");
    let mut monitor = Monitor::new(MacPlatform::new());
    let app = test_app.wait_until_it_runs(&mut monitor);
    assert_eq!(app.name, "ChiBeChi Quit Test");

    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Quit) else {
        panic!("Quit on an App asks for more than a click");
    };
    assert_eq!(monitor.run_action(request).result, ActionResult::Waiting);

    for _ in 0..250 {
        monitor.take_sample();
        if monitor.last_action().unwrap().result != ActionResult::Waiting {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Done);
    assert!(
        test_app.folder.join("quit-asked").exists(),
        "the App got the request to quit, not a signal"
    );
}

/// Copies the macOS program at `from` to `to` and signs the copy again,
/// since macOS runs a copy of its own program only once it is signed again.
fn signed_copy(from: &str, to: &Path) {
    std::fs::copy(from, to).unwrap();
    // While another test starts a program it just signed, macOS sometimes
    // changes a new copy's attributes under `codesign`, which then fails
    // with "Attribute not found". It works on another try.
    let mut tries = 0;
    loop {
        let signed = Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(to)
            .output()
            .unwrap();
        tries += 1;
        if signed.status.success() {
            return;
        }
        assert!(tries < 5, "{signed:?}");
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_process_that_runs_another_program_with_the_same_short_name_shows_the_new_one() {
    // macOS keeps only the first 16 characters of a program's name as its
    // short name, so these two programs share one.
    let folder = std::env::temp_dir().join(format!("chibechi-live-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // The path macOS gives, without links such as /var to /private/var.
    let folder = folder.canonicalize().unwrap();
    let first = folder.join("chibechi-program-first");
    let second = folder.join("chibechi-program-second");
    // Not /bin/sh: it runs another shell at once, a third program in the PID.
    signed_copy("/bin/bash", &first);
    signed_copy("/bin/sleep", &second);

    let mut child = Child::start(
        Command::new(&first)
            .arg("-c")
            .arg(format!("read line; exec {} 60", second.display()))
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let before = wait_for(&mut monitor, pid, |_| true);
    assert_eq!(before.name, "chibechi-program-first");

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let after = wait_for(&mut monitor, pid, |process| {
        process.pid_version != before.pid_version
    });

    assert_eq!(after.name, "chibechi-program-second");
    assert_eq!(
        after.path,
        Value::Available(second.to_string_lossy().into_owned())
    );
    drop(child);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The Ports of a new Sample that reads the socket list.
fn ports_now(monitor: &mut Monitor<MacPlatform>) -> Ports {
    monitor.watch_ports(true);
    monitor.take_sample();
    monitor.ports().expect("macOS gives the socket list")
}

fn find_port(ports: &Ports, protocol: &str, port: u16) -> ListeningPort {
    ports
        .listening_ports
        .iter()
        .find(|found| found.port == port && found.protocol.name() == protocol)
        .unwrap_or_else(|| panic!("{protocol} port {port} is missing"))
        .clone()
}

#[test]
fn a_loopback_listener_is_open_to_this_mac_only_and_a_wildcard_one_to_the_network() {
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let wildcard = TcpListener::bind("0.0.0.0:0").unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    // Until the UI shows Ports, Samples skip the socket list.
    monitor.take_sample();
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
    let ports = ports_now(&mut monitor);
    let own = std::process::id();

    let port = find_port(&ports, "TCP", loopback.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::ThisMacOnly);
    assert_eq!(port.state(), "Listening");
    assert_eq!(port.owner.pid, own);
    let owner = port.owner.process.expect("this test's Process owns it");
    assert_eq!(owner.pid, own);

    let port = find_port(&ports, "TCP", wildcard.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::OpenToNetwork);
    assert!(port.address.is_unspecified());
    assert_eq!(port.owner.pid, own);
}

#[test]
fn a_socket_keeps_its_id_while_watched_and_gets_a_new_one_after_a_break() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut monitor = Monitor::new(MacPlatform::new());
    let first = find_port(&ports_now(&mut monitor), "TCP", port);
    let second = find_port(&ports_now(&mut monitor), "TCP", port);
    assert_eq!(second.id, first.id);
    assert!(second.is_same(&first));

    monitor.watch_ports(false);
    assert_eq!(monitor.ports(), Err(Unavailable::NeedsEarlierSample));
    let after = find_port(&ports_now(&mut monitor), "TCP", port);
    assert_ne!(after.id, first.id);
    assert!(!after.is_same(&first));
}

#[test]
fn without_the_helper_the_ports_of_protected_processes_say_they_need_it() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    // A plain cargo build has no Team ID, so it never asks the Helper: this
    // is Limited Mode.
    monitor.watch_protected_ports(true);
    let ports = ports_now(&mut monitor);

    assert_eq!(ports.protected_ports_hidden, Some(Unavailable::NeedsHelper));
    assert!(!ports.cut_short);
    // The user's own ports still come from ChiBeChi's own read.
    find_port(&ports, "TCP", listener.local_addr().unwrap().port());
}

#[test]
fn ipv6_and_udp_listening_ports_appear_too() {
    let ipv6 = TcpListener::bind("[::1]:0").unwrap();
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    let ports = ports_now(&mut monitor);

    let port = find_port(&ports, "TCP", ipv6.local_addr().unwrap().port());
    assert_eq!(port.address, ipv6.local_addr().unwrap().ip());
    assert_eq!(port.exposure, Exposure::ThisMacOnly);
    let port = find_port(&ports, "UDP", udp.local_addr().unwrap().port());
    assert_eq!(port.protocol, Protocol::Udp);
    assert_eq!(port.exposure, Exposure::OpenToNetwork);
}

#[test]
fn a_loopback_connection_shows_its_state_bytes_and_open_time() {
    let start = SystemTime::now() - Duration::from_secs(1);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    client.write_all(&[7; 5_000]).unwrap();
    server.read_exact(&mut [0; 5_000]).unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    let ports = ports_now(&mut monitor);
    let end = SystemTime::now() + Duration::from_secs(1);

    let connection = ports
        .connections
        .iter()
        .find(|connection| connection.local_port == client.local_addr().unwrap().port())
        .expect("the client's Connection is listed");
    assert_eq!(connection.remote, listener.local_addr().unwrap());
    assert_eq!(connection.state(), "Established");
    assert_eq!(connection.owner.pid, std::process::id());
    let sent = *connection.bytes_out.available().expect("bytes out");
    assert!(sent >= 5_000.0, "{sent} bytes out");
    let opened = SystemTime::from(
        *connection
            .open_since
            .available()
            .expect("macOS says when it opened"),
    );
    assert!((start..end).contains(&opened), "{opened:?}");
}

#[test]
fn process_detail_of_an_own_process_shows_every_field() {
    let folder = std::env::temp_dir().join(format!("chibechi-live-detail-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // The path macOS gives, without links such as /var to /private/var.
    let folder = folder.canonicalize().unwrap();
    // macOS leaves the environment of its own programs out, so the child runs
    // a copy, signed again on this Mac.
    let sleep = folder.join("chibechi-detail-sleep");
    signed_copy("/bin/sleep", &sleep);
    let child = Child::start(
        Command::new(&sleep)
            .arg("60")
            .env_clear()
            .env("CHIBECHI_LIVE", "detail")
            .stdin(std::fs::File::open(&sleep).unwrap()),
    );
    let mut monitor = Monitor::new(MacPlatform::new());
    let process = wait_for(&mut monitor, child.pid(), |_| true);

    let detail = monitor.process_detail(&process).expect("the child runs");

    let sleep_path = sleep.to_string_lossy().into_owned();
    let fields = &detail.fields;
    assert_eq!(
        fields.command_line,
        Value::Available(vec![sleep_path.clone(), "60".into()])
    );
    assert_eq!(
        fields.environment,
        Value::Available(Environment(vec!["CHIBECHI_LIVE=detail".into()]))
    );
    assert_eq!(
        detail.ancestors.last().map(|parent| parent.pid),
        Some(std::process::id())
    );
    let Value::Available(open_files) = &fields.open_files else {
        panic!("open files: {:?}", fields.open_files);
    };
    let input = open_files.iter().find(|file| file.descriptor == 0).unwrap();
    assert_eq!(input.kind, OpenFileKind::File);
    assert_eq!(input.path.as_deref(), Some(sleep_path.as_str()));
    for size in [
        &fields.memory.footprint_bytes,
        &fields.memory.resident_bytes,
    ] {
        assert!(*size.available().expect("memory size") > 0.0, "{size:?}");
    }
    assert!(fields.memory.compressed_bytes.available().is_some());
    assert!(fields.page_faults.available().is_some());
    assert!(fields.context_switches.available().is_some());
    assert!(!fields.needs_helper());
    let Value::Available(threads) = &fields.threads else {
        panic!("threads: {:?}", fields.threads);
    };
    assert!(!threads.is_empty());
    assert!(
        threads
            .iter()
            .all(|thread| thread.cpu_percent == Value::Unavailable(Unavailable::NeedsEarlierSample))
    );

    // A second read measures each thread's CPU use since the first.
    thread::sleep(Duration::from_millis(100));
    monitor.take_sample();
    let detail = monitor.process_detail(&process).expect("the child runs");
    let Value::Available(threads) = &detail.fields.threads else {
        panic!("threads: {:?}", detail.fields.threads);
    };
    for thread in threads {
        let percent = *thread.cpu_percent.available().expect("thread CPU");
        assert!((0.0..=100.0).contains(&percent), "{percent}%");
    }

    drop(child);
    monitor.take_sample();
    assert_eq!(monitor.process_detail(&process), None);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn macos_hides_the_environment_of_its_own_programs_without_the_helper() {
    let child = Child::start(Command::new("/bin/sleep").arg("60"));
    let mut monitor = Monitor::new(MacPlatform::new());
    let process = wait_for(&mut monitor, child.pid(), |_| true);

    let fields = monitor
        .process_detail(&process)
        .expect("the child runs")
        .fields;

    assert_eq!(
        fields.command_line,
        Value::Available(vec!["/bin/sleep".into(), "60".into()])
    );
    assert_eq!(
        fields.environment,
        Value::Unavailable(Unavailable::NeedsHelper)
    );
    assert!(fields.threads.available().is_some());
    assert!(fields.memory.footprint_bytes.available().is_some());
}

#[test]
fn process_detail_of_a_protected_process_shows_its_tree_and_needs_the_helper_for_the_rest() {
    let mut monitor = Monitor::new(MacPlatform::new());
    // As while its network part shows.
    monitor.watch_ports(true);
    monitor.watch_protected_ports(true);
    monitor.take_sample();
    let launchd = monitor
        .processes()
        .unwrap()
        .iter()
        .find(|process| process.pid == 1)
        .unwrap()
        .clone();

    let detail = monitor.process_detail(&launchd).expect("launchd runs");

    assert_eq!(detail.process.name, "launchd");
    let ancestors: Vec<&str> = detail.ancestors.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(ancestors, ["kernel_task"]);
    assert!(!detail.children.is_empty());
    let fields = &detail.fields;
    assert!(fields.needs_helper());
    let hidden = Unavailable::NeedsHelper;
    assert_eq!(fields.command_line, Value::Unavailable(hidden.clone()));
    assert_eq!(fields.environment, Value::Unavailable(hidden.clone()));
    assert_eq!(fields.threads, Value::Unavailable(hidden.clone()));
    assert_eq!(fields.open_files, Value::Unavailable(hidden.clone()));
    for value in [
        &fields.memory.footprint_bytes,
        &fields.memory.resident_bytes,
        &fields.memory.compressed_bytes,
        &fields.page_faults,
        &fields.context_switches,
    ] {
        assert_eq!(value, &Value::Unavailable(hidden.clone()));
    }
    // macOS leaves other users' sockets out of the socket list, and a plain
    // cargo build never asks the Helper.
    assert_eq!(fields.sockets_hidden, Some(hidden.clone()));
    assert_eq!(detail.network, Value::Unavailable(hidden));
}

#[test]
fn process_detail_shows_the_listening_ports_and_connections_of_this_process() {
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let wildcard = TcpListener::bind("0.0.0.0:0").unwrap();
    let client = TcpStream::connect(loopback.local_addr().unwrap()).unwrap();
    let mut monitor = Monitor::new(MacPlatform::new());
    let own = std::process::id();
    let find_own = |monitor: &Monitor<MacPlatform>| {
        monitor
            .processes()
            .unwrap()
            .iter()
            .find(|process| process.pid == own)
            .unwrap()
            .clone()
    };
    // Until the network section shows, Samples skip the socket list.
    monitor.take_sample();
    let this_test = find_own(&monitor);
    assert_eq!(
        monitor.process_detail(&this_test).unwrap().network,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );

    ports_now(&mut monitor);
    let this_test = find_own(&monitor);
    let detail = monitor.process_detail(&this_test).unwrap();

    let Value::Available(network) = &detail.network else {
        panic!("network: {:?}", detail.network);
    };
    let port = find_port(network, "TCP", loopback.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::ThisMacOnly);
    let port = find_port(network, "TCP", wildcard.local_addr().unwrap().port());
    assert_eq!(port.exposure, Exposure::OpenToNetwork);
    assert!(
        network
            .connections
            .iter()
            .any(|connection| connection.local_port == client.local_addr().unwrap().port())
    );
    // Only this test's own sockets, of all the Mac's.
    for owner in network
        .listening_ports
        .iter()
        .map(|port| &port.owner)
        .chain(
            network
                .connections
                .iter()
                .map(|connection| &connection.owner),
        )
    {
        assert_eq!(owner.pid, own);
    }
}

#[test]
fn the_platform_reads_no_detail_once_a_process_runs_another_program() {
    // The child waits for a line, then runs another program in the same PID.
    // Not /bin/sh: it runs another shell at once, which changes the PID
    // version too.
    let mut child = Child::start(
        Command::new("/bin/bash")
            .args(["-c", "read line; exec /bin/sleep 60"])
            .stdin(Stdio::piped()),
    );
    let pid = child.pid();
    let mut monitor = Monitor::new(MacPlatform::new());
    let shell = wait_for(&mut monitor, pid, |_| true);
    let shell_target = ActionTarget {
        pid,
        pid_version: *shell.pid_version.available().unwrap(),
    };
    let mut platform = MacPlatform::new();
    assert!(platform.process_detail(shell_target).is_some());

    child.0.stdin.take().unwrap().write_all(b"go\n").unwrap();
    wait_for(&mut monitor, pid, |process| process.name == "sleep");

    assert_eq!(platform.process_detail(shell_target), None);
}

#[test]
fn launchd_definitions_of_macos_ask_for_file_sharing_and_remote_login() {
    let mut platform = MacPlatform::new();
    assert_eq!(platform.new_launchd_definitions(), None);
    platform.read_launchd_definitions();
    // The read runs in the background.
    let mut definitions = None;
    for _ in 0..500 {
        definitions = platform.new_launchd_definitions();
        if definitions.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let services = definitions.expect("the read ends within 10 s").services;
    // Taken once.
    assert_eq!(platform.new_launchd_definitions(), None);
    let macos = |label: &str, port: u16, protocol: Protocol| LaunchdService {
        label: label.into(),
        port,
        protocol,
        ships_with_macos: true,
    };

    let tcp = Protocol::Tcp(TcpState::Listen);
    for service in [
        macos("com.apple.smbd", 445, tcp),
        macos("com.openssh.sshd", 22, tcp),
        macos("com.apple.screensharing", 5900, tcp),
        macos("com.apple.netbiosd", 137, Protocol::Udp),
    ] {
        assert!(services.contains(&service), "{service:?} in {services:#?}");
    }
}

#[test]
fn a_host_name_comes_in_the_background_only_while_host_names_are_on() {
    // Named by /etc/hosts, so the test sends no query off this Mac.
    let localhost: IpAddr = "127.0.0.1".parse().unwrap();
    let mut platform = MacPlatform::new();
    assert_eq!(platform.host_name(localhost), None);

    platform.look_up_host_names(true);
    let mut name = None;
    for _ in 0..250 {
        name = platform.host_name(localhost);
        if name.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(name.as_deref(), Some("localhost"));

    platform.look_up_host_names(false);
    assert_eq!(platform.host_name(localhost), None);
}
