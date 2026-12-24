//! Reads the disks without root (checked on macOS 27.3):
//!
//! - Read and write speed: the byte counters of every disk driver
//!   (`IOBlockStorageDriver` > "Statistics") in the IORegistry, the same
//!   counters `iostat` reads. Disk images count as disks.
//! - Volumes: `getfsstat` lists the mounted file systems, and `statfs` gives
//!   the size and free space of each local one that Finder shows (not
//!   `nobrowse`), as `df` does.
//! - SSD health: the drive's NVMe SMART log, read through the
//!   `NVMeSMARTLib` plug-in that each SMART-capable drive names in the
//!   IORegistry, as `smartctl` does.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::mem::{self, size_of};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};

use chibechi_core::{Disk, Ssd, Unavailable, Value, Volume};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURL, CFURLRef, kCFURLVolumeLocalizedNameKey};
use core_foundation::uuid::{
    CFUUIDBytes, CFUUIDGetConstantUUIDWithBytes, CFUUIDGetUUIDBytes, CFUUIDRef,
};
use mach2::kern_return::{KERN_SUCCESS, kern_return_t};
use mach2::port::{MACH_PORT_NULL, mach_port_t};

use super::processes::c_string;

/// How often the volumes are read. Free space changes slowly, and reading
/// the volumes costs up to a few milliseconds.
const VOLUMES_EVERY: Duration = Duration::from_secs(10);

/// How often SSD health is read. It changes over months, and reading it
/// costs up to a few milliseconds.
const SSDS_EVERY: Duration = Duration::from_secs(60);

/// Reads disk speed, volumes and SSD health. Between Samples it keeps each
/// disk's byte counters, to measure speed since then, and the volumes and
/// SSD health until they are due again.
pub(super) struct DiskReader {
    /// When the previous Sample was taken, and each disk's byte counters
    /// then, by registry entry ID.
    previous: Option<(Instant, HashMap<u64, Bytes>)>,
    volumes: Every<Vec<Volume>>,
    ssds: Every<Vec<Ssd>>,
}

/// A value that is read again only once `every` has passed.
struct Every<T> {
    every: Duration,
    read_at: Option<Instant>,
    value: Value<T>,
}

impl<T: Clone> Every<T> {
    fn new(every: Duration) -> Self {
        Self {
            every,
            read_at: None,
            value: Value::Unavailable(Unavailable::NeedsEarlierSample),
        }
    }

    /// The value at `now`: from `read` when it is due, or else the one read
    /// last.
    fn get(&mut self, now: Instant, read: impl FnOnce() -> Value<T>) -> Value<T> {
        if self
            .read_at
            .is_none_or(|at| now.duration_since(at) >= self.every)
        {
            self.value = read();
            self.read_at = Some(now);
        }
        self.value.clone()
    }
}

/// The bytes a disk has read and written since it appeared.
#[derive(Clone, Copy)]
struct Bytes {
    read: u64,
    written: u64,
}

impl DiskReader {
    pub(super) fn new() -> Self {
        Self {
            previous: None,
            volumes: Every::new(VOLUMES_EVERY),
            ssds: Every::new(SSDS_EVERY),
        }
    }

    /// Disk speed since the previous Sample, and the volumes and SSD health.
    pub(super) fn read(&mut self) -> Disk {
        let now = Instant::now();
        let (read, write) = self.speeds(now);
        Disk {
            read_bytes_per_second: read,
            write_bytes_per_second: write,
            volumes: self.volumes.get(now, volumes),
            ssds: self.ssds.get(now, ssds),
        }
    }

    /// Bytes read and written each second since the previous Sample, by all
    /// disks together. A disk that appeared since then counts from the next
    /// Sample on.
    fn speeds(&mut self, now: Instant) -> (Value<f64>, Value<f64>) {
        let counters = match disk_counters() {
            Ok(counters) => counters,
            Err(reason) => {
                self.previous = None;
                return (
                    Value::Unavailable(reason.clone()),
                    Value::Unavailable(reason),
                );
            }
        };
        let speeds = match &self.previous {
            Some((then, previous)) if now > *then => {
                let seconds = now.duration_since(*then).as_secs_f64();
                let (mut read, mut written) = (0, 0);
                for (id, bytes) in &counters {
                    if let Some(earlier) = previous.get(id) {
                        read += bytes.read.saturating_sub(earlier.read);
                        written += bytes.written.saturating_sub(earlier.written);
                    }
                }
                (
                    Value::Available(read as f64 / seconds),
                    Value::Available(written as f64 / seconds),
                )
            }
            _ => (
                Value::Unavailable(Unavailable::NeedsEarlierSample),
                Value::Unavailable(Unavailable::NeedsEarlierSample),
            ),
        };
        self.previous = Some((now, counters));
        speeds
    }
}

