//! Record mode, a developer setting: saves every live Sample, with its
//! Processes, to a new Sample file in
//! `~/Library/Application Support/ChiBeChi/Recordings/`, so a real slowdown
//! can become Diagnosis test data. While the main window is closed, a file
//! gets a Sample only every 5 seconds, as ChiBeChi takes no others. The files
//! hold the name, path and user of every Process: remove what is private
//! before a file becomes a test fixture.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

use chibechi_core::{Sample, write_sample_line};

use crate::support_folder;

/// The Sample file of record mode, while record mode is on.
#[derive(Default)]
pub struct Recorder {
    file: Option<BufWriter<File>>,
}

impl Recorder {
    /// Turns record mode on, with a new file, or off.
    pub fn set(&mut self, on: bool) {
        if !on {
            self.file = None;
        } else if self.file.is_none() {
            match open() {
                Ok(file) => self.file = Some(file),
                Err(error) => eprintln!("ChiBeChi could not start record mode: {error}"),
            }
        }
    }

    pub fn is_on(&self) -> bool {
        self.file.is_some()
    }

    /// Saves `sample` while record mode is on. After a failure it stops, so
    /// the file never has a gap.
    pub fn record(&mut self, sample: &Sample) {
        let Some(file) = &mut self.file else {
            return;
        };
        if let Err(error) = write_sample_line(&mut *file, sample).and_then(|()| file.flush()) {
            eprintln!("ChiBeChi stopped record mode, as it could not save a Sample: {error}");
            self.file = None;
        }
    }
}

/// A new Sample file, named by the time record mode started. Only the user
/// can read it, as it lists every Process.
fn open() -> io::Result<BufWriter<File>> {
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = support_folder::prepare(&format!("Recordings/samples-{started}.jsonl"))?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    Ok(BufWriter::new(file))
}
