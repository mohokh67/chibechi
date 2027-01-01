//! Diagnosis: ChiBeChi's answer to "why is this Mac slow?". Fixed rules look
//! at the last [`DIAGNOSIS_SPAN`] of Samples, fully offline, and give ranked
//! Findings. Each Finding has its evidence, a plain-words explanation, the
//! moment the slowness started and a suggested next step.
//!
//! ChiBeChi only suggests. A next step is a Process Action that goes through
//! [`check_action`](crate::check_action) or
//! [`check_app_action`](crate::check_app_action) like any other, or a pane of
//! System Settings from a fixed list, so it runs only when the user clicks
//! it, after the usual confirmation.
//!
//! The Monitor keeps a few numbers of each Sample for 10 minutes, not its
//! Processes, so a Sample costs almost nothing. The checks run only when a
//! page asks for the Diagnosis.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use crate::action::is_critical;
use crate::app::{app_bundles, app_bundles_of, app_name};
use crate::{
    ActionTarget, App, ClusterKind, CpuCluster, DiskMetric, GpuMetric, Level, MemoryMetric, Metric,
    Monitor, Platform, Point, Process, ProcessAction, Resource, SPACE_USED, Sample, SettingsPane,
    Subject, THERMAL_STATE, TOTAL_CPU, ThermalState, Timestamp, Unit, Value, Volume,
};

/// How far back from the newest Sample each check looks.
pub const DIAGNOSIS_SPAN: Duration = Duration::from_secs(10 * 60);

/// How long a cause must last to be a Finding. A short peak, such as an App
/// that opens, is normal.
const LASTS_AT_LEAST: Duration = Duration::from_secs(30);

/// How long a cause may stop without ending. A shorter dip leaves the moment
/// the slowness started as it was, and the Finding stays on show.
const DIP: Duration = Duration::from_secs(15);

/// One core busy all the time, in the unit of a Process's CPU use.
const ONE_CORE: f64 = 100.0;

/// The part of all CPU use above which an App or Process uses most of it.
const MOST: f64 = 0.5;

/// How much swap must grow within [`SWAP_GROWTH_SPAN`] to count as growing:
/// 100 MB.
const SWAP_GROWTH: f64 = 100.0 * 1024.0 * 1024.0;

const SWAP_GROWTH_SPAN: Duration = Duration::from_secs(60);

/// How many Apps and Processes a Finding lists as top users.
const TOP_USERS: usize = 3;

/// How busy a core must be, in percent, to count as busy all the time. A
/// cluster with such a core runs at its top speed unless macOS holds it
/// back.
const BUSY_CORE: f64 = 90.0;

/// The part of its top speed below which a cluster runs held back: below its
/// "Top speed" Level.
const HELD_BACK: f64 = 0.9;

/// The volume macOS starts from. Only its free space slows the Mac.
const STARTUP_VOLUME: &str = "/";

/// How much CPU a background job must use, all its Processes together, to
/// count as busy: half a core.
const JOB_BUSY_CPU: f64 = 50.0;

/// How much a background job must read and write each second, all its
/// Processes together, to count as busy: 10 MB.
const JOB_BUSY_DISK: f64 = 10e6;

/// What a Finding says of a Critical Process it names, in place of advice to
/// quit it: every Process Action on one is blocked.
const CANNOT_QUIT: &str =
    "This Process is a part of macOS that must keep running, so you cannot quit it.";

/// A fixed rule that looks for one cause of slowness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Check {
    /// The CPU is at its limit, or one App or Process uses most of it.
    Cpu,
    /// Memory pressure is yellow or red, or swap keeps growing.
    Memory,
    /// The GPU is at its limit.
    Gpu,
    /// One Process keeps the disk busy, or the startup volume is almost full.
    Disk,
    /// The thermal check: macOS says the Mac is hot, and holds the processor
    /// below its top speed.
    Heat,
    /// A background job of macOS, such as Spotlight indexing, is busy.
    BackgroundJob,
}

impl Check {
    /// Every check, in the order the Diagnosis page names them.
    pub const ALL: [Check; 6] = [
        Check::Cpu,
        Check::Memory,
        Check::Gpu,
        Check::Disk,
        Check::Heat,
        Check::BackgroundJob,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Check::Cpu => "CPU",
            Check::Memory => "Memory",
            Check::Gpu => "GPU",
            Check::Disk => "Disk",
            Check::Heat => "Heat",
            Check::BackgroundJob => "Background jobs",
        }
    }
}

/// One cause of slowness that a check found.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// The check that found it.
    pub check: Check,
    /// How much it slows the Mac: red slows it the most, then yellow.
    pub level: Level,
    /// What is wrong, in a few words, such as "Google Chrome uses most of the
    /// CPU".
    pub title: String,
    /// The bundle path of the App its title names, or whose Process its title
    /// names. `None` when the title names neither.
    pub app_bundle: Option<String>,
    /// Why it makes the Mac slow and what to do, in plain words.
    pub explanation: String,
    /// When the slowness started: the first Sample of the last 10 minutes
    /// since which the cause has lasted.
    pub since: Timestamp,
    /// The numbers behind it, as the user reads them.
    pub evidence: Vec<Evidence>,
    /// The Apps and Processes that use the most of the resource behind it,
    /// largest first.
    pub top_users: Vec<TopUser>,
    /// Why its App and Process numbers can be up to
    /// [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL) old, when they count
    /// a Process read less often ([`Process::idle_read_at`],
    /// [`Process::gpu_read_less_often`]).
    pub idle_note: Option<String>,
    /// A chart of the metric behind it over the last 10 minutes.
    pub chart: Chart,
    /// What the user can do about it, or `None` when ChiBeChi cannot tell
    /// which App or Process to act on, or when that is a Critical Process.
    pub next_step: Option<NextStep>,
}