/// Each disk's byte counters now, by registry entry ID.
fn disk_counters() -> Result<HashMap<u64, Bytes>, Unavailable> {
    let read_key = CFString::from_static_string("Bytes (Read)");
    let written_key = CFString::from_static_string("Bytes (Write)");
    let count = |statistics: &CFDictionary<CFString, CFType>, key: &CFString| {
        statistics
            .find(key)
            .and_then(|count| count.downcast::<CFNumber>())
            .and_then(|count| count.to_i64())
            .and_then(|count| u64::try_from(count).ok())
    };
    let mut counters = HashMap::new();
    for driver in matching_services(c"IOBlockStorageDriver")? {
        let Some(statistics) = driver.dictionary("Statistics") else {
            continue;
        };
        if let (Some(id), Some(read), Some(written)) = (
            driver.entry_id(),
            count(&statistics, &read_key),
            count(&statistics, &written_key),
        ) {
            counters.insert(id, Bytes { read, written });
        }
    }
    if counters.is_empty() {
        return Err(Unavailable::NotReported);
    }
    Ok(counters)
}

/// Every local volume that Finder shows, or why macOS gave no list.
fn volumes() -> Value<Vec<Volume>> {
    // Without waiting, so a network volume that does not answer cannot hold
    // up the Sample. Each local volume is asked for fresh numbers after.
    // SAFETY: a null buffer asks only for the number of file systems.
    let count = unsafe { libc::getfsstat(null_mut(), 0, libc::MNT_NOWAIT) };
    if count < 0 {
        return Value::Unavailable(os_error("getfsstat"));
    }
    // Leave room for file systems mounted before the second call.
    // SAFETY: all zeros is a valid `statfs`.
    let mut mounts = vec![unsafe { mem::zeroed::<libc::statfs>() }; count as usize + 8];
    let size = (mounts.len() * size_of::<libc::statfs>()) as libc::c_int;
    // SAFETY: `mounts` has `size` writable bytes.
    let count = unsafe { libc::getfsstat(mounts.as_mut_ptr(), size, libc::MNT_NOWAIT) };
    if count < 0 {
        return Value::Unavailable(os_error("getfsstat"));
    }
    mounts.truncate(count as usize);
    let shown = |mount: &&libc::statfs| {
        let flags = mount.f_flags as libc::c_int;
        flags & libc::MNT_LOCAL != 0 && flags & libc::MNT_DONTBROWSE == 0
    };
    Value::Available(
        mounts
            .iter()
            .filter(shown)
            .filter_map(|mount| volume(&c_string(&mount.f_mntonname)))
            .collect(),
    )
}

/// The volume mounted at `mount_point`, or `None` when it is gone or holds
/// nothing.
fn volume(mount_point: &str) -> Option<Volume> {
    let path = std::ffi::CString::new(mount_point).ok()?;
    // SAFETY: all zeros is a valid `statfs` to fill in.
    let mut stats: libc::statfs = unsafe { mem::zeroed() };
    // SAFETY: `path` is a C string and `stats` is writable.
    if unsafe { libc::statfs(path.as_ptr(), &mut stats) } != 0 || stats.f_blocks == 0 {
        return None;
    }
    let block = f64::from(stats.f_bsize);
    Some(Volume {
        name: volume_name(mount_point).unwrap_or_else(|| mount_point.to_owned()),
        mount_point: mount_point.to_owned(),
        total_bytes: stats.f_blocks as f64 * block,
        free_bytes: stats.f_bavail as f64 * block,
    })
}

