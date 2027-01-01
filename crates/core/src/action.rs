//! Process Actions: the rules that decide whether one runs at once, needs the
//! user's confirmation, needs the Helper or is blocked, and the result the
//! user reads after it runs.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::app::user_list;
use crate::{App, Process, Subject, Timestamp, Unavailable, Value};

/// How long ChiBeChi waits for a Process to end after Quit before it reports
/// that the Process refused. Measured with Sample timestamps.
pub const QUIT_WAIT: Duration = Duration::from_secs(5);

/// An operation that changes whether a Process runs.
///
/// The app sends it to the Helper as it is, so the Helper can only ever run
/// one of these five.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessAction {
    Quit,
    ForceKill,
    Suspend,
    Resume,
    SendSignal(Signal),
}

impl ProcessAction {
    /// The name the user reads, such as "Force Kill".
    pub fn name(self) -> &'static str {
        match self {
            ProcessAction::Quit => "Quit",
            ProcessAction::ForceKill => "Force Kill",
            ProcessAction::Suspend => "Suspend",
            ProcessAction::Resume => "Resume",
            ProcessAction::SendSignal(_) => "Send Signal",
        }
    }

    /// One plain-words sentence about the action, shown when the user hovers
    /// it.
    pub fn summary(self) -> &'static str {
        match self {
            ProcessAction::Quit => {
                "Asks the Process to stop, so it can save its work and clean up, but it may refuse."
            }
            ProcessAction::ForceKill => {
                "Stops the Process at once, with no save and no cleanup, and it cannot refuse."
            }
            ProcessAction::Suspend => {
                "Freezes the Process in place without ending it, until you Resume it."
            }
            ProcessAction::Resume => "Unfreezes a Suspended Process, so it runs again.",
            ProcessAction::SendSignal(_) => "Sends the Unix signal you pick, for experts.",
        }
    }

    /// The Unix signal the action sends.
    pub fn signal(self) -> Signal {
        match self {
            ProcessAction::Quit => Signal::SIGTERM,
            ProcessAction::ForceKill => Signal::SIGKILL,
            ProcessAction::Suspend => Signal::SIGSTOP,
            ProcessAction::Resume => Signal::SIGCONT,
            ProcessAction::SendSignal(signal) => signal,
        }
    }
}

/// A Unix signal: a message to a Process, such as "end" or "freeze". Each
/// variant is named as in C, so experts recognize it.
#[allow(clippy::upper_case_acronyms)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Signal {
    SIGHUP,
    SIGINT,
    SIGQUIT,
    SIGILL,
    SIGTRAP,
    SIGABRT,
    SIGEMT,
    SIGFPE,
    SIGKILL,
    SIGBUS,
    SIGSEGV,
    SIGSYS,
    SIGPIPE,
    SIGALRM,
    SIGTERM,
    SIGURG,
    SIGSTOP,
    SIGTSTP,
    SIGCONT,
    SIGCHLD,
    SIGTTIN,
    SIGTTOU,
    SIGIO,
    SIGXCPU,
    SIGXFSZ,
    SIGVTALRM,
    SIGPROF,
    SIGWINCH,
    SIGINFO,
    SIGUSR1,
    SIGUSR2,
}

impl Signal {
    /// Every signal macOS has, in the order of their numbers (SIGHUP is 1).
    pub const ALL: [Signal; 31] = [
        Signal::SIGHUP,
        Signal::SIGINT,
        Signal::SIGQUIT,
        Signal::SIGILL,
        Signal::SIGTRAP,
        Signal::SIGABRT,
        Signal::SIGEMT,
        Signal::SIGFPE,
        Signal::SIGKILL,
        Signal::SIGBUS,
        Signal::SIGSEGV,
        Signal::SIGSYS,
        Signal::SIGPIPE,
        Signal::SIGALRM,
        Signal::SIGTERM,
        Signal::SIGURG,
        Signal::SIGSTOP,
        Signal::SIGTSTP,
        Signal::SIGCONT,
        Signal::SIGCHLD,
        Signal::SIGTTIN,
        Signal::SIGTTOU,
        Signal::SIGIO,
        Signal::SIGXCPU,
        Signal::SIGXFSZ,
        Signal::SIGVTALRM,
        Signal::SIGPROF,
        Signal::SIGWINCH,
        Signal::SIGINFO,
        Signal::SIGUSR1,
        Signal::SIGUSR2,
    ];

