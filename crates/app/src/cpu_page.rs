use chibechi_core::{Monitor, Platform, Resource, TOTAL_CPU};
use gpui::{App, InteractiveElement, IntoElement, ParentElement, Styled, div};
use gpui_component::{scroll::ScrollableElement, v_flex};

use crate::time_range::TimeRangeView;

/// The CPU page: total CPU load on a chart over the picked time range, and
/// the Processes that use the most CPU, now or at the moment picked on it.
pub fn render(
    monitor: &Monitor<impl Platform>,
    time: &mut TimeRangeView,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .id("cpu-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("CPU"))
        .child(time.chart(&TOTAL_CPU, |range| monitor.total_cpu(range), cx))
        .child(time.top_list(Resource::Cpu, monitor, cx))
        .overflow_y_scrollbar()
}
