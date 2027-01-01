//! The Ports page: the Listening Ports and Connections of the user's own
//! Processes, and through the Helper those of Protected Processes, who can
//! reach each Listening Port, and Process Actions on the owner of the
//! selected row. A search for a port number shows its owner at once. A port
//! launchd holds for a service names the service and points to where System
//! Settings turns it off. "Hide System Processes" is on by default here,
//! and a chip counts the ports it hides. Return or a double-click on a row
//! opens the Process Detail of its owner.

use std::time::{Duration, SystemTime};

use chibechi_core::{
    ActionReport, CONNECTION_BYTES_IN, CONNECTION_BYTES_OUT, Connection, DataMode, Exposure,
    HiddenPorts, LaunchdNextStep, ListeningPort, Metric, Owner, Ports, Protocol, Subject,
    Timestamp, Unavailable, Value,
};
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Selectable, Sizable,
    button::{Button, ButtonGroup},
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    table::{Column, DataTable, TableDelegate, TableEvent, TableState},
    tag::Tag,
    v_flex,
};

use crate::app_icon;
use crate::keyboard;
use crate::limited_mode;
use crate::metric_view::plain_words_tooltip;
use crate::palette::open_to_network_row;
use crate::process_actions::{self, RunAction};
use crate::process_detail_page;
use crate::row_notes::{self, RowNotes};
use crate::settings;

/// What macOS hides from ChiBeChi without the Helper.
pub(crate) const LIMITED_MODE: &str = "Limited Mode: macOS shows ChiBeChi only the ports of your own \
    Processes. The ports of Protected Processes need the Helper.";

/// What the Helper hides from a user who is not an admin.
pub(crate) const NEEDS_ADMIN: &str = "Only an admin account can see the ports of Protected \
    Processes. ChiBeChi shows you the ports of your own Processes.";

/// What is missing when the Helper is in use and gave no socket list.
pub(crate) const NO_LIST: &str = "The Helper did not give ChiBeChi the ports of Protected \
    Processes. ChiBeChi shows you the ports of your own Processes.";

/// What a socket list the Helper cut short may leave out.
pub(crate) const CUT_SHORT: &str = "The Helper's socket list was too long to send in full, so some \
    ports of Protected Processes may be missing.";

/// The link after the note on missing ports.
const INSTALL_LINK: &str = "ports-install-helper";

/// The Ports page. It keeps its view, search and selection while the user is
/// on other pages.
pub struct PortsPage {
    search: Entity<InputState>,
    table: Entity<TableState<PortsTable>>,
    /// Whether the Helper is in use now, which decides what the note on
    /// missing ports says and whether it links to the install step.
    mode: DataMode,
    /// The newest Process Action the user ran, and its result.
    last_action: Option<ActionReport>,
    _search_changed: Subscription,
    _table_changed: Subscription,
    _row_double_clicked: Subscription,
    _settings_changed: Subscription,
}

impl EventEmitter<RunAction> for PortsPage {}

