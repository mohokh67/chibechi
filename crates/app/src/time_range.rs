//! The time range every page shows, picked in the toolbar: Live, or a range
//! from History (1 hour, 24 hours, 30 days), with the moment the user picked
//! on one of its charts. A page draws its charts and top Processes through
//! [`TimeRangeView`], so it follows the picked range by itself.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use chibechi_core::{
    HistoryError, HistoryReader, Metric, Monitor, Platform, Point, Process, QueryError,
    RANGE_POINTS, Resource, SavedOverview, SharedMonitor, TOTAL_CPU, TimeRange, Timestamp,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Task, Window, div,
};
use gpui_component::{
    ActiveTheme, Selectable, Sizable,
    button::{Button, ButtonGroup},
};
use jiff::tz::TimeZone;

use crate::metric_view::{self, OnPick, RangePoint, plain_words_tooltip};
use crate::top_list::{self, Rows};
use crate::{settings, surface};

/// How long a range shows what it read from History before it reads it
/// again: about once a minute, never for each Sample.
const REFRESH_EVERY: Duration = Duration::from_secs(60);

/// How a moment from History is written, such as "Tue 23 Dec 03:04".
const MOMENT_FORMAT: &str = "%a %-d %b %H:%M";

/// The time range and moment the user picked, and what the pages show for
/// them. A read from History can take longer than a frame, so it runs in the
/// background ([`TimeRangeView::question`]), and until it ends the pages show
/// what they showed before.
pub struct TimeRangeView {
    /// The picked range, which the toolbar shows at once.
    picked: TimeRange,
    /// The moment picked on a chart of `picked`, if any.
    moment: Option<Timestamp>,
    on_pick: OnPick,
    /// The past range the pages show, or `None` while they show Live.
    shown: Option<SavedRange>,
    /// The Processes the pages show for a moment of `shown`, once one was
    /// picked.
    processes: Option<SavedProcesses>,
    /// What is being read. Dropping its task drops the answer, so every new
    /// pick does.
    reading: Option<(Question, Task<()>)>,
}

/// What the picked range and moment still need from History.
#[derive(Clone, Copy)]
pub struct Question {
    /// The range to read, or `None` while the one on show is new enough.
    range: Option<TimeRange>,
    moment: Option<Timestamp>,
    asked_at: Instant,
}

/// What History had for a [`Question`].
pub struct Answer {
    range: Option<SavedRange>,
    processes: Option<SavedProcesses>,
}

/// Everything the pages show of a past range, so that a change of the page
/// needs no read.
struct SavedRange {
    range: TimeRange,
    /// When the read started.
    read_at: Instant,
    /// The points of each chart that History has, by metric name.
    charts: HashMap<&'static str, Result<Vec<RangePoint>, QueryError>>,
    overview: Result<SavedOverview, QueryError>,
}

/// The Processes History saved for the minute of `moment`.
struct SavedProcesses {
    moment: Timestamp,
    processes: Result<Vec<Process>, QueryError>,
}

impl TimeRangeView {
    /// Starts on Live. `on_pick` runs when the user picks a moment on a
    /// chart, and should call [`TimeRangeView::pick`].
    pub fn new(on_pick: OnPick) -> Self {
        Self {
            picked: TimeRange::Live,
            moment: None,
            on_pick,
            shown: None,
            processes: None,
            reading: None,
        }
    }

    /// The range the user picked, for the toolbar.
    pub fn picked(&self) -> TimeRange {
        self.picked
    }

    /// The range the pages show: the picked one, or the one before it until
    /// History is read.
    pub fn range(&self) -> TimeRange {
        self.shown
            .as_ref()
            .map_or(TimeRange::Live, |shown| shown.range)
    }

    /// Picks `range`. A new range forgets the picked moment. Live shows at
    /// once, and a past range when its read ends.
    pub fn set_range(&mut self, range: TimeRange) {
        if range == self.picked {
            return;
        }
        self.picked = range;
        self.moment = None;
        self.reading = None;
        if range == TimeRange::Live {
            self.shown = None;
        }
        if range == self.range() {
            self.processes = None;
        }
    }

