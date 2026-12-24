use gpui::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::{
    ActiveTheme, Root, Theme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};

use chibechi_core::{ActionReport, ActionRequest};

use crate::diagnosis_page::DiagnosisPage;
use crate::process_actions::RunAction;
use crate::processes_page::ProcessesPage;
use crate::{
    cpu_page, disk_page, gpu_page, memory_page, network_page, sampler, sensors_page, settings,
    version_check, windows,
};

/// A page of the main window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Diagnosis,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Sensors,
    Processes,
}

impl Page {
    const ALL: [Page; 8] = [
        Page::Diagnosis,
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
            Page::Diagnosis => "Diagnosis",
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

/// The main window: the sidebar and the page it selects. Closing it leaves
/// ChiBeChi running and recording; [`open`] brings it back.
pub struct MainWindow {
    page: Page,
    diagnosis_page: Entity<DiagnosisPage>,
    processes_page: Entity<ProcessesPage>,
    _sample_taken: Subscription,
    _version_check_changed: Subscription,
    _run_actions: [Subscription; 2],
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
        let diagnosis_page = cx.new(|_| DiagnosisPage::new());
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        let run_actions = [
            cx.subscribe(&diagnosis_page, |_, page, RunAction(request), cx| {
                let report = run_action(request, cx);
                page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
            }),
            cx.subscribe(&processes_page, |_, page, RunAction(request), cx| {
                let report = run_action(request, cx);
                page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
            }),
        ];
        let mut main_window = Self {
            page: Page::Cpu,
            diagnosis_page,
            processes_page,
            _sample_taken: sampler::observe(cx, Self::sample_taken),
            _version_check_changed: version_check::observe(cx, |_, cx| cx.notify()),
            _run_actions: run_actions,
        };
        main_window.sample_taken(cx);
        main_window
    }

    fn sample_taken(&mut self, cx: &mut Context<Self>) {
        match self.page {
            Page::Diagnosis => self.show_diagnosis(cx),
            Page::Processes => self.show_processes(cx),
            Page::Cpu | Page::Memory | Page::Gpu | Page::Disk | Page::Network | Page::Sensors => {}
        }
        cx.notify();
    }

    /// Fills the Diagnosis page with the newest Diagnosis and the newest
    /// Process Action's result. The checks run only while the page is on
    /// show.
    fn show_diagnosis(&mut self, cx: &mut Context<Self>) {
        let monitor = sampler::monitor(cx);
        let monitor = monitor.lock();
        self.diagnosis_page.update(cx, |page, cx| {
            page.show(monitor.diagnosis(), monitor.diagnosis_covers(), cx);
            page.show_last_action(monitor.last_action(), cx);
        });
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    // Fill the page now, as after a Sample.
                    this.sample_taken(cx);
                }))
        }));
        let interval = settings::get(cx).update_rate.interval();
        let body =
            match self.page {
                Page::Diagnosis => self.diagnosis_page.clone().into_any_element(),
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
                Page::Network => network_page::render(&sampler::monitor(cx).lock(), interval, cx)
                    .into_any_element(),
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
