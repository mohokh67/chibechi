use std::time::Duration;

use chibechi_core::{Monitor, Platform, Resource, TOTAL_CPU, TimeRange};
use gpui::{App, InteractiveElement, IntoElement, ParentElement, Styled, div};
use gpui_component::{scroll::ScrollableElement, v_flex};

use crate::{metric_view, top_list};

/// The CPU page: total CPU load on a live chart, and the Processes that use
/// the most CPU.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let body = match monitor.total_cpu(TimeRange::Live) {
        Ok(points) => {
            metric_view::live_chart(&TOTAL_CPU, points, sample_interval, cx).into_any_element()
        }
        Err(error) => div().child(error.to_string()).into_any_element(),
    };

    v_flex()
        .id("cpu-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("CPU"))
        .child(body)
        .child(top_list::render(Resource::Cpu, monitor.processes(), cx))
        .overflow_y_scrollbar()
}
