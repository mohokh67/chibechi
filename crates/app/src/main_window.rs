use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::Monitor;
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Task, Window, div, px,
};
use gpui_component::{
    ActiveTheme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
};

use crate::cpu_page;
use crate::network_page;
use crate::processes_page::ProcessesPage;

/// How often ChiBeChi takes a Sample.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// A page of the main window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Cpu,
    Network,
    Processes,
}

impl Page {
    const ALL: [Page; 3] = [Page::Cpu, Page::Network, Page::Processes];

    fn name(self) -> &'static str {
        match self {
            Page::Cpu => "CPU",
            Page::Network => "Network",
            Page::Processes => "Processes",
        }
    }
}

/// The main window: the sidebar and the page it selects.
pub struct MainWindow {
    monitor: Monitor<MacPlatform>,
    page: Page,
    processes_page: Entity<ProcessesPage>,
    _sampling: Task<()>,
}

impl MainWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut monitor = Monitor::new(MacPlatform::new());
        monitor.take_sample();
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        processes_page.update(cx, |page, cx| page.show(monitor.processes(), cx));

        let sampling = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SAMPLE_INTERVAL).await;
                let updated = this.update(cx, |this, cx| {
                    this.monitor.take_sample();
                    this.processes_page
                        .update(cx, |page, cx| page.show(this.monitor.processes(), cx));
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        Self {
            monitor,
            page: Page::Cpu,
            processes_page,
            _sampling: sampling,
        }
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = SidebarMenu::new().children(Page::ALL.map(|page| {
            SidebarMenuItem::new(page.name())
                .active(page == self.page)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    // Wi-Fi details cost CPU time to read, so only the
                    // Network page reads them.
                    this.monitor.watch_wifi(page == Page::Network);
                    cx.notify();
                }))
        }));
        let body = match self.page {
            Page::Cpu => cpu_page::render(&self.monitor, SAMPLE_INTERVAL, cx).into_any_element(),
            Page::Network => {
                let show_network_name = cx.listener(|this, show: &bool, _, cx| {
                    this.monitor.show_network_name(*show);
                    cx.notify();
                });
                network_page::render(&self.monitor, SAMPLE_INTERVAL, show_network_name, cx)
                    .into_any_element()
            }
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
