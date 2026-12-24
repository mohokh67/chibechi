//! The real Platform: reads metrics from macOS.

mod cpu;
mod processes;

use std::time::SystemTime;

use chibechi_core::{Platform, Sample, Timestamp};
use mach2::mach_init::mach_host_self;
use mach2::mach_port::mach_port_deallocate;
use mach2::port::mach_port_t;
use mach2::traps::mach_task_self;

use self::cpu::CpuReader;
use self::processes::ProcessReader;

/// The Platform that reads this Mac.
pub struct MacPlatform {
    host: mach_port_t,
    cpu: CpuReader,
    processes: ProcessReader,
}

impl MacPlatform {
    pub fn new() -> Self {
        Self {
            // SAFETY: no preconditions. The send right is released in `drop`.
            host: unsafe { mach_host_self() },
            cpu: CpuReader::new(),
            processes: ProcessReader::new(),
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
        Sample {
            timestamp: Timestamp::from(SystemTime::now()),
            cpu: self.cpu.read(self.host),
            processes: self.processes.read(),
        }
    }
}
