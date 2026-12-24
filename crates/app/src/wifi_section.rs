//! The Network page's Wi-Fi section: signal strength, noise and link speed,
//! the channel, the IP addresses and the network name.

use chibechi_core::{
    Field, NameMissing, NetworkName, Unavailable, Value, WIFI_CHANNEL, WIFI_IP_ADDRESSES,
    WIFI_NETWORK_NAME, WiFi, WiFiMetric,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};

use crate::metric_view;

/// The width of the field names in the details card.
const NAME_WIDTH: f32 = 160.;

/// The Wi-Fi section, or `None` when Wi-Fi is not in use or not read yet.
/// `show_network_name` opens (`true`) or closes the network-name section.
pub fn render(
    wifi: Result<Option<&WiFi>, Unavailable>,
    network_name: Option<NetworkName<'_>>,
    show_network_name: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let wifi = match wifi {
        Ok(Some(wifi)) => wifi,
        // Not in use, or the Network page opened since the last Sample.
        Ok(None) | Err(Unavailable::NeedsEarlierSample) => return None,
        Err(reason) => {
            return Some(
                v_flex()
                    .gap_4()
                    .child(div().text_xl().child("Wi-Fi"))
                    .child(div().child(reason.text()))
                    .into_any_element(),
            );
        }
    };
    let metrics = WiFiMetric::ALL.map(|metric| {
        div()
            .flex_1()
            .min_w(px(240.))
            .child(metric_view::value_card(
                metric.metric(),
                Some(metric.value(wifi)),
                cx,
            ))
    });
    let channel = match &wifi.channel {
        Value::Available(channel) => channel.text(),
        Value::Unavailable(reason) => reason.text(),
    };
    let ip_addresses = match &wifi.ip_addresses {
        Value::Available(addresses) if addresses.is_empty() => {
            div().child("None yet").into_any_element()
        }
        Value::Available(addresses) => v_flex()
            .children(addresses.iter().map(|address| address.to_string()))
            .into_any_element(),
        Value::Unavailable(reason) => div().child(reason.text()).into_any_element(),
    };
    let details = v_flex()
        .id("wifi-details")
        .gap_3()
        .p_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .child(field(&WIFI_CHANNEL, div().child(channel)))
        .child(field(&WIFI_IP_ADDRESSES, ip_addresses))
        .children(
            network_name
                .map(|name| field(&WIFI_NETWORK_NAME, name_body(name, show_network_name, cx))),
        );

    Some(
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .items_baseline()
                    .child(div().text_xl().child("Wi-Fi"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(wifi.interface_id.clone()),
                    ),
            )
            .child(h_flex().flex_wrap().items_start().gap_4().children(metrics))
            .child(details)
            .into_any_element(),
    )
}

/// One row of the details card: the field's name with its tooltip and "?"
/// button, then its value.
fn field(field: &Field, value: impl IntoElement) -> impl IntoElement {
    h_flex()
        .id(field.name)
        .items_start()
        .gap_4()
        .child(
            div()
                .w(px(NAME_WIDTH))
                .flex_none()
                .child(metric_view::explained_name(
                    field.name,
                    field.summary,
                    field.explanation,
                )),
        )
        .child(div().flex_1().min_w_0().child(value))
}

/// What the network-name row shows: a button that opens it, the name, or
/// why the name is missing.
fn name_body(
    name: NetworkName<'_>,
    show: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let muted = |text: &'static str| {
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    };
    match name {
        NetworkName::Closed { asks_permission } => v_flex()
            .items_start()
            .gap_1()
            .child(
                Button::new("show-network-name")
                    .small()
                    .label("Show network name")
                    .on_click(move |_, window, cx| show(&true, window, cx)),
            )
            .children(asks_permission.then(|| {
                muted(
                    "macOS first asks you to allow ChiBeChi to use Location, because the \
                     network name can show where you are.",
                )
            }))
            .into_any_element(),
        NetworkName::Shown(name) => h_flex()
            .gap_2()
            .child(div().truncate().child(name.to_owned()))
            .child(hide_button(show))
            .into_any_element(),
        NetworkName::Missing(missing) => missing_name(&missing, show, cx),
    }
}

/// Why the network name is missing, with a button to the System Settings
/// pane where the user can allow it.
fn missing_name(
    missing: &NameMissing,
    show: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let settings = missing.settings_pane().map(|pane| {
        let url = pane.url();
        Button::new("open-settings")
            .small()
            .label(format!("Open {} settings", pane.name()))
            .on_click(move |_, _, cx| cx.open_url(url))
    });
    v_flex()
        .items_start()
        .gap_2()
        .child(
            div()
                .text_color(cx.theme().muted_foreground)
                .child(missing.explanation()),
        )
        .child(h_flex().gap_2().children(settings).child(hide_button(show)))
        .into_any_element()
}

/// The button that closes the network-name section.
fn hide_button(show: impl Fn(&bool, &mut Window, &mut App) + 'static) -> impl IntoElement {
    Button::new("hide-network-name")
        .small()
        .ghost()
        .label("Hide")
        .on_click(move |_, window, cx| show(&false, window, cx))
}
