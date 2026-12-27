//! Sensors and the battery: the readings a Sample keeps, the Metric of each
//! one, and the Monitor queries the Sensors page shows. Sensors are
//! read-only: ChiBeChi never changes a hardware setting.

use serde::{Deserialize, Serialize};

use crate::gpu::GPU_POWER;
use crate::{
    Levels, Metric, Monitor, Platform, Point, QueryError, SampleReader, TimeRange, Timestamp,
    Unavailable, Unit, Value,
};

/// Temperatures, fan speeds and power draw at one moment.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sensors {
    /// The hottest point of the chip's CPU and GPU, in °C.
    pub chip_temperature: Value<f64>,
    /// The hottest CPU performance core, in °C.
    pub performance_cores_temperature: Value<f64>,
    /// The hottest CPU efficiency core, in °C.
    pub efficiency_cores_temperature: Value<f64>,
    /// The hottest point of the GPU, in °C.
    pub gpu_temperature: Value<f64>,
    /// The hottest point of the internal SSD, in °C.
    pub ssd_temperature: Value<f64>,
    /// The speed of each fan in rpm. Empty on a Mac without fans.
    pub fan_speeds: Value<Vec<f64>>,
    /// Power the CPU draws, in watts.
    pub cpu_power: Value<f64>,
    /// Power the GPU draws, in watts.
    pub gpu_power: Value<f64>,
    /// Power the memory draws, in watts.
    pub memory_power: Value<f64>,
    /// Power the whole Mac draws, in watts.
    pub system_power: Value<f64>,
    /// Set while the Sensors page is closed, when ChiBeChi reads the Sensors
    /// only once in [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL) and
    /// keeps that read's values until the next one: the timestamp of the
    /// Sample that read them. CPU and GPU power are read for every Sample all
    /// the same. `None` when this Sample read every value.
    pub slow_read_at: Option<Timestamp>,
}

impl Sensors {
    /// Whether the Sensors were read for the Sample at `timestamp`, not kept
    /// from an earlier read ([`Sensors::slow_read_at`]).
    pub(crate) fn read_for(&self, timestamp: Timestamp) -> bool {
        self.slow_read_at.is_none_or(|read_at| read_at == timestamp)
    }
}

/// The battery's details at one moment.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Battery {
    /// How full the battery is, from 0 to 100 percent.
    pub charge_percent: Value<f64>,
    /// How much charge the battery holds now compared with when it was new,
    /// in percent.
    pub health_percent: Value<f64>,
    /// How many full charge cycles the battery has used.
    pub cycle_count: Value<f64>,
    /// The most power the connected charger gives, in watts.
    pub charger_watts: Value<f64>,
    /// How long the battery lasts at the current use, in minutes.
    pub time_left_minutes: Value<f64>,
    /// The battery's temperature, in °C.
    pub temperature: Value<f64>,
}

/// A Sensor: a temperature, a fan speed, or the power draw of one component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sensor {
    ChipTemperature,
    PerformanceCoresTemperature,
    EfficiencyCoresTemperature,
    GpuTemperature,
    SsdTemperature,
    /// The speed of one fan, counted from 0.
    FanSpeed(usize),
    CpuPower,
    GpuPower,
    MemoryPower,
    SystemPower,
}

impl Sensor {
    /// Every temperature Sensor, in the order the Sensors page shows them.
    pub const TEMPERATURES: [Sensor; 5] = [
        Sensor::ChipTemperature,
        Sensor::PerformanceCoresTemperature,
        Sensor::EfficiencyCoresTemperature,
        Sensor::GpuTemperature,
        Sensor::SsdTemperature,
    ];

    /// Every power Sensor, in the order the Sensors page shows them.
    pub const POWER: [Sensor; 4] = [
        Sensor::CpuPower,
        Sensor::GpuPower,
        Sensor::MemoryPower,
        Sensor::SystemPower,
    ];