/// An App or Process that uses a lot of the resource behind a Finding.
#[derive(Debug, Clone, PartialEq)]
pub struct TopUser {
    pub name: String,
    /// The bundle path of the App, or of the App the Process belongs to, if
    /// any.
    pub app_bundle: Option<String>,
    /// How much it uses, such as "2.4 GB".
    pub value: String,
}

/// One number behind a Finding, as the user reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    /// What the number is, such as "Total CPU load".
    pub label: String,
    /// The number, such as "97.3% (At its limit)".
    pub value: String,
}

/// A metric and its points, oldest first, for a Finding's chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub metric: &'static Metric,
    pub points: Vec<Point>,
}

/// What the user can do about a Finding.
#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "a Finding has at most one, made only when a page asks for the Diagnosis"
)]
pub enum NextStep {
    /// A Process Action on an App or Process. The page checks it with
    /// [`check_action`](crate::check_action) or
    /// [`check_app_action`](crate::check_app_action), so it is blocked,
    /// confirmed and run like the same action anywhere else.
    ProcessAction {
        subject: Subject,
        action: ProcessAction,
    },
    /// Open a pane of System Settings where the user can fix the cause.
    /// Opening it changes nothing until the user changes it there.
    OpenSettings(SettingsPane),
}

impl NextStep {
    /// What its button says, such as "Quit Google Chrome" or "Open Storage
    /// settings".
    pub fn label(&self) -> String {
        match self {
            NextStep::ProcessAction { subject, action } => {
                let name = match subject {
                    Subject::App(app) => &app.name,
                    Subject::Process(process) => &process.name,
                };
                format!("{} {name}", action.name())
            }
            NextStep::OpenSettings(pane) => format!("Open {} settings", pane.name()),
        }
    }
}

impl<P: Platform> Monitor<P> {
    /// The Findings over the last [`DIAGNOSIS_SPAN`] of Samples, the one that
    /// slows the Mac the most first, or none when nothing slows it.
    ///
    /// A red Finding ranks above a yellow one. Of two with the same Level,
    /// the one that started first ranks higher, because it has slowed the Mac
    /// for longer.
    pub fn diagnosis(&self) -> Vec<Finding> {
        let recent = &self.recent().moments;
        let processes = self.processes().unwrap_or(&[]);
        let volumes = self.volumes().unwrap_or(&[]);
        let mut findings: Vec<Finding> = [
            cpu_check(recent, processes),
            memory_check(recent, processes),
            gpu_check(recent, processes),
            disk_use_check(recent, processes),
            disk_space_check(recent, volumes),
            heat_check(recent, processes),
        ]
        .into_iter()
        .flatten()
        .chain(background_job_check(recent, processes))
        .collect();
        findings.sort_by(|a, b| {
            rank(b.level)
                .cmp(&rank(a.level))
                .then(a.since.cmp(&b.since))
        });
        findings
    }

    /// How far back the Diagnosis looks now: [`DIAGNOSIS_SPAN`], or less
    /// until ChiBeChi has taken Samples for that long.
    pub fn diagnosis_covers(&self) -> Duration {
        let moments = &self.recent().moments;
        match (moments.front(), moments.back()) {
            (Some(oldest), Some(newest)) => newest.timestamp.duration_since(oldest.timestamp),
            _ => Duration::ZERO,
        }
    }
}

pub(crate) fn rank(level: Level) -> u8 {
    match level {
        Level::Green => 0,
        Level::Yellow => 1,
        Level::Red => 2,
    }
}

/// The few numbers of each Sample in the last [`DIAGNOSIS_SPAN`] that the
/// checks read, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Recent {
    moments: VecDeque<Moment>,
}

/// What the checks keep of one Sample.
#[derive(Debug)]
struct Moment {
    timestamp: Timestamp,
    cpu_load: Value<f64>,
    /// The memory pressure Level's number, as [`MemoryMetric::Pressure`]
    /// gives it.
    pressure: Value<f64>,
    swap_used: Value<f64>,
    /// The App or Process that used most of the CPU, if one did.
    cpu_hog: Option<Who>,
    gpu_load: Value<f64>,
    disk_read: Value<f64>,
    disk_write: Value<f64>,
    /// The Process that read and wrote the most, if it kept the disk busy.
    disk_hog: Option<Who>,
    /// How full the startup volume is, in percent.
    space_used: Value<f64>,
    /// The thermal state's Level number, as [`THERMAL_STATE`] gives it.
    heat: Value<f64>,
    /// The clock speed of a performance cluster with a core busy all the
    /// time, if one had such a core.
    busy_clock: Option<ClockSpeed>,
    /// Which of [`BACKGROUND_JOBS`] were busy: bit `n` for the job at `n`.
    busy_jobs: u8,
}

impl Recent {
    /// Keeps what the checks need of `sample`, and forgets Samples older than
    /// [`DIAGNOSIS_SPAN`].
    pub(crate) fn record(&mut self, sample: &Sample) {
        let now = sample.timestamp;
        // Also drops Samples newer than `now`, in case the system clock moved
        // back.
        self.moments
            .retain(|m| m.timestamp <= now && now.duration_since(m.timestamp) <= DIAGNOSIS_SPAN);
        let processes = sample.processes.available().map_or(&[][..], Vec::as_slice);
        let startup_volume = sample
            .disk
            .volumes
            .available()
            .and_then(|volumes| volumes.iter().find(|v| v.mount_point == STARTUP_VOLUME));
        self.moments.push_back(Moment {
            timestamp: now,
            cpu_load: sample.cpu.total_load_percent.clone(),
            pressure: MemoryMetric::Pressure.value(&sample.memory),
            swap_used: sample.memory.swap_used_bytes.clone(),
            cpu_hog: cpu_hog(processes),
            gpu_load: sample.gpu.load_percent.clone(),
            disk_read: sample.disk.read_bytes_per_second.clone(),
            disk_write: sample.disk.write_bytes_per_second.clone(),
            disk_hog: disk_hog(processes),
            space_used: startup_volume.map_or(Value::default(), Volume::used_percent),
            heat: ThermalState::value(&sample.thermal_state),
            busy_clock: sample.cpu.clusters.available().and_then(|c| busy_clock(c)),
            busy_jobs: job_use(processes)
                .iter()
                .enumerate()
                .filter(|(_, used)| used.busy())
                .fold(0, |bits, (job, _)| bits | 1 << job),
        });
    }
}

