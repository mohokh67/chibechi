//! ChiBeChi's folder, `~/Library/Application Support/ChiBeChi`, where it
//! keeps files between launches.

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

fn path(file_name: &str) -> Option<PathBuf> {
    Some(
        std::env::home_dir()?
            .join("Library/Application Support/ChiBeChi")
            .join(file_name),
    )
}

/// Reads `file_name` with `read`, or gives the default when the file is
/// missing or damaged. A damaged file is reported on stderr.
pub fn load<T: Default>(file_name: &str, read: impl FnOnce(BufReader<File>) -> io::Result<T>) -> T {
    let Some(path) = path(file_name) else {
        return T::default();
    };
    match File::open(&path).and_then(|file| read(BufReader::new(file))) {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => T::default(),
        Err(error) => {
            eprintln!(
                "ChiBeChi could not read {}, so it uses the defaults: {error}",
                path.display()
            );
            T::default()
        }
    }
}

/// Writes `file_name` with `write`, and makes the folder first if needed.
/// A failure is reported on stderr.
pub fn save(file_name: &str, write: impl FnOnce(File) -> io::Result<()>) {
    let Some(path) = path(file_name) else {
        eprintln!("ChiBeChi could not save {file_name}: no home folder");
        return;
    };
    if let Err(error) = write_file(&path, write) {
        eprintln!("ChiBeChi could not save {}: {error}", path.display());
    }
}

/// The path of `file_name`, for a file that is opened by its path (such as a
/// database). Makes the folder first if needed.
pub fn prepare(file_name: &str) -> io::Result<PathBuf> {
    let path = path(file_name).ok_or_else(|| io::Error::other("no home folder"))?;
    make_folder(&path)?;
    Ok(path)
}

fn write_file(path: &Path, write: impl FnOnce(File) -> io::Result<()>) -> io::Result<()> {
    make_folder(path)?;
    write(File::create(path)?)
}

fn make_folder(path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    Ok(())
}
