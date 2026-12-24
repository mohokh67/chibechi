//! The Monitor: takes Samples from the Platform and answers chart queries.

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use crate::{History, HistoryError, Platform, Process, Sample, Timestamp, Unavailable, Value};

/// How far back the Live range reaches from the newest Sample.
pub const LIVE_SPAN: Duration = Duration::from_secs(60);

/// The time range a chart query covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeRange {
    /// The last [`LIVE_SPAN`] of Samples, kept in memory.
    Live,
    OneHour,
    TwentyFourHours,
    ThirtyDays,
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
    /// The range needs History, which ChiBeChi does not save yet.
    NotAvailableYet(TimeRange),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueryError::NotAvailableYet(range) => write!(
                f,
                "The {range} range is not available yet. ChiBeChi shows Live data only for now."
            ),
        }
    }
}

impl std::error::Error for QueryError {}

/// One point of a chart series.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub timestamp: Timestamp,
    pub value: Value<f64>,
}

/// Takes Samples from the Platform, records them to History, and answers
/// chart and Process queries.
pub struct Monitor<P> {
    platform: P,
    /// Where each Sample is recorded, if anywhere.
    history: Option<History>,
    /// Why the newest Sample could not be recorded to History, if it could not.
    history_error: Option<HistoryError>,
    /// Samples within [`LIVE_SPAN`] of the newest one, oldest first, without
    /// their Processes.
    live: VecDeque<Sample>,
    /// The Processes of the newest Sample. Older Samples drop theirs: no
    /// query reads them, and a minute of every Process would take megabytes.
    processes: Value<Vec<Process>>,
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
        }
    }

    /// A Monitor that also records every Sample it takes to `history`.
    pub fn with_history(platform: P, history: History) -> Self {
        Self {
            history: Some(history),
            ..Self::new(platform)
        }
    }

    /// Takes a new Sample from the Platform, and records it to History.
    pub fn take_sample(&mut self) {
        let mut newest = self.platform.sample();
        if let Some(history) = &mut self.history {
            self.history_error = history.record(&newest).err();
        }
        self.processes = std::mem::take(&mut newest.processes);
        let now = newest.timestamp;
        // Also drops Samples newer than `now`, in case the system clock moved back.
        self.live
            .retain(|s| s.timestamp <= now && now.duration_since(s.timestamp) <= LIVE_SPAN);
        self.live.push_back(newest);
    }

    /// Total CPU load in percent over `range`, oldest point first.
    pub fn total_cpu(&self, range: TimeRange) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| sample.cpu.total_load_percent.clone())
    }

    /// Every Process that was running at the newest Sample, in no set order,
    /// or why the list is unavailable.
    pub fn processes(&self) -> Result<&[Process], Unavailable> {
        match &self.processes {
            Value::Available(processes) => Ok(processes),
            Value::Unavailable(reason) => Err(reason.clone()),
        }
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

    fn series(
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
}