    /// The signal's name, such as "SIGTERM".
    pub fn name(self) -> &'static str {
        self.info().0
    }

    /// What most Processes do when they get the signal, in plain words.
    pub fn summary(self) -> &'static str {
        self.info().1
    }

    fn info(self) -> (&'static str, &'static str) {
        const CRASH: &str = "The Process ends as if it crashed.";
        match self {
            Signal::SIGHUP => (
                "SIGHUP",
                "Hang up. Many background Processes reload their settings, others end.",
            ),
            Signal::SIGINT => ("SIGINT", "Interrupt, like Control-C in Terminal."),
            Signal::SIGQUIT => (
                "SIGQUIT",
                "Quit from Terminal (Control-\\). The Process ends.",
            ),
            Signal::SIGILL => ("SIGILL", CRASH),
            Signal::SIGTRAP => ("SIGTRAP", CRASH),
            Signal::SIGABRT => ("SIGABRT", CRASH),
            Signal::SIGEMT => ("SIGEMT", CRASH),
            Signal::SIGFPE => ("SIGFPE", CRASH),
            Signal::SIGKILL => (
                "SIGKILL",
                "Force Kill: ends the Process at once, with no save and no cleanup.",
            ),
            Signal::SIGBUS => ("SIGBUS", CRASH),
            Signal::SIGSEGV => ("SIGSEGV", CRASH),
            Signal::SIGSYS => ("SIGSYS", CRASH),
            Signal::SIGPIPE => ("SIGPIPE", "Broken pipe. Most Processes end."),
            Signal::SIGALRM => ("SIGALRM", "Alarm clock. Most Processes end."),
            Signal::SIGTERM => (
                "SIGTERM",
                "Quit: asks the Process to end, so it can save its work and clean up.",
            ),
            Signal::SIGURG => ("SIGURG", "Urgent network data. Most Processes ignore it."),
            Signal::SIGSTOP => (
                "SIGSTOP",
                "Suspend: freezes the Process in place. It cannot refuse.",
            ),
            Signal::SIGTSTP => (
                "SIGTSTP",
                "Freeze from Terminal (Control-Z). The Process may refuse.",
            ),
            Signal::SIGCONT => ("SIGCONT", "Resume: unfreezes a Suspended Process."),
            Signal::SIGCHLD => (
                "SIGCHLD",
                "A child Process changed. Most Processes ignore it.",
            ),
            Signal::SIGTTIN => (
                "SIGTTIN",
                "Background read from Terminal. The Process freezes.",
            ),
            Signal::SIGTTOU => (
                "SIGTTOU",
                "Background write to Terminal. The Process freezes.",
            ),
            Signal::SIGIO => (
                "SIGIO",
                "Input or output is ready. Most Processes ignore it.",
            ),
            Signal::SIGXCPU => ("SIGXCPU", "CPU time limit reached. The Process ends."),
            Signal::SIGXFSZ => ("SIGXFSZ", "File size limit reached. The Process ends."),
            Signal::SIGVTALRM => ("SIGVTALRM", "Virtual timer alarm. Most Processes end."),
            Signal::SIGPROF => ("SIGPROF", "Profiling timer alarm. Most Processes end."),
            Signal::SIGWINCH => (
                "SIGWINCH",
                "The Terminal window changed size. Most Processes ignore it.",
            ),
            Signal::SIGINFO => (
                "SIGINFO",
                "Status request, like Control-T in Terminal. Some Processes show their progress.",
            ),
            Signal::SIGUSR1 => (
                "SIGUSR1",
                "User signal 1. Its meaning depends on the Process; many end.",
            ),
            Signal::SIGUSR2 => (
                "SIGUSR2",
                "User signal 2. Its meaning depends on the Process; many end.",
            ),
        }
    }
}

/// Exactly one Process, as a Process Action names it: its PID and its PID
/// version. A PID alone could name a later Process that got the same PID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActionTarget {
    pub pid: u32,
    pub pid_version: u32,
}

