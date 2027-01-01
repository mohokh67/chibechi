use std::rc::Rc;

use chibechi_core::{
    ActionReport, ActionRequest, DataMode, OnShow, Process, Resource, Tile, TimeRange, Timestamp,
};
use gpui::{
    Action, AnyElement, AnyWindowHandle, App, AppContext, Context, Entity, FocusHandle,
    InteractiveElement, IntoElement, Menu, MenuItem, ParentElement, Pixels, Point, Render, Role,
    Size, StatefulInteractiveElement, StyleRefinement, Styled, Subscription, Window, WindowBounds,
    WindowOptions, deferred, div, px, size, transparent_black,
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
use crate::version_check::CheckByHand;
use crate::{
    cpu_page, disk_page, gpu_page, limited_mode, memory_page, metric_view, network_page,
    onboarding, palette, sampler, sensors_page, settings, surface, version_check, windows,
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

    /// The page as what is on show, which decides what Samples read.
    fn on_show(self) -> OnShow {
        match self {
            Page::Overview => OnShow::Overview,
            Page::Network => OnShow::Network,
            Page::Ports => OnShow::Ports,
            Page::Sensors => OnShow::Sensors,
            Page::Processes => OnShow::Processes,
            Page::Diagnosis | Page::Cpu | Page::Memory | Page::Gpu | Page::Disk => {
                OnShow::OtherPage
            }
        }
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
    /// Whether any part of the window can be seen. gpui says no for a
    /// minimized window, a hidden app (Cmd-H), a window fully behind others
    /// or on another Space, and a display that sleeps, and does not say
    /// which. It draws nothing then, so nothing here reads.
    visible: bool,
    /// Where the pointer was when the window was last drawn.
    pointer: Point<Pixels>,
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
    _visibility_changed: Subscription,
    _closed: Subscription,
}

/// What the sidebar shows.
#[derive(Clone, PartialEq)]
struct SidebarContent {
    page: Page,
    mode: DataMode,
    version_check: CheckByHand,
}

impl SidebarContent {
    fn now(page: Page, cx: &App) -> Self {
        Self {
            page,
            mode: sampler::monitor(cx).lock().data_mode(),
            version_check: version_check::by_hand(cx),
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

/// Runs `update` on the main window from a click in `window`, which is that
/// window.
pub fn update_main_window(
    window: &mut Window,
    cx: &mut App,
    update: impl FnOnce(&mut MainWindow, &mut Window, &mut Context<MainWindow>),
) {
    let main_window = window
        .root::<Root>()
        .flatten()
        .and_then(|root| root.read(cx).view().clone().downcast::<MainWindow>().ok());
    if let Some(main_window) = main_window {
        main_window.update(cx, |main_window, cx| update(main_window, window, cx));
    }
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
        let detail_changed = cx.observe(&process_detail, |this, _, cx| this.update_reads(cx));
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
                range: time.picked(),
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
            visible: window.is_visible(),
            pointer: window.mouse_position(),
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
            _visibility_changed: cx.observe_window_visibility(window, |this, visibility, _, cx| {
                this.visibility_changed(visibility.is_visible(), cx);
            }),
            // Closing the window lets go of this view.
            _closed: cx.on_release(|_, cx| sampler::set_on_show(OnShow::Closed, cx)),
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
            title: self.title(cx),
            range: self.time.picked(),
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

    /// Starts and stops the reads as the window comes into view and goes out
    /// of it.
    fn visibility_changed(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.update_reads(cx);
        if visible {
            // Catch up with the Samples taken out of view.
            self.show_newest(cx);
        }
    }

    fn sample_taken(&mut self, cx: &mut Context<Self>) {
        self.show_onboarding(cx);
        if self.visible {
            // A glide draws the whole window about 10 times. With the pointer at
            // rest over a live chart, each Sample would start one.
            metric_view::set_glide(false, cx);
            self.show_newest(cx);
        }
    }

    /// Shows the newest Sample. A page that shows a range from History stays
    /// as it is until that is read again, about once a minute. gpui draws the
    /// window for each Sample even then, because `render` reads the sampler.
    fn show_newest(&mut self, cx: &mut Context<Self>) {
        // Process Detail covers the page while it is open, so only it reads.
        if self.detail_open(cx) {
            self.read_detail(cx);
            cx.notify();
            return;
        }
        self.read_history(cx);
        if self.time.range() == TimeRange::Live || self.page.live_only() {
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
        self.update_reads(cx);
        self.read_history(cx);
        // Fill the page now, as after a Sample.
        self.show_page(cx);
        cx.notify();
    }

    /// Shows on the Processes page all the Processes of a top list by
    /// `resource`, in the order of that list. A `live` list goes on live, also
    /// when a past range is picked: the pages that are live only do not show
    /// that range, and History has no values of most of their resources to
    /// sort by. A list from History keeps its range and moment.
    pub fn show_all(
        &mut self,
        resource: Resource,
        live: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if live {
            self.time.set_range(TimeRange::Live);
        }
        self.processes_page.update(cx, |page, cx| {
            page.show_all_by(resource.column(), window, cx);
        });
        self.open_page(Page::Processes, cx);
        self.focus_page(window, cx);
    }

    fn set_range(&mut self, range: TimeRange, cx: &mut Context<Self>) {
        self.time.set_range(range);
        self.read_history(cx);
        if !self.detail_open(cx) {
            self.show_page(cx);
        }
        cx.notify();
    }

    fn pick_moment(&mut self, moment: Timestamp, cx: &mut Context<Self>) {
        self.time.pick(moment);
        self.read_history(cx);
        cx.notify();
    }

    /// Reads what the picked range and moment need from History, if anything,
    /// in the background and with the Monitor free. The page shows it when the
    /// read ends, unless the user picked something else by then. A page that
    /// shows only live data waits for the next one that does not.
    fn read_history(&mut self, cx: &mut Context<Self>) {
        if self.page.live_only() {
            return;
        }
        let executor = cx.background_executor().clone();
        let Some(question) = self.time.question(executor.now()) else {
            return;
        };
        let monitor = sampler::monitor(cx);
        let answer = executor.spawn(async move { question.read(&monitor) });
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.time.show(answer);
                if !this.detail_open(cx) {
                    this.show_page(cx);
                }
                cx.notify();
            })
            .ok();
        });
        self.time.wait_for(question, task);
    }

    /// Fills the page on show, for the pages that keep their own copy of
    /// what they show.
    fn show_page(&mut self, cx: &mut Context<Self>) {
        match self.page {
            Page::Overview => {
                self.overview = Overview::read(&sampler::monitor(cx).lock(), &self.time);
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

    /// Has Samples read what is on show now and no more, because these reads
    /// cost CPU time. Runs after each change of the page, of the window's
    /// visibility and of Process Detail, so picking its network part starts
    /// the reads at once and leaving it stops them.
    fn update_reads(&self, cx: &mut Context<Self>) {
        let detail = self.process_detail.read(cx);
        let on_show = if !self.visible {
            OnShow::OutOfView
        } else if let Some(process) = detail.process() {
            OnShow::ProcessDetail {
                network: detail.shows_network(),
                protected: process.is_protected(),
            }
        } else {
            self.page.on_show()
        };
        sampler::set_on_show(on_show, cx);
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
            let saved = self.time.saved_processes();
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

    /// The name of what is on show under the toolbar.
    fn title(&self, cx: &App) -> &'static str {
        if self.detail_open(cx) {
            "Process Detail"
        } else {
            self.page.name()
        }
    }

    /// Opens Process Detail of `process` in place of the page, which stops
    /// reading until it shows again.
    pub fn open_detail(&mut self, process: Process, cx: &mut Context<Self>) {
        self.process_detail
            .update(cx, |page, cx| page.open(process, cx));
        self.update_reads(cx);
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

/// The sidebar: the pages, whether ChiBeChi has full data, and its version.
fn sidebar(content: &SidebarContent, open: &OpenPage, cx: &App) -> AnyElement {
    let menu = SidebarMenu::new().children(Page::ALL.map(|page| {
        let open = open.clone();
        SidebarMenuItem::new(page.name())
            .icon(page.icon())
            .active(page == content.page)
            .on_click(move |_, window, cx| open(page, window, cx))
    }));
    let sidebar = Sidebar::new("sidebar").w(SIDEBAR_WIDTH).child(menu).footer(
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap_2()
            .child(limited_mode::indicator(content.mode, cx))
            .child(version_check::sidebar_part(&content.version_check)),
    );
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
        let pointer = window.mouse_position();
        if pointer != self.pointer {
            self.pointer = pointer;
            metric_view::set_glide(true, cx);
        }
        let interval = settings::get(cx).update_rate.interval();
        let body = if self.detail_open(cx) {
            self.process_detail.clone().into_any_element()
        } else {
            match self.page {
                Page::Overview => overview_page::render(
                    &self.overview,
                    &sampler::monitor(cx).lock(),
                    &self.time,
                    &self.open_page,
                    cx,
                )
                .into_any_element(),
                Page::Diagnosis => self.diagnosis_page.clone().into_any_element(),
                Page::Cpu => cpu_page::render(&sampler::monitor(cx).lock(), &self.time, cx)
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
                            // Named, or a screen reader that finds the focus
                            // here says nothing of the page.
                            .id("page")
                            .role(Role::Group)
                            .aria_label(self.title(cx))
                            .track_focus(&self.body_focus)
                            .flex_1()
                            .min_h_0()
                            .child(body),
                    ),
            )
            .children(drag_bar)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use chibechi_core::{
        CLOSED_INTERVAL, ProcessSort, SortOrder, Unavailable, UpdateRate, read_sample_file,
    };
    use gpui::{
        Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext,
        WindowHandle, WindowVisibility, point,
    };

    use super::*;
    use crate::sampler::HistoryFolder;
    use crate::top_list::show_all_selector;
    use crate::version_check::FakeGitHub;

    /// Starts what the main window needs. It samples this Mac, as the app
    /// does, and saves nothing and asks nobody.
    fn start(cx: &mut TestAppContext) {
        start_with(sampler::init_unsaved, cx);
    }

    /// The same, with what starts the sampler.
    fn start_with(start_sampler: impl FnOnce(&mut App), cx: &mut TestAppContext) {
        start_asking(FakeGitHub::new(), start_sampler, cx);
    }

    /// The same, with what answers the version check.
    fn start_asking(
        github: Rc<FakeGitHub>,
        start_sampler: impl FnOnce(&mut App),
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_component::init(cx);
            settings::init_unsaved(cx);
            settings::update(cx, |settings| {
                settings.check_for_new_versions = false;
                settings.onboarding_seen = true;
            });
            version_check::init_fake(github, cx);
            start_sampler(cx);
        });
    }

    /// Opens the main window on `page`, or shows it there.
    fn show(page: Page, cx: &mut TestAppContext) -> WindowHandle<Root> {
        cx.update(|cx| show_page(page, cx));
        cx.run_until_parked();
        cx.update(|cx| windows::find::<MainWindow>(cx).unwrap().0)
    }

    fn close(window: WindowHandle<Root>, cx: &mut TestAppContext) {
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
    }

    fn on_show(cx: &mut TestAppContext) -> OnShow {
        cx.update(|cx| sampler::on_show(cx))
    }

    /// Why the newest Sample has no Ports, or `None` when it has them.
    fn ports_missing(cx: &mut TestAppContext) -> Option<Unavailable> {
        cx.update(|cx| sampler::monitor(cx).lock().ports().err())
    }

    /// Has the sampler take its next Sample.
    fn next_sample(cx: &mut TestAppContext) {
        cx.executor()
            .advance_clock(UpdateRate::default().interval());
        cx.run_until_parked();
    }

    /// Counts the Samples that the sampler takes from now on.
    struct SampleCount {
        taken: usize,
        _sample_taken: Subscription,
    }

    fn count_samples(cx: &mut TestAppContext) -> Entity<SampleCount> {
        cx.update(|cx| {
            cx.new(|cx| SampleCount {
                taken: 0,
                _sample_taken: sampler::observe(cx, |count: &mut SampleCount, _| count.taken += 1),
            })
        })
    }

    /// How many Samples came since the last call.
    fn new_samples(count: &Entity<SampleCount>, cx: &mut TestAppContext) -> usize {
        cx.run_until_parked();
        count.update(cx, |count, _| std::mem::take(&mut count.taken))
    }

    /// How many Samples come in each of the next `seconds` seconds.
    fn samples_each_second(
        seconds: usize,
        count: &Entity<SampleCount>,
        cx: &mut TestAppContext,
    ) -> Vec<usize> {
        (0..seconds)
            .map(|_| {
                next_sample(cx);
                new_samples(count, cx)
            })
            .collect()
    }

    #[gpui::test]
    fn samples_come_every_5_seconds_while_the_window_is_closed_and_at_once_when_it_opens(
        cx: &mut TestAppContext,
    ) {
        assert_eq!(CLOSED_INTERVAL, 5 * UpdateRate::default().interval());
        // As after a start with no window.
        start(cx);
        let count = count_samples(cx);
        assert_eq!(new_samples(&count, cx), 1);
        assert_eq!(samples_each_second(7, &count, cx), [0, 0, 0, 0, 1, 0, 0]);

        let window = show(Page::Overview, cx);
        assert_eq!(new_samples(&count, cx), 1, "at once");
        assert_eq!(samples_each_second(3, &count, cx), [1, 1, 1]);
        // Another page of the open window is no reason for a Sample.
        show(Page::Cpu, cx);
        assert_eq!(new_samples(&count, cx), 0);

        // Open but out of view, it keeps the update rate, and no Sample comes
        // at once when it is in view again.
        cx.simulate_window_visibility_change(window.into(), WindowVisibility::Hidden);
        assert_eq!(on_show(cx), OnShow::OutOfView);
        assert_eq!(samples_each_second(3, &count, cx), [1, 1, 1]);
        cx.simulate_window_visibility_change(window.into(), WindowVisibility::Visible);
        assert_eq!(new_samples(&count, cx), 0);

        // The Sample that was due when the window closed still comes.
        close(window, cx);
        assert_eq!(
            samples_each_second(11, &count, cx),
            [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
        );
    }

    /// What the window shows of a past range: the range, and the minute of
    /// the moment whose Processes it shows, or why it shows none.
    fn past(this: &MainWindow) -> (TimeRange, String) {
        let minute = match this.time.saved_processes() {
            Ok((minute, _)) => minute,
            Err(why) => why,
        };
        (this.time.range(), minute)
    }

    #[gpui::test]
    fn a_read_of_history_that_ends_after_another_pick_never_shows(cx: &mut TestAppContext) {
        let folder = HistoryFolder::new("late-read");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let samples: Vec<String> = [2, 1]
            .map(|hours| now - Duration::from_secs(hours * 60 * 60))
            .map(|time| format!("{{\"timestamp\":{}}}", time.as_millis()))
            .into();
        let samples = read_sample_file(samples.join("\n").as_bytes()).unwrap();
        let moments = [0, 1].map(|index| samples[index].timestamp);
        let mut history = folder.open();
        for sample in &samples {
            history.record(sample, || None).unwrap();
        }
        start_with(|cx| sampler::init_with_history(history, cx), cx);
        show(Page::Cpu, cx);
        let (_, window) = cx.update(|cx| windows::find::<MainWindow>(cx).unwrap());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _observed = cx.update(|cx| {
            let seen = seen.clone();
            cx.observe(&window, move |window, cx| {
                seen.borrow_mut().push(past(window.read(cx)));
            })
        });

        type Pick = fn(&mut MainWindow, [Timestamp; 2], &mut Context<MainWindow>);
        // What is on show first, the pick whose read comes late, and the pick
        // after it.
        let cases: [(Pick, Pick, Pick); 5] = [
            (
                |this, _, cx| this.set_range(TimeRange::Live, cx),
                |this, _, cx| this.set_range(TimeRange::TwentyFourHours, cx),
                |this, _, cx| this.set_range(TimeRange::ThirtyDays, cx),
            ),
            (
                |this, _, cx| this.set_range(TimeRange::Live, cx),
                |this, _, cx| this.set_range(TimeRange::TwentyFourHours, cx),
                |this, _, cx| this.set_range(TimeRange::Live, cx),
            ),
            (
                |this, _, cx| this.set_range(TimeRange::OneHour, cx),
                |this, _, cx| this.set_range(TimeRange::TwentyFourHours, cx),
                |this, _, cx| this.set_range(TimeRange::OneHour, cx),
            ),
            (
                |this, _, cx| this.set_range(TimeRange::TwentyFourHours, cx),
                |this, moments, cx| this.pick_moment(moments[0], cx),
                |this, moments, cx| this.pick_moment(moments[1], cx),
            ),
            (
                |this, _, cx| this.set_range(TimeRange::TwentyFourHours, cx),
                |this, moments, cx| this.pick_moment(moments[0], cx),
                |this, _, cx| this.set_range(TimeRange::ThirtyDays, cx),
            ),
        ];
        for (case, (first, late, then)) in cases.into_iter().enumerate() {
            let pick = |pick: Pick, cx: &mut TestAppContext| {
                window.update(cx, |this, cx| pick(this, moments, cx));
            };
            let on_show = |cx: &mut TestAppContext| window.update(cx, |this, _| past(this));
            // What the last pick shows with no other pick before it.
            pick(first, cx);
            cx.run_until_parked();
            pick(then, cx);
            cx.run_until_parked();
            let expected = on_show(cx);

            // How far the late read gets before the next pick.
            for steps in 0..8 {
                pick(|this, _, cx| this.set_range(TimeRange::Live, cx), cx);
                pick(first, cx);
                cx.run_until_parked();
                let before = on_show(cx);
                pick(late, cx);
                assert_eq!(on_show(cx), before, "case {case}: before the read ends");
                for _ in 0..steps {
                    cx.executor().tick();
                }
                pick(then, cx);
                let at_pick = on_show(cx);
                seen.borrow_mut().clear();
                cx.run_until_parked();

                assert_eq!(on_show(cx), expected, "case {case}, {steps} steps");
                for shown in seen.borrow().iter() {
                    assert!(
                        [&at_pick, &expected].contains(&shown),
                        "case {case}, {steps} steps: {shown:?}"
                    );
                }
            }
        }
    }

    #[gpui::test]
    fn a_range_that_is_read_shows_on_every_page_that_has_past_ranges(cx: &mut TestAppContext) {
        let folder = HistoryFolder::new("read-on-pages");
        let history = folder.open();
        start_with(|cx| sampler::init_with_history(history, cx), cx);
        show(Page::Overview, cx);
        let (_, window) = cx.update(|cx| windows::find::<MainWindow>(cx).unwrap());
        let range = TimeRange::TwentyFourHours;

        // The user goes to another page before the read ends.
        window.update(cx, |this, cx| {
            this.set_range(range, cx);
            this.open_page(Page::Ports, cx);
        });
        for page in [Page::Overview, Page::Cpu, Page::Processes] {
            show(page, cx);
            window.update(cx, |this, _| assert_eq!(this.time.range(), range));
        }
        // Until then the toolbar alone shows the pick.
        window.update(cx, |this, cx| {
            this.set_range(TimeRange::OneHour, cx);
            assert_eq!(
                (this.time.picked(), this.time.range()),
                (TimeRange::OneHour, range)
            );
        });
    }

    /// Where the "Show all" link of the top list by `resource` is, in a window
    /// high enough for every list of a page. `None` when the page has none.
    fn show_all_link(
        resource: Resource,
        window: WindowHandle<Root>,
        cx: &mut TestAppContext,
    ) -> Option<Point<Pixels>> {
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(size(px(1280.), px(4000.)));
        cx.run_until_parked();
        let link = cx.debug_bounds(show_all_selector(resource).leak())?;
        Some(link.center())
    }

    fn click_show_all(resource: Resource, window: WindowHandle<Root>, cx: &mut TestAppContext) {
        let link = show_all_link(resource, window, cx).unwrap();
        VisualTestContext::from_window(window.into(), cx)
            .simulate_click(link, Modifiers::default());
        cx.run_until_parked();
    }

    /// The page on show, the column the Processes page sorts by, and whether
    /// its table has the focus.
    fn shown(window: WindowHandle<Root>, cx: &mut TestAppContext) -> (Page, ProcessSort, bool) {
        window
            .update(cx, |root, window, cx| {
                let main_window = root.view().clone().downcast::<MainWindow>().unwrap();
                let this = main_window.read(cx);
                let processes = this.processes_page.read(cx);
                let focus = processes.table_focus(cx).unwrap();
                (this.page, processes.sort(cx), focus.is_focused(window))
            })
            .unwrap()
    }

    fn largest_first(resource: Resource) -> ProcessSort {
        ProcessSort {
            column: resource.column(),
            order: SortOrder::Descending,
        }
    }

    #[gpui::test]
    fn show_all_opens_the_processes_page_from_every_top_list(cx: &mut TestAppContext) {
        start(cx);
        for (page, resource) in [
            (Page::Overview, Resource::Cpu),
            (Page::Memory, Resource::Memory),
            (Page::Cpu, Resource::Cpu),
            (Page::Gpu, Resource::Gpu),
            (Page::Disk, Resource::DiskRead),
            (Page::Disk, Resource::DiskWrite),
            (Page::Network, Resource::Download),
            (Page::Network, Resource::Upload),
        ] {
            let window = show(page, cx);
            click_show_all(resource, window, cx);
            assert_eq!(
                shown(window, cx),
                (Page::Processes, largest_first(resource), true),
                "{resource:?} from {page:?}"
            );
            // It has the reads of the page, such as those of network use.
            assert_eq!(on_show(cx), OnShow::Processes);
        }
    }

    fn press_return(cx: &mut VisualTestContext) {
        let keystroke = Keystroke::parse("enter").unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn return_on_show_all_opens_the_processes_page(cx: &mut TestAppContext) {
        start(cx);
        let window = show(Page::Gpu, cx);
        {
            let cx = &mut VisualTestContext::from_window(window.into(), cx);
            // The link is the last Tab stop of this page.
            cx.update(|window, cx| {
                window.blur(cx);
                window.focus_prev(cx);
            });
            press_return(cx);
        }
        assert_eq!(
            shown(window, cx),
            (Page::Processes, largest_first(Resource::Gpu), true)
        );
    }

    #[gpui::test]
    fn show_all_keeps_a_picked_moment_and_a_live_list_stays_live(cx: &mut TestAppContext) {
        let folder = HistoryFolder::new("show-all");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        // By PID, "large" is first; by CPU use, "busy" is.
        let samples: Vec<String> = [2, 1]
            .map(|hours| now - Duration::from_secs(hours * 60 * 60))
            .map(|time| {
                format!(
                    r#"{{"timestamp":{},"processes":{{"available":[
                    {{"pid":1,"name":"large","user":"alice","cpu_percent":{{"available":1.0}},
                      "memory_bytes":{{"available":9000.0}}}},
                    {{"pid":2,"name":"busy","user":"alice","cpu_percent":{{"available":90.0}},
                      "memory_bytes":{{"available":1000.0}}}}]}}}}"#,
                    time.as_millis()
                )
                .replace('\n', "")
            })
            .into();
        let samples = read_sample_file(samples.join("\n").as_bytes()).unwrap();
        let moment = samples[0].timestamp;
        let mut history = folder.open();
        for sample in &samples {
            history.record(sample, || None).unwrap();
        }
        start_with(|cx| sampler::init_with_history(history, cx), cx);
        let range = TimeRange::TwentyFourHours;
        let window = show(Page::Overview, cx);
        let (_, main_window) = cx.update(|cx| windows::find::<MainWindow>(cx).unwrap());

        // With no moment picked there is no list, so there is nothing to show
        // all of.
        main_window.update(cx, |this, cx| this.set_range(range, cx));
        cx.run_until_parked();
        assert_eq!(show_all_link(Resource::Cpu, window, cx), None);

        main_window.update(cx, |this, cx| this.pick_moment(moment, cx));
        cx.run_until_parked();
        for page in [Page::Overview, Page::Cpu] {
            show(page, cx);
            click_show_all(Resource::Cpu, window, cx);
            assert_eq!(
                shown(window, cx),
                (Page::Processes, largest_first(Resource::Cpu), true)
            );
            main_window.update(cx, |this, cx| {
                assert_eq!(this.time.picked(), range);
                assert_eq!(past(this), (range, time_range::moment_text(moment)));
                let names = this.processes_page.read(cx).names(cx);
                assert_eq!(names, ["busy", "large"]);
            });
        }

        // The lists of these pages show what happens now, whatever is picked.
        for (page, resource) in [(Page::Memory, Resource::Memory), (Page::Gpu, Resource::Gpu)] {
            show(page, cx);
            main_window.update(cx, |this, cx| {
                this.set_range(range, cx);
                this.pick_moment(moment, cx);
            });
            click_show_all(resource, window, cx);
            assert_eq!(
                shown(window, cx),
                (Page::Processes, largest_first(resource), true)
            );
            main_window.update(cx, |this, cx| {
                assert_eq!(this.time.picked(), TimeRange::Live);
                assert_eq!(this.time.range(), TimeRange::Live);
                let names = this.processes_page.read(cx).names(cx);
                assert!(names.len() > 2, "{names:?}");
            });
        }
    }

    #[gpui::test]
    fn a_window_that_opens_during_a_sample_takes_no_second_one(cx: &mut TestAppContext) {
        // As at a start with a window, which opens before the first Sample.
        start(cx);
        let count = count_samples(cx);
        show(Page::Overview, cx);
        assert_eq!(new_samples(&count, cx), 1);
        assert_eq!(samples_each_second(2, &count, cx), [1, 1]);
    }

    #[gpui::test]
    fn the_settings_window_alone_leaves_the_slower_rate(cx: &mut TestAppContext) {
        start(cx);
        let count = count_samples(cx);
        cx.update(crate::settings_window::open);
        assert_eq!(new_samples(&count, cx), 1);
        assert_eq!(samples_each_second(5, &count, cx), [0, 0, 0, 0, 1]);

        // Another update rate there gives a Sample at once, as with the main
        // window open, and then the slower rate goes on.
        cx.update(|cx| {
            settings::update(cx, |settings| settings.update_rate = UpdateRate::TwoSeconds);
        });
        assert_eq!(new_samples(&count, cx), 1);
        assert_eq!(samples_each_second(5, &count, cx), [0, 0, 0, 0, 1]);
    }

    #[gpui::test]
    fn closing_the_window_stops_the_reads_of_its_page_and_opening_it_starts_them(
        cx: &mut TestAppContext,
    ) {
        start(cx);
        assert_eq!(on_show(cx), OnShow::Closed);
        let window = show(Page::Ports, cx);
        assert_eq!(on_show(cx), OnShow::Ports);
        next_sample(cx);
        assert_eq!(ports_missing(cx), None);

        close(window, cx);
        assert_eq!(on_show(cx), OnShow::Closed);
        next_sample(cx);
        assert_eq!(ports_missing(cx), Some(Unavailable::NeedsEarlierSample));

        // The Sample that comes at once when the window opens has them.
        let window = show(Page::Ports, cx);
        assert_eq!(on_show(cx), OnShow::Ports);
        assert_eq!(ports_missing(cx), None);

        // Closed and opened again between two Samples.
        close(window, cx);
        show(Page::Processes, cx);
        assert_eq!(on_show(cx), OnShow::Processes);
    }

    #[gpui::test]
    fn a_window_out_of_view_reads_nothing_until_it_is_in_view_again(cx: &mut TestAppContext) {
        start(cx);
        let window = show(Page::Processes, cx);
        next_sample(cx);
        let own = cx.update(|cx| {
            let monitor = sampler::monitor(cx);
            let monitor = monitor.lock();
            let processes = monitor.processes().unwrap();
            let own = processes.iter().find(|p| p.pid == std::process::id());
            own.unwrap().clone()
        });
        let detail = OnShow::ProcessDetail {
            network: false,
            protected: false,
        };

        for (open_detail, expected) in [(false, OnShow::Processes), (true, detail)] {
            if open_detail {
                let (_, main_window) = cx.update(|cx| windows::find::<MainWindow>(cx).unwrap());
                main_window.update(cx, |this, cx| this.open_detail(own.clone(), cx));
            }
            assert_eq!(on_show(cx), expected);

            cx.simulate_window_visibility_change(window.into(), WindowVisibility::Hidden);
            assert_eq!(on_show(cx), OnShow::OutOfView);
            next_sample(cx);
            assert_eq!(on_show(cx), OnShow::OutOfView);

            cx.simulate_window_visibility_change(window.into(), WindowVisibility::Visible);
            assert_eq!(on_show(cx), expected);
        }

        // A page picked out of view, such as from the menu, waits as well.
        cx.simulate_window_visibility_change(window.into(), WindowVisibility::Hidden);
        show(Page::Network, cx);
        assert_eq!(on_show(cx), OnShow::OutOfView);
        cx.simulate_window_visibility_change(window.into(), WindowVisibility::Visible);
        assert_eq!(on_show(cx), OnShow::Network);
    }

    /// The value of `property` of the element `id` in what a screen reader
    /// gets of the window, or `None` when it gets no such element.
    fn heard(id: &str, property: &str, cx: &mut VisualTestContext) -> Option<String> {
        cx.run_until_parked();
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        let element = format!(r#""element_id": "Name(\"{id}\")""#);
        let property = format!(r#""{property}": ""#);
        let (_, node) = tree.split_once(&element)?;
        let (_, value) = node.split_once(&property)?;
        Some(value.split_once('"')?.0.to_owned())
    }

    #[gpui::test]
    fn a_screen_reader_gets_the_name_of_each_page_that_opens(cx: &mut TestAppContext) {
        start(cx);
        let window = show(Page::Overview, cx);
        let (_, main_window) = cx.update(|cx| windows::find::<MainWindow>(cx).unwrap());
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_accessibility_activation();
        assert_eq!(heard("page-title", "value", cx).unwrap(), "Overview");

        for page in Page::ALL {
            // As a click on the sidebar does, which moves no focus here.
            main_window.update(cx, |this, cx| this.open_page(page, cx));
            assert_eq!(heard("page-title", "value", cx).unwrap(), page.name());
            assert_eq!(heard("page-title", "role", cx).unwrap(), "Status");
        }

        for page in Page::ALL {
            // As its shortcut does, which puts the focus in the page.
            show(page, cx);
            assert_eq!(heard("page-title", "value", cx).unwrap(), page.name());
            assert_eq!(heard("page", "label", cx).unwrap(), page.name());
        }
    }

    /// Lets the window draw until nothing in it asks for one more frame, and
    /// gives how many frames that took.
    fn more_frames(cx: &mut VisualTestContext) -> usize {
        let mut frames = 0;
        while cx.update(|window, cx| window.simulate_next_frame(cx)) > 0 {
            frames += 1;
            assert!(frames < 1000, "the window never stops drawing");
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.run_until_parked();
        }
        frames
    }

    #[gpui::test]
    fn a_sample_draws_the_window_once_with_the_pointer_at_rest_over_a_chart(
        cx: &mut TestAppContext,
    ) {
        start(cx);
        let window = show(Page::Cpu, cx);
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(FIRST_SIZE);
        for _ in 0..10 {
            next_sample(cx);
        }
        // The line of these few Samples ends left of the first place, so the
        // newest value is the one nearest to it, and each Sample moves its mark.
        let chart = |x: f32| point(px(x), px(290.));
        cx.simulate_mouse_move(chart(740.), None, Modifiers::default());
        assert!(more_frames(cx) > 0, "the pointer is not over a chart");

        for _ in 0..5 {
            next_sample(cx);
            assert_eq!(more_frames(cx), 0);
        }

        // It still glides after the pointer.
        cx.simulate_mouse_move(chart(400.), None, Modifiers::default());
        assert!(more_frames(cx) > 1);
    }

    const CHECK_LINK: &str = "check-for-updates";
    const RELEASE_LINK: &str = "release-page";

    fn wait_for_github(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(FakeGitHub::DELAY);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_click_on_check_for_updates_shows_the_answer_and_opens_nothing_by_itself(
        cx: &mut TestAppContext,
    ) {
        let github = FakeGitHub::new();
        github.release("v99.0.0");
        start_asking(github.clone(), sampler::init_unsaved, cx);
        let window = show(Page::Overview, cx);
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        assert_eq!(cx.debug_bounds(RELEASE_LINK), None);

        let link = cx.debug_bounds(CHECK_LINK).unwrap().center();
        for _ in 0..2 {
            cx.simulate_click(link, Modifiers::default());
            cx.run_until_parked();
        }
        assert_eq!(cx.debug_bounds(RELEASE_LINK), None);
        wait_for_github(cx);

        let release = cx.debug_bounds(RELEASE_LINK).unwrap().center();
        assert_eq!(github.asked.get(), 1);
        assert_eq!(cx.opened_url(), None);
        cx.simulate_click(release, Modifiers::default());
        assert_eq!(
            cx.opened_url().unwrap(),
            "https://github.com/mohokh67/chibechi/releases/tag/v99.0.0"
        );
        assert_eq!(github.asked.get(), 1);
    }

    #[gpui::test]
    fn tab_reaches_both_version_links_and_return_uses_them(cx: &mut TestAppContext) {
        let github = FakeGitHub::new();
        github.release("v99.0.0");
        start_asking(github.clone(), sampler::init_unsaved, cx);
        let window = show(Page::Overview, cx);
        let cx = &mut VisualTestContext::from_window(window.into(), cx);

        // The pages are the first stop, and Install Helper the second in
        // Limited Mode.
        cx.update(|window, cx| {
            window.blur(cx);
            window.focus_next(cx);
        });
        for _ in 0..2 {
            cx.update(|window, cx| window.focus_next(cx));
            press_return(cx);
            if github.asked.get() > 0 {
                break;
            }
        }
        assert_eq!(github.asked.get(), 1);
        // While the check runs, Return sends nothing more.
        press_return(cx);
        wait_for_github(cx);
        assert_eq!(github.asked.get(), 1);

        // The link kept the focus, and the new one is the stop before it.
        cx.update(|window, cx| window.focus_prev(cx));
        press_return(cx);
        assert_eq!(
            cx.opened_url().unwrap(),
            "https://github.com/mohokh67/chibechi/releases/tag/v99.0.0"
        );
    }

    #[gpui::test]
    fn every_answer_fits_the_sidebar_of_the_smallest_window(cx: &mut TestAppContext) {
        let github = FakeGitHub::new();
        start_asking(github.clone(), sampler::init_unsaved, cx);
        let window = show(Page::Overview, cx);
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(SMALLEST_WINDOW);
        cx.run_until_parked();
        let link = cx.debug_bounds(CHECK_LINK).unwrap();
        assert!(link.bottom() < SMALLEST_WINDOW.height);

        for tag in ["v99.0.0", env!("CARGO_PKG_VERSION"), "not-a-version"] {
            github.release(tag);
            cx.simulate_click(link.center(), Modifiers::default());
            wait_for_github(cx);

            let answer = cx.debug_bounds("check-answer").unwrap();
            assert!(answer.right() < SIDEBAR_WIDTH, "{tag}: {answer:?}");
            assert!(answer.top() > px(0.), "{tag}: {answer:?}");
            // It stays under the pointer.
            assert_eq!(cx.debug_bounds(CHECK_LINK).unwrap(), link, "{tag}");
        }
    }
}
