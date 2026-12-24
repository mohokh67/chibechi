//! Live suite: the core API against the real Platform on this Mac.

use std::process::Command;
use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{Monitor, Process, TimeRange, Unavailable, Value};

#[test]
fn total_cpu_is_measured_from_the_second_sample() {
    let mut monitor = Monitor::new(MacPlatform::new());
    monitor.take_sample();
    thread::sleep(Duration::from_millis(200));
    monitor.take_sample();

    let points = monitor.total_cpu(TimeRange::Live).unwrap();

    assert_eq!(points.len(), 2);
    assert_eq!(
        points[0].value,
        Value::Unavailable(Unavailable::NeedsEarlierSample)
    );
    let percent = *points[1]
        .value
        .available()
        .expect("the second Sample measures total CPU load");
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
    let cpu = *own.cpu_percent.available().expect("own CPU is measured");
    assert!(cpu >= 0.0, "{cpu}%");
    assert!(*own.memory_bytes.available().expect("own memory") > 1_000_000.0);
    assert!(*own.threads.available().expect("own threads") >= 1.0);

    // launchd is a Protected Process: its name, user and path are known, but
    // macOS hides its usage without the Helper.
    let launchd = find(1);
    assert_eq!(launchd.name, "launchd");
    assert_eq!(launchd.user, "root");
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
fn labels_follow_the_real_program_file_and_its_user() {
    // A copy of sleep outside the system volume, started through a path
    // that begins with /usr. macOS runs a copied system program only after
    // it is signed again.
    let folder = std::env::temp_dir().join(format!("chibechi-labels-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let copy = folder.join("sleep");
    std::fs::copy("/bin/sleep", &copy).unwrap();
    let signed = Command::new("codesign")
        .args(["--force", "--sign", "-"])
        .arg(&copy)
        .output()
        .unwrap();
    assert!(signed.status.success(), "{signed:?}");
    let disguised = format!("/usr/bin/../..{}", copy.display());
    let mut copied_sleep = Command::new(&disguised).arg("30").spawn().unwrap();
    let mut system_sleep = Command::new("/bin/sleep").arg("30").spawn().unwrap();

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
    let copied = find(copied_sleep.id());
    let real_path = std::fs::canonicalize(&copy).unwrap();
    assert_eq!(
        copied.path,
        Value::Available(real_path.to_string_lossy().into_owned())
    );
    assert_eq!(labels(copied), (no(), no()));
    // The same program in /bin is a System Process run by this user.
    assert_eq!(labels(find(system_sleep.id())), (yes(), no()));
    // launchd ships with macOS and runs as root.
    assert_eq!(labels(find(1)), (yes(), yes()));
    // This test's own program, built by cargo, is neither.
    assert_eq!(labels(find(std::process::id())), (no(), no()));

    for child in [&mut copied_sleep, &mut system_sleep] {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