    /// What this Sensor means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            Sensor::ChipTemperature => &CHIP_TEMPERATURE,
            Sensor::PerformanceCoresTemperature => &PERFORMANCE_CORES_TEMPERATURE,
            Sensor::EfficiencyCoresTemperature => &EFFICIENCY_CORES_TEMPERATURE,
            Sensor::GpuTemperature => &GPU_TEMPERATURE,
            Sensor::SsdTemperature => &SSD_TEMPERATURE,
            Sensor::FanSpeed(_) => &FAN_SPEED,
            Sensor::CpuPower => &CPU_POWER,
            Sensor::GpuPower => &GPU_POWER,
            Sensor::MemoryPower => &MEMORY_POWER,
            Sensor::SystemPower => &SYSTEM_POWER,
        }
    }

    pub(crate) fn value(self, sensors: &Sensors) -> Value<f64> {
        match self {
            Sensor::ChipTemperature => sensors.chip_temperature.clone(),
            Sensor::PerformanceCoresTemperature => sensors.performance_cores_temperature.clone(),
            Sensor::EfficiencyCoresTemperature => sensors.efficiency_cores_temperature.clone(),
            Sensor::GpuTemperature => sensors.gpu_temperature.clone(),
            Sensor::SsdTemperature => sensors.ssd_temperature.clone(),
            Sensor::FanSpeed(fan) => match &sensors.fan_speeds {
                Value::Available(speeds) => speeds
                    .get(fan)
                    .map_or(Value::Unavailable(Unavailable::NotReported), |speed| {
                        Value::Available(*speed)
                    }),
                Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
            },
            Sensor::CpuPower => sensors.cpu_power.clone(),
            Sensor::GpuPower => sensors.gpu_power.clone(),
            Sensor::MemoryPower => sensors.memory_power.clone(),
            Sensor::SystemPower => sensors.system_power.clone(),
        }
    }
}

/// One detail of the battery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BatteryDetail {
    Charge,
    Health,
    CycleCount,
    ChargerPower,
    TimeLeft,
    Temperature,
}

impl BatteryDetail {
    /// Every battery detail, in the order the Sensors page shows them.
    pub const ALL: [BatteryDetail; 6] = [
        BatteryDetail::Charge,
        BatteryDetail::TimeLeft,
        BatteryDetail::Health,
        BatteryDetail::CycleCount,
        BatteryDetail::ChargerPower,
        BatteryDetail::Temperature,
    ];

    /// What this detail means and how its values are written.
    pub fn metric(self) -> &'static Metric {
        match self {
            BatteryDetail::Charge => &BATTERY_CHARGE,
            BatteryDetail::Health => &BATTERY_HEALTH,
            BatteryDetail::CycleCount => &BATTERY_CYCLE_COUNT,
            BatteryDetail::ChargerPower => &CHARGER_POWER,
            BatteryDetail::TimeLeft => &BATTERY_TIME_LEFT,
            BatteryDetail::Temperature => &BATTERY_TEMPERATURE,
        }
    }

    fn value(self, battery: &Battery) -> Value<f64> {
        match self {
            BatteryDetail::Charge => battery.charge_percent.clone(),
            BatteryDetail::Health => battery.health_percent.clone(),
            BatteryDetail::CycleCount => battery.cycle_count.clone(),
            BatteryDetail::ChargerPower => battery.charger_watts.clone(),
            BatteryDetail::TimeLeft => battery.time_left_minutes.clone(),
            BatteryDetail::Temperature => battery.temperature.clone(),
        }
    }
}

impl<P: Platform> Monitor<P> {
    /// Whether each of the next Samples reads the Sensors. The UI turns it
    /// on only while it shows the Sensors page, because reading them costs
    /// CPU time. While it is off, they are read once in
    /// [`IDLE_READ_INTERVAL`](crate::IDLE_READ_INTERVAL)
    /// ([`Sensors::slow_read_at`]).
    pub fn watch_sensors(&mut self, watch: bool) {
        self.change_readers(move |readers| readers.sample_reader.watch_sensors(watch));
    }

    /// The readings of `sensor` over `range`, oldest point first. A Sample
    /// that kept an earlier read gives that read's value, so the line has a
    /// step at each read and never a value nobody measured.
    pub fn sensor(&self, sensor: Sensor, range: TimeRange) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| sensor.value(&sample.sensors))
    }

    /// How many fans the newest Sample found. 0 means this Mac has no fans.
    pub fn fan_count(&self) -> Value<usize> {
        match self.newest().map(|sample| &sample.sensors.fan_speeds) {
            Some(Value::Available(speeds)) => Value::Available(speeds.len()),
            Some(Value::Unavailable(reason)) => Value::Unavailable(reason.clone()),
            None => Value::default(),
        }
    }

    /// One battery detail over `range`, oldest point first. On a Mac without
    /// a battery every point is unavailable because of that.
    pub fn battery(
        &self,
        detail: BatteryDetail,
        range: TimeRange,
    ) -> Result<Vec<Point>, QueryError> {
        self.series(range, |sample| match &sample.battery {
            Value::Available(battery) => detail.value(battery),
            Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
        })
    }
}

/// Levels for the chip, its CPU cores and its GPU.
const CHIP_LEVELS: Levels = Levels {
    yellow_from: 80.0,
    red_from: 95.0,
    green_name: "Normal",
    yellow_name: "Warm",
    red_name: "Hot",
};