impl PortsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search by port number, App or Process")
        });
        let rows = PortsTable {
            hide_system_processes: settings::get(cx).ports_page_hides_system_processes,
            ..PortsTable::default()
        };
        let table = cx.new(|cx| {
            TableState::new(rows, window, cx)
                .col_movable(false)
                .col_selectable(false)
        });
        // Each key typed filters the rows at once.
        let search_changed = cx.subscribe(&search, |this, search, event, cx| {
            if let InputEvent::Change = event {
                let text = search.read(cx).value().to_string();
                this.table.update(cx, |table, cx| {
                    update_rows(table, cx, |rows| rows.search = text);
                });
            }
        });
        // The action bar follows the selected row.
        let table_changed = cx.observe(&table, |_, _, cx| cx.notify());
        // Return on a row sends the same event (`keyboard::table`).
        let row_double_clicked = cx.subscribe_in(&table, window, |_, table, event, window, cx| {
            if let TableEvent::DoubleClickedRow(row) = event {
                let owner = table
                    .read(cx)
                    .delegate()
                    .rows
                    .get(*row)
                    .and_then(|row| row.owner().process.clone());
                if let Some(process) = owner {
                    process_detail_page::open(&process, window, cx);
                }
            }
        });
        let settings_changed = settings::observe(cx, |this, cx| {
            let hide = settings::get(cx).ports_page_hides_system_processes;
            this.table.update(cx, |table, cx| {
                update_rows(table, cx, |rows| rows.hide_system_processes = hide);
            });
        });
        Self {
            search,
            table,
            // What `Monitor::data_mode` says before any Sample.
            mode: DataMode::LimitedMode,
            last_action: None,
            _search_changed: search_changed,
            _table_changed: table_changed,
            _row_double_clicked: row_double_clicked,
            _settings_changed: settings_changed,
        }
    }

    fn set_view(&mut self, view: PortsView, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            update_rows(table, cx, |rows| rows.view = view);
        });
    }

    /// Puts the focus in the search field, with its text selected.
    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        keyboard::focus_search(&self.search, window, cx);
    }

    /// The focus of the table, while the page shows it.
    pub fn table_focus(&self, cx: &App) -> Option<FocusHandle> {
        let table = self.table.read(cx);
        table.delegate().ports.as_ref().ok()?;
        Some(table.focus_handle(cx))
    }

    /// Shows the Ports of the newest Sample, or why they are unavailable, and
    /// the `mode` ChiBeChi runs in.
    pub fn show(
        &mut self,
        ports: Result<Ports, Unavailable>,
        mode: DataMode,
        cx: &mut Context<Self>,
    ) {
        self.mode = mode;
        self.table.update(cx, |table, cx| {
            update_rows(table, cx, |rows| rows.ports = ports);
        });
    }

    /// Shows the result of the newest Process Action.
    pub fn show_last_action(&mut self, report: Option<&ActionReport>, cx: &mut Context<Self>) {
        if self.last_action.as_ref() != report {
            self.last_action = report.cloned();
            cx.notify();
        }
    }
}