    /// Picks `moment`, so pages show the Processes History saved for it once
    /// they are read. A click on the chart of the range before, while the
    /// picked one is read, picks nothing.
    pub fn pick(&mut self, moment: Timestamp) {
        if self.picked == self.range() && Some(moment) != self.moment {
            self.moment = Some(moment);
            self.reading = None;
        }
    }

    /// What to read from History at the moment `now`, or `None` when nothing
    /// is missing, each read is newer than [`REFRESH_EVERY`], or it is being
    /// read already. The caller has it answered in the background
    /// ([`Question::read`]) by a task it gives to [`TimeRangeView::wait_for`].
    pub fn question(&self, now: Instant) -> Option<Question> {
        if self.picked == TimeRange::Live {
            return None;
        }
        let is_new = self.shown.as_ref().is_some_and(|shown| {
            shown.range == self.picked && now.duration_since(shown.read_at) < REFRESH_EVERY
        });
        let shown_moment = self.processes.as_ref().map(|saved| saved.moment);
        let range = (!is_new).then_some(self.picked);
        let moment = self
            .moment
            .filter(|moment| !is_new || shown_moment != Some(*moment));
        let asked = self
            .reading
            .as_ref()
            .is_some_and(|(asked, _)| (asked.range, asked.moment) == (range, moment));
        if asked || (range.is_none() && moment.is_none()) {
            return None;
        }
        Some(Question {
            range,
            moment,
            asked_at: now,
        })
    }

    /// Keeps `task`, which has `question` answered and gives the answer to
    /// [`TimeRangeView::show`]. It goes in place of one that still runs, whose
    /// answer is then dropped.
    pub fn wait_for(&mut self, question: Question, task: Task<()>) {
        self.reading = Some((question, task));
    }

    /// Shows `answer` on the pages from now on.
    pub fn show(&mut self, answer: Answer) {
        self.reading = None;
        if answer.range.is_some() {
            self.shown = answer.range;
            self.processes = None;
        }
        if answer.processes.is_some() {
            self.processes = answer.processes;
        }
    }

    /// The Overview of the past range on show, or `None` for Live.
    pub fn overview(&self) -> Option<&Result<SavedOverview, QueryError>> {
        self.shown.as_ref().map(|shown| &shown.overview)
    }

    /// A card with `metric` over the range on show. `query` gives the
    /// metric's points for Live, such as `|range| monitor.total_cpu(range)`.
    /// Those of a past range were read before ([`Question::read`]).
    pub fn chart(
        &self,
        metric: &Metric,
        query: impl FnOnce(TimeRange) -> Result<Vec<Point>, QueryError>,
        cx: &App,
    ) -> AnyElement {
        let Some(shown) = &self.shown else {
            return match query(TimeRange::Live) {
                Ok(points) => {
                    let interval = settings::get(cx).update_rate.interval();
                    metric_view::live_chart(metric, points, interval, cx).into_any_element()
                }
                Err(error) => div().child(error.to_string()).into_any_element(),
            };
        };
        match shown.charts.get(metric.name) {
            Some(Ok(points)) => metric_view::range_chart(
                metric,
                points,
                shown.range,
                self.mark(),
                self.on_pick.clone(),
                cx,
            )
            .into_any_element(),
            Some(Err(error)) => div().child(error.to_string()).into_any_element(),
            None => div()
                .child(QueryError::NotAvailableYet(shown.range).to_string())
                .into_any_element(),
        }
    }

    /// The moment to mark on the charts of the range on show: the picked one
    /// at once, so the arrow keys go on from it, or while another range is
    /// read, the one its Processes are from.
    fn mark(&self) -> Option<Timestamp> {
        if self.picked == self.range() {
            self.moment
        } else {
            self.processes.as_ref().map(|saved| saved.moment)
        }
    }

    /// A card with the top Processes by `resource`, as many as `rows` says:
    /// those of the newest Sample when Live, else those History saved for the
    /// picked moment.
    pub fn top_list(
        &self,
        resource: Resource,
        rows: Rows,
        monitor: &Monitor<impl Platform>,
        cx: &App,
    ) -> AnyElement {
        if self.shown.is_none() {
            top_list::render(resource, rows, monitor, cx).into_any_element()
        } else {
            top_list::render_saved(resource, rows, self.saved_processes(), cx).into_any_element()
        }
    }

