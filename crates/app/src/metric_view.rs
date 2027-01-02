//! Shows any core Metric the same way on every page: its name with a
//! plain-words tooltip, a "?" button that opens the longer explanation, the
//! current value and Level, and a chart with a Level rail and a legend, live
//! ([`live_chart`]) or over a range from History ([`range_chart`]). A page
//! shows a new metric by defining it in the core and passing it to these,
//! [`value_card`], [`value_rows`], [`value_line`], [`level_bars`] or, for a
//! Level that macOS reports itself, [`level_timeline`].

use std::rc::Rc;
use std::time::Duration;

use chibechi_core::{
    ChartFill, DataMode, LIVE_SPAN, Level, Metric, Point, TimeRange, Timestamp, Unit, Value,
};
use gpui::{
    AnyView, App, Bounds, ContentMask, CursorStyle, Div, HitboxBehavior, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Path, PathBuilder, Pixels,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px,
    relative,
};
use gpui_base::{PlotTheme, Spring};
use gpui_component::{
    ActiveTheme, Sizable, StyledExt, Theme,
    button::{Button, ButtonVariants},
    chart::LineChart,
    h_flex,
    plot::label::{TEXT_GAP, TEXT_SIZE},
    popover::Popover,
    tooltip::Tooltip,
    v_flex,
};

use crate::keyboard;
use crate::limited_mode;
use crate::palette::{level_area, level_color, plot_colors, text_on_level};
use crate::settings;
use crate::surface;

/// The height of a chart, its x-axis labels included.
const CHART_HEIGHT: f32 = 184.;

/// The space `LineChart` keeps below the plot for its x-axis labels (its
/// private `AXIS_GAP`). The scale and the Level rail stop above it.
const X_AXIS_GAP: f32 = TEXT_SIZE + TEXT_GAP * 4.;

/// The width of the scale left of a plot. It is the same for every value, so
/// the plots of a page line up and do not move: wide enough for the longest
/// label of a unit with a fixed top, such as "6,000 rpm", or of a size, such
/// as "512 bytes/s".
const SCALE_WIDTH: f32 = 52.;
const SIZE_SCALE_WIDTH: f32 = 72.;

/// The room above a plot for the upper half of the scale's top label.
const TOP_ROOM: f32 = 6.;

/// The width of the Level rail right of a plot. The Level patterns still
/// show on it.
const RAIL_WIDTH: f32 = 10.;

/// The height of a bar in [`level_bars`].
const LEVEL_BAR_HEIGHT: f32 = 72.;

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
/// `points` with a Level rail and a legend.
pub fn live_chart(
    metric: &Metric,
    points: Vec<Point>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let current = points.last().map(|point| point.value.clone());

    surface::card(metric.name, cx)
        .child(header(metric, current.as_ref(), None, cx))
        .child(chart(metric, points, sample_interval, cx))
        .children(legend(metric, cx))
}

/// A card with `metric` over a `range` from History: the value and Level at
/// the `picked` moment (or at the newest point), a chart of `points` with a
/// Level rail and a mark at the picked moment, and a legend. A click on the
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

    surface::card(metric.name, cx)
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
    surface::card(metric.name, cx)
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
    surface::card(metric.name, cx)
        .child(title(metric))
        .children(rows.into_iter().map(|(label, value)| {
            h_flex()
                .id(label)
                .flex_wrap()
                .justify_between()
                .gap_x_4()
                .child(label)
                .child(reading(metric, Some(&value), cx))
        }))
        .children(legend(metric, cx))
}

