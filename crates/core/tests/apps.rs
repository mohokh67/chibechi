//! Apps through the core API with a FakePlatform: which App each Process
//! belongs to, the three views of the Process table, and Process Actions on
//! an App.

use std::time::{Duration, UNIX_EPOCH};

use chibechi_core::{
    ActionCheck, ActionError, ActionResult, ActionTarget, App, Cpu, Disk, FakePlatform, Gpu,
    Memory, Monitor, Network, Process, ProcessAction, ProcessColumn, ProcessSort, ProcessView,
    ProgramVolume, QUIT_WAIT, Sample, Signal, SortOrder, Subject, TableRow, Timestamp, Unavailable,
    Value, app_bundles_of, check_app_action, process_table,
};

const SAFARI: &str = "/Applications/Safari.app/Contents/MacOS/Safari";
const WEB_CONTENT: &str = "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/\
                           com.apple.WebKit.WebContent.xpc/Contents/MacOS/\
                           com.apple.WebKit.WebContent";
const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const CHROME_HELPER: &str = "/Applications/Google Chrome.app/Contents/Frameworks/\
                             Google Chrome Framework.framework/Versions/1/Helpers/\
                             Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
const TERMINAL: &str = "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal";

/// A Process of the current user that macOS holds responsible for itself,
/// started by launchd. Processes start in PID order, at the second of their
/// PID.
fn process(pid: u32, path: &str) -> Process {
    let name = path.rsplit('/').next().unwrap();
    Process {
        pid,
        pid_version: Value::Available(pid + 10_000),
        name: name.into(),
        user: "alice".into(),
        protected: Value::Available(false),
        volume: Value::Available(ProgramVolume::Other),
        path: Value::Available(path.into()),
        suspended: Value::Available(false),
        parent_pid: Value::Available(1),
        responsible_pid: Value::Available(pid),
        started_at: second(pid.into()),
        cpu_percent: Value::Available(1.0),
        memory_bytes: Value::Available(1_000_000.0),
        gpu_percent: Value::Available(0.0),
        disk_read_bytes_per_second: Value::Available(0.0),
        disk_write_bytes_per_second: Value::Available(0.0),
        threads: Value::Available(2.0),
        download_bytes_per_second: Value::Available(0.0),
        upload_bytes_per_second: Value::Available(0.0),
        idle_read_at: None,
        gpu_read_less_often: false,
    }
}

fn second(seconds: u64) -> Value<Timestamp> {
    Value::Available(Timestamp::from(UNIX_EPOCH + Duration::from_secs(seconds)))
}

/// `process` started by the Process with PID `parent`.
fn started_by(parent: u32, process: Process) -> Process {
    Process {
        parent_pid: Value::Available(parent),
        ..process
    }
}

/// `process`, which macOS holds the Process with PID `responsible` for.
fn on_behalf_of(responsible: u32, process: Process) -> Process {
    Process {
        responsible_pid: Value::Available(responsible),
        ..process
    }
}

/// `process` run by root, so macOS hides most of it without the Helper.
fn protected(process: Process) -> Process {
    let hidden = || Value::Unavailable(Unavailable::NeedsHelper);
    Process {
        user: "root".into(),
        protected: Value::Available(true),
        responsible_pid: Value::Unavailable(Unavailable::NeedsHelper),
        started_at: Value::Unavailable(Unavailable::NeedsHelper),
        cpu_percent: hidden(),
        memory_bytes: hidden(),
        threads: hidden(),
        ..process
    }
}

fn kernel_task() -> Process {
    Process {
        parent_pid: Value::Available(0),
        path: Value::Unavailable(Unavailable::MacOsError("ESRCH".into())),
        name: "kernel_task".into(),
        ..protected(process(0, "kernel_task"))
    }
}

fn launchd() -> Process {
    Process {
        parent_pid: Value::Available(0),
        ..protected(process(1, "/sbin/launchd"))
    }
}

fn safari() -> Process {
    process(500, SAFARI)
}

/// A web page of Safari: an XPC service that launchd starts when Safari
/// asks for it.
fn web_content() -> Process {
    on_behalf_of(500, process(510, WEB_CONTENT))
}

fn chrome() -> Process {
    process(600, CHROME)
}

