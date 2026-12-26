//! The real Platform: reads metrics from macOS and runs Process Actions.

mod actions;
mod battery;
mod cpu;
mod detail;
mod disk;
mod gpu;
pub mod helper;
mod host_names;
mod iokit;
mod ioreport;
mod launchd;
mod memory;
mod network;
mod processes;
mod sensors;
mod smc;
mod sockets;
mod thermal;

use std::net::IpAddr;
use std::time::SystemTime;

use chibechi_core::{
    ActionError, ActionTarget, DetailFields, HelperSockets, LaunchdDefinitions, Platform,
    ProcessAction, Sample, Timestamp, Value,
};
use chibechi_helper::Client;
use mach2::mach_init::mach_host_self;
use mach2::mach_port::mach_port_deallocate;
use mach2::port::mach_port_t;
use mach2::traps::mach_task_self;

use self::cpu::CpuReader;
use self::detail::DetailReader;
use self::disk::DiskReader;
use self::gpu::GpuReader;
use self::host_names::HostNames;
use self::launchd::DefinitionReads;
use self::memory::MemoryReader;
use self::network::NetworkReader;
use self::processes::ProcessReader;
use self::sensors::SensorReader;
use self::sockets::SocketReader;

/// The Platform that reads this Mac.
pub struct MacPlatform {
    host: mach_port_t,
    cpu: CpuReader,
    gpu: GpuReader,
    disk: DiskReader,
    sensors: SensorReader,
    processes: ProcessReader,
    memory: MemoryReader,
    network: NetworkReader,
    sockets: SocketReader,
    detail: DetailReader,
    launchd_definitions: DefinitionReads,
    host_names: HostNames,
    /// Asks the Helper to run Process Actions on Protected Processes. It
    /// reaches the Helper only at the first one.
    helper: Client,
}

impl MacPlatform {
    pub fn new() -> Self {
        Self {
            // SAFETY: no preconditions. The send right is released in `drop`.
            host: unsafe { mach_host_self() },
            cpu: CpuReader::new(),
            gpu: GpuReader::new(),
            disk: DiskReader::new(),
            sensors: SensorReader::new(),
            processes: ProcessReader::new(),
            memory: MemoryReader::new(),
            network: NetworkReader::new(),
            sockets: SocketReader::new(),
            detail: DetailReader::new(),
            launchd_definitions: DefinitionReads::default(),
            host_names: HostNames::new(),
            helper: Client::new(),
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
            gpu: self.gpu.read(),
            disk: self.disk.read(),
            sensors: self.sensors.read(),
            battery: battery::read(),
            processes: self.processes.read(),
            memory: self.memory.read(self.host),
            network: self.network.read(),
            thermal_state: thermal::read(),
            sockets: self.sockets.read(),
        }
    }

    fn process_detail(&mut self, target: ActionTarget) -> Option<DetailFields> {
        self.detail.read(target)
    }

    fn run_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        actions::run(target, action)
    }

    fn run_protected_action(
        &mut self,
        target: ActionTarget,
        action: ProcessAction,
    ) -> Result<(), ActionError> {
        self.helper.run_action(target, action)
    }

    fn quit_app(&mut self, target: ActionTarget) -> Result<(), ActionError> {
        actions::quit_app(target)
    }

    fn watch_wifi(&mut self, watch: bool) {
        self.network.watch_wifi(watch);
    }

    fn helper_sockets(&mut self) -> Value<HelperSockets> {
        self.sockets.read_through_helper()
    }

    fn read_launchd_definitions(&mut self) {
        self.launchd_definitions.start();
    }

    fn new_launchd_definitions(&mut self) -> Option<LaunchdDefinitions> {
        self.launchd_definitions.take_finished()
    }

    fn look_up_host_names(&mut self, on: bool) {
        self.host_names.look_up(on);
    }

    fn host_name(&mut self, address: IpAddr) -> Option<String> {
        self.host_names.name(address)
    }

    fn request_location_permission(&mut self) {
        self.network.request_location_permission();
    }

    fn watch_sockets(&mut self, watch: bool) {
        self.sockets.watch(watch);
    }
}
