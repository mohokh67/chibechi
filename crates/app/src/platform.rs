//! The real Platform: reads metrics from macOS and runs Process Actions.

mod actions;
mod battery;
mod cpu;
mod disk;
mod gpu;
mod iokit;
mod ioreport;
mod memory;
mod network;
mod processes;
mod sensors;
mod smc;

use std::time::SystemTime;

use chibechi_core::{
    ActionError, ActionTarget, Platform, ProcessAction, Sample, Sensors, Timestamp,
};
use mach2::mach_init::mach_host_self;
use mach2::mach_port::mach_port_deallocate;
use mach2::port::mach_port_t;
use mach2::traps::mach_task_self;

use self::cpu::CpuReader;
use self::disk::DiskReader;
use self::gpu::GpuReader;
use self::memory::MemoryReader;
use self::network::NetworkReader;
use self::processes::ProcessReader;
use self::sensors::SensorReader;

/// The Platform that reads this Mac.
pub struct MacPlatform {
    host: mach_port_t,
    cpu: CpuReader,
    gpu: GpuReader,
    disk: DiskReader,
    processes: ProcessReader,
    memory: MemoryReader,
    network: NetworkReader,
    sensors: SensorReader,
}

impl MacPlatform {
    pub fn new() -> Self {
        Self {
            // SAFETY: no preconditions. The send right is released in `drop`.
            host: unsafe { mach_host_self() },
            cpu: CpuReader::new(),
            gpu: GpuReader::new(),
            disk: DiskReader::new(),
            processes: ProcessReader::new(),
            memory: MemoryReader::new(),
            network: NetworkReader::new(),
            sensors: SensorReader::new(),
        }
    }
}

impl Default for MacPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MacPlatform {
    fn drop(&mut self) {
        // SAFETY: `host` is the send right taken in `new`, released once here.
        unsafe { mach_port_deallocate(mach_task_self(), self.host) };
    }
}

impl Platform for MacPlatform {
    fn sample(&mut self) -> Sample {
        let timestamp = Timestamp::from(SystemTime::now());
        let cpu = self.cpu.read(self.host);
        let gpu = self.gpu.read();
        // The CPU and GPU readers already subscribe to those energy
        // counters, so the Sensors reuse their power.
        let sensors = Sensors {
            cpu_power: cpu.power_watts.clone(),
            gpu_power: gpu.power_watts.clone(),
            ..self.sensors.read()
        };
        Sample {
            timestamp,
            cpu,
            gpu,
            disk: self.disk.read(),
            processes: self.processes.read(),
            memory: self.memory.read(self.host),
            network: self.network.read(),
            sensors,
            battery: battery::read(),
        }
    }

    fn run_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        actions::run(target, action)
    }

    fn quit_app(&mut self, target: ActionTarget) -> Result<(), ActionError> {
        actions::quit_app(target)
    }
}
