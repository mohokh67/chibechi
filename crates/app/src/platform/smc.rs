//! Reads keys from the SMC (System Management Controller), the chip that
//! knows the Mac's temperatures, fan speeds and power draw. Any user can read
//! it, without root.
//!
//! Read-only: this module only sends the SMC's read commands. ChiBeChi never
//! writes an SMC key, so it never changes a fan or any other hardware setting.

use std::mem::size_of;

use mach2::kern_return::KERN_SUCCESS;
use mach2::port::mach_port_t;
use mach2::traps::mach_task_self;

use super::iokit::{
    IOConnectCallStructMethod, IOObjectRelease, IOServiceClose, IOServiceGetMatchingService,
    IOServiceMatching, IOServiceOpen,
};

/// A four-character SMC key, such as `PSTR`, packed big-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key(u32);

impl Key {
    pub const fn new(name: &[u8; 4]) -> Self {
        Self(u32::from_be_bytes(*name))
    }

    /// The key's four characters.
    pub fn name(self) -> [u8; 4] {
        self.0.to_be_bytes()
    }
}

/// A key that holds a 32-bit float, with its type and size. A key's type
/// never changes, so reading it again takes one SMC call instead of two.
#[derive(Clone, Copy)]
pub struct FloatKey {
    key: Key,
    info: KeyInfo,
}

/// An open connection to the SMC.
pub struct Smc {
    connection: mach_port_t,
}

/// The key that holds how many keys the SMC has.
const KEY_COUNT: Key = Key::new(b"#KEY");

/// The SMC's data type for a 32-bit float.
const FLOAT: u32 = u32::from_be_bytes(*b"flt ");
/// The SMC's data type for an unsigned byte.
const UINT8: u32 = u32::from_be_bytes(*b"ui8 ");
/// The SMC's data type for an unsigned 32-bit number.
const UINT32: u32 = u32::from_be_bytes(*b"ui32");

/// The AppleSMC driver's method that runs one SMC command.
const HANDLE_COMMAND: u32 = 2;
/// The SMC's read commands. There are write commands too, which ChiBeChi
/// never uses.
const READ_BYTES: u8 = 5;
const READ_KEY_AT_INDEX: u8 = 8;
const READ_KEY_INFO: u8 = 9;

impl Smc {
    /// Opens the SMC. `None` when this Mac has no SMC, for example in a
    /// virtual machine.
    pub fn open() -> Option<Result<Self, String>> {
        // SAFETY: the name is a NUL-terminated C string. IOServiceMatching
        // returns a dictionary that IOServiceGetMatchingService consumes.
        let service =
            unsafe { IOServiceGetMatchingService(0, IOServiceMatching(c"AppleSMC".as_ptr())) };
        if service == 0 {
            return None;
        }
        let mut connection = 0;
        // SAFETY: `service` is a valid service, released right after, and
        // `connection` receives the new connection.
        let result = unsafe {
            let result = IOServiceOpen(service, mach_task_self(), 0, &mut connection);
            IOObjectRelease(service);
            result
        };
        Some(if result == KERN_SUCCESS {
            Ok(Self { connection })
        } else {
            Err(format!("opening the SMC returned {result}"))
        })
    }

    /// Every key the SMC has.
    pub fn keys(&self) -> Vec<Key> {
        let count = self.read_u32(KEY_COUNT).unwrap_or(0);
        (0..count)
            .filter_map(|index| {
                let output = self.call(KeyData {
                    data8: READ_KEY_AT_INDEX,
                    data32: index,
                    ..KeyData::default()
                })?;
                Some(Key(output.key))
            })
            .collect()
    }

    /// `key`, ready to read, when it holds a 32-bit float.
    pub fn float_key(&self, key: Key) -> Option<FloatKey> {
        let info = self.key_info(key)?;
        (info.data_type == FLOAT && info.data_size == 4).then_some(FloatKey { key, info })
    }

    /// The value of a float key, or `None` when the SMC does not give it.
    pub fn read_f32(&self, key: FloatKey) -> Option<f32> {
        let bytes = self.read_bytes(key.key, key.info)?;
        // The SMC on Apple Silicon stores floats little-endian.
        Some(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The value of an unsigned byte key.
    pub fn read_u8(&self, key: Key) -> Option<u8> {
        Some(self.read(key, UINT8, 1)?[0])
    }

    fn read_u32(&self, key: Key) -> Option<u32> {
        let bytes = self.read(key, UINT32, 4)?;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The bytes of `key`, if it has the expected type and size.
    fn read(&self, key: Key, data_type: u32, data_size: u32) -> Option<[u8; 32]> {
        let info = self.key_info(key)?;
        if info.data_type != data_type || info.data_size != data_size {
            return None;
        }
        self.read_bytes(key, info)
    }

    /// The bytes of `key`, whose type and size are `info`.
    fn read_bytes(&self, key: Key, info: KeyInfo) -> Option<[u8; 32]> {
        let output = self.call(KeyData {
            key: key.0,
            key_info: info,
            data8: READ_BYTES,
            ..KeyData::default()
        })?;
        Some(output.bytes)
    }

    fn key_info(&self, key: Key) -> Option<KeyInfo> {
        let output = self.call(KeyData {
            key: key.0,
            data8: READ_KEY_INFO,
            ..KeyData::default()
        })?;
        Some(output.key_info)
    }

    /// Runs one SMC command. `None` when the driver or the SMC reports an
    /// error.
    fn call(&self, input: KeyData) -> Option<KeyData> {
        let mut output = KeyData::default();
        let mut output_size = size_of::<KeyData>();
        // SAFETY: both buffers are `KeyData`, the layout the AppleSMC driver
        // expects, and the sizes passed match them.
        let result = unsafe {
            IOConnectCallStructMethod(
                self.connection,
                HANDLE_COMMAND,
                (&raw const input).cast(),
                size_of::<KeyData>(),
                (&raw mut output).cast(),
                &mut output_size,
            )
        };
        (result == KERN_SUCCESS && output.result == 0).then_some(output)
    }
}

impl Drop for Smc {
    fn drop(&mut self) {
        // SAFETY: `connection` was opened in `open` and is closed once here.
        unsafe { IOServiceClose(self.connection) };
    }
}

/// The AppleSMC driver's command and reply, laid out like its C struct.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KeyData {
    key: u32,
    version: Version,
    power_limits: PowerLimits,
    key_info: KeyInfo,
    result: u8,
    status: u8,
    data8: u8,
    data32: u32,
    bytes: [u8; 32],
}

const _: () = assert!(size_of::<KeyData>() == 80);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Version {
    major: u8,
    minor: u8,
    build: u8,
    reserved: u8,
    release: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PowerLimits {
    version: u16,
    length: u16,
    cpu: u32,
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KeyInfo {
    data_size: u32,
    data_type: u32,
    data_attributes: u8,
}
