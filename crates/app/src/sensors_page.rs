use std::time::Duration;

use chibechi_core::{
    BatteryDetail, IDLE_READ_INTERVAL, Monitor, Platform, Sensor, TimeRange, Unavailable, Value,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder,
};
use gpui_component::{ActiveTheme, StyledExt, scroll::ScrollableElement, v_flex};

use crate::metric_view;

/// The Sensors page: temperatures, fan speeds and power draw on live charts,
/// and battery details on Macs with a battery. It only reads Sensors.
pub fn render(
    monitor: &Monitor<impl Platform>,
    sample_interval: Duration,
    cx: &App,
) -> impl IntoElement {
    let chart = |sensor: Sensor| match monitor.sensor(sensor, TimeRange::Live) {
        Ok(points) => {
            metric_view::live_chart(sensor.metric(), points, sample_interval, cx).into_any_element()
        }
        Err(error) => note(error.to_string(), cx),
    };

    v_flex()
        .size_full()
        .p_6()
        .gap_6()
        .child(div().text_2xl().child("Sensors"))
        .child(note(
            format!(
                "While this page is closed, ChiBeChi reads the Sensors only once every {} \
                 seconds, to save CPU time. The charts then keep each reading until the next \
                 one, so that part of them has steps. CPU and GPU power have none.",
                IDLE_READ_INTERVAL.as_secs()
            ),
            cx,
        ))
        .child(section("Temperatures", Sensor::TEMPERATURES.map(chart)))
        .child(section("Fans", fans(monitor, chart, cx)))
        .child(section("Power", Sensor::POWER.map(chart)))
        .child(section("Battery", battery(monitor, cx)))
        .overflow_y_scrollbar()
}

fn section(title: &'static str, cards: impl IntoIterator<Item = AnyElement>) -> impl IntoElement {
    v_flex()
        .gap_3()
        .child(div().text_lg().font_semibold().child(title))
        .children(cards)
}

/// A chart for each fan, or why there is none.
fn fans(
    monitor: &Monitor<impl Platform>,
    chart: impl Fn(Sensor) -> AnyElement,
    cx: &App,
) -> Vec<AnyElement> {
    match monitor.fan_count() {
        Value::Available(0) => vec![note("This Mac has no fans.", cx)],
        // Each fan's card has the same metric, so a parent with the fan's
        // number keeps the cards apart.
        Value::Available(count) => (0..count)
            .map(|fan| {
                v_flex()
                    .id(("fan", fan))
                    .gap_2()
                    .when(count > 1, |this| this.child(format!("Fan {}", fan + 1)))
                    .child(chart(Sensor::FanSpeed(fan)))
                    .into_any_element()
            })
            .collect(),
        Value::Unavailable(reason) => {
            vec![note(format!("Fan speeds are unavailable: {reason}."), cx)]
        }
    }
}

/// A card for each battery detail, or a note when this Mac has no battery.
fn battery(monitor: &Monitor<impl Platform>, cx: &App) -> Vec<AnyElement> {
    let current = |detail: BatteryDetail| {
        monitor
            .battery(detail, TimeRange::Live)
            .map(|points| points.last().map(|point| point.value.clone()))
    };
    if let Ok(Some(Value::Unavailable(Unavailable::NoBattery))) = current(BatteryDetail::Charge) {
        return vec![note("This Mac has no battery.", cx)];
    }
    BatteryDetail::ALL
        .map(|detail| match current(detail) {
            Ok(value) => {
                metric_view::value_card(detail.metric(), value.as_ref(), cx).into_any_element()
            }
            Err(error) => note(error.to_string(), cx),
        })
        .into()
}

fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}