/// `metric`'s name with its value and Level below, for a short list of
/// different metrics such as an Overview tile. Both show the metric's
/// one-sentence summary on hover.
pub fn value_line(metric: &Metric, value: &Value<f64>, cx: &App) -> impl IntoElement {
    v_flex()
        .id(metric.name)
        .child(
            div()
                .id("name")
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(metric.name)
                .tooltip(plain_words_tooltip(metric.summary)),
        )
        .child(div().text_lg().child(reading(metric, Some(value), cx)))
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

    surface::card(metric.name, cx)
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
            Some(level) => level_area(level, cx),
            None => div().border_1().border_color(cx.theme().border),
        };
        cell.id(("cell", index))
            .flex_1()
            .h_full()
            .rounded_sm()
            .tooltip(plain_words_tooltip(tooltip))
    });

    surface::card(metric.name, cx)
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
        _ => reading(metric, Some(value), cx).into_any_element(),
    };
    h_flex()
        .id(metric.name)
        .flex_wrap()
        .justify_between()
        .gap_x_4()
        .child(title(metric))
        .child(reading)
}

/// The name and "?" button, and below them the current value and Level.
/// `when` names the stretch of time a value from History averages.
fn header(
    metric: &Metric,
    current: Option<&Value<f64>>,
    when: Option<SharedString>,
    cx: &App,
) -> impl IntoElement {
    v_flex().gap_1().child(title(metric)).child(
        h_flex()
            .flex_wrap()
            .gap_x_3()
            .child(div().text_2xl().child(reading(metric, current, cx)))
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

/// A value, in the text size around it, and its Level. Both show the
/// one-sentence summary on hover. In a narrow box the Level goes below the
/// value.
fn reading(metric: &Metric, value: Option<&Value<f64>>, cx: &App) -> impl IntoElement {
    let level = value
        .and_then(|value| metric.level(value))
        .zip(metric.levels);
    // The value of a Level metric is its Level, which the chip already shows.
    let text = (metric.unit != Unit::Level || level.is_none()).then(|| match value {
        Some(value @ Value::Available(_)) => surface::value(metric.format(value), cx),
        // A sentence, not a value, so small.
        missing => div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(missing.map_or_else(
                || String::from("Unavailable: no Sample yet"),
                |reason| metric.format(reason),
            )),
    });

    h_flex()
        .id("value")
        .flex_wrap()
        .gap_x_2()
        .children(text)
        .children(level.map(|(level, levels)| level_chip(levels.name(level), level, cx)))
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

/// A Level in words, on its color.
pub fn level_chip(name: &'static str, level: Level, cx: &App) -> impl IntoElement + use<> {
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(level_color(level, cx))
        .text_color(text_on_level(cx))
        .text_xs()
        .child(name)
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
                .map_or_else(
                    || div().bg(cx.theme().muted_foreground),
                    |level| level_area(level, cx),
                )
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
                .h(px(LEVEL_BAR_HEIGHT))
                .overflow_hidden()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_sm()
                .children(fill),
        )
        .child(div().text_xs().children(short))
        .tooltip(plain_words_tooltip(tooltip))
}

/// The live chart, with its scale and Level rail.
fn chart(
    metric: &Metric,
    points: Vec<Point>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let newest = points.last().map(|point| point.timestamp);
    let point_count = (LIVE_SPAN.as_millis() / sample_interval.as_millis()) as usize + 1;

    let scale = chart_scale(metric, &points);
    let fill = level_fill(metric, &points, point_count, cx);
    let line = line(metric, points, &scale, cx)
        .x(move |point: &Point| age(newest, point.timestamp))
        .point_count(point_count)
        .x_tick_count(3)
        .accessibility_label(format!(
            "{}, last {} seconds",
            metric.name,
            LIVE_SPAN.as_secs()
        ));

    let chart = plot()
        .children(fill)
        .children(level_lines(metric, cx))
        .child(line);
    framed(metric, &scale, chart, cx)
}

/// The chart of a range from History, with its scale and Level rail, a mark at
/// the `picked` point, and a clear layer on top that picks the point the user
/// clicks. The arrow keys move from the picked
/// point, or from the newest one, whose value shows while none is picked.
fn range_plot(
    metric: &Metric,
    points: &[RangePoint],
    range: TimeRange,
    picked: Option<usize>,
    on_pick: OnPick,
    cx: &App,
) -> impl IntoElement {
    let scale = chart_scale(metric, points);
    let line = line(metric, points.to_vec(), &scale, cx)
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
                .bg(cx.theme().link),
        )
    });
    let moments: Rc<[Timestamp]> = points.iter().map(|point| point.point.timestamp).collect();
    let (shown, count) = (picked.or(moments.len().checked_sub(1)), moments.len());
    let chart = plot()
        .children(level_fill(metric, points, points.len(), cx))
        .children(level_lines(metric, cx))
        .id("moments")
        .child(line)
        .children(mark)
        .child(plot_area().child(pick_layer(moments.clone(), on_pick.clone()).size_full()));

    let chart = keyboard::steps(chart, shown, count, move |index, window, cx| {
        on_pick(moments[index], window, cx);
    });
    framed(metric, &scale, chart, cx)
}

