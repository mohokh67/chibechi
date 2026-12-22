use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::Monitor;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Task, Window, div, px};
use gpui_component::{
    ActiveTheme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
};

use crate::{cpu_page, sensors_page};

/// How often ChiBeChi takes a Sample.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// A page the sidebar can select.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Cpu,
    Sensors,
}

/// The main window: the sidebar and the page it selects.
pub struct MainWindow {
    monitor: Monitor<MacPlatform>,
    page: Page,
    _sampling: Task<()>,
}

impl MainWindow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut monitor = Monitor::new(MacPlatform::new());
        monitor.take_sample();

        let sampling = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SAMPLE_INTERVAL).await;
                let updated = this.update(cx, |this, cx| {
                    this.monitor.take_sample();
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
            _sampling: sampling,
        }
    }

    /// The sidebar entry that selects `page`.
    fn page_item(&self, page: Page, label: &'static str, cx: &Context<Self>) -> SidebarMenuItem {
        SidebarMenuItem::new(label)
            .active(self.page == page)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                cx.notify();
            }))
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                Sidebar::new("sidebar").w(px(200.)).child(
                    SidebarGroup::new("Pages").child(
                        SidebarMenu::new()
                            .child(self.page_item(Page::Cpu, "CPU", cx))
                            .child(self.page_item(Page::Sensors, "Sensors", cx)),
                    ),
                ),
            )
            .child(div().flex_1().h_full().min_w_0().child(match self.page {
                Page::Cpu => {
                    cpu_page::render(&self.monitor, SAMPLE_INTERVAL, cx).into_any_element()
                }
                Page::Sensors => {
                    sensors_page::render(&self.monitor, SAMPLE_INTERVAL, cx).into_any_element()
                }
            }))
    }
}
