//! Shows any core Metric the same way on every page: its name with a
//! plain-words tooltip, a "?" button that opens the longer explanation, the
//! current value and Level, and a chart with Level bands and a legend, live
//! ([`live_chart`]) or over a range from History ([`range_chart`]). A page
//! shows a new metric by defining it in the core and passing it to these,
//! [`value_card`], [`value_rows`], [`value_line`], [`level_bars`] or, for a
//! Level that macOS reports itself, [`level_timeline`].

use std::rc::Rc;
use std::time::Duration;

use chibechi_core::{DataMode, LIVE_SPAN, Level, Metric, Point, TimeRange, Timestamp, Unit, Value};
use gpui::{
    AnyView, App, CursorStyle, Div, HitboxBehavior, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window, canvas, div, px, relative,
};
use gpui_component::{
    ActiveTheme, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    chart::LineChart,
    h_flex,
    plot::{
        AxisLabelPlacement,
        label::{TEXT_GAP, TEXT_SIZE},
    },
    popover::Popover,
    tooltip::Tooltip,
    v_flex,
};

use crate::keyboard;
use crate::limited_mode;
use crate::palette::{level_area, level_color};

/// The height of a live chart, its x-axis labels included.
const CHART_HEIGHT: f32 = 240.;

/// The space `LineChart` keeps below the plot for its x-axis labels (its
/// private `AXIS_GAP`). The Level bands stop above it.
const X_AXIS_GAP: f32 = TEXT_SIZE + TEXT_GAP * 4.;

/// The height of a bar in [`level_bars`].
const BAR_HEIGHT: f32 = 96.;

/// What to do when the user picks a moment on a chart.
pub type OnPick = Rc<dyn Fn(Timestamp, &mut Window, &mut App)>;

/// One point of a chart over a range from History, with the labels it
/// shows. They are made once for each read of History, not for every frame.
#[derive(Clone)]
pub struct RangePoint {
    pub point: Point,
    /// The x-axis label, such as "14:00".
    pub label: SharedString,
    /// The stretch of time the point averages, in full, such as
    /// "Tue 23 Dec 02:00 to 04:00".
    pub when: SharedString,
}

/// What a chart draws one point from.
trait Datum: 'static {
    fn point(&self) -> &Point;
}

impl Datum for Point {
    fn point(&self) -> &Point {
        self
    }
}

impl Datum for RangePoint {
    fn point(&self) -> &Point {
        &self.point
    }
}

/// A card with `metric`'s name, current value and Level, and a live chart of
/// `points` with Level bands and a legend.
pub fn live_chart(
    metric: &Metric,
    points: Vec<Point>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let current = points.last().map(|point| point.value.clone());

    card(metric, cx)
        .child(header(metric, current.as_ref(), None, cx))
        .child(chart(metric, points, sample_interval, cx))
        .children(legend(metric, cx))
}

/// A card with `metric` over a `range` from History: the value and Level at
/// the `picked` moment (or at the newest point), a chart of `points` with
/// Level bands and a mark at the picked moment, and a legend. A click on the
/// chart picks the moment of the nearest point and passes it to `on_pick`, and
/// so do the arrow keys while the chart has the focus. The value and stretch
/// of time above the chart are those its tooltip shows for the point.
pub fn range_chart(
    metric: &Metric,
    points: &[RangePoint],
    range: TimeRange,
    picked: Option<Timestamp>,
    on_pick: OnPick,
    cx: &App,
) -> impl IntoElement {
    let picked = picked.and_then(|moment| {
        points
            .iter()
            .position(|point| point.point.timestamp == moment)
    });
    let shown = picked.map(|index| &points[index]).or(points.last());

    card(metric, cx)
        .child(header(
            metric,
            shown.map(|point| &point.point.value),
            shown.map(|point| point.when.clone()),
            cx,
        ))
        .child(range_plot(metric, points, range, picked, on_pick, cx))
        .children(legend(metric, cx))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "Click the chart, or focus it and press the arrow keys, to see the top \
                     Processes at that moment.",
                ),
        )
}

/// A card with `metric`'s name, current value and Level, and its legend, for
/// a value shown without a chart, such as a battery's cycle count.
pub fn value_card(metric: &Metric, current: Option<&Value<f64>>, cx: &App) -> impl IntoElement {
    card(metric, cx)
        .child(header(metric, current, None, cx))
        .children(legend(metric, cx))
}

