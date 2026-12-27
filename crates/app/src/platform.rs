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
mod protected_traffic;
mod sensors;
mod smc;
mod sockets;
mod thermal;

use std::net::IpAddr;
use std::time::{Duration, SystemTime};

use chibechi_core::{
    ActionError, ActionTarget, DetailFields, HelperSockets, HelperTraffic, LaunchdDefinitions,
    Platform, ProcessAction, Sample, Timestamp, Value,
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
use self::protected_traffic::ProtectedTrafficReader;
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
    protected_traffic: ProtectedTrafficReader,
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
            protected_traffic: ProtectedTrafficReader::new(),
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

/// Hears how much CPU time the sampling thread spent on each part of a
/// Sample.
type Spent<'a> = Option<&'a mut dyn FnMut(&'static str, Duration)>;

impl MacPlatform {
    /// Takes a Sample like [`Platform::sample`], and calls `spent` with the
    /// CPU time this thread spent reading each part of it. For measuring what
    /// a Sample costs (`examples/sample_costs.rs`).
    pub fn sample_timed(&mut self, spent: &mut dyn FnMut(&'static str, Duration)) -> Sample {
        self.read(Some(spent))
    }

    fn read(&mut self, mut spent: Spent<'_>) -> Sample {
        let timestamp = Timestamp::from(SystemTime::now());
        let cpu = timed("CPU", &mut spent, || self.cpu.read(self.host));
        let gpu = timed("GPU", &mut spent, || self.gpu.read());
        let disk = timed("Disk", &mut spent, || self.disk.read());
        let sensors = timed("Sensors", &mut spent, || {
            self.sensors
                .read(cpu.power_watts.clone(), gpu.power_watts.clone())
        });
        Sample {
            timestamp,
            cpu,
            gpu,
            disk,
            sensors,
            battery: timed("Battery", &mut spent, battery::read),
            processes: timed("Processes", &mut spent, || self.processes.read(timestamp)),
            memory: timed("Memory", &mut spent, || self.memory.read(self.host)),
            network: timed("Network", &mut spent, || self.network.read()),
            thermal_state: timed("Thermal state", &mut spent, thermal::read),
            sockets: timed("Sockets", &mut spent, || self.sockets.read()),
        }
    }
}

/// Runs `read`, and tells `spent`, if there is one, how much CPU time this
/// thread spent in it.
fn timed<T>(part: &'static str, spent: &mut Spent<'_>, read: impl FnOnce() -> T) -> T {
    let Some(spent) = spent else {
        return read();
    };
    let started = thread_cpu_time();
    let value = read();
    spent(part, thread_cpu_time().saturating_sub(started));
    value
}

/// The CPU time this thread has used so far, user and system together.
pub fn thread_cpu_time() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid `timespec` to fill in.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

impl Platform for MacPlatform {
    fn sample(&mut self) -> Sample {
        self.read(None)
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

    fn watch_process_traffic(&mut self, watch: bool) {
        self.processes.watch_traffic(watch);
    }

    fn helper_sockets(&mut self) -> Value<HelperSockets> {
        self.sockets.read_through_helper()
    }

    fn helper_traffic(&mut self) -> Value<HelperTraffic> {
        self.protected_traffic.read()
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
