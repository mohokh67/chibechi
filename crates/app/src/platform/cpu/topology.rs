//! Which cores make up each CPU cluster, and the clock speeds each cluster
//! can run at, from the IORegistry. Both are fixed for the Mac, so ChiBeChi
//! reads them once. Neither needs root.

use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};

use chibechi_core::{ClusterKind, Unavailable};
use core_foundation::base::{CFType, CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::data::CFData;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use mach2::kern_return::{KERN_SUCCESS, kern_return_t};
use mach2::port::{MACH_PORT_NULL, mach_port_t};

/// One cluster of cores.
pub(super) struct Cluster {
    pub kind: ClusterKind,
    /// macOS's CPU numbers of the cluster's cores, lowest first.
    pub cpus: Vec<u32>,
    /// The clock speed of each of the cluster's performance states, in MHz,
    /// slowest first, or `None` when the IORegistry does not list them.
    pub clock_speeds_mhz: Option<Vec<f64>>,
}

/// Every cluster of this Mac, performance clusters first, each kind in the
/// chip's cluster order.
pub(super) fn read() -> Result<Vec<Cluster>, Unavailable> {
    let cpus = Object::from_path(c"IODeviceTree:/cpus")
        .ok_or_else(|| Unavailable::MacOsError("the IORegistry has no list of CPU cores".into()))?;
    // Each core's cluster ID, its kind letter and its CPU number.
    let mut clusters: BTreeMap<u32, (Vec<u8>, Vec<u32>)> = BTreeMap::new();
    for core in cpus.children()? {
        let (Some(number), Some(cluster), Some(kind)) = (
            core.number("logical-cpu-id"),
            core.number("cluster-id"),
            core.bytes("cluster-type")
                .and_then(|kind| kind.first().copied()),
        ) else {
            continue;
        };
        let (kinds, numbers) = clusters.entry(cluster).or_default();
        kinds.push(kind);
        numbers.push(number);
    }
    if clusters.is_empty() {
        return Err(Unavailable::MacOsError(
            "the IORegistry lists no CPU clusters".into(),
        ));
    }

    let tables = clock_speed_tables();
    let mut clusters: Vec<Cluster> = clusters
        .into_values()
        .map(|(kinds, mut cpus)| {
            cpus.sort_unstable();
            // A performance cluster can also hold other kinds of cores (an M6
            // has "M" cores in it), so only an all-"E" cluster is efficiency.
            let kind = if kinds.iter().all(|&kind| kind == b'E') {
                ClusterKind::Efficiency
            } else {
                ClusterKind::Performance
            };
            let clock_speeds_mhz = match kind {
                ClusterKind::Efficiency => tables.efficiency.clone(),
                ClusterKind::Performance => tables.performance.clone(),
            };
            Cluster {
                kind,
                cpus,
                clock_speeds_mhz,
            }
        })
        .collect();
    // A stable sort keeps the chip's order within each kind.
    clusters.sort_by_key(|cluster| cluster.kind != ClusterKind::Performance);
    Ok(clusters)
}

/// The clock speeds of each kind of cluster, in MHz, slowest first.
struct ClockSpeedTables {
    efficiency: Option<Vec<f64>>,
    performance: Option<Vec<f64>>,
}

/// Reads the clock speed tables from the power manager's IORegistry entry.
/// Apple Silicon lists efficiency cluster speeds in `voltage-states1-sram`
/// and performance cluster speeds in `voltage-states5-sram`, each entry a
/// speed and a voltage as two 32-bit numbers. Through M3 the speed is in Hz;
/// from M4 it is in kHz.
fn clock_speed_tables() -> ClockSpeedTables {
    let table = |entry: &Object, key: &str| {
        let bytes = entry.bytes(key)?;
        let speeds: Vec<f64> = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|entry| {
                let raw = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
                // No CPU runs under 100 MHz, nor above 100 GHz.
                if raw >= 100_000_000 {
                    f64::from(raw) / 1_000_000.0
                } else {
                    f64::from(raw) / 1_000.0
                }
            })
            .collect();
        (!speeds.is_empty()).then_some(speeds)
    };
    // The entry is named "pmgr" on older chips and "pmgr-child" on an M6, so
    // look for the one that has the tables.
    let power_manager = Object::matching(c"AppleARMIODevice")
        .into_iter()
        .flatten()
        .find(|entry| entry.has("voltage-states5-sram"));
    match power_manager {
        Some(entry) => ClockSpeedTables {
            efficiency: table(&entry, "voltage-states1-sram"),
            performance: table(&entry, "voltage-states5-sram"),
        },
        None => ClockSpeedTables {
            efficiency: None,
            performance: None,
        },
    }
}