/// A card with `metric`'s name, one row per item of `rows` with its label,
/// value and Level, and the legend. For a metric with several current values
/// and no chart, such as the load average over 1, 5 and 15 minutes.
pub fn value_rows(
    metric: &Metric,
    rows: impl IntoIterator<Item = (&'static str, Value<f64>)>,
    cx: &App,
) -> impl IntoElement {
    card(metric, cx)
        .child(title(metric))
        .children(rows.into_iter().map(|(label, value)| {
            h_flex()
                .id(label)
                .justify_between()
                .gap_4()
                .child(label)
                .child(reading(metric, Some(&value)))
        }))
        .children(legend(metric, cx))
}

/// One line with `metric`'s name and its value and Level, for a short list
/// of different metrics such as an Overview tile. Both show the metric's
/// one-sentence summary on hover.
pub fn value_line(metric: &Metric, value: &Value<f64>) -> impl IntoElement {
    h_flex()
        .id(metric.name)
        .justify_between()
        .gap_4()
        .child(
            div()
                .id("name")
                .child(metric.name)
                .tooltip(plain_words_tooltip(metric.summary)),
        )
        .child(reading(metric, Some(value)))
}

/// A card with `metric`'s name, `current` value and Level, one bar per item
/// of `bars` filled up to its value in its Level color, and the legend. For
/// one metric over several parts, such as the load of each core of a
/// cluster. While any bar's value is unavailable, the card shows why
/// instead of the bars, so no bar can pass for 0.
pub fn level_bars(
    metric: &Metric,
    current: &Value<f64>,
    bars: Vec<(SharedString, Value<f64>)>,
    cx: &App,
) -> impl IntoElement {
    let unavailable = bars.iter().find_map(|(_, value)| match value {
        Value::Unavailable(reason) => Some(reason),
        Value::Available(_) => None,
    });
    let body = match unavailable {
        Some(reason) => div().child(reason.text()).into_any_element(),
        None => h_flex()
            .flex_wrap()
            .gap_2()
            .children(
                bars.into_iter()
                    .map(|(label, value)| bar(metric, label, value, cx)),
            )
            .into_any_element(),
    };

    card(metric, cx)
        .child(header(metric, Some(current), None, cx))
        .child(body)
        .children(legend(metric, cx))
}

/// A card with `metric`'s name and current Level, and a strip with one
/// green, yellow or red cell per point, oldest first, for a metric whose
/// value is a Level that macOS reports itself ([`Unit::Level`]).
pub fn level_timeline(metric: &Metric, points: Vec<Point>, cx: &App) -> impl IntoElement {
    let current = points.last().map(|point| point.value.clone());
    let newest = points.last().map(|point| point.timestamp);
    let oldest = points.first().map(|point| point.timestamp);
    let cells = points.into_iter().enumerate().map(|(index, point)| {
        let level = metric.level(&point.value);
        let tooltip = format!(
            "{}, {}",
            metric.format(&point.value),
            age(newest, point.timestamp)
        );
        // A point with no Level stays empty instead of looking green.
        let cell = match level {
            Some(level) => level_area(level),
            None => div().border_1().border_color(cx.theme().border),
        };
        cell.id(("cell", index))
            .flex_1()
            .h_full()
            .rounded_sm()
            .tooltip(plain_words_tooltip(tooltip))
    });

    card(metric, cx)
        .child(header(metric, current.as_ref(), None, cx))
        .child(
            v_flex()
                .gap_1()
                .child(h_flex().id("strip").h(px(32.)).gap_px().children(cells))
                .child(
                    h_flex()
                        .justify_between()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .children(oldest.map(|oldest| age(newest, oldest)))
                        .child("now"),
                ),
        )
        .children(legend(metric, cx))
}

/// The bordered box of a metric's card, keyed by the metric's name so several
/// cards fit on one page.
fn card(metric: &Metric, cx: &App) -> Stateful<Div> {
    v_flex()
        .id(metric.name)
        .gap_3()
        .p_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
}

/// One line with `metric`'s name, "?" button and `value`, for a page that
/// shows a value of one Process without a chart. In Limited Mode (`mode`) a
/// value that needs the Helper links to the install step. The other views
/// here show values of the whole Mac, which never need the Helper.
pub fn value_row(
    metric: &Metric,
    value: &Value<f64>,
    mode: DataMode,
    cx: &App,
) -> impl IntoElement {
    let reading = match value {
        Value::Unavailable(reason) if mode.links_to_install(reason) => {
            limited_mode::unavailable("value", reason.text(), reason, true, cx)
        }
        _ => reading(metric, Some(value)).into_any_element(),
    };
    h_flex()
        .id(metric.name)
        .justify_between()
        .gap_4()
        .child(title(metric))
        .child(reading)
}

/// The name and "?" button, and the current value and Level. `when` names
/// the stretch of time a value from History averages.
fn header(
    metric: &Metric,
    current: Option<&Value<f64>>,
    when: Option<SharedString>,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .justify_between()
        .gap_4()
        .child(title(metric))
        .child(
            h_flex()
                .gap_2()
                .child(reading(metric, current))
                .children(when.map(|when| {
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("from {when}"))
                })),
        )
}

