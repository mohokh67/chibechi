//! The data mode through the core API with a FakePlatform: whether ChiBeChi
//! has full data or runs in Limited Mode, as the mode indicator shows it. The
//! Samples are built here, shaped like the ones the real Platform takes on
//! macOS 27.3 with and without the Helper.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    Cpu, DataMode, FakePlatform, Monitor, Process, ProcessColumn, ProgramVolume, Sample, Timestamp,
    Unavailable, Value,
};

/// A Process of the current user, which macOS shows in full.
fn own_process() -> Process {
    Process {
        pid: 812,
        pid_version: Value::Available(10_812),
        name: "Safari".into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::System),
        path: Value::Available("/Applications/Safari.app/Contents/MacOS/Safari".into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(812),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: Value::Available(12.5),
        memory_bytes: Value::Available(450_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(14.0),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

/// `launchd`, a Protected Process: without the Helper macOS hides its CPU,
/// memory, disk use and threads; with it, ChiBeChi reads them.
fn launchd(helper_answers: bool) -> Process {
    let value = |measured: f64| {
        if helper_answers {
            Value::Available(measured)
        } else {
            Value::Unavailable(Unavailable::NeedsHelper)
        }
    };
    Process {
        pid: 1,
        pid_version: Value::Available(10_001),
        name: "launchd".into(),
        user: "root".into(),
        protected: Value::Available(true),
        volume: Value::Available(ProgramVolume::System),
        path: Value::Available("/sbin/launchd".into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(0),
        responsible_pid: Value::Available(1),
        started_at: Value::Available(Timestamp::from(UNIX_EPOCH)),
        cpu_percent: value(0.3),
        memory_bytes: value(30_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: value(0.0),
        disk_write_bytes_per_second: value(12_000.0),
        threads: value(4.0),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

fn sample(seconds: u64, processes: Value<Vec<Process>>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)),
        cpu: Cpu::default(),
        processes,
        gpu: Default::default(),
        disk: Default::default(),
        memory: Default::default(),
        network: Default::default(),
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Default::default(),
        sockets: Default::default(),
    }
}

/// The mode after each Sample in `samples`, in order.
fn modes(samples: Vec<Sample>) -> Vec<DataMode> {
    let count = samples.len();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    (0..count)
        .map(|_| {
            monitor.take_sample();
            monitor.data_mode()
        })
        .collect()
}

#[test]
fn values_that_need_the_helper_mean_limited_mode() {
    let processes = vec![launchd(false), own_process()];

    assert_eq!(
        modes(vec![sample(1, Value::Available(processes))]),
        [DataMode::LimitedMode]
    );
}

#[test]
fn with_every_value_read_chibechi_has_full_data() {
    let processes = vec![launchd(true), own_process()];

    assert_eq!(
        modes(vec![sample(1, Value::Available(processes))]),
        [DataMode::FullData]
    );
}

#[test]
fn the_mode_follows_the_helper_being_installed_and_removed() {
    let with_helper =
        |helper_answers| Value::Available(vec![launchd(helper_answers), own_process()]);

    assert_eq!(
        modes(vec![
            sample(1, with_helper(false)),
            sample(2, with_helper(true)),
            sample(3, with_helper(true)),
            sample(4, with_helper(false)),
        ]),
        [
            DataMode::LimitedMode,
            DataMode::FullData,
            DataMode::FullData,
            DataMode::LimitedMode,
        ]
    );
}

#[test]
fn values_unavailable_for_other_reasons_still_count_as_full_data() {
    // The first Sample has no CPU use yet, and a Process can end while
    // ChiBeChi reads it. Neither is data the Helper would give.
    let mut first_sample = launchd(true);
    first_sample.cpu_percent = Value::Unavailable(Unavailable::NeedsEarlierSample);
    let mut ended = own_process();
    ended.threads = Value::Unavailable(Unavailable::MacOsError("proc_pidinfo: ESRCH".into()));

    assert_eq!(
        modes(vec![sample(1, Value::Available(vec![first_sample, ended]))]),
        [DataMode::FullData]
    );
}

#[test]
fn hidden_disk_use_alone_means_limited_mode() {
    let hidden = || Value::Unavailable(Unavailable::NeedsHelper);
    let reads_hidden = Process {
        disk_read_bytes_per_second: hidden(),
        ..launchd(true)
    };
    let writes_hidden = Process {
        disk_write_bytes_per_second: hidden(),
        ..launchd(true)
    };

    for process in [reads_hidden, writes_hidden] {
        assert_eq!(
            modes(vec![sample(1, Value::Available(vec![process]))]),
            [DataMode::LimitedMode]
        );
    }
}

#[test]
fn without_a_process_list_chibechi_does_not_claim_full_data() {
    let monitor = Monitor::new(FakePlatform::new(Vec::new()));
    assert_eq!(
        monitor.data_mode(),
        DataMode::LimitedMode,
        "before any Sample"
    );

    for processes in [
        Value::Unavailable(Unavailable::NotRecorded),
        Value::Unavailable(Unavailable::MacOsError("proc_listallpids: EIO".into())),
    ] {
        assert_eq!(modes(vec![sample(1, processes)]), [DataMode::LimitedMode]);
    }
}

#[test]
fn only_in_limited_mode_does_a_value_that_needs_the_helper_link_to_the_install_step() {
    assert!(DataMode::LimitedMode.links_to_install(&Unavailable::NeedsHelper));
    // With the Helper in use, a value it does not give stays "needs the
    // Helper", but installing the Helper again would not fill it.
    assert!(!DataMode::FullData.links_to_install(&Unavailable::NeedsHelper));

    for reason in [
        Unavailable::NeedsEarlierSample,
        Unavailable::NotRecorded,
        Unavailable::MacOsError("proc_pidinfo: ESRCH".into()),
    ] {
        for mode in [DataMode::LimitedMode, DataMode::FullData] {
            assert!(!mode.links_to_install(&reason), "{mode:?} {reason:?}");
        }
    }
}

#[test]
fn only_a_column_the_helper_reads_links_to_the_install_step() {
    let linked: Vec<_> = ProcessColumn::ALL
        .into_iter()
        .filter(|&column| {
            DataMode::LimitedMode.column_links_to_install(column, &Unavailable::NeedsHelper)
        })
        .collect();
    assert_eq!(
        linked,
        [
            ProcessColumn::Cpu,
            ProcessColumn::Memory,
            ProcessColumn::DiskRead,
            ProcessColumn::DiskWrite,
            ProcessColumn::Download,
            ProcessColumn::Upload,
            ProcessColumn::Threads,
            ProcessColumn::Path,
        ]
    );

    for column in ProcessColumn::ALL {
        assert!(!DataMode::FullData.column_links_to_install(column, &Unavailable::NeedsHelper));
        assert!(
            !DataMode::LimitedMode
                .column_links_to_install(column, &Unavailable::NeedsEarlierSample)
        );
    }
}

#[test]
fn the_full_data_summary_does_not_promise_that_no_value_is_missing() {
    // The Helper does not give every value macOS hides, so with it in use
    // some values can still be unavailable.
    let summary = DataMode::FullData.summary().to_lowercase();
    for promise in [
        "no value",
        "every value",
        "all the data",
        "nothing is missing",
    ] {
        assert!(!summary.contains(promise), "{summary}");
    }
}

#[test]
fn each_mode_has_a_plain_words_name_and_a_one_sentence_summary() {
    assert_eq!(DataMode::LimitedMode.name(), "Limited Mode");
    assert_eq!(DataMode::FullData.name(), "Full data");

    for mode in [DataMode::LimitedMode, DataMode::FullData] {
        let summary = mode.summary();
        assert!(summary.ends_with('.'), "{summary}");
        assert!(
            !summary.trim_end_matches('.').contains(". "),
            "the hover tooltip is one sentence: {summary}"
        );
        assert!(summary.contains("Helper"), "{summary}");
        // The words GLOSSARY.md says to avoid for the Helper, Limited Mode
        // and Protected Process.
        for avoided in [
            "daemon",
            "agent",
            "privileged",
            "reduced mode",
            "degraded mode",
            "basic mode",
            "root process",
        ] {
            assert!(!summary.to_lowercase().contains(avoided), "{summary}");
        }
    }
}
