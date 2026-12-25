//! The Platform: the only boundary between the core and macOS.

use crate::{ActionError, ActionTarget, DetailFields, ProcessAction, Sample, Unavailable, Value};

/// The only way the core reaches macOS. It takes Samples (and reads the
/// Process Detail of the one Process the user opened), runs Process Actions
/// and asks for Location permission.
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

    /// Asks the App whose own Process is `target` to quit, the way Cmd-Q
    /// does, so it can ask to save work and end its helpers. Returns
    /// [`ActionError::Ended`] in the same cases as
    /// [`run_action`](Platform::run_action).
    fn quit_app(&mut self, target: ActionTarget) -> Result<(), ActionError>;

    /// Whether the next Samples read Wi-Fi details. Reading them costs CPU
    /// time, so the UI asks for them only while it shows the Network page.
    /// A Platform that does not need to save that time ignores this.
    fn watch_wifi(&mut self, _watch: bool) {}

    /// Asks macOS for Location permission, which the Wi-Fi network name
    /// needs. macOS shows its dialog if the user was never asked. The core
    /// calls it only after the user opens the network-name section.
    fn request_location_permission(&mut self);

    /// Whether the next Samples read the socket list. Reading it costs CPU
    /// time, so the UI asks for it only while it shows Ports. A Platform
    /// that does not need to save that time ignores this.
    fn watch_sockets(&mut self, _watch: bool) {}
}

/// A Platform that replays recorded Samples in order, and records every
/// Process Action it runs and every time it is asked for Location
/// permission.
pub struct FakePlatform {
    samples: std::vec::IntoIter<Sample>,
    /// The Processes of the newest replayed Sample: the only ones a Process
    /// Action can reach.
    running: Vec<ActionTarget>,
    ran: Vec<(ActionTarget, ProcessAction)>,
    quit_apps: Vec<ActionTarget>,
    /// Whether replayed Samples keep their Wi-Fi details: only while they
    /// are watched, as the real Platform reads them only then.
    watching_wifi: bool,
    location_requests: usize,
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
            ran: Vec::new(),
            quit_apps: Vec::new(),
            watching_wifi: false,
            location_requests: 0,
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
    /// to quit is in [`FakePlatform::quit_apps`] instead.
    pub fn ran_actions(&self) -> &[(ActionTarget, ProcessAction)] {
        &self.ran
    }

    /// The own Process of every App this Platform asked to quit the way
    /// Cmd-Q does, oldest first.
    pub fn quit_apps(&self) -> &[ActionTarget] {
        &self.quit_apps
    }

    /// How many times this Platform was asked for Location permission.
    pub fn location_requests(&self) -> usize {
        self.location_requests
    }
}

impl Platform for FakePlatform {
    /// Returns the next recorded Sample, without its Wi-Fi details while
    /// they are not watched.
    ///
    /// # Panics
    ///
    /// Panics when every recorded Sample has been replayed.
    fn sample(&mut self) -> Sample {
        let mut sample = self
            .samples
            .next()
            .expect("the FakePlatform has replayed every recorded Sample");
        if !self.watching_wifi {
            sample.network.wifi = Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        self.running = match &sample.processes {
            Value::Available(processes) => processes.iter().filter_map(ActionTarget::of).collect(),
            Value::Unavailable(_) => Vec::new(),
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

    /// Asks the App to quit when `target` is in the newest replayed Sample,
    /// and records it.
    fn quit_app(&mut self, target: ActionTarget) -> Result<(), ActionError> {
        if !self.running.contains(&target) {
            return Err(ActionError::Ended);
        }
        self.quit_apps.push(target);
        Ok(())
    }

    fn watch_wifi(&mut self, watch: bool) {
        self.watching_wifi = watch;
    }

    fn request_location_permission(&mut self) {
        self.location_requests += 1;
    }
}
