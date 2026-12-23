//! Process Actions: the rules that decide whether one runs at once, needs the
//! user's confirmation or is blocked, and the result the user reads after it
//! runs.

use std::fmt;
use std::time::Duration;

use crate::{Process, Timestamp};

/// How long ChiBeChi waits for a Process to end after Quit before it reports
/// that the Process refused. Measured with Sample timestamps.
pub const QUIT_WAIT: Duration = Duration::from_secs(5);

/// An operation that changes whether a Process runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
}

/// What happens when the user asks for a Process Action, before it runs.
#[derive(Debug, Clone, PartialEq)]
pub enum ActionCheck {
    /// It runs as soon as the user clicks it.
    RunsNow(ActionRequest),
    /// It runs only after the user confirms it.
    NeedsConfirmation(Confirmation),
    /// It never runs, for the reason given in plain words.
    Blocked(String),
}

/// A Process Action that the rules allow, ready to run on the user's click.
/// Only [`check_action`] and [`Confirmation::confirm`] make one, so no action
/// can skip its confirmation or a block.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionRequest {
    process: Process,
    action: ProcessAction,
}

impl ActionRequest {
    /// The Process to act on, as the user saw it.
    pub fn process(&self) -> &Process {
        &self.process
    }

    pub fn action(&self) -> ProcessAction {
        self.action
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
        let who = who(&self.request.process);
        match self.request.action {
            ProcessAction::SendSignal(signal) => format!("Send {} to {who}?", signal.name()),
            action => format!("{} {who}?", action.name()),
        }
    }

    /// What happens if the user confirms, in plain words.
    pub fn detail(&self) -> &'static str {
        "It stops at once, with no save and no cleanup. Any work it has not saved is lost."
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
/// first, or is blocked. Nothing runs until the request goes to
/// [`Monitor::run_action`](crate::Monitor::run_action).
///
/// Every Process Action on a Critical Process is blocked. Force Kill, and
/// Send Signal with SIGKILL, need confirmation, because the Process loses any
/// work it has not saved.
pub fn check_action(process: &Process, action: ProcessAction) -> ActionCheck {
    if is_critical(process) {
        return ActionCheck::Blocked(format!(
            "{} is a Critical Process. Any Process Action on it could crash the Mac, so \
             ChiBeChi blocks them all.",
            process.name
        ));
    }
    let request = ActionRequest {
        process: process.clone(),
        action,
    };
    if action.signal() == Signal::SIGKILL {
        ActionCheck::NeedsConfirmation(Confirmation { request })
    } else {
        ActionCheck::RunsNow(request)
    }
}

/// `kernel_task` (PID 0) and `launchd` (PID 1). macOS never gives their
/// PIDs to another Process.
fn is_critical(process: &Process) -> bool {
    process.pid <= 1
}

/// The result of a Process Action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionResult {
    /// The action took effect.
    Done,
    /// ChiBeChi asked the Process to quit and is waiting for it to end.
    Waiting,
    /// The Process is still running [`QUIT_WAIT`] after Quit.
    Refused,
    /// Nothing was sent, for this reason.
    Failed(ActionError),
}

impl ActionResult {
    /// The result in one word, such as "Done".
    pub fn name(&self) -> &'static str {
        match self {
            ActionResult::Done => "Done",
            ActionResult::Waiting => "Waiting",
            ActionResult::Refused => "Refused",
            ActionResult::Failed(_) => "Failed",
        }
    }
}

/// Why a Process Action was not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionError {
    /// The Process is no longer running. Its PID may belong to another
    /// Process by now, which ChiBeChi leaves alone.
    Ended,
    /// The Sample has no PID version for the Process, so ChiBeChi cannot be
    /// sure that its PID still names it.
    Unidentified,
    /// macOS lets ChiBeChi act only on the user's own Processes without the
    /// Helper.
    NeedsHelper,
    /// macOS refused or failed the call.
    MacOsError(String),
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
        }
    }
}

impl std::error::Error for ActionError {}

/// The newest Process Action the user ran, and its result.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionReport {
    pub action: ProcessAction,
    /// The Process as the user saw it when they acted.
    pub process: Process,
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
            process: request.process,
            result,
            sent_at,
        }
    }

    /// The result as the user reads it, such as "Suspended cargo (PID 4096).
    /// Resume it to let it run again."
    pub fn text(&self) -> String {
        let who = who(&self.process);
        match (&self.result, self.action) {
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

    /// Follows a Quit with the Processes of a newer Sample taken at `now`: it
    /// is done once the Process is gone, and refused while it still runs
    /// [`QUIT_WAIT`] after ChiBeChi sent it.
    pub(crate) fn follow(&mut self, processes: &[Process], now: Timestamp) {
        if !matches!(self.result, ActionResult::Waiting | ActionResult::Refused) {
            return;
        }
        let running = processes
            .iter()
            .any(|process| process.is_same_process(&self.process));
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

/// How a message names a Process: "cargo (PID 4096)".
fn who(process: &Process) -> String {
    format!("{} (PID {})", process.name, process.pid)
}
