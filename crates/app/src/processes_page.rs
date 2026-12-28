//! The Processes page: every running Process, grouped by App, as a
//! parent/child tree or in a flat list, sortable by any column and searchable
//! by name, PID or App, with System Processes optionally hidden and Process
//! Actions for the selected App or Process.

use chibechi_core::{
    ActionReport, DataMode, Process, ProcessColumn, ProcessSort, ProcessView, SortOrder, Subject,
    TableRow, Unavailable, Value, process_rows, process_table, without_system_processes,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, VirtualListScrollHandle,
    button::{Button, ButtonGroup},
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState},
    tag::Tag,
    v_flex,
};

use crate::app_icon;
use crate::keyboard::{self, CloseRow, OpenRow};
use crate::limited_mode;
use crate::metric_view::plain_words_tooltip;
use crate::process_actions::{self, RunAction};
use crate::process_detail_page;
use crate::row_notes::{self, RowNotes};
use crate::settings;

/// The order of the rows while no column is sorted.
const UNSORTED: ProcessSort = ProcessSort {
    column: ProcessColumn::Pid,
    order: SortOrder::Ascending,
};

/// The order the table opens with: the busiest Process first, as in Activity
/// Monitor.
const FIRST_SORT: ProcessSort = ProcessSort {
    column: ProcessColumn::Cpu,
    order: SortOrder::Descending,
};

/// How far each level of the tree is indented.
const INDENT: f32 = 16.;

/// The Processes page. It keeps its view, search, sort, open rows, scroll
/// position and selection while the user is on other pages.
pub struct ProcessesPage {
    search: Entity<InputState>,
    table: Entity<TableState<ProcessTable>>,
    /// Where the Processes on show come from, when not the newest Sample.
    note: Option<SharedString>,
    /// The newest Process Action the user ran, and its result.
    last_action: Option<ActionReport>,
    _search_changed: Subscription,
    _table_changed: Subscription,
    _row_double_clicked: Subscription,
    _settings_changed: Subscription,
}

impl EventEmitter<RunAction> for ProcessesPage {}

