//! The Monitor: takes Samples from the Platform and answers chart queries.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::action::{ActionReport, ActionRequest, ActionResult, ActionTarget, targets};
use crate::diagnosis::Recent;
use crate::network::NetworkTotals;
use crate::ports::{add_helper_sockets, launchd_listening_sockets, remote_addresses};
use crate::protected_traffic::ProtectedTraffic;
use crate::wifi::WiFiState;
use crate::{
    ActionError, DataMode, HelperSockets, History, HistoryError, LaunchdDefinitions, Platform,
    Ports, Process, ProcessAction, ProcessDetail, Protocol, Sample, Socket, SocketId, Subject,
    Timestamp, Unavailable, Value,
};

/// How far back the Live range reaches from the newest Sample.
pub const LIVE_SPAN: Duration = Duration::from_secs(60);

/// How many points a chart of a range from History has: enough for a
/// smooth line, few enough to draw quickly. Each point covers 10 seconds of
/// the 1 hour range, 4 minutes of 24 hours and 2 hours of 30 days.
pub const RANGE_POINTS: usize = 360;

/// The time range a chart query covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeRange {
    /// The last [`LIVE_SPAN`] of Samples, kept in memory.
    Live,
    OneHour,
    TwentyFourHours,
    ThirtyDays,
}

impl TimeRange {
    /// Every range, in the order the toolbar shows them.
    pub const ALL: [TimeRange; 4] = [
        TimeRange::Live,
        TimeRange::OneHour,
        TimeRange::TwentyFourHours,
        TimeRange::ThirtyDays,
    ];

    /// How far back the range reaches from the newest Sample.
    pub fn span(self) -> Duration {
        const HOUR: u64 = 60 * 60;
        match self {
            TimeRange::Live => LIVE_SPAN,
            TimeRange::OneHour => Duration::from_secs(HOUR),
            TimeRange::TwentyFourHours => Duration::from_secs(24 * HOUR),
            TimeRange::ThirtyDays => Duration::from_secs(30 * 24 * HOUR),
        }
    }
}

impl fmt::Display for TimeRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TimeRange::Live => "Live",
            TimeRange::OneHour => "1 hour",
            TimeRange::TwentyFourHours => "24 hours",
            TimeRange::ThirtyDays => "30 days",
        })
    }
}

/// Why a chart query has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    /// History does not save this metric yet, so only the Live range has it.
    NotAvailableYet(TimeRange),
    /// The query needs History, which this Monitor does not record to,
    /// because ChiBeChi could not open it.
    NoHistory,
    /// History could not be read.
    History(HistoryError),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueryError::NotAvailableYet(range) => write!(
                f,
                "The {range} range is not available yet for this metric: \
                 ChiBeChi does not save it to History yet."
            ),
            QueryError::NoHistory => {
                f.write_str("ChiBeChi could not open its History, so it shows Live data only.")
            }
            QueryError::History(error) => write!(f, "ChiBeChi could not read its History: {error}"),
        }
    }
}

impl std::error::Error for QueryError {}

impl From<HistoryError> for QueryError {
    fn from(error: HistoryError) -> Self {
        QueryError::History(error)
    }
}

/// One point of a chart series.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub timestamp: Timestamp,
    pub value: Value<f64>,
}

