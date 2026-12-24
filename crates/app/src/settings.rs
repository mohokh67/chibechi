//! The user's Settings, shared by every window and kept between launches in
//! `~/Library/Application Support/ChiBeChi/settings.json`.

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use chibechi_core::{Settings, read_settings_file, write_settings_file};
use gpui::{App, Context, Global, Subscription};

struct CurrentSettings(Settings);

impl Global for CurrentSettings {}

/// Loads the saved Settings, and saves them again after each change.
pub fn init(cx: &mut App) {
    cx.set_global(CurrentSettings(load()));
    cx.observe_global::<CurrentSettings>(|cx| save(&get(cx)))
        .detach();
}

/// The current Settings.
pub fn get(cx: &App) -> Settings {
    cx.global::<CurrentSettings>().0.clone()
}

/// Changes the Settings. Observers run only when something changed.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let mut settings = get(cx);
    change(&mut settings);
    if settings != cx.global::<CurrentSettings>().0 {
        cx.set_global(CurrentSettings(settings));
    }
}

/// Calls `on_change` after each change to the Settings.
pub fn observe<V: 'static>(
    cx: &mut Context<V>,
    on_change: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global::<CurrentSettings>(on_change)
}

fn settings_path() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join("Library/Application Support/ChiBeChi/settings.json"))
}

/// The saved Settings, or the defaults when none are saved or the file is damaged.
fn load() -> Settings {
    let Some(path) = settings_path() else {
        return Settings::default();
    };
    match File::open(&path).and_then(|file| read_settings_file(BufReader::new(file))) {
        Ok(settings) => settings,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            eprintln!(
                "ChiBeChi could not read {}, so it uses the default settings: {error}",
                path.display()
            );
            Settings::default()
        }
    }
}

fn save(settings: &Settings) {
    let Some(path) = settings_path() else {
        eprintln!("ChiBeChi could not save its settings: no home folder");
        return;
    };
    if let Err(error) = write(&path, settings) {
        eprintln!("ChiBeChi could not save {}: {error}", path.display());
    }
}

fn write(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    write_settings_file(File::create(path)?, settings)
}
