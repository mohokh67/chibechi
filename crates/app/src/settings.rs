//! The user's Settings, shared by every window and kept between launches in
//! `~/Library/Application Support/ChiBeChi/settings.json`.

use chibechi_core::{Settings, read_settings_file, write_settings_file};
use gpui::{App, Context, Global, Subscription};

use crate::support_folder;

const FILE_NAME: &str = "settings.json";

struct CurrentSettings(Settings);

impl Global for CurrentSettings {}

/// Loads the saved Settings, and saves them again after each change.
pub fn init(cx: &mut App) {
    cx.set_global(CurrentSettings(support_folder::load(
        FILE_NAME,
        read_settings_file,
    )));
    cx.observe_global::<CurrentSettings>(|cx| {
        let settings = get(cx);
        support_folder::save(FILE_NAME, |file| write_settings_file(file, &settings));
    })
    .detach();
}

/// Default Settings that are never saved, for a test of what uses them.
#[cfg(test)]
pub fn init_unsaved(cx: &mut App) {
    cx.set_global(CurrentSettings(Settings::default()));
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

/// Calls `on_change` after each change to the Settings, for as long as
/// ChiBeChi runs.
pub fn observe_app(cx: &mut App, on_change: impl FnMut(&mut App) + 'static) {
    cx.observe_global::<CurrentSettings>(on_change).detach();
}

/// Calls `on_change` after each change to the Settings.
pub fn observe<V: 'static>(
    cx: &mut Context<V>,
    on_change: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global::<CurrentSettings>(on_change)
}
