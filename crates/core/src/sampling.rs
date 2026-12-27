//! How a Sample is taken while the UI uses the Monitor.
//!
//! Reading the Platform and writing History take several milliseconds, and
//! the main thread asks for the Monitor each time it draws the window. So
//! the thread that takes a Sample holds the Monitor only for two short
//! steps: [`Monitor::start_sample`] lends it what reads the Sample, and
//! [`Monitor::finish_sample`] takes in the whole Sample at once. In between,
//! every query sees the Sample before, and a change for the reader waits
//! until the reader is back.
//! History gets the Sample a moment before the Monitor, so a past range can
//! already end at it.
//!
//! There are three locks, always taken in this order, so no two threads can
//! wait for each other:
//!
//! 1. the turn to take a Sample, which only the sampling threads take;
//! 2. the Monitor;
//! 3. History, which the sampling thread takes to record to it, and must not
//!    ask for the Monitor before it lets History go. A thread that reads a
//!    past range takes it only to make a [`HistoryReader`], with the Monitor
//!    free, and then reads with no lock at all. The main thread never waits
//!    for it, except at Quit.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::ports::add_helper_sockets;
use crate::protected_traffic::ProtectedTraffic;
use crate::{
    Finding, History, HistoryError, HistoryReader, Monitor, Platform, QueryError, Sample,
    SampleReader, Unavailable, Value,
};

/// The Monitor, shared by the thread that takes the Samples and the threads
/// that ask for them.
pub struct SharedMonitor<P: Platform>(Arc<Shared<P>>);

struct Shared<P: Platform> {
    monitor: Mutex<Monitor<P>>,
    /// Held while a Sample is taken, so two threads never take one at the
    /// same time.
    turn: Mutex<()>,
}

impl<P: Platform> Clone for SharedMonitor<P> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<P: Platform> SharedMonitor<P> {
    pub fn new(monitor: Monitor<P>) -> Self {
        Self(Arc::new(Shared {
            monitor: Mutex::new(monitor),
            turn: Mutex::new(()),
        }))
    }

    /// The Monitor, with the Samples taken so far. A Sample being taken holds
    /// it only for a moment. Do not keep it across anything slow: the
    /// sampling thread waits for it.
    pub fn lock(&self) -> MutexGuard<'_, Monitor<P>> {
        lock(&self.0.monitor)
    }

    /// Takes a new Sample like [`Monitor::take_sample`], but holds the
    /// Monitor only for the moments it lends its reader and takes in the
    /// Sample. Waits for another thread that takes a Sample.
    pub fn take_sample(&self) {
        let _turn = lock(&self.0.turn);
        let started = self.lock().start_sample();
        let read = started.read(|| self.lock().top_finding());
        self.lock().finish_sample(read);
    }

    /// What History holds now, to read a past range or moment while Samples
    /// go on. Waits while a Sample is recorded, with the Monitor free, and
    /// the reads take many milliseconds, so do both off the main thread.
    pub fn history_reader(&self) -> Result<HistoryReader, QueryError> {
        let history = self.lock().shared_history();
        let history = history.ok_or(QueryError::NoHistory)?;
        Ok(lock(&history).reader()?)
    }
}

/// Takes `mutex`. A panic while it was held leaves what it guards usable.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Everything that reads for a Sample. The Monitor keeps it between Samples.
pub(crate) struct Readers<R> {
    pub(crate) sample_reader: R,
    /// The network use of Protected Processes, from the Helper.
    pub(crate) protected_traffic: ProtectedTraffic,
}

/// A Sample that has started: what it needs from the Monitor.
pub(crate) struct StartedSample<R> {
    pub(crate) readers: Readers<R>,
    /// Whether to ask for the Helper's socket list too.
    pub(crate) asks_helper_sockets: bool,
    pub(crate) history: Option<Arc<Mutex<History>>>,
}

/// A whole Sample, recorded to History, for the Monitor to take in.
pub(crate) struct ReadSample<R> {
    pub(crate) readers: Readers<R>,
    pub(crate) sample: Sample,
    /// Why the socket list leaves out the sockets of Protected Processes, or
    /// `None` when it holds the Helper's.
    pub(crate) protected_ports_hidden: Option<Unavailable>,
    /// Whether the Helper cut its socket list short.
    pub(crate) ports_cut_short: bool,
    /// Why the Sample could not be recorded to History, if it could not.
    pub(crate) history_error: Option<HistoryError>,
}

impl<R: SampleReader> StartedSample<R> {
    /// Reads the Sample and records it to History. This is the slow part, so
    /// call it with the Monitor free. `top_finding` asks the Monitor, which
    /// still has the Sample before, for its top Finding. It runs only for the
    /// first Sample of a minute.
    pub(crate) fn read(self, top_finding: impl FnOnce() -> Option<Finding>) -> ReadSample<R> {
        let Self {
            mut readers,
            asks_helper_sockets,
            history,
        } = self;
        let mut sample = readers.sample_reader.sample();
        // First, so History and every query see the same values.
        readers
            .protected_traffic
            .fill(&mut sample.processes, &mut readers.sample_reader);
        let helper_sockets = if asks_helper_sockets {
            readers.sample_reader.helper_sockets()
        } else {
            Value::Unavailable(Unavailable::NeedsEarlierSample)
        };
        let (protected_ports_hidden, ports_cut_short) = match helper_sockets {
            Value::Available(helper) => {
                if let Value::Available(sockets) = &mut sample.sockets {
                    let processes = sample.processes.available().map_or(&[][..], Vec::as_slice);
                    add_helper_sockets(sockets, helper.sockets, processes);
                }
                (None, helper.cut_short)
            }
            Value::Unavailable(reason) => (Some(reason), false),
        };
        let history_error = history.and_then(|history| {
            // Asked for with History free, as the lock order says.
            let finishes_minute = lock(&history).finishes_minute(&sample);
            let finding = finishes_minute.then(top_finding).flatten();
            lock(&history).record(&sample, || finding).err()
        });
        ReadSample {
            readers,
            sample,
            protected_ports_hidden,
            ports_cut_short,
            history_error,
        }
    }
}
