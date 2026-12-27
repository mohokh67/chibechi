//! The time range every page shows, picked in the toolbar: Live, or a range
//! from History (1 hour, 24 hours, 30 days), with the moment the user picked
//! on one of its charts. A page draws its charts and top Processes through
//! [`TimeRangeView`], so it follows the picked range by itself.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use chibechi_core::{
    Metric, Monitor, Platform, Point, Process, QueryError, RANGE_POINTS, Resource, TimeRange,
    Timestamp,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, Window, div, phi, px, rems,
};
use gpui_component::{
    ActiveTheme, Selectable, Sizable,
    button::{Button, ButtonGroup},
    h_flex,
};
use jiff::tz::TimeZone;

use crate::metric_view::{self, OnPick, RangePoint, plain_words_tooltip};
use crate::{settings, top_list};

/// How long a range shows what it read from History before it reads it
/// again. Each read is a SQLite query on the main thread, under the lock the
/// sampling thread waits for, so it runs about once a minute, never for each
/// Sample.
const REFRESH_EVERY: Duration = Duration::from_secs(60);

/// How a moment from History is written, such as "Tue 23 Dec 03:04".
const MOMENT_FORMAT: &str = "%a %-d %b %H:%M";

/// The picked time range and moment, and what was last read from History
/// for them.
pub struct TimeRangeView {
    range: TimeRange,
    /// The moment picked on a chart of `range`, if any.
    moment: Option<Timestamp>,
    on_pick: OnPick,
    /// When the reads below started, or `None` while nothing is read.
    read_at: Option<Instant>,
    /// The chart points of `range`, by metric name.
    charts: HashMap<&'static str, Result<Vec<RangePoint>, QueryError>>,
    /// The Processes History saved for `moment`.
    processes: Option<Result<Vec<Process>, QueryError>>,
}

impl TimeRangeView {
    /// Starts on Live. `on_pick` runs when the user picks a moment on a
    /// chart, and should call [`TimeRangeView::pick`].
    pub fn new(on_pick: OnPick) -> Self {
        Self {
            range: TimeRange::Live,
            moment: None,
            on_pick,
            read_at: None,
            charts: HashMap::new(),
            processes: None,
        }
    }

    pub fn range(&self) -> TimeRange {
        self.range
    }

    /// Shows `range` from now on. A new range forgets the picked moment.
    pub fn set_range(&mut self, range: TimeRange) {
        if range != self.range {
            self.range = range;
            self.moment = None;
            self.forget();
        }
    }

    /// Picks `moment`, so pages show the Processes History saved for it.
    pub fn pick(&mut self, moment: Timestamp) {
        if Some(moment) != self.moment {
            self.moment = Some(moment);
            self.processes = None;
        }
    }

    /// Whether the window needs drawing for a new Sample. Live always does.
    /// A range from History changes only when it is read again: this
    /// forgets the reads once they are [`REFRESH_EVERY`] old, so the next
    /// draw reads again, and says yes only then.
    pub fn needs_redraw(&mut self) -> bool {
        if self.range == TimeRange::Live {
            return true;
        }
        if self
            .read_at
            .is_some_and(|read_at| read_at.elapsed() < REFRESH_EVERY)
        {
            return false;
        }
        self.forget();
        true
    }

    /// A card with `metric` over the picked range. `query` gives the
    /// metric's points for a range, such as `|range| monitor.total_cpu(range)`.
    pub fn chart(
        &mut self,
        metric: &Metric,
        query: impl FnOnce(TimeRange) -> Result<Vec<Point>, QueryError>,
        cx: &App,
    ) -> AnyElement {
        let range = self.range;
        if range == TimeRange::Live {
            return match query(range) {
                Ok(points) => {
                    let interval = settings::get(cx).update_rate.interval();
                    metric_view::live_chart(metric, points, interval, cx).into_any_element()
                }
                Err(error) => div().child(error.to_string()).into_any_element(),
            };
        }
        let read_at = &mut self.read_at;
        let points = self.charts.entry(metric.name).or_insert_with(|| {
            read_at.get_or_insert_with(Instant::now);
            query(range).map(|points| range_points(points, range))
        });
        match points {
            Ok(points) => metric_view::range_chart(
                metric,
                points,
                range,
                self.moment,
                self.on_pick.clone(),
                cx,
            )
            .into_any_element(),
            Err(error) => div().child(error.to_string()).into_any_element(),
        }
    }

