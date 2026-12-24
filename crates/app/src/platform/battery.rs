//! Reads the battery from macOS's power-source interface and the battery's
//! IORegistry entry. Both work without root. Read-only.
//!
//! A Mac without a battery (such as a Mac mini) still has a battery entry in
//! the IORegistry, with `BatteryInstalled = No` and zeros everywhere. So the
//! power-source list decides whether there is a battery, never that entry.

use chibechi_core::{Battery, Unavailable, Value};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType, kCFAllocatorDefault};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;

use super::iokit::{
    IOObjectRelease, IOPSCopyExternalPowerAdapterDetails, IOPSCopyPowerSourcesInfo,
    IOPSCopyPowerSourcesList, IOPSGetPowerSourceDescription, IOPSGetTimeRemainingEstimate,
    IORegistryEntryCreateCFProperty, IOServiceGetMatchingService, IOServiceMatching,
};

/// The battery's details, or why there are none.
pub fn read() -> Value<Battery> {
    // SAFETY: no preconditions. The result follows the Create rule.
    let info = unsafe { IOPSCopyPowerSourcesInfo() };
    if info.is_null() {
        return mac_os_error("IOPSCopyPowerSourcesInfo gave nothing");
    }
    // SAFETY: a non-null object that follows the Create rule.
    let info = unsafe { CFType::wrap_under_create_rule(info) };
    // SAFETY: `info` is the power-source blob the list call expects.
    let list = unsafe { IOPSCopyPowerSourcesList(info.as_CFTypeRef()) };
    if list.is_null() {
        return mac_os_error("IOPSCopyPowerSourcesList gave nothing");
    }
    // SAFETY: a non-null CFArray that follows the Create rule.
    let list: CFArray = unsafe { CFArray::wrap_under_create_rule(list.cast()) };

    let battery = list.get_all_values().into_iter().find_map(|source| {
        // SAFETY: `source` comes from the list of this blob. The result
        // follows the Get rule.
        let description = unsafe { IOPSGetPowerSourceDescription(info.as_CFTypeRef(), source) };
        if description.is_null() {
            return None;
        }
        // SAFETY: a non-null CFDictionary that follows the Get rule.
        let description: CFDictionary<CFString, CFType> =
            unsafe { CFDictionary::wrap_under_get_rule(description) };
        let kind = description
            .find(CFString::from_static_string("Type"))
            .and_then(|kind| kind.downcast::<CFString>())?;
        (kind == "InternalBattery").then_some(description)
    });
    let Some(description) = battery else {
        return Value::Unavailable(Unavailable::NoBattery);
    };

    let charge_percent = match (
        number(&description, "Current Capacity"),
        number(&description, "Max Capacity"),
    ) {
        (Some(current), Some(max)) if max > 0.0 => Value::Available(current / max * 100.0),
        _ => not_reported(),
    };
    let registry = BatteryEntry::open();
    let health_percent = match (
        registry
            .number("NominalChargeCapacity")
            .or_else(|| registry.number("AppleRawMaxCapacity")),
        registry.number("DesignCapacity"),
    ) {
        (Some(max), Some(design)) if design > 0.0 => Value::Available(max / design * 100.0),
        _ => not_reported(),
    };

    Value::Available(Battery {
        charge_percent,
        health_percent,
        cycle_count: registry
            .number("CycleCount")
            .map_or_else(not_reported, Value::Available),
        charger_watts: charger_watts(),
        time_left_minutes: time_left_minutes(),
        // The entry gives hundredths of a degree Celsius.
        temperature: registry
            .number("Temperature")
            .map_or_else(not_reported, |hundredths| {
                Value::Available(hundredths / 100.0)
            }),
    })
}

fn charger_watts() -> Value<f64> {
    // SAFETY: no preconditions. The result follows the Create rule.
    let details = unsafe { IOPSCopyExternalPowerAdapterDetails() };
    if details.is_null() {
        return Value::Unavailable(Unavailable::NoCharger);
    }
    // SAFETY: a non-null CFDictionary that follows the Create rule.
    let details: CFDictionary<CFString, CFType> =
        unsafe { CFDictionary::wrap_under_create_rule(details) };
    number(&details, "Watts").map_or_else(not_reported, Value::Available)
}

fn time_left_minutes() -> Value<f64> {
    // SAFETY: no preconditions.
    let seconds = unsafe { IOPSGetTimeRemainingEstimate() };
    match seconds {
        // kIOPSTimeRemainingUnlimited: the Mac runs on its charger.
        -2.0 => Value::Unavailable(Unavailable::OnCharger),
        // kIOPSTimeRemainingUnknown: macOS is still estimating.
        -1.0 => Value::Unavailable(Unavailable::Estimating),
        seconds if seconds >= 0.0 => Value::Available(seconds / 60.0),
        _ => not_reported(),
    }
}

/// The battery's IORegistry entry, which holds details the power-source
/// interface leaves out.
struct BatteryEntry(u32);

impl BatteryEntry {
    fn open() -> Self {
        // SAFETY: the name is a NUL-terminated C string, and
        // IOServiceGetMatchingService consumes the matching dictionary.
        Self(unsafe {
            IOServiceGetMatchingService(0, IOServiceMatching(c"AppleSmartBattery".as_ptr()))
        })
    }

    fn number(&self, key: &'static str) -> Option<f64> {
        if self.0 == 0 {
            return None;
        }
        let key = CFString::from_static_string(key);
        // SAFETY: a valid entry and key. The result follows the Create rule.
        let value = unsafe {
            IORegistryEntryCreateCFProperty(
                self.0,
                key.as_concrete_TypeRef(),
                kCFAllocatorDefault,
                0,
            )
        };
        if value.is_null() {
            return None;
        }
        // SAFETY: a non-null object that follows the Create rule.
        unsafe { CFType::wrap_under_create_rule(value) }
            .downcast::<CFNumber>()?
            .to_f64()
    }
}

impl Drop for BatteryEntry {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: the entry taken in `open`, released once here.
            unsafe { IOObjectRelease(self.0) };
        }
    }
}

fn number(dictionary: &CFDictionary<CFString, CFType>, key: &'static str) -> Option<f64> {
    dictionary
        .find(CFString::from_static_string(key))?
        .downcast::<CFNumber>()?
        .to_f64()
}

fn not_reported() -> Value<f64> {
    Value::Unavailable(Unavailable::NotReported)
}

fn mac_os_error(error: &str) -> Value<Battery> {
    Value::Unavailable(Unavailable::MacOsError(error.into()))
}