impl Render for PortsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let table = self.table.read(cx);
        let rows = table.delegate();
        let selected = table.selected_row().and_then(|row| rows.rows.get(row));
        // A port launchd holds for a service closes in System Settings; any
        // other port by a Process Action on the Process that holds it.
        let next_step = selected
            .and_then(Row::listening_port)
            .and_then(ListeningPort::launchd_next_step);
        let action_bar = match next_step {
            Some(step) => next_step_bar(step, cx),
            None => {
                let owner = selected
                    .and_then(|row| row.owner().process.clone())
                    .map(Subject::Process);
                process_actions::action_bar(owner.as_ref(), &cx.weak_entity(), cx)
                    .into_any_element()
            }
        };
        let views = ButtonGroup::new("ports-view")
            .small()
            .children(PortsView::ALL.map(|view| {
                Button::new(view.name())
                    .label(view.name())
                    .tooltip(view.summary())
                    .selected(view == rows.view)
            }))
            .on_click(cx.listener(|page, clicked: &Vec<usize>, _, cx| {
                if let Some(&view) = clicked.first().and_then(|&ix| PortsView::ALL.get(ix)) {
                    page.set_view(view, cx);
                }
            }));
        let (count, body) = match &rows.ports {
            Ok(_) => {
                let name = rows.view.name();
                let count = if rows.search.trim().is_empty() && !rows.hide_system_processes {
                    format!("{} {name}", rows.total)
                } else {
                    format!("{} of {} {name}", rows.rows.len(), rows.total)
                };
                let table = keyboard::table(&self.table).child(
                    DataTable::new(&self.table)
                        .stripe(true)
                        .small()
                        .accessibility_label(name),
                );
                let notes = selected.map(|row| row.notes(rows.view.columns()));
                (
                    count,
                    row_notes::below(table, notes, false, cx).into_any_element(),
                )
            }
            Err(Unavailable::NeedsEarlierSample) => (
                String::new(),
                div().child("Reading the socket list.").into_any_element(),
            ),
            Err(reason) => (String::new(), div().child(reason.text()).into_any_element()),
        };

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_4()
                    .gap_y_2()
                    .child(
                        Input::new(&self.search)
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true)
                            .w(px(320.)),
                    )
                    .child(views)
                    .child(
                        Switch::new("ports-hide-system-processes")
                            .small()
                            .label("Hide System Processes")
                            .tooltip(
                                "Hides the ports of Processes that run programs shipped with \
                                 macOS, so the ports of your own Apps stand out.",
                            )
                            .checked(rows.hide_system_processes)
                            .on_change(|on, _, cx| {
                                settings::update(cx, |settings| {
                                    settings.ports_page_hides_system_processes = *on;
                                });
                            }),
                    )
                    .children(hidden_chip(rows.hidden))
                    .child(div().text_color(cx.theme().muted_foreground).child(count)),
            )
            .children(missing_ports_note(&rows.ports, self.mode).map(|note| {
                h_flex()
                    .gap_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .debug_selector(|| note.to_string())
                            .min_w_0()
                            .child(note),
                    )
                    .when(links_to_install(&rows.ports, self.mode), |note| {
                        note.child(
                            limited_mode::install_link(INSTALL_LINK, "Install Helper")
                                .small()
                                .debug_selector(|| INSTALL_LINK.into()),
                        )
                    })
            }))
            .child(action_bar)
            .children(
                self.last_action
                    .as_ref()
                    .map(|report| process_actions::result_line(report, cx)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// What the lists leave out of the ports of Protected Processes, if
/// anything: all of them when the Helper gave no socket list, or some when it
/// cut its list short.
fn missing_ports_note(ports: &Result<Ports, Unavailable>, mode: DataMode) -> Option<SharedString> {
    let ports = ports.as_ref().ok()?;
    let Some(reason) = &ports.protected_ports_hidden else {
        return ports.cut_short.then_some(CUT_SHORT.into());
    };
    Some(match hidden_ports_note(reason, mode) {
        Some(note) => note.into(),
        None => format!(
            "The ports of Protected Processes are missing. {}",
            reason.text()
        )
        .into(),
    })
}

/// What the user reads about the ports of Protected Processes, hidden for
/// `reason` in `mode`, here and in Process Detail. `None` when the reason's
/// own text says it all.
pub(crate) fn hidden_ports_note(reason: &Unavailable, mode: DataMode) -> Option<&'static str> {
    match (reason, mode) {
        (Unavailable::NeedsHelper, DataMode::LimitedMode) => Some(LIMITED_MODE),
        (Unavailable::NeedsHelper, DataMode::FullData) => Some(NO_LIST),
        (Unavailable::NeedsAdmin, _) => Some(NEEDS_ADMIN),
        _ => None,
    }
}

/// Whether installing the Helper would show the ports that are missing.
fn links_to_install(ports: &Result<Ports, Unavailable>, mode: DataMode) -> bool {
    ports.as_ref().is_ok_and(|ports| {
        ports
            .protected_ports_hidden
            .as_ref()
            .is_some_and(|reason| mode.links_to_install(reason))
    })
}

/// The chip that counts the rows "Hide System Processes" hides, or nothing
/// when it hides none. A click shows them.
fn hidden_chip(hidden: HiddenPorts) -> Option<Button> {
    if hidden.count == 0 {
        return None;
    }
    let label = match hidden.open_to_network {
        0 => format!("{} hidden", hidden.count),
        open => format!("{} hidden, {open} open to the network", hidden.count),
    };
    Some(
        Button::new("show-hidden-ports")
            .small()
            .outline()
            .label(label)
            .tooltip("The ports of System Processes. Click to show them.")
            .on_click(|_, _, cx| {
                settings::update(cx, |settings| {
                    settings.ports_page_hides_system_processes = false;
                });
            }),
    )
}

/// What the user can do about a port launchd holds for a service, in place
/// of the Process Actions, which are blocked on launchd.
fn next_step_bar(step: LaunchdNextStep, cx: &App) -> AnyElement {
    h_flex()
        .gap_2()
        .max_w(px(560.))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(step.text),
        )
        .children(step.settings_pane.map(|pane| {
            // The URL comes only from the fixed list of panes in the core,
            // never from a definition.
            let url = pane.url();
            Button::new("open-system-settings")
                .small()
                .outline()
                .label("Open System Settings")
                .tooltip(format!("Opens {} in System Settings.", pane.name()))
                .on_click(move |_, _, cx| cx.open_url(url))
        }))
        .into_any_element()
}

