use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{Monitor, UpdateRate};
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription, Task,
    Window, div, px,
};
use gpui_component::{
    ActiveTheme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};

use crate::process_actions::RunAction;
use crate::processes_page::ProcessesPage;
use crate::{
    cpu_page, disk_page, gpu_page, memory_page, network_page, sensors_page, settings, version_check,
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

/// The main window: the sidebar and the page it selects.
pub struct MainWindow {
    monitor: Monitor<MacPlatform>,
    page: Page,
    processes_page: Entity<ProcessesPage>,
    update_rate: UpdateRate,
    _sampling: Task<()>,
    _run_actions: Subscription,
    _settings_changed: Subscription,
    _version_check_changed: Subscription,
}

impl MainWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut monitor = Monitor::new(MacPlatform::new());
        monitor.take_sample();
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        processes_page.update(cx, |page, cx| page.show(monitor.processes(), cx));
        let update_rate = settings::get(cx).update_rate;

        // The only place a Process Action runs: after the user clicked it.
        let run_actions = cx.subscribe(&processes_page, |this, page, RunAction(request), cx| {
            let report = this.monitor.run_action(request.clone());
            page.update(cx, |page, cx| page.show_last_action(Some(report), cx));
        });

        Self {
            monitor,
            page: Page::Cpu,
            processes_page,
            update_rate,
            _sampling: Self::sample_every(update_rate.interval(), cx),
            _run_actions: run_actions,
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
                    this.processes_page.update(cx, |page, cx| {
                        page.show(this.monitor.processes(), cx);
                        page.show_last_action(this.monitor.last_action(), cx);
                    });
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
            Page::Cpu => {
                cpu_page::render(&self.monitor, self.update_rate.interval(), cx).into_any_element()
            }
            Page::Memory => memory_page::render(&self.monitor, self.update_rate.interval(), cx)
                .into_any_element(),
            Page::Gpu => {
                gpu_page::render(&self.monitor, self.update_rate.interval(), cx).into_any_element()
            }
            Page::Disk => {
                disk_page::render(&self.monitor, self.update_rate.interval(), cx).into_any_element()
            }
            Page::Network => {
                let show_network_name = cx.listener(|this, show: &bool, _, cx| {
                    this.monitor.show_network_name(*show);
                    cx.notify();
                });
                network_page::render(
                    &self.monitor,
                    self.update_rate.interval(),
                    show_network_name,
                    cx,
                )
                .into_any_element()
            }
            Page::Sensors => sensors_page::render(&self.monitor, self.update_rate.interval(), cx)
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