/// The name, which shows the one-sentence summary on hover, and the "?"
/// button.
fn title(metric: &Metric) -> impl IntoElement {
    explained_name(metric.name, metric.summary, metric.explanation)
}

/// A value and its Level, which show the one-sentence summary on hover.
fn reading(metric: &Metric, value: Option<&Value<f64>>) -> impl IntoElement {
    let level = value
        .and_then(|value| metric.level(value))
        .zip(metric.levels);
    // The value of a Level metric is its Level, which the chip already shows.
    let text = (metric.unit != Unit::Level || level.is_none()).then(|| {
        value.map_or_else(
            || String::from("Unavailable: no Sample yet"),
            |value| metric.format(value),
        )
    });

    h_flex()
        .id("value")
        .gap_2()
        .children(text)
        .children(level.map(|(level, levels)| level_chip(levels.name(level), level)))
        .tooltip(plain_words_tooltip(metric.summary))
}

/// A tooltip with one plain-words sentence, such as a metric's summary.
pub fn plain_words_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + Clone + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).max_w(px(320.)).build(window, cx)
}

/// A metric's or field's `name`, which shows the one-sentence `summary` on
/// hover, and the "?" button that opens the longer `explanation`.
pub fn explained_name(
    name: &'static str,
    summary: &'static str,
    explanation: &'static str,
) -> impl IntoElement {
    h_flex()
        .gap_1()
        .child(
            div()
                .id("name")
                .child(name)
                .tooltip(plain_words_tooltip(summary)),
        )
        .child(help(name, explanation))
}

/// The "?" button, which opens the long plain-words explanation.
fn help(name: &'static str, explanation: &'static str) -> impl IntoElement {
    Popover::new("help")
        .trigger(
            Button::new("help-button")
                .ghost()
                .xsmall()
                .label("?")
                .accessibility_label(format!("What {name} means")),
        )
        .w(px(360.))
        .gap_2()
        .text_sm()
        .child(div().font_semibold().child(name))
        .child(explanation)
}

fn level_chip(name: &'static str, level: Level) -> impl IntoElement {
    div().px_2().rounded_md().bg(level_color(level)).child(name)
}

/// A value as the user reads it, with its Level's name when it has one:
/// "72.0% (Busy)".
fn value_and_level(metric: &Metric, value: &Value<f64>) -> String {
    let text = metric.format(value);
    match metric.level(value).zip(metric.levels) {
        Some((level, levels)) => format!("{text} ({})", levels.name(level)),
        None => text,
    }
}

/// One bar of [`level_bars`], with its value below. The bar fills up to the
/// value on the unit's scale, or stays empty for a unit with no fixed top.
/// On hover it shows its label, value and Level.
fn bar(metric: &Metric, label: SharedString, value: Value<f64>, cx: &App) -> impl IntoElement {
    let tooltip = format!("{label}: {}", value_and_level(metric, &value));
    let level = metric.level(&value);
    let fill = value
        .available()
        .zip(metric.unit.full_scale())
        .map(|(&value, top)| {
            level
                .map_or_else(|| div().bg(cx.theme().muted_foreground), level_area)
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(relative((value / top).clamp(0., 1.) as f32))
        });
    let short = value
        .available()
        .map(|&value| metric.unit.format_scale(value));

    v_flex()
        .id(label)
        .w(px(44.))
        .items_center()
        .gap_1()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(BAR_HEIGHT))
                .overflow_hidden()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_sm()
                .children(fill),
        )
        .child(div().text_xs().children(short))
        .tooltip(plain_words_tooltip(tooltip))
}

/// The live chart: the line over the green, yellow and red bands.
fn chart(
    metric: &Metric,
    points: Vec<Point>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let newest = points.last().map(|point| point.timestamp);
    let point_count = (LIVE_SPAN.as_millis() / sample_interval.as_millis()) as usize + 1;

    let line = line(metric, points, cx)
        .x(move |point: &Point| age(newest, point.timestamp))
        .point_count(point_count)
        .x_tick_count(3)
        .accessibility_label(format!(
            "{}, last {} seconds",
            metric.name,
            LIVE_SPAN.as_secs()
        ));

    plot(metric).child(line)
}

