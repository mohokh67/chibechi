//! The usage the Helper reads as root, read here as this user: the same code
//! then gives this user's own Processes, so no test needs root, XPC or an
//! installed Helper. It reads only this test program and a file it makes.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;

use chibechi_helper::libproc::Usage;
use chibechi_helper::protocol::{Reply, Request, decode_reply, encode_request};
use chibechi_helper::server::answer;

const FILE_BYTES: usize = 8_000_000;
/// Any user may ask for the usage of Processes, like nobody here.
const NOBODY: u32 = 4_294_967_294;

/// Asks the Helper for the usage of this test program, and reads its reply as
/// the app would.
fn own_usage() -> Usage {
    let request = Request::ReadUsage {
        pids: vec![std::process::id()],
    };
    let reply = decode_reply(&answer(&encode_request(&request), NOBODY), &request).unwrap();
    let Reply::Usage(mut usages) = reply else {
        panic!("not usage: {reply:?}");
    };
    usages.remove(0).usage.expect("own usage is readable")
}

/// `file`, with its data kept out of memory: what macOS serves from memory
/// does not count as read from disk.
fn uncached(file: File) -> File {
    // SAFETY: `file` is an open descriptor, and F_NOCACHE takes an int.
    let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1) };
    assert_eq!(result, 0);
    file
}

#[test]
fn the_disk_totals_grow_by_what_a_process_writes_and_reads() {
    let path = std::env::temp_dir().join(format!("chibechi-usage-{}", std::process::id()));
    let start = own_usage();

    let mut file = uncached(File::create(&path).unwrap());
    file.write_all(&vec![1; FILE_BYTES]).unwrap();
    file.sync_all().unwrap();
    let written = own_usage();

    let mut file = uncached(File::open(&path).unwrap());
    file.read_exact(&mut vec![0; FILE_BYTES]).unwrap();
    let read = own_usage();
    fs::remove_file(&path).unwrap();

    let bytes = FILE_BYTES as u64;
    assert_eq!(start.started_at, read.started_at);
    assert!(written.disk_written_bytes - start.disk_written_bytes >= bytes);
    assert!(written.disk_read_bytes - start.disk_read_bytes < bytes);
    assert!(read.disk_read_bytes - written.disk_read_bytes >= bytes);
    assert!(read.disk_written_bytes - written.disk_written_bytes < bytes);
}
