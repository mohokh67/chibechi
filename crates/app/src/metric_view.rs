//! Shows any core Metric the same way on every page: its name with a
//! plain-words tooltip, a "?" button that opens the longer explanation, the
//! current value and Level, and a chart with Level bands and a legend, live
//! ([`live_chart`]) or over a range from History ([`range_chart`]). A page
//! shows a new metric by defining it in the core and passing it to these.

use std::rc::Rc;
use std::time::Duration;

use chibechi_core::{LIVE_SPAN, Level, Levels, Metric, Point, TimeRange, Timestamp, Value};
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

use crate::palette::level_color;

/// The height of a live chart, its x-axis labels included.
const CHART_HEIGHT: f32 = 240.;

/// The space `LineChart` keeps below the plot for its x-axis labels (its
/// private `AXIS_GAP`). The Level bands stop above it.
const X_AXIS_GAP: f32 = TEXT_SIZE + TEXT_GAP * 4.;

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
        .child(legend(metric, cx))
}

/// A card with `metric` over a `range` from History: the value and Level at
/// the `picked` moment (or at the newest point), a chart of `points` with
/// Level bands and a mark at the picked moment, and a legend. A click on the
/// chart picks the moment of the nearest point and passes it to `on_pick`.
pub fn range_chart(
    metric: &Metric,
    points: &[RangePoint],
    range: TimeRange,
    picked: Option<Timestamp>,
    on_pick: impl Fn(Timestamp, &mut Window, &mut App) + 'static,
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
        .child(legend(metric, cx))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Click the chart to see the top Processes at that moment."),
        )
}

/// The frame of a metric's card. Cards are keyed by the metric's name, so
/// several fit on one page.
fn card(metric: &Metric, cx: &App) -> Stateful<Div> {
    v_flex()
        .id(metric.name)
        .gap_3()
        .p_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
}

/// The name and current value, which show the one-sentence summary on hover,
/// and the "?" button. `when` names the stretch of time a value from
/// History averages.
fn header(
    metric: &Metric,
    current: Option<&Value<f64>>,
    when: Option<SharedString>,
    cx: &App,
) -> impl IntoElement {
    let tooltip = plain_words_tooltip(metric.summary);
    let value = current.map_or_else(
        || String::from("Unavailable: no Sample yet"),
        |value| metric.format(value),
    );
    let level = current
        .and_then(|value| metric.level(value))
        .zip(metric.levels);

    h_flex()
        .justify_between()
        .gap_4()
        .child(
            h_flex()
                .gap_1()
                .child(div().id("name").child(metric.name).tooltip(tooltip.clone()))
                .child(help(metric)),
        )
        .child(
            h_flex()
                .id("value")
                .gap_2()
                .child(value)
                .children(level.map(|(level, levels)| level_chip(levels.name(level), level)))
                .children(when.map(|when| {
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("from {when}"))
                }))
                .tooltip(tooltip),
        )
}

/// A tooltip with one plain-words sentence, such as a metric's summary.
pub fn plain_words_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + Clone + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).max_w(px(320.)).build(window, cx)
}

/// The "?" button, which opens the long plain-words explanation.
fn help(metric: &Metric) -> impl IntoElement {
    Popover::new("help")
        .trigger(
            Button::new("help-button")
                .ghost()
                .xsmall()
                .label("?")
                .accessibility_label(format!("What {} means", metric.name)),
        )
        .w(px(360.))
        .gap_2()
        .text_sm()
        .child(div().font_semibold().child(metric.name))
        .child(metric.explanation)
}

fn level_chip(name: &'static str, level: Level) -> impl IntoElement {
    div().px_2().rounded_md().bg(level_color(level)).child(name)
}

/// The live chart: the line over the green, yellow and red bands.
fn chart(
    metric: &Metric,
    points: Vec<Point>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let newest = points.last().map(|point| point.timestamp);
    let age = move |point: &Point| -> SharedString {
        let seconds = newest.map_or(0, |newest| newest.duration_since(point.timestamp).as_secs());
        if seconds == 0 {
            "now".into()
        } else {
            format!("{seconds}s ago").into()
        }
    };
    let point_count = (LIVE_SPAN.as_millis() / sample_interval.as_millis()) as usize + 1;

    let line = line(metric, points, cx)
        .x(age)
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
/// picks the point the user clicks.
fn range_plot(
    metric: &Metric,
    points: &[RangePoint],
    range: TimeRange,
    picked: Option<usize>,
    on_pick: impl Fn(Timestamp, &mut Window, &mut App) + 'static,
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
    let moments = points.iter().map(|point| point.point.timestamp).collect();

    plot(metric)
        .child(line)
        .children(mark)
        .child(plot_area().child(pick_layer(moments, on_pick).size_full()))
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
        .tooltip_value(move |datum: &T, _| {
            let value = &datum.point().value;
            let text = metric.format(value);
            match metric.level(value).zip(metric.levels) {
                Some((level, levels)) => format!("{text} ({})", levels.name(level)).into(),
                None => text.into(),
            }
        });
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
fn pick_layer(
    moments: Rc<[Timestamp]>,
    on_pick: impl Fn(Timestamp, &mut Window, &mut App) + 'static,
) -> impl IntoElement + Styled {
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
    let Levels {
        yellow_from,
        red_from,
        ..
    } = metric.levels?;
    // Each band's highest and lowest value, top band first.
    let bands = [
        (Level::Red, top, red_from),
        (Level::Yellow, red_from, yellow_from),
        (Level::Green, yellow_from, 0.),
    ];

    let bands = plot_area().children(bands.map(|(level, high, low)| {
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

/// What each band color means, with a swatch per Level.
fn legend(metric: &Metric, cx: &App) -> impl IntoElement {
    h_flex()
        .flex_wrap()
        .gap_4()
        .text_sm()
        .children(metric.legend().into_iter().flatten().map(|(level, text)| {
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
        }))
}
