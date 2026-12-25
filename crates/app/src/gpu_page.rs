use std::time::Duration;

use chibechi_core::{GpuMetric, Monitor, Platform, Resource, TimeRange};
use gpui::{App, InteractiveElement, IntoElement, ParentElement, Styled, div};
use gpui_component::{scroll::ScrollableElement, v_flex};

use crate::{metric_view, top_list};

/// The GPU page: GPU load, clock speed and power on live charts, and the
/// Processes that use the most GPU.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let charts = GpuMetric::ALL.map(|metric| match monitor.gpu(metric, TimeRange::Live) {
        Ok(points) => {
            metric_view::live_chart(metric.metric(), points, sample_interval, cx).into_any_element()
        }
        Err(error) => div().child(error.to_string()).into_any_element(),
    });

    v_flex()
        .id("gpu-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("GPU"))
        .children(charts)
        .child(top_list::render(Resource::Gpu, monitor.processes(), cx))
        .overflow_y_scrollbar()
}
