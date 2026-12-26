mod cpu_page;
mod diagnosis_page;
mod disk_page;
mod gpu_page;
mod helper_menu;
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
mod sampler;
mod sensors_page;
mod settings;
mod settings_window;
mod support_folder;
mod time_range;
mod top_list;
mod version_check;
mod wifi_section;
mod windows;

use gpui::{App, KeyBinding, Menu, MenuItem, actions};

actions!(
    chibechi,
    [
        Quit,
        OpenSettings,
        OpenMainWindow,
        InstallHelper,
        UninstallHelper
    ]
);

fn main() {
    let hidden = std::env::args().any(|argument| argument == open_at_login::HIDDEN);
    let application = gpui_platform::application();
    // Clicking the Dock icon while no window is open brings the main window
    // back.
    application.on_reopen(main_window::open);
    application.run(move |cx: &mut App| {
        gpui_component::init(cx);
        settings::init(cx);
        version_check::init(cx);
        sampler::init(cx);
        open_at_login::init(cx);

        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &OpenSettings, cx| settings_window::open(cx));
        cx.on_action(|_: &OpenMainWindow, cx| main_window::open(cx));
        cx.on_action(|_: &InstallHelper, cx| helper_menu::install(cx));
        cx.on_action(|_: &UninstallHelper, cx| helper_menu::uninstall(cx));
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
        ]);
        cx.set_menus([
            Menu {
                name: "ChiBeChi".into(),
                items: vec![
                    MenuItem::action("Settings…", OpenSettings),
                    MenuItem::separator(),
                    MenuItem::action("Install Helper", InstallHelper),
                    MenuItem::action("Uninstall Helper", UninstallHelper),
                    MenuItem::separator(),
                    MenuItem::action("Quit ChiBeChi", Quit),
                ],
                disabled: false,
            },
            Menu {
                name: "Window".into(),
                items: vec![MenuItem::action("ChiBeChi", OpenMainWindow)],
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
