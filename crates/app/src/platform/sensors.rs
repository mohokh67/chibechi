//! Reads every Sensor without root: temperatures, fan speeds and whole-Mac
//! power from the SMC, and memory power from IOReport. CPU and GPU power come
//! from the CPU and GPU readers, which read the same IOReport counters.
//!
//! Apple does not document the SMC keys. ChiBeChi uses the key families that
//! open-source tools such as macmon and Stats use on Apple Silicon: `Tp` for
//! the CPU performance cores, `Te` for the efficiency cores, `Tg` for the GPU,
//! `TH0` for the SSD, `F<n>Ac` for fan speeds and `PSTR` for whole-Mac power.
//!
//! One read asks the SMC for about 55 keys, one call each. So while no page
//! shows them all ([`SensorReader::watch`]), they are read only once in
//! [`IDLE_READ_INTERVAL`], and the Samples in between keep that read's values
//! and say so (`Sensors::slow_read_at`).

use std::time::Instant;

use chibechi_core::{IDLE_READ_INTERVAL, Sensors, Timestamp, Unavailable, Value, read_is_due};

use super::ioreport::MemoryEnergy;
use super::smc::{FloatKey, Key, Smc};

/// Reads every Sensor this Mac reports.
pub struct SensorReader {
    /// The SMC and the keys found on it, or why there is none.
    smc: Result<SmcSensors, Unavailable>,
    /// The memory's energy counters, if macOS gives any.
    memory: Option<MemoryEnergy>,
    /// Whether every Sample reads the Sensors.
    watched: bool,
    /// The newest read, without the CPU and GPU power, and when it was made.
    newest: Option<(Sensors, Instant)>,
}

impl SensorReader {
    pub fn new() -> Self {
        Self {
            smc: match Smc::open() {
                None => Err(Unavailable::NotReported),
                Some(Err(error)) => Err(Unavailable::MacOsError(error)),
                Some(Ok(smc)) => Ok(SmcSensors::find(smc)),
            },
            memory: MemoryEnergy::new(),
            watched: false,
            newest: None,
        }
    }

    /// Whether every Sample reads the Sensors, for a page that shows them.
    pub fn watch(&mut self, watch: bool) {
        self.watched = watch;
    }

    /// Every Sensor for the Sample at `timestamp`: read now, or kept from an
    /// earlier read. `cpu_power` and `gpu_power` are what the CPU and GPU
    /// readers measured for this Sample.
    pub fn read(
        &mut self,
        timestamp: Timestamp,
        cpu_power: Value<f64>,
        gpu_power: Value<f64>,
    ) -> Sensors {
        let now = Instant::now();
        let (sensors, read_at) = match self.newest.take() {
            Some((sensors, read_at)) if self.stands(&sensors, read_at, now) => (sensors, read_at),
            _ => {
                let sensors = Sensors {
                    slow_read_at: Some(timestamp),
                    ..self.read_now()
                };
                (sensors, now)
            }
        };
        self.newest = Some((sensors.clone(), read_at));
        Sensors {
            cpu_power,
            gpu_power,
            slow_read_at: sensors.slow_read_at.filter(|_| !self.watched),
            ..sensors
        }
    }

    /// Whether the Sample at `now` keeps the `sensors` read at `read_at`.
    fn stands(&self, sensors: &Sensors, read_at: Instant, now: Instant) -> bool {
        // Memory power needs two reads, so the second comes soon.
        let complete = sensors.memory_power != Value::Unavailable(Unavailable::NeedsEarlierSample);
        let due = read_is_due(now.duration_since(read_at), IDLE_READ_INTERVAL);
        !self.watched && complete && !due
    }

    /// Reads every Sensor but the CPU and GPU power.
    fn read_now(&mut self) -> Sensors {
        let memory_power = match &mut self.memory {
            Some(memory) => memory.read(),
            None => Value::Unavailable(Unavailable::NotReported),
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
            memory_power,
            ..smc
        }
    }
}

/// The SMC and the keys of each Sensor on it.
struct SmcSensors {
    smc: Smc,
    performance_cores: Vec<FloatKey>,
    efficiency_cores: Vec<FloatKey>,
    gpu: Vec<FloatKey>,
    ssd: Vec<FloatKey>,
    /// The speed key of each fan, `F0Ac` first, or `None` for a fan whose
    /// key holds no float.
    fans: Vec<Option<FloatKey>>,
    /// The whole-Mac power key, if this Mac has it.
    system_power: Option<FloatKey>,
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
                .map(|fan| smc.float_key(Key::new(&[b'F', b'0' + fan, b'A', b'c'])))
                .collect(),
            system_power: smc.float_key(SYSTEM_POWER),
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
            family.extend(sensors.smc.float_key(key));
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
    fn hottest(&self, keys: &[FloatKey]) -> Value<f64> {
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
            .map(|&key| match key {
                Some(key) => self.read_f32(key, |rpm| rpm >= 0.0),
                None => smc_error("the SMC gave no reading"),
            })
            .map(|speed| match speed {
                Value::Available(rpm) => Ok(rpm),
                Value::Unavailable(reason) => Err(reason),
            })
            .collect::<Result<_, _>>()
            .map_or_else(Value::Unavailable, Value::Available)
    }

    /// The value of a float key, if the SMC gives it and `valid` accepts it.
    fn read_f32(&self, key: FloatKey, valid: impl Fn(f64) -> bool) -> Value<f64> {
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
