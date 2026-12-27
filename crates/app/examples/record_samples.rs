//! Records live Samples from this Mac into a Sample file, for core tests.
//!
//! Usage: `cargo run -p chibechi --example record_samples -- <file.jsonl> [count]`
//!
//! Takes `count` Samples (default 10), one per second, with the real Platform.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::thread;
use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{Platform, SampleReader, write_sample_line};

const USAGE: &str = "usage: record_samples <file.jsonl> [count]";

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect(USAGE);
    let count: usize = args.next().map_or(10, |count| count.parse().expect(USAGE));

    let mut reader = MacPlatform::new().reader();
    // Record every value a page can show.
    reader.watch_process_traffic(true);
    let mut file = BufWriter::new(File::create(path)?);
    for index in 0..count {
        if index > 0 {
            thread::sleep(Duration::from_secs(1));
        }
        write_sample_line(&mut file, &reader.sample())?;
    }
    file.flush()
}