    /// The Processes History saved for the minute of the picked moment, and
    /// that minute as the user reads it. Or why there are none to show.
    pub fn saved_processes(&self) -> Result<(String, &[Process]), String> {
        let Some(saved) = &self.processes else {
            return Err(String::from(
                "Pick a moment on a chart, such as Total CPU load on the CPU page, with a click \
                 or the arrow keys, to see the Processes History saved for it.",
            ));
        };
        let minute = moment_text(saved.moment);
        match &saved.processes {
            Ok(processes) if !processes.is_empty() => Ok((minute, processes)),
            Ok(_) => Err(format!(
                "History has no Processes for {minute}. ChiBeChi saves each minute when it \
                 ends, and nothing while it is not running."
            )),
            Err(error) => Err(error.to_string()),
        }
    }
}

impl Question {
    /// Reads the answer from the History of `monitor`. It takes many
    /// milliseconds, so call it off the main thread. It holds the Monitor
    /// only for a moment.
    pub fn read(self, monitor: &SharedMonitor<impl Platform>) -> Answer {
        let history = monitor.history_reader();
        Answer {
            range: self.range.map(|range| SavedRange {
                range,
                read_at: self.asked_at,
                charts: HashMap::from([(
                    TOTAL_CPU.name,
                    ask(&history, |history| history.range_total_cpu(range))
                        .map(|points| range_points(points, range)),
                )]),
                overview: ask(&history, |history| history.overview(range)),
            }),
            processes: self.moment.map(|moment| SavedProcesses {
                moment,
                processes: ask(&history, |history| history.processes_at(moment)),
            }),
        }
    }
}

/// What `read` finds in `history`, or why there is no History to read.
fn ask<T>(
    history: &Result<HistoryReader, QueryError>,
    read: impl FnOnce(&HistoryReader) -> Result<T, HistoryError>,
) -> Result<T, QueryError> {
    match history {
        Ok(history) => Ok(read(history)?),
        Err(error) => Err(error.clone()),
    }
}

/// What the toolbar shows: the title of the page, and the time range picker,
/// or "Live only" on a page that shows only live data, such as Ports.
#[derive(Clone, Copy, PartialEq)]
pub struct ToolbarContent {
    pub title: &'static str,
    pub range: TimeRange,
    pub live_only: bool,
}