/// Takes Samples from the Platform, records them to History, and answers
/// chart and Process queries.
pub struct Monitor<P> {
    pub(crate) platform: P,
    /// Where each Sample is recorded, if anywhere.
    history: Option<History>,
    /// Why the newest Sample could not be recorded to History, if it could not.
    history_error: Option<HistoryError>,
    /// Samples within [`LIVE_SPAN`] of the newest one, oldest first, without
    /// their Processes and sockets.
    live: VecDeque<Sample>,
    /// The Processes of the newest Sample. Older Samples drop theirs: no
    /// query reads them, and a minute of every Process would take megabytes.
    processes: Value<Vec<Process>>,
    /// What the Diagnosis checks keep of the last 10 minutes of Samples.
    recent: Recent,
    /// The socket list of the newest Sample, with the sockets of Protected
    /// Processes from the Helper's list when it answered. Ports data is
    /// live only, so older Samples drop theirs.
    sockets: Value<Vec<Socket>>,
    /// Whether Samples read the socket list.
    watching_ports: bool,
    /// Whether watched Samples also ask for the Helper's socket list, for
    /// the sockets of Protected Processes.
    watching_protected_ports: bool,
    /// Why the socket list of the newest Sample leaves out the sockets of
    /// Protected Processes, or `None` when it holds the Helper's.
    protected_ports_hidden: Option<Unavailable>,
    /// Whether the Helper cut its list of the newest Sample short.
    ports_cut_short: bool,
    /// The network use of Protected Processes, from the Helper.
    protected_traffic: ProtectedTraffic,
    /// launchd's service definitions, as the newest read that ended found
    /// them.
    launchd_definitions: LaunchdDefinitions,
    /// Whether a newer read of the definitions runs. Until it ends, the
    /// definitions above may miss a port launchd holds.
    reading_launchd_definitions: bool,
    /// The Listening Ports launchd held in the newest watched Sample, to
    /// see a new one appear.
    launchd_sockets: HashSet<(SocketId, Protocol, SocketAddr)>,
    /// Whether the user turned host-name lookup (reverse DNS) on.
    looks_up_host_names: bool,
    /// The host names of the newest Sample's remote addresses that the
    /// Platform has found. Live only, like the socket list.
    host_names: HashMap<IpAddr, String>,
    /// The newest Process Action the user ran, and its result.
    last_action: Option<ActionReport>,
    /// What the network moved since the first Sample.
    pub(crate) network_totals: NetworkTotals,
    /// The Wi-Fi details of the newest Sample and the network-name section.
    pub(crate) wifi: WiFiState,
}

impl<P: Platform> Monitor<P> {
    /// A Monitor that keeps Samples in memory only.
    pub fn new(platform: P) -> Self {
        Self {
            platform,
            history: None,
            history_error: None,
            live: VecDeque::new(),
            processes: Value::Unavailable(Unavailable::NeedsEarlierSample),
            recent: Recent::default(),
            sockets: Value::Unavailable(Unavailable::NeedsEarlierSample),
            watching_ports: false,
            watching_protected_ports: false,
            protected_ports_hidden: Some(Unavailable::NeedsEarlierSample),
            ports_cut_short: false,
            protected_traffic: ProtectedTraffic::default(),
            launchd_definitions: LaunchdDefinitions::default(),
            reading_launchd_definitions: false,
            launchd_sockets: HashSet::new(),
            looks_up_host_names: false,
            host_names: HashMap::new(),
            last_action: None,
            network_totals: NetworkTotals::default(),
            wifi: WiFiState::default(),
        }
    }

    /// A Monitor that also records every Sample it takes to `history`.
    pub fn with_history(platform: P, history: History) -> Self {
        Self {
            history: Some(history),
            ..Self::new(platform)
        }
    }

    /// Takes a new Sample from the Platform, and records it to History. The
    /// first Sample of a minute also saves the top Finding at the end of the
    /// minute before, so the Diagnosis runs about once a minute here.
    pub fn take_sample(&mut self) {
        let mut newest = self.platform.sample();
        // First, so History and every query see the same values.
        self.protected_traffic
            .fill(&mut newest.processes, &mut self.platform);
        // Taken out while it records, so it can ask this Monitor, which
        // still holds the previous Sample, for the Diagnosis.
        if let Some(mut history) = self.history.take() {
            let recorded = history.record(&newest, || self.diagnosis().into_iter().next());
            self.history_error = recorded.err();
            self.history = Some(history);
        }
        self.recent.record(&newest);
        let earlier = std::mem::replace(&mut self.processes, std::mem::take(&mut newest.processes));
        if let Value::Available(earlier) = earlier {
            self.platform.reuse_processes(earlier);
        }
        self.network_totals.add(&newest.network);
        self.wifi.take(&mut newest.network, &mut self.platform);
        self.sockets = std::mem::take(&mut newest.sockets);
        let helper_sockets = if self.watching_ports && self.watching_protected_ports {
            self.platform.helper_sockets()
        } else {
            Value::Unavailable(Unavailable::NeedsEarlierSample)
        };
        self.add_helper_sockets(helper_sockets);
        if self.watching_ports {
            self.follow_launchd_ports();
            self.find_host_names();
        }
        let now = newest.timestamp;
        // Also drops Samples newer than `now`, in case the system clock moved back.
        self.live
            .retain(|s| s.timestamp <= now && now.duration_since(s.timestamp) <= LIVE_SPAN);
        self.live.push_back(newest);
        if let (Some(report), Value::Available(processes)) =
            (&mut self.last_action, &self.processes)
        {
            report.follow(processes, now);
        }
    }