impl ActionTarget {
    /// The target for `process`, or `None` when its Sample has no PID
    /// version, so ChiBeChi cannot name exactly that Process.
    pub(crate) fn of(process: &Process) -> Option<Self> {
        process.pid_version.available().map(|&pid_version| Self {
            pid: process.pid,
            pid_version,
        })
    }
}

impl Process {
    /// Whether `other`, maybe from another Sample, is this very Process: it
    /// has the same PID and the same PID version. Without a PID version
    /// ChiBeChi cannot be sure, so the answer is no.
    pub fn is_same_process(&self, other: &Process) -> bool {
        ActionTarget::of(self).is_some_and(|target| ActionTarget::of(other) == Some(target))
    }

    /// Whether this is a Protected Process. When the Sample does not say,
    /// the answer is no, so nothing goes through the Helper: macOS itself
    /// refuses an action on another user's Process.
    pub fn is_protected(&self) -> bool {
        self.protected == Value::Available(true)
    }

    /// Whether macOS hid this Process's usage and no Helper read it. The
    /// Platform asks the Helper for the usage of every Protected Process on
    /// each Sample, so for a Protected Process this means that ChiBeChi runs
    /// in Limited Mode: no Helper answers to act on it either.
    pub(crate) fn needs_helper(&self) -> bool {
        self.memory_bytes == Value::Unavailable(Unavailable::NeedsHelper)
    }
}

/// Whether the Process with PID `pid` is a Critical Process: `kernel_task`
/// (PID 0) or `launchd` (PID 1). macOS never gives their PIDs to another
/// Process, so the PID alone tells. The Helper checks it too.
pub fn is_critical_pid(pid: u32) -> bool {
    pid <= 1
}

/// What happens when the user asks for a Process Action, before it runs.
#[derive(Debug, Clone, PartialEq)]
pub enum ActionCheck {
    /// It runs as soon as the user clicks it.
    RunsNow(ActionRequest),
    /// It runs only after the user confirms it.
    NeedsConfirmation(Confirmation),
    /// It is for Protected Processes, and ChiBeChi runs in Limited Mode, so
    /// it does not run: the reason is given in plain words, and the user can
    /// install the Helper.
    NeedsHelper(String),
    /// It never runs, for the reason given in plain words.
    Blocked(String),
}

/// A Process Action that the rules allow, ready to run on the user's click.
/// Only [`check_action`], [`check_app_action`] and [`Confirmation::confirm`]
/// make one, so no action can skip its confirmation or a block.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionRequest {
    subject: Subject,
    action: ProcessAction,
    /// Whether the user confirmed acting on its Protected Processes, which
    /// then go through the Helper. Without it they get nothing.
    through_helper: bool,
}

impl ActionRequest {
    /// The Process or App to act on, as the user saw it.
    pub fn subject(&self) -> &Subject {
        &self.subject
    }

    pub fn action(&self) -> ProcessAction {
        self.action
    }

    /// Whether its Protected Processes go through the Helper, as the user
    /// confirmed.
    pub(crate) fn through_helper(&self) -> bool {
        self.through_helper
    }
}

/// A Process Action that waits for the user to confirm it.
#[derive(Debug, Clone, PartialEq)]
pub struct Confirmation {
    request: ActionRequest,
}

impl Confirmation {
    /// The question to ask, such as "Force Kill cargo (PID 4096)?".
    pub fn question(&self) -> String {
        let who = who(&self.request.subject);
        match self.request.action {
            ProcessAction::SendSignal(signal) => format!("Send {} to {who}?", signal.name()),
            action => format!("{} {who}?", action.name()),
        }
    }

    /// What happens if the user confirms, in plain words: a Force Kill loses
    /// unsaved work, and a Protected Process belongs to another user.
    pub fn detail(&self) -> String {
        let mut detail = Vec::new();
        if self.request.action.signal() == Signal::SIGKILL {
            detail.push(String::from(
                "It stops at once, with no save and no cleanup. Any work it has not saved is lost.",
            ));
        }
        if self.request.through_helper {
            detail.push(protected_detail(&self.request.subject, self.request.action));
        }
        detail.join(" ")
    }

    /// The action to confirm.
    pub fn action(&self) -> ProcessAction {
        self.request.action
    }

    /// The request to run, once the user has clicked to confirm.
    pub fn confirm(self) -> ActionRequest {
        self.request
    }
}

