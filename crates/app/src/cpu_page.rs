use std::time::Duration;

use chibechi_core::{
    CLUSTER_LOAD, CpuDetail, LoadAverage, Metric, Monitor, Platform, Point, QueryError, Resource,
    TOTAL_CPU, TimeRange, Value, cluster_names,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
};
use gpui_component::{h_flex, scroll::ScrollableElement, v_flex};

use crate::{metric_view, top_list};

/// The CPU page: total CPU load, each cluster's per-core load and clock
/// speed, the user/system split, the load average and CPU power, and the
/// Processes that use the most CPU.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let live = |metric: &Metric, points: Result<Vec<Point>, QueryError>| match points {
        Ok(points) => {
            metric_view::live_chart(metric, points, sample_interval, cx).into_any_element()
        }
        Err(error) => div().child(error.to_string()).into_any_element(),
    };
    let detail = |detail: CpuDetail| live(detail.metric(), monitor.cpu(detail, TimeRange::Live));

    v_flex()
        .id("cpu-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("CPU"))
        .child(live(&TOTAL_CPU, monitor.total_cpu(TimeRange::Live)))
        .child(clusters(monitor, &live, cx))
        .child(
            h_flex()
                .gap_4()
                .items_start()
                .child(div().flex_1().min_w_0().child(detail(CpuDetail::UserLoad)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(detail(CpuDetail::SystemLoad)),
                ),
        )
        .child(load_average(monitor, cx))
        .child(detail(CpuDetail::Power))
        .child(top_list::render(Resource::Cpu, monitor.processes(), cx))
        .overflow_y_scrollbar()
}

/// Each cluster under its own heading: the load of each of its cores, and
/// its clock speed over time.
fn clusters(
    monitor: &Monitor<impl Platform>,
    live: &impl Fn(&Metric, Result<Vec<Point>, QueryError>) -> AnyElement,
    cx: &App,
) -> AnyElement {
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
                    let clock_speed = monitor.cluster_clock_speed(index, TimeRange::Live);

                    // Each cluster's cards have the same names, so each
                    // cluster gets its own ID.
                    v_flex()
                        .id(("cluster", index))
                        .gap_3()
                        .child(div().text_lg().child(format!("{name}, {count} {cores}")))
                        .child(metric_view::level_bars(
                            &CLUSTER_LOAD,
                            &cluster.load(),
                            loads,
                            cx,
                        ))
                        .child(live(&cluster.clock_speed_metric(), clock_speed))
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