    /// Adds the sockets of Protected Processes from the Helper's list to the
    /// socket list of the newest Sample, or keeps why there are none.
    fn add_helper_sockets(&mut self, helper_sockets: Value<HelperSockets>) {
        (self.protected_ports_hidden, self.ports_cut_short) = match helper_sockets {
            Value::Available(helper) => {
                if let Value::Available(sockets) = &mut self.sockets {
                    let processes = match &self.processes {
                        Value::Available(processes) => processes.as_slice(),
                        Value::Unavailable(_) => &[],
                    };
                    add_helper_sockets(sockets, helper.sockets, processes);
                }
                (None, helper.cut_short)
            }
            Value::Unavailable(reason) => (Some(reason), false),
        };
    }

    /// Asks the Platform to read launchd's service definitions again when
    /// launchd holds a Listening Port (a socket, on any address) it did not
    /// hold in the last watched Sample: a definition may have come since the
    /// last read. Takes the definitions of a read that ended.
    fn follow_launchd_ports(&mut self) {
        if let Value::Available(sockets) = &self.sockets {
            let held: HashSet<_> = launchd_listening_sockets(sockets).collect();
            if !held.is_subset(&self.launchd_sockets) {
                self.platform.read_launchd_definitions();
                self.reading_launchd_definitions = true;
            }
            self.launchd_sockets = held;
        }
        if let Some(definitions) = self.platform.new_launchd_definitions() {
            self.launchd_definitions = definitions;
            self.reading_launchd_definitions = false;
        }
    }

    /// The host names of the newest Sample's remote addresses, while the
    /// user has host names on.
    fn find_host_names(&mut self) {
        self.host_names.clear();
        if let (true, Value::Available(sockets)) = (self.looks_up_host_names, &self.sockets) {
            let addresses: HashSet<IpAddr> = remote_addresses(sockets).collect();
            for address in addresses {
                if let Some(name) = self.platform.host_name(address) {
                    self.host_names.insert(address, name);
                }
            }
        }
    }

    /// Total CPU load in percent over `range`, oldest point first. Live
    /// gives every Sample of the last minute. Another range gives
    /// [`RANGE_POINTS`] points from History, each the average of an equal
    /// stretch of the range; a stretch with no Sample is unavailable, never 0.
    pub fn total_cpu(&self, range: TimeRange) -> Result<Vec<Point>, QueryError> {
        match range {
            TimeRange::Live => self.series(range, |sample| sample.cpu.total_load_percent.clone()),
            _ => self.saved_series(range, History::total_cpu_averages),
        }
    }

    /// The Processes History saved for the minute that holds `moment`: the
    /// top Processes for each resource, averaged over that minute, in PID
    /// order. Empty when History has nothing for that minute.
    pub fn processes_at(&self, moment: Timestamp) -> Result<Vec<Process>, QueryError> {
        let history = self.history.as_ref().ok_or(QueryError::NoHistory)?;
        Ok(history.processes_at(moment)?)
    }

    /// Every Process that was running at the newest Sample, in no set order,
    /// or why the list is unavailable.
    pub fn processes(&self) -> Result<&[Process], Unavailable> {
        match &self.processes {
            Value::Available(processes) => Ok(processes),
            Value::Unavailable(reason) => Err(reason.clone()),
        }
    }

    /// Whether the newest Sample has full data or ChiBeChi runs in Limited
    /// Mode.
    pub fn data_mode(&self) -> DataMode {
        DataMode::of(&self.processes)
    }

    /// Whether each of the next Samples reads the Process list and every
    /// Process's GPU use anew. The UI turns it off while it shows the
    /// Overview, because reading them costs CPU time. They are then read once
    /// in [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL), so a new Process
    /// can show that late, and GPU use says how old it can be
    /// ([`Process::gpu_read_less_often`]). A Process that ended, or that runs
    /// another program, shows at the next Sample all the same, and so does
    /// what a Process Action did.
    pub fn watch_processes(&mut self, watch: bool) {
        self.platform.watch_processes(watch);
    }

    /// Whether the next Samples read each Process's download and upload
    /// speed. The UI turns it on only while it shows a page with them,
    /// because reading them costs CPU time. While it is off they are
    /// [`Unavailable::NotWatched`], never 0, so a query or History that
    /// ranks or averages them leaves those Samples out.
    pub fn watch_process_traffic(&mut self, watch: bool) {
        self.platform.watch_process_traffic(watch);
    }