/// Whether `action` on `process` runs at once, needs the user's confirmation
/// first, needs the Helper, or is blocked. Nothing runs until the request
/// goes to [`Monitor::run_action`](crate::Monitor::run_action).
///
/// Every Process Action on a Critical Process is blocked. Force Kill, and
/// Send Signal with SIGKILL, need confirmation, because the Process loses any
/// work it has not saved. So does any action on a Protected Process, which
/// then runs through the Helper. In Limited Mode, when no Helper read the
/// Protected Process, the action needs the Helper and does not run.
pub fn check_action(process: &Process, action: ProcessAction) -> ActionCheck {
    check(Subject::Process(process.clone()), action)
}

/// Whether `action` on every Process of `app` runs at once, needs the user's
/// confirmation first, needs the Helper, or is blocked, by the same rules as
/// [`check_action`]. One confirmation covers every Process of the App, and
/// names each Protected Process it reaches.
///
/// Quit asks the App to quit the way Cmd-Q does, so it is blocked when
/// ChiBeChi cannot tell which of its Processes is the App itself. Every other
/// action goes to each of its Processes. In Limited Mode it goes to the
/// user's own Processes of the App, and needs the Helper only when the App
/// has none.
pub fn check_app_action(app: &App, action: ProcessAction) -> ActionCheck {
    check(Subject::App(app.clone()), action)
}

fn check(subject: Subject, action: ProcessAction) -> ActionCheck {
    if let Some(critical) = subject
        .processes()
        .iter()
        .find(|process| is_critical(process))
    {
        let who = match &subject {
            Subject::App(app) => format!("{} has a Critical Process, {}.", app.name, critical.name),
            Subject::Process(_) => format!("{} is a Critical Process.", critical.name),
        };
        return ActionCheck::Blocked(format!(
            "{who} Any Process Action on it could crash the Mac, so ChiBeChi blocks them all."
        ));
    }
    if let Subject::App(app) = &subject
        && action == ProcessAction::Quit
        && app.main_processes().next().is_none()
    {
        return ActionCheck::Blocked(format!(
            "ChiBeChi cannot tell which Process of {0} is the App itself, so it cannot ask {0} \
             to quit the way Cmd-Q does. Quit its Processes one by one instead.",
            app.name
        ));
    }
    let targets = targets(&subject, action);
    let protected = protected(&targets);
    let limited_mode = protected.iter().any(|process| process.needs_helper());
    if limited_mode && protected.len() == targets.len() {
        return ActionCheck::NeedsHelper(needs_helper_reason(&subject, &protected));
    }
    // In Limited Mode the user's own Processes of an App still get the
    // action, and its Protected Processes get nothing.
    let through_helper = !protected.is_empty() && !limited_mode;
    let request = ActionRequest {
        subject,
        action,
        through_helper,
    };
    if through_helper || action.signal() == Signal::SIGKILL {
        ActionCheck::NeedsConfirmation(Confirmation { request })
    } else {
        ActionCheck::RunsNow(request)
    }
}

pub(crate) fn is_critical(process: &Process) -> bool {
    is_critical_pid(process.pid)
}

/// The Protected Processes among `targets`.
fn protected<'a>(targets: &[&'a Process]) -> Vec<&'a Process> {
    targets
        .iter()
        .copied()
        .filter(|process| process.is_protected())
        .collect()
}

/// That `subject` runs as the users of its Protected Processes `protected`,
/// not as the user of ChiBeChi.
fn runs_as(subject: &Subject, protected: &[&Process]) -> String {
    let users = user_list(protected.iter().copied());
    match subject {
        Subject::App(app) => format!(
            "{} runs as {users}, not as you, so its Processes are Protected Processes.",
            app.name
        ),
        Subject::Process(_) => format!(
            "{} runs as {users}, not as you, so it is a Protected Process.",
            who(subject)
        ),
    }
}

/// Why an action on the Protected Processes `protected` of `subject` does
/// not run in Limited Mode.
fn needs_helper_reason(subject: &Subject, protected: &[&Process]) -> String {
    let them = match subject {
        Subject::App(_) => "them",
        Subject::Process(_) => "it",
    };
    format!(
        "{} macOS lets ChiBeChi act on {them} only through the Helper, which is not installed \
         or not running (Limited Mode).",
        runs_as(subject, protected)
    )
}