/// The App or Process among `processes` that uses most of the CPU: more
/// than half of all CPU use, and at least one core.
///
/// It runs on every Sample, so it groups only the Processes that can change
/// a total: most used no CPU since the previous Sample. Their totals are the
/// same as with every Process grouped.
fn cpu_hog(processes: &[Process]) -> Option<Who> {
    let counted: Vec<&Process> = processes
        .iter()
        .filter(|process| process.cpu_percent != Value::Available(0.0))
        .collect();
    let all: f64 = counted
        .iter()
        .filter_map(|process| process.cpu_percent.available())
        .sum();
    // Below one core in all, nothing can use one core.
    if all < ONE_CORE {
        return None;
    }
    // A background job of macOS is never the hog: the background-job check
    // tells about it, and it needs no quitting.
    let top = users(app_bundles_of(counted, processes), Resource::Cpu)
        .into_iter()
        .filter(|user| !user.who.is_background_job())
        .max_by(|a, b| a.amount.total_cmp(&b.amount))?;
    if uses_most_cpu(top.amount, all) {
        top.who.key()
    } else {
        None
    }
}

fn uses_most_cpu(amount: f64, all: f64) -> bool {
    amount >= ONE_CORE && amount > all * MOST
}

/// How much of `resource` every Process uses together, leaving out those
/// whose use is unavailable.
fn total(processes: &[Process], resource: Resource) -> f64 {
    processes
        .iter()
        .filter_map(|process| resource.value(process).available())
        .sum()
}

/// An App, or a Process that belongs to no App, as the checks tell them
/// apart from one Sample to the next: an App by its bundle path, a Process
/// by its PID and PID version.
#[derive(Debug, Clone, PartialEq)]
enum Who {
    App(String),
    Process(ActionTarget),
}

impl Who {
    /// Who `process` is, or `None` when its Sample has no PID version: its
    /// PID alone could name a later Process that got the same PID.
    fn process(process: &Process) -> Option<Who> {
        ActionTarget::of(process).map(Who::Process)
    }
}

/// An App or a Process outside any App in one Sample, and how much of a
/// resource it uses: an App counts all its Processes together.
pub(crate) struct User<'a> {
    pub(crate) who: UserRef<'a>,
    pub(crate) amount: f64,
}

pub(crate) enum UserRef<'a> {
    /// The App's bundle path.
    App(&'a str),
    Process(&'a Process),
}

impl UserRef<'_> {
    fn key(&self) -> Option<Who> {
        match self {
            UserRef::App(bundle_path) => Some(Who::App((*bundle_path).to_owned())),
            UserRef::Process(process) => Who::process(process),
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            UserRef::App(bundle_path) => app_name(bundle_path),
            UserRef::Process(process) => &process.name,
        }
    }

    /// The bundle path of the App, if it is one.
    fn app_bundle(&self) -> Option<String> {
        match self {
            UserRef::App(bundle_path) => Some((*bundle_path).to_owned()),
            UserRef::Process(_) => None,
        }
    }

    /// Whether this is a Process outside any App whose program is part of
    /// macOS, such as WindowServer. Quitting one can log the user out, so a
    /// next step never names it. An App, even one of Apple's, quits cleanly.
    fn is_macos_program(&self) -> bool {
        self.is_critical()
            || matches!(self, UserRef::Process(process)
                if process.path.available().is_some_and(|path| on_system_volume(path)))
    }

    /// Whether this is a Critical Process, which has no next step.
    fn is_critical(&self) -> bool {
        matches!(self, UserRef::Process(process) if is_critical(process))
    }

    /// Whether this is a Process of one of [`BACKGROUND_JOBS`].
    fn is_background_job(&self) -> bool {
        matches!(self, UserRef::Process(process) if background_job(process).is_some())
    }

    /// The App, with its Processes, or the Process, to act on.
    fn subject(&self, processes: &[Process], bundles: &[Option<&str>]) -> Subject {
        match self {
            UserRef::App(bundle_path) => Subject::App(App {
                name: app_name(bundle_path).to_owned(),
                bundle_path: (*bundle_path).to_owned(),
                processes: processes
                    .iter()
                    .zip(bundles)
                    .filter(|(_, bundle)| **bundle == Some(*bundle_path))
                    .map(|(process, _)| process.clone())
                    .collect(),
            }),
            UserRef::Process(process) => Subject::Process((*process).clone()),
        }
    }
}

/// Each App and each Process outside any App among `processes`, which come
/// with the bundle path of their App, and its use of `resource`, in the
/// order of the Sample. A Process whose use is unavailable is left out, never
/// counted as 0; so is an App with one, because its total would look smaller
/// than it is.
pub(crate) fn users<'a>(
    processes: impl IntoIterator<Item = (&'a Process, Option<&'a str>)>,
    resource: Resource,
) -> Vec<User<'a>> {
    let mut users: Vec<User> = Vec::new();
    // Each App's place in `users`, or `None` once one of its Processes has an
    // unavailable use.
    let mut app_index: HashMap<&str, Option<usize>> = HashMap::new();
    for (process, bundle) in processes {
        let amount = resource.value(process).available().copied();
        match (bundle, amount) {
            (Some(bundle_path), amount) => {
                let index = app_index.entry(bundle_path).or_insert_with(|| {
                    users.push(User {
                        who: UserRef::App(bundle_path),
                        amount: 0.0,
                    });
                    Some(users.len() - 1)
                });
                match (*index, amount) {
                    (Some(at), Some(amount)) => users[at].amount += amount,
                    (Some(at), None) => {
                        users[at].amount = f64::NAN;
                        *index = None;
                    }
                    (None, _) => {}
                }
            }
            (None, Some(amount)) => users.push(User {
                who: UserRef::Process(process),
                amount,
            }),
            (None, None) => {}
        }
    }
    users.retain(|user| !user.amount.is_nan());
    users
}