impl ProcessesPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search by name, PID or App"));
        let rows = ProcessTable {
            hide_system_processes: settings::get(cx).processes_page_hides_system_processes,
            ..ProcessTable::default()
        };
        let table = cx.new(|cx| {
            TableState::new(rows, window, cx)
                .col_movable(false)
                .col_selectable(false)
        });
        let search_changed = cx.subscribe(&search, |this, search, event, cx| {
            if let InputEvent::Change = event {
                let text = search.read(cx).value().to_string();
                this.table.update(cx, |table, cx| {
                    update_rows(table, cx, |rows| {
                        rows.search = text;
                        rows.toggled.clear();
                    });
                });
            }
        });
        // The action bar follows the selected row.
        let table_changed = cx.observe(&table, |_, _, cx| cx.notify());
        // Return on a row sends the same event (`keyboard::table`).
        let row_double_clicked = cx.subscribe_in(&table, window, |_, table, event, window, cx| {
            if let TableEvent::DoubleClickedRow(row) = event {
                let subject = table
                    .read(cx)
                    .delegate()
                    .rows
                    .get(*row)
                    .map(|row| row.subject.clone());
                // A Process opens its Process Detail; an App opens or closes
                // its row.
                match subject {
                    Some(Subject::Process(process)) => {
                        process_detail_page::open(&process, window, cx);
                    }
                    Some(subject) => table.update(cx, |table, cx| toggle(table, &subject, cx)),
                    None => {}
                }
            }
        });
        let settings_changed = settings::observe(cx, |this, cx| {
            let hide = settings::get(cx).processes_page_hides_system_processes;
            this.table.update(cx, |table, cx| {
                update_rows(table, cx, |rows| rows.hide_system_processes = hide);
            });
        });
        Self {
            search,
            table,
            note: None,
            last_action: None,
            _search_changed: search_changed,
            _table_changed: table_changed,
            _row_double_clicked: row_double_clicked,
            _settings_changed: settings_changed,
        }
    }

    fn set_view(&mut self, view: ProcessView, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            update_rows(table, cx, |rows| {
                rows.view = view;
                rows.toggled.clear();
            });
        });
    }

    /// Has the page show every Process, sorted by `column`, largest first. It
    /// starts at the top with nothing selected and `column` in view. The view
    /// and the choice about System Processes stay, and so do the open rows
    /// when there was no search.
    pub fn show_all_by(
        &mut self,
        column: ProcessColumn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It sends no `InputEvent::Change`, so the rows forget the text below.
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.table.update(cx, |table, cx| {
            table.clear_selection(cx);
            let columns = 0..ProcessColumn::ALL.len();
            let widths = columns
                .filter_map(|column| table.col_width(column))
                .collect();
            update_rows(table, cx, |rows| {
                if !rows.search.is_empty() {
                    rows.search.clear();
                    rows.toggled.clear();
                }
                rows.sort = ProcessSort {
                    column,
                    order: SortOrder::Descending,
                };
                rows.widths = widths;
            });
            // The table asks for the columns again, and with them the sorted
            // one and the widths.
            table.refresh(cx);
            table.scroll_to_row(0, cx);
            // With a new handle the table finds the place of the column when it
            // is drawn, not from the width it had when it was last on show.
            table.horizontal_scroll_handle = VirtualListScrollHandle::new();
            if let Some(index) = ProcessColumn::ALL.iter().position(|&c| c == column) {
                table.scroll_to_col(index, cx);
            }
        });
        // It finds the place while it draws the rows, after its header, and
        // asks for no other frame, so the header would follow only with the
        // next Sample.
        window.on_next_frame(|window, _| window.on_next_frame(|window, _| window.refresh()));
    }

    /// Shows the Processes of the newest Sample, or why they are unavailable,
    /// and the `mode` ChiBeChi runs in.
    pub fn show(
        &mut self,
        processes: Result<&[Process], Unavailable>,
        mode: DataMode,
        cx: &mut Context<Self>,
    ) {
        let processes = processes
            .map(<[Process]>::to_vec)
            .map_err(|reason| reason.text().into());
        self.set(None, processes, mode, cx);
    }

    /// Shows the Processes History saved for one minute, and that minute
    /// (`saved`), or why there are none, and the `mode` ChiBeChi runs in now.
    pub fn show_saved(
        &mut self,
        saved: Result<(String, &[Process]), String>,
        mode: DataMode,
        cx: &mut Context<Self>,
    ) {
        match saved {
            Ok((minute, processes)) => {
                let note = format!(
                    "From History: the Processes that used the most of each resource in the \
                     minute of {minute}, with their averages over that minute."
                );
                self.set(Some(note.into()), Ok(processes.to_vec()), mode, cx);
            }
            Err(why) => self.set(None, Err(why.into()), mode, cx),
        }
    }

    fn set(
        &mut self,
        note: Option<SharedString>,
        processes: Result<Vec<Process>, SharedString>,
        mode: DataMode,
        cx: &mut Context<Self>,
    ) {
        self.note = note;
        self.table.update(cx, |table, cx| {
            update_rows(table, cx, |rows| {
                rows.processes = processes;
                rows.mode = mode;
            });
        });
        cx.notify();
    }

    /// Puts the focus in the search field, with its text selected.
    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        keyboard::focus_search(&self.search, window, cx);
    }

    /// The focus of the table, while the page shows it.
    pub fn table_focus(&self, cx: &App) -> Option<FocusHandle> {
        let table = self.table.read(cx);
        table.delegate().processes.as_ref().ok()?;
        Some(table.focus_handle(cx))
    }

    /// Shows (`open`) or hides the rows under the selected row.
    fn open_selected(&mut self, open: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let Some(row) = table
                .selected_row()
                .and_then(|row| table.delegate().rows.get(row))
            else {
                return;
            };
            if row.opens && row.open != open {
                let subject = row.subject.clone();
                toggle(table, &subject, cx);
            }
        });
    }

    /// How the rows are sorted.
    #[cfg(test)]
    pub fn sort(&self, cx: &App) -> ProcessSort {
        self.table.read(cx).delegate().sort
    }

    /// The names of the rows, from the top.
    #[cfg(test)]
    pub fn names(&self, cx: &App) -> Vec<String> {
        let rows = &self.table.read(cx).delegate().rows;
        rows.iter()
            .filter_map(|row| {
                let name = ProcessColumn::Name.subject_text(&row.subject);
                name.available().cloned()
            })
            .collect()
    }

    /// Shows the result of the newest Process Action.
    pub fn show_last_action(&mut self, report: Option<&ActionReport>, cx: &mut Context<Self>) {
        if self.last_action.as_ref() != report {
            self.last_action = report.cloned();
            cx.notify();
        }
    }
}

