use std::any::TypeId;

use chibechi_core::UpdateRate;
use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::{ActiveTheme, Root, StyledExt, radio::RadioGroup, v_flex};

use crate::settings;

/// The settings window: the update rate.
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
        window_bounds: Some(WindowBounds::centered(None, size(px(400.), px(280.)), cx)),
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
        let current = settings::get(cx).update_rate;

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
                    .selected_index(UpdateRate::ALL.iter().position(|rate| *rate == current))
                    .on_change(|index, _, cx| {
                        settings::update(cx, |settings| {
                            settings.update_rate = UpdateRate::ALL[*index];
                        });
                    }),
            )
    }
}