/// Every user of `resource` among `processes`, largest first. `bundles` is
/// the App of each Process.
fn ranked_users<'a>(
    processes: &'a [Process],
    bundles: &[Option<&'a str>],
    resource: Resource,
) -> Vec<User<'a>> {
    let mut users = users(processes.iter().zip(bundles.iter().copied()), resource);
    users.sort_by(|a, b| b.amount.total_cmp(&a.amount));
    users
}

/// The [`TOP_USERS`] first of `ranked`, such as "Google Chrome: 2.4 GB".
fn top_users(ranked: &[User], resource: Resource) -> Vec<TopUser> {
    ranked
        .iter()
        .take(TOP_USERS)
        .map(|user| TopUser {
            name: user.who.name().to_owned(),
            app_bundle: user.who.app_bundle(),
            value: resource.metric().format(&Value::Available(user.amount)),
        })
        .collect()
}

/// Quit `who`, as the suggested next step, or `None` for a Critical Process.
fn quit(who: &UserRef, processes: &[Process], bundles: &[Option<&str>]) -> Option<NextStep> {
    (!who.is_critical()).then(|| NextStep::ProcessAction {
        subject: who.subject(processes, bundles),
        action: ProcessAction::Quit,
    })
}

/// A value with its Level's name, such as "97.3% (At its limit)".
fn reading(metric: &Metric, value: &Value<f64>) -> String {
    let text = metric.format(value);
    match metric.level(value).zip(metric.levels) {
        Some((level, levels)) if metric.unit != Unit::Level => {
            format!("{text} ({})", levels.name(level))
        }
        _ => text,
    }
}

fn chart(
    metric: &'static Metric,
    moments: &VecDeque<Moment>,
    value: impl Fn(&Moment) -> Value<f64>,
) -> Chart {
    Chart {
        metric,
        points: moments
            .iter()
            .map(|moment| Point {
                timestamp: moment.timestamp,
                value: value(moment),
            })
            .collect(),
    }
}

/// When the slowness started: the first moment of the newest stretch in
/// which `holds` is true. `None` unless it held within [`DIP`] of the
/// newest moment and has lasted at least [`LASTS_AT_LEAST`]. A dip shorter
/// than [`DIP`] does not end a stretch.
fn slow_since(
    moments: &VecDeque<Moment>,
    holds: impl Fn(usize, &Moment) -> bool,
) -> Option<Timestamp> {
    let newest = moments.back()?.timestamp;
    let mut first: Option<Timestamp> = None;
    let mut last: Option<Timestamp> = None;
    for (index, moment) in moments.iter().enumerate().rev() {
        let reached = first.unwrap_or(newest);
        if reached.duration_since(moment.timestamp) > DIP {
            break;
        }
        if holds(index, moment) {
            first = Some(moment.timestamp);
            last.get_or_insert(moment.timestamp);
        }
    }
    let (first, last) = (first?, last?);
    (last.duration_since(first) >= LASTS_AT_LEAST).then_some(first)
}

/// The hog that `hog` picks from the newest moment that had one, if that was
/// within [`DIP`] of now.
fn latest_hog<'a>(
    moments: &'a VecDeque<Moment>,
    hog: impl Fn(&'a Moment) -> Option<&'a Who>,
) -> Option<&'a Who> {
    let newest = moments.back()?.timestamp;
    moments
        .iter()
        .rev()
        .take_while(|moment| newest.duration_since(moment.timestamp) <= DIP)
        .find_map(hog)
}

/// The CPU check: the CPU is at its limit (red), or one App or Process uses
/// most of it (yellow).
fn cpu_check(moments: &VecDeque<Moment>, processes: &[Process]) -> Option<Finding> {
    let newest = moments.back()?;
    // First the cause and its start, from the few numbers kept; the
    // Processes are grouped only once there is a Finding.
    let at_limit = slow_since(moments, |_, moment| {
        TOTAL_CPU.level(&moment.cpu_load) == Some(Level::Red)
    });
    let (since, hog) = match at_limit {
        Some(since) => (since, None),
        None => {
            let hog = latest_hog(moments, |moment| moment.cpu_hog.as_ref())?;
            let since = slow_since(moments, |_, moment| moment.cpu_hog.as_ref() == Some(hog))?;
            (since, Some(hog))
        }
    };

    let bundles = app_bundles(processes);
    let ranked = ranked_users(processes, &bundles, Resource::Cpu);
    // The App or Process to name: the hog, which must still run to be named
    // and acted on, or else the busiest.
    let named = match hog {
        Some(hog) => Some(
            ranked
                .iter()
                .find(|user| user.who.key().as_ref() == Some(hog))?,
        ),
        None => ranked.first(),
    };
    let all = total(processes, Resource::Cpu);
    let share = named.map(|user| Evidence {
        label: format!("{}'s part of all CPU use", user.who.name()),
        value: Unit::Percent.format_scale(user.amount / all * 100.0),
    });
    let total_load = Some(Evidence {
        label: String::from(TOTAL_CPU.name),
        value: reading(&TOTAL_CPU, &newest.cpu_load),
    });

    let (level, title, app_bundle, explanation, evidence) = match (hog, named) {
        (Some(_), Some(named)) => {
            let name = named.who.name();
            let advice = if named.who.is_critical() {
                CANNOT_QUIT
            } else {
                "That is normal while it does heavy work you asked for, such as exporting a \
                 video. If it should be resting, it may be stuck: quit it, and open it again \
                 if you need it."
            };
            (
                Level::Yellow,
                format!("{name} uses most of the CPU"),
                named.who.app_bundle(),
                format!(
                    "{name} keeps at least one core of the processor busy, and uses more of \
                     the CPU than everything else together. {advice}"
                ),
                [share, total_load],
            )
        }
        (_, busiest) => {
            let next = match busiest {
                Some(busiest) if busiest.who.is_critical() => {
                    format!(
                        "{} uses the most CPU now. {CANNOT_QUIT}",
                        busiest.who.name()
                    )
                }
                Some(busiest) => format!(
                    "{} uses the most CPU now. If you do not need it at the moment, quit it.",
                    busiest.who.name()
                ),
                None => String::from("The Processes page shows which Processes use the most CPU."),
            };
            (
                Level::Red,
                String::from("The CPU is at its limit"),
                None,
                format!(
                    "Every core of the processor is busy, so Apps must wait for their turn \
                     and the Mac feels slow. {next}"
                ),
                [total_load, share],
            )
        }
    };
    Some(Finding {
        check: Check::Cpu,
        level,
        title,
        app_bundle,
        explanation,
        since,
        evidence: evidence.into_iter().flatten().collect(),
        top_users: top_users(&ranked, Resource::Cpu),
        idle_note: Resource::Cpu.column().idle_note(processes),
        chart: chart(&TOTAL_CPU, moments, |moment| moment.cpu_load.clone()),
        next_step: named.and_then(|user| quit(&user.who, processes, &bundles)),
    })
}

