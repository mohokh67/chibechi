//! The Platform: the only boundary between the core and macOS.

use crate::{Sample, Unavailable, Value};

/// The only way the core reaches macOS.
///
/// The app wires in the real Platform. Tests use [`FakePlatform`], which
/// replays recorded Samples.
pub trait Platform {
    /// Takes one Sample of every metric at this moment.
    fn sample(&mut self) -> Sample;

    /// Whether the next Samples read Wi-Fi details. Reading them costs CPU
    /// time, so the UI asks for them only while it shows the Network page.
    /// A Platform that does not need to save that time ignores this.
    fn watch_wifi(&mut self, _watch: bool) {}

    /// Asks macOS for Location permission, which the Wi-Fi network name
    /// needs. macOS shows its dialog if the user was never asked. The core
    /// calls it only after the user opens the network-name section.
    fn request_location_permission(&mut self);
}

/// A Platform that replays recorded Samples in order, and records every time
/// it is asked for Location permission.
pub struct FakePlatform {
    samples: std::vec::IntoIter<Sample>,
    /// Whether replayed Samples keep their Wi-Fi details: only while they
    /// are watched, as the real Platform reads them only then.
    watching_wifi: bool,
    location_requests: usize,
}

impl FakePlatform {
    pub fn new(samples: Vec<Sample>) -> Self {
        Self {
            samples: samples.into_iter(),
            watching_wifi: false,
            location_requests: 0,
        }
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
        sample
    }

    fn watch_wifi(&mut self, watch: bool) {
        self.watching_wifi = watch;
    }

    fn request_location_permission(&mut self) {
        self.location_requests += 1;
    }
}