/// The values of the lines of a chart of `data`, from 0 up.
fn chart_scale<T: Datum>(metric: &Metric, data: &[T]) -> Vec<f64> {
    let highest = data
        .iter()
        .filter_map(|datum| datum.point().value.available().copied())
        .fold(0., f64::max);
    metric.unit.chart_scale(highest)
}

/// A line chart of `metric` with the lines of `scale` and the look every chart
/// shares.
/// The caller sets its x axis.
fn line<T: Datum>(
    metric: &Metric,
    data: Vec<T>,
    scale: &[f64],
    cx: &App,
) -> LineChart<T, SharedString, f64> {
    let metric = *metric;
    LineChart::new(data)
        .id("chart")
        // An unavailable point is NaN, which the chart leaves out instead of
        // drawing it as 0.
        .y(|datum: &T| datum.point().value.available().copied().unwrap_or(f64::NAN))
        // No headroom above the top and no labels of its own, so the plot
        // fills the chart above the x axis, next to the scale and the rail.
        .y_padding(0., 0.)
        .y_domain(0., scale[scale.len() - 1])
        .y_tick_count(scale.len())
        .stroke(cx.theme().foreground)
        .linear()
        .appear(false)
        .name(metric.name)
        .tooltip_value(move |datum: &T, _| value_and_level(&metric, &datum.point().value).into())
}

/// Sets whether the line and the dot that mark the value under the pointer glide
/// to the next value, on every chart, or are there at once. They glide at first,
/// and again after each change of the theme.
pub fn set_glide(glide: bool, cx: &mut App) {
    if glide {
        // Puts gpui-component's own motion back.
        Theme::sync_base(cx);
    } else {
        // Not `Spring::with_travel(false)`: the chart's tooltip sets that itself.
        let at_once = Spring::new(Duration::ZERO);
        let theme = gpui_base::Theme::global_mut(cx);
        let motion = theme.plot.motion().clone().with_pointer(at_once);
        theme.plot = PlotTheme::new().with_motion(motion);
    }
}

/// The box a chart draws in.
fn plot() -> Div {
    div().relative().flex_1().min_w_0().h_full()
}

/// `chart` between the labels of its `scale` and the Level rail. Both are outside the plot, so the line never crosses a label.
fn framed(metric: &Metric, scale: &[f64], chart: impl IntoElement, cx: &App) -> Div {
    let width = match metric.unit.full_scale() {
        Some(_) => SCALE_WIDTH,
        None => SIZE_SCALE_WIDTH,
    };
    let last = (scale.len() - 1) as f32;
    let labels = scale.iter().rev().enumerate().map(|(index, &value)| {
        div()
            .absolute()
            .right_0()
            .top(relative(index as f32 / last))
            // The middle of the label is at its line.
            .mt(px(-TEXT_SIZE / 2.))
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_SIZE))
            .whitespace_nowrap()
            .child(metric.unit.format_scale(value))
    });
    h_flex()
        .items_start()
        .gap_2()
        .pt(px(TOP_ROOM))
        .h(px(CHART_HEIGHT))
        .child(
            beside_plot(width)
                .text_color(cx.theme().muted_foreground)
                .children(labels),
        )
        .child(chart)
        .children(level_rail(metric, cx).map(|rail| beside_plot(RAIL_WIDTH).child(rail)))
}

