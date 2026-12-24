mod cpu_page;
mod disk_page;
mod gpu_page;
mod helper_menu;
mod main_window;
mod memory_page;
mod metric_view;
mod network_page;
mod palette;
mod process_actions;
mod processes_page;
mod sensors_page;
mod settings;
mod settings_window;
mod support_folder;
mod top_list;
mod version_check;
mod wifi_section;

use gpui::{
    App, AppContext, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions,
    actions, px, size,
};
use gpui_component::{Root, Theme};

use crate::main_window::MainWindow;

actions!(
    chibechi,
    [Quit, OpenSettings, InstallHelper, UninstallHelper]
);

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        settings::init(cx);
        version_check::init(cx);

        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &OpenSettings, cx| settings_window::open(cx));
        cx.on_action(|_: &InstallHelper, cx| helper_menu::install(cx));
        cx.on_action(|_: &UninstallHelper, cx| helper_menu::uninstall(cx));
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
        ]);
        cx.set_menus([Menu {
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
        }]);
        // Until ChiBeChi records History in the background, closing the
        // window ends the app.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("ChiBeChi".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(640.)), cx)),
            ..Default::default()
        };
        let window = cx.open_window(options, |window, cx| {
            // Follow the system dark or light appearance, now and whenever it
            // changes.
            Theme::sync_system_appearance(Some(window), cx);
            window
                .observe_window_appearance(|window, cx| {
                    Theme::sync_system_appearance(Some(window), cx);
                })
                .detach();
            let main_window = cx.new(|cx| MainWindow::new(window, cx));
            cx.new(|cx| Root::new(main_window, window, cx))
        });
        cx.spawn(async move |_| {
            window.await.expect("failed to open the ChiBeChi window");
        })
        .detach();
        cx.activate(true);
    });
}