/// The two lists of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PortsView {
    #[default]
    ListeningPorts,
    Connections,
}

impl PortsView {
    const ALL: [PortsView; 2] = [PortsView::ListeningPorts, PortsView::Connections];

    fn name(self) -> &'static str {
        match self {
            PortsView::ListeningPorts => "Listening Ports",
            PortsView::Connections => "Connections",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            PortsView::ListeningPorts => {
                "The ports on this Mac where a Process waits for others to connect."
            }
            PortsView::Connections => {
                "The open links between a Process on this Mac and an address somewhere else."
            }
        }
    }

    fn columns(self) -> &'static [PortColumn] {
        match self {
            PortsView::ListeningPorts => &[
                PortColumn::Port,
                PortColumn::Protocol,
                PortColumn::Address,
                PortColumn::Exposure,
                PortColumn::State,
                PortColumn::App,
                PortColumn::Process,
                PortColumn::Pid,
            ],
            PortsView::Connections => &[
                PortColumn::LocalPort,
                PortColumn::Protocol,
                PortColumn::RemoteAddress,
                PortColumn::State,
                PortColumn::BytesIn,
                PortColumn::BytesOut,
                PortColumn::OpenSince,
                PortColumn::App,
                PortColumn::Process,
                PortColumn::Pid,
            ],
        }
    }
}

/// A column of either list, here and in Process Detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PortColumn {
    Port,
    LocalPort,
    Protocol,
    Address,
    RemoteAddress,
    Exposure,
    State,
    BytesIn,
    BytesOut,
    OpenSince,
    App,
    Process,
    Pid,
}

impl PortColumn {
    pub(crate) fn name(self) -> &'static str {
        match self {
            PortColumn::Port => "Port",
            PortColumn::LocalPort => "Local port",
            PortColumn::Protocol => "Protocol",
            PortColumn::Address => "Address",
            PortColumn::RemoteAddress => "Remote address",
            PortColumn::Exposure => "Exposure",
            PortColumn::State => "State",
            PortColumn::BytesIn => CONNECTION_BYTES_IN.name,
            PortColumn::BytesOut => CONNECTION_BYTES_OUT.name,
            PortColumn::OpenSince => "Open since",
            PortColumn::App => "App",
            PortColumn::Process => "Process",
            PortColumn::Pid => "PID",
        }
    }

    /// One plain-words sentence, shown when the user hovers the header.
    pub(crate) fn summary(self) -> &'static str {
        match self {
            PortColumn::Port => "The port number on this Mac where the Process waits.",
            PortColumn::LocalPort => "The port number this Connection uses on this Mac.",
            PortColumn::Protocol => {
                "TCP, which sets up a connection before it sends data, or UDP, which sends each \
                 message on its own. Each runs over IPv4 or IPv6."
            }
            PortColumn::Address => {
                "The address on this Mac where the port listens. Every address means every \
                 network the Mac is on."
            }
            PortColumn::RemoteAddress => {
                "The address and port at the other end. With host names on in Settings, the \
                 name the address gives for itself comes after it. Whoever owns the address \
                 picks that name."
            }
            PortColumn::Exposure => "Who can reach the port: only this Mac, or the network too.",
            PortColumn::State => "What the port or Connection does now.",
            PortColumn::BytesIn => CONNECTION_BYTES_IN.summary,
            PortColumn::BytesOut => CONNECTION_BYTES_OUT.summary,
            PortColumn::OpenSince => "How long ago the Connection opened.",
            PortColumn::App => "The App of the Process that holds the port.",
            PortColumn::Process => {
                "The Process that holds the port, and for launchd, the service it likely holds \
                 the port for."
            }
            PortColumn::Pid => "The Process ID of the Process that holds the port.",
        }
    }

    pub(crate) fn width(self) -> f32 {
        match self {
            PortColumn::Port | PortColumn::Pid => 70.,
            PortColumn::LocalPort | PortColumn::BytesIn | PortColumn::BytesOut => 90.,
            PortColumn::Protocol | PortColumn::State | PortColumn::OpenSince => 110.,
            PortColumn::Exposure => 130.,
            PortColumn::Address | PortColumn::App | PortColumn::Process => 180.,
            PortColumn::RemoteAddress => 240.,
        }
    }

    fn numeric(self) -> bool {
        matches!(
            self,
            PortColumn::Port
                | PortColumn::LocalPort
                | PortColumn::BytesIn
                | PortColumn::BytesOut
                | PortColumn::Pid
        )
    }
}

