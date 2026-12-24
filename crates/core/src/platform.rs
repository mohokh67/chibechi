//! The Platform: the only boundary between the core and macOS.

use crate::{ActionError, ActionTarget, DetailFields, ProcessAction, Sample, Value};

/// The only way the core reaches macOS. It has two jobs: take a Sample (and
/// read the Process Detail of the one Process the user opened), and run a
/// Process Action.
///
/// The app wires in the real Platform. Tests use [`FakePlatform`], which
/// replays recorded Samples.
pub trait Platform {
    /// Takes one Sample of every metric at this moment.
    fn sample(&mut self) -> Sample;

    /// Reads what Process Detail shows of exactly the Process `target` that
    /// no Sample holds: its command line, environment, threads, open files,
    /// memory breakdown and counters. Returns `None`, with nothing read, when
    /// its PID belongs to another Process by now, or the Process runs another
    /// program.
    fn process_detail(&mut self, target: ActionTarget) -> Option<DetailFields>;

    /// Runs `action` on exactly the Process `target`. When its PID belongs
    /// to another Process by now, or the Process runs another program, it
    /// sends nothing and returns [`ActionError::Ended`].
    fn run_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError>;

    /// Runs `action` on exactly the Protected Process `target` through the
    /// Helper, which has admin rights. Returns [`ActionError::NeedsHelper`]
    /// when no Helper answers, and [`ActionError::Ended`] in the same cases
    /// as [`run_action`](Platform::run_action). The core calls it only after
    /// the user confirmed the action.
    fn run_protected_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError>;

    /// Asks the App whose own Process is `target` to quit, the way Cmd-Q
    /// does, so it can ask to save work and end its helpers. Returns
    /// [`ActionError::Ended`] in the same cases as
    /// [`run_action`](Platform::run_action).
    fn quit_app(&mut self, target: ActionTarget) -> Result<(), ActionError>;

    /// Whether the next Samples read the socket list. Reading it costs CPU
    /// time, so the UI asks for it only while it shows Ports. A Platform
    /// that does not need to save that time ignores this.
    fn watch_sockets(&mut self, _watch: bool) {}
}

/// A Platform that replays recorded Samples in order, and records every
/// Process Action it runs.
pub struct FakePlatform {
    samples: std::vec::IntoIter<Sample>,
    /// The Processes of the newest replayed Sample: the only ones a Process
    /// Action can reach.
    running: Vec<ActionTarget>,
    /// Whether a Helper answers: the Helper read every Protected Process of
    /// the newest replayed Sample.
    helper: bool,
    ran: Vec<(ActionTarget, ProcessAction)>,
    ran_through_helper: Vec<(ActionTarget, ProcessAction)>,
    quit_apps: Vec<ActionTarget>,
    /// The Process Detail fields to give for each Process. Sample files
    /// never hold them, because the environment can hold passwords and keys.
    details: Vec<(ActionTarget, DetailFields)>,
    detail_reads: Vec<ActionTarget>,
}

impl FakePlatform {
    pub fn new(samples: Vec<Sample>) -> Self {
        Self {
            samples: samples.into_iter(),
            running: Vec::new(),
            helper: false,
            ran: Vec::new(),
            ran_through_helper: Vec::new(),
            quit_apps: Vec::new(),
            details: Vec::new(),
            detail_reads: Vec::new(),
        }
    }

    /// Gives `fields` as the Process Detail of the Process `target`, while
    /// it is in the newest replayed Sample. A Process with no fields given
    /// has every field [`Unavailable::NotRecorded`](crate::Unavailable).
    pub fn with_detail(mut self, target: ActionTarget, fields: DetailFields) -> Self {
        self.details.push((target, fields));
        self
    }

    /// Every Process this Platform read the Process Detail of, oldest first.
    pub fn detail_reads(&self) -> &[ActionTarget] {
        &self.detail_reads
    }

    /// Every Process Action this Platform ran, oldest first. An App asked
    /// to quit is in [`FakePlatform::quit_apps`] instead, and an action
    /// through the Helper in [`FakePlatform::helper_actions`].
    pub fn ran_actions(&self) -> &[(ActionTarget, ProcessAction)] {
        &self.ran
    }

    /// Every Process Action this Platform ran on a Protected Process through
    /// the Helper, oldest first.
    pub fn helper_actions(&self) -> &[(ActionTarget, ProcessAction)] {
        &self.ran_through_helper
    }

    /// The own Process of every App this Platform asked to quit the way
    /// Cmd-Q does, oldest first.
    pub fn quit_apps(&self) -> &[ActionTarget] {
        &self.quit_apps
    }
}

impl Platform for FakePlatform {
    /// Returns the next recorded Sample.
    ///
    /// # Panics
    ///
    /// Panics when every recorded Sample has been replayed.
    fn sample(&mut self) -> Sample {
        let sample = self
            .samples
            .next()
            .expect("the FakePlatform has replayed every recorded Sample");
        (self.running, self.helper) = match &sample.processes {
            Value::Available(processes) => (
                processes.iter().filter_map(ActionTarget::of).collect(),
                !processes
                    .iter()
                    .any(|process| process.is_protected() && process.needs_helper()),
            ),
            Value::Unavailable(_) => (Vec::new(), false),
        };
        sample
    }

    /// Gives the fields of `target` when it is in the newest replayed Sample,
    /// as the real Platform would, and records the read.
    fn process_detail(&mut self, target: ActionTarget) -> Option<DetailFields> {
        if !self.running.contains(&target) {
            return None;
        }
        self.detail_reads.push(target);
        let fields = self
            .details
            .iter()
            .find(|(given, _)| *given == target)
            .map(|(_, fields)| fields.clone());
        Some(fields.unwrap_or_default())
    }

    /// Runs `action` when `target` is in the newest replayed Sample, as the
    /// real Platform would, and records it.
    fn run_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        if !self.running.contains(&target) {
            return Err(ActionError::Ended);
        }
        self.ran.push((target, action));
        Ok(())
    }

    /// Runs `action` through the Helper when the Helper read the newest
    /// replayed Sample and `target` is in it, and records it.
    fn run_protected_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        if !self.helper {
            return Err(ActionError::NeedsHelper);
        }
        if !self.running.contains(&target) {
            return Err(ActionError::Ended);
        }
        self.ran_through_helper.push((target, action));
        Ok(())
    }

    /// Asks the App to quit when `target` is in the newest replayed Sample,
    /// and records it.
    fn quit_app(&mut self, target: ActionTarget) -> Result<(), ActionError> {
        if !self.running.contains(&target) {
            return Err(ActionError::Ended);
        }
        self.quit_apps.push(target);
        Ok(())
    }
}
