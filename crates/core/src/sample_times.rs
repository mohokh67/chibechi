//! When Samples are due, and how a rule that counts time allows for a Sample
//! that comes late.
//!
//! Samples are due at whole steps from a start, one interval apart, so 60 of
//! them at the 1 second rate take 60 seconds. macOS wakes ChiBeChi up to a
//! tenth of the wait late, to save power, and never early. So the time between
//! two Samples is a whole number of steps only on average.

use std::time::{Duration, Instant};

/// How much shorter than whole steps the time between two Samples can be: what
/// [`shortest_gap`] takes off at the slowest update rate, 5 seconds.
pub(crate) const STEP_SLACK: Duration = Duration::from_millis(750);

/// The shortest time from one Sample to the next when they are due one
/// `interval` apart: 85% of it. After a Sample that comes later than that
/// allows, the next step is left out.
///
/// A Sample that comes only as late as macOS's timer makes it leaves none out.
/// macOS counts CPU time in bursts, so a much shorter time can hold none, and
/// then ChiBeChi has no CPU load to show for that Sample.
pub fn shortest_gap(interval: Duration) -> Duration {
    interval * 17 / 20
}

/// Whether a value that is read once in `every` is due at a Sample that comes
/// `age` after its newest read. A Sample at a whole step counts, although it
/// can come a little early for that read. Waiting for the next Sample could
/// keep the value for up to twice as long.
pub fn read_is_due(age: Duration, every: Duration) -> bool {
    age + STEP_SLACK >= every
}

/// The times at which Samples are due.
#[derive(Debug)]
pub struct SampleTimes {
    /// When the newest Sample was due.
    due: Instant,
}

impl SampleTimes {
    /// Starts with a Sample that is due at `start`.
    pub fn starting(start: Instant) -> Self {
        Self { due: start }
    }

    /// When the Sample after the newest one is due, with `interval` between
    /// them. The newest Sample was taken from `began` to `ended`.
    ///
    /// Samples that were missed in the meantime are never made up for: the
    /// next one is due at the first whole step that is still to come and
    /// leaves the [`shortest_gap`] after `began`.
    pub fn next_due(&mut self, began: Instant, ended: Instant, interval: Duration) -> Instant {
        let earliest = ended.max(began + shortest_gap(interval));
        let step = interval.as_nanos();
        let steps = earliest
            .saturating_duration_since(self.due)
            .as_nanos()
            .div_ceil(step)
            .max(1);
        self.due += Duration::from_nanos((steps * step) as u64);
        self.due
    }
}