/// The rows of the table and how they are searched.
struct PortsTable {
    /// The Ports of the newest Sample, or why they are unavailable.
    ports: Result<Ports, Unavailable>,
    view: PortsView,
    search: String,
    hide_system_processes: bool,
    /// The rows of the view that match the search and are not hidden, in
    /// the core's order.
    rows: Vec<Row>,
    /// The rows that match the search but "Hide System Processes" hides.
    hidden: HiddenPorts,
    /// How many rows the view has without the search or hiding.
    total: usize,
}

impl Default for PortsTable {
    fn default() -> Self {
        Self {
            ports: Err(Unavailable::NeedsEarlierSample),
            view: PortsView::default(),
            search: String::new(),
            hide_system_processes: false,
            rows: Vec::new(),
            hidden: HiddenPorts::default(),
            total: 0,
        }
    }
}

/// One row: a Listening Port or a Connection.
#[derive(Clone)]
pub(crate) enum Row {
    Listening(ListeningPort),
    Connection(Connection),
}

impl Row {
    /// Whether `other` is the row of this very socket, held by the same
    /// Process.
    fn is_same(&self, other: &Row) -> bool {
        match (self, other) {
            (Row::Listening(port), Row::Listening(other)) => port.is_same(other),
            (Row::Connection(connection), Row::Connection(other)) => connection.is_same(other),
            _ => false,
        }
    }

    fn owner(&self) -> &Owner {
        match self {
            Row::Listening(port) => &port.owner,
            Row::Connection(connection) => &connection.owner,
        }
    }

    fn protocol(&self) -> Protocol {
        match self {
            Row::Listening(port) => port.protocol,
            Row::Connection(connection) => connection.protocol,
        }
    }

    pub(crate) fn is_open_to_network(&self) -> bool {
        matches!(self, Row::Listening(port) if port.exposure == Exposure::OpenToNetwork)
    }

    fn listening_port(&self) -> Option<&ListeningPort> {
        match self {
            Row::Listening(port) => Some(port),
            Row::Connection(_) => None,
        }
    }

    /// What the cells of `columns` say only on hover.
    pub(crate) fn notes(&self, columns: &[PortColumn]) -> RowNotes {
        columns
            .iter()
            .filter_map(|&column| Some((column.name(), self.note(column)?)))
            .collect()
    }

    /// What the cell of `column` says only on hover, if anything.
    fn note(&self, column: PortColumn) -> Option<String> {
        match (self.cell(column), self.protocol()) {
            (Cell::Exposure(exposure), _) => Some(exposure.summary().into()),
            (Cell::Text(_), Protocol::Tcp(state)) if column == PortColumn::State => {
                Some(state.summary().into())
            }
            (Cell::Remote { full, .. }, _) => Some(full),
            (Cell::Unavailable(reason), _) => Some(reason.to_string()),
            _ => None,
        }
    }