/// The memory check: memory pressure is yellow or red, or swap keeps
/// growing. Red when the pressure is red now, yellow otherwise.
fn memory_check(moments: &VecDeque<Moment>, processes: &[Process]) -> Option<Finding> {
    let newest = moments.back()?;
    let pressure = MemoryMetric::Pressure.metric();
    let short_of_memory = |moment: &Moment| {
        matches!(
            pressure.level(&moment.pressure),
            Some(Level::Yellow | Level::Red)
        )
    };
    let swap_growing = swap_growing(moments);
    let since = slow_since(moments, |index, moment| {
        short_of_memory(moment) || swap_growing[index]
    })?;

    let swap_used = MemoryMetric::SwapUsed.metric();
    let (level, title, chart) = match pressure.level(&newest.pressure) {
        Some(level @ (Level::Yellow | Level::Red)) => (
            level,
            if level == Level::Red {
                "Memory pressure is very high"
            } else {
                "Memory pressure is high"
            },
            chart(pressure, moments, |moment| moment.pressure.clone()),
        ),
        _ => (
            Level::Yellow,
            "Swap keeps growing",
            chart(swap_used, moments, |moment| moment.swap_used.clone()),
        ),
    };

    let mut evidence = vec![
        Evidence {
            label: String::from(pressure.name),
            value: reading(pressure, &newest.pressure),
        },
        Evidence {
            label: String::from(swap_used.name),
            value: reading(swap_used, &newest.swap_used),
        },
    ];
    let swap_at_start = moments
        .iter()
        .find(|moment| moment.timestamp == since)
        .and_then(|moment| moment.swap_used.available());
    if let (Some(start), Some(now)) = (swap_at_start, newest.swap_used.available()) {
        evidence.push(Evidence {
            label: String::from("Swap added since the slowness started"),
            value: swap_used.format(&Value::Available((now - start).max(0.0))),
        });
    }

    let bundles = app_bundles(processes);
    let ranked = ranked_users(processes, &bundles, Resource::Memory);
    let mut explanation = String::from(
        "The Mac is short of memory. To make room, macOS compresses data and moves it to the \
         disk (swap). The disk is much slower than memory, so Apps must wait when they need \
         that data again, and the Mac feels slow. Quit the Apps you do not need, starting with \
         the ones that use the most memory.",
    );
    if let Some(biggest) = ranked.first() {
        explanation.push_str(&format!(" {} uses the most now.", biggest.who.name()));
        if biggest.who.is_critical() {
            explanation.push_str(&format!(" {CANNOT_QUIT}"));
        }
    }
    Some(Finding {
        check: Check::Memory,
        level,
        title: String::from(title),
        app_bundle: None,
        explanation,
        since,
        evidence,
        top_users: top_users(&ranked, Resource::Memory),
        idle_note: Resource::Memory.column().idle_note(processes),
        chart,
        next_step: ranked
            .first()
            .and_then(|biggest| quit(&biggest.who, processes, &bundles)),
    })
}

/// For each moment, whether swap used grew by at least [`SWAP_GROWTH`] over
/// the [`SWAP_GROWTH_SPAN`] before it.
fn swap_growing(moments: &VecDeque<Moment>) -> Vec<bool> {
    let mut start = 0;
    moments
        .iter()
        .map(|moment| {
            while moment.timestamp.duration_since(moments[start].timestamp) > SWAP_GROWTH_SPAN {
                start += 1;
            }
            match (
                moments[start].swap_used.available(),
                moment.swap_used.available(),
            ) {
                (Some(then), Some(now)) => now - then >= SWAP_GROWTH,
                _ => false,
            }
        })
        .collect()
}

