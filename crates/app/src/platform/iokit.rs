//! The IOKit calls the Platform uses, declared once.

use std::ffi::{c_char, c_void};

use core_foundation::base::CFTypeRef;
use core_foundation::dictionary::CFDictionaryRef;
use core_foundation::string::CFStringRef;
use mach2::kern_return::kern_return_t;
use mach2::port::mach_port_t;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    pub fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    /// Consumes `matching`.
    pub fn IOServiceGetMatchingService(
        main_port: mach_port_t,
        matching: *mut c_void,
    ) -> mach_port_t;
    pub fn IOServiceOpen(
        service: mach_port_t,
        owning_task: mach_port_t,
        connection_type: u32,
        connection: *mut mach_port_t,
    ) -> kern_return_t;
    pub fn IOServiceClose(connection: mach_port_t) -> kern_return_t;
    pub fn IOObjectRelease(object: mach_port_t) -> kern_return_t;
    pub fn IOConnectCallStructMethod(
        connection: mach_port_t,
        selector: u32,
        input: *const c_void,
        input_size: usize,
        output: *mut c_void,
        output_size: *mut usize,
    ) -> kern_return_t;
    /// Follows the Create rule.
    pub fn IORegistryEntryCreateCFProperty(
        entry: mach_port_t,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;

    /// Follows the Create rule.
    pub fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    /// Follows the Create rule.
    pub fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFTypeRef;
    /// Follows the Get rule.
    pub fn IOPSGetPowerSourceDescription(blob: CFTypeRef, source: CFTypeRef) -> CFDictionaryRef;
    /// Follows the Create rule. Null when no charger is connected.
    pub fn IOPSCopyExternalPowerAdapterDetails() -> CFDictionaryRef;
    /// Seconds, or -1 while macOS estimates, or -2 on a charger.
    pub fn IOPSGetTimeRemainingEstimate() -> f64;
}