    /// The cell of `column` in row `row_ix`, as either list shows it.
    pub(crate) fn cell_element(&self, column: PortColumn, row_ix: usize, cx: &App) -> AnyElement {
        // Each cell with a tooltip needs an id of its own.
        let id = (column.name(), row_ix);
        match self.cell(column) {
            // In a row, so the tag is only as wide as its text.
            Cell::Exposure(exposure) => h_flex()
                .id(id)
                .h_5()
                .child(
                    match exposure {
                        Exposure::OpenToNetwork => Tag::warning(),
                        Exposure::ThisMacOnly => Tag::secondary(),
                    }
                    .xsmall()
                    .child(exposure.name()),
                )
                .tooltip(plain_words_tooltip(exposure.summary()))
                .into_any_element(),
            Cell::Text(text) => match (column, self.protocol()) {
                (PortColumn::State, Protocol::Tcp(state)) => div()
                    .id(id)
                    .truncate()
                    .child(text)
                    .tooltip(plain_words_tooltip(state.summary()))
                    .into_any_element(),
                _ => div().truncate().child(text).into_any_element(),
            },
            Cell::Named { app_bundle, name } => {
                app_icon::named(app_bundle.as_deref(), name).into_any_element()
            }
            Cell::Muted(text) => app_icon::named(None, text)
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
            Cell::Remote {
                address,
                host_name,
                full,
            } => div()
                .id(id)
                .flex()
                .gap_1()
                .overflow_hidden()
                .child(div().flex_shrink_0().whitespace_nowrap().child(address))
                .when_some(host_name, |cell, name| {
                    cell.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_color(cx.theme().muted_foreground)
                            .child(name),
                    )
                })
                .tooltip(plain_words_tooltip(full))
                .into_any_element(),
            // Too long for a cell: the reason is in the tooltip. No link: in
            // Limited Mode the rows that need the Helper are missing, and a
            // row on show never waits for it.
            Cell::Unavailable(reason) => {
                limited_mode::unavailable(id, "Unavailable", &reason, false, cx)
            }
        }
    }

    /// What `column` shows for the row.
    fn cell(&self, column: PortColumn) -> Cell {
        let owner = self.owner();
        let named = |name| Cell::Named {
            app_bundle: owner.app.as_ref().map(|app| app.bundle_path.clone()),
            name,
        };
        match (column, self) {
            (PortColumn::Port, Row::Listening(port)) => Cell::Text(port.port.to_string()),
            (PortColumn::LocalPort, Row::Connection(connection)) => {
                Cell::Text(connection.local_port.to_string())
            }
            (PortColumn::Protocol, Row::Listening(port)) => {
                Cell::Text(protocol_text(port.protocol, port.address.is_ipv4()))
            }
            (PortColumn::Protocol, Row::Connection(connection)) => Cell::Text(protocol_text(
                connection.protocol,
                connection.remote.is_ipv4(),
            )),
            (PortColumn::Address, Row::Listening(port)) if port.address.is_unspecified() => {
                Cell::Text(String::from("Every address"))
            }
            (PortColumn::Address, Row::Listening(port)) => Cell::Text(port.address.to_string()),
            (PortColumn::RemoteAddress, Row::Connection(connection)) => Cell::Remote {
                address: connection.remote.to_string(),
                host_name: connection.remote_host_name_text(),
                full: connection.remote_full_text(),
            },
            (PortColumn::Exposure, Row::Listening(port)) => Cell::Exposure(port.exposure),
            (PortColumn::State, Row::Listening(port)) => Cell::Text(port.state().into()),
            (PortColumn::State, Row::Connection(connection)) => {
                Cell::Text(connection.state().into())
            }
            (PortColumn::BytesIn, Row::Connection(connection)) => {
                metric_cell(&CONNECTION_BYTES_IN, &connection.bytes_in)
            }
            (PortColumn::BytesOut, Row::Connection(connection)) => {
                metric_cell(&CONNECTION_BYTES_OUT, &connection.bytes_out)
            }
            (PortColumn::OpenSince, Row::Connection(connection)) => match &connection.open_since {
                Value::Available(opened) => Cell::Text(age(*opened)),
                Value::Unavailable(reason) => Cell::Unavailable(reason.clone()),
            },
            (PortColumn::App, _) => match &owner.app {
                Some(app) => named(app.name.clone()),
                None => Cell::Muted(String::from("No App")),
            },
            (PortColumn::Process, _) => {
                // launchd, with the service it holds the port for.
                let launchd = self
                    .listening_port()
                    .and_then(ListeningPort::launchd_owner_text);
                match (launchd, &owner.process) {
                    (Some(text), _) => named(text),
                    (None, Some(process)) => named(process.name.clone()),
                    (None, None) => Cell::Muted(String::from("Ended")),
                }
            }
            (PortColumn::Pid, _) => Cell::Text(owner.pid.to_string()),
            // A column of the other list.
            _ => Cell::Muted(String::new()),
        }
    }
}