/// The name Finder shows for the volume mounted at `mount_point`.
fn volume_name(mount_point: &str) -> Option<String> {
    let url = CFURL::from_path(mount_point, true)?;
    let mut name: CFTypeRef = null();
    // SAFETY: `url` is a file URL, the key is a CFString constant, and a
    // found value follows the Create rule.
    unsafe {
        let found = CFURLCopyResourcePropertyForKey(
            url.as_concrete_TypeRef(),
            kCFURLVolumeLocalizedNameKey,
            &mut name,
            null_mut(),
        );
        if found == 0 || name.is_null() {
            return None;
        }
        CFType::wrap_under_create_rule(name)
    }
    .downcast::<CFString>()
    .map(|name| name.to_string())
}

/// The health of each SSD that reports it, or `NotReported` when none does.
fn ssds() -> Value<Vec<Ssd>> {
    let drives = match matching_services(c"IONVMeBlockStorageDevice") {
        Ok(drives) => drives,
        Err(reason) => return Value::Unavailable(reason),
    };
    let ssds: Vec<Ssd> = drives
        .filter(|drive| {
            drive
                .property("NVMe SMART Capable")
                .and_then(|capable| capable.downcast::<CFBoolean>())
                .is_some_and(bool::from)
        })
        .map(|drive| {
            let (wear_percent, data_written_bytes) = match smart_log(&drive) {
                Ok(log) => (
                    Value::Available(f64::from(log.percent_used())),
                    Value::Available(log.data_written_bytes() as f64),
                ),
                Err(reason) => (
                    Value::Unavailable(reason.clone()),
                    Value::Unavailable(reason),
                ),
            };
            Ssd {
                name: drive.product_name().unwrap_or_else(|| String::from("SSD")),
                wear_percent,
                data_written_bytes,
            }
        })
        .collect();
    if ssds.is_empty() {
        return Value::Unavailable(Unavailable::NotReported);
    }
    Value::Available(ssds)
}

/// An NVMe SMART / Health Information log page (NVMe base specification,
/// log page 02h), 512 bytes.
struct SmartLog([u8; 512]);

impl SmartLog {
    /// The drive's estimate of how much of its rated life it has used, in
    /// percent (byte 5). It can pass 100.
    fn percent_used(&self) -> u8 {
        self.0[5]
    }

    /// Bytes written to the drive over its life. The log counts them in
    /// units of 1,000 blocks of 512 bytes (bytes 48 to 63, little-endian).
    fn data_written_bytes(&self) -> u128 {
        let units = u128::from_le_bytes(self.0[48..64].try_into().expect("16 bytes"));
        units.saturating_mul(512_000)
    }
}

/// Reads the SMART log of `drive` through its NVMeSMARTLib plug-in.
fn smart_log(drive: &IoObject) -> Result<SmartLog, Unavailable> {
    let plugin = smart_plugin(drive)?;
    // SAFETY: the UUID is a constant, and the interface is used only while
    // its plug-in lives and released once.
    unsafe {
        let mut smart: *mut *mut SmartInterface = null_mut();
        let result = ((**plugin.0).query_interface)(
            plugin.0.cast(),
            CFUUIDGetUUIDBytes(uuid(NVME_SMART_INTERFACE)),
            (&raw mut smart).cast(),
        );
        if result != 0 || smart.is_null() {
            return Err(Unavailable::MacOsError(format!(
                "the SMART plug-in has no SMART interface ({result:#x})"
            )));
        }
        let mut log = SmartLog([0; 512]);
        let result = ((**smart).smart_read_data)(smart.cast(), log.0.as_mut_ptr());
        ((**smart).base.release)(smart.cast());
        if result != KERN_SUCCESS {
            return Err(Unavailable::MacOsError(format!(
                "SMARTReadData returned {result:#x}"
            )));
        }
        Ok(log)
    }
}

/// How many times to try a SMART plug-in that another Process holds.
const SMART_TRIES: u32 = 5;

/// The wait between those tries. ChiBeChi holds the plug-in for well under
/// a millisecond.
const SMART_RETRY_AFTER: Duration = Duration::from_millis(2);

/// `kIOReturnNoResources`: what opening a SMART plug-in returns while
/// another Process holds it. Only one Process at a time can.
const IO_RETURN_NO_RESOURCES: kern_return_t = 0xe000_02be_u32 as kern_return_t;

