//! Reads every Sensor without root: temperatures, fan speeds and whole-Mac
//! power from the SMC, and CPU, GPU and memory power from IOReport.
//!
//! Apple does not document the SMC keys. ChiBeChi uses the key families that
//! open-source tools such as macmon and Stats use on Apple Silicon: `Tp` for
//! the CPU performance cores, `Te` for the efficiency cores, `Tg` for the GPU,
//! `TH0` for the SSD, `F<n>Ac` for fan speeds and `PSTR` for whole-Mac power.

use chibechi_core::{Sensors, Unavailable, Value};

use super::ioreport::{ChipPower, EnergyCounters};
use super::smc::{Key, Smc};

/// Reads every Sensor this Mac reports.
pub struct SensorReader {
    /// The SMC and the keys found on it, or why there is none.
    smc: Result<SmcSensors, Unavailable>,
    /// The chip's energy counters, if macOS gives any.
    energy: Option<EnergyCounters>,
}

impl SensorReader {
    pub fn new() -> Self {
        Self {
            smc: match Smc::open() {
                None => Err(Unavailable::NotReported),
                Some(Err(error)) => Err(Unavailable::MacOsError(error)),
                Some(Ok(smc)) => Ok(SmcSensors::find(smc)),
            },
            energy: EnergyCounters::new(),
        }
    }

    /// Reads every Sensor now.
    pub fn read(&mut self) -> Sensors {
        let ChipPower { cpu, gpu, memory } = match &mut self.energy {
            Some(energy) => energy.read(),
            None => ChipPower {
                cpu: Value::Unavailable(Unavailable::NotReported),
                gpu: Value::Unavailable(Unavailable::NotReported),
                memory: Value::Unavailable(Unavailable::NotReported),
            },
        };
        let smc = match &self.smc {
            Ok(smc) => smc.read(),
            Err(reason) => {
                let unavailable = || Value::Unavailable(reason.clone());
                Sensors {
                    chip_temperature: unavailable(),
                    performance_cores_temperature: unavailable(),
                    efficiency_cores_temperature: unavailable(),
                    gpu_temperature: unavailable(),
                    ssd_temperature: unavailable(),
                    fan_speeds: Value::Unavailable(reason.clone()),
                    system_power: unavailable(),
                    ..Sensors::default()
                }
            }
        };
        Sensors {
            cpu_power: cpu,
            gpu_power: gpu,
            memory_power: memory,
            ..smc
        }
    }
}

/// The SMC and the keys of each Sensor on it.
struct SmcSensors {
    smc: Smc,
    performance_cores: Vec<Key>,
    efficiency_cores: Vec<Key>,
    gpu: Vec<Key>,
    ssd: Vec<Key>,
    /// The speed key of each fan, `F0Ac` first.
    fans: Vec<Key>,
    /// The whole-Mac power key, if this Mac has it.
    system_power: Option<Key>,
}

const FAN_COUNT: Key = Key::new(b"FNum");
const SYSTEM_POWER: Key = Key::new(b"PSTR");

impl SmcSensors {
    /// Finds the keys of each Sensor. The SMC has about 2,000 keys, so this
    /// runs once.
    fn find(smc: Smc) -> Self {
        let mut sensors = Self {
            performance_cores: Vec::new(),
            efficiency_cores: Vec::new(),
            gpu: Vec::new(),
            ssd: Vec::new(),
            // Fan keys go from `F0Ac` to `F9Ac`.
            fans: (0..smc.read_u8(FAN_COUNT).unwrap_or(0).min(10))
                .map(|fan| Key::new(&[b'F', b'0' + fan, b'A', b'c']))
                .collect(),
            system_power: smc.is_float(SYSTEM_POWER).then_some(SYSTEM_POWER),
            smc,
        };
        for key in sensors.smc.keys() {
            let family = match key.name() {
                [b'T', b'p', ..] => &mut sensors.performance_cores,
                [b'T', b'e', ..] => &mut sensors.efficiency_cores,
                [b'T', b'g', ..] => &mut sensors.gpu,
                [b'T', b'H', b'0', _] => &mut sensors.ssd,
                _ => continue,
            };
            if sensors.smc.is_float(key) {
                family.push(key);
            }
        }
        sensors
    }

    fn read(&self) -> Sensors {
        let performance_cores = self.hottest(&self.performance_cores);
        let efficiency_cores = self.hottest(&self.efficiency_cores);
        let gpu = self.hottest(&self.gpu);
        // With no reading at all, the chip shows why the performance cores
        // have none.
        let chip = [&performance_cores, &efficiency_cores, &gpu]
            .into_iter()
            .filter_map(|value| value.available().copied())
            .reduce(f64::max)
            .map_or_else(|| performance_cores.clone(), Value::Available);

        Sensors {
            chip_temperature: chip,
            performance_cores_temperature: performance_cores,
            efficiency_cores_temperature: efficiency_cores,
            gpu_temperature: gpu,
            ssd_temperature: self.hottest(&self.ssd),
            fan_speeds: self.fan_speeds(),
            system_power: match self.system_power {
                None => Value::Unavailable(Unavailable::NotReported),
                Some(key) => self.read_f32(key, |watts| watts >= 0.0),
            },
            ..Sensors::default()
        }
    }

    /// The hottest reading among `keys`, in °C.
    fn hottest(&self, keys: &[Key]) -> Value<f64> {
        if keys.is_empty() {
            return Value::Unavailable(Unavailable::NotReported);
        }
        keys.iter()
            .filter_map(|&key| {
                self.read_f32(key, plausible_temperature)
                    .available()
                    .copied()
            })
            .reduce(f64::max)
            .map_or_else(
                || smc_error("the SMC gave no temperature"),
                Value::Available,
            )
    }

    fn fan_speeds(&self) -> Value<Vec<f64>> {
        self.fans
            .iter()
            .map(|&key| self.read_f32(key, |rpm| rpm >= 0.0))
            .map(|speed| match speed {
                Value::Available(rpm) => Ok(rpm),
                Value::Unavailable(reason) => Err(reason),
            })
            .collect::<Result<_, _>>()
            .map_or_else(Value::Unavailable, Value::Available)
    }

    /// The value of a float key, if the SMC gives it and `valid` accepts it.
    fn read_f32(&self, key: Key, valid: impl Fn(f64) -> bool) -> Value<f64> {
        match self.smc.read_f32(key).map(f64::from) {
            Some(value) if valid(value) => Value::Available(value),
            _ => smc_error("the SMC gave no reading"),
        }
    }
}

/// Whether `celsius` can be a real reading. Keys of missing sensors read 0.
fn plausible_temperature(celsius: f64) -> bool {
    celsius > 0.0 && celsius < 150.0
}

fn smc_error(error: &str) -> Value<f64> {
    Value::Unavailable(Unavailable::MacOsError(error.into()))
}
