//! The real Platform: reads metrics from macOS and runs Process Actions.

mod actions;
mod detail;
pub mod helper;
mod host_names;
mod launchd;
mod processes;
mod sockets;

use std::net::IpAddr;
use std::time::SystemTime;

use chibechi_core::{
    ActionError, ActionTarget, Cpu, DetailFields, HelperSockets, LaunchdDefinitions, Platform,
    ProcessAction, Sample, Timestamp, Unavailable, Value,
};
use chibechi_helper::Client;
use mach2::kern_return::KERN_SUCCESS;
use mach2::mach_init::mach_host_self;
use mach2::mach_port::mach_port_deallocate;
use mach2::port::mach_port_t;
use mach2::traps::mach_task_self;

use self::detail::DetailReader;
use self::host_names::HostNames;
use self::launchd::DefinitionReads;
use self::processes::ProcessReader;
use self::sockets::SocketReader;

/// The Platform that reads this Mac.
pub struct MacPlatform {
    host: mach_port_t,
    /// CPU ticks from the previous Sample, to measure load since then.
    previous_ticks: Option<CpuTicks>,
    processes: ProcessReader,
    sockets: SocketReader,
    detail: DetailReader,
    /// Asks the Helper to run Process Actions on Protected Processes. It
    /// reaches the Helper only at the first one.
    helper: Client,
    launchd_definitions: DefinitionReads,
    host_names: HostNames,
}

impl MacPlatform {
    pub fn new() -> Self {
        Self {
            // SAFETY: no preconditions. The send right is released in `drop`.
            host: unsafe { mach_host_self() },
            previous_ticks: None,
            processes: ProcessReader::new(),
            sockets: SocketReader::new(),
            detail: DetailReader::new(),
            helper: Client::new(),
            launchd_definitions: DefinitionReads::default(),
            host_names: HostNames::new(),
        }
    }

    fn total_load_percent(&mut self) -> Value<f64> {
        let ticks = match cpu_ticks(self.host) {
            Ok(ticks) => ticks,
            Err(error) => {
                self.previous_ticks = None;
                return Value::Unavailable(error);
            }
        };
        match self.previous_ticks.replace(ticks) {
            Some(previous) => ticks.load_percent_since(previous),
            None => Value::Unavailable(Unavailable::NeedsEarlierSample),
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
            cpu: Cpu {
                total_load_percent: self.total_load_percent(),
            },
            processes: self.processes.read(),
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

    fn watch_sockets(&mut self, watch: bool) {
        self.sockets.watch(watch);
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
}

/// Time all cores together have spent in each CPU state since boot, in
/// ticks, indexed by `libc::CPU_STATE_*`.
#[derive(Clone, Copy)]
struct CpuTicks([libc::natural_t; libc::CPU_STATE_MAX as usize]);

impl CpuTicks {
    fn load_percent_since(self, earlier: CpuTicks) -> Value<f64> {
        // Each counter is 32-bit and wraps, so subtract with wrapping.
        let delta = |state: libc::c_int| {
            f64::from(self.0[state as usize].wrapping_sub(earlier.0[state as usize]))
        };
        let busy = delta(libc::CPU_STATE_USER)
            + delta(libc::CPU_STATE_SYSTEM)
            + delta(libc::CPU_STATE_NICE);
        let total = busy + delta(libc::CPU_STATE_IDLE);
        if total == 0.0 {
            return Value::Unavailable(Unavailable::NeedsEarlierSample);
        }
        Value::Available(busy / total * 100.0)
    }
}

fn cpu_ticks(host: mach_port_t) -> Result<CpuTicks, Unavailable> {
    let mut info = libc::host_cpu_load_info {
        cpu_ticks: [0; libc::CPU_STATE_MAX as usize],
    };
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    // SAFETY: `info` is a `host_cpu_load_info` and `count` is its size in
    // `integer_t` units, as HOST_CPU_LOAD_INFO expects.
    let result = unsafe {
        libc::host_statistics(
            host,
            libc::HOST_CPU_LOAD_INFO,
            (&raw mut info).cast(),
            &mut count,
        )
    };
    if result != KERN_SUCCESS {
        return Err(Unavailable::MacOsError(format!(
            "host_statistics returned {result}"
        )));
    }
    Ok(CpuTicks(info.cpu_ticks))
}
