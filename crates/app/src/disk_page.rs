use std::time::Duration;

use chibechi_core::{
    DiskMetric, Monitor, Platform, Resource, SPACE_USED, Ssd, SsdMetric, TimeRange, Unavailable,
    Volume,
};
use gpui::{AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled, div, px};
use gpui_component::{ActiveTheme, StyledExt, h_flex, scroll::ScrollableElement, v_flex};

use crate::{metric_view, top_list};

/// The Disk page: read and write speed on live charts, the space on each
/// volume, SSD health, and the Processes that read and write the most.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let charts = DiskMetric::ALL.map(|metric| match monitor.disk(metric, TimeRange::Live) {
        Ok(points) => {
            metric_view::live_chart(metric.metric(), points, sample_interval, cx).into_any_element()
        }
        Err(error) => div().child(error.to_string()).into_any_element(),
    });
    let top_lists = [Resource::DiskRead, Resource::DiskWrite].map(|resource| {
        div()
            .flex_1()
            .min_w(px(280.))
            .child(top_list::render(resource, monitor.processes(), cx))
    });

    v_flex()
        .id("disk-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("Disk"))
        .children(charts)
        .child(section_title("Volumes"))
        .children(volumes(monitor.volumes(), cx))
        .child(ssd_health(monitor.ssds(), cx))
        .child(
            h_flex()
                .flex_wrap()
                .items_start()
                .gap_4()
                .children(top_lists),
        )
        .overflow_y_scrollbar()
}

fn section_title(title: &'static str) -> impl IntoElement {
    div().text_xl().child(title)
}

/// Each volume's name, used and free space, and how full it is.
fn volumes(volumes: Result<&[Volume], Unavailable>, cx: &App) -> Vec<AnyElement> {
    let volumes = match volumes {
        Ok(volumes) => volumes,
        Err(reason) => return vec![div().child(reason.text()).into_any_element()],
    };
    volumes
        .iter()
        .enumerate()
        .map(|(index, volume)| {
            v_flex()
                .id(("volume", index))
                .gap_2()
                .child(
                    h_flex()
                        .flex_wrap()
                        .justify_between()
                        .gap_x_4()
                        .child(div().font_semibold().child(volume.name.clone()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(volume.space_text()),
                        ),
                )
                .child(metric_view::value_card(
                    &SPACE_USED,
                    Some(&volume.used_percent()),
                    cx,
                ))
                .into_any_element()
        })
        .collect()
}

/// The health of each SSD, or a short note instead of the section when
/// macOS does not give it.
fn ssd_health(ssds: Result<&[Ssd], Unavailable>, cx: &App) -> AnyElement {
    let ssds = match ssds {
        Ok(ssds) if !ssds.is_empty() => ssds,
        Ok(_) => return not_shown(&Unavailable::NotReported, cx),
        Err(reason) => return not_shown(&reason, cx),
    };
    v_flex()
        .gap_4()
        .child(section_title("SSD health"))
        .children(ssds.iter().enumerate().map(|(index, ssd)| {
            let cards = SsdMetric::ALL.map(|metric| {
                div()
                    .flex_1()
                    .min_w(px(240.))
                    .child(metric_view::value_card(
                        metric.metric(),
                        Some(metric.value(ssd)),
                        cx,
                    ))
            });
            v_flex()
                .id(("ssd", index))
                .gap_2()
                .child(div().font_semibold().child(ssd.name.clone()))
                .child(h_flex().flex_wrap().items_start().gap_4().children(cards))
        }))
        .into_any_element()
}

/// The note that takes the place of the SSD health section.
fn not_shown(reason: &Unavailable, cx: &App) -> AnyElement {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(format!("SSD health is not shown: {reason}."))
        .into_any_element()
}
