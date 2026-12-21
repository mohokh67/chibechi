//! The Platform: the only boundary between the core and macOS.

use crate::Sample;

/// The only way the core reaches macOS.
///
/// The app wires in the real Platform. Tests use [`FakePlatform`], which
/// replays recorded Samples.
pub trait Platform {
    /// Takes one Sample of every metric at this moment.
    fn sample(&mut self) -> Sample;
}

/// A Platform that replays recorded Samples in order.
pub struct FakePlatform {
    samples: std::vec::IntoIter<Sample>,
}

impl FakePlatform {
    pub fn new(samples: Vec<Sample>) -> Self {
        Self {
            samples: samples.into_iter(),
        }
    }
}

impl Platform for FakePlatform {
    /// Returns the next recorded Sample.
    ///
    /// # Panics
    ///
    /// Panics when every recorded Sample has been replayed.
    fn sample(&mut self) -> Sample {
        self.samples
            .next()
            .expect("the FakePlatform has replayed every recorded Sample")
    }
}