/// A helper Chrome starts itself, from a bundle inside its own bundle.
fn chrome_helper() -> Process {
    started_by(600, on_behalf_of(600, process(610, CHROME_HELPER)))
}

fn terminal() -> Process {
    process(700, TERMINAL)
}

/// A shell in a Terminal window, and a build the user runs in it.
fn zsh() -> Process {
    started_by(700, on_behalf_of(700, process(710, "/bin/zsh")))
}

fn cargo() -> Process {
    started_by(710, on_behalf_of(700, process(720, "/usr/local/bin/cargo")))
}

/// A program of no App: macOS holds it responsible for itself, and it is in
/// no `.app` bundle.
fn cfprefsd() -> Process {
    process(300, "/usr/sbin/cfprefsd")
}

/// What a Mac runs: two browsers with helpers and XPC services, Terminal
/// with a build, and Processes of no App.
fn a_mac() -> Vec<Process> {
    vec![
        kernel_task(),
        launchd(),
        cfprefsd(),
        safari(),
        web_content(),
        chrome(),
        chrome_helper(),
        terminal(),
        zsh(),
        cargo(),
    ]
}

fn sample_at(millis: u64, processes: Vec<Process>) -> Sample {
    Sample {
        timestamp: Timestamp::from(UNIX_EPOCH + Duration::from_millis(millis)),
        cpu: Cpu::default(),
        gpu: Gpu::default(),
        disk: Disk::default(),
        processes: Value::Available(processes),
        memory: Memory::default(),
        network: Network::default(),
        sensors: Default::default(),
        battery: Default::default(),
        thermal_state: Value::default(),
        sockets: Value::default(),
    }
}

/// A Monitor that has taken the first of `samples`, one second apart.
fn monitor_with(samples: Vec<Vec<Process>>) -> Monitor<FakePlatform> {
    let samples = samples
        .into_iter()
        .enumerate()
        .map(|(index, processes)| sample_at(index as u64 * 1_000, processes))
        .collect();
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();
    monitor
}

const BY_PID: ProcessSort = ProcessSort {
    column: ProcessColumn::Pid,
    order: SortOrder::Ascending,
};

/// The rows of the newest Sample in `view`, ordered by PID.
fn table(monitor: &Monitor<FakePlatform>, view: ProcessView, search: &str) -> Vec<TableRow> {
    process_table(monitor.processes().unwrap(), view, search, BY_PID)
}

/// A row as the Name column shows it, with the rows under it: "Safari [Safari,
/// com.apple.WebKit.WebContent]".
fn outline(rows: &[TableRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let name = ProcessColumn::Name
                .subject_text(&row.subject)
                .available()
                .unwrap()
                .clone();
            if row.children.is_empty() {
                name
            } else {
                format!("{name} [{}]", outline(&row.children).join(", "))
            }
        })
        .collect()
}