/// A box `width` wide and as high as the plot of the chart next to it.
fn beside_plot(width: f32) -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(CHART_HEIGHT - TOP_ROOM - X_AXIS_GAP))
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

/// The part of a plot that has the values of one Level. `top` and `bottom` go
/// from 0 at the top of the plot to 1 at its bottom.
#[derive(Debug, PartialEq)]
struct LevelPart {
    level: Level,
    top: f32,
    bottom: f32,
}

/// The parts of `metric`'s plot, top part first, or `None` for a metric with no
/// Levels or no fixed top.
fn level_parts(metric: &Metric) -> Option<[LevelPart; 3]> {
    let full = metric.unit.full_scale()?;
    let [(bottom, _), (middle, low), (upper, high)] = metric.levels?.bands();
    let depth = |value: f64| ((full - value) / full) as f32;
    Some(
        [(upper, full, high), (middle, high, low), (bottom, low, 0.)].map(
            |(level, highest, lowest)| LevelPart {
                level,
                top: depth(highest),
                bottom: depth(lowest),
            },
        ),
    )
}

/// A rail with a green, a yellow and a red part, each as high as the values of
/// its Level on the scale next to it, or `None` for a metric with no Levels or
/// no fixed top.
fn level_rail(metric: &Metric, cx: &App) -> Option<impl IntoElement> {
    let parts = level_parts(metric)?;
    let rail = div().relative().size_full().children(parts.map(|part| {
        level_area(part.level, cx)
            .absolute()
            .left_0()
            .right_0()
            .top(relative(part.top))
            .h(relative(part.bottom - part.top))
    }));
    Some(rail)
}

/// The Level colors that fill the plot behind the line, as picked in Settings.
/// `data` takes the leading points of `count` that spread evenly over the
/// plot. `None` while no fill is picked, and for a metric with no Level rail.
fn level_fill<T: Datum>(
    metric: &Metric,
    data: &[T],
    count: usize,
    cx: &App,
) -> Option<impl IntoElement + use<T>> {
    if settings::get(cx).chart_fill == ChartFill::StripOnly {
        return None;
    }
    let parts = level_parts(metric)?.map(|part| (plot_colors(part.level, cx), part));
    let spots = line_spots(metric, data, count);
    let layer = canvas(
        |_, _, _| {},
        move |plot, _, window, _| {
            let area = parts[0]
                .0
                .under_line
                .and_then(|_| area_under_line(&spots, plot));
            for (colors, part) in &parts {
                let bounds = Bounds::from_corners(
                    spot_in(plot, 0., part.top),
                    spot_in(plot, 1., part.bottom),
                );
                if let Some(color) = colors.band {
                    window.paint_quad(fill(bounds, color));
                }
                // The same area for each Level, cut to the Level's part.
                if let (Some(area), Some(color)) = (&area, colors.under_line) {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        window.paint_path(area.clone(), color);
                    });
                }
            }
        },
    )
    .size_full();
    Some(plot_area().child(layer))
}

/// The area from the line through `spots` down to the bottom of `plot`, or
/// `None` while there is no line yet.
fn area_under_line(spots: &[(f32, f32)], plot: Bounds<Pixels>) -> Option<Path> {
    let [first, .., last] = spots else {
        return None;
    };
    let mut area = PathBuilder::fill();
    area.move_to(spot_in(plot, first.0, 1.));
    for &(x, y) in spots {
        area.line_to(spot_in(plot, x, y));
    }
    area.line_to(spot_in(plot, last.0, 1.));
    area.close();
    area.build().ok()
}