/// The GPU check: the GPU is at its limit (red).
fn gpu_check(moments: &VecDeque<Moment>, processes: &[Process]) -> Option<Finding> {
    let newest = moments.back()?;
    let gpu_load = GpuMetric::Load.metric();
    let since = slow_since(moments, |_, moment| {
        gpu_load.level(&moment.gpu_load) == Some(Level::Red)
    })?;

    let bundles = app_bundles(processes);
    let ranked = ranked_users(processes, &bundles, Resource::Gpu);
    // The App or Process to name and act on: the busiest that is not a
    // program of macOS, such as WindowServer, which draws the screen for
    // every App.
    let named = ranked.iter().find(|user| !user.who.is_macos_program());
    let mut evidence = vec![Evidence {
        label: String::from(gpu_load.name),
        value: reading(gpu_load, &newest.gpu_load),
    }];
    let next = match named {
        Some(named) => {
            evidence.push(Evidence {
                label: format!("{}'s GPU use", named.who.name()),
                value: Resource::Gpu
                    .metric()
                    .format(&Value::Available(named.amount)),
            });
            format!(
                "{} uses the most GPU now. If you do not need it at the moment, quit it.",
                named.who.name()
            )
        }
        None => String::from("The GPU page shows which Processes use the most GPU."),
    };
    Some(Finding {
        check: Check::Gpu,
        level: Level::Red,
        title: String::from("The GPU is at its limit"),
        app_bundle: None,
        explanation: format!(
            "The GPU (graphics processor) is busy all the time, so drawing the screen, video \
             and games must wait for their turn, and windows and animations can stutter. That \
             is normal while a game, a 3D App or a video export runs. {next}"
        ),
        since,
        evidence,
        top_users: top_users(&ranked, Resource::Gpu),
        idle_note: Resource::Gpu.column().idle_note(processes),
        chart: chart(gpu_load, moments, |moment| moment.gpu_load.clone()),
        next_step: named.and_then(|user| quit(&user.who, processes, &bundles)),
    })
}

/// How many bytes `process` read and wrote each second together, or `None`
/// when macOS hides either.
fn disk_rate(process: &Process) -> Option<f64> {
    Some(
        process.disk_read_bytes_per_second.available()?
            + process.disk_write_bytes_per_second.available()?,
    )
}

/// The Level of a disk speed of `rate` bytes each second. Both disk speeds
/// share their Levels.
fn disk_level(rate: f64) -> Option<Level> {
    DiskMetric::ReadSpeed
        .metric()
        .level(&Value::Available(rate))
}

/// The Process among `processes` that read and wrote the most, if that kept
/// the disk busy: its speed's Level is yellow or red. A background job of
/// macOS is left out, because the background-job check tells about it.
fn disk_hog(processes: &[Process]) -> Option<Who> {
    processes
        .iter()
        .filter_map(|process| Some((process, disk_rate(process)?)))
        .filter(|&(_, rate)| matches!(disk_level(rate), Some(Level::Yellow | Level::Red)))
        .filter(|(process, _)| background_job(process).is_none())
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .and_then(|(process, _)| Who::process(process))
}

/// The disk check for one Process: it reads and writes so much that other
/// Apps must wait for the disk. Yellow, or red past the disk speeds' red
/// Level.
fn disk_use_check(moments: &VecDeque<Moment>, processes: &[Process]) -> Option<Finding> {
    let newest = moments.back()?;
    let hog = latest_hog(moments, |moment| moment.disk_hog.as_ref())?;
    let since = slow_since(moments, |_, moment| moment.disk_hog.as_ref() == Some(hog))?;
    // The Process must still run to be named and acted on.
    let process = processes
        .iter()
        .find(|process| Who::process(process).as_ref() == Some(hog))?;

    let name = &process.name;
    let advice = if is_critical(process) {
        CANNOT_QUIT
    } else {
        "That is normal while it copies, exports or installs something big. If it should be \
         resting, it may be stuck: quit it, and open it again if you need it."
    };
    let level = match disk_rate(process).and_then(disk_level) {
        Some(Level::Red) => Level::Red,
        _ => Level::Yellow,
    };
    let (read, write) = (Resource::DiskRead, Resource::DiskWrite);
    let (read_speed, write_speed) = (
        DiskMetric::ReadSpeed.metric(),
        DiskMetric::WriteSpeed.metric(),
    );
    let mut ranked: Vec<(&Process, f64)> = processes
        .iter()
        .filter_map(|process| Some((process, disk_rate(process)?)))
        .filter(|&(_, rate)| rate > 0.0)
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(TOP_USERS);
    let app_bundle = |process| {
        app_bundles_of(vec![process], processes)
            .find_map(|(_, bundle_path)| bundle_path.map(str::to_owned))
    };
    // The chart shows the whole Mac's speed in the direction the Process
    // uses most.
    let writes_most = write.value(process).available() >= read.value(process).available();
    let chart = if writes_most {
        chart(write_speed, moments, |moment| moment.disk_write.clone())
    } else {
        chart(read_speed, moments, |moment| moment.disk_read.clone())
    };
    Some(Finding {
        check: Check::Disk,
        level,
        title: format!("{name} uses the disk heavily"),
        app_bundle: app_bundle(process),
        explanation: format!(
            "{name} reads and writes so much data that other Apps must wait for the disk, so \
             opening files and Apps feels slow. {advice}"
        ),
        since,
        evidence: vec![
            Evidence {
                label: format!("{name} reads"),
                value: read.metric().format(read.value(process)),
            },
            Evidence {
                label: format!("{name} writes"),
                value: write.metric().format(write.value(process)),
            },
            Evidence {
                label: String::from(read_speed.name),
                value: reading(read_speed, &newest.disk_read),
            },
            Evidence {
                label: String::from(write_speed.name),
                value: reading(write_speed, &newest.disk_write),
            },
        ],
        top_users: ranked
            .into_iter()
            .map(|(process, rate)| TopUser {
                name: process.name.clone(),
                app_bundle: app_bundle(process),
                value: Unit::FileSizePerSecond.format(rate),
            })
            .collect(),
        // It counts only Processes that used the disk, and those were read
        // at this Sample: one read less often shows 0.
        idle_note: None,
        chart,
        next_step: quit(&UserRef::Process(process), processes, &[]),
    })
}