/// The chart of a range from History: the line over the green, yellow and
/// red bands, a mark at the `picked` point, and a clear layer on top that
/// picks the point the user clicks. The arrow keys move from the picked
/// point, or from the newest one, whose value shows while none is picked.
fn range_plot(
    metric: &Metric,
    points: &[RangePoint],
    range: TimeRange,
    picked: Option<usize>,
    on_pick: OnPick,
    cx: &App,
) -> impl IntoElement {
    let line = line(metric, points.to_vec(), cx)
        .x(|point: &RangePoint| point.label.clone())
        .tooltip_title(|point| point.when.clone())
        .x_tick_count(3)
        .accessibility_label(format!("{}, last {range}", metric.name));
    // The points sit evenly from the left edge of the plot to its right edge.
    let last = points.len().saturating_sub(1).max(1) as f32;
    let mark = picked.map(|index| {
        plot_area().child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(index as f32 / last))
                .ml(px(-1.))
                .w(px(2.))
                .bg(cx.theme().foreground),
        )
    });
    let moments: Rc<[Timestamp]> = points.iter().map(|point| point.point.timestamp).collect();
    let (shown, count) = (picked.or(moments.len().checked_sub(1)), moments.len());
    let chart = plot(metric)
        .id("moments")
        .child(line)
        .children(mark)
        .child(plot_area().child(pick_layer(moments.clone(), on_pick.clone()).size_full()));

    keyboard::steps(chart, shown, count, move |index, window, cx| {
        on_pick(moments[index], window, cx);
    })
}

/// A line chart of `metric` with the look every chart shares. The caller
/// sets its x axis.
fn line<T: Datum>(metric: &Metric, data: Vec<T>, cx: &App) -> LineChart<T, SharedString, f64> {
    let metric = *metric;
    let line = LineChart::new(data)
        .id("chart")
        // An unavailable point is NaN, which the chart leaves out instead of
        // drawing it as 0.
        .y(|datum: &T| datum.point().value.available().copied().unwrap_or(f64::NAN))
        // No headroom above the top and the labels inside the plot, so the
        // plot fills the chart above the x axis, where the Level bands are.
        .y_padding(0., 0.)
        .y_axis(true)
        .y_axis_label_placement(AxisLabelPlacement::Inside)
        .y_tick_format(move |value| metric.unit.format_scale(value))
        .stroke(cx.theme().foreground)
        .linear()
        .appear(false)
        .name(metric.name)
        .tooltip_value(move |datum: &T, _| value_and_level(&metric, &datum.point().value).into());
    // A unit with no fixed top lets the chart scale to its data.
    match metric.unit.full_scale() {
        Some(top) => line.y_domain(0., top),
        None => line,
    }
}

/// The box a chart draws in, with the Level bands behind the plot.
fn plot(metric: &Metric) -> Div {
    div()
        .relative()
        .h(px(CHART_HEIGHT))
        .children(level_bands(metric))
}

/// The plot of a chart: all of it above the x-axis labels.
fn plot_area() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom(px(X_AXIS_GAP))
}

/// A clear layer over the plot. A click on it picks the nearest of the
/// evenly spaced `moments` and passes it to `on_pick`.
fn pick_layer(moments: Rc<[Timestamp]>, on_pick: OnPick) -> impl IntoElement + Styled {
    canvas(
        // Normal, not blocking, so the chart under it still shows its
        // tooltip.
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                let Some(last) = moments.len().checked_sub(1) else {
                    return;
                };
                if !phase.bubble()
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                let fraction =
                    ((event.position.x - bounds.left()) / bounds.size.width).clamp(0., 1.);
                let index = (fraction * last as f32).round() as usize;
                on_pick(moments[index], window, cx);
            });
        },
    )
}

/// The green, yellow and red bands behind the plot, each covering the values
/// of its Level, or `None` for a metric with no Levels or no fixed top.
fn level_bands(metric: &Metric) -> Option<impl IntoElement> {
    let top = metric.unit.full_scale()?;
    let [(bottom, _), (middle, low), (upper, high)] = metric.levels?.bands();
    // Each band's highest and lowest value, top band first.
    let bands = [(upper, top, high), (middle, high, low), (bottom, low, 0.)];

    let bands = plot_area().children(bands.map(|(level, high, low)| {
        level_area(level)
            .absolute()
            .left_0()
            .right_0()
            .top(relative(((top - high) / top) as f32))
            .h(relative(((high - low) / top) as f32))
    }));
    Some(bands)
}

/// How long before `newest` a point at `timestamp` was taken, as a chart
/// label: "now", "12s ago".
fn age(newest: Option<Timestamp>, timestamp: Timestamp) -> SharedString {
    let seconds = newest.map_or(0, |newest| newest.duration_since(timestamp).as_secs());
    if seconds == 0 {
        "now".into()
    } else {
        format!("{seconds}s ago").into()
    }
}

/// What each Level color means, with a swatch per Level, or `None` for a
/// metric with no Levels.
fn legend(metric: &Metric, cx: &App) -> Option<impl IntoElement> {
    let entries = metric.legend()?;
    Some(
        h_flex()
            .flex_wrap()
            .gap_4()
            .text_sm()
            .children(entries.map(|(level, text)| {
                h_flex()
                    .gap_1p5()
                    // Big enough to show the Level's pattern.
                    .child(
                        level_area(level)
                            .size_4()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border),
                    )
                    .child(text)
            })),
    )
}
