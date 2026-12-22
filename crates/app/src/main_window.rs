use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{Monitor, UpdateRate};
use gpui::{
    Context, IntoElement, ParentElement, Render, Styled, Subscription, Task, Window, div, px,
};
use gpui_component::{
    ActiveTheme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};

use crate::{cpu_page, settings, version_check};

/// The main window: the sidebar and the page it selects.
pub struct MainWindow {
    monitor: Monitor<MacPlatform>,
    update_rate: UpdateRate,
    _sampling: Task<()>,
    _settings_changed: Subscription,
    _version_check_changed: Subscription,
}

impl MainWindow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut monitor = Monitor::new(MacPlatform::new());
        monitor.take_sample();
        let update_rate = settings::get(cx).update_rate;

        Self {
            monitor,
            update_rate,
            _sampling: Self::sample_every(update_rate.interval(), cx),
            _settings_changed: settings::observe(cx, Self::settings_changed),
            _version_check_changed: version_check::observe(cx, |_, cx| cx.notify()),
        }
    }

    /// Takes a Sample every `interval` and redraws, until the task is dropped.
    ///
    /// This is the only place that sets how often ChiBeChi samples. While the
    /// window is hidden (minimized, fully covered, ChiBeChi hidden, display
    /// asleep), gpui requests no frames for it, so drawing stops but this
    /// loop keeps sampling.
    fn sample_every(interval: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let updated = this.update(cx, |this, cx| {
                    this.monitor.take_sample();
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
    }

    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let update_rate = settings::get(cx).update_rate;
        if update_rate != self.update_rate {
            self.update_rate = update_rate;
            // Dropping the old task stops its loop.
            self._sampling = Self::sample_every(update_rate.interval(), cx);
            cx.notify();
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
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .children(version_check::notice(cx))
                    .child(div().flex_1().min_h_0().child(cpu_page::render(
                        &self.monitor,
                        self.update_rate.interval(),
                        cx,
                    ))),
            )
    }
}