/// Opens the NVMeSMARTLib plug-in of `drive`, trying again a few times if
/// another Process holds it.
fn smart_plugin(drive: &IoObject) -> Result<PlugIn, Unavailable> {
    let mut tries = 1;
    loop {
        let mut plugin: *mut *mut IUnknown = null_mut();
        let mut score = 0;
        // SAFETY: the UUIDs are constants and `drive` is a live registry
        // entry.
        let result = unsafe {
            IOCreatePlugInInterfaceForService(
                drive.0,
                uuid(NVME_SMART_CLIENT_TYPE),
                uuid(IO_CF_PLUGIN_INTERFACE),
                &mut plugin,
                &mut score,
            )
        };
        if result == KERN_SUCCESS && !plugin.is_null() {
            return Ok(PlugIn(plugin));
        }
        if result != IO_RETURN_NO_RESOURCES || tries == SMART_TRIES {
            return Err(Unavailable::MacOsError(format!(
                "IOCreatePlugInInterfaceForService returned {result:#x}"
            )));
        }
        tries += 1;
        thread::sleep(SMART_RETRY_AFTER);
    }
}

/// `kIONVMeSMARTUserClientTypeID`: the plug-in type each SMART-capable NVMe
/// drive lists in "IOCFPlugInTypes".
const NVME_SMART_CLIENT_TYPE: [u8; 16] = [
    0xAA, 0x0F, 0xA6, 0xF9, 0xC2, 0xD6, 0x45, 0x7F, 0xB1, 0x0B, 0x59, 0xA1, 0x32, 0x53, 0x29, 0x2F,
];

/// `kIONVMeSMARTInterfaceID`: the interface of that plug-in.
const NVME_SMART_INTERFACE: [u8; 16] = [
    0xCC, 0xD1, 0xDB, 0x19, 0xFD, 0x9A, 0x4D, 0xAF, 0xBF, 0x95, 0x12, 0x45, 0x4B, 0x23, 0x0A, 0xB6,
];

/// `kIOCFPlugInInterfaceID`: the interface every IOKit plug-in starts with.
const IO_CF_PLUGIN_INTERFACE: [u8; 16] = [
    0xC2, 0x44, 0xE8, 0x58, 0x10, 0x9C, 0x11, 0xD4, 0x91, 0xD4, 0x00, 0x50, 0xE4, 0xC6, 0x42, 0x6F,
];

/// The constant CFUUID with `bytes`, which is never released.
fn uuid(bytes: [u8; 16]) -> CFUUIDRef {
    let [
        b0,
        b1,
        b2,
        b3,
        b4,
        b5,
        b6,
        b7,
        b8,
        b9,
        b10,
        b11,
        b12,
        b13,
        b14,
        b15,
    ] = bytes;
    // SAFETY: no preconditions; constant UUIDs live as long as the app.
    unsafe {
        CFUUIDGetConstantUUIDWithBytes(
            null(),
            b0,
            b1,
            b2,
            b3,
            b4,
            b5,
            b6,
            b7,
            b8,
            b9,
            b10,
            b11,
            b12,
            b13,
            b14,
            b15,
        )
    }
}

/// The start of every COM-style plug-in interface (`IUNKNOWN_C_GUTS`).
#[repr(C)]
struct IUnknown {
    _reserved: *mut c_void,
    query_interface:
        unsafe extern "C" fn(this: *mut c_void, iid: CFUUIDBytes, out: *mut *mut c_void) -> i32,
    _add_ref: unsafe extern "C" fn(this: *mut c_void) -> u32,
    release: unsafe extern "C" fn(this: *mut c_void) -> u32,
}

/// The start of NVMeSMARTLib's interface (`IONVMeSMARTInterface`), as far
/// as ChiBeChi uses it.
#[repr(C)]
struct SmartInterface {
    base: IUnknown,
    _version: u16,
    _revision: u16,
    /// Fills a 512-byte SMART log.
    smart_read_data: unsafe extern "C" fn(this: *mut c_void, log: *mut u8) -> kern_return_t,
}

/// An IOKit plug-in interface, destroyed on drop.
struct PlugIn(*mut *mut IUnknown);

impl Drop for PlugIn {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from IOCreatePlugInInterfaceForService and is
        // destroyed once, here.
        unsafe { IODestroyPlugInInterface(self.0) };
    }
}

