//! The Platform: the only boundary between the core and macOS.

use std::collections::HashMap;
use std::net::IpAddr;

use crate::{
    ActionError, ActionTarget, DetailFields, HelperSockets, HelperTraffic, LaunchdDefinitions,
    Process, ProcessAction, Sample, Unavailable, Value, Watches,
};

/// The only way the core reaches macOS. It takes Samples (and reads the
/// Process Detail of the one Process the user opened), runs Process Actions
/// and asks for Location permission.
///
/// The app wires in the real Platform. Tests use [`FakePlatform`], which
/// replays recorded Samples.
pub trait Platform {
    /// Takes one Sample of every metric at this moment.
    fn sample(&mut self) -> Sample;

    /// Takes back the Process list of the Sample before the newest one, which
    /// the Monitor no longer needs. Most Processes stay the same from Sample
    /// to Sample, so a Platform can update this list for its next Sample
    /// instead of building a new one. A Platform that does not need to save
    /// that time drops it.
    fn reuse_processes(&mut self, _processes: Vec<Process>) {}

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

    /// Whether the next Samples read Wi-Fi details. Reading them costs CPU
    /// time, so the UI asks for them only while it shows the Network page.
    /// A Platform that does not need to save that time ignores this.
    fn watch_wifi(&mut self, _watch: bool) {}

    /// Whether the next Samples read each Process's download and upload
    /// speed. Reading them costs CPU time, so the UI asks for them only while
    /// it shows a page with them. Until then they are
    /// [`Unavailable::NotWatched`]. A Platform that does not need to save
    /// that time ignores this.
    fn watch_process_traffic(&mut self, _watch: bool) {}

    /// Whether each of the next Samples reads the Sensors. Reading them
    /// costs CPU time, so while the UI does not show the Sensors page, a
    /// Platform may read them only once in
    /// [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL), and then says so
    /// ([`Sensors::slow_read_at`](crate::Sensors::slow_read_at)).
    fn watch_sensors(&mut self, _watch: bool) {}

    /// Whether each of the next Samples reads the Process list and every
    /// Process's GPU use anew. Reading them costs CPU time, so while the UI
    /// does not need the newest, a Platform may keep them for up to
    /// [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL). GPU use then says so
    /// ([`Process::gpu_read_less_often`]), and a new Process shows that late.
    /// But a Process that ended, or that runs another program, must show at
    /// the next Sample, and so must what a Process Action did.
    fn watch_processes(&mut self, _watch: bool) {}

    /// Asks macOS for Location permission, which the Wi-Fi network name
    /// needs. macOS shows its dialog if the user was never asked. The core
    /// calls it only after the user opens the network-name section.
    fn request_location_permission(&mut self);

    /// Whether the next Samples read the socket list. Reading it costs CPU
    /// time, so the UI asks for it only while it shows Ports. A Platform
    /// that does not need to save that time ignores this.
    fn watch_sockets(&mut self, _watch: bool) {}

    /// The Helper's socket list, read as root just now: every user's
    /// sockets, which the Platform's own read leaves out. In Limited Mode,
    /// or when the Helper refuses, it is [`Unavailable::NeedsHelper`]. The
    /// Monitor asks right after a Sample, and only while the UI shows the
    /// ports of Protected Processes.
    fn helper_sockets(&mut self) -> Value<HelperSockets> {
        Value::Unavailable(Unavailable::NeedsHelper)
    }

    /// How many bytes each socket of every user moved over the network, as
    /// the Helper read it as root just now. In Limited Mode, with a Helper
    /// too old to give it, or when the Helper refuses, it is
    /// [`Unavailable::NeedsHelper`]. The Monitor asks right after a Sample,
    /// and only while the UI shows the network use of Protected Processes.
    fn helper_traffic(&mut self) -> Value<HelperTraffic> {
        Value::Unavailable(Unavailable::NeedsHelper)
    }

    /// Starts to read launchd's service definitions offline. Reading every
    /// definition takes time, so the Monitor asks only when launchd holds a
    /// Listening Port it did not hold before, never on every Sample. A
    /// Platform that must read files reads in the background and gives the
    /// result in a later [`Platform::new_launchd_definitions`].
    fn read_launchd_definitions(&mut self) {}

