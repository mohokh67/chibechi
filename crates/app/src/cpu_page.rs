use chibechi_core::{
    CLUSTER_LOAD, CpuDetail, LoadAverage, Monitor, Platform, Resource, TOTAL_CPU, Value,
    cluster_names,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
};
use gpui_component::{h_flex, scroll::ScrollableElement, v_flex};

use crate::metric_view;
use crate::surface::section_title;
use crate::time_range::TimeRangeView;
use crate::top_list::Rows;

/// The CPU page: total CPU load over the picked time range, each cluster's
/// per-core load and clock speed, the user/system split, the load average
/// and CPU power, and the Processes that use the most CPU, now or at the
/// moment picked on a chart. Only total CPU load is in History so far, so
/// the other charts say so for a past range.
pub fn render(
    monitor: &Monitor<impl Platform>,
    time: &TimeRangeView,
    cx: &App,
) -> impl IntoElement {
    let detail = |time: &TimeRangeView, detail: CpuDetail| {
        time.chart(detail.metric(), |range| monitor.cpu(detail, range), cx)
    };

    v_flex()
        .id("cpu-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(time.chart(&TOTAL_CPU, |range| monitor.total_cpu(range), cx))
        .child(clusters(monitor, time, cx))
        .child(
            h_flex()
                .gap_4()
                .items_start()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(detail(time, CpuDetail::UserLoad)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(detail(time, CpuDetail::SystemLoad)),
                ),
        )
        .child(load_average(monitor, cx))
        .child(detail(time, CpuDetail::Power))
        .child(time.top_list(Resource::Cpu, Rows::Picked, monitor, cx))
        .overflow_y_scrollbar()
}

/// Each cluster under its own heading: the load of each of its cores, and
/// its clock speed over time.
fn clusters(monitor: &Monitor<impl Platform>, time: &TimeRangeView, cx: &App) -> AnyElement {
    let clusters = match monitor.cpu_clusters() {
        Ok(clusters) => clusters,
        Err(reason) => {
            return div()
                .child(format!("Per-core load: {}", reason.text()))
                .into_any_element();
        }
    };

    v_flex()
        .gap_4()
        .children(
            clusters
                .iter()
                .zip(cluster_names(clusters))
                .enumerate()
                .map(|(index, (cluster, name))| {
                    let count = cluster.cores.len();
                    let cores = if count == 1 { "core" } else { "cores" };
                    let loads = cluster
                        .cores
                        .iter()
                        .map(|core| {
                            let label = SharedString::from(format!("Core {}", core.number));
                            (label, core.load_percent.clone())
                        })
                        .collect();
                    let clock_speed = time.chart(
                        &cluster.clock_speed_metric(),
                        |range| monitor.cluster_clock_speed(index, range),
                        cx,
                    );

                    // Each cluster's cards have the same names, so each
                    // cluster gets its own ID.
                    v_flex()
                        .id(("cluster", index))
                        .gap_3()
                        .child(section_title(format!("{name}, {count} {cores}")))
                        .child(metric_view::level_bars(
                            &CLUSTER_LOAD,
                            &cluster.load(),
                            loads,
                            cx,
                        ))
                        .child(clock_speed)
                }),
        )
        .into_any_element()
}

/// The load average over the last 1, 5 and 15 minutes, as `uptime` shows it.
fn load_average(monitor: &Monitor<impl Platform>, cx: &App) -> AnyElement {
    let load = monitor.load_average();
    let over = |minutes: fn(&LoadAverage) -> f64| match &load {
        Value::Available(load) => Value::Available(minutes(load)),
        Value::Unavailable(reason) => Value::Unavailable(reason.clone()),
    };
    metric_view::value_rows(
        &monitor.load_average_metric(),
        [
            ("Last 1 minute", over(|load| load.one_minute)),
            ("Last 5 minutes", over(|load| load.five_minutes)),
            ("Last 15 minutes", over(|load| load.fifteen_minutes)),
        ],
        cx,
    )
    .into_any_element()
}
