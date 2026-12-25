//! The thermal state macOS reports, read without root.

use chibechi_core::{ThermalState, Unavailable, Value};
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState};

/// How hot macOS says the Mac is now: `NSProcessInfo.thermalState`, the
/// signal macOS itself uses to slow the chip down.
pub(super) fn read() -> Value<ThermalState> {
    // The sampling thread has no autorelease pool of its own.
    let state = autoreleasepool(|_| NSProcessInfo::processInfo().thermalState());
    match state {
        NSProcessInfoThermalState::Nominal => Value::Available(ThermalState::Nominal),
        NSProcessInfoThermalState::Fair => Value::Available(ThermalState::Fair),
        NSProcessInfoThermalState::Serious => Value::Available(ThermalState::Serious),
        NSProcessInfoThermalState::Critical => Value::Available(ThermalState::Critical),
        other => Value::Unavailable(Unavailable::MacOsError(format!(
            "unknown thermal state {}",
            other.0
        ))),
    }
}