    /// Whether Samples that read each Process's download and upload speed
    /// ([`Monitor::watch_process_traffic`]) also ask the Helper for those of
    /// Protected Processes, which macOS hides from ChiBeChi. The UI turns it
    /// on only while it shows them, because each Sample then costs a request
    /// to the Helper. Without the Helper they stay
    /// [`Unavailable::NeedsHelper`].
    pub fn watch_protected_traffic(&mut self, watch: bool) {
        self.protected_traffic.watch(watch);
    }

    /// The History this Monitor records to, if any.
    pub fn history(&self) -> Option<&History> {
        self.history.as_ref()
    }

    /// The History this Monitor records to, if any, to change it.
    pub fn history_mut(&mut self) -> Option<&mut History> {
        self.history.as_mut()
    }

    /// Why the newest Sample could not be recorded to History, if it could not.
    pub fn history_error(&self) -> Option<&HistoryError> {
        self.history_error.as_ref()
    }

    /// The Listening Ports and Connections of the newest Sample, each with
    /// its owner Process and App, or why the socket list is unavailable. A
    /// Process Action on an owner names it by PID and PID version, like one
    /// from the Process table. A Listening Port that launchd holds names the
    /// service it holds the port for, and a Connection the host name of its
    /// remote address while host-name lookup is on. The ports of Protected
    /// Processes come from the Helper while it answers, and the Ports say
    /// why they are missing when it does not.
    pub fn ports(&self) -> Result<Ports, Unavailable> {
        match &self.sockets {
            Value::Available(sockets) => {
                let processes = self.processes().unwrap_or_default();
                let mut ports = Ports::of(
                    sockets,
                    processes,
                    &self.launchd_definitions,
                    !self.reading_launchd_definitions,
                    &self.host_names,
                );
                ports.protected_ports_hidden = self.protected_ports_hidden.clone();
                ports.cut_short = self.ports_cut_short;
                Ok(ports)
            }
            Value::Unavailable(reason) => Err(reason.clone()),
        }
    }

    /// Whether the next Samples read the socket list for [`Monitor::ports`].
    /// The UI turns it on only while it shows Ports or the network part of
    /// Process Detail, because reading the list costs CPU time. Turning it
    /// off forgets the list, launchd's service definitions and host names
    /// at once, so Ports never shows anything from before the user came
    /// back.
    pub fn watch_ports(&mut self, watch: bool) {
        self.platform.watch_sockets(watch);
        self.watching_ports = watch;
        if !watch {
            self.sockets = Value::Unavailable(Unavailable::NeedsEarlierSample);
            self.launchd_sockets.clear();
            self.launchd_definitions = LaunchdDefinitions::default();
            self.reading_launchd_definitions = false;
            self.host_names.clear();
        }
    }

    /// Whether watched Samples also ask the Platform for the Helper's socket
    /// list, which adds the Listening Ports and Connections of Protected
    /// Processes. The UI turns it on only while it shows Ports or the
    /// network part of a Protected Process's Process Detail, because each
    /// Sample then costs a request to the Helper.
    pub fn watch_protected_ports(&mut self, watch: bool) {
        self.watching_protected_ports = watch;
    }

    /// Whether Connections show the host names of their remote addresses
    /// (reverse DNS). Off until the user turns it on: while it is off, the
    /// Monitor never asks the Platform for a host name, so ChiBeChi sends no
    /// DNS queries. Turning it off forgets every name.
    pub fn look_up_host_names(&mut self, on: bool) {
        self.looks_up_host_names = on;
        self.platform.look_up_host_names(on);
        if !on {
            self.host_names.clear();
        }
    }

    /// The Process Detail of `process`, which the user opened: the Process as
    /// the newest Sample saw it, the Processes that lead to it and that it
    /// started, its Listening Ports and Connections in the newest Sample, and
    /// what the Platform reads about it now. The Platform reads it again on
    /// every call, so call it only while its Process Detail shows, once per
    /// Sample.
    ///
    /// `None`, with nothing read, when the newest Sample has no Process with
    /// its PID and PID version: it has ended or runs another program, and the
    /// detail of a later Process with its PID never shows in its place.
    pub fn process_detail(&mut self, process: &Process) -> Option<ProcessDetail> {
        let Value::Available(processes) = &self.processes else {
            return None;
        };
        let newest = processes
            .iter()
            .find(|running| running.is_same_process(process))?;
        let fields = self.platform.process_detail(ActionTarget::of(newest)?)?;
        Some(ProcessDetail::new(processes, newest, fields, self.ports()))
    }