impl Render for ProcessesPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let table = self.table.read(cx);
        let rows = table.delegate();
        let selected = table
            .selected_row()
            .and_then(|row| rows.rows.get(row))
            .map(|row| &row.subject);
        let action_bar = process_actions::action_bar(selected, &cx.weak_entity(), cx);
        let selected_process = match selected {
            Some(Subject::Process(process)) => Some(process.clone()),
            _ => None,
        };
        let detail = Button::new("process-detail")
            .small()
            .icon(IconName::Info)
            .label("Process Detail")
            .tooltip("Shows everything ChiBeChi can read about the selected Process.")
            .disabled(selected_process.is_none())
            .on_click(move |_, window, cx| {
                if let Some(process) = &selected_process {
                    process_detail_page::open(process, window, cx);
                }
            });
        let views = ButtonGroup::new("process-view")
            .small()
            .children(ProcessView::ALL.map(|view| {
                Button::new(view.name())
                    .label(view.name())
                    .tooltip(view.summary())
                    .selected(view == rows.view)
            }))
            .on_click(cx.listener(|page, clicked: &Vec<usize>, _, cx| {
                if let Some(&view) = clicked.first().and_then(|&ix| ProcessView::ALL.get(ix)) {
                    page.set_view(view, cx);
                }
            }));
        let (count, body) = match &rows.processes {
            Ok(processes) => {
                let count = if rows.search.trim().is_empty() && !rows.hide_system_processes {
                    format!("{} Processes", processes.len())
                } else {
                    format!("{} of {} Processes", rows.matches, processes.len())
                };
                let table = keyboard::table(&self.table)
                    .on_action(cx.listener(|page, _: &OpenRow, _, cx| page.open_selected(true, cx)))
                    .on_action(
                        cx.listener(|page, _: &CloseRow, _, cx| page.open_selected(false, cx)),
                    )
                    .child(
                        DataTable::new(&self.table)
                            .stripe(true)
                            .small()
                            .accessibility_label("Processes"),
                    );
                let install_link =
                    selected.is_some_and(|subject| links_to_install(subject, rows.mode));
                let body = row_notes::below(table, selected.map(notes), install_link, cx);
                (count, body.into_any_element())
            }
            Err(reason) => (
                String::new(),
                div().child(reason.clone()).into_any_element(),
            ),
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
                            .w(px(260.)),
                    )
                    .child(views)
                    .child(
                        Switch::new("hide-system-processes")
                            .small()
                            .label("Hide System Processes")
                            .tooltip(
                                "Hides the Processes that run programs shipped with macOS, so \
                                 your own Apps stand out.",
                            )
                            .checked(rows.hide_system_processes)
                            .on_change(|on, _, cx| {
                                settings::update(cx, |settings| {
                                    settings.processes_page_hides_system_processes = *on;
                                });
                            }),
                    )
                    .child(div().text_color(cx.theme().muted_foreground).child(count)),
            )
            .children(self.note.clone().map(|note| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(note)
            }))
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(detail)
                    // It wraps by itself, so it stays next to the button.
                    .child(div().flex_1().min_w_0().child(action_bar)),
            )
            .children(
                self.last_action
                    .as_ref()
                    .map(|report| process_actions::result_line(report, cx)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// The rows of the table, and how they are arranged, searched, filtered and
/// sorted.
struct ProcessTable {
    /// Every Process on show, or why the list is unavailable.
    processes: Result<Vec<Process>, SharedString>,
    /// Whether the Helper is in use now, which decides whether a value
    /// that needs it links to the install step.
    mode: DataMode,
    view: ProcessView,
    search: String,
    /// Whether System Processes are left out of the rows.
    hide_system_processes: bool,
    sort: ProcessSort,
    /// How wide each column was when the table last asked for them anew, or
    /// nothing while each has its first width.
    widths: Vec<Pixels>,
    /// The rows the user opened or closed, against how rows start.
    toggled: Vec<Subject>,
    /// The rows the table shows, in order: the open rows show the rows under
    /// them.
    rows: Vec<Row>,
    /// How many Processes match the search.
    matches: usize,
}

impl Default for ProcessTable {
    fn default() -> Self {
        Self {
            processes: Err(Unavailable::NeedsEarlierSample.text().into()),
            // What `Monitor::data_mode` says before any Sample.
            mode: DataMode::LimitedMode,
            view: ProcessView::default(),
            search: String::new(),
            hide_system_processes: false,
            sort: FIRST_SORT,
            widths: Vec::new(),
            toggled: Vec::new(),
            rows: Vec::new(),
            matches: 0,
        }
    }
}

impl ProcessTable {
    /// Whether the row of `subject`, which has rows under it, shows them. By
    /// App starts with one closed row per App; the tree, and the results of
    /// a search, start open, so every Process in them shows.
    fn is_open(&self, subject: &Subject) -> bool {
        let starts_open = self.view == ProcessView::Tree || !self.search.trim().is_empty();
        starts_open != self.toggled.iter().any(|toggled| toggled.is_same(subject))
    }

    /// Adds `rows` at `depth` to `shown`, each open one with the rows under
    /// it.
    fn show_rows(&self, rows: Vec<TableRow>, depth: usize, shown: &mut Vec<Row>) {
        for row in rows {
            let opens = !row.children.is_empty();
            let open = opens && self.is_open(&row.subject);
            shown.push(Row {
                subject: row.subject,
                app_bundle: row.app_bundle,
                depth,
                opens,
                open,
            });
            if open {
                self.show_rows(row.children, depth + 1, shown);
            }
        }
    }
}

/// One row the table shows: an App or a Process.
struct Row {
    subject: Subject,
    /// The bundle path of the App the row is for or its Process belongs to,
    /// for its icon.
    app_bundle: Option<String>,
    /// How many levels deep the row is in the tree or under its App.
    depth: usize,
    /// Whether the row has rows under it.
    opens: bool,
    /// Whether the rows under it show.
    open: bool,
}

/// Changes what the table shows with `change`, then keeps the selection on
/// the same App or Process, wherever its row moves, while it is still shown.
/// The action bar acts on the selection, so a new Process that got the same
/// PID is never selected in its place.
fn update_rows(
    table: &mut TableState<ProcessTable>,
    cx: &mut Context<TableState<ProcessTable>>,
    change: impl FnOnce(&mut ProcessTable),
) {
    let rows = &table.delegate().rows;
    let selected = table
        .selected_row()
        .and_then(|row| rows.get(row))
        .map(|row| row.subject.clone());

    let delegate = table.delegate_mut();
    change(delegate);
    let mut rows = Vec::new();
    if let Ok(processes) = &delegate.processes {
        // Hidden System Processes leave the Apps and the tree too, so App
        // totals count only the Processes the table shows.
        let shown: Vec<Process>;
        let processes = if delegate.hide_system_processes {
            shown = without_system_processes(processes)
                .into_iter()
                .cloned()
                .collect();
            &shown
        } else {
            processes
        };
        let table_rows = process_table(processes, delegate.view, &delegate.search, delegate.sort);
        delegate.show_rows(table_rows, 0, &mut rows);
        delegate.matches = process_rows(processes, &delegate.search, delegate.sort).len();
    }
    delegate.rows = rows;

    if let Some(selected) = selected {
        match table
            .delegate()
            .rows
            .iter()
            .position(|row| row.subject.is_same(&selected))
        {
            Some(row) => table.set_selected_row(row, cx),
            None => table.clear_selection(cx),
        }
    }
    cx.notify();
}

/// Opens the row of `subject` if it is closed, or closes it if it is open.
fn toggle(
    table: &mut TableState<ProcessTable>,
    subject: &Subject,
    cx: &mut Context<TableState<ProcessTable>>,
) {
    update_rows(table, cx, |rows| {
        match rows
            .toggled
            .iter()
            .position(|toggled| toggled.is_same(subject))
        {
            Some(index) => {
                rows.toggled.remove(index);
            }
            None => rows.toggled.push(subject.clone()),
        }
    });
}

impl TableDelegate for ProcessTable {
    fn columns_count(&self, _: &App) -> usize {
        ProcessColumn::ALL.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let column = ProcessColumn::ALL[col_ix];
        let width = match column {
            ProcessColumn::Name => 240.,
            ProcessColumn::Cpu
            | ProcessColumn::Gpu
            | ProcessColumn::Threads
            | ProcessColumn::Pid => 80.,
            ProcessColumn::Memory => 100.,
            ProcessColumn::DiskRead | ProcessColumn::DiskWrite => 110.,
            ProcessColumn::Download | ProcessColumn::Upload => 100.,
            ProcessColumn::User => 130.,
            ProcessColumn::SystemProcess | ProcessColumn::ProtectedProcess => 130.,
            ProcessColumn::Path => 480.,
        };
        let numeric = matches!(
            column,
            ProcessColumn::Cpu
                | ProcessColumn::Memory
                | ProcessColumn::Gpu
                | ProcessColumn::DiskRead
                | ProcessColumn::DiskWrite
                | ProcessColumn::Download
                | ProcessColumn::Upload
                | ProcessColumn::Threads
                | ProcessColumn::Pid
        );
        let sort = match self.sort.order {
            _ if column != self.sort.column => ColumnSort::Default,
            SortOrder::Ascending => ColumnSort::Ascending,
            SortOrder::Descending => ColumnSort::Descending,
        };
        Column::new(column.name(), column.name())
            .width(self.widths.get(col_ix).copied().unwrap_or(px(width)))
            .sort(sort)
            .when(numeric, Column::text_right)
            .when(column == ProcessColumn::Name, Column::fixed_left)
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let column = ProcessColumn::ALL[col_ix];
        let sort = match sort {
            ColumnSort::Ascending => ProcessSort {
                column,
                order: SortOrder::Ascending,
            },
            ColumnSort::Descending => ProcessSort {
                column,
                order: SortOrder::Descending,
            },
            ColumnSort::Default => UNSORTED,
        };
        // The table is busy calling this, so the rows change right after,
        // where the selection can follow its Process.
        cx.defer_in(window, move |table, _, cx| {
            update_rows(table, cx, |rows| rows.sort = sort);
        });
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let column = ProcessColumn::ALL[col_ix];
        div()
            .id(("column-name", col_ix))
            .w_full()
            .truncate()
            .debug_selector(|| column.name().into())
            .child(column.name())
            .tooltip(plain_words_tooltip(column.summary()))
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
        let column = ProcessColumn::ALL[col_ix];
        match column.subject_text(&row.subject) {
            Value::Available(text) if column == ProcessColumn::Name => {
                // The flat list has no rows under rows, so no room for the
                // arrow that opens them.
                let arrow = (self.view != ProcessView::Flat).then(|| {
                    let subject = row.subject.clone();
                    div()
                        .id(("open", row_ix))
                        .flex_none()
                        .w(px(INDENT))
                        .when(row.opens, |arrow| {
                            arrow
                                .child(
                                    Icon::new(if row.open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .xsmall(),
                                )
                                .on_click(cx.listener(move |table, _, _, cx| {
                                    // Not a click on the row: it neither
                                    // selects it nor counts to a double-click.
                                    cx.stop_propagation();
                                    toggle(table, &subject, cx);
                                }))
                        })
                });
                h_flex()
                    .gap_1()
                    .pl(px(INDENT * row.depth as f32))
                    .children(arrow)
                    .child(app_icon::named(row.app_bundle.as_deref(), text))
                    .when(is_suspended(&row.subject), |cell| {
                        cell.child(Tag::warning().xsmall().child("Suspended"))
                    })
                    .into_any_element()
            }
            Value::Available(text) => match column.idle_note(row.subject.processes()) {
                // From an earlier read of an idle Process: muted, and the
                // note says why.
                Some(note) => div()
                    .id(("idle", col_ix))
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(text)
                    .tooltip(plain_words_tooltip(note))
                    .into_any_element(),
                None => div().truncate().child(text).into_any_element(),
            },
            // Too long for a cell: the reason is in the tooltip.
            Value::Unavailable(reason) => limited_mode::unavailable(
                ("unavailable", col_ix),
                "Unavailable",
                &reason,
                self.mode.column_links_to_install(column, &reason),
                cx,
            ),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let row = self.rows.get(row_ix)?;
        let column = ProcessColumn::ALL[col_ix];
        let mut text = match column.subject_text(&row.subject) {
            Value::Available(text) => match column.idle_note(row.subject.processes()) {
                Some(note) => format!("{text}, {note}"),
                None => text,
            },
            Value::Unavailable(reason) => reason.text(),
        };
        if column == ProcessColumn::Name {
            if let Subject::App(app) = &row.subject {
                text.push_str(&format!(", App of {} Processes", app.processes.len()));
            }
            if row.opens {
                text.push_str(if row.open { ", open" } else { ", closed" });
            }
            if is_suspended(&row.subject) {
                text.push_str(", Suspended");
            }
        }
        Some(text.into())
    }
}

/// What the cells of the row of `subject` say only on hover: why a value is
/// unavailable, or that it is from an earlier read of an idle Process.
fn notes(subject: &Subject) -> RowNotes {
    ProcessColumn::ALL
        .into_iter()
        .filter_map(|column| {
            let note = match column.subject_text(subject) {
                Value::Available(_) => column.idle_note(subject.processes())?,
                Value::Unavailable(reason) => reason.to_string(),
            };
            Some((column.name(), note))
        })
        .collect()
}

/// Whether the row of `subject` lacks a value that the Helper would give.
fn links_to_install(subject: &Subject, mode: DataMode) -> bool {
    ProcessColumn::ALL.into_iter().any(|column| {
        matches!(
            column.subject_text(subject),
            Value::Unavailable(reason) if mode.column_links_to_install(column, &reason)
        )
    })
}

/// Whether the Process, or every Process of the App, is Suspended.
fn is_suspended(subject: &Subject) -> bool {
    subject
        .processes()
        .iter()
        .all(|process| process.suspended == Value::Available(true))
}

#[cfg(test)]
mod tests {
    use chibechi_core::{Resource, Settings, read_sample_file};
    use gpui::{Bounds, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, size};
    use gpui_component::Root;

    use super::*;

    /// Every resource with a top list, and its field in a Sample file.
    const RESOURCES: [(Resource, &str); 7] = [
        (Resource::Cpu, "cpu_percent"),
        (Resource::Memory, "memory_bytes"),
        (Resource::Gpu, "gpu_percent"),
        (Resource::DiskRead, "disk_read_bytes_per_second"),
        (Resource::DiskWrite, "disk_write_bytes_per_second"),
        (Resource::Download, "download_bytes_per_second"),
        (Resource::Upload, "upload_bytes_per_second"),
    ];

    /// The names of three Processes, by how much each uses of the resource
    /// at `index` of [`RESOURCES`], largest first. No two resources next to
    /// each other have the same order.
    fn largest_users(index: usize) -> [&'static str; 3] {
        let mut names = ["a", "b", "c"];
        names.rotate_left(index % 3);
        names
    }

    /// Those three, after "hidden", whose values are unavailable, and before
    /// 100 that use nothing.
    fn processes() -> Vec<Process> {
        let process = |pid: usize, name: &str, value: &dyn Fn(usize) -> String| {
            let values: Vec<String> = RESOURCES
                .iter()
                .enumerate()
                .map(|(index, (_, field))| format!(r#""{field}":{}"#, value(index)))
                .collect();
            format!(
                r#"{{"pid":{pid},"name":"{name}","user":"alice",{}}}"#,
                values.join(",")
            )
        };
        let mut all = vec![process(1, "hidden", &|_| {
            r#"{"unavailable":"needs_helper"}"#.into()
        })];
        for (pid, name) in [(2, "a"), (3, "b"), (4, "c")] {
            all.push(process(pid, name, &|index| {
                let place = largest_users(index).iter().position(|n| *n == name);
                format!(r#"{{"available":{}.0}}"#, 30 - 10 * place.unwrap())
            }));
        }
        all.extend((5..105).map(|pid| process(pid, "idle", &|_| r#"{"available":0.0}"#.into())));
        let sample = format!(
            r#"{{"timestamp":0,"processes":{{"available":[{}]}}}}"#,
            all.join(",")
        );
        let samples = read_sample_file(sample.as_bytes()).unwrap();
        samples[0].processes.available().unwrap().clone()
    }

    /// The page with [`processes`], in the smallest window without its sidebar
    /// and toolbar.
    fn show(cx: &mut TestAppContext) -> (Entity<ProcessesPage>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            settings::init_unsaved(cx);
        });
        let mut page = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| ProcessesPage::new(window, cx));
            page = Some(view.clone());
            Root::new(view, window, cx)
        });
        let page = page.unwrap();
        cx.simulate_resize(size(px(660.), px(508.)));
        page.update(cx, |page, cx| {
            page.show(Ok(&processes()), DataMode::FullData, cx);
        });
        cx.run_until_parked();
        (page, cx)
    }

    fn show_all_by(
        column: ProcessColumn,
        page: &Entity<ProcessesPage>,
        cx: &mut VisualTestContext,
    ) {
        cx.update(|window, cx| {
            page.update(cx, |page, cx| page.show_all_by(column, window, cx));
        });
        cx.run_until_parked();
        // The header follows two frames later.
        for _ in 0..2 {
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
    }

    /// Whether the header of `column` is between the Name column, which stays
    /// in place, and the right side of the page.
    fn is_in_view(column: ProcessColumn, cx: &mut VisualTestContext) -> bool {
        let header =
            |column: ProcessColumn, cx: &mut VisualTestContext| cx.debug_bounds(column.name());
        let name = header(ProcessColumn::Name, cx).unwrap();
        let right = cx.update(|window, _| window.viewport_size().width);
        header(column, cx).is_some_and(|header: Bounds<Pixels>| {
            header.left() >= name.right() && header.right() <= right
        })
    }

    #[gpui::test]
    fn show_all_sorts_by_the_value_of_each_list_with_its_column_in_view(cx: &mut TestAppContext) {
        let (page, cx) = show(cx);
        assert!(!is_in_view(ProcessColumn::Upload, cx));

        // Also from right to left, and in every view.
        let there_and_back = (0..RESOURCES.len()).chain((0..RESOURCES.len()).rev());
        for (index, view) in there_and_back.zip(ProcessView::ALL.into_iter().cycle()) {
            let column = RESOURCES[index].0.column();
            page.update(cx, |page, cx| page.set_view(view, cx));
            show_all_by(column, &page, cx);

            let names = page.read_with(cx, |page, cx| page.names(cx));
            assert_eq!(names[..3], largest_users(index), "{column:?} in {view:?}");
            assert_eq!(names.last().unwrap(), "hidden", "{column:?} in {view:?}");
            assert!(is_in_view(column, cx), "{column:?}");
            page.read_with(cx, |page, cx| {
                let rows = page.table.read(cx).delegate();
                assert_eq!(rows.view, view);
                for (index, other) in ProcessColumn::ALL.into_iter().enumerate() {
                    let sort = if other == column {
                        ColumnSort::Descending
                    } else {
                        ColumnSort::Default
                    };
                    assert_eq!(rows.column(index, cx).sort, Some(sort), "{other:?}");
                }
            });
        }
    }

    #[gpui::test]
    fn show_all_keeps_the_width_the_user_gave_a_column(cx: &mut TestAppContext) {
        let (page, cx) = show(cx);
        let width = |cx: &mut VisualTestContext| {
            page.read_with(cx, |page, cx| page.table.read(cx).col_width(0).unwrap())
        };
        let first = width(cx);
        // The handle is on the right side of the header's cell, after the
        // space around the page.
        let header = cx.debug_bounds(ProcessColumn::Name.name()).unwrap();
        let handle = point(px(24.) + first - px(2.), header.center().y);
        let none = Modifiers::default();
        cx.simulate_mouse_down(handle, MouseButton::Left, none);
        for moved in [10., 40.] {
            let to = handle + point(px(moved), px(0.));
            cx.simulate_mouse_move(to, MouseButton::Left, none);
        }
        cx.simulate_mouse_up(handle, MouseButton::Left, none);
        let wider = width(cx);
        assert!(wider > first, "{wider:?} after {first:?}");

        show_all_by(ProcessColumn::Upload, &page, cx);

        assert_eq!(width(cx), wider);
        assert!(is_in_view(ProcessColumn::Upload, cx));
    }

    #[gpui::test]
    fn show_all_clears_the_search_and_keeps_what_the_user_set(cx: &mut TestAppContext) {
        let (page, cx) = show(cx);
        cx.update(|window, cx| {
            settings::update(cx, |settings: &mut Settings| {
                settings.processes_page_hides_system_processes = true;
            });
            page.update(cx, |page, cx| {
                page.set_view(ProcessView::Flat, cx);
                page.focus_search(window, cx);
            });
        });
        cx.simulate_input("idle");
        cx.run_until_parked();
        page.update(cx, |page, cx| {
            assert_eq!(page.names(cx).len(), 100);
            page.table.update(cx, |table, cx| {
                table.set_selected_row(90, cx);
                table.scroll_to_row(90, cx);
            });
        });
        cx.run_until_parked();

        show_all_by(ProcessColumn::Memory, &page, cx);

        page.read_with(cx, |page, cx| {
            assert_eq!(page.search.read(cx).value(), "");
            assert_eq!(page.names(cx).len(), 104);
            let table = page.table.read(cx);
            assert_eq!(table.selected_row(), None);
            assert_eq!(table.visible_range().rows().start, 0);
            assert_eq!(table.delegate().view, ProcessView::Flat);
            assert!(table.delegate().hide_system_processes);
        });
    }
}
