//! The real Platform: reads metrics from macOS and runs Process Actions.

mod actions;
pub mod app_icon;
mod battery;
mod cpu;
mod detail;
mod disk;
pub mod dock_icon;
mod gpu;
pub mod helper;
mod host_names;
mod iokit;
mod ioreport;
mod launchd;
mod memory;
mod network;
mod process_list;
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
    Platform, Process, ProcessAction, Sample, SampleReader, Timestamp, Value,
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

/// The Platform that reads this Mac. What it keeps here never takes part in
/// a Sample, so it answers while [`MacReader`] reads one.
pub struct MacPlatform {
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

/// Takes the Samples of this Mac.
pub struct MacReader {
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
}

impl Drop for MacReader {
    fn drop(&mut self) {
        // SAFETY: `host` is the send right taken in `new`, released once here.
        unsafe { mach_port_deallocate(mach_task_self(), self.host) };
    }
}

/// Hears of each part of a Sample as soon as it is read.
type Heard<'a> = Option<&'a mut dyn FnMut(&'static str)>;

impl MacReader {
    fn new() -> Self {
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
        }
    }

    /// Takes a Sample like [`SampleReader::sample`], and calls `part_read` with
    /// the name of each part right after reading it. For measuring what each
    /// part costs (`examples/sample_costs.rs`).
    pub fn sample_in_parts(&mut self, part_read: &mut dyn FnMut(&'static str)) -> Sample {
        self.read(Some(part_read))
    }

    fn read(&mut self, mut heard: Heard<'_>) -> Sample {
        let timestamp = Timestamp::from(SystemTime::now());
        let cpu = part("CPU", &mut heard, || self.cpu.read(self.host));
        let gpu = part("GPU", &mut heard, || self.gpu.read());
        let disk = part("Disk", &mut heard, || self.disk.read());
        let sensors = part("Sensors", &mut heard, || {
            self.sensors
                .read(timestamp, cpu.power_watts.clone(), gpu.power_watts.clone())
        });
        Sample {
            timestamp,
            cpu,
            gpu,
            disk,
            sensors,
            battery: part("Battery", &mut heard, battery::read),
            processes: part("Processes", &mut heard, || self.processes.read(timestamp)),
            memory: part("Memory", &mut heard, || self.memory.read(self.host)),
            network: part("Network", &mut heard, || self.network.read()),
            thermal_state: part("Thermal state", &mut heard, thermal::read),
            sockets: part("Sockets", &mut heard, || self.sockets.read()),
        }
    }
}

/// Runs `read`, then tells `heard`, if there is one, that `name` is read.
fn part<T>(name: &'static str, heard: &mut Heard<'_>, read: impl FnOnce() -> T) -> T {
    let value = read();
    if let Some(heard) = heard {
        heard(name);
    }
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
    type Reader = MacReader;

    fn reader(&mut self) -> MacReader {
        MacReader::new()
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
}

impl SampleReader for MacReader {
    fn sample(&mut self) -> Sample {
        self.read(None)
    }

    fn reuse_processes(&mut self, processes: Vec<Process>) {
        self.processes.reuse(processes);
    }

    fn expect_changes(&mut self) {
        self.processes.expect_changes();
    }

    fn watch_wifi(&mut self, watch: bool) {
        self.network.watch_wifi(watch);
    }

    fn watch_process_traffic(&mut self, watch: bool) {
        self.processes.watch_traffic(watch);
    }

    fn watch_sensors(&mut self, watch: bool) {
        self.sensors.watch(watch);
    }

    fn watch_processes(&mut self, watch: bool) {
        self.processes.watch(watch);
    }

    fn watch_sockets(&mut self, watch: bool) {
        self.sockets.watch(watch);
    }

    fn request_location_permission(&mut self) {
        self.network.request_location_permission();
    }

    fn helper_sockets(&mut self) -> Value<HelperSockets> {
        self.sockets.read_through_helper()
    }

    fn helper_traffic(&mut self) -> Value<HelperTraffic> {
        self.protected_traffic.read()
    }
}
