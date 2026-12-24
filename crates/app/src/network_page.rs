use std::time::Duration;

use chibechi_core::{
    InterfaceKind, InterfaceTraffic, Metric, Monitor, NetworkSpeed, NetworkTotal, Platform,
    Resource, TimeRange, Unavailable, Value,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use gpui_component::{ActiveTheme, StyledExt, h_flex, scroll::ScrollableElement, v_flex};

use crate::metric_view::{self, plain_words_tooltip};
use crate::{top_list, wifi_section};

/// The width of each value column of the Network Interfaces table.
const VALUE_WIDTH: f32 = 130.;

/// The Network page: download and upload speed on live charts, what the Mac
/// moved since ChiBeChi started, each Network Interface, Wi-Fi details, and
/// the Processes that download and upload the most. `show_network_name`
/// opens (`true`) or closes the Wi-Fi network-name section.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    show_network_name: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let charts =
        NetworkSpeed::ALL.map(
            |speed| match monitor.network_speed(speed, TimeRange::Live) {
                Ok(points) => metric_view::live_chart(speed.metric(), points, sample_interval, cx)
                    .into_any_element(),
                Err(error) => div().child(error.to_string()).into_any_element(),
            },
        );
    let totals = NetworkTotal::ALL.map(|total| {
        div()
            .flex_1()
            .min_w(px(240.))
            .child(metric_view::value_card(
                total.metric(),
                Some(&monitor.network_total(total)),
                cx,
            ))
    });
    let top_lists = [Resource::Download, Resource::Upload].map(|resource| {
        div()
            .flex_1()
            .min_w(px(280.))
            .child(top_list::render(resource, monitor.processes(), cx))
    });

    v_flex()
        .id("network-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("Network"))
        .children(charts)
        .child(div().text_xl().child("Since ChiBeChi started"))
        .child(h_flex().flex_wrap().items_start().gap_4().children(totals))
        .child(interfaces(monitor.network_interfaces(), cx))
        .children(wifi_section::render(
            monitor.wifi(),
            monitor.network_name(),
            show_network_name,
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .items_start()
                .gap_4()
                .children(top_lists),
        )
        .overflow_y_scrollbar()
}

/// A card with each Network Interface's speeds and what it moved since
/// ChiBeChi started.
fn interfaces(interfaces: Result<Vec<InterfaceTraffic<'_>>, Unavailable>, cx: &App) -> AnyElement {
    let body = match interfaces {
        Ok(interfaces) if interfaces.is_empty() => div()
            .child("No Network Interface is connected.")
            .into_any_element(),
        Ok(interfaces) => interface_table(&interfaces, cx).into_any_element(),
        Err(reason) => div().child(reason.text()).into_any_element(),
    };

    v_flex()
        .id("network-interfaces")
        .gap_3()
        .p_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .child(div().child("Network Interfaces"))
        .child(body)
        .into_any_element()
}

fn interface_table(interfaces: &[InterfaceTraffic<'_>], cx: &App) -> impl IntoElement {
    let header = h_flex()
        .gap_4()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child("Name"))
        .children(COLUMNS.map(|column| {
            let metric = column.metric();
            div()
                .id(metric.name)
                .w(px(VALUE_WIDTH))
                .text_right()
                .child(metric.name)
                .tooltip(plain_words_tooltip(metric.summary))
        }));
    let rows = interfaces.iter().map(|traffic| {
        let interface = traffic.interface;
        h_flex()
            .gap_4()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(div().truncate().child(interface.name.clone()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(interface.id.clone()),
                    ),
            )
            .children(COLUMNS.map(|column| value_cell(column.metric(), column.value(traffic))))
    });
    let vpn_note = interfaces
        .iter()
        .any(|traffic| traffic.interface.kind == InterfaceKind::Vpn)
        .then(|| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "A VPN's data also crosses the Network Interface that carries it, so the \
                     charts and totals above count it once.",
                )
        });

    v_flex()
        .gap_2()
        .child(header)
        .children(rows)
        .children(vpn_note)
}

/// A value column of the Network Interfaces table.
#[derive(Clone, Copy)]
enum Column {
    Speed(NetworkSpeed),
    Total(NetworkTotal),
}

/// The value columns, in order.
const COLUMNS: [Column; 4] = [
    Column::Speed(NetworkSpeed::Download),
    Column::Speed(NetworkSpeed::Upload),
    Column::Total(NetworkTotal::Downloaded),
    Column::Total(NetworkTotal::Uploaded),
];

impl Column {
    fn metric(self) -> &'static Metric {
        match self {
            Column::Speed(speed) => speed.metric(),
            Column::Total(total) => total.metric(),
        }
    }

    fn value<'a>(self, traffic: &'a InterfaceTraffic<'_>) -> &'a Value<f64> {
        match self {
            Column::Speed(speed) => traffic.speed(speed),
            Column::Total(total) => traffic.total(total),
        }
    }
}

fn value_cell(metric: &Metric, value: &Value<f64>) -> impl IntoElement {
    div()
        .w(px(VALUE_WIDTH))
        .text_right()
        .font_medium()
        .child(metric.format(value))
}
