//! Reads the Mac's memory from macOS: page counts from the VM statistics,
//! and swap and memory pressure from sysctl. All of them work without root
//! (checked on macOS 27.3).

use std::ffi::{CStr, c_int};
use std::io;
use std::mem::{self, MaybeUninit, size_of};
use std::ptr;
use std::time::Instant;

use chibechi_core::{Memory, MemoryPressure, Unavailable, Value};
use mach2::kern_return::KERN_SUCCESS;
use mach2::port::mach_port_t;
use mach2::vm_page_size::vm_kernel_page_size;

/// Reads the Mac's memory. Between Samples it keeps the count of pages
/// swapped so far, to measure swap activity since then.
pub(super) struct MemoryReader {
    /// The size of the pages the VM statistics count (16 KB on Apple
    /// Silicon).
    page_bytes: f64,
    /// All the memory in the Mac, which never changes while it runs.
    physical_bytes: Value<f64>,
    /// When the previous Sample was read, and how many pages had been
    /// swapped out and in by then.
    previous_swaps: Option<(Instant, u64)>,
}

impl MemoryReader {
    pub(super) fn new() -> Self {
        Self {
            // SAFETY: macOS sets `vm_kernel_page_size` before `main` runs and
            // never changes it.
            page_bytes: unsafe { vm_kernel_page_size } as f64,
            physical_bytes: match sysctl::<u64>(c"hw.memsize") {
                Ok(bytes) => Value::Available(bytes as f64),
                Err(reason) => Value::Unavailable(reason),
            },
            previous_swaps: None,
        }
    }

    /// The Mac's memory now, through the `host` port.
    pub(super) fn read(&mut self, host: mach_port_t) -> Memory {
        let mut memory = Memory {
            physical_bytes: self.physical_bytes.clone(),
            swap_used_bytes: match sysctl::<libc::xsw_usage>(c"vm.swapusage") {
                Ok(swap) => Value::Available(swap.xsu_used as f64),
                Err(reason) => Value::Unavailable(reason),
            },
            pressure: pressure(),
            ..Memory::default()
        };
        let stats = match vm_statistics(host) {
            Ok(stats) => stats,
            Err(reason) => {
                self.previous_swaps = None;
                let unavailable = || Value::Unavailable(reason.clone());
                memory.app_bytes = unavailable();
                memory.wired_bytes = unavailable();
                memory.compressed_bytes = unavailable();
                memory.cached_files_bytes = unavailable();
                memory.swap_bytes_per_second = unavailable();
                return memory;
            }
        };
        let bytes = |pages: u32| Value::Available(f64::from(pages) * self.page_bytes);
        // The categories of Activity Monitor. Purgeable pages hold data an
        // App can rebuild, so macOS counts them as cached, not as App memory.
        memory.app_bytes = bytes(
            stats
                .internal_page_count
                .saturating_sub(stats.purgeable_count),
        );
        memory.wired_bytes = bytes(stats.wire_count);
        memory.compressed_bytes = bytes(stats.compressor_page_count);
        memory.cached_files_bytes = bytes(
            stats
                .external_page_count
                .saturating_add(stats.purgeable_count),
        );
        memory.swap_bytes_per_second = self.swap_bytes_per_second(stats.swapins + stats.swapouts);
        memory
    }

    /// Bytes swapped each second since the previous Sample, given the pages
    /// swapped since the Mac started.
    fn swap_bytes_per_second(&mut self, swaps: u64) -> Value<f64> {
        let now = Instant::now();
        match self.previous_swaps.replace((now, swaps)) {
            Some((then, earlier)) if swaps >= earlier && now > then => {
                let seconds = now.duration_since(then).as_secs_f64();
                Value::Available((swaps - earlier) as f64 * self.page_bytes / seconds)
            }
            _ => Value::Unavailable(Unavailable::NeedsEarlierSample),
        }
    }
}

/// macOS's memory pressure, which it gives as a `dispatch` memory pressure
/// level: 1 normal, 2 warning, 4 critical.
fn pressure() -> Value<MemoryPressure> {
    match sysctl::<c_int>(c"kern.memorystatus_vm_pressure_level") {
        Ok(1) => Value::Available(MemoryPressure::Normal),
        Ok(2) => Value::Available(MemoryPressure::Warning),
        Ok(4) => Value::Available(MemoryPressure::Critical),
        Ok(level) => Value::Unavailable(Unavailable::MacOsError(format!(
            "unknown memory pressure level {level}"
        ))),
        Err(reason) => Value::Unavailable(reason),
    }
}

fn vm_statistics(host: mach_port_t) -> Result<libc::vm_statistics64, Unavailable> {
    // SAFETY: all zeros is a valid `vm_statistics64`.
    let mut stats: libc::vm_statistics64 = unsafe { mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: `stats` is a `vm_statistics64` and `count` is its size in
    // `integer_t` units, as HOST_VM_INFO64 expects.
    let result = unsafe {
        libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            (&raw mut stats).cast(),
            &mut count,
        )
    };
    if result != KERN_SUCCESS {
        return Err(Unavailable::MacOsError(format!(
            "host_statistics64 returned {result}"
        )));
    }
    Ok(stats)
}

/// Reads the sysctl `name`. `T` must be the plain C type macOS gives for it.
fn sysctl<T: Copy>(name: &CStr) -> Result<T, Unavailable> {
    let mut value = MaybeUninit::<T>::zeroed();
    let mut size = size_of::<T>();
    // SAFETY: `value` has `size` writable bytes, and no new value is set.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    let name = name.to_string_lossy();
    if result != 0 {
        let error = io::Error::last_os_error();
        return Err(Unavailable::MacOsError(format!("sysctl {name}: {error}")));
    }
    if size != size_of::<T>() {
        return Err(Unavailable::MacOsError(format!(
            "sysctl {name} gave {size} of {} bytes",
            size_of::<T>()
        )));
    }
    // SAFETY: sysctl filled every byte of `value`, with the type the caller
    // picked for `name`.
    Ok(unsafe { value.assume_init() })
}
