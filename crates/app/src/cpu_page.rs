use std::time::Duration;

use chibechi_core::{Monitor, Platform, TOTAL_CPU, TimeRange};
use gpui::{App, IntoElement, ParentElement, Styled, div};
use gpui_component::v_flex;

use crate::metric_view;

/// The CPU page: total CPU load on a live chart.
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
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("CPU"))
        .child(body)
}
