//! Diagnosis: ChiBeChi's answer to "why is this Mac slow?". Fixed rules look
//! at the last [`DIAGNOSIS_SPAN`] of Samples, fully offline, and give ranked
//! Findings. Each Finding has its evidence, a plain-words explanation, the
//! moment the slowness started and a suggested next step.
//!
//! ChiBeChi only suggests. A next step is a Process Action that goes through
//! [`check_action`](crate::check_action) or
//! [`check_app_action`](crate::check_app_action) like any other, so it runs
//! only when the user clicks it, after the usual confirmation.
//!
//! The Monitor keeps a few numbers of each Sample for 10 minutes, not its
//! Processes, so a Sample costs almost nothing. The checks run only when a
//! page asks for the Diagnosis.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use crate::app::{app_bundle, app_bundles, app_name};
use crate::{
    ActionTarget, App, Level, MemoryMetric, Metric, Monitor, Platform, Point, Process,
    ProcessAction, Resource, Sample, Subject, TOTAL_CPU, Timestamp, Unit, Value,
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

/// A fixed rule that looks for one cause of slowness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Check {
    /// The CPU is at its limit, or one App or Process uses most of it.
    Cpu,
    /// Memory pressure is yellow or red, or swap keeps growing.
    Memory,
}

impl Check {
    /// Every check, in the order the Diagnosis page names them.
    pub const ALL: [Check; 2] = [Check::Cpu, Check::Memory];

    pub fn name(self) -> &'static str {
        match self {
            Check::Cpu => "CPU",
            Check::Memory => "Memory",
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
    /// Why it makes the Mac slow and what to do, in plain words.
    pub explanation: String,
    /// When the slowness started: the first Sample of the last 10 minutes
    /// since which the cause has lasted.
    pub since: Timestamp,
    /// The numbers behind it, as the user reads them.
    pub evidence: Vec<Evidence>,
    /// The Apps and Processes that use the most of the resource behind it,
    /// largest first.
    pub top_users: Vec<Evidence>,
    /// A chart of the metric behind it over the last 10 minutes.
    pub chart: Chart,
    /// What the user can do about it, or `None` when ChiBeChi cannot tell
    /// which App or Process to act on.
    pub next_step: Option<NextStep>,
}

/// One number behind a Finding, as the user reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    /// What the number is, such as "Total CPU load" or an App's name.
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
pub enum NextStep {
    /// A Process Action on an App or Process. The page checks it with
    /// [`check_action`](crate::check_action) or
    /// [`check_app_action`](crate::check_app_action), so it is blocked,
    /// confirmed and run like the same action anywhere else.
    ProcessAction {
        subject: Subject,
        action: ProcessAction,
    },
}

impl NextStep {
    /// What its button says, such as "Quit Google Chrome".
    pub fn label(&self) -> String {
        match self {
            NextStep::ProcessAction { subject, action } => {
                let name = match subject {
                    Subject::App(app) => &app.name,
                    Subject::Process(process) => &process.name,
                };
                format!("{} {name}", action.name())
            }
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
        let mut findings: Vec<Finding> = [
            cpu_check(recent, processes),
            memory_check(recent, processes),
        ]
        .into_iter()
        .flatten()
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

fn rank(level: Level) -> u8 {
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
        self.moments.push_back(Moment {
            timestamp: now,
            cpu_load: sample.cpu.total_load_percent.clone(),
            pressure: MemoryMetric::Pressure.value(&sample.memory),
            swap_used: sample.memory.swap_used_bytes.clone(),
            cpu_hog: sample.processes.available().and_then(|p| cpu_hog(p)),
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
    // The Processes that macOS holds responsible for the counted ones, which
    // tell their App.
    let mut responsible: Vec<u32> = counted
        .iter()
        .filter_map(|process| process.responsible_pid.available().copied())
        .collect();
    responsible.sort_unstable();
    responsible.dedup();
    let by_pid: HashMap<u32, &Process> = processes
        .iter()
        .filter(|process| responsible.binary_search(&process.pid).is_ok())
        .map(|process| (process.pid, process))
        .collect();
    let top = users(
        counted
            .into_iter()
            .map(|process| (process, app_bundle(process, &by_pid))),
        Resource::Cpu,
    )
    .into_iter()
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

/// An App or a Process outside any App in one Sample, and how much of a
/// resource it uses: an App counts all its Processes together.
struct User<'a> {
    who: UserRef<'a>,
    amount: f64,
}

enum UserRef<'a> {
    /// The App's bundle path.
    App(&'a str),
    Process(&'a Process),
}

impl UserRef<'_> {
    /// Who this is, or `None` for a Process whose Sample has no PID version:
    /// its PID alone could name a later Process that got the same PID.
    fn key(&self) -> Option<Who> {
        match self {
            UserRef::App(bundle_path) => Some(Who::App((*bundle_path).to_owned())),
            UserRef::Process(process) => ActionTarget::of(process).map(Who::Process),
        }
    }

    fn name(&self) -> &str {
        match self {
            UserRef::App(bundle_path) => app_name(bundle_path),
            UserRef::Process(process) => &process.name,
        }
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
fn users<'a>(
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

/// The [`TOP_USERS`] first of `ranked` as evidence, such as "Google Chrome:
/// 2.4 GB".
fn top_users_evidence(ranked: &[User], resource: Resource) -> Vec<Evidence> {
    ranked
        .iter()
        .take(TOP_USERS)
        .map(|user| Evidence {
            label: user.who.name().to_owned(),
            value: resource.metric().format(&Value::Available(user.amount)),
        })
        .collect()
}

/// Quit `user`, as the suggested next step.
fn quit(user: &User, processes: &[Process], bundles: &[Option<&str>]) -> NextStep {
    NextStep::ProcessAction {
        subject: user.who.subject(processes, bundles),
        action: ProcessAction::Quit,
    }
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
            // The App or Process that used most of the CPU last, if that was
            // within a dip of now.
            let hog = moments
                .iter()
                .rev()
                .take_while(|moment| newest.timestamp.duration_since(moment.timestamp) <= DIP)
                .find_map(|moment| moment.cpu_hog.as_ref())?;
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

    let (level, title, explanation, evidence) = match (hog, named) {
        (Some(_), Some(named)) => {
            let name = named.who.name();
            (
                Level::Yellow,
                format!("{name} uses most of the CPU"),
                format!(
                    "{name} keeps at least one core of the processor busy, and uses more of \
                     the CPU than everything else together. That is normal while it does \
                     heavy work you asked for, such as exporting a video. If it should be \
                     resting, it may be stuck: quit it, and open it again if you need it."
                ),
                [share, total_load],
            )
        }
        (_, busiest) => {
            let next = match busiest {
                Some(busiest) => format!(
                    "{} uses the most CPU now. If you do not need it at the moment, quit it.",
                    busiest.who.name()
                ),
                None => String::from("The Processes page shows which Processes use the most CPU."),
            };
            (
                Level::Red,
                String::from("The CPU is at its limit"),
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
        explanation,
        since,
        evidence: evidence.into_iter().flatten().collect(),
        top_users: top_users_evidence(&ranked, Resource::Cpu),
        chart: chart(&TOTAL_CPU, moments, |moment| moment.cpu_load.clone()),
        next_step: named.map(|user| quit(user, processes, &bundles)),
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
    }
    Some(Finding {
        check: Check::Memory,
        level,
        title: String::from(title),
        explanation,
        since,
        evidence,
        top_users: top_users_evidence(&ranked, Resource::Memory),
        chart,
        next_step: ranked
            .first()
            .map(|biggest| quit(biggest, processes, &bundles)),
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