/// An IORegistry entry or iterator, released when dropped.
struct Object(mach_port_t);

impl Object {
    fn from_path(path: &CStr) -> Option<Object> {
        // SAFETY: `path` is a valid C string.
        let entry = unsafe { IORegistryEntryFromPath(MACH_PORT_NULL, path.as_ptr()) };
        (entry != MACH_PORT_NULL).then_some(Object(entry))
    }

    /// Every IORegistry entry of the class `class`.
    fn matching(class: &CStr) -> Option<Iter> {
        let mut iterator = MACH_PORT_NULL;
        // SAFETY: `class` is a valid C string. IOServiceGetMatchingServices
        // takes ownership of the matching dictionary, even on failure.
        let result = unsafe {
            IOServiceGetMatchingServices(
                MACH_PORT_NULL,
                IOServiceMatching(class.as_ptr()),
                &mut iterator,
            )
        };
        (result == KERN_SUCCESS).then_some(Iter(Object(iterator)))
    }

    /// The entry's children in the device tree.
    fn children(&self) -> Result<Iter, Unavailable> {
        let mut iterator = MACH_PORT_NULL;
        // SAFETY: `self.0` is a registry entry and the plane name is a valid
        // C string.
        let result = unsafe {
            IORegistryEntryGetChildIterator(self.0, c"IODeviceTree".as_ptr(), &mut iterator)
        };
        if result != KERN_SUCCESS {
            return Err(Unavailable::MacOsError(format!(
                "IORegistryEntryGetChildIterator returned {result}"
            )));
        }
        Ok(Iter(Object(iterator)))
    }

    fn property(&self, key: &str) -> Option<CFType> {
        let key = CFString::new(key);
        // SAFETY: `self.0` is a registry entry and `key` a valid CFString.
        // The result follows the Create rule.
        unsafe {
            let value = IORegistryEntryCreateCFProperty(
                self.0,
                key.as_concrete_TypeRef(),
                kCFAllocatorDefault.cast(),
                0,
            );
            (!value.is_null()).then(|| CFType::wrap_under_create_rule(value))
        }
    }

    fn has(&self, key: &str) -> bool {
        self.property(key).is_some()
    }

    fn bytes(&self, key: &str) -> Option<Vec<u8>> {
        let data = self.property(key)?.downcast::<CFData>()?;
        Some(data.bytes().to_vec())
    }

    /// A number property, stored either as a number or as 4 little-endian
    /// bytes.
    fn number(&self, key: &str) -> Option<u32> {
        let value = self.property(key)?;
        if let Some(number) = value.downcast::<CFNumber>() {
            return number
                .to_i64()
                .and_then(|number| u32::try_from(number).ok());
        }
        let data = value.downcast::<CFData>()?;
        let bytes: [u8; 4] = data.bytes().get(..4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes))
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an object this program owns, released once.
        unsafe { IOObjectRelease(self.0) };
    }
}

/// An IORegistry iterator.
struct Iter(Object);

impl Iterator for Iter {
    type Item = Object;

    fn next(&mut self) -> Option<Object> {
        // SAFETY: `self.0` is an iterator. The entry it returns is owned by
        // the caller.
        let entry = unsafe { IOIteratorNext((self.0).0) };
        (entry != MACH_PORT_NULL).then_some(Object(entry))
    }
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegistryEntryFromPath(main_port: mach_port_t, path: *const c_char) -> mach_port_t;
    fn IORegistryEntryGetChildIterator(
        entry: mach_port_t,
        plane: *const c_char,
        iterator: *mut mach_port_t,
    ) -> kern_return_t;
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    /// Consumes `matching`.
    fn IOServiceGetMatchingServices(
        main_port: mach_port_t,
        matching: *mut c_void,
        iterator: *mut mach_port_t,
    ) -> kern_return_t;
    fn IOIteratorNext(iterator: mach_port_t) -> mach_port_t;
    /// Follows the Create rule.
    fn IORegistryEntryCreateCFProperty(
        entry: mach_port_t,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
    fn IOObjectRelease(object: mach_port_t) -> kern_return_t;
}
