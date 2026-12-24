use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{ActionRequest, Monitor};
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription, Task,
    Window, div, px,
};
use gpui_component::{
    ActiveTheme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
};

use crate::cpu_page;
use crate::ports_page::PortsPage;
use crate::process_actions::RunAction;
use crate::processes_page::ProcessesPage;

/// How often ChiBeChi takes a Sample.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// A page of the main window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Cpu,
    Ports,
    Processes,
}

impl Page {
    const ALL: [Page; 3] = [Page::Cpu, Page::Ports, Page::Processes];

    fn name(self) -> &'static str {
        match self {
            Page::Cpu => "CPU",
            Page::Ports => "Ports",
            Page::Processes => "Processes",
        }
    }
}

/// The main window: the sidebar and the page it selects.
pub struct MainWindow {
    monitor: Monitor<MacPlatform>,
    page: Page,
    processes_page: Entity<ProcessesPage>,
    ports_page: Entity<PortsPage>,
    _sampling: Task<()>,
    _run_actions: [Subscription; 2],
}

impl MainWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut monitor = Monitor::new(MacPlatform::new());
        monitor.take_sample();
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        processes_page.update(cx, |page, cx| page.show(monitor.processes(), cx));
        let ports_page = cx.new(|cx| PortsPage::new(window, cx));

        let sampling = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SAMPLE_INTERVAL).await;
                let updated = this.update(cx, |this, cx| {
                    this.monitor.take_sample();
                    this.processes_page.update(cx, |page, cx| {
                        page.show(this.monitor.processes(), cx);
                        page.show_last_action(this.monitor.last_action(), cx);
                    });
                    if this.page == Page::Ports {
                        this.show_ports(cx);
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        // The only place a Process Action runs: after the user clicked it.
        let run_actions = [
            cx.subscribe(&processes_page, |this, _, RunAction(request), cx| {
                this.run_action(request, cx);
            }),
            cx.subscribe(&ports_page, |this, _, RunAction(request), cx| {
                this.run_action(request, cx);
            }),
        ];

        Self {
            monitor,
            page: Page::Cpu,
            processes_page,
            ports_page,
            _sampling: sampling,
            _run_actions: run_actions,
        }
    }

    fn run_action(&mut self, request: &ActionRequest, cx: &mut Context<Self>) {
        let report = self.monitor.run_action(request.clone());
        self.processes_page
            .update(cx, |page, cx| page.show_last_action(Some(report), cx));
        self.ports_page
            .update(cx, |page, cx| page.show_last_action(Some(report), cx));
    }

    fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        // Samples read the socket list only while the Ports page shows.
        self.monitor.watch_ports(page == Page::Ports);
        if page == Page::Ports {
            self.show_ports(cx);
        }
        cx.notify();
    }

    fn show_ports(&mut self, cx: &mut Context<Self>) {
        self.ports_page.update(cx, |page, cx| {
            page.show(self.monitor.ports(), cx);
            page.show_last_action(self.monitor.last_action(), cx);
        });
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = SidebarMenu::new().children(Page::ALL.map(|page| {
            SidebarMenuItem::new(page.name())
                .active(page == self.page)
                .on_click(cx.listener(move |this, _, _, cx| this.show_page(page, cx)))
        }));
        let body = match self.page {
            Page::Cpu => cpu_page::render(&self.monitor, SAMPLE_INTERVAL, cx).into_any_element(),
            Page::Ports => self.ports_page.clone().into_any_element(),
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
            .child(div().flex_1().h_full().min_w_0().child(body))
    }
}