    /// A card with the top Processes by `resource`: those of the newest
    /// Sample when Live, else those History saved for the picked moment.
    pub fn top_list(
        &mut self,
        resource: Resource,
        monitor: &Monitor<impl Platform>,
        cx: &App,
    ) -> AnyElement {
        if self.range == TimeRange::Live {
            top_list::render(resource, monitor, cx).into_any_element()
        } else {
            top_list::render_saved(resource, self.saved_processes(monitor), cx).into_any_element()
        }
    }

    /// The Processes History saved for the minute of the picked moment, and
    /// that minute as the user reads it. Or why there are none to show.
    pub fn saved_processes(
        &mut self,
        monitor: &Monitor<impl Platform>,
    ) -> Result<(String, &[Process]), String> {
        let Some(moment) = self.moment else {
            return Err(String::from(
                "Pick a moment on a chart, such as Total CPU load on the CPU page, with a click \
                 or the arrow keys, to see the Processes History saved for it.",
            ));
        };
        let read_at = &mut self.read_at;
        let processes = self.processes.get_or_insert_with(|| {
            read_at.get_or_insert_with(Instant::now);
            monitor.processes_at(moment)
        });
        let minute = moment_text(moment);
        match processes {
            Ok(processes) if !processes.is_empty() => Ok((minute, processes)),
            Ok(_) => Err(format!(
                "History has no Processes for {minute}. ChiBeChi saves each minute when it \
                 ends, and nothing while it is not running."
            )),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Forgets every read, so the next draw reads History again.
    fn forget(&mut self) {
        self.read_at = None;
        self.charts.clear();
        self.processes = None;
    }
}

/// What the toolbar shows: the time range picker, or "Live only" on a page
/// that shows only live data, such as Ports.
#[derive(Clone, Copy, PartialEq)]
pub struct ToolbarContent {
    pub range: TimeRange,
    pub live_only: bool,
}

impl ToolbarContent {
    /// The height the toolbar takes by itself: a small button or a line of
    /// small text (rounded to the screen's pixels, as gpui does), with the
    /// space around it and the border.
    pub fn height(&self, window: &Window) -> Pixels {
        let rem = window.rem_size();
        let content = if self.live_only {
            window.pixel_snap(phi().to_pixels(rems(0.875).into(), rem))
        } else {
            rem * 1.5
        };
        content + rem + px(1.)
    }
}

/// The toolbar. `on_change` gets the range the user picks.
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

    h_flex()
        .size_full()
        .justify_end()
        .px_6()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(picker)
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
    use gpui::{Context, Render, TestAppContext};
    use gpui_component::v_flex;

    use super::*;

    /// The toolbar at the height it takes by itself.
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

    #[gpui::test]
    fn the_toolbar_is_given_the_height_its_content_needs(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        for (live_only, scale) in [(false, 1.), (false, 2.), (true, 1.), (true, 2.)] {
            let content = ToolbarContent {
                range: TimeRange::Live,
                live_only,
            };
            let (_, cx) = cx.add_window_view(|_, _| Host(content));
            cx.simulate_scale_factor_change(scale);
            cx.run_until_parked();

            let height = cx.update(|window, _| content.height(window));
            let bounds = cx.debug_bounds("toolbar").unwrap();
            assert_eq!(bounds.size.height, height, "{live_only} at {scale}");
        }
    }
}