/// Which Protected Processes `action` on `subject` reaches, and why that
/// needs care, for its confirmation.
fn protected_detail(subject: &Subject, action: ProcessAction) -> String {
    let protected = protected(&targets(subject, action));
    let who = match subject {
        Subject::App(_) => {
            let names: Vec<String> = protected
                .iter()
                .map(|process| format!("{} ({}, PID {})", process.name, process.user, process.pid))
                .collect();
            let names = names.join(", ");
            match protected.len() {
                1 => {
                    format!("It reaches 1 Protected Process, which runs as another user: {names}.")
                }
                count => format!(
                    "It reaches {count} Protected Processes, which run as other users: {names}."
                ),
            }
        }
        Subject::Process(_) => runs_as(subject, &protected),
    };
    let them = if protected.len() == 1 { "it" } else { "them" };
    format!(
        "{who} Acting on {them} can break macOS or another user's work. ChiBeChi asks the Helper \
         to do it, with admin rights."
    )
}

/// The result of a Process Action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionResult {
    /// The action took effect.
    Done,
    /// ChiBeChi asked the Process or App to quit and is waiting for it to
    /// end.
    Waiting,
    /// The Process or App is still running [`QUIT_WAIT`] after Quit.
    Refused,
    /// Nothing was sent, for this reason.
    Failed(ActionError),
    /// The action reached some Processes of an App, but not `failed` of
    /// them, for the reason `error` (the first one).
    PartlyDone { failed: usize, error: ActionError },
}

impl ActionResult {
    /// The result in a word or two, such as "Done".
    pub fn name(&self) -> &'static str {
        match self {
            ActionResult::Done => "Done",
            ActionResult::Waiting => "Waiting",
            ActionResult::Refused => "Refused",
            ActionResult::Failed(_) => "Failed",
            ActionResult::PartlyDone { .. } => "Partly done",
        }
    }

    /// The result of `action`, from what the Platform answered for each
    /// Process it went to. A Process of an App that has ended since the
    /// Sample is no failure: it is gone, so the action no longer concerns it.
    pub(crate) fn of(action: ProcessAction, outcomes: &[Result<(), ActionError>]) -> Self {
        let reached = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
        let mut failures = outcomes
            .iter()
            .filter_map(|outcome| outcome.clone().err())
            .filter(|error| *error != ActionError::Ended);
        match (reached, failures.next()) {
            (0, None) => ActionResult::Failed(ActionError::Ended),
            (0, Some(error)) => ActionResult::Failed(error),
            (_, None) if action == ProcessAction::Quit => ActionResult::Waiting,
            (_, None) => ActionResult::Done,
            (_, Some(error)) => ActionResult::PartlyDone {
                failed: 1 + failures.count(),
                error,
            },
        }
    }
}

/// Why a Process Action was not sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionError {
    /// The Process is no longer running. Its PID may belong to another
    /// Process by now, which ChiBeChi leaves alone.
    Ended,
    /// The Sample has no PID version for the Process, so ChiBeChi cannot be
    /// sure that its PID still names it.
    Unidentified,
    /// macOS lets ChiBeChi act only on the user's own Processes without the
    /// Helper, and no Helper answers.
    NeedsHelper,
    /// macOS refused or failed the call.
    MacOsError(String),
    /// The Helper answered, but refused or failed the action.
    Helper(String),
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActionError::Ended => f.write_str("it is no longer running"),
            ActionError::Unidentified => {
                f.write_str("ChiBeChi cannot tell it apart from a later Process with the same PID")
            }
            ActionError::NeedsHelper => f.write_str(
                "macOS lets ChiBeChi act only on your own Processes, so this one needs the Helper",
            ),
            ActionError::MacOsError(error) => write!(f, "macOS gave an error ({error})"),
            ActionError::Helper(error) => write!(f, "the Helper gave an error ({error})"),
        }
    }
}

impl std::error::Error for ActionError {}

/// The newest Process Action the user ran, and its result.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionReport {
    pub action: ProcessAction,
    /// The Process or App as the user saw it when they acted.
    pub subject: Subject,
    pub result: ActionResult,
    /// The newest Sample's timestamp when ChiBeChi sent the action.
    sent_at: Option<Timestamp>,
}