/// Every registry entry of the IOKit class `class`.
fn matching_services(class: &CStr) -> Result<IoIterator, Unavailable> {
    let mut iterator = MACH_PORT_NULL;
    // SAFETY: IOServiceGetMatchingServices consumes the matching dictionary.
    let result = unsafe {
        IOServiceGetMatchingServices(
            MACH_PORT_NULL,
            IOServiceMatching(class.as_ptr()),
            &mut iterator,
        )
    };
    if result != KERN_SUCCESS {
        return Err(Unavailable::MacOsError(format!(
            "IOServiceGetMatchingServices returned {result}"
        )));
    }
    Ok(IoIterator(IoObject(iterator)))
}

/// An IOKit object (a registry entry or an iterator), released on drop.
struct IoObject(mach_port_t);

impl Drop for IoObject {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an IOKit object this value owns.
        unsafe { IOObjectRelease(self.0) };
    }
}

/// An IOKit iterator, which owns each object it gives.
struct IoIterator(IoObject);

impl Iterator for IoIterator {
    type Item = IoObject;

    fn next(&mut self) -> Option<IoObject> {
        // SAFETY: `self.0` is an IOKit iterator.
        let item = unsafe { IOIteratorNext(self.0.0) };
        (item != MACH_PORT_NULL).then(|| IoObject(item))
    }
}

impl IoObject {
    /// A property of this registry entry, or `None` when it has none.
    fn property(&self, key: &'static str) -> Option<CFType> {
        let key = CFString::from_static_string(key);
        // SAFETY: `self.0` is a registry entry, and the property follows the
        // Create rule.
        unsafe {
            let value =
                IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), null(), 0);
            (!value.is_null()).then(|| CFType::wrap_under_create_rule(value))
        }
    }

    /// A dictionary property of this registry entry.
    fn dictionary(&self, key: &'static str) -> Option<CFDictionary<CFString, CFType>> {
        let value = self.property(key)?.downcast::<CFDictionary>()?;
        // SAFETY: an IORegistry dictionary has string keys, and the new
        // wrapper retains it.
        Some(unsafe { CFDictionary::wrap_under_get_rule(value.as_concrete_TypeRef()) })
    }

    /// The model name of a drive ("Device Characteristics" > "Product
    /// Name"), such as "APPLE SSD AP0512Z".
    fn product_name(&self) -> Option<String> {
        self.dictionary("Device Characteristics")?
            .find(CFString::from_static_string("Product Name"))?
            .downcast::<CFString>()
            .map(|name| name.to_string().trim().to_owned())
    }

    /// The registry entry's ID, unique for as long as the Mac runs.
    fn entry_id(&self) -> Option<u64> {
        let mut id = 0;
        // SAFETY: `self.0` is a registry entry and `id` is writable.
        let result = unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) };
        (result == KERN_SUCCESS).then_some(id)
    }
}

/// Why the system call `call` just failed.
fn os_error(call: &str) -> Unavailable {
    Unavailable::MacOsError(format!("{call}: {}", std::io::Error::last_os_error()))
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    /// Consumes `matching`.
    fn IOServiceGetMatchingServices(
        main_port: mach_port_t,
        matching: *mut c_void,
        existing: *mut mach_port_t,
    ) -> kern_return_t;
    fn IOIteratorNext(iterator: mach_port_t) -> mach_port_t;
    fn IORegistryEntryGetRegistryEntryID(entry: mach_port_t, id: *mut u64) -> kern_return_t;
    /// Follows the Create rule.
    fn IORegistryEntryCreateCFProperty(
        entry: mach_port_t,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
    fn IOObjectRelease(object: mach_port_t) -> kern_return_t;
    fn IOCreatePlugInInterfaceForService(
        service: mach_port_t,
        plugin_type: CFUUIDRef,
        interface_type: CFUUIDRef,
        interface: *mut *mut *mut IUnknown,
        score: *mut i32,
    ) -> kern_return_t;
    fn IODestroyPlugInInterface(interface: *mut *mut IUnknown) -> kern_return_t;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    /// Not in core-foundation-sys 0.8. A found value follows the Create rule.
    fn CFURLCopyResourcePropertyForKey(
        url: CFURLRef,
        key: CFStringRef,
        value: *mut CFTypeRef,
        error: *mut *mut c_void,
    ) -> u8;
}