/// The App of the row named `name`.
fn app_row(rows: &[TableRow], name: &str) -> App {
    rows.iter()
        .find_map(|row| match &row.subject {
            Subject::App(app) if app.name == name => Some(app.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no App row named {name}"))
}

fn target(process: &Process) -> ActionTarget {
    ActionTarget {
        pid: process.pid,
        pid_version: *process.pid_version.available().unwrap(),
    }
}

/// The Process Actions the FakePlatform ran, by PID.
fn ran(monitor: &Monitor<FakePlatform>) -> Vec<(u32, ProcessAction)> {
    monitor
        .platform()
        .ran_actions()
        .iter()
        .map(|(target, action)| (target.pid, *action))
        .collect()
}

#[test]
fn the_process_table_groups_by_app_unless_the_user_picks_another_view() {
    assert_eq!(ProcessView::default(), ProcessView::ByApp);
    assert_eq!(
        ProcessView::ALL.map(ProcessView::name),
        ["By App", "Tree", "Flat"]
    );
    for view in ProcessView::ALL {
        let summary = view.summary();
        assert!(summary.ends_with('.') && summary.matches(". ").count() == 0);
    }
}

#[test]
fn helpers_and_xpc_services_are_in_the_app_that_macos_holds_responsible() {
    let monitor = monitor_with(vec![a_mac()]);

    let rows = table(&monitor, ProcessView::ByApp, "");

    assert_eq!(
        outline(&rows),
        [
            "kernel_task",
            "launchd",
            "cfprefsd",
            "Safari [Safari, com.apple.WebKit.WebContent]",
            "Google Chrome [Google Chrome, Google Chrome Helper]",
            "Terminal [Terminal, zsh, cargo]",
        ]
    );
    let app = app_row(&rows, "Google Chrome");
    assert_eq!(app.bundle_path, "/Applications/Google Chrome.app");
}

#[test]
fn a_process_with_no_answer_from_macos_is_in_the_app_bundle_of_its_program() {
    // macOS hides who is responsible for Processes of other users. One runs
    // from inside Chrome's helper bundle, one from a bundle of its own.
    let updater = protected(started_by(1, process(800, CHROME_HELPER)));
    let agent = protected(process(
        810,
        "/Library/Application Support/Backup/Backup Agent.app/Contents/MacOS/backupd",
    ));
    let monitor = monitor_with(vec![vec![chrome(), updater, agent]]);

    let rows = table(&monitor, ProcessView::ByApp, "");

    assert_eq!(
        outline(&rows),
        [
            "Google Chrome [Google Chrome, Google Chrome Helper]",
            "Backup Agent [backupd]",
        ]
    );
}

#[test]
fn processes_with_no_app_stand_alone() {
    // A daemon responsible for itself, a Process whose path macOS hides and
    // whose responsible Process ended: none belongs to an App.
    let unknown = Process {
        path: Value::Unavailable(Unavailable::NeedsHelper),
        ..on_behalf_of(999, process(320, "unknown"))
    };
    let monitor = monitor_with(vec![vec![cfprefsd(), unknown, safari()]]);

    let rows = table(&monitor, ProcessView::ByApp, "");

    assert_eq!(outline(&rows), ["cfprefsd", "unknown", "Safari [Safari]"]);
    assert!(matches!(rows[0].subject, Subject::Process(_)));
    assert!(matches!(rows[1].subject, Subject::Process(_)));
}

/// Safari asked for a web page, then ended. macOS gave Safari's PID to
/// Chrome, which started after the web page did. Then the web page ran
/// another program, which gave it a PID version higher than Chrome's.
fn safari_pid_reused_by_chrome() -> Vec<Process> {
    let chrome = Process {
        pid_version: Value::Available(20_000),
        started_at: second(2_000),
        ..process(500, CHROME)
    };
    let web_content = Process {
        pid_version: Value::Available(30_000),
        ..web_content()
    };
    vec![web_content, chrome]
}

#[test]
fn a_responsible_pid_that_went_to_a_process_that_started_later_names_no_app() {
    let monitor = monitor_with(vec![safari_pid_reused_by_chrome()]);

    let rows = table(&monitor, ProcessView::ByApp, "");

    assert_eq!(
        outline(&rows),
        [
            "Google Chrome [Google Chrome]",
            "com.apple.WebKit.WebContent"
        ]
    );
}

#[test]
fn an_action_on_an_app_never_reaches_a_process_of_the_app_that_had_its_pid() {
    let mut monitor = monitor_with(vec![safari_pid_reused_by_chrome()]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Google Chrome");
    let ActionCheck::NeedsConfirmation(confirmation) =
        check_app_action(&app, ProcessAction::ForceKill)
    else {
        panic!("Force Kill on an App runs without a confirmation");
    };

    monitor.run_action(confirmation.confirm());

    assert_eq!(ran(&monitor), [(500, ProcessAction::ForceKill)]);
}

#[test]
fn without_both_start_times_a_process_is_in_the_app_bundle_of_its_program() {
    // macOS gave no start time for Terminal, so ChiBeChi cannot be sure that
    // PID 700 is still the Terminal that the shell runs for.
    let terminal = Process {
        started_at: Value::Unavailable(Unavailable::NeedsEarlierSample),
        ..terminal()
    };
    let monitor = monitor_with(vec![vec![terminal, zsh(), chrome(), chrome_helper()]]);

    let rows = table(&monitor, ProcessView::ByApp, "");

    assert_eq!(
        outline(&rows),
        [
            "Google Chrome [Google Chrome, Google Chrome Helper]",
            "Terminal [Terminal]",
            "zsh",
        ]
    );
}

#[test]
fn an_app_row_shows_the_totals_of_its_processes() {
    let busy_helper = Process {
        cpu_percent: Value::Available(30.5),
        memory_bytes: Value::Available(2_000_000_000.0),
        threads: Value::Available(20.0),
        ..chrome_helper()
    };
    let monitor = monitor_with(vec![vec![chrome(), busy_helper]]);
    let rows = table(&monitor, ProcessView::ByApp, "");
    let chrome = Subject::App(app_row(&rows, "Google Chrome"));

    let text = |column: ProcessColumn| column.subject_text(&chrome);

    assert_eq!(text(ProcessColumn::Cpu), Value::Available("31.5%".into()));
    assert_eq!(
        text(ProcessColumn::Memory),
        Value::Available("1.86 GB".into())
    );
    assert_eq!(text(ProcessColumn::Threads), Value::Available("22".into()));
    assert_eq!(text(ProcessColumn::User), Value::Available("alice".into()));
    assert_eq!(text(ProcessColumn::Pid), Value::Available(String::new()));
    assert_eq!(
        text(ProcessColumn::Path),
        Value::Available("/Applications/Google Chrome.app".into())
    );
}

#[test]
fn an_app_total_is_unavailable_when_a_process_hides_its_value() {
    // A total without the hidden value would look smaller than the real use.
    let updater = protected(started_by(1, process(800, CHROME_HELPER)));
    let monitor = monitor_with(vec![vec![chrome(), updater]]);
    let rows = table(&monitor, ProcessView::ByApp, "");
    let chrome = Subject::App(app_row(&rows, "Google Chrome"));

    assert_eq!(
        ProcessColumn::Cpu.subject_text(&chrome),
        Value::Unavailable(Unavailable::NeedsHelper)
    );
    assert_eq!(
        ProcessColumn::User.subject_text(&chrome),
        Value::Available("alice, root".into())
    );
}

#[test]
fn an_app_is_a_system_process_only_when_all_its_processes_are_and_protected_when_any_is() {
    let on_system_volume = |process: Process| Process {
        volume: Value::Available(ProgramVolume::System),
        ..process
    };
    let updater = protected(started_by(1, process(800, CHROME_HELPER)));
    let monitor = monitor_with(vec![vec![
        safari(),
        on_system_volume(web_content()),
        on_system_volume(terminal()),
        on_system_volume(zsh()),
        chrome(),
        updater,
    ]]);
    let rows = table(&monitor, ProcessView::ByApp, "");
    let labels = |name: &str| {
        let app = Subject::App(app_row(&rows, name));
        [
            ProcessColumn::SystemProcess.subject_text(&app),
            ProcessColumn::ProtectedProcess.subject_text(&app),
        ]
    };
    let yes = || Value::Available("Yes".to_owned());
    let no = || Value::Available("No".to_owned());

    // Safari here is not from macOS, though its web pages are.
    assert_eq!(labels("Safari"), [no(), no()]);
    assert_eq!(labels("Terminal"), [yes(), no()]);
    // Acting on all of Chrome needs admin rights for its root updater.
    assert_eq!(labels("Google Chrome"), [no(), yes()]);
}

#[test]
fn app_rows_and_their_processes_sort_by_the_chosen_column() {
    let busy_chrome = Process {
        cpu_percent: Value::Available(50.0),
        ..chrome()
    };
    let monitor = monitor_with(vec![vec![
        cfprefsd(),
        safari(),
        web_content(),
        busy_chrome,
        chrome_helper(),
    ]]);
    let by_cpu = ProcessSort {
        column: ProcessColumn::Cpu,
        order: SortOrder::Descending,
    };

    let rows = process_table(monitor.processes().unwrap(), ProcessView::ByApp, "", by_cpu);

    // Chrome uses 51%, Safari 2%, cfprefsd 1%. Equal values keep PID order.
    assert_eq!(
        outline(&rows),
        [
            "Google Chrome [Google Chrome, Google Chrome Helper]",
            "Safari [Safari, com.apple.WebKit.WebContent]",
            "cfprefsd",
        ]
    );
}

#[test]
fn the_tree_shows_each_process_under_the_process_that_started_it() {
    let monitor = monitor_with(vec![a_mac()]);

    let rows = table(&monitor, ProcessView::Tree, "");

    assert_eq!(
        outline(&rows),
        [
            "kernel_task [launchd [cfprefsd, Safari, com.apple.WebKit.WebContent, \
          Google Chrome [Google Chrome Helper], Terminal [zsh [cargo]]]]"
        ]
    );
}

#[test]
fn the_tree_puts_a_process_whose_parent_is_not_listed_at_the_top() {
    // macOS gives an orphan to launchd, but a parent can end between the
    // reads of one Sample.
    let monitor = monitor_with(vec![vec![safari(), zsh(), cargo()]]);

    let rows = table(&monitor, ProcessView::Tree, "");

    assert_eq!(outline(&rows), ["Safari", "zsh [cargo]"]);
}

#[test]
fn the_flat_view_lists_every_process_on_its_own() {
    let monitor = monitor_with(vec![a_mac()]);

    let rows = table(&monitor, ProcessView::Flat, "");

    assert_eq!(rows.len(), a_mac().len());
    assert!(
        rows.iter()
            .all(|row| row.children.is_empty() && matches!(row.subject, Subject::Process(_)))
    );
}

/// Each row and the rows under it with the file name of its App's bundle, in
/// order: "zsh: Terminal.app".
fn app_bundles(rows: &[TableRow]) -> Vec<String> {
    rows.iter()
        .flat_map(|row| {
            let name = ProcessColumn::Name.subject_text(&row.subject);
            let app = row.app_bundle.as_deref().map_or("no App", |bundle_path| {
                bundle_path.rsplit('/').next().unwrap()
            });
            let own = format!("{}: {app}", name.available().unwrap());
            [vec![own], app_bundles(&row.children)].concat()
        })
        .collect()
}

#[test]
fn a_row_says_which_app_it_belongs_to_in_every_view() {
    let monitor = monitor_with(vec![vec![
        launchd(),
        safari(),
        web_content(),
        terminal(),
        zsh(),
    ]]);

    let of_processes = [
        "launchd: no App",
        "Safari: Safari.app",
        "com.apple.WebKit.WebContent: Safari.app",
        "Terminal: Terminal.app",
        "zsh: Terminal.app",
    ];
    for view in [ProcessView::Tree, ProcessView::Flat] {
        assert_eq!(app_bundles(&table(&monitor, view, "")), of_processes);
    }
    let by_app = table(&monitor, ProcessView::ByApp, "");
    assert_eq!(
        app_bundles(&by_app),
        [
            "launchd: no App",
            "Safari: Safari.app",
            "Safari: Safari.app",
            "com.apple.WebKit.WebContent: Safari.app",
            "Terminal: Terminal.app",
            "Terminal: Terminal.app",
            "zsh: Terminal.app",
        ]
    );
    let terminal = by_app.last().unwrap().app_bundle.as_deref();
    assert_eq!(
        terminal,
        Some("/System/Applications/Utilities/Terminal.app")
    );
}

#[test]
fn a_process_with_its_path_alone_belongs_to_the_app_it_is_in() {
    // A Protected Process in Limited Mode and a Process saved in History:
    // macOS or the file does not say who is responsible for them.
    let helper = protected(chrome_helper());
    let shell = protected(zsh());
    let processes = [terminal(), helper.clone(), shell.clone()];

    let found: Vec<_> = app_bundles_of([&helper, &shell].to_vec(), &processes)
        .map(|(_, bundle_path)| bundle_path)
        .collect();

    assert_eq!(found, [Some("/Applications/Google Chrome.app"), None]);
}

#[test]
fn searching_by_app_name_finds_its_processes_in_every_view() {
    let monitor = monitor_with(vec![a_mac()]);

    assert_eq!(
        outline(&table(&monitor, ProcessView::ByApp, "terminal")),
        ["Terminal [Terminal, zsh, cargo]"]
    );
    assert_eq!(
        outline(&table(&monitor, ProcessView::Flat, "terminal")),
        ["Terminal", "zsh", "cargo"]
    );
    // The tree keeps the Processes that lead to a match.
    assert_eq!(
        outline(&table(&monitor, ProcessView::Tree, "cargo")),
        ["kernel_task [launchd [Terminal [zsh [cargo]]]]"]
    );
}

#[test]
fn an_app_row_opens_to_the_processes_that_match_the_search() {
    let monitor = monitor_with(vec![a_mac()]);

    let rows = table(&monitor, ProcessView::ByApp, "720");

    assert_eq!(outline(&rows), ["Terminal [cargo]"]);
    // Its totals still count every Process of the App.
    let app = app_row(&rows, "Terminal");
    assert_eq!(app.processes.len(), 3);
}

#[test]
fn an_app_is_the_same_app_in_a_later_sample_while_its_bundle_runs() {
    let mut monitor = monitor_with(vec![a_mac(), vec![safari(), web_content()]]);
    let before = Subject::App(app_row(&table(&monitor, ProcessView::ByApp, ""), "Safari"));
    monitor.take_sample();

    let after = Subject::App(app_row(&table(&monitor, ProcessView::ByApp, ""), "Safari"));

    assert!(before.is_same(&after));
    assert!(!before.is_same(&Subject::Process(safari())));
}

#[test]
fn an_action_on_an_app_runs_on_every_process_of_the_app() {
    for action in [
        ProcessAction::Suspend,
        ProcessAction::Resume,
        ProcessAction::SendSignal(Signal::SIGHUP),
    ] {
        let mut monitor = monitor_with(vec![a_mac()]);
        let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Terminal");

        let ActionCheck::RunsNow(request) = check_app_action(&app, action) else {
            panic!("{} on an App asks for more than a click", action.name());
        };
        assert!(ran(&monitor).is_empty(), "checking runs nothing");
        monitor.run_action(request);

        let targets: Vec<(ActionTarget, ProcessAction)> = [terminal(), zsh(), cargo()]
            .iter()
            .map(|process| (target(process), action))
            .collect();
        assert_eq!(monitor.platform().ran_actions(), targets);
        assert_eq!(monitor.last_action().unwrap().result, ActionResult::Done);
    }
}

#[test]
fn suspending_an_app_says_what_it_did() {
    let mut monitor = monitor_with(vec![a_mac()]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Safari");
    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Suspend) else {
        panic!("Suspend on an App asks for more than a click");
    };

    let report = monitor.run_action(request);

    assert_eq!(
        report.text(),
        "Suspended Safari (2 Processes). Resume it to let it run again."
    );
}

#[test]
fn force_kill_on_an_app_needs_one_confirmation_for_all_its_processes() {
    let mut monitor = monitor_with(vec![a_mac()]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Google Chrome");

    let ActionCheck::NeedsConfirmation(confirmation) =
        check_app_action(&app, ProcessAction::ForceKill)
    else {
        panic!("Force Kill on an App runs without a confirmation");
    };
    assert_eq!(
        confirmation.question(),
        "Force Kill Google Chrome (2 Processes)?"
    );
    assert!(
        ran(&monitor).is_empty(),
        "nothing runs before the user confirms"
    );

    let report = monitor.run_action(confirmation.confirm());

    assert_eq!(report.text(), "Force Killed Google Chrome (2 Processes).");
    assert_eq!(
        ran(&monitor),
        [
            (600, ProcessAction::ForceKill),
            (610, ProcessAction::ForceKill)
        ]
    );
}

#[test]
fn quit_on_an_app_asks_the_app_itself_to_quit_like_cmd_q() {
    let mut monitor = monitor_with(vec![a_mac(), vec![chrome_helper()], vec![]]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Google Chrome");
    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Quit) else {
        panic!("Quit on an App asks for more than a click");
    };

    let report = monitor.run_action(request).clone();

    // Like Cmd-Q, the App gets the request, and its helpers end with it. No
    // signal goes to any Process.
    assert_eq!(monitor.platform().quit_apps(), [target(&chrome())]);
    assert!(ran(&monitor).is_empty());
    assert_eq!(report.result, ActionResult::Waiting);
    assert_eq!(
        report.text(),
        "Asked Google Chrome (2 Processes) to quit. Waiting for it to end."
    );

    // Chrome itself has ended; its helper ends a moment later.
    monitor.take_sample();
    let report = monitor.last_action().unwrap();
    assert_eq!(report.result, ActionResult::Done);
    assert_eq!(report.text(), "Google Chrome (2 Processes) quit.");
}

#[test]
fn quit_on_an_app_is_refused_while_the_app_still_runs_after_the_wait() {
    let wait = QUIT_WAIT.as_millis() as u64;
    let samples = vec![
        sample_at(0, a_mac()),
        sample_at(wait, vec![safari(), web_content()]),
    ];
    let mut monitor = Monitor::new(FakePlatform::new(samples));
    monitor.take_sample();
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Safari");
    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Quit) else {
        panic!("Quit on an App asks for more than a click");
    };
    monitor.run_action(request);

    monitor.take_sample();

    assert_eq!(monitor.last_action().unwrap().result, ActionResult::Refused);
}

#[test]
fn quit_on_an_app_is_blocked_when_no_process_is_the_app_itself() {
    // macOS hides who is responsible for another user's Processes, so
    // ChiBeChi cannot tell which one would take Cmd-Q.
    let agent = protected(process(
        810,
        "/Library/Application Support/Backup/Backup Agent.app/Contents/MacOS/backupd",
    ));
    let monitor = monitor_with(vec![vec![agent]]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Backup Agent");

    let ActionCheck::Blocked(reason) = check_app_action(&app, ProcessAction::Quit) else {
        panic!("Quit on an App with no App Process is not blocked");
    };
    assert_eq!(
        reason,
        "ChiBeChi cannot tell which Process of Backup Agent is the App itself, so it cannot ask \
         Backup Agent to quit the way Cmd-Q does. Quit its Processes one by one instead."
    );
    // No other Process Action is blocked. Its one Process is a Protected
    // Process, which needs the Helper in Limited Mode.
    assert!(matches!(
        check_app_action(&app, ProcessAction::Suspend),
        ActionCheck::NeedsHelper(_)
    ));
}

#[test]
fn an_app_action_skips_processes_that_ended_since_the_sample() {
    // The user acts on Terminal as the build ends.
    let mut monitor = monitor_with(vec![a_mac(), vec![terminal(), zsh()]]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Terminal");
    monitor.take_sample();
    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Suspend) else {
        panic!("Suspend on an App asks for more than a click");
    };

    let report = monitor.run_action(request);

    assert_eq!(report.result, ActionResult::Done);
    assert_eq!(
        ran(&monitor),
        [(700, ProcessAction::Suspend), (710, ProcessAction::Suspend)]
    );
}

#[test]
fn an_app_action_never_reaches_a_new_process_with_a_reused_pid() {
    // Before the user confirms, the Chrome helper ends and macOS gives its
    // PID to a new Process.
    let new_process = Process {
        pid_version: Value::Available(99_999),
        ..process(610, "/usr/bin/ssh")
    };
    let mut monitor = monitor_with(vec![a_mac(), vec![chrome(), new_process]]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Google Chrome");
    let ActionCheck::NeedsConfirmation(confirmation) =
        check_app_action(&app, ProcessAction::ForceKill)
    else {
        panic!("Force Kill on an App runs without a confirmation");
    };
    monitor.take_sample();

    monitor.run_action(confirmation.confirm());

    assert_eq!(ran(&monitor), [(600, ProcessAction::ForceKill)]);
}

#[test]
fn an_app_action_that_misses_some_processes_says_how_many() {
    // One Process of the App changed hands while it was read, so its PID
    // version is unknown and ChiBeChi will not act on it by PID alone.
    let unsure = Process {
        pid_version: Value::Unavailable(Unavailable::MacOsError("PID version changed".into())),
        ..chrome_helper()
    };
    let mut monitor = monitor_with(vec![vec![chrome(), unsure]]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Google Chrome");
    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Suspend) else {
        panic!("Suspend on an App asks for more than a click");
    };

    let report = monitor.run_action(request);

    assert_eq!(
        report.result,
        ActionResult::PartlyDone {
            failed: 1,
            error: ActionError::Unidentified
        }
    );
    assert_eq!(
        report.text(),
        "Could not Suspend 1 of the 2 Processes of Google Chrome: ChiBeChi cannot tell it \
         apart from a later Process with the same PID. It reached the others."
    );
    assert_eq!(ran(&monitor), [(600, ProcessAction::Suspend)]);
}

#[test]
fn an_app_action_fails_when_every_process_has_ended() {
    let mut monitor = monitor_with(vec![a_mac(), vec![]]);
    let app = app_row(&table(&monitor, ProcessView::ByApp, ""), "Safari");
    monitor.take_sample();
    let ActionCheck::RunsNow(request) = check_app_action(&app, ProcessAction::Resume) else {
        panic!("Resume on an App asks for more than a click");
    };

    let report = monitor.run_action(request);

    assert_eq!(report.result, ActionResult::Failed(ActionError::Ended));
    assert!(ran(&monitor).is_empty());
}
