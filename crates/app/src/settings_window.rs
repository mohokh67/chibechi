use std::sync::Arc;

use chibechi_core::{Appearance, ChartFill, DockIcon, Level, LevelColors, UpdateRate};
use gpui::{
    App, AppContext, Context, Image, ImageFormat, InteractiveElement, IntoElement, ParentElement,
    Pixels, Render, Styled, Subscription, Window, WindowBounds, WindowOptions, div, img, px, size,
};
use gpui_component::{
    ActiveTheme, Root, h_flex,
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement,
    switch::Switch,
    v_flex,
};

use crate::{dock_icon, palette, settings, surface, windows};

/// The width and height of each icon to pick. Half its pixels, so a Retina
/// display shows it sharp.
const ICON_SIZE: Pixels = px(64.);

/// The settings window: the appearance, ChiBeChi's own icon, the Level colors,
/// how they fill a chart, the update rate, the version check, host names, open
/// at login and record mode.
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
    if windows::activate::<SettingsWindow>(cx) {
        return;
    }

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(460.), px(680.)), cx)),
        window_min_size: Some(size(px(400.), px(400.))),
        ..surface::window_options("Settings")
    };
    let window = cx.open_window(options, |window, cx| {
        palette::follow_system_appearance(window, cx);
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

        let content = v_flex()
            .id("settings")
            .size_full()
            .p_6()
            .gap_3()
            .child(surface::section_title("Appearance"))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "System follows your Mac. Light and Dark change ChiBeChi only, \
                         not your Mac.",
                    ),
            )
            .child(
                RadioGroup::vertical("appearance")
                    .children(Appearance::ALL.map(|appearance| appearance.to_string()))
                    .selected_index(
                        Appearance::ALL
                            .iter()
                            .position(|appearance| *appearance == current.appearance),
                    )
                    .on_change(|index, _, cx| {
                        settings::update(cx, |settings| {
                            settings.appearance = Appearance::ALL[*index];
                        });
                    }),
            )
            .child(surface::section_title("Icon").pt_3())
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "ChiBeChi shows the icon you pick in the Dock and the app switcher \
                         while it is open. Finder always shows Che, and so does the Dock \
                         after ChiBeChi quits.",
                    ),
            )
            .child(
                RadioGroup::horizontal("icon")
                    .children(DockIcon::ALL.map(icon_choice))
                    .selected_index(
                        DockIcon::ALL
                            .iter()
                            .position(|icon| *icon == current.dock_icon),
                    )
                    .on_change(|index, _, cx| {
                        settings::update(cx, |settings| {
                            settings.dock_icon = DockIcon::ALL[*index];
                        });
                    }),
            )
            .child(surface::section_title("Level colors").pt_3())
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "The colors that say how healthy a value is, such as Normal, Busy \
                         and At its limit for the CPU. Each Level keeps its name and its \
                         pattern, so you can also tell them apart without color.",
                    ),
            )
            .child(
                RadioGroup::horizontal("level-colors")
                    .children(LevelColors::ALL.map(|colors| level_colors_choice(colors, cx)))
                    .selected_index(
                        LevelColors::ALL
                            .iter()
                            .position(|colors| *colors == current.level_colors),
                    )
                    .on_change(|index, _, cx| {
                        settings::update(cx, |settings| {
                            settings.level_colors = LevelColors::ALL[*index];
                        });
                    }),
            )
            .child(surface::section_title("Charts").pt_3())
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "Where a chart shows the Level colors. The strip beside the chart \
                         always has them. Bands color the full width, and Under the line \
                         colors only the area below the values.",
                    ),
            )
            .child(
                RadioGroup::vertical("chart-fill")
                    .children(ChartFill::ALL.map(|fill| fill.to_string()))
                    .selected_index(
                        ChartFill::ALL
                            .iter()
                            .position(|fill| *fill == current.chart_fill),
                    )
                    .on_change(|index, _, cx| {
                        settings::update(cx, |settings| {
                            settings.chart_fill = ChartFill::ALL[*index];
                        });
                    }),
            )
            .child(surface::section_title("Update rate").pt_3())
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "How often ChiBeChi takes a Sample and redraws its window. \
                         A faster rate shows more detail but uses more CPU. While the \
                         main window is closed, a Sample never comes more often than \
                         every 5 seconds.",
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
            .child(surface::section_title("New versions").pt_3())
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
            .child(surface::section_title("Host names").pt_3())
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
                    .child(
                        "With both switches off, ChiBeChi makes no network requests, unless \
                         you click Check for updates in the main window.",
                    ),
            )
            .child(surface::section_title("History").pt_3())
            .child(
                Switch::new("open-at-login")
                    .label("Open at login (hidden)")
                    .checked(current.open_at_login)
                    .on_change(|on, _, cx| {
                        settings::update(cx, |settings| settings.open_at_login = *on);
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "ChiBeChi saves History only while it runs. Closing its window \
                         keeps it running and recording; Cmd-Q stops it. With this on, \
                         ChiBeChi starts without a window when you log in, so History \
                         starts then. Click its Dock icon to see the window.",
                    ),
            )
            .child(surface::section_title("Developer").pt_3())
            .child(
                Switch::new("record-samples")
                    .label("Record mode: save every Sample to a file")
                    .checked(current.record_samples)
                    .on_change(|on, _, cx| {
                        settings::update(cx, |settings| settings.record_samples = *on);
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "For contributors: each time you turn this on, ChiBeChi saves every \
                         Sample to a new file in ~/Library/Application Support/ChiBeChi/\
                         Recordings, so a real slowdown can become a Diagnosis test. At the \
                         1-second update rate a file grows by about 1.7 GB an hour. Keep \
                         the main window open: while it is closed, a Sample comes only \
                         every 5 seconds. The file holds the name, path and user of \
                         every Process: remove what is private before you share it.",
                    ),
            )
            .overflow_y_scrollbar();

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(surface::title_bar("Settings", cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}

/// `icon` to pick: its name with its picture under it.
fn icon_choice(icon: DockIcon) -> Radio {
    let picture = Image::from_bytes(ImageFormat::Png, dock_icon::picture(icon).to_vec());
    Radio::from(icon.to_string()).child(img(Arc::new(picture)).size(ICON_SIZE))
}

/// `colors` to pick: their name with their three Levels under it.
fn level_colors_choice(colors: LevelColors, cx: &App) -> Radio {
    let swatches = [Level::Green, Level::Yellow, Level::Red].map(|level| {
        palette::level_area_in(colors, level)
            .size_5()
            .rounded_sm()
            .border_1()
            .border_color(cx.theme().border)
    });
    Radio::from(colors.to_string()).child(h_flex().gap_1().children(swatches))
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    /// Draws the settings window with the default Settings.
    fn open_window(cx: &mut TestAppContext) -> &mut VisualTestContext {
        cx.update(|cx| {
            gpui_component::init(cx);
            settings::init_unsaved(cx);
        });
        let (_, cx) = cx.add_window_view(|_, cx| SettingsWindow::new(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        // A group puts its Tab stop in place one frame after the first.
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        cx
    }

    #[gpui::test]
    fn tab_reaches_the_appearance_and_the_arrow_keys_change_it(cx: &mut TestAppContext) {
        let cx = open_window(cx);

        cx.update(|window, cx| window.focus_next(cx));
        for (key, expected) in [
            ("down", Appearance::Light),
            ("down", Appearance::Dark),
            ("up", Appearance::Light),
            ("up", Appearance::System),
        ] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert_eq!(
                cx.update(|_, cx| settings::get(cx).appearance),
                expected,
                "after {key}"
            );
        }
    }

    #[gpui::test]
    fn a_second_tab_reaches_the_icon_and_the_arrow_keys_change_it(cx: &mut TestAppContext) {
        let cx = open_window(cx);

        cx.update(|window, cx| {
            window.focus_next(cx);
            window.focus_next(cx);
        });
        for (key, expected) in [
            ("right", DockIcon::What),
            ("right", DockIcon::Curious),
            ("left", DockIcon::What),
            ("left", DockIcon::Che),
        ] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert_eq!(
                cx.update(|_, cx| settings::get(cx).dock_icon),
                expected,
                "after {key}"
            );
        }
    }

    #[gpui::test]
    fn a_third_tab_reaches_the_level_colors_and_the_arrow_keys_change_them(
        cx: &mut TestAppContext,
    ) {
        let cx = open_window(cx);

        cx.update(|window, cx| (0..3).for_each(|_| window.focus_next(cx)));
        for (key, expected) in [
            ("right", LevelColors::Bold),
            ("right", LevelColors::TrafficLight),
            ("left", LevelColors::Bold),
            ("left", LevelColors::Classic),
        ] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert_eq!(
                cx.update(|_, cx| settings::get(cx).level_colors),
                expected,
                "after {key}"
            );
        }
    }

    #[gpui::test]
    fn a_fourth_tab_reaches_the_chart_fill_and_the_arrow_keys_change_it(cx: &mut TestAppContext) {
        let cx = open_window(cx);

        cx.update(|window, cx| (0..4).for_each(|_| window.focus_next(cx)));
        for (key, expected) in [
            ("down", ChartFill::Bands),
            ("down", ChartFill::UnderLine),
            ("down", ChartFill::BandsAndUnderLine),
            ("up", ChartFill::UnderLine),
        ] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            assert_eq!(
                cx.update(|_, cx| settings::get(cx).chart_fill),
                expected,
                "after {key}"
            );
        }
    }
}
