//! The Processes page: every running Process in a flat table, sortable by any
//! column and searchable by name or PID.

use chibechi_core::{
    Process, ProcessColumn, ProcessSort, SortOrder, Unavailable, Value, process_rows,
};
use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Sizable, h_flex,
    input::{Input, InputEvent, InputState},
    table::{Column, ColumnSort, DataTable, TableDelegate, TableState},
    v_flex,
};

use crate::metric_view::plain_words_tooltip;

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
    /// Where the Processes on show come from, when not the newest Sample.
    note: Option<SharedString>,
    _search_changed: Subscription,
}

impl ProcessesPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search by name or PID"));
        let table = cx.new(|cx| {
            TableState::new(ProcessTable::default(), window, cx)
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
        Self {
            search,
            table,
            note: None,
            _search_changed: search_changed,
        }
    }

    /// Shows the Processes of the newest Sample, or why they are unavailable.
    pub fn show(&mut self, processes: Result<&[Process], Unavailable>, cx: &mut Context<Self>) {
        let processes = processes
            .map(<[Process]>::to_vec)
            .map_err(|reason| reason.text().into());
        self.set(None, processes, cx);
    }

    /// Shows the Processes History saved for one minute, and that minute
    /// (`saved`), or why there are none.
    pub fn show_saved(
        &mut self,
        saved: Result<(String, &[Process]), String>,
        cx: &mut Context<Self>,
    ) {
        match saved {
            Ok((minute, processes)) => {
                let note = format!(
                    "From History: the Processes that used the most of each resource in the \
                     minute of {minute}, with their averages over that minute."
                );
                self.set(Some(note.into()), Ok(processes.to_vec()), cx);
            }
            Err(why) => self.set(None, Err(why.into()), cx),
        }
    }

    fn set(
        &mut self,
        note: Option<SharedString>,
        processes: Result<Vec<Process>, SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.note = note;
        self.table.update(cx, |table, cx| {
            update_rows(table, cx, |rows| rows.processes = processes);
        });
        cx.notify();
    }
}

impl Render for ProcessesPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.table.read(cx).delegate();
        let (count, body) = match &rows.processes {
            Ok(processes) => {
                let count = if rows.search.trim().is_empty() {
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
                    .justify_between()
                    .gap_4()
                    .child(div().text_2xl().child("Processes"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(count),
                    ),
            )
            .children(self.note.clone().map(|note| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(note)
            }))
            .child(
                Input::new(&self.search)
                    .prefix(Icon::new(IconName::Search).small())
                    .cleanable(true)
                    .max_w(px(320.)),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// The rows of the table, and how they are searched and sorted.
struct ProcessTable {
    /// Every Process on show, or why the list is unavailable.
    processes: Result<Vec<Process>, SharedString>,
    search: String,
    sort: ProcessSort,
    /// The Processes the table shows, in order.
    rows: Vec<Process>,
}

impl Default for ProcessTable {
    fn default() -> Self {
        Self {
            processes: Err(Unavailable::NeedsEarlierSample.text().into()),
            search: String::new(),
            sort: FIRST_SORT,
            rows: Vec::new(),
        }
    }
}

/// Changes what the table shows with `change`, then keeps the selection on
/// the same Process, wherever its row moves, while it is still shown.
fn update_rows(
    table: &mut TableState<ProcessTable>,
    cx: &mut Context<TableState<ProcessTable>>,
    change: impl FnOnce(&mut ProcessTable),
) {
    let rows = &table.delegate().rows;
    let selected = table
        .selected_row()
        .and_then(|row| rows.get(row))
        .map(|process| process.pid);

    let delegate = table.delegate_mut();
    change(delegate);
    delegate.rows = match &delegate.processes {
        Ok(processes) => process_rows(processes, &delegate.search, delegate.sort)
            .into_iter()
            .cloned()
            .collect(),
        Err(_) => Vec::new(),
    };

    if let Some(pid) = selected {
        match table
            .delegate()
            .rows
            .iter()
            .position(|process| process.pid == pid)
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
        let text = self
            .rows
            .get(row_ix)
            .map(|process| ProcessColumn::ALL[col_ix].text(process));
        match text {
            Some(Value::Available(text)) => div().truncate().child(text).into_any_element(),
            // Too long for a cell: the reason is in the tooltip.
            Some(Value::Unavailable(reason)) => div()
                .id(("unavailable", col_ix))
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .child("Unavailable")
                .tooltip(plain_words_tooltip(reason.text()))
                .into_any_element(),
            None => div().into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let text = match ProcessColumn::ALL[col_ix].text(self.rows.get(row_ix)?) {
            Value::Available(text) => text,
            Value::Unavailable(reason) => reason.text(),
        };
        Some(text.into())
    }
}