/// The disk check for space: less than 10% of the startup volume is free,
/// so its space used is red.
fn disk_space_check(moments: &VecDeque<Moment>, volumes: &[Volume]) -> Option<Finding> {
    let newest = moments.back()?;
    let since = slow_since(moments, |_, moment| {
        SPACE_USED.level(&moment.space_used) == Some(Level::Red)
    })?;
    let volume = volumes
        .iter()
        .find(|volume| volume.mount_point == STARTUP_VOLUME)?;
    let name = &volume.name;
    Some(Finding {
        check: Check::Disk,
        level: Level::Red,
        title: format!("{name} is almost full"),
        app_bundle: None,
        explanation: format!(
            "Less than 10% of {name}, the volume macOS starts from, is free. macOS needs free \
             space there for caches, updates and the memory it moves out of the way (swap), so \
             the Mac slows down and updates can fail. Delete or move files you do not need. \
             Storage settings shows what takes up the most space, and suggests ways to free \
             some."
        ),
        since,
        evidence: vec![
            Evidence {
                label: String::from(SPACE_USED.name),
                value: reading(&SPACE_USED, &newest.space_used),
            },
            Evidence {
                label: name.clone(),
                value: volume.space_text(),
            },
        ],
        top_users: Vec::new(),
        idle_note: None,
        chart: chart(&SPACE_USED, moments, |moment| moment.space_used.clone()),
        next_step: Some(NextStep::OpenSettings(SettingsPane::Storage)),
    })
}

/// A cluster's clock speed and its top speed, in MHz.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ClockSpeed {
    mhz: f64,
    top_mhz: f64,
}

impl ClockSpeed {
    fn held_back(self) -> bool {
        self.mhz < self.top_mhz * HELD_BACK
    }
}

/// The clock speed of the performance cluster that ran closest to its top
/// speed, among those with a core busy all the time. Such a cluster runs at
/// its top speed unless macOS holds it back. `None` when no performance
/// cluster had a busy core, or its speeds are unavailable.
fn busy_clock(clusters: &[CpuCluster]) -> Option<ClockSpeed> {
    clusters
        .iter()
        .filter(|cluster| cluster.kind == ClusterKind::Performance)
        .filter(|cluster| {
            cluster.cores.iter().any(|core| {
                core.load_percent
                    .available()
                    .is_some_and(|&load| load >= BUSY_CORE)
            })
        })
        .filter_map(|cluster| {
            Some(ClockSpeed {
                mhz: *cluster.clock_speed_mhz.available()?,
                top_mhz: *cluster.top_clock_speed_mhz.available()?,
            })
        })
        .max_by(|a, b| (a.mhz / a.top_mhz).total_cmp(&(b.mhz / b.top_mhz)))
}

/// The thermal check: macOS says the Mac is hot, and a performance cluster
/// runs below its top speed though one of its cores is busy all the time,
/// because macOS holds it back to make less heat. Never from the clock speed
/// alone: a busy chip also runs below its top speed when it shares its power
/// among many cores. Red when macOS says the Mac is too hot now, yellow
/// otherwise.
fn heat_check(moments: &VecDeque<Moment>, processes: &[Process]) -> Option<Finding> {
    let newest = moments.back()?;
    let held_back = |moment: &Moment| {
        let hot = matches!(
            THERMAL_STATE.level(&moment.heat),
            Some(Level::Yellow | Level::Red)
        );
        moment.busy_clock.filter(|clock| hot && clock.held_back())
    };
    let since = slow_since(moments, |_, moment| held_back(moment).is_some())?;
    // The newest clock speed held back, which is within a dip of now.
    let clock = moments.iter().rev().find_map(held_back)?;
    let unit = Unit::Megahertz {
        full_scale: clock.top_mhz.ceil() as u16,
    };
    let (speed, top_speed) = (unit.format(clock.mhz), unit.format(clock.top_mhz));

    let (level, title, how_hot) = match THERMAL_STATE.level(&newest.heat) {
        Some(Level::Red) => (
            Level::Red,
            "The Mac is too hot and slows down a lot",
            "too hot",
        ),
        _ => (Level::Yellow, "The Mac is hot and slows down", "hot"),
    };
    let bundles = app_bundles(processes);
    let ranked = ranked_users(processes, &bundles, Resource::Cpu);
    let busiest = ranked.first();
    let mut explanation = format!(
        "macOS says the Mac is {how_hot}, so it holds the processor below its top speed to \
         make less heat: the performance cores run at {speed}, though their top speed is \
         {top_speed}. Apps get less done each second, and the Mac feels slow until it cools. \
         Keep its vents free, use it on a hard, flat surface and out of the sun, and quit Apps \
         that work hard."
    );
    if let Some(busiest) = busiest {
        explanation.push_str(&format!(" {} uses the most CPU now.", busiest.who.name()));
        if busiest.who.is_critical() {
            explanation.push_str(&format!(" {CANNOT_QUIT}"));
        }
    }
    Some(Finding {
        check: Check::Heat,
        level,
        title: String::from(title),
        app_bundle: None,
        explanation,
        since,
        evidence: vec![
            Evidence {
                label: String::from(THERMAL_STATE.name),
                value: reading(&THERMAL_STATE, &newest.heat),
            },
            Evidence {
                label: String::from("Performance cluster clock speed"),
                value: format!("{speed} (top speed {top_speed})"),
            },
            Evidence {
                label: String::from(TOTAL_CPU.name),
                value: reading(&TOTAL_CPU, &newest.cpu_load),
            },
        ],
        top_users: top_users(&ranked, Resource::Cpu),
        idle_note: Resource::Cpu.column().idle_note(processes),
        chart: chart(&THERMAL_STATE, moments, |moment| moment.heat.clone()),
        next_step: busiest.and_then(|user| quit(&user.who, processes, &bundles)),
    })
}

/// A background job of macOS: work it does by itself from time to time,
/// which slows the Mac only until it is done.
struct BackgroundJob {
    /// Who does it, as the user knows it, such as "Spotlight".
    name: &'static str,
    /// The file names of its programs. They count only on the system volume.
    programs: &'static [&'static str],
    title: &'static str,
    /// What it does, and when it stops.
    explanation: &'static str,
    /// Where the user can see or change what it does.
    settings: Option<SettingsPane>,
}

