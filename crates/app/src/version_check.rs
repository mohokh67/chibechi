//! The version check in the app: while the daily check is on, ChiBeChi asks
//! GitHub Releases once a day for the newest release, and the main window shows
//! a notice with a link when it is newer than this build. "Check for updates"
//! in the sidebar asks at once, also while the daily check is off, and shows
//! the answer there.

use std::time::{Duration, SystemTime};
#[cfg(test)]
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use chibechi::latest_release;
use chibechi_core::{
    CheckAnswer, LATEST_RELEASE_URL, Release, ReleaseResponse, Timestamp, VersionCheck,
    read_version_check_file, write_version_check_file,
};
use gpui::{
    App, AppContext, Context, ElementId, Entity, Global, InteractiveElement, IntoElement,
    ParentElement, Styled, Subscription, Task, div,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};

use crate::{settings, support_folder};

const FILE_NAME: &str = "version-check.json";

/// The version of this build.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How often the daily loop wakes to see if a check is due. A timer does not
/// run while the Mac sleeps, so the loop does not wait a full day at once.
const WAKE_EVERY: Duration = Duration::from_secs(60 * 60);

/// Asks for the newest release, off the main thread.
type Ask = Box<dyn Fn(&App) -> Task<Result<ReleaseResponse, String>>>;

/// Holds what the version check found, runs the daily loop while the daily
/// check is on, and answers a check by hand.
struct VersionChecker {
    check: VersionCheck,
    /// The daily loop. `None` while the daily check is off.
    checking: Option<Task<()>>,
    /// The request that runs now, for the daily check, for a click or for
    /// both. It is not part of the daily loop, so that turning the daily check
    /// off does not stop a check by hand, and there is never a second one.
    request: Option<Task<()>>,
    by_hand: CheckByHand,
    ask: Ask,
    save: fn(&VersionCheck),
    _settings_changed: Subscription,
}

/// How far the user's own check is.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum CheckByHand {
    /// The user asked nothing, or the answer is out of date.
    #[default]
    NotAsked,
    Checking,
    Answered(CheckAnswer),
}

struct CurrentVersionChecker(Entity<VersionChecker>);

impl Global for CurrentVersionChecker {}

/// Loads what the last check found, and starts the daily loop if the daily
/// check is on.
pub fn init(cx: &mut App) {
    let check = support_folder::load(FILE_NAME, read_version_check_file);
    let ask = |cx: &App| {
        cx.background_executor()
            .spawn(async { latest_release::fetch(LATEST_RELEASE_URL) })
    };
    let save = |check: &VersionCheck| {
        support_folder::save(FILE_NAME, |file| write_version_check_file(file, check));
    };
    start(check, Box::new(ask), save, cx);
}

fn start(check: VersionCheck, ask: Ask, save: fn(&VersionCheck), cx: &mut App) {
    let checker = cx.new(|cx| VersionChecker::new(check, ask, save, cx));
    cx.set_global(CurrentVersionChecker(checker));
}

/// Calls `on_change` after each change that can change the notice or what the
/// sidebar shows.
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
        .notice(&settings::get(cx), VERSION)?;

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
            .child(release_link("new-version", release)),
    )
}

/// A link to the page of `release`. It opens in the browser only when the user
/// clicks. A button, so Tab reaches it and Return opens it.
fn release_link(id: impl Into<ElementId>, release: Release) -> Button {
    Button::new(id)
        .link()
        .small()
        .label("Open the release page")
        .on_click(move |_, _, cx| cx.open_url(&release.url))
}

/// Asks GitHub for the newest release because the user clicked. A click while
/// a request runs waits for the answer to that one.
fn check_by_hand(cx: &mut App) {
    let checker = cx.global::<CurrentVersionChecker>().0.clone();
    checker.update(cx, |checker, cx| {
        checker.by_hand = CheckByHand::Checking;
        checker.ask(cx);
        cx.notify();
    });
}

/// How far the user's own check is now. An answer is gone after a day: by then
/// "You have the latest version" can be wrong.
pub fn by_hand(cx: &App) -> CheckByHand {
    let checker = cx.global::<CurrentVersionChecker>().0.read(cx);
    match &checker.by_hand {
        CheckByHand::Answered(_) if checker.check.is_out_of_date(now()) => CheckByHand::NotAsked,
        by_hand => by_hand.clone(),
    }
}

