//! Which reads each Sample makes for what the main window has on show, and how
//! often ChiBeChi takes one. These reads cost CPU time and feed only what the
//! user looks at. History and the Diagnosis never need them: what they use is
//! read on every Sample.

use std::time::Duration;

use crate::{Monitor, Platform, UpdateRate};

/// The time from one Sample to the next while the main window is closed, to
/// save CPU time: only History and the Diagnosis use the Samples then. An
/// update rate that is slower stays as it is. The 1 hour chart has a point for
/// each 10 seconds, so keep this below that, or the chart gets gaps.
pub const CLOSED_INTERVAL: Duration = Duration::from_secs(5);

/// What the main window has on show, as far as it decides what Samples read
/// and how often ChiBeChi takes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnShow {
    /// The main window is closed, as after a start with no window. ChiBeChi
    /// then samples only for History and the Diagnosis, and less often
    /// ([`CLOSED_INTERVAL`]). Another window, such as Settings, does not count.
    #[default]
    Closed,
    /// The main window is open, but no part of it can be seen, such as while
    /// it is minimized. Samples read no more than with it closed, but come at
    /// the update rate.
    OutOfView,
    /// The Overview, the page people leave ChiBeChi on. It gets by with the
    /// reads of [`OnShow::Closed`].
    Overview,
    Network,
    Ports,
    Sensors,
    Processes,
    /// Any other page. Each names Processes, and none needs more.
    OtherPage,
    /// Process Detail, in place of a page.
    ProcessDetail {
        /// Whether its network part shows.
        network: bool,
        /// Whether it is of a Protected Process.
        protected: bool,
    },
}

impl OnShow {
    /// The reads that Samples make for it.
    pub fn watches(self) -> Watches {
        let none = Watches::default();
        let processes = Watches {
            processes: true,
            ..none
        };
        match self {
            OnShow::Closed | OnShow::OutOfView | OnShow::Overview => none,
            OnShow::OtherPage => processes,
            OnShow::Network => Watches {
                wifi: true,
                process_traffic: true,
                protected_traffic: true,
                ..processes
            },
            OnShow::Ports => Watches {
                ports: true,
                protected_ports: true,
                ..processes
            },
            OnShow::Sensors => Watches {
                sensors: true,
                ..processes
            },
            OnShow::Processes => Watches {
                process_traffic: true,
                protected_traffic: true,
                ..processes
            },
            OnShow::ProcessDetail { network, protected } => Watches {
                ports: network,
                protected_ports: network && protected,
                process_traffic: network,
                protected_traffic: network && protected,
                ..processes
            },
        }
    }

    /// The time from one Sample to the next, when the user picked
    /// `update_rate`.
    pub fn sample_interval(self, update_rate: UpdateRate) -> Duration {
        let interval = update_rate.interval();
        match self {
            OnShow::Closed => interval.max(CLOSED_INTERVAL),
            _ => interval,
        }
    }
}

/// The reads that Samples make only while something shows them, each with the
/// Monitor method that says what it does while it is off. By default every one
/// is off, as in a new Monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Watches {
    /// [`Monitor::watch_wifi`]
    pub wifi: bool,
    /// [`Monitor::watch_sensors`]
    pub sensors: bool,
    /// [`Monitor::watch_processes`]
    pub processes: bool,
    /// [`Monitor::watch_ports`]
    pub ports: bool,
    /// [`Monitor::watch_protected_ports`]
    pub protected_ports: bool,
    /// [`Monitor::watch_process_traffic`]
    pub process_traffic: bool,
    /// [`Monitor::watch_protected_traffic`]
    pub protected_traffic: bool,
}

impl<P: Platform> Monitor<P> {
    /// Has the next Samples make the reads of `watches` and no others.
    pub fn watch(&mut self, watches: Watches) {
        // Every field by name, so a new one is not forgotten here.
        let Watches {
            wifi,
            sensors,
            processes,
            ports,
            protected_ports,
            process_traffic,
            protected_traffic,
        } = watches;
        self.watch_wifi(wifi);
        self.watch_sensors(sensors);
        self.watch_processes(processes);
        self.watch_ports(ports);
        self.watch_protected_ports(protected_ports);
        self.watch_process_traffic(process_traffic);
        self.watch_protected_traffic(protected_traffic);
    }
}
