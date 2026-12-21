use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::Monitor;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Task, Window, div, px};
use gpui_component::{
    ActiveTheme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
};

use crate::cpu_page;

/// How often ChiBeChi takes a Sample.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// The main window: the sidebar and the page it selects.
pub struct MainWindow {
    monitor: Monitor<MacPlatform>,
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
            _sampling: sampling,
        }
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
                    SidebarGroup::new("Pages")
                        .child(SidebarMenu::new().child(SidebarMenuItem::new("CPU").active(true))),
                ),
            )
            .child(div().flex_1().h_full().min_w_0().child(cpu_page::render(
                &self.monitor,
                SAMPLE_INTERVAL,
                cx,
            )))
    }
}