/// The version of this build for the sidebar, with the answer to the user's
/// own check and the link that starts one.
pub fn sidebar_part(by_hand: &CheckByHand) -> impl IntoElement {
    // One link in every state, so it keeps the keyboard focus.
    let (label, answer) = match by_hand {
        CheckByHand::NotAsked => ("Check for updates", None),
        CheckByHand::Checking => ("Checking…", None),
        CheckByHand::Answered(answer) => ("Check for updates", Some(answer)),
    };
    let release = match answer {
        Some(CheckAnswer::NewerRelease(release)) => Some(release.clone()),
        Some(CheckAnswer::LatestVersion | CheckAnswer::CouldNotCheck(_)) | None => None,
    };
    v_flex()
        .w_full()
        .items_start()
        .gap_1()
        .text_sm()
        .child(format!("Version {VERSION}"))
        .children(answer.map(|answer| {
            div()
                .debug_selector(|| "check-answer".into())
                .max_w_full()
                .child(answer.text())
        }))
        .children(release.map(|release| {
            release_link("release-page", release).debug_selector(|| "release-page".into())
        }))
        .child(
            Button::new("check-for-updates")
                .link()
                .small()
                .label(label)
                .debug_selector(|| "check-for-updates".into())
                .on_click(|_, _, cx| check_by_hand(cx)),
        )
}

impl VersionChecker {
    fn new(check: VersionCheck, ask: Ask, save: fn(&VersionCheck), cx: &mut Context<Self>) -> Self {
        let on = settings::get(cx).check_for_new_versions;
        Self {
            check,
            checking: on.then(|| Self::check_daily(cx)),
            request: None,
            by_hand: CheckByHand::default(),
            ask,
            save,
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
            while this
                .update(cx, |this, cx| {
                    if this.check.is_due(&settings::get(cx), now()) {
                        this.ask(cx);
                    }
                })
                .is_ok()
            {
                cx.background_executor().timer(WAKE_EVERY).await;
            }
        })
    }

    /// Asks GitHub for the newest release, unless a request runs already.
    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.request.is_some() {
            return;
        }
        let response = (self.ask)(cx);
        self.request = Some(cx.spawn(async move |this, cx| {
            let response = response.await;
            this.update(cx, |this, cx| this.record(response, cx)).ok();
        }));
    }

    /// Records a check, saves it for the next launch, and updates the notice
    /// and the sidebar.
    fn record(&mut self, response: Result<ReleaseResponse, String>, cx: &mut Context<Self>) {
        self.request = None;
        let recorded = self.check.record(now(), response);
        if let Err(error) = &recorded {
            eprintln!("ChiBeChi could not check for a new version: {error}");
        }
        self.by_hand = match self.by_hand {
            CheckByHand::Checking => CheckByHand::Answered(self.check.answer(&recorded, VERSION)),
            // The daily check knows better than an earlier answer, and the
            // notice shows what it found.
            CheckByHand::NotAsked | CheckByHand::Answered(_) => CheckByHand::NotAsked,
        };
        (self.save)(&self.check);
        cx.notify();
    }
}

fn now() -> Timestamp {
    Timestamp::from(SystemTime::now())
}

/// Stands in for GitHub in a test, so no test sends a request: it counts the
/// requests, and answers each after [`FakeGitHub::DELAY`].
#[cfg(test)]
pub struct FakeGitHub {
    pub asked: Cell<usize>,
    pub answer: RefCell<Result<ReleaseResponse, String>>,
}

#[cfg(test)]
impl FakeGitHub {
    pub const DELAY: Duration = Duration::from_millis(100);

    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            asked: Cell::new(0),
            answer: RefCell::new(Err("a test asks nobody".to_owned())),
        })
    }

    /// Answers from now on with HTTP status 200 and a release tagged `tag`.
    pub fn release(&self, tag: &str) {
        *self.answer.borrow_mut() = Ok(ReleaseResponse {
            status: 200,
            body: format!(r#"{{"tag_name":"{tag}"}}"#).into_bytes(),
        });
    }
}

/// A version check that never checked before, asks `github` and saves nothing,
/// for a test. The daily check runs as the Settings say, so turn it off there
/// for a test that is not about it.
#[cfg(test)]
pub fn init_fake(github: Rc<FakeGitHub>, cx: &mut App) {
    let ask = move |cx: &App| {
        github.asked.set(github.asked.get() + 1);
        let answer = github.answer.borrow().clone();
        let executor = cx.background_executor().clone();
        cx.background_executor().spawn(async move {
            executor.timer(FakeGitHub::DELAY).await;
            answer
        })
    };
    start(VersionCheck::default(), Box::new(ask), |_| {}, cx);
}

#[cfg(test)]
mod tests {
    use chibechi_core::VERSION_CHECK_INTERVAL;
    use gpui::TestAppContext;

    use super::*;

    /// Starts the version check with a GitHub whose newest release is
    /// 99.0.0.
    fn start(daily: bool, cx: &mut TestAppContext) -> Rc<FakeGitHub> {
        let github = FakeGitHub::new();
        github.release("v99.0.0");
        cx.update(|cx| {
            settings::init_unsaved(cx);
            set_daily(daily, cx);
            init_fake(github.clone(), cx);
        });
        cx.run_until_parked();
        github
    }

    fn set_daily(on: bool, cx: &mut App) {
        settings::update(cx, |settings| settings.check_for_new_versions = on);
    }

