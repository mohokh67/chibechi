mod app_icon;
mod assets;
mod cpu_page;
mod diagnosis_page;
mod disk_page;
mod dock_icon;
mod gpu_page;
mod helper_menu;
mod keyboard;
mod limited_mode;
mod main_window;
mod memory_page;
mod metric_view;
mod network_page;
mod onboarding;
mod open_at_login;
mod overview_page;
mod palette;
mod ports_page;
mod process_actions;
mod process_detail_page;
mod processes_page;
mod recorder;
mod row_notes;
mod sampler;
mod sensors_page;
mod settings;
mod settings_window;
mod still;
mod support_folder;
mod surface;
mod time_range;
mod top_list;
mod version_check;
mod wifi_section;
mod windows;

use gpui::{App, Menu, MenuItem, actions};

actions!(
    chibechi,
    [
        Quit,
        OpenSettings,
        OpenMainWindow,
        InstallHelper,
        UninstallHelper,
        Hide,
        Minimize,
        CloseWindow
    ]
);

fn main() {
    let hidden = std::env::args().any(|argument| argument == open_at_login::HIDDEN);
    // The icons draw nothing without these assets.
    let application = gpui_platform::application().with_assets(assets::Icons);
    // Clicking the Dock icon while no window is open brings the main window
    // back.
    application.on_reopen(main_window::open);
    application.run(move |cx: &mut App| {
        gpui_component::init(cx);
        assets::load_fonts(cx);
        settings::init(cx);
        palette::init(cx);
        dock_icon::init(cx);
        app_icon::init(cx);
        version_check::init(cx);
        sampler::init(cx);
        open_at_login::init(cx);

        cx.on_action(|_: &Quit, cx| cx.quit());
        windows::on_action(cx, |_: &OpenSettings, cx| settings_window::open(cx));
        windows::on_action(cx, |_: &OpenMainWindow, cx| main_window::open(cx));
        cx.on_action(|_: &InstallHelper, cx| helper_menu::install(cx));
        cx.on_action(|_: &UninstallHelper, cx| helper_menu::uninstall(cx));
        cx.on_action(|_: &Hide, cx| cx.hide());
        windows::on_action(cx, |_: &Minimize, cx| {
            if let Some(window) = cx.active_window() {
                window
                    .update(cx, |_, window, _| window.minimize_window())
                    .ok();
            }
        });
        windows::on_action(cx, |_: &CloseWindow, cx| {
            if let Some(window) = cx.active_window() {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            }
        });
        let show_pages = main_window::init(cx);
        keyboard::bind(cx, show_pages);
        cx.set_menus([
            Menu {
                name: "ChiBeChi".into(),
                items: vec![
                    MenuItem::action("Settings…", OpenSettings),
                    MenuItem::separator(),
                    MenuItem::action("Install Helper", InstallHelper),
                    MenuItem::action("Uninstall Helper", UninstallHelper),
                    MenuItem::separator(),
                    MenuItem::action("Hide ChiBeChi", Hide),
                    MenuItem::separator(),
                    MenuItem::action("Quit ChiBeChi", Quit),
                ],
                disabled: false,
            },
            main_window::view_menu(),
            Menu {
                name: "Window".into(),
                items: vec![
                    MenuItem::action("Minimize", Minimize),
                    MenuItem::action("Close Window", CloseWindow),
                    MenuItem::separator(),
                    MenuItem::action("ChiBeChi", OpenMainWindow),
                ],
                disabled: false,
            },
        ]);
        // Closing the last window leaves ChiBeChi running, so the sampler
        // keeps recording History. Only Quit (Cmd-Q) stops it.
        if !hidden {
            main_window::open(cx);
        }
    });
}