/// What one cell shows.
enum Cell {
    Text(String),
    /// The name of an App, or of a Process and the App it belongs to, if
    /// any.
    Named {
        app_bundle: Option<String>,
        name: String,
    },
    /// Text in a softer color, for an owner the row does not have.
    Muted(String),
    /// The remote address, which is never cut, then the host name its owner
    /// picked, cut from its start so its domain stays. The tooltip has the
    /// whole text.
    Remote {
        address: String,
        host_name: Option<String>,
        full: String,
    },
    Unavailable(Unavailable),
    Exposure(Exposure),
}

impl Cell {
    /// The cell as a screen reader reads it.
    fn label(&self) -> String {
        match self {
            Cell::Text(text)
            | Cell::Named { name: text, .. }
            | Cell::Muted(text)
            | Cell::Remote { full: text, .. } => text.clone(),
            Cell::Unavailable(reason) => reason.text(),
            Cell::Exposure(exposure) => exposure.name().into(),
        }
    }
}

fn metric_cell(metric: &Metric, value: &Value<f64>) -> Cell {
    match value {
        Value::Available(_) => Cell::Text(metric.format(value)),
        Value::Unavailable(reason) => Cell::Unavailable(reason.clone()),
    }
}

/// "TCP, IPv4" or "UDP, IPv6".
fn protocol_text(protocol: Protocol, ipv4: bool) -> String {
    format!(
        "{}, {}",
        protocol.name(),
        if ipv4 { "IPv4" } else { "IPv6" }
    )
}

/// How long ago `opened` was: "12 s ago", "5 min ago", "3 h 20 min ago",
/// "2 days ago".
fn age(opened: Timestamp) -> String {
    let age = SystemTime::now()
        .duration_since(SystemTime::from(opened))
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let (days, hours, minutes) = (age / 86_400, age / 3_600 % 24, age / 60 % 60);
    match age {
        0..60 => format!("{age} s ago"),
        60..3_600 => format!("{minutes} min ago"),
        3_600..86_400 => format!("{} h {minutes} min ago", age / 3_600),
        _ if days == 1 => format!("1 day {hours} h ago"),
        _ => format!("{days} days ago"),
    }
}

/// Changes what the table shows with `change`, then keeps the selection on
/// the same socket held by the same Process, wherever its row moves, while
/// it is still shown. The action bar acts on the owner of the selection, so
/// a row of another socket or owner is never selected in its place.
fn update_rows(
    table: &mut TableState<PortsTable>,
    cx: &mut Context<TableState<PortsTable>>,
    change: impl FnOnce(&mut PortsTable),
) {
    let rows = &table.delegate().rows;
    let selected = table.selected_row().and_then(|row| rows.get(row)).cloned();
    let view = table.delegate().view;

    let delegate = table.delegate_mut();
    change(delegate);
    let (search, hide) = (&delegate.search, delegate.hide_system_processes);
    let (rows, hidden, total) = match &delegate.ports {
        Ok(ports) => match delegate.view {
            PortsView::ListeningPorts => {
                let rows = ports.listening_port_rows(search, hide);
                (
                    rows.shown
                        .into_iter()
                        .cloned()
                        .map(Row::Listening)
                        .collect(),
                    rows.hidden,
                    ports.listening_ports.len(),
                )
            }
            PortsView::Connections => {
                let rows = ports.connection_rows(search, hide);
                (
                    rows.shown
                        .into_iter()
                        .cloned()
                        .map(Row::Connection)
                        .collect(),
                    rows.hidden,
                    ports.connections.len(),
                )
            }
        },
        Err(_) => (Vec::new(), HiddenPorts::default(), 0),
    };
    delegate.rows = rows;
    delegate.hidden = hidden;
    delegate.total = total;
    if delegate.view != view {
        // The other list has other columns.
        table.refresh(cx);
    }

    if let Some(selected) = selected {
        match table
            .delegate()
            .rows
            .iter()
            .position(|row| row.is_same(&selected))
        {
            Some(row) => table.set_selected_row(row, cx),
            None => table.clear_selection(cx),
        }
    }
    cx.notify();
}

