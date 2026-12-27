use std::rc::Rc;

use chibechi_core::{ActionReport, ActionRequest, DataMode, Process, Tile, TimeRange, Timestamp};
use gpui::{
    Action, AnyElement, AnyWindowHandle, App, AppContext, Context, Entity, FocusHandle,
    InteractiveElement, IntoElement, Menu, MenuItem, ParentElement, Pixels, Render, Size,
    StyleRefinement, Styled, Subscription, Window, WindowBounds, WindowOptions, deferred, div, px,
    size, transparent_black,
};
use gpui_component::{
    ActiveTheme, Root, WindowExt, h_flex,
    sidebar::{Sidebar, SidebarMenu, SidebarMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName;

use crate::diagnosis_page::DiagnosisPage;
use crate::keyboard::{self, FocusSearch};
use crate::overview_page::{self, Overview};
use crate::ports_page::PortsPage;
use crate::process_actions::RunAction;
use crate::process_detail_page::ProcessDetailPage;
use crate::processes_page::ProcessesPage;
use crate::still::{self, Still};
use crate::time_range::{self, TimeRangeView, ToolbarContent};
use crate::{
    cpu_page, disk_page, gpu_page, limited_mode, memory_page, network_page, onboarding, palette,
    sampler, sensors_page, settings, surface, version_check, windows,
};

/// Shows a page of the main window, opening the window if it is closed.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = chibechi, no_json)]
pub struct ShowPage(Page);

/// A page of the main window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Diagnosis,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Ports,
    Sensors,
    Processes,
}

impl Page {
    const ALL: [Page; 10] = [
        Page::Overview,
        Page::Diagnosis,
        Page::Cpu,
        Page::Memory,
        Page::Gpu,
        Page::Disk,
        Page::Network,
        Page::Ports,
        Page::Sensors,
        Page::Processes,
    ];

    /// The page's picture in the sidebar.
    fn icon(self) -> IconName {
        match self {
            Page::Overview => IconName::LayoutDashboard,
            Page::Diagnosis => IconName::Stethoscope,
            Page::Cpu => IconName::Cpu,
            Page::Memory => IconName::MemoryStick,
            Page::Gpu => IconName::Gpu,
            Page::Disk => IconName::HardDrive,
            Page::Network => IconName::ArrowDownUp,
            Page::Ports => IconName::EthernetPort,
            Page::Sensors => IconName::Thermometer,
            Page::Processes => IconName::ListTree,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Diagnosis => "Diagnosis",
            Page::Cpu => "CPU",
            Page::Memory => "Memory",
            Page::Gpu => "GPU",
            Page::Disk => "Disk",
            Page::Network => "Network",
            Page::Ports => "Ports",
            Page::Sensors => "Sensors",
            Page::Processes => "Processes",
        }
    }

    /// Whether the page shows only live data, whatever time range is
    /// picked, so it changes with each Sample. The toolbar then says "Live
    /// only". Ports is one: it is never saved to History. Diagnosis looks at
    /// the last 10 minutes only, and History has no past range for the
    /// Memory, GPU, Disk, Network or Sensors charts yet.
    fn live_only(self) -> bool {
        match self {
            Page::Overview | Page::Cpu | Page::Processes => false,
            Page::Diagnosis
            | Page::Memory
            | Page::Gpu
            | Page::Disk
            | Page::Network
            | Page::Ports
            | Page::Sensors => true,
        }
    }

    /// Whether the page shows how fast each Process downloads and uploads.
    fn shows_process_traffic(self) -> bool {
        matches!(self, Page::Network | Page::Processes)
    }

    /// The page a tile of the Overview opens.
    pub fn of(tile: Tile) -> Page {
        match tile {
            Tile::Cpu => Page::Cpu,
            Tile::Memory => Page::Memory,
            Tile::Gpu => Page::Gpu,
            Tile::Disk => Page::Disk,
            Tile::Network => Page::Network,
            Tile::Sensors => Page::Sensors,
        }
    }
}

const SIDEBAR_WIDTH: Pixels = px(200.);

/// Draws above every dialog: gpui-component draws them at 10 and up.
const OVER_DIALOGS: usize = 100;

/// The size of a new window: wide enough for the Listening Ports table, and
/// high enough for the Overview's tiles and most of its chart. gpui makes it
/// smaller on a screen where it does not fit.
const FIRST_SIZE: Size<Pixels> = size(px(1280.), px(860.));

/// The smallest window in which every page still fits.
const SMALLEST_WINDOW: Size<Pixels> = size(px(860.), px(560.));

// Each page needs a shortcut.
const _: () = assert!(Page::ALL.len() <= keyboard::PAGES.len());

/// What to do when the user clicks a link to a page, such as a tile of the
/// Overview.
pub type OpenPage = Rc<dyn Fn(Page, &mut Window, &mut App)>;

/// The main window: the toolbar, the sidebar and the page it selects, or
/// Process Detail in place of the page while it is open. Closing it leaves
/// ChiBeChi running and recording; [`open`] brings it back.
pub struct MainWindow {
    page: Page,
    time: TimeRangeView,
    open_page: OpenPage,
    overview: Overview,
    diagnosis_page: Entity<DiagnosisPage>,
    ports_page: Entity<PortsPage>,
    processes_page: Entity<ProcessesPage>,
    process_detail: Entity<ProcessDetailPage>,
    sidebar: Entity<Still<SidebarContent>>,
    toolbar: Entity<Still<ToolbarContent>>,
    /// The focus of the part under the toolbar as a whole, which is no Tab
    /// stop: Tab goes from here to the first control of the page.
    body_focus: FocusHandle,
    /// The window, while the onboarding screen of the first launch waits
    /// for a Sample: whether it shows depends on the data mode, and the
    /// window can open before the first Sample.
    onboarding_window: Option<AnyWindowHandle>,
    _sample_taken: Subscription,
    _run_actions: [Subscription; 4],
    _detail_changed: Subscription,
    _version_check_changed: Subscription,
    _changed: Subscription,
    _focus_lost: Subscription,
}

/// What the sidebar shows.
#[derive(Clone, Copy, PartialEq)]
struct SidebarContent {
    page: Page,
    mode: DataMode,
}

impl SidebarContent {
    fn now(page: Page, cx: &App) -> Self {
        Self {
            page,
            mode: sampler::monitor(cx).lock().data_mode(),
        }
    }
}

/// Registers what the main window does app-wide, and gives the action of each
/// page, in sidebar order, for their shortcuts.
pub fn init(cx: &mut App) -> [ShowPage; Page::ALL.len()] {
    windows::on_action(cx, |ShowPage(page): &ShowPage, cx| show_page(*page, cx));
    windows::on_action(cx, |_: &FocusSearch, cx| {
        if let Some((root, main_window)) = windows::find::<MainWindow>(cx) {
            root.update(cx, |_, window, cx| {
                // Not from the Settings window.
                if window.is_window_active() {
                    main_window.update(cx, |this, cx| this.focus_search(window, cx));
                }
            })
            .ok();
        }
    });
    Page::ALL.map(ShowPage)
}

/// The View menu: the pages, each with its shortcut, and the search.
pub fn view_menu() -> Menu {
    let pages = Page::ALL.map(|page| MenuItem::action(page.name(), ShowPage(page)));
    Menu {
        name: "View".into(),
        items: pages
            .into_iter()
            .chain([
                MenuItem::separator(),
                MenuItem::action("Search", FocusSearch),
            ])
            .collect(),
        disabled: false,
    }
}

/// Opens the main window, or brings it to the front when it is open.
pub fn open(cx: &mut App) {
    if windows::activate::<MainWindow>(cx) {
        return;
    }
    open_on(Page::Overview, cx);
}

/// Shows `page`, in the main window brought to the front, or in a new one.
fn show_page(page: Page, cx: &mut App) {
    let Some((root, main_window)) = windows::find::<MainWindow>(cx) else {
        open_on(page, cx);
        return;
    };
    root.update(cx, |_, window, cx| {
        window.activate_window();
        main_window.update(cx, |this, cx| {
            this.open_page(page, cx);
            this.focus_page(window, cx);
        });
    })
    .ok();
}

fn open_on(page: Page, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, FIRST_SIZE, cx)),
        window_min_size: Some(SMALLEST_WINDOW),
        ..surface::window_options("ChiBeChi")
    };
    let window = cx.open_window(options, move |window, cx| {
        palette::follow_system_appearance(window, cx);
        let main_window = cx.new(|cx| MainWindow::new(page, window, cx));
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
    fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let diagnosis_page = cx.new(|_| DiagnosisPage::new());
        let ports_page = cx.new(|cx| PortsPage::new(window, cx));
        let processes_page = cx.new(|cx| ProcessesPage::new(window, cx));
        let process_detail = cx.new(|_| ProcessDetailPage::new());
        let run_actions = [
            cx.subscribe(&diagnosis_page, |_, page, RunAction(request), cx| {
                let report = run_action(request, cx);
                page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
            }),
            cx.subscribe(&ports_page, |_, page, RunAction(request), cx| {
                let report = run_action(request, cx);
                page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
            }),
            cx.subscribe(&processes_page, |_, page, RunAction(request), cx| {
                let report = run_action(request, cx);
                page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
            }),
            cx.subscribe(&process_detail, |_, page, RunAction(request), cx| {
                let report = run_action(request, cx);
                page.update(cx, |page, cx| page.show_last_action(Some(&report), cx));
            }),
        ];
        let detail_changed = cx.observe(&process_detail, |this, _, cx| {
            this.watch_sockets(cx);
            this.watch_traffic(cx);
        });
        let this = cx.weak_entity();
        let on_pick = Rc::new(move |moment: Timestamp, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.pick_moment(moment, cx))
                .ok();
        });
        let this = cx.weak_entity();
        let open_page: OpenPage = Rc::new(move |page: Page, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.open_page(page, cx)).ok();
        });
        let time = TimeRangeView::new(on_pick);
        let sidebar = {
            let content = SidebarContent::now(page, cx);
            let open_page = open_page.clone();
            cx.new(|_| Still::new(content, move |content, cx| sidebar(content, &open_page, cx)))
        };
        let toolbar = {
            let content = ToolbarContent {
                title: page.name(),
                range: time.range(),
                live_only: page.live_only(),
            };
            let this = cx.weak_entity();
            cx.new(|_| {
                Still::new(content, move |content, cx| {
                    let this = this.clone();
                    let set_range = move |range: &TimeRange, _: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| this.set_range(*range, cx)).ok();
                    };
                    time_range::toolbar(content, set_range, cx).into_any_element()
                })
            })
        };
        let mut main_window = Self {
            page,
            time,
            open_page,
            overview: Overview::default(),
            diagnosis_page,
            ports_page,
            processes_page,
            process_detail,
            sidebar,
            toolbar,
            body_focus: cx.focus_handle(),
            onboarding_window: None,
            _sample_taken: sampler::observe(cx, Self::sample_taken),
            _run_actions: run_actions,
            _detail_changed: detail_changed,
            _version_check_changed: version_check::observe(cx, |_, cx| cx.notify()),
            _changed: cx.observe_self(Self::update_frame),
            _focus_lost: cx.on_focus_lost(window, Self::focus_lost),
        };
        main_window.open_page(page, cx);
        main_window.onboarding_window = Some(window.window_handle());
        main_window
    }

    /// Gives the sidebar and the toolbar what they show now. Runs after each
    /// notify of this view, before gpui draws it, and after each Sample.
    /// gpui draws them again only for a change given here, so whatever
    /// changes what they show must end in one of the two.
    fn update_frame(&mut self, cx: &mut Context<Self>) {
        let content = SidebarContent::now(self.page, cx);
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.show(content, cx));
        let detail_open = self.detail_open(cx);
        let content = ToolbarContent {
            title: if detail_open {
                "Process Detail"
            } else {
                self.page.name()
            },
            range: self.time.range(),
            // Process Detail shows only what is happening now.
            live_only: detail_open || self.page.live_only(),
        };
        self.toolbar
            .update(cx, |toolbar, cx| toolbar.show(content, cx));
    }

    /// Puts the focus in the search field of the page on show, if it has one.
    /// Process Detail has none, and covers that of the page. An open dialog
    /// keeps the focus.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail_open(cx) || window.has_active_dialog(cx) {
            return;
        }
        match self.page {
            Page::Ports => self
                .ports_page
                .update(cx, |page, cx| page.focus_search(window, cx)),
            Page::Processes => self
                .processes_page
                .update(cx, |page, cx| page.focus_search(window, cx)),
            _ => {}
        }
    }

    /// Puts the focus in what is on show under the toolbar: the table of a
    /// page that is one, so the arrow keys move in it at once, else just
    /// before the first control. An open dialog keeps the focus.
    pub fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let table = match self.page {
            _ if self.detail_open(cx) => None,
            Page::Ports => self.ports_page.read(cx).table_focus(cx),
            Page::Processes => self.processes_page.read(cx).table_focus(cx),
            _ => None,
        };
        window.focus(&table.unwrap_or_else(|| self.body_focus.clone()), cx);
    }

    /// The focused control is no longer on show, such as a table whose rows
    /// became unavailable. gpui would send keys to it still, so Tab would do
    /// nothing until a click. With nothing focused Tab works, and a closing
    /// dialog clears the focus on purpose, to give it back at its end.
    fn focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.focused(cx).is_some() {
            self.focus_page(window, cx);
            // gpui draws nothing for a focus moved from here.
            window.defer(cx, |window, _| window.refresh());
        }
    }

    /// Shows the new Sample. A range from History is read again only about
    /// once a minute. gpui draws the window for each Sample even then,
    /// because `render` reads the sampler.
    fn sample_taken(&mut self, cx: &mut Context<Self>) {
        self.show_onboarding(cx);
        // Process Detail covers the page while it is open, so only it reads.
        if self.detail_open(cx) {
            self.read_detail(cx);
            cx.notify();
            return;
        }
        // Ask the range first: a page that redraws anyway still needs it to
        // read History again once a minute.
        let range_changed = self.time.needs_redraw();
        if range_changed || self.page.live_only() {
            self.show_page(cx);
            cx.notify();
        } else {
            // The page stays as it is, but the data mode can be new.
            self.update_frame(cx);
        }
    }

    /// Opens the onboarding screen of the first launch once a Sample tells
    /// the data mode, unless the user answered it before.
    fn show_onboarding(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self.onboarding_window else {
            return;
        };
        let mode = sampler::monitor(cx).lock().data_mode();
        let shown = window.update(cx, |_, window, cx| {
            onboarding::show_on_first_launch(mode, window, cx);
        });
        if shown.is_ok() {
            self.onboarding_window = None;
        }
    }

    /// Shows `page`, in place of Process Detail if it is open, and starts the
    /// page's reads.
    fn open_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.process_detail
            .update(cx, |detail, cx| detail.close(cx));
        // Wi-Fi details, the socket list and each Process's network use
        // cost CPU time to read, so only the pages that show them read them.
        // The Sensors are read less often while their page is closed. The
        // Process list and GPU use by Process are read less often while the
        // Overview is open: people leave ChiBeChi on that page.
        {
            let monitor = sampler::monitor(cx);
            let mut monitor = monitor.lock();
            monitor.watch_wifi(page == Page::Network);
            monitor.watch_sensors(page == Page::Sensors);
            monitor.watch_processes(page != Page::Overview);
            monitor.watch_ports(page == Page::Ports);
            monitor.watch_protected_ports(page == Page::Ports);
            monitor.watch_process_traffic(page.shows_process_traffic());
            monitor.watch_protected_traffic(page.shows_process_traffic());
        }
        // Fill the page now, as after a Sample.
        self.show_page(cx);
        cx.notify();
    }

    fn set_range(&mut self, range: TimeRange, cx: &mut Context<Self>) {
        self.time.set_range(range);
        if !self.detail_open(cx) {
            self.show_page(cx);
        }
        cx.notify();
    }

    fn pick_moment(&mut self, moment: Timestamp, cx: &mut Context<Self>) {
        self.time.pick(moment);
        cx.notify();
    }

    /// Fills the page on show, for the pages that keep their own copy of
    /// what they show.
    fn show_page(&mut self, cx: &mut Context<Self>) {
        match self.page {
            Page::Overview => {
                self.overview = Overview::read(&sampler::monitor(cx).lock(), self.time.range());
            }
            Page::Diagnosis => self.show_diagnosis(cx),
            Page::Ports => self.show_ports(cx),
            Page::Processes => self.show_processes(cx),
            Page::Cpu | Page::Memory | Page::Gpu | Page::Disk | Page::Network | Page::Sensors => {}
        }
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

    /// Samples read the socket list only while the Ports page or the
    /// network part of Process Detail shows: reading it costs CPU time. They
    /// ask the Helper for the sockets of Protected Processes only while the
    /// Ports page or the network part of a Protected Process shows. Runs
    /// each time Process Detail changes, so picking its network part starts
    /// the reads at once and leaving it stops them.
    fn watch_sockets(&mut self, cx: &mut Context<Self>) {
        let (watch, through_helper) = self.network_watches(self.page == Page::Ports, cx);
        let monitor = sampler::monitor(cx);
        let mut monitor = monitor.lock();
        monitor.watch_ports(watch);
        monitor.watch_protected_ports(through_helper);
    }

    /// Whether Samples must read a part of the network data, and whether they
    /// must ask the Helper for it too. An open Process Detail decides both by
    /// its network part; else the page does, which shows it or not.
    fn network_watches(&self, page_shows: bool, cx: &App) -> (bool, bool) {
        let detail = self.process_detail.read(cx);
        match detail.process() {
            Some(process) => (
                detail.shows_network(),
                detail.shows_network() && process.is_protected(),
            ),
            None => (page_shows, page_shows),
        }
    }

    /// Samples read how fast each Process downloads and uploads only while a
    /// page with those speeds or the network part of Process Detail shows, and
    /// ask the Helper for them only while those of a Protected Process can
    /// show. Runs each time Process Detail changes, as
    /// [`MainWindow::watch_sockets`].
    fn watch_traffic(&mut self, cx: &mut Context<Self>) {
        let (watch, through_helper) = self.network_watches(self.page.shows_process_traffic(), cx);
        let monitor = sampler::monitor(cx);
        let mut monitor = monitor.lock();
        monitor.watch_process_traffic(watch);
        monitor.watch_protected_traffic(through_helper);
    }

    /// Fills the Ports page with the newest Sample's Listening Ports and
    /// Connections and the newest Process Action's result. Samples read the
    /// socket list only while the page is on show.
    fn show_ports(&mut self, cx: &mut Context<Self>) {
        let monitor = sampler::monitor(cx);
        let monitor = monitor.lock();
        self.ports_page.update(cx, |page, cx| {
            page.show(monitor.ports(), monitor.data_mode(), cx);
            page.show_last_action(monitor.last_action(), cx);
        });
    }

    /// Fills the Processes page with the newest Sample's Processes, or with
    /// those History saved for the picked moment, and the newest Process
    /// Action's result. Only the page on show is kept up to date, because
    /// each update copies and sorts every Process.
    fn show_processes(&mut self, cx: &mut Context<Self>) {
        let monitor = sampler::monitor(cx);
        let monitor = monitor.lock();
        let mode = monitor.data_mode();
        if self.time.range() == TimeRange::Live {
            self.processes_page
                .update(cx, |page, cx| page.show(monitor.processes(), mode, cx));
        } else {
            let saved = self.time.saved_processes(&monitor);
            self.processes_page
                .update(cx, |page, cx| page.show_saved(saved, mode, cx));
        }
        self.processes_page.update(cx, |page, cx| {
            page.show_last_action(monitor.last_action(), cx)
        });
    }

    /// Whether Process Detail is open, in place of the page.
    fn detail_open(&self, cx: &App) -> bool {
        self.process_detail.read(cx).process().is_some()
    }

    /// Opens Process Detail of `process` in place of the page, which stops
    /// reading until it shows again.
    pub fn open_detail(&mut self, process: Process, cx: &mut Context<Self>) {
        {
            let monitor = sampler::monitor(cx);
            let mut monitor = monitor.lock();
            monitor.watch_wifi(false);
            monitor.watch_sensors(false);
            monitor.watch_processes(true);
            monitor.watch_ports(false);
            monitor.watch_protected_ports(false);
            monitor.watch_process_traffic(false);
            monitor.watch_protected_traffic(false);
        }
        self.process_detail
            .update(cx, |page, cx| page.open(process, cx));
        self.read_detail(cx);
        cx.notify();
    }

    /// Closes Process Detail, so ChiBeChi stops reading it, and shows the
    /// page again.
    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.open_page(self.page, cx);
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
            page.show(detail, monitor.data_mode(), cx);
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

/// The sidebar: the pages, and whether ChiBeChi has full data.
fn sidebar(content: &SidebarContent, open: &OpenPage, cx: &App) -> AnyElement {
    let menu = SidebarMenu::new().children(Page::ALL.map(|page| {
        let open = open.clone();
        SidebarMenuItem::new(page.name())
            .icon(page.icon())
            .active(page == content.page)
            .on_click(move |_, window, cx| open(page, window, cx))
    }));
    let sidebar = Sidebar::new("sidebar")
        .w(SIDEBAR_WIDTH)
        .child(menu)
        .footer(limited_mode::indicator(content.mode, cx));
    v_flex()
        .size_full()
        // The window buttons are on this bar.
        .child(
            surface::bar()
                .bg(cx.theme().sidebar)
                .border_b_0()
                .border_r_1()
                .border_color(cx.theme().sidebar_border),
        )
        .child(div().flex_1().min_h_0().child(sidebar))
        .into_any_element()
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let interval = settings::get(cx).update_rate.interval();
        let body = if self.detail_open(cx) {
            self.process_detail.clone().into_any_element()
        } else {
            match self.page {
                Page::Overview => overview_page::render(
                    &self.overview,
                    &sampler::monitor(cx).lock(),
                    &mut self.time,
                    &self.open_page,
                    cx,
                )
                .into_any_element(),
                Page::Diagnosis => self.diagnosis_page.clone().into_any_element(),
                Page::Cpu => cpu_page::render(&sampler::monitor(cx).lock(), &mut self.time, cx)
                    .into_any_element(),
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
                Page::Ports => self.ports_page.clone().into_any_element(),
                Page::Sensors => sensors_page::render(&sampler::monitor(cx).lock(), interval, cx)
                    .into_any_element(),
                Page::Processes => self.processes_page.clone().into_any_element(),
            }
        };
        let sidebar = StyleRefinement::default()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .flex_shrink_0();
        let toolbar = StyleRefinement::default()
            .w_full()
            .h(surface::BAR_HEIGHT)
            .flex_shrink_0();
        // An open dialog covers the bars, so a clear one on top of it moves the
        // window.
        let drag_bar = window.has_active_dialog(cx).then(|| {
            let bar = div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .child(surface::bar().bg(transparent_black()).border_b_0());
            deferred(bar).with_priority(OVER_DIALOGS)
        });

        h_flex()
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(still::place(&self.sidebar, sidebar, window))
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .child(still::place(&self.toolbar, toolbar, window))
                    .children(version_check::notice(cx))
                    .child(
                        div()
                            .track_focus(&self.body_focus)
                            .flex_1()
                            .min_h_0()
                            .child(body),
                    ),
            )
            .children(drag_bar)
    }
}