impl ActionReport {
    pub(crate) fn new(
        request: ActionRequest,
        result: ActionResult,
        sent_at: Option<Timestamp>,
    ) -> Self {
        Self {
            action: request.action,
            subject: request.subject,
            result,
            sent_at,
        }
    }

    /// The result as the user reads it, such as "Suspended cargo (PID 4096).
    /// Resume it to let it run again."
    pub fn text(&self) -> String {
        let who = who(&self.subject);
        match (&self.result, self.action) {
            (ActionResult::PartlyDone { failed, error }, action) => {
                let what = match action {
                    ProcessAction::SendSignal(signal) => format!("send {} to", signal.name()),
                    action => action.name().to_owned(),
                };
                format!(
                    "Could not {what} {failed} of the {} Processes of {}: {error}. It reached \
                     the others.",
                    targets(&self.subject, action).len(),
                    subject_name(&self.subject),
                )
            }
            (ActionResult::Failed(error), ProcessAction::SendSignal(signal)) => format!(
                "Could not send {} to {who}: {error}. Nothing was sent.",
                signal.name()
            ),
            (ActionResult::Failed(error), action) => format!(
                "Could not {} {who}: {error}. Nothing was sent.",
                action.name()
            ),
            (ActionResult::Waiting, _) => format!("Asked {who} to quit. Waiting for it to end."),
            (ActionResult::Refused, _) => format!(
                "{who} has not quit. It may still be saving its work, be Suspended, or refuse \
                 to quit. Force Kill stops it at once, without saving."
            ),
            (ActionResult::Done, ProcessAction::Quit) => format!("{who} quit."),
            (ActionResult::Done, ProcessAction::ForceKill) => format!("Force Killed {who}."),
            (ActionResult::Done, ProcessAction::Suspend) => {
                format!("Suspended {who}. Resume it to let it run again.")
            }
            (ActionResult::Done, ProcessAction::Resume) => format!("Resumed {who}."),
            (ActionResult::Done, ProcessAction::SendSignal(signal)) => {
                format!("Sent {} to {who}.", signal.name())
            }
        }
    }

    /// Takes the time of the Sample that was read while ChiBeChi sent the
    /// action, which counts as the newest one before it.
    pub(crate) fn sent_after(&mut self, sample: Timestamp) {
        self.sent_at = Some(sample);
    }

    /// Follows a Quit with the Processes of a newer Sample taken at `now`: it
    /// is done once every Process it asked is gone, and refused while one
    /// still runs [`QUIT_WAIT`] after ChiBeChi sent it.
    pub(crate) fn follow(&mut self, processes: &[Process], now: Timestamp) {
        if !matches!(self.result, ActionResult::Waiting | ActionResult::Refused) {
            return;
        }
        let running = targets(&self.subject, self.action)
            .into_iter()
            .any(|asked| {
                processes
                    .iter()
                    .any(|process| process.is_same_process(asked))
            });
        if !running {
            self.result = ActionResult::Done;
        } else if self
            .sent_at
            .is_some_and(|sent_at| now.duration_since(sent_at) >= QUIT_WAIT)
        {
            self.result = ActionResult::Refused;
        }
    }
}

/// The Processes that `action` on `subject` goes to: the one Process, or
/// every Process of the App. Quit on an App goes only to the App itself,
/// which asks its helpers to end, as Cmd-Q does.
pub(crate) fn targets(subject: &Subject, action: ProcessAction) -> Vec<&Process> {
    match subject {
        Subject::App(app) if action == ProcessAction::Quit => app.main_processes().collect(),
        subject => subject.processes().iter().collect(),
    }
}

/// How a message names a Process or App: "cargo (PID 4096)", or "Safari (3
/// Processes)".
fn who(subject: &Subject) -> String {
    match subject {
        Subject::App(app) => match app.processes.len() {
            1 => format!("{} (1 Process)", app.name),
            count => format!("{} ({count} Processes)", app.name),
        },
        Subject::Process(process) => format!("{} (PID {})", process.name, process.pid),
    }
}

/// The name of a Process or App, such as "cargo" or "Safari".
fn subject_name(subject: &Subject) -> &str {
    match subject {
        Subject::App(app) => &app.name,
        Subject::Process(process) => &process.name,
    }
}
