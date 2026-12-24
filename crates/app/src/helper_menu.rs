//! The menu items that install and remove the Helper, and the dialog that
//! says how it went.

use chibechi::platform::helper::{self, Installed};
use gpui::{App, PromptLevel};

pub fn install(cx: &mut App) {
    match helper::install() {
        Ok(Installed::Running) => show(
            cx,
            PromptLevel::Info,
            "The Helper is installed",
            "ChiBeChi now shows full data for Protected Processes.",
        ),
        Ok(Installed::NeedsApproval) => show(
            cx,
            PromptLevel::Info,
            "Allow the Helper in System Settings",
            "macOS asks an admin to allow ChiBeChi's Helper first. In System Settings, \
             under Allow in the Background, turn on ChiBeChi. ChiBeChi then shows full \
             data for Protected Processes.",
        ),
        Err(error) => show(
            cx,
            PromptLevel::Warning,
            "ChiBeChi could not install the Helper",
            &error,
        ),
    }
}

pub fn uninstall(cx: &mut App) {
    match helper::uninstall() {
        Ok(()) => show(
            cx,
            PromptLevel::Info,
            "The Helper is removed",
            "ChiBeChi now runs in Limited Mode: data that macOS hides for Protected \
             Processes shows as unavailable.",
        ),
        Err(error) => show(
            cx,
            PromptLevel::Warning,
            "ChiBeChi could not remove the Helper",
            &error,
        ),
    }
}

fn show(cx: &mut App, level: PromptLevel, message: &str, detail: &str) {
    let (message, detail) = (message.to_owned(), detail.to_owned());
    // gpui runs the action while it updates the window the action came from,
    // and a window cannot be updated twice at once, so the dialog opens right
    // after.
    cx.defer(move |cx| {
        let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
            return;
        };
        // The dialog has one button, so its answer is not needed.
        let _ = window.update(cx, |_, window, cx| {
            drop(window.prompt(level, &message, Some(&detail), &["OK"], cx));
        });
    });
}
