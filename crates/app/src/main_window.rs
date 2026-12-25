use chibechi_core::{ActionReport, ActionRequest};
use gpui::{
    Action, App, AppContext, Context, Entity, IntoElement, Menu, MenuItem, ParentElement, Render,
    Styled, Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::{
    ActiveTheme, Root, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};

use crate::keyboard::{self, FocusSearch};
use crate::process_actions::RunAction;
use crate::processes_page::ProcessesPage;
use crate::{
    cpu_page, disk_page, gpu_page, memory_page, network_page, palette, sampler, sensors_page,
    settings, version_check, windows,
};

/// Shows a page of the main window, opening the window if it is closed.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = chibechi, no_json)]
pub struct ShowPage(Page);

/// A page of the main window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Sensors,
    Processes,
}

impl Page {
    const ALL: [Page; 7] = [
        Page::Cpu,
        Page::Memory,
        Page::Gpu,
        Page::Disk,
        Page::Network,
        Page::Sensors,
        Page::Processes,
    ];

    fn name(self) -> &'static str {
        match self {
            Page::Cpu => "CPU",
            Page::Memory => "Memory",
            Page::Gpu => "GPU",
            Page::Disk => "Disk",
            Page::Network => "Network",
            Page::Sensors => "Sensors",
            Page::Processes => "Processes",
        }
    }
}

// Each page needs a shortcut.
const _: () = assert!(Page::ALL.len() <= keyboard::PAGES.len());

/// The main window: the sidebar and the page it selects. Closing it leaves
/// ChiBeChi running and recording; [`open`] brings it back.
pub struct MainWindow {
    page: Page,
    processes_page: Entity<ProcessesPage>,
    _sample_taken: Subscription,
    _run_actions: Subscription,
    _version_check_changed: Subscription,
}

/// Registers what the main window does app-wide, and gives the action of each
/// page, in sidebar order, for their shortcuts.
pub fn init(cx: &mut App) -> [ShowPage; Page::ALL.len()] {
    cx.on_action(|ShowPage(page): &ShowPage, cx| show_page(*page, cx));
    cx.on_action(|_: &FocusSearch, cx| {
        if let Some((root, main_window)) = windows::find::<MainWindow>(cx) {
            root.update(cx, |_, window, cx| {
                // Not from the Settings window.
                if window.is_window_active() {
                    main_window.update(cx, |this, cx| this.focus_search(window, cx));
                }
            })
            .ok();
        }
    });
    Page::ALL.map(ShowPage)
}

/// The View menu: the pages, each with its shortcut, and the search.
pub fn view_menu() -> Menu {
    let pages = Page::ALL.map(|page| MenuItem::action(page.name(), ShowPage(page)));
    Menu {
        name: "View".into(),
        items: pages
            .into_iter()
            .chain([
                MenuItem::separator(),
                MenuItem::action("Search", FocusSearch),
            ])
            .collect(),
        disabled: false,
    }
}

/// Opens the main window, or brings it to the front when it is open.
pub fn open(cx: &mut App) {
    if windows::activate::<MainWindow>(cx) {
        return;
    }
    open_on(Page::Cpu, cx);
}

/// Shows `page`, in the main window brought to the front, or in a new one.
fn show_page(page: Page, cx: &mut App) {
    let Some((root, main_window)) = windows::find::<MainWindow>(cx) else {
        open_on(page, cx);
        return;
    };
    root.update(cx, |_, window, cx| {
        window.activate_window();
        main_window.update(cx, |this, cx| this.show_page(page, cx));
    })
    .ok();
}

fn open_on(page: Page, cx: &mut App) {
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("ChiBeChi".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(640.)), cx)),
        ..Default::default()
    };
    let window = cx.open_window(options, move |window, cx| {
        palette::follow_system_appearance(window, cx);
        let main_window = cx.new(|cx| MainWindow::new(page, window, cx));
        cx.new(|cx| Root::new(main_window, window, cx))
    });
    cx.spawn(async move |_| {
        if let Err(error) = window.await {
            eprintln!("ChiBeChi could not open its window: {error}");
        }
    })
    .detach();
    cx.activate(true);
}

impl MainWindow {
    fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        let run_actions = cx.subscribe(&processes_page, |_, page, RunAction(request), cx| {
            let report = run_action(request, cx);
            page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
        });
        let mut main_window = Self {
            page,
            processes_page,
            _sample_taken: sampler::observe(cx, Self::sample_taken),
            _run_actions: run_actions,
            _version_check_changed: version_check::observe(cx, |_, cx| cx.notify()),
        };
        main_window.show_page(page, cx);
        main_window
    }

    fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        // Wi-Fi details cost CPU time to read, so only the Network page reads
        // them.
        sampler::monitor(cx)
            .lock()
            .watch_wifi(page == Page::Network);
        if page == Page::Processes {
            self.show_processes(cx);
        }
        cx.notify();
    }

    /// Puts the focus in the search field of the page on show, if it has one.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Processes {
            self.processes_page
                .update(cx, |page, cx| page.focus_search(window, cx));
        }
    }

    fn sample_taken(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Processes {
            self.show_processes(cx);
        }
        cx.notify();
    }

    /// Fills the Processes page with the newest Sample's Processes and the
    /// newest Process Action's result. Only the page on show is kept up to
    /// date, because each update copies and sorts every Process.
    fn show_processes(&mut self, cx: &mut Context<Self>) {
        let monitor = sampler::monitor(cx);
        let monitor = monitor.lock();
        self.processes_page.update(cx, |page, cx| {
            page.show(monitor.processes(), cx);
            page.show_last_action(monitor.last_action(), cx);
        });
    }
}

/// Runs a Process Action that the user clicked on a page, and returns its
/// result. The only place a Process Action runs.
fn run_action(request: &ActionRequest, cx: &App) -> ActionReport {
    let monitor = sampler::monitor(cx);
    let mut monitor = monitor.lock();
    monitor.run_action(request.clone()).clone()
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = SidebarMenu::new().children(Page::ALL.map(|page| {
            SidebarMenuItem::new(page.name())
                .active(page == self.page)
                .on_click(cx.listener(move |this, _, _, cx| this.show_page(page, cx)))
        }));
        let interval = settings::get(cx).update_rate.interval();
        let body =
            match self.page {
                Page::Cpu => {
                    cpu_page::render(&sampler::monitor(cx).lock(), interval, cx).into_any_element()
                }
                Page::Memory => memory_page::render(&sampler::monitor(cx).lock(), interval, cx)
                    .into_any_element(),
                Page::Gpu => {
                    gpu_page::render(&sampler::monitor(cx).lock(), interval, cx).into_any_element()
                }
                Page::Disk => {
                    disk_page::render(&sampler::monitor(cx).lock(), interval, cx).into_any_element()
                }
                Page::Network => {
                    let show_network_name = cx.listener(|_, show: &bool, _, cx| {
                        sampler::monitor(cx).lock().show_network_name(*show);
                        cx.notify();
                    });
                    network_page::render(
                        &sampler::monitor(cx).lock(),
                        interval,
                        show_network_name,
                        cx,
                    )
                    .into_any_element()
                }
                Page::Sensors => sensors_page::render(&sampler::monitor(cx).lock(), interval, cx)
                    .into_any_element(),
                Page::Processes => self.processes_page.clone().into_any_element(),
            };

        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                Sidebar::new("sidebar")
                    .w(px(200.))
                    .child(SidebarGroup::new("Pages").child(menu)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .children(version_check::notice(cx))
                    .child(div().flex_1().min_h_0().child(body)),
            )
    }
}
