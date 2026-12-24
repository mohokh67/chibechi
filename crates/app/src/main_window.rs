use std::rc::Rc;

use chibechi_core::{TimeRange, Timestamp};
use gpui::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::{
    ActiveTheme, Root, Theme, h_flex,
    sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
    v_flex,
};

use crate::processes_page::ProcessesPage;
use crate::time_range::{self, TimeRangeView};
use crate::{cpu_page, sampler, version_check, windows};

/// A page of the main window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Cpu,
    Processes,
}

impl Page {
    const ALL: [Page; 2] = [Page::Cpu, Page::Processes];

    fn name(self) -> &'static str {
        match self {
            Page::Cpu => "CPU",
            Page::Processes => "Processes",
        }
    }

    /// Whether the page shows only live data, whatever time range is
    /// picked. The toolbar then says "Live only". Ports will be one: it is
    /// never saved to History.
    fn live_only(self) -> bool {
        match self {
            Page::Cpu | Page::Processes => false,
        }
    }
}

/// The main window: the toolbar, the sidebar and the page it selects.
/// Closing it leaves ChiBeChi running and recording; [`open`] brings it back.
pub struct MainWindow {
    page: Page,
    time: TimeRangeView,
    processes_page: Entity<ProcessesPage>,
    _sample_taken: Subscription,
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
        let this = cx.weak_entity();
        let on_pick = Rc::new(move |moment: Timestamp, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.pick_moment(moment, cx))
                .ok();
        });
        let mut main_window = Self {
            page: Page::Cpu,
            time: TimeRangeView::new(on_pick),
            processes_page,
            _sample_taken: sampler::observe(cx, Self::sample_taken),
            _version_check_changed: version_check::observe(cx, |_, cx| cx.notify()),
        };
        main_window.sample_taken(cx);
        main_window
    }

    /// Redraws for the new Sample. A range from History changes only about
    /// once a minute, so it costs nothing between its reads.
    fn sample_taken(&mut self, cx: &mut Context<Self>) {
        if self.page.live_only() || self.time.needs_redraw() {
            if self.page == Page::Processes {
                self.show_processes(cx);
            }
            cx.notify();
        }
    }

    fn set_range(&mut self, range: TimeRange, cx: &mut Context<Self>) {
        self.time.set_range(range);
        if self.page == Page::Processes {
            self.show_processes(cx);
        }
        cx.notify();
    }

    fn pick_moment(&mut self, moment: Timestamp, cx: &mut Context<Self>) {
        self.time.pick(moment);
        cx.notify();
    }

    /// Fills the Processes page with the newest Sample's Processes, or with
    /// those History saved for the picked moment. Only the page on show is
    /// kept up to date, because each update copies and sorts every Process.
    fn show_processes(&mut self, cx: &mut Context<Self>) {
        let monitor = sampler::monitor(cx);
        let monitor = monitor.lock();
        if self.time.range() == TimeRange::Live {
            self.processes_page
                .update(cx, |page, cx| page.show(monitor.processes(), cx));
        } else {
            let saved = self.time.saved_processes(&monitor);
            self.processes_page
                .update(cx, |page, cx| page.show_saved(saved, cx));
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
                    if page == Page::Processes {
                        this.show_processes(cx);
                    }
                    cx.notify();
                }))
        }));
        let body = match self.page {
            Page::Cpu => cpu_page::render(&sampler::monitor(cx).lock(), &mut self.time, cx)
                .into_any_element(),
            Page::Processes => self.processes_page.clone().into_any_element(),
        };
        let toolbar = time_range::toolbar(
            self.time.range(),
            self.page.live_only(),
            cx.listener(|this, range, _, cx| this.set_range(*range, cx)),
            cx,
        );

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
                    .child(toolbar)
                    .children(version_check::notice(cx))
                    .child(div().flex_1().min_h_0().child(body)),
            )
    }
}
