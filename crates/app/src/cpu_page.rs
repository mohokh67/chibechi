use std::time::Duration;

use chibechi_core::{LIVE_SPAN, Monitor, Platform, Point, TimeRange, Value};
use gpui::{App, IntoElement, ParentElement, SharedString, Styled, div, px};
use gpui_component::{ActiveTheme, chart::LineChart, v_flex};

/// The CPU page: total CPU load on a live chart.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let body = match monitor.total_cpu(TimeRange::Live) {
        Ok(points) => total_cpu_chart(points, sample_interval, cx).into_any_element(),
        Err(error) => div().child(error.to_string()).into_any_element(),
    };

    v_flex()
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("CPU"))
        .child(body)
}

fn total_cpu_chart(points: Vec<Point>, sample_interval: Duration, cx: &App) -> impl IntoElement {
    let current = points.last().map_or_else(
        || String::from("Unavailable: no Sample yet"),
        |point| format_percent(&point.value),
    );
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

    v_flex()
        .gap_2()
        .p_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .child(
            div()
                .flex()
                .justify_between()
                .child("Total CPU load")
                .child(current),
        )
        .child(
            div().h(px(240.)).child(
                LineChart::new(points)
                    .x(age)
                    // An unavailable point is NaN, which the chart leaves out
                    // instead of drawing it as 0.
                    .y(|point| point.value.available().copied().unwrap_or(f64::NAN))
                    .y_domain(0., 100.)
                    .y_axis(true)
                    .y_tick_format(|percent| format!("{percent:.0}%"))
                    .point_count(point_count)
                    .x_tick_count(3)
                    .linear()
                    .appear(false)
                    .name("Total CPU load")
                    .tooltip_value(|point, _| format_percent(&point.value).into())
                    .accessibility_label(format!(
                        "Total CPU load, last {} seconds",
                        LIVE_SPAN.as_secs()
                    )),
            ),
        )
}

/// A load percent as the user reads it, or why it is unavailable.
fn format_percent(value: &Value<f64>) -> String {
    match value {
        Value::Available(percent) => format!("{percent:.1}%"),
        Value::Unavailable(reason) => format!("Unavailable: {reason}"),
    }
}
