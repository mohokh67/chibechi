//! The version check in the app: while the check is on, ChiBeChi asks GitHub
//! Releases once a day for the newest release, and the main window shows a
//! notice with a link when it is newer than this build.

use std::time::{Duration, SystemTime};

use chibechi::latest_release;
use chibechi_core::{
    LATEST_RELEASE_URL, ReleaseResponse, Timestamp, VersionCheck, read_version_check_file,
    write_version_check_file,
};
use gpui::{
    App, AppContext, Context, Entity, Global, IntoElement, ParentElement, Styled, Subscription,
    Task,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
};

use crate::{settings, support_folder};

const FILE_NAME: &str = "version-check.json";

/// How often the daily loop wakes to see if a check is due. A timer does not
/// run while the Mac sleeps, so the loop does not wait a full day at once.
const WAKE_EVERY: Duration = Duration::from_secs(60 * 60);

/// Holds what the version check found, and runs the daily loop while the
/// check is on.
struct VersionChecker {
    check: VersionCheck,
    /// The daily loop. `None` while the check is off.
    checking: Option<Task<()>>,
    _settings_changed: Subscription,
}

struct CurrentVersionChecker(Entity<VersionChecker>);

impl Global for CurrentVersionChecker {}

/// Loads what the last check found, and starts the daily loop if the check is on.
pub fn init(cx: &mut App) {
    let checker = cx.new(VersionChecker::new);
    cx.set_global(CurrentVersionChecker(checker));
}

/// A version check that found nothing and never asks, for a test of what shows
/// its notice. Turn the check off in the Settings too: a change of them can
/// start it.
#[cfg(test)]
pub fn init_off(cx: &mut App) {
    let checker = cx.new(|cx| VersionChecker {
        check: VersionCheck::default(),
        checking: None,
        _settings_changed: settings::observe(cx, VersionChecker::settings_changed),
    });
    cx.set_global(CurrentVersionChecker(checker));
}

/// Calls `on_change` after each change that can change the notice.
pub fn observe<V: 'static>(
    cx: &mut Context<V>,
    mut on_change: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    let checker = cx.global::<CurrentVersionChecker>().0.clone();
    cx.observe(&checker, move |view, _, cx| on_change(view, cx))
}

/// The notice for a release newer than this build, when there is one.
pub fn notice(cx: &App) -> Option<impl IntoElement + use<>> {
    let release = cx
        .global::<CurrentVersionChecker>()
        .0
        .read(cx)
        .check
        .notice(&settings::get(cx), env!("CARGO_PKG_VERSION"))?;

    Some(
        h_flex()
            .gap_2()
            .px_6()
            .py_2()
            .text_sm()
            .bg(cx.theme().info.opacity(0.15))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(format!("ChiBeChi {} is available.", release.version))
            // Opens the page in the browser only when the user clicks. A
            // button, not a link, so Tab reaches it and Return opens it.
            .child(
                Button::new("new-version")
                    .link()
                    .small()
                    .label("Open the release page")
                    .on_click(move |_, _, cx| cx.open_url(&release.url)),
            ),
    )
}

impl VersionChecker {
    fn new(cx: &mut Context<Self>) -> Self {
        let on = settings::get(cx).check_for_new_versions;
        Self {
            check: support_folder::load(FILE_NAME, read_version_check_file),
            checking: on.then(|| Self::check_daily(cx)),
            _settings_changed: settings::observe(cx, Self::settings_changed),
        }
    }

    /// Starts or stops the daily loop when the user turns the check on or off.
    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let on = settings::get(cx).check_for_new_versions;
        if on != self.checking.is_some() {
            // Dropping the task stops its loop.
            self.checking = on.then(|| Self::check_daily(cx));
            cx.notify();
        }
    }

    /// Asks GitHub for the newest release whenever a check is due, until the
    /// task is dropped.
    fn check_daily(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(due) =
                    this.update(cx, |this, cx| this.check.is_due(&settings::get(cx), now()))
                else {
                    break;
                };
                if due {
                    let response = cx
                        .background_executor()
                        .spawn(async { latest_release::fetch(LATEST_RELEASE_URL) })
                        .await;
                    if this
                        .update(cx, |this, cx| this.record(response, cx))
                        .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor().timer(WAKE_EVERY).await;
            }
        })
    }

    /// Records a check, saves it for the next launch and updates the notice.
    fn record(&mut self, response: Result<ReleaseResponse, String>, cx: &mut Context<Self>) {
        if let Err(error) = self.check.record(now(), response) {
            eprintln!(
                "ChiBeChi could not check for a new version, and tries again tomorrow: {error}"
            );
        }
        support_folder::save(FILE_NAME, |file| {
            write_version_check_file(file, &self.check)
        });
        cx.notify();
    }
}

fn now() -> Timestamp {
    Timestamp::from(SystemTime::now())
}