    /// Runs the Process Action of `request`, because the user clicked it (and
    /// confirmed it, when [`check_action`](crate::check_action) asked for
    /// that). Returns its result, which [`Monitor::last_action`] keeps.
    ///
    /// An action on an App goes to each of its Processes, except Quit, which
    /// asks the App itself to quit the way Cmd-Q does. Nothing is sent to a
    /// Process that has no PID version, because its PID alone could name
    /// another Process.
    ///
    /// A Protected Process gets the action only through the Helper, and only
    /// when the user confirmed it as one: in Limited Mode it gets nothing.
    /// The Helper sends signals only, so Quit on an App reaches its
    /// Protected Processes as Quit on a Process (SIGTERM).
    pub fn run_action(&mut self, request: ActionRequest) -> &ActionReport {
        let action = request.action();
        let quit_app =
            action == ProcessAction::Quit && matches!(request.subject(), Subject::App(_));
        let outcomes: Vec<Result<(), ActionError>> = targets(request.subject(), action)
            .into_iter()
            .map(|process| {
                let target = ActionTarget::of(process).ok_or(ActionError::Unidentified)?;
                if process.is_protected() {
                    if !request.through_helper() {
                        return Err(ActionError::NeedsHelper);
                    }
                    self.platform.run_protected_action(target, action)
                } else if quit_app {
                    self.platform.quit_app(target)
                } else {
                    self.platform.run_action(target, action)
                }
            })
            .collect();
        let result = ActionResult::of(action, &outcomes);
        let sent_at = self.live.back().map(|sample| sample.timestamp);
        self.last_action
            .insert(ActionReport::new(request, result, sent_at))
    }

    /// The newest Process Action the user ran, and its result. A Quit waits
    /// for newer Samples: it is done once the Process is gone from one, and
    /// refused while the Process still runs [`QUIT_WAIT`](crate::QUIT_WAIT)
    /// after it.
    pub fn last_action(&self) -> Option<&ActionReport> {
        self.last_action.as_ref()
    }

    /// The Platform, so tests can see what a [`FakePlatform`](crate::FakePlatform)
    /// recorded.
    pub fn platform(&self) -> &P {
        &self.platform
    }

    /// The newest Sample with its Processes, as the Platform took it, for
    /// record mode to save.
    pub fn newest_sample(&self) -> Option<Sample> {
        let mut sample = self.live.back()?.clone();
        sample.processes = self.processes.clone();
        Some(sample)
    }

    /// The newest Sample, if any.
    pub(crate) fn newest(&self) -> Option<&Sample> {
        self.live.back()
    }

    /// What the Diagnosis checks keep of the last 10 minutes of Samples.
    pub(crate) fn recent(&self) -> &Recent {
        &self.recent
    }

    /// One metric over `range`, oldest point first.
    pub(crate) fn series(
        &self,
        range: TimeRange,
        metric: impl Fn(&Sample) -> Value<f64>,
    ) -> Result<Vec<Point>, QueryError> {
        match range {
            TimeRange::Live => Ok(self
                .live
                .iter()
                .map(|sample| Point {
                    timestamp: sample.timestamp,
                    value: metric(sample),
                })
                .collect()),
            other => Err(QueryError::NotAvailableYet(other)),
        }
    }

    /// One metric over a range from History, as [`RANGE_POINTS`] averages
    /// that end at the newest Sample. `read` is the metric's History query
    /// (to, every, count). Empty before the first Sample.
    fn saved_series(
        &self,
        range: TimeRange,
        read: impl FnOnce(&History, Timestamp, Duration, usize) -> Result<Vec<Point>, HistoryError>,
    ) -> Result<Vec<Point>, QueryError> {
        let history = self.history.as_ref().ok_or(QueryError::NoHistory)?;
        // "Now" is the newest Sample's time, never the clock.
        let Some(newest) = self.live.back() else {
            return Ok(Vec::new());
        };
        let every = range.span() / RANGE_POINTS as u32;
        Ok(read(history, newest.timestamp, every, RANGE_POINTS)?)
    }
}
