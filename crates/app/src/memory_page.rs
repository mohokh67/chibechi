use std::time::Duration;

use chibechi_core::{MemoryMetric, Metric, Monitor, Platform, Point, Resource, TimeRange};
use gpui::{AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled, div, px};
use gpui_component::{h_flex, scroll::ScrollableElement, v_flex};

use crate::metric_view;
use crate::top_list::{self, Rows};

/// The Memory page: memory pressure over time, the memory categories, swap
/// on live charts, and the Processes that use the most memory.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let pressure = live(monitor, MemoryMetric::Pressure, |metric, points| {
        metric_view::level_timeline(metric, points, cx).into_any_element()
    });
    let categories = MemoryMetric::CATEGORIES.map(|metric| {
        let card = live(monitor, metric, |metric, points| {
            let current = points.last().map(|point| &point.value);
            metric_view::value_card(metric, current, cx).into_any_element()
        });
        div().flex_1().min_w(px(200.)).child(card)
    });
    let swap = MemoryMetric::SWAP.map(|metric| {
        live(monitor, metric, |metric, points| {
            metric_view::live_chart(metric, points, sample_interval, cx).into_any_element()
        })
    });

    v_flex()
        .id("memory-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(pressure)
        .child(h_flex().flex_wrap().gap_4().children(categories))
        .children(swap)
        .child(top_list::render(
            Resource::Memory,
            Rows::Picked,
            monitor,
            cx,
        ))
        .overflow_y_scrollbar()
}

/// `show`s the Live points of `metric`, or why there are none.
fn live(
    monitor: &Monitor<impl Platform>,
    metric: MemoryMetric,
    show: impl FnOnce(&Metric, Vec<Point>) -> AnyElement,
) -> AnyElement {
    match monitor.memory(metric, TimeRange::Live) {
        Ok(points) => show(metric.metric(), points),
        Err(error) => div().child(error.to_string()).into_any_element(),
    }
}
