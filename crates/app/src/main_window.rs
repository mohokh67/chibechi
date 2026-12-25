use chibechi_core::{ActionReport, ActionRequest, Process};
use gpui::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::{
    ActiveTheme, Root, Theme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};

use crate::process_actions::RunAction;
use crate::process_detail_page::ProcessDetailPage;
use crate::processes_page::ProcessesPage;
use crate::{
    cpu_page, disk_page, gpu_page, memory_page, network_page, sampler, sensors_page, settings,
    version_check, windows,
};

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

/// The main window: the sidebar and the page it selects, or Process Detail
/// in place of the page while it is open. Closing it leaves ChiBeChi running
/// and recording; [`open`] brings it back.
pub struct MainWindow {
    page: Page,
    processes_page: Entity<ProcessesPage>,
    process_detail: Entity<ProcessDetailPage>,
    _sample_taken: Subscription,
    _run_actions: Subscription,
    _run_detail_actions: Subscription,
    _version_check_changed: Subscription,
}

/// Opens the main window, or brings it to the front when it is open.
pub fn open(cx: &mut App) {
    if windows::activate::<MainWindow>(cx) {
        return;
    }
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
        if let Err(error) = window.await {
            eprintln!("ChiBeChi could not open its window: {error}");
        }
    })
    .detach();
    cx.activate(true);
}

impl MainWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        let process_detail = cx.new(|_| ProcessDetailPage::new());
        let run_actions = cx.subscribe(&processes_page, |_, page, RunAction(request), cx| {
            let report = run_action(request, cx);
            page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
        });
        let run_detail_actions =
            cx.subscribe(&process_detail, |_, page, RunAction(request), cx| {
                let report = run_action(request, cx);
                page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
            });
        let mut main_window = Self {
            page: Page::Cpu,
            processes_page,
            process_detail,
            _sample_taken: sampler::observe(cx, Self::sample_taken),
            _run_actions: run_actions,
            _run_detail_actions: run_detail_actions,
            _version_check_changed: version_check::observe(cx, |_, cx| cx.notify()),
        };
        main_window.sample_taken(cx);
        main_window
    }

    fn sample_taken(&mut self, cx: &mut Context<Self>) {
        // Process Detail covers the page while it is open, so only it reads.
        if self.process_detail.read(cx).process().is_some() {
            self.read_detail(cx);
        } else if self.page == Page::Processes {
            self.show_processes(cx);
        }
        cx.notify();
    }

    /// Starts the reads of the page on show and draws it again.
    fn show_page(&mut self, cx: &mut Context<Self>) {
        // Wi-Fi details cost CPU time to read, so only the Network page
        // reads them.
        sampler::monitor(cx)
            .lock()
            .watch_wifi(self.page == Page::Network);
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

    /// Opens Process Detail of `process` in place of the page, which stops
    /// reading until it shows again.
    pub fn open_detail(&mut self, process: Process, cx: &mut Context<Self>) {
        sampler::monitor(cx).lock().watch_wifi(false);
        self.process_detail
            .update(cx, |page, cx| page.open(process, cx));
        self.read_detail(cx);
        cx.notify();
    }

    /// Closes Process Detail, so ChiBeChi stops reading it, and shows the
    /// page again.
    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.process_detail.update(cx, |page, cx| page.close(cx));
        self.show_page(cx);
    }

    /// Reads Process Detail of the open Process, and only while one is open:
    /// the reads cost too much CPU time to do for every Process.
    fn read_detail(&mut self, cx: &mut Context<Self>) {
        let Some(process) = self.process_detail.read(cx).process().cloned() else {
            return;
        };
        let monitor = sampler::monitor(cx);
        let mut monitor = monitor.lock();
        let detail = monitor.process_detail(&process);
        self.process_detail.update(cx, |page, cx| {
            page.show(detail, cx);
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    this.close_detail(cx);
                }))
        }));
        let interval = settings::get(cx).update_rate.interval();
        let body = if self.process_detail.read(cx).process().is_some() {
            self.process_detail.clone().into_any_element()
        } else {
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
            }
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