/// The place in `plot` at `x` and `y`, each from 0 to 1 from its top left.
fn spot_in(plot: Bounds<Pixels>, x: f32, y: f32) -> gpui::Point<Pixels> {
    point(
        plot.left() + plot.size.width * x,
        plot.top() + plot.size.height * y,
    )
}

/// Where the chart's line goes: the x and y of each point of `data`, each from
/// 0 to 1, from the top left of a plot for `count` points. Like the line, it
/// leaves out an unavailable point and joins the points beside it.
fn line_spots<T: Datum>(metric: &Metric, data: &[T], count: usize) -> Vec<(f32, f32)> {
    let Some(full) = metric.unit.full_scale() else {
        return Vec::new();
    };
    let last = count.saturating_sub(1).max(1) as f32;
    data.iter()
        .enumerate()
        .filter_map(|(index, datum)| {
            let value = datum.point().value.available()?;
            let depth = 1. - (value / full).clamp(0., 1.) as f32;
            Some((index as f32 / last, depth))
        })
        .collect()
}

/// A thin line over the plot where each Level of the Level rail ends, to show
/// when a value crossed it. The lines are whole, and those of the scale dashed.
fn level_lines(metric: &Metric, cx: &App) -> Option<impl IntoElement> {
    let top = metric.unit.full_scale()?;
    let [_, (_, low), (_, high)] = metric.levels?.bands();
    let color = cx.theme().muted_foreground.opacity(0.4);
    let lines = plot_area().children([low, high].map(|value| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(relative(((top - value) / top) as f32))
            .h_px()
            .bg(color)
    }));
    Some(lines)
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
            .gap_x_4()
            .gap_y_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .children(entries.map(|(level, text)| {
                h_flex()
                    .gap_1p5()
                    // Big enough to show the Level's pattern.
                    .child(
                        level_area(level, cx)
                            .size_3()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border),
                    )
                    .child(text)
            })),
    )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use chibechi_core::{TOTAL_CPU, Unavailable};

    use super::*;

    fn points(values: impl IntoIterator<Item = Option<f64>>) -> Vec<Point> {
        (0..)
            .zip(values)
            .map(|(second, value)| Point {
                timestamp: (UNIX_EPOCH + Duration::from_secs(second)).into(),
                value: value.map_or(
                    Value::Unavailable(Unavailable::NotRecorded),
                    Value::Available,
                ),
            })
            .collect()
    }

    #[test]
    fn the_level_parts_cover_the_whole_plot_without_a_gap() {
        let [upper, middle, bottom] = level_parts(&TOTAL_CPU).unwrap();

        assert_eq!(
            [upper.level, middle.level, bottom.level],
            [Level::Red, Level::Yellow, Level::Green]
        );
        assert_eq!((upper.top, bottom.bottom), (0., 1.));
        assert_eq!(upper.bottom, middle.top);
        assert_eq!(middle.bottom, bottom.top);
    }

    #[test]
    fn a_metric_with_no_levels_has_no_level_parts() {
        let metric = Metric {
            levels: None,
            ..TOTAL_CPU
        };

        assert_eq!(level_parts(&metric), None);
    }

    #[test]
    fn the_fill_follows_the_line_and_leaves_room_for_points_to_come() {
        let spots = line_spots(&TOTAL_CPU, &points([Some(0.), Some(50.), Some(100.)]), 5);

        assert_eq!(spots, [(0., 1.), (0.25, 0.5), (0.5, 0.)]);
    }

    #[test]
    fn the_fill_leaves_out_an_unavailable_point_as_the_line_does() {
        let spots = line_spots(&TOTAL_CPU, &points([Some(50.), None, Some(50.)]), 3);

        assert_eq!(spots, [(0., 0.5), (1., 0.5)]);
    }
}