/// Levels for the power one part of the chip draws.
const CHIP_POWER_LEVELS: Levels = Levels {
    yellow_from: 15.0,
    red_from: 30.0,
    green_name: "Light",
    yellow_name: "Heavy",
    red_name: "Very heavy",
};

/// The hottest point of the chip's CPU and GPU.
const CHIP_TEMPERATURE: Metric = Metric {
    name: "Chip temperature",
    summary: "How hot the hottest part of the Mac's chip is right now.",
    explanation: "The chip holds the CPU, the GPU and more, and it warms up as it works. \
        ChiBeChi shows the hottest of its many temperature Sensors. Under about 80°C is \
        normal. Under heavy work the chip can reach 90°C or more, which is safe. Near 100°C \
        the Mac slows the chip down to cool it, so Apps can feel slower. If the chip stays \
        hot while the Mac does little, look for a Process that uses a lot of CPU or GPU.",
    unit: Unit::Celsius,
    levels: Some(CHIP_LEVELS),
};

/// The hottest CPU performance core.
const PERFORMANCE_CORES_TEMPERATURE: Metric = Metric {
    name: "Performance cores temperature",
    summary: "How hot the hottest of the CPU's fast cores is right now.",
    explanation: "The CPU has fast performance cores for heavy work and slower efficiency \
        cores for light work. This is the hottest performance core. They warm up quickly \
        when an App works hard and cool down quickly after. Near 100°C the Mac slows them \
        down to cool them.",
    unit: Unit::Celsius,
    levels: Some(CHIP_LEVELS),
};

/// The hottest CPU efficiency core.
const EFFICIENCY_CORES_TEMPERATURE: Metric = Metric {
    name: "Efficiency cores temperature",
    summary: "How hot the hottest of the CPU's energy-saving cores is right now.",
    explanation: "The CPU has slower efficiency cores that do background and light work with \
        little energy. This is the hottest efficiency core. They usually stay cooler than \
        the performance cores. Near 100°C the Mac slows them down to cool them.",
    unit: Unit::Celsius,
    levels: Some(CHIP_LEVELS),
};

/// The hottest point of the GPU.
const GPU_TEMPERATURE: Metric = Metric {
    name: "GPU temperature",
    summary: "How hot the hottest part of the GPU (graphics processor) is right now.",
    explanation: "The GPU draws the screen and runs games, video effects and machine learning. \
        It warms up when it works hard. Near 100°C the Mac slows it down to cool it, so \
        games and video Apps can stutter.",
    unit: Unit::Celsius,
    levels: Some(CHIP_LEVELS),
};

/// The hottest point of the internal SSD.
const SSD_TEMPERATURE: Metric = Metric {
    name: "SSD temperature",
    summary: "How hot the Mac's internal SSD (storage drive) is right now.",
    explanation: "The SSD keeps your files and Apps. It warms up when Apps read or write a lot \
        of data, for example while copying big files. Above about 70°C an SSD slows down to \
        protect itself, so copying and opening files can take longer.",
    unit: Unit::Celsius,
    levels: Some(Levels {
        yellow_from: 60.0,
        red_from: 70.0,
        green_name: "Normal",
        yellow_name: "Warm",
        red_name: "Hot",
    }),
};

/// The speed of one fan.
const FAN_SPEED: Metric = Metric {
    name: "Fan speed",
    summary: "How fast this fan spins, in revolutions per minute.",
    explanation: "The fan pulls air through the Mac to cool the chip. It runs slowly and quietly \
        when the Mac is cool, and speeds up when the chip gets hot. Most Mac fans rest at \
        about 1,000 to 1,500 rpm and reach about 5,000 rpm at full speed, which you can \
        hear. A fan that stays fast means the Mac works hard for a long time.",
    unit: Unit::Rpm,
    levels: Some(Levels {
        yellow_from: 3000.0,
        red_from: 4500.0,
        green_name: "Quiet",
        yellow_name: "Audible",
        red_name: "Loud",
    }),
};

/// Power the CPU draws.
const CPU_POWER: Metric = Metric {
    name: "CPU power",
    summary: "How much electrical power the CPU uses right now, in watts.",
    explanation: "The more work the CPU does, the more power it uses and the warmer the Mac \
        gets. On a laptop, more power also empties the battery faster. A resting CPU uses \
        well under 1 W. Heavy work can take 15 W or more.",
    unit: Unit::Watts { full_scale: 40 },
    levels: Some(CHIP_POWER_LEVELS),
};

/// Power the memory draws.
const MEMORY_POWER: Metric = Metric {
    name: "Memory power",
    summary: "How much electrical power the memory (RAM) uses right now, in watts.",
    explanation: "Memory holds what Apps are working on right now. It uses more power when \
        Apps move a lot of data, for example during video editing or big builds. It \
        usually uses much less power than the CPU or GPU.",
    unit: Unit::Watts { full_scale: 10 },
    levels: Some(Levels {
        yellow_from: 3.0,
        red_from: 6.0,
        green_name: "Light",
        yellow_name: "Heavy",
        red_name: "Very heavy",
    }),
};

