//! How hot macOS says the Mac is: its thermal state. macOS slows the chip
//! down when it reads hot, so the Mac makes less heat.

use serde::{Deserialize, Serialize};

use crate::{Levels, Metric, Unit, Value};

/// How hot macOS says the Mac is, from `NSProcessInfo.thermalState`: the
/// signal macOS itself uses to decide when to slow the chip down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalState {
    /// The Mac is cool ("nominal").
    Nominal,
    /// A little warm. The fans may run, but the chip keeps its speed.
    Fair,
    /// Hot. macOS slows the chip down to cool it.
    Serious,
    /// Too hot. macOS slows the chip down a lot until it cools.
    Critical,
}

impl ThermalState {
    /// The value of [`THERMAL_STATE`] for `state`: the number of its Level.
    pub(crate) fn value(state: &Value<ThermalState>) -> Value<f64> {
        match state {
            Value::Available(ThermalState::Nominal | ThermalState::Fair) => Value::Available(0.0),
            Value::Available(ThermalState::Serious) => Value::Available(1.0),
            Value::Available(ThermalState::Critical) => Value::Available(2.0),
            Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
        }
    }
}

/// How hot macOS says the Mac is. Yellow and red are the states in which
/// macOS slows the chip down.
pub const THERMAL_STATE: Metric = Metric {
    name: "Thermal state",
    summary: "How hot macOS says the Mac is: green is fine, yellow and red mean macOS slows the \
        chip down to cool it.",
    explanation: "The chip warms up as it works. macOS watches its temperature Sensors and says \
        how hot the Mac is. Green: the Mac is cool or a little warm, and the fans may run. \
        Yellow: the Mac is hot, so macOS lowers the clock speed of the processor to make less \
        heat, and Apps get less done each second. Red: the Mac is too hot, and macOS slows it \
        down a lot until it cools. Keep the vents free, use the Mac on a hard, flat surface \
        and out of the sun, and quit Apps that work hard.",
    unit: Unit::Level,
    levels: Some(Levels {
        yellow_from: 1.0,
        red_from: 2.0,
        green_name: "Normal",
        yellow_name: "Hot",
        red_name: "Too hot",
    }),
};