/// The background jobs the background-job check knows.
const BACKGROUND_JOBS: [BackgroundJob; 4] = [
    BackgroundJob {
        name: "Spotlight",
        programs: &["mds", "mds_stores", "mdworker", "mdworker_shared"],
        title: "Spotlight is indexing files",
        explanation: "Spotlight is reading new and changed files, so that a search finds them. \
            It is busiest after a macOS update, or after you copy many files or connect a \
            disk, and it stops by itself once its index is up to date. To make it do less, \
            leave folders you never search out of Spotlight in Spotlight settings.",
        settings: Some(SettingsPane::Spotlight),
    },
    BackgroundJob {
        name: "Time Machine",
        programs: &["backupd"],
        title: "Time Machine is backing up",
        explanation: "Time Machine is copying the files that changed since the last backup to \
            your backup disk. The first backup takes the longest. Time Machine settings shows \
            how far it is, and lets you skip this backup if you need the Mac's full speed now.",
        settings: Some(SettingsPane::TimeMachine),
    },
    BackgroundJob {
        name: "Software Update",
        programs: &["softwareupdated"],
        title: "macOS is preparing a software update",
        explanation: "macOS is downloading or preparing a software update. Software Update \
            settings shows what it is working on.",
        settings: Some(SettingsPane::SoftwareUpdate),
    },
    BackgroundJob {
        name: "Photo analysis",
        programs: &["photoanalysisd", "mediaanalysisd"],
        title: "macOS is analyzing photos and videos",
        explanation: "macOS is looking through your photos and videos for faces, objects and \
            text, so that you can search for them. It works mostly while the Mac is plugged in \
            and you are not using it much, and it stops once it has seen every photo.",
        settings: None,
    },
];

/// What every background-job Finding says about its slowness.
const TEMPORARY: &str = "This is a normal job of macOS, and the slowness is temporary: the Mac \
    gets back to its usual speed by itself once the job is done, so there is no need to quit \
    it.";

/// Whether `path` is on the sealed system volume, where only macOS installs
/// programs. `/usr/local` and `/System/Volumes/Data` look like system folders
/// but are on the writable data volume, so they do not count.
fn on_system_volume(path: &str) -> bool {
    (path.starts_with("/System/") || path.starts_with("/usr/"))
        && !path.starts_with("/usr/local/")
        && !path.starts_with("/System/Volumes/Data/")
}

/// Which of [`BACKGROUND_JOBS`] `process` belongs to, by its program's full
/// path: one of the job's file names, on the system volume. Never by name
/// alone, because any program can take that name.
fn background_job(process: &Process) -> Option<usize> {
    let path = process.path.available()?;
    if !on_system_volume(path) {
        return None;
    }
    let program = path.rsplit('/').next()?;
    BACKGROUND_JOBS
        .iter()
        .position(|job| job.programs.contains(&program))
}

/// How much CPU and disk a background job used, all its Processes together.
/// A Process whose use is unavailable adds nothing.
#[derive(Debug, Clone, Copy, Default)]
struct JobUse {
    cpu: f64,
    disk: f64,
}

impl JobUse {
    fn busy(self) -> bool {
        self.cpu >= JOB_BUSY_CPU || self.disk >= JOB_BUSY_DISK
    }
}

/// What each of [`BACKGROUND_JOBS`] used among `processes`. It runs on every
/// Sample, so it reads the path only of Processes that used the CPU or the
/// disk: most rest.
fn job_use(processes: &[Process]) -> [JobUse; BACKGROUND_JOBS.len()] {
    let mut uses = [JobUse::default(); BACKGROUND_JOBS.len()];
    for process in processes {
        let cpu = process.cpu_percent.available().copied().unwrap_or(0.0);
        let disk = disk_rate(process).unwrap_or(0.0);
        if cpu <= 0.0 && disk <= 0.0 {
            continue;
        }
        if let Some(job) = background_job(process) {
            uses[job].cpu += cpu;
            uses[job].disk += disk;
        }
    }
    uses
}

/// The background-job check: a background job of macOS keeps busy (yellow).
/// One Finding for each busy job.
fn background_job_check(moments: &VecDeque<Moment>, processes: &[Process]) -> Vec<Finding> {
    let Some(newest) = moments.back() else {
        return Vec::new();
    };
    BACKGROUND_JOBS
        .iter()
        .zip(job_use(processes))
        .enumerate()
        .filter_map(|(index, (job, used))| {
            let since = slow_since(moments, |_, moment| moment.busy_jobs & (1 << index) != 0)?;
            let mut evidence = vec![Evidence {
                label: format!("{}'s CPU use", job.name),
                value: Resource::Cpu.metric().format(&Value::Available(used.cpu)),
            }];
            if used.disk > 0.0 {
                evidence.push(Evidence {
                    label: format!("{}'s disk use", job.name),
                    value: Unit::FileSizePerSecond.format(used.disk),
                });
            }
            evidence.push(Evidence {
                label: String::from(TOTAL_CPU.name),
                value: reading(&TOTAL_CPU, &newest.cpu_load),
            });
            Some(Finding {
                check: Check::BackgroundJob,
                level: Level::Yellow,
                title: String::from(job.title),
                app_bundle: None,
                explanation: format!("{} {TEMPORARY}", job.explanation),
                since,
                evidence,
                top_users: Vec::new(),
                // `job_use` counts only Processes that used the CPU or the
                // disk, and those were read at this Sample.
                idle_note: None,
                chart: chart(&TOTAL_CPU, moments, |moment| moment.cpu_load.clone()),
                next_step: job.settings.map(NextStep::OpenSettings),
            })
        })
        .collect()
}