/// Power the whole Mac draws.
const SYSTEM_POWER: Metric = Metric {
    name: "Whole Mac power",
    summary: "How much electrical power the whole Mac uses right now, in watts.",
    explanation: "This is everything together: the chip, memory, storage, screen, speakers and \
        anything plugged in that takes power from the Mac. A resting Mac uses a few watts. \
        Heavy work makes it use much more, which makes it warmer and, on a laptop, empties \
        the battery faster.",
    unit: Unit::Watts { full_scale: 100 },
    levels: Some(Levels {
        yellow_from: 40.0,
        red_from: 70.0,
        green_name: "Light",
        yellow_name: "Heavy",
        red_name: "Very heavy",
    }),
};

/// How full the battery is.
const BATTERY_CHARGE: Metric = Metric {
    name: "Battery charge",
    summary: "How full the battery is, from 0% (empty) to 100% (full).",
    explanation: "This is how much charge is left in the battery. Under 20% the battery is low, \
        so plug in the charger soon. Under 10% the Mac can go to sleep on its own to save \
        your work.",
    unit: Unit::WholePercent,
    levels: Some(Levels {
        yellow_from: 20.0,
        red_from: 10.0,
        green_name: "Good",
        yellow_name: "Low",
        red_name: "Very low",
    }),
};

/// How much charge the battery holds compared with when it was new.
const BATTERY_HEALTH: Metric = Metric {
    name: "Battery health",
    summary: "How much charge the battery can hold now, compared with when it was new.",
    explanation: "Every battery slowly holds less charge as it ages, so a full charge lasts a \
        little shorter each year. macOS calls this the maximum capacity. At 80% or more the \
        battery is normal. Under 80% macOS recommends a battery service.",
    unit: Unit::WholePercent,
    levels: Some(Levels {
        yellow_from: 80.0,
        red_from: 70.0,
        green_name: "Normal",
        yellow_name: "Service recommended",
        red_name: "Worn out",
    }),
};

/// How many full charge cycles the battery has used.
const BATTERY_CYCLE_COUNT: Metric = Metric {
    name: "Cycle count",
    summary: "How many times the battery has used up a full charge, in total.",
    explanation: "One cycle is using 100% of the battery's charge, in one go or in parts, such \
        as 50% one day and 50% the next. Apple rates its Mac batteries for 1,000 cycles. \
        After that the battery still works, but it holds less charge.",
    unit: Unit::Count,
    levels: Some(Levels {
        yellow_from: 800.0,
        red_from: 1000.0,
        green_name: "Normal",
        yellow_name: "Aging",
        red_name: "Past its rated life",
    }),
};

/// The most power the connected charger gives.
const CHARGER_POWER: Metric = Metric {
    name: "Charger power",
    summary: "The most power the connected charger can give, in watts.",
    explanation: "A stronger charger charges the battery faster. Mac laptops come with \
        chargers of 30 W or more. A weaker charger, such as a phone charger, charges very \
        slowly and may not keep up while the Mac works hard.",
    unit: Unit::Watts { full_scale: 140 },
    levels: Some(Levels {
        yellow_from: 30.0,
        red_from: 15.0,
        green_name: "Normal",
        yellow_name: "Slow",
        red_name: "Very slow",
    }),
};

/// How long the battery lasts at the current use.
const BATTERY_TIME_LEFT: Metric = Metric {
    name: "Time left",
    summary: "How long the battery lasts if you keep using the Mac like now, in hours and minutes.",
    explanation: "macOS estimates this from the charge left and how much power the Mac uses \
        right now, so it changes when you start or stop heavy work. It shows only while the \
        Mac runs on its battery.",
    unit: Unit::Minutes,
    levels: Some(Levels {
        yellow_from: 60.0,
        red_from: 15.0,
        green_name: "Plenty",
        yellow_name: "Low",
        red_name: "Very low",
    }),
};

/// The battery's temperature.
const BATTERY_TEMPERATURE: Metric = Metric {
    name: "Battery temperature",
    summary: "How warm the battery is right now.",
    explanation: "A battery warms up while it charges fast or while the Mac works hard. Heat \
        makes a battery age faster. Above about 35°C macOS can pause charging until the \
        battery cools down.",
    unit: Unit::Celsius,
    levels: Some(Levels {
        yellow_from: 35.0,
        red_from: 45.0,
        green_name: "Normal",
        yellow_name: "Warm",
        red_name: "Hot",
    }),
};
