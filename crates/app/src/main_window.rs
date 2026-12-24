use std::time::Duration;

use chibechi::platform::MacPlatform;
use chibechi_core::{ActionRequest, Monitor, Process, UpdateRate, Value};
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription, Task,
    Window, div, px,
};
use gpui_component::{
    ActiveTheme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};

use crate::ports_page::PortsPage;
use crate::process_actions::RunAction;
use crate::process_detail_page::ProcessDetailPage;
use crate::processes_page::ProcessesPage;
use crate::{cpu_page, settings, version_check};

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

/// The main window: the sidebar and the page it selects, or Process Detail
/// in place of the page while it is open.
pub struct MainWindow {
    monitor: Monitor<MacPlatform>,
    page: Page,
    processes_page: Entity<ProcessesPage>,
    ports_page: Entity<PortsPage>,
    process_detail: Entity<ProcessDetailPage>,
    update_rate: UpdateRate,
    _sampling: Task<()>,
    _settings_changed: Subscription,
    _version_check_changed: Subscription,
    _run_actions: [Subscription; 3],
}

impl MainWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut monitor = Monitor::new(MacPlatform::new());
        monitor.look_up_host_names(settings::get(cx).look_up_host_names);
        monitor.take_sample();
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        processes_page.update(cx, |page, cx| page.show(monitor.processes(), cx));
        let ports_page = cx.new(|cx| PortsPage::new(window, cx));
        let process_detail = cx.new(|_| ProcessDetailPage::new());
        let update_rate = settings::get(cx).update_rate;

        // The only place a Process Action runs: after the user clicked it.
        let run_actions = [
            cx.subscribe(&processes_page, |this, _, RunAction(request), cx| {
                this.run_action(request, cx);
            }),
            cx.subscribe(&ports_page, |this, _, RunAction(request), cx| {
                this.run_action(request, cx);
            }),
            cx.subscribe(&process_detail, |this, _, RunAction(request), cx| {
                this.run_action(request, cx);
            }),
        ];

        Self {
            monitor,
            page: Page::Cpu,
            processes_page,
            ports_page,
            process_detail,
            update_rate,
            _sampling: Self::sample_every(update_rate.interval(), cx),
            _settings_changed: settings::observe(cx, Self::settings_changed),
            _version_check_changed: version_check::observe(cx, |_, cx| cx.notify()),
            _run_actions: run_actions,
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
                    // The user may have picked another part of Process
                    // Detail since the last Sample.
                    this.watch_sockets(cx);
                    this.monitor.take_sample();
                    this.processes_page.update(cx, |page, cx| {
                        page.show(this.monitor.processes(), cx);
                        page.show_last_action(this.monitor.last_action(), cx);
                    });
                    if this.page == Page::Ports {
                        this.show_ports(cx);
                    }
                    this.read_detail(cx);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
    }

    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let settings = settings::get(cx);
        self.monitor.look_up_host_names(settings.look_up_host_names);
        // Host names go at once when the user turns them off.
        if self.page == Page::Ports {
            self.show_ports(cx);
        }
        let update_rate = settings.update_rate;
        if update_rate != self.update_rate {
            self.update_rate = update_rate;
            // Dropping the old task stops its loop.
            self._sampling = Self::sample_every(update_rate.interval(), cx);
            cx.notify();
        }
    }

    fn run_action(&mut self, request: &ActionRequest, cx: &mut Context<Self>) {
        let report = self.monitor.run_action(request.clone());
        self.processes_page
            .update(cx, |page, cx| page.show_last_action(Some(report), cx));
        self.ports_page
            .update(cx, |page, cx| page.show_last_action(Some(report), cx));
        self.process_detail
            .update(cx, |page, cx| page.show_last_action(Some(report), cx));
    }

    fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.close_detail(cx);
        self.watch_sockets(cx);
        if page == Page::Ports {
            self.show_ports(cx);
        }
        cx.notify();
    }

    /// Samples read the socket list only while the Ports page or the
    /// network part of Process Detail shows: reading it costs CPU time. They
    /// ask the Helper for the sockets of Protected Processes only while the
    /// Ports page or the network part of a Protected Process shows.
    fn watch_sockets(&mut self, cx: &Context<Self>) {
        let detail = self.process_detail.read(cx);
        let (watch, through_helper) = match detail.process() {
            Some(process) => (
                detail.shows_network(),
                detail.shows_network() && process.protected == Value::Available(true),
            ),
            None => (self.page == Page::Ports, self.page == Page::Ports),
        };
        self.monitor.watch_ports(watch);
        self.monitor.watch_protected_ports(through_helper);
    }

    fn show_ports(&mut self, cx: &mut Context<Self>) {
        self.ports_page.update(cx, |page, cx| {
            page.show(self.monitor.ports(), cx);
            page.show_last_action(self.monitor.last_action(), cx);
        });
    }

    /// Opens Process Detail of `process` in place of the page.
    pub fn open_detail(&mut self, process: Process, cx: &mut Context<Self>) {
        self.process_detail
            .update(cx, |page, cx| page.open(process, cx));
        self.read_detail(cx);
        cx.notify();
    }

    /// Closes Process Detail, so ChiBeChi stops reading it.
    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.process_detail.update(cx, |page, cx| page.close(cx));
        cx.notify();
    }

    /// Reads Process Detail of the open Process, and only while one is open:
    /// the reads cost too much CPU time to do for every Process.
    fn read_detail(&mut self, cx: &mut Context<Self>) {
        let Some(process) = self.process_detail.read(cx).process().cloned() else {
            return;
        };
        let detail = self.monitor.process_detail(&process);
        self.process_detail.update(cx, |page, cx| {
            page.show(detail, cx);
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
        let body = if self.process_detail.read(cx).process().is_some() {
            self.process_detail.clone().into_any_element()
        } else {
            match self.page {
                Page::Cpu => cpu_page::render(&self.monitor, self.update_rate.interval(), cx)
                    .into_any_element(),
                Page::Ports => self.ports_page.clone().into_any_element(),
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