    /// The definitions of the newest read once it has ended, and only once.
    /// A newer read replaces an older one that has not ended. A read that
    /// failed gives definitions that are not complete.
    fn new_launchd_definitions(&mut self) -> Option<LaunchdDefinitions> {
        None
    }

    /// Whether the user allows host-name lookups (reverse DNS) for remote
    /// addresses. It is off until the Monitor turns it on. Turned off, the
    /// Platform sends no more DNS queries and forgets the names it found.
    fn look_up_host_names(&mut self, _on: bool) {}

    /// The host name of `address`, when the Platform has found it by now.
    /// It never waits for the network: a Platform that must ask asks in the
    /// background and gives the name in a later call. The Monitor calls it
    /// only while host-name lookup is on.
    fn host_name(&mut self, _address: IpAddr) -> Option<String> {
        None
    }
}

/// A Platform that replays recorded Samples in order, and records every
/// Process Action it runs and every time it is asked for Location
/// permission.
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
    /// What the Monitor asked this Platform to read. Replayed Samples keep
    /// their Wi-Fi details, their sockets and their Processes' download and
    /// upload speeds only while they are watched, as the real Platform reads
    /// them only then.
    watching: Watches,
    location_requests: usize,
    /// The Process Detail fields to give for each Process. Sample files
    /// never hold them, because the environment can hold passwords and keys.
    details: Vec<(ActionTarget, DetailFields)>,
    detail_reads: Vec<ActionTarget>,
    launchd_definitions: LaunchdDefinitions,
    launchd_definition_reads: usize,
    /// The definitions of the newest read, until the Monitor takes them.
    read_definitions: Option<LaunchdDefinitions>,
    /// How many more times the Monitor asks before the newest read ends.
    read_polls_left: usize,
    /// How many times the Monitor asks before a new read ends.
    read_polls: usize,
    host_names: HashMap<IpAddr, String>,
    host_name_lookups: Vec<IpAddr>,
    /// What the Helper gives for its socket list after each Sample.
    helper_sockets: Value<HelperSockets>,
    helper_socket_reads: usize,
    /// What the Helper gives for its byte counts, one answer per read. Past
    /// the last one, no Helper answers.
    helper_traffic: std::vec::IntoIter<Value<HelperTraffic>>,
    helper_traffic_reads: usize,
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
            watching: Watches::default(),
            location_requests: 0,
            details: Vec::new(),
            detail_reads: Vec::new(),
            launchd_definitions: LaunchdDefinitions::default(),
            launchd_definition_reads: 0,
            read_definitions: None,
            read_polls_left: 0,
            read_polls: 0,
            host_names: HashMap::new(),
            host_name_lookups: Vec::new(),
            helper_sockets: Value::Unavailable(Unavailable::NeedsHelper),
            helper_socket_reads: 0,
            helper_traffic: Vec::new().into_iter(),
            helper_traffic_reads: 0,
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

    /// This Platform with `sockets` as the Helper's socket list, or why the
    /// Helper gives none. Without it, the Platform is in Limited Mode
    /// ([`Unavailable::NeedsHelper`]).
    pub fn with_helper_sockets(self, sockets: Value<HelperSockets>) -> Self {
        Self {
            helper_sockets: sockets,
            ..self
        }
    }

    /// How many times the Monitor asked for the Helper's socket list: each
    /// one would be a request to the Helper on the real Platform.
    pub fn helper_socket_reads(&self) -> usize {
        self.helper_socket_reads
    }

    /// This Platform with `answers` as what the Helper gives for its byte
    /// counts, one for each time the Monitor asks. Without them, the
    /// Platform is in Limited Mode ([`Unavailable::NeedsHelper`]).
    pub fn with_helper_traffic(self, answers: Vec<Value<HelperTraffic>>) -> Self {
        Self {
            helper_traffic: answers.into_iter(),
            ..self
        }
    }

    /// How many times the Monitor asked for the Helper's byte counts: each
    /// one would be a request to the Helper on the real Platform.
    pub fn helper_traffic_reads(&self) -> usize {
        self.helper_traffic_reads
    }

    /// This Platform with `definitions` as what a read of launchd's service
    /// definitions finds.
    pub fn with_launchd_definitions(self, definitions: LaunchdDefinitions) -> Self {
        Self {
            launchd_definitions: definitions,
            ..self
        }
    }

    /// This Platform with each read of launchd's service definitions ending
    /// only after the Monitor asked for its result `polls` times, as a read
    /// in the background does.
    pub fn with_slow_launchd_reads(self, polls: usize) -> Self {
        Self {
            read_polls: polls,
            ..self
        }
    }

    /// This Platform with `host_names` as the answers to host-name lookups.
    pub fn with_host_names(self, host_names: HashMap<IpAddr, String>) -> Self {
        Self { host_names, ..self }
    }

    /// How many times the Monitor asked to read launchd's service
    /// definitions.
    pub fn launchd_definition_reads(&self) -> usize {
        self.launchd_definition_reads
    }

    /// Every address the Monitor asked the host name of, oldest first: each
    /// one would be a DNS query on the real Platform.
    pub fn host_name_lookups(&self) -> &[IpAddr] {
        &self.host_name_lookups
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

    /// The reads the Monitor asked this Platform to make on every Sample. Those
    /// that go to the Helper are never in it, because the Monitor asks for
    /// each one: [`FakePlatform::helper_socket_reads`] and
    /// [`FakePlatform::helper_traffic_reads`] count them.
    pub fn watching(&self) -> Watches {
        self.watching
    }

    /// How many times this Platform was asked for Location permission.
    pub fn location_requests(&self) -> usize {
        self.location_requests
    }
}