impl TableDelegate for PortsTable {
    fn columns_count(&self, _: &App) -> usize {
        self.view.columns().len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let column = self.view.columns()[col_ix];
        Column::new(column.name(), column.name())
            .width(px(column.width()))
            .when(column.numeric(), Column::text_right)
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let column = self.view.columns()[col_ix];
        div()
            .id(("column-name", col_ix))
            .w_full()
            .truncate()
            .child(column.name())
            .tooltip(plain_words_tooltip(column.summary()))
    }

    /// A Listening Port open to the network stands out.
    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let open = self.rows.get(row_ix).is_some_and(Row::is_open_to_network);
        div()
            .id(("row", row_ix))
            .when(open, |row| row.bg(open_to_network_row(cx.theme())))
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(row) = self.rows.get(row_ix) else {
            return div().into_any_element();
        };
        row.cell_element(self.view.columns()[col_ix], row_ix, cx)
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let row = self.rows.get(row_ix)?;
        Some(row.cell(self.view.columns()[col_ix]).label().into())
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use gpui_component::Root;

    use super::*;

    /// The notes the page shows with `ports` in `mode`, and whether it links
    /// to the install step.
    fn shown(ports: Ports, mode: DataMode, cx: &mut TestAppContext) -> (Vec<&'static str>, bool) {
        cx.update(|cx| {
            gpui_component::init(cx);
            settings::init_unsaved(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let page = cx.new(|cx| {
                let mut page = PortsPage::new(window, cx);
                page.show(Ok(ports), mode, cx);
                page
            });
            Root::new(page, window, cx)
        });
        cx.run_until_parked();
        let notes = [LIMITED_MODE, NEEDS_ADMIN, NO_LIST, CUT_SHORT]
            .into_iter()
            .filter(|note| cx.debug_bounds(note).is_some())
            .collect();
        (notes, cx.debug_bounds(INSTALL_LINK).is_some())
    }

    fn hidden(reason: Unavailable) -> Ports {
        let mut ports = Ports::default();
        ports.protected_ports_hidden = Some(reason);
        ports
    }

    #[gpui::test]
    fn without_the_helper_the_note_links_to_the_install_step(cx: &mut TestAppContext) {
        assert_eq!(
            shown(hidden(Unavailable::NeedsHelper), DataMode::LimitedMode, cx),
            (vec![LIMITED_MODE], true)
        );
    }

    #[gpui::test]
    fn with_the_helper_a_standard_user_reads_that_an_admin_account_is_needed(
        cx: &mut TestAppContext,
    ) {
        assert_eq!(
            shown(hidden(Unavailable::NeedsAdmin), DataMode::FullData, cx),
            (vec![NEEDS_ADMIN], false)
        );
    }

    #[gpui::test]
    fn any_other_failure_of_the_helper_asks_for_no_admin_and_no_install(cx: &mut TestAppContext) {
        assert_eq!(
            shown(hidden(Unavailable::NeedsHelper), DataMode::FullData, cx),
            (vec![NO_LIST], false)
        );
    }

    #[gpui::test]
    fn a_list_the_helper_cut_short_says_only_that(cx: &mut TestAppContext) {
        let mut ports = Ports::default();
        ports.cut_short = true;
        assert_eq!(
            shown(ports, DataMode::FullData, cx),
            (vec![CUT_SHORT], false)
        );
    }
}