/// The toolbar, which is also the title bar of the window. `on_change` gets
/// the range the user picks.
pub fn toolbar(
    content: &ToolbarContent,
    on_change: impl Fn(&TimeRange, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let picker = if content.live_only {
        div()
            .id("live-only")
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("Live only")
            .tooltip(plain_words_tooltip(
                "This page shows only what is happening now. ChiBeChi does not save its data \
                 to History.",
            ))
            .into_any_element()
    } else {
        ButtonGroup::new("time-range")
            .small()
            .children(TimeRange::ALL.iter().enumerate().map(|(index, option)| {
                Button::new(("time-range", index))
                    .label(option.to_string())
                    .selected(*option == content.range)
            }))
            .on_click(move |picked, window, cx| {
                if let Some(&index) = picked.first() {
                    on_change(&TimeRange::ALL[index], window, cx);
                }
            })
            .into_any_element()
    };

    surface::bar()
        .px_6()
        .child(surface::page_title(content.title, cx))
        // A double-click on the bar zooms the window, but not one on a button.
        .child(
            div()
                .id("picker")
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(picker),
        )
}

/// Gives each point of a `range` from History its labels, in local time.
/// Each point is the average of a stretch of time, so its full label names
/// the stretch: "Thu 24 Dec 14:00 to 16:00".
fn range_points(points: Vec<Point>, range: TimeRange) -> Vec<RangePoint> {
    let (label_format, start_format, end_format) = match range {
        TimeRange::Live | TimeRange::OneHour => ("%H:%M", "%H:%M:%S", "%H:%M:%S"),
        TimeRange::TwentyFourHours => ("%a %H:%M", MOMENT_FORMAT, "%H:%M"),
        TimeRange::ThirtyDays => ("%-d %b", MOMENT_FORMAT, "%H:%M"),
    };
    let length = range.span() / RANGE_POINTS as u32;
    let zone = TimeZone::system();
    points
        .into_iter()
        .map(|point| {
            let start = SystemTime::from(point.timestamp);
            let from = local_time(start, &zone, start_format);
            let to = local_time(start + length, &zone, end_format);
            RangePoint {
                label: local_time(start, &zone, label_format).into(),
                when: format!("{from} to {to}").into(),
                point,
            }
        })
        .collect()
}

/// A moment from History as the user reads it, such as "Tue 23 Dec 03:04".
pub fn moment_text(moment: Timestamp) -> String {
    local_time(moment.into(), &TimeZone::system(), MOMENT_FORMAT)
}

/// `time` in the Mac's time zone, written with the strftime `format`.
fn local_time(time: SystemTime, zone: &TimeZone, format: &str) -> String {
    jiff::Timestamp::try_from(time)
        .map(|time| {
            time.to_zoned_datetime(zone.clone())
                .strftime(format)
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use chibechi_core::{FakePlatform, read_sample_file};
    use gpui::{Context, Render, TestAppContext, px};
    use gpui_component::v_flex;

    use super::*;
    use crate::sampler::HistoryFolder;

    /// A Monitor whose History has one minute, and the moment it starts at.
    fn monitor(folder: &HistoryFolder) -> (SharedMonitor<FakePlatform>, Timestamp) {
        let history = folder.open();
        let samples = "{\"timestamp\":1766448000000}\n{\"timestamp\":1766448060000}";
        let samples = read_sample_file(samples.as_bytes()).unwrap();
        let moment = samples[0].timestamp;
        let monitor =
            SharedMonitor::new(Monitor::with_history(FakePlatform::new(samples), history));
        monitor.take_sample();
        monitor.take_sample();
        (monitor, moment)
    }

    fn live() -> TimeRangeView {
        TimeRangeView::new(Rc::new(|_, _, _| {}))
    }

    /// The range and the moment `time` wants read at `now`.
    fn wanted(
        time: &TimeRangeView,
        now: Instant,
    ) -> Option<(Option<TimeRange>, Option<Timestamp>)> {
        let question = time.question(now)?;
        Some((question.range, question.moment))
    }

    /// Has `time` read what it wants at `now`.
    fn read(time: &mut TimeRangeView, now: Instant, monitor: &SharedMonitor<FakePlatform>) {
        let answer = time.question(now).unwrap().read(monitor);
        time.show(answer);
    }

    #[test]
    fn a_past_range_is_read_once_a_minute() {
        let folder = HistoryFolder::new("once-a-minute");
        let (monitor, moment) = monitor(&folder);
        let (range, now) = (TimeRange::OneHour, Instant::now());
        let mut time = live();
        assert_eq!(wanted(&time, now), None);

        time.set_range(range);
        assert_eq!(wanted(&time, now), Some((Some(range), None)));
        let asked = time.question(now).unwrap();
        time.wait_for(asked, Task::ready(()));
        let slow = now + 2 * REFRESH_EVERY;
        assert_eq!(wanted(&time, slow), None, "it is being read");
        let answer = asked.read(&monitor);
        time.show(answer);
        assert_eq!(wanted(&time, now + REFRESH_EVERY / 2), None);

        // A moment leaves the range as it is.
        time.pick(moment);
        assert_eq!(wanted(&time, now), Some((None, Some(moment))));
        read(&mut time, now, &monitor);
        assert_eq!(wanted(&time, now + REFRESH_EVERY / 2), None);

        // Its minute can have been saved since, so it is read again too.
        let later = now + REFRESH_EVERY;
        assert_eq!(wanted(&time, later), Some((Some(range), Some(moment))));
        read(&mut time, later, &monitor);
        assert_eq!(wanted(&time, later), None);

        time.set_range(TimeRange::Live);
        assert_eq!(wanted(&time, later + REFRESH_EVERY), None);
    }

    #[test]
    fn the_pages_show_what_they_showed_before_until_the_read_ends() {
        let folder = HistoryFolder::new("shown-before");
        let (monitor, moment) = monitor(&folder);
        let now = Instant::now();
        let mut time = live();

        time.set_range(TimeRange::OneHour);
        assert_eq!(time.picked(), TimeRange::OneHour);
        assert_eq!(time.range(), TimeRange::Live);
        assert!(time.overview().is_none());
        read(&mut time, now, &monitor);
        assert_eq!(time.range(), TimeRange::OneHour);
        assert!(time.overview().unwrap().is_ok());

        // The mark moves at once, the Processes when they are read.
        time.pick(moment);
        assert_eq!(time.mark(), Some(moment));
        assert!(time.processes.is_none());
        read(&mut time, now, &monitor);
        assert!(time.processes.is_some());

        time.set_range(TimeRange::ThirtyDays);
        assert_eq!(time.range(), TimeRange::OneHour);
        assert_eq!(time.mark(), Some(moment));
        assert!(time.processes.is_some());
        // The chart on show is not of the picked range.
        time.pick(moment);
        assert_eq!(time.moment, None);
        read(&mut time, now, &monitor);
        assert_eq!(time.range(), TimeRange::ThirtyDays);
        assert_eq!(time.mark(), None);
        assert!(time.processes.is_none());

        // Back to Live needs no read.
        time.set_range(TimeRange::Live);
        assert_eq!(time.range(), TimeRange::Live);
    }

    #[test]
    fn going_back_to_the_range_on_show_forgets_the_moment_and_reads_nothing() {
        let folder = HistoryFolder::new("back");
        let (monitor, moment) = monitor(&folder);
        let now = Instant::now();
        let mut time = live();
        time.set_range(TimeRange::OneHour);
        read(&mut time, now, &monitor);
        time.pick(moment);
        read(&mut time, now, &monitor);

        time.set_range(TimeRange::ThirtyDays);
        time.wait_for(time.question(now).unwrap(), Task::ready(()));
        time.set_range(TimeRange::OneHour);

        assert!(time.reading.is_none());
        assert_eq!(wanted(&time, now), None);
        assert_eq!(time.mark(), None);
        assert!(time.processes.is_none());
    }

    #[test]
    fn a_read_that_fails_shows_why_until_the_next_one() {
        let samples = read_sample_file("{\"timestamp\":1766448000000}".as_bytes()).unwrap();
        let moment = samples[0].timestamp;
        // As when ChiBeChi cannot open its History.
        let monitor = SharedMonitor::new(Monitor::new(FakePlatform::new(samples)));
        monitor.take_sample();
        let now = Instant::now();
        let mut time = live();

        time.set_range(TimeRange::OneHour);
        read(&mut time, now, &monitor);
        time.pick(moment);
        read(&mut time, now, &monitor);

        let error = QueryError::NoHistory;
        assert_eq!(time.overview(), Some(&Err(error.clone())));
        assert_eq!(time.saved_processes(), Err(error.to_string()));
        assert_eq!(wanted(&time, now), None);
        assert!(wanted(&time, now + REFRESH_EVERY).is_some());
    }

    /// The toolbar in a box that lets it take the height it wants.
    struct Host(ToolbarContent);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            v_flex().w(px(700.)).items_start().child(
                div()
                    .w_full()
                    .debug_selector(|| String::from("toolbar"))
                    .child(toolbar(&self.0, |_, _, _| {}, cx)),
            )
        }
    }

    /// `MainWindow` gives the toolbar this height, because gpui does not
    /// measure a kept part.
    #[gpui::test]
    fn the_toolbar_has_the_height_of_the_bar(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        for (live_only, scale) in [(false, 1.), (false, 2.), (true, 1.), (true, 2.)] {
            let content = ToolbarContent {
                title: "Overview",
                range: TimeRange::Live,
                live_only,
            };
            let (_, cx) = cx.add_window_view(|_, _| Host(content));
            cx.simulate_scale_factor_change(scale);
            cx.run_until_parked();

            let bounds = cx.debug_bounds("toolbar").unwrap();
            assert_eq!(
                bounds.size.height,
                surface::BAR_HEIGHT,
                "{live_only} at {scale}"
            );
        }
    }
}