impl Platform for FakePlatform {
    /// Returns the next recorded Sample, without its Wi-Fi details, its sockets
    /// and its Processes' download and upload speeds while they are not
    /// watched.
    ///
    /// # Panics
    ///
    /// Panics when every recorded Sample has been replayed.
    fn sample(&mut self) -> Sample {
        let mut sample = self
            .samples
            .next()
            .expect("the FakePlatform has replayed every recorded Sample");
        if !self.watching.wifi {
            sample.network.wifi = Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        if !self.watching.ports {
            sample.sockets = Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        if !self.watching.process_traffic
            && let Value::Available(processes) = &mut sample.processes
        {
            for process in processes {
                process.download_bytes_per_second = Value::Unavailable(Unavailable::NotWatched);
                process.upload_bytes_per_second = Value::Unavailable(Unavailable::NotWatched);
            }
        }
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

    fn watch_wifi(&mut self, watch: bool) {
        self.watching.wifi = watch;
    }

    fn watch_process_traffic(&mut self, watch: bool) {
        self.watching.process_traffic = watch;
    }

    fn watch_sensors(&mut self, watch: bool) {
        self.watching.sensors = watch;
    }

    fn watch_processes(&mut self, watch: bool) {
        self.watching.processes = watch;
    }

    fn watch_sockets(&mut self, watch: bool) {
        self.watching.ports = watch;
    }

    fn request_location_permission(&mut self) {
        self.location_requests += 1;
    }

    /// Records the read, and gives the list it was given.
    fn helper_sockets(&mut self) -> Value<HelperSockets> {
        self.helper_socket_reads += 1;
        self.helper_sockets.clone()
    }

    /// Records the read, and gives the next answer it was given.
    fn helper_traffic(&mut self) -> Value<HelperTraffic> {
        self.helper_traffic_reads += 1;
        self.helper_traffic
            .next()
            .unwrap_or(Value::Unavailable(Unavailable::NeedsHelper))
    }

    /// Records the read, which ends at once unless reads are slow.
    fn read_launchd_definitions(&mut self) {
        self.launchd_definition_reads += 1;
        self.read_definitions = Some(self.launchd_definitions.clone());
        self.read_polls_left = self.read_polls;
    }

    fn new_launchd_definitions(&mut self) -> Option<LaunchdDefinitions> {
        if self.read_definitions.is_some() && self.read_polls_left > 0 {
            self.read_polls_left -= 1;
            return None;
        }
        self.read_definitions.take()
    }

    /// Records the lookup, and answers at once from the names it was given.
    fn host_name(&mut self, address: IpAddr) -> Option<String> {
        self.host_name_lookups.push(address);
        self.host_names.get(&address).cloned()
    }
}
