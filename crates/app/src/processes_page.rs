//! The Processes page: every running Process in a flat table, sortable by any
//! column and searchable by name or PID, with System Processes optionally
//! hidden and Process Actions for the selected Process.

use chibechi_core::{
    ActionReport, Process, ProcessColumn, ProcessSort, SortOrder, Unavailable, Value, process_rows,
    without_system_processes,
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Sizable, h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    table::{Column, ColumnSort, DataTable, TableDelegate, TableState},
    tag::Tag,
    v_flex,
};

use crate::metric_view::plain_words_tooltip;
use crate::process_actions::{self, RunAction};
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

/// The Processes page. It keeps its search, sort, scroll position and
/// selection while the user is on other pages.
pub struct ProcessesPage {
    search: Entity<InputState>,
    table: Entity<TableState<ProcessTable>>,
    /// The newest Process Action the user ran, and its result.
    last_action: Option<ActionReport>,
    _search_changed: Subscription,
    _table_changed: Subscription,
    _settings_changed: Subscription,
}

impl EventEmitter<RunAction> for ProcessesPage {}

impl ProcessesPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search by name or PID"));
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
                    update_rows(table, cx, |rows| rows.search = text);
                });
            }
        });
        // The action bar follows the selected row.
        let table_changed = cx.observe(&table, |_, _, cx| cx.notify());
        let settings_changed = settings::observe(cx, |this, cx| {
            let hide = settings::get(cx).processes_page_hides_system_processes;
            this.table.update(cx, |table, cx| {
                update_rows(table, cx, |rows| rows.hide_system_processes = hide);
            });
        });
        Self {
            search,
            table,
            last_action: None,
            _search_changed: search_changed,
            _table_changed: table_changed,
            _settings_changed: settings_changed,
        }
    }

    /// Shows the Processes of the newest Sample, or why they are unavailable.
    pub fn show(&mut self, processes: Result<&[Process], Unavailable>, cx: &mut Context<Self>) {
        let processes = processes.map(<[Process]>::to_vec);
        self.table.update(cx, |table, cx| {
            update_rows(table, cx, |rows| rows.processes = processes);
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

impl Render for ProcessesPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let table = self.table.read(cx);
        let rows = table.delegate();
        let selected = table.selected_row().and_then(|row| rows.rows.get(row));
        let action_bar = process_actions::action_bar(selected, &cx.weak_entity(), cx);
        let (count, body) = match &rows.processes {
            Ok(processes) => {
                let count = if rows.search.trim().is_empty() && !rows.hide_system_processes {
                    format!("{} Processes", processes.len())
                } else {
                    format!("{} of {} Processes", rows.rows.len(), processes.len())
                };
                let table = DataTable::new(&self.table)
                    .stripe(true)
                    .small()
                    .accessibility_label("Processes");
                (count, table.into_any_element())
            }
            Err(reason) => (String::new(), div().child(reason.text()).into_any_element()),
        };

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .gap_4()
                    .child(div().text_2xl().child("Processes"))
                    .child(
                        h_flex()
                            .gap_4()
                            .child(
                                Switch::new("hide-system-processes")
                                    .small()
                                    .label("Hide System Processes")
                                    .tooltip(
                                        "Hides the Processes that run programs shipped with \
                                         macOS, so your own Apps stand out.",
                                    )
                                    .checked(rows.hide_system_processes)
                                    .on_change(|on, _, cx| {
                                        settings::update(cx, |settings| {
                                            settings.processes_page_hides_system_processes = *on;
                                        });
                                    }),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(count),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_start()
                    .gap_4()
                    .child(
                        Input::new(&self.search)
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true)
                            .max_w(px(320.)),
                    )
                    .child(action_bar),
            )
            .children(
                self.last_action
                    .as_ref()
                    .map(|report| process_actions::result_line(report, cx)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// The rows of the table, and how they are searched, filtered and sorted.
struct ProcessTable {
    /// Every Process of the newest Sample, or why the list is unavailable.
    processes: Result<Vec<Process>, Unavailable>,
    search: String,
    /// Whether System Processes are left out of the rows.
    hide_system_processes: bool,
    sort: ProcessSort,
    /// The Processes the table shows, in order.
    rows: Vec<Process>,
}

impl Default for ProcessTable {
    fn default() -> Self {
        Self {
            processes: Err(Unavailable::NeedsEarlierSample),
            search: String::new(),
            hide_system_processes: false,
            sort: FIRST_SORT,
            rows: Vec::new(),
        }
    }
}

/// Changes what the table shows with `change`, then keeps the selection on
/// the same Process, wherever its row moves, while it is still shown. The
/// action bar acts on the selection, so a new Process that got the same PID
/// is never selected in its place.
fn update_rows(
    table: &mut TableState<ProcessTable>,
    cx: &mut Context<TableState<ProcessTable>>,
    change: impl FnOnce(&mut ProcessTable),
) {
    let rows = &table.delegate().rows;
    let selected = table.selected_row().and_then(|row| rows.get(row)).cloned();

    let delegate = table.delegate_mut();
    change(delegate);
    delegate.rows = match &delegate.processes {
        Ok(processes) => {
            let rows = process_rows(processes, &delegate.search, delegate.sort);
            let rows = if delegate.hide_system_processes {
                without_system_processes(rows)
            } else {
                rows
            };
            rows.into_iter().cloned().collect()
        }
        Err(_) => Vec::new(),
    };

    if let Some(selected) = selected {
        match table
            .delegate()
            .rows
            .iter()
            .position(|process| process.is_same_process(&selected))
        {
            Some(row) => table.set_selected_row(row, cx),
            None => table.clear_selection(cx),
        }
    }
    cx.notify();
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
            ProcessColumn::Name => 220.,
            ProcessColumn::Cpu | ProcessColumn::Threads | ProcessColumn::Pid => 80.,
            ProcessColumn::Memory => 100.,
            ProcessColumn::User => 130.,
            ProcessColumn::SystemProcess | ProcessColumn::ProtectedProcess => 130.,
            ProcessColumn::Path => 480.,
        };
        let numeric = matches!(
            column,
            ProcessColumn::Cpu
                | ProcessColumn::Memory
                | ProcessColumn::Threads
                | ProcessColumn::Pid
        );
        Column::new(column.name(), column.name())
            .width(px(width))
            .sort(if column == FIRST_SORT.column {
                ColumnSort::Descending
            } else {
                ColumnSort::Default
            })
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
        let Some(process) = self.rows.get(row_ix) else {
            return div().into_any_element();
        };
        let column = ProcessColumn::ALL[col_ix];
        match column.text(process) {
            Value::Available(text) if column == ProcessColumn::Name && is_suspended(process) => {
                h_flex()
                    .gap_1()
                    .child(div().min_w_0().truncate().child(text))
                    .child(Tag::warning().xsmall().child("Suspended"))
                    .into_any_element()
            }
            Value::Available(text) => div().truncate().child(text).into_any_element(),
            // Too long for a cell: the reason is in the tooltip.
            Value::Unavailable(reason) => div()
                .id(("unavailable", col_ix))
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .child("Unavailable")
                .tooltip(plain_words_tooltip(reason.text()))
                .into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let process = self.rows.get(row_ix)?;
        let column = ProcessColumn::ALL[col_ix];
        let text = match column.text(process) {
            Value::Available(text) if column == ProcessColumn::Name && is_suspended(process) => {
                format!("{text}, Suspended")
            }
            Value::Available(text) => text,
            Value::Unavailable(reason) => reason.text(),
        };
        Some(text.into())
    }
}

fn is_suspended(process: &Process) -> bool {
    process.suspended == Value::Available(true)
}