    fn wait_for_answer(cx: &mut TestAppContext) {
        cx.executor().advance_clock(FakeGitHub::DELAY);
        cx.run_until_parked();
    }

    fn by_hand_text(cx: &mut TestAppContext) -> Option<String> {
        match cx.update(|cx| by_hand(cx)) {
            CheckByHand::Answered(answer) => Some(answer.text()),
            CheckByHand::NotAsked | CheckByHand::Checking => None,
        }
    }

    fn notice_shows(cx: &mut TestAppContext) -> bool {
        cx.update(|cx| {
            let checker = cx.global::<CurrentVersionChecker>().0.read(cx);
            let notice = checker.check.notice(&settings::get(cx), VERSION);
            notice.is_some()
        })
    }

    #[gpui::test]
    fn with_the_daily_check_off_nothing_is_sent_until_a_click_and_its_answer_shows(
        cx: &mut TestAppContext,
    ) {
        let github = start(false, cx);
        cx.executor().advance_clock(3 * VERSION_CHECK_INTERVAL);
        cx.run_until_parked();
        assert_eq!(github.asked.get(), 0);

        cx.update(check_by_hand);
        assert_eq!(cx.update(|cx| by_hand(cx)), CheckByHand::Checking);
        wait_for_answer(cx);

        assert_eq!(github.asked.get(), 1);
        assert_eq!(by_hand_text(cx).unwrap(), "99.0.0 is available");
        assert!(!notice_shows(cx));
        // The notice shows the same release once the daily check is on, and
        // the click was the check of the day.
        cx.update(|cx| set_daily(true, cx));
        wait_for_answer(cx);
        assert!(notice_shows(cx));
        assert_eq!(github.asked.get(), 1);
    }

    #[gpui::test]
    fn clicks_while_a_check_runs_send_no_second_request(cx: &mut TestAppContext) {
        let github = start(false, cx);

        for _ in 0..3 {
            cx.update(check_by_hand);
            cx.run_until_parked();
        }
        assert_eq!(github.asked.get(), 1);
        wait_for_answer(cx);
        assert!(by_hand_text(cx).is_some());

        // The user can ask again after the answer.
        github.release(VERSION);
        cx.update(check_by_hand);
        assert_eq!(by_hand_text(cx), None);
        wait_for_answer(cx);
        assert_eq!(github.asked.get(), 2);
        assert_eq!(by_hand_text(cx).unwrap(), "You have the latest version");
    }

    #[gpui::test]
    fn a_click_during_the_daily_check_shows_the_answer_to_that_one(cx: &mut TestAppContext) {
        let github = start(true, cx);
        assert_eq!(github.asked.get(), 1);
        assert_eq!(cx.update(|cx| by_hand(cx)), CheckByHand::NotAsked);

        cx.update(check_by_hand);
        // Turned off after the click: the user still gets the answer.
        cx.update(|cx| set_daily(false, cx));
        wait_for_answer(cx);

        assert_eq!(github.asked.get(), 1);
        assert_eq!(by_hand_text(cx).unwrap(), "99.0.0 is available");
    }

    #[gpui::test]
    fn the_daily_check_on_and_off_during_a_check_by_hand_changes_nothing(cx: &mut TestAppContext) {
        let github = start(false, cx);
        cx.update(check_by_hand);

        for on in [true, false, true] {
            cx.update(|cx| set_daily(on, cx));
            cx.run_until_parked();
        }
        assert_eq!(cx.update(|cx| by_hand(cx)), CheckByHand::Checking);
        wait_for_answer(cx);

        assert_eq!(github.asked.get(), 1);
        assert_eq!(by_hand_text(cx).unwrap(), "99.0.0 is available");
    }

    #[gpui::test]
    fn a_later_daily_check_takes_an_earlier_answer_away(cx: &mut TestAppContext) {
        let github = start(false, cx);
        github.release(VERSION);
        cx.update(check_by_hand);
        wait_for_answer(cx);
        assert_eq!(by_hand_text(cx).unwrap(), "You have the latest version");

        // As when the daily check is due.
        github.release("v99.0.0");
        cx.update(|cx| {
            let checker = cx.global::<CurrentVersionChecker>().0.clone();
            checker.update(cx, VersionChecker::ask);
            set_daily(true, cx);
        });
        wait_for_answer(cx);

        assert!(notice_shows(cx));
        assert_eq!(cx.update(|cx| by_hand(cx)), CheckByHand::NotAsked);
    }

    #[gpui::test]
    fn a_daily_check_alone_shows_no_answer_in_the_sidebar(cx: &mut TestAppContext) {
        let github = start(true, cx);
        wait_for_answer(cx);

        assert_eq!(github.asked.get(), 1);
        assert!(notice_shows(cx));
        assert_eq!(cx.update(|cx| by_hand(cx)), CheckByHand::NotAsked);
    }
}
