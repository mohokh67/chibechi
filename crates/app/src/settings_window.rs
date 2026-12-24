use std::any::TypeId;

use chibechi_core::UpdateRate;
use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::{ActiveTheme, Root, StyledExt, radio::RadioGroup, switch::Switch, v_flex};

use crate::settings;

/// The settings window: the update rate, the version check and host names.
pub struct SettingsWindow {
    _settings_changed: Subscription,
}

impl SettingsWindow {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            _settings_changed: settings::observe(cx, |_, cx| cx.notify()),
        }
    }
}

/// Opens the settings window, or brings it to the front when it is open.
pub fn open(cx: &mut App) {
    let open_window = cx.windows().into_iter().find_map(|window| {
        let root = window.downcast::<Root>()?;
        let view_type = root.read(cx).ok()?.view().entity_type();
        (view_type == TypeId::of::<SettingsWindow>()).then_some(root)
    });
    if let Some(root) = open_window {
        root.update(cx, |_, window, _| window.activate_window())
            .ok();
        return;
    }

    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Settings".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::centered(None, size(px(400.), px(620.)), cx)),
        is_resizable: false,
        ..Default::default()
    };
    let window = cx.open_window(options, |window, cx| {
        let settings_window = cx.new(SettingsWindow::new);
        cx.new(|cx| Root::new(settings_window, window, cx))
    });
    cx.spawn(async move |_| {
        if let Err(error) = window.await {
            eprintln!("ChiBeChi could not open the settings window: {error}");
        }
    })
    .detach();
}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = settings::get(cx);

        v_flex()
            .size_full()
            .p_6()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().font_semibold().child("Update rate"))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "How often ChiBeChi takes a Sample and redraws its window. \
                         A faster rate shows more detail but uses more CPU.",
                    ),
            )
            .child(
                RadioGroup::vertical("update-rate")
                    .children(UpdateRate::ALL.map(|rate| rate.to_string()))
                    .selected_index(
                        UpdateRate::ALL
                            .iter()
                            .position(|rate| *rate == current.update_rate),
                    )
                    .on_change(|index, _, cx| {
                        settings::update(cx, |settings| {
                            settings.update_rate = UpdateRate::ALL[*index];
                        });
                    }),
            )
            .child(div().pt_3().font_semibold().child("New versions"))
            .child(
                Switch::new("check-for-new-versions")
                    .label("Check for a new version once a day")
                    .checked(current.check_for_new_versions)
                    .on_change(|on, _, cx| {
                        settings::update(cx, |settings| settings.check_for_new_versions = *on);
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "ChiBeChi asks GitHub once a day if a newer version exists, and shows \
                         a notice with a link. It never downloads or installs anything, and \
                         it sends no data about you or your Mac.",
                    ),
            )
            .child(div().pt_3().font_semibold().child("Host names"))
            .child(
                Switch::new("look-up-host-names")
                    .label("Show host names on the Ports page")
                    .checked(current.look_up_host_names)
                    .on_change(|on, _, cx| {
                        settings::update(cx, |settings| settings.look_up_host_names = *on);
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "While the Ports page shows, ChiBeChi asks your DNS server for the name \
                         of each address a Connection goes to, such as dns.google for 8.8.8.8. \
                         Your DNS server then sees those addresses. Whoever controls an address \
                         picks its name, so the address stays next to it.",
                    ),
            )
            .child(
                div()
                    .pt_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("With both switches off, ChiBeChi makes no network requests."),
            )
    }
}
