//! Shows any core Metric the same way on every page: its name with a
//! plain-words tooltip, a "?" button that opens the longer explanation, the
//! current value and Level, and a live chart with Level bands and a legend.
//! A page shows a new metric by defining it in the core and passing it to
//! [`live_chart`], [`value_card`], [`value_rows`], [`level_bars`] or, for a
//! Level that macOS reports itself, [`level_timeline`].

use std::time::Duration;

use chibechi_core::{LIVE_SPAN, Level, Metric, Point, Timestamp, Unit, Value};
use gpui::{
    AnyView, App, Div, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px, relative,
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

use crate::palette::level_color;

/// The height of a live chart, its x-axis labels included.
const CHART_HEIGHT: f32 = 240.;

/// The space `LineChart` keeps below the plot for its x-axis labels (its
/// private `AXIS_GAP`). The Level bands stop above it.
const X_AXIS_GAP: f32 = TEXT_SIZE + TEXT_GAP * 4.;

/// The height of a bar in [`level_bars`].
const BAR_HEIGHT: f32 = 96.;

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
        .child(header(metric, current.as_ref()))
        .child(chart(metric, points, sample_interval, cx))
        .children(legend(metric, cx))
}

/// A card with `metric`'s name, current value and Level, and its legend, for
/// a value shown without a chart, such as a battery's cycle count.
pub fn value_card(metric: &Metric, current: Option<&Value<f64>>, cx: &App) -> impl IntoElement {
    card(metric, cx)
        .child(header(metric, current))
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
        .child(header(metric, Some(current)))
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
        let cell = div()
            .id(("cell", index))
            .flex_1()
            .h_full()
            .rounded_sm()
            .tooltip(plain_words_tooltip(tooltip));
        // A point with no Level stays empty instead of looking green.
        match level {
            Some(level) => cell.bg(level_color(level)),
            None => cell.border_1().border_color(cx.theme().border),
        }
    });

    card(metric, cx)
        .child(header(metric, current.as_ref()))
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
/// shows a value without a chart.
pub fn value_row(metric: &Metric, value: &Value<f64>) -> impl IntoElement {
    div().id(metric.name).child(header(metric, Some(value)))
}

/// The name and "?" button, and the current value and Level.
fn header(metric: &Metric, current: Option<&Value<f64>>) -> impl IntoElement {
    h_flex()
        .justify_between()
        .gap_4()
        .child(title(metric))
        .child(reading(metric, current))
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
    let color = metric
        .level(&value)
        .map_or(cx.theme().muted_foreground, level_color);
    let fill = value
        .available()
        .zip(metric.unit.full_scale())
        .map(|(&value, top)| {
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(relative((value / top).clamp(0., 1.) as f32))
                .bg(color)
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
    let metric = *metric;
    let newest = points.last().map(|point| point.timestamp);
    let point_count = (LIVE_SPAN.as_millis() / sample_interval.as_millis()) as usize + 1;

    let line = LineChart::new(points)
        .id("chart")
        .x(move |point| age(newest, point.timestamp))
        // An unavailable point is NaN, which the chart leaves out instead of
        // drawing it as 0.
        .y(|point| point.value.available().copied().unwrap_or(f64::NAN))
        // No headroom above the top and the labels inside the plot, so the
        // plot fills the chart above the x axis, where the Level bands are.
        .y_padding(0., 0.)
        .y_axis(true)
        .y_axis_label_placement(AxisLabelPlacement::Inside)
        .y_tick_format(move |value| metric.unit.format_scale(value))
        .stroke(cx.theme().foreground)
        .point_count(point_count)
        .x_tick_count(3)
        .linear()
        .appear(false)
        .name(metric.name)
        .tooltip_value(move |point, _| value_and_level(&metric, &point.value).into())
        .accessibility_label(format!(
            "{}, last {} seconds",
            metric.name,
            LIVE_SPAN.as_secs()
        ));
    // A unit with no fixed top lets the chart scale to its data.
    let line = match metric.unit.full_scale() {
        Some(top) => line.y_domain(0., top),
        None => line,
    };

    div()
        .relative()
        .h(px(CHART_HEIGHT))
        .children(level_bands(&metric))
        .child(line)
}

/// The green, yellow and red bands behind the plot, each covering the values
/// of its Level, or `None` for a metric with no Levels or no fixed top.
fn level_bands(metric: &Metric) -> Option<impl IntoElement> {
    let top = metric.unit.full_scale()?;
    let [(bottom, _), (middle, low), (upper, high)] = metric.levels?.bands();
    // Each band's highest and lowest value, top band first.
    let bands = [(upper, top, high), (middle, high, low), (bottom, low, 0.)];

    let bands = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom(px(X_AXIS_GAP))
        .children(bands.map(|(level, high, low)| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(relative(((top - high) / top) as f32))
                .h(relative(((high - low) / top) as f32))
                .bg(level_color(level))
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
                    .child(
                        div()
                            .size_3()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(level_color(level)),
                    )
                    .child(text)
            })),
    )
}
