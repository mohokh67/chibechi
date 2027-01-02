//! Process Detail: the deep view of one Process. It opens in place of the
//! page from a Processes table row, a top list or its own parent/child
//! tree, and ChiBeChi reads it only while it shows, for that one Process.

use std::rc::Rc;

use chibechi_core::{
    ActionReport, DataMode, DetailFields, OpenFile, PROCESS_COMPRESSED_MEMORY,
    PROCESS_CONTEXT_SWITCHES, PROCESS_CPU, PROCESS_DOWNLOAD, PROCESS_FOOTPRINT,
    PROCESS_PAGE_FAULTS, PROCESS_RESIDENT_MEMORY, PROCESS_THREADS, PROCESS_UPLOAD, Ports, Process,
    ProcessColumn, ProcessDetail, Subject, THREAD_CPU, TableRow, Thread, Unavailable, Value,
};
use gpui::{
    AnyElement, App, Context, EventEmitter, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollStrategy, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder, px, uniform_list,
};
use gpui_component::{
    ActiveTheme, IconName, Selectable, Sizable, StyledExt,
    button::{Button, ButtonGroup, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    v_flex,
};

use crate::app_icon;
use crate::keyboard;
use crate::limited_mode;
use crate::main_window::update_main_window;
use crate::metric_view::{plain_words_tooltip, value_row};
use crate::palette::open_to_network_row;
use crate::ports_page::{CUT_SHORT, PortColumn, Row, hidden_ports_note};
use crate::process_actions::{self, RunAction};
use crate::row_notes::RowNotes;
use crate::surface::{card_title, section_title};

/// How far each level of the parent/child tree is indented.
const INDENT: f32 = 16.;

/// The most Processes the tree shows under the open one. launchd alone
/// starts hundreds; the Tree view of the Processes page shows them all.
const TREE_ROWS: usize = 200;

/// Opens Process Detail of `process` in place of the page. Every page opens
/// it this way from a click, so it works the same from any of them.
pub fn open(process: &Process, window: &mut Window, cx: &mut App) {
    let process = process.clone();
    update_main_window(window, cx, |main_window, window, cx| {
        main_window.open_detail(process, cx);
        main_window.focus_page(window, cx);
    });
}

/// Closes Process Detail, so ChiBeChi stops reading it, and shows the page
/// again, with the focus back in its table if it has one.
fn close(window: &mut Window, cx: &mut App) {
    update_main_window(window, cx, |main_window, window, cx| {
        main_window.close_detail(cx);
        main_window.focus_page(window, cx);
    });
}

/// A part of Process Detail, which the user picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Overview,
    Threads,
    OpenFiles,
    Network,
    Environment,
}

impl Section {
    const ALL: [Section; 5] = [
        Section::Overview,
        Section::Threads,
        Section::OpenFiles,
        Section::Network,
        Section::Environment,
    ];

    fn name(self) -> &'static str {
        match self {
            Section::Overview => "Overview",
            Section::Threads => "Threads",
            Section::OpenFiles => "Open Files",
            Section::Network => "Network",
            Section::Environment => "Environment",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Section::Overview => {
                "The command line, the Processes around this one, its memory and its counters."
            }
            Section::Threads => "Each line of work inside the Process, the busiest first.",
            Section::OpenFiles => "Every file, folder, pipe and socket the Process has open.",
            Section::Network => {
                "How fast the Process downloads and uploads, the ports where it waits for \
                 others to connect, and its open Connections, live."
            }
            Section::Environment => {
                "The settings the Process got from the Process that started it."
            }
        }
    }
}

/// A list of Process Detail, by its name.
#[derive(Debug, Clone, Copy)]
enum List {
    Threads,
    OpenFiles,
    ListeningPorts,
    Connections,
    Environment,
}

impl List {
    const COUNT: usize = 5;

    fn name(self) -> &'static str {
        match self {
            List::Threads => "Threads",
            List::OpenFiles => "Open Files",
            List::ListeningPorts => "Listening Ports",
            List::Connections => "Connections",
            List::Environment => "Environment",
        }
    }
}

/// Where the keyboard is in a [`List`]. The selected line is a place in the
/// list, not one thread or port: nothing acts on it, it only shows its notes
/// and scrolls the list.
#[derive(Default)]
struct Lines {
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
}

/// Process Detail of the open Process, while one is open.
pub struct ProcessDetailPage {
    /// The Process as the user picked it, or `None` while Process Detail is
    /// closed. Its PID and PID version name it, never its PID alone.
    process: Option<Process>,
    /// What ChiBeChi read for it last, or `None` once it no longer runs.
    detail: Option<ProcessDetail>,
    /// Whether the Helper is in use now, which decides whether a value that
    /// needs it links to the install step, and what the note on missing
    /// ports says.
    mode: DataMode,
    section: Section,
    /// Whether the user asked to see the environment variables, which can
    /// hold passwords and keys.
    environment_shown: bool,
    /// The place in each list, by `List as usize`.
    lines: [Lines; List::COUNT],
    /// The newest Process Action on this Process, and its result.
    last_action: Option<ActionReport>,
}

impl EventEmitter<RunAction> for ProcessDetailPage {}

impl ProcessDetailPage {
    pub fn new() -> Self {
        Self {
            process: None,
            detail: None,
            mode: DataMode::LimitedMode,
            section: Section::Overview,
            environment_shown: false,
            lines: Default::default(),
            last_action: None,
        }
    }

    /// The Process whose Process Detail is open, if one is.
    pub fn process(&self) -> Option<&Process> {
        self.process.as_ref()
    }

    /// Whether the open Process Detail shows its network part: its download
    /// and upload speed, Listening Ports and Connections, which each Sample
    /// reads only while they show.
    pub fn shows_network(&self) -> bool {
        self.process.is_some() && self.section == Section::Network
    }

    /// Opens the detail of `process`, on its overview. MainWindow reads it.
    pub fn open(&mut self, process: Process, cx: &mut Context<Self>) {
        *self = Self {
            process: Some(process),
            ..Self::new()
        };
        cx.notify();
    }

    /// Closes the detail and forgets what was read for it.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        *self = Self::new();
        cx.notify();
    }

    /// Shows what ChiBeChi read for the open Process, or that it no longer
    /// runs, and the `mode` ChiBeChi runs in.
    pub fn show(&mut self, detail: Option<ProcessDetail>, mode: DataMode, cx: &mut Context<Self>) {
        self.detail = detail;
        self.mode = mode;
        cx.notify();
    }

    /// Shows the result of the newest Process Action, when it was for this
    /// Process.
    pub fn show_last_action(&mut self, report: Option<&ActionReport>, cx: &mut Context<Self>) {
        let Some(process) = &self.process else {
            return;
        };
        let report =
            report.filter(|report| report.subject.is_same(&Subject::Process(process.clone())));
        if self.last_action.as_ref() != report {
            self.last_action = report.cloned();
            cx.notify();
        }
    }
}

impl Render for ProcessDetailPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(picked) = &self.process else {
            return div().into_any_element();
        };
        let process = self
            .detail
            .as_ref()
            .map_or(picked, |detail| &detail.process);
        let app_bundle = self
            .detail
            .as_ref()
            .and_then(|detail| detail.app_bundle.as_deref());
        // Nothing to act on once it no longer runs.
        let subject = self
            .detail
            .as_ref()
            .map(|detail| Subject::Process(detail.process.clone()));
        let header = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("back")
                            .outline()
                            .small()
                            .icon(IconName::ArrowLeft)
                            .label("Back")
                            .tooltip("Closes Process Detail and shows the page again.")
                            .on_click(|_, window, cx| close(window, cx)),
                    )
                    .children(app_icon::for_title(app_bundle))
                    .child(section_title(title(process)).min_w_0().truncate()),
            )
            .child(process_actions::action_bar(
                subject.as_ref(),
                &cx.weak_entity(),
                cx,
            ));

        let body = match &self.detail {
            None => div()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "This Process is no longer running, or it now runs another program. Its PID \
                     may belong to another Process by now, so ChiBeChi shows nothing more about \
                     it.",
                )
                .into_any_element(),
            Some(detail) => {
                let sections = ButtonGroup::new("detail-sections")
                    .small()
                    .children(Section::ALL.map(|section| {
                        Button::new(section.name())
                            .label(section.name())
                            .tooltip(section.summary())
                            .selected(section == self.section)
                    }))
                    .on_click(cx.listener(|page, clicked: &Vec<usize>, _, cx| {
                        if let Some(&section) = clicked.first().and_then(|&ix| Section::ALL.get(ix))
                        {
                            page.section = section;
                            cx.notify();
                        }
                    }));
                let content = match self.section {
                    Section::Overview => overview(detail, self.mode, cx),
                    Section::Threads => self.threads(&detail.fields.threads, cx),
                    Section::OpenFiles => self.open_files(&detail.fields.open_files, cx),
                    Section::Network => v_flex()
                        .size_full()
                        .gap_4()
                        .child(speeds(&detail.process, self.mode, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .child(self.network(&detail.network, cx)),
                        )
                        .into_any_element(),
                    Section::Environment => self.environment(&detail.fields, cx),
                };
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .children(helper_notice(&detail.fields, self.mode, cx))
                    .child(sections)
                    .child(div().flex_1().min_h_0().child(content))
                    .into_any_element()
            }
        };

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(header)
            .children(
                self.last_action
                    .as_ref()
                    .map(|report| process_actions::result_line(report, cx)),
            )
            .child(body)
            .into_any_element()
    }
}

impl ProcessDetailPage {
    /// The environment variables, only once the user asks for them.
    fn environment(&self, fields: &DetailFields, cx: &mut Context<Self>) -> AnyElement {
        let variables = match &fields.environment {
            Value::Available(environment) => environment,
            Value::Unavailable(reason) => return unavailable(reason, cx),
        };
        let toggle = Button::new("show-environment")
            .small()
            .outline()
            .label(if self.environment_shown {
                "Hide environment variables"
            } else {
                "Show environment variables"
            })
            .on_click(cx.listener(|page, _, _, cx| {
                page.environment_shown = !page.environment_shown;
                cx.notify();
            }));
        let notice = div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(
                "Environment variables can hold passwords and keys. ChiBeChi shows them only \
                 here, when you ask, and never saves them.",
            );
        let list = self.environment_shown.then(|| {
            let variables: Rc<[String]> = variables.0.clone().into();
            let font = cx.theme().mono_font_family.clone();
            self.list(
                List::Environment,
                Vec::new(),
                variables.len(),
                |_| RowNotes::default(),
                move |index, _| {
                    div()
                        .h(px(24.))
                        .truncate()
                        .font_family(font.clone())
                        .child(variables[index].clone())
                },
                cx,
            )
        });
        v_flex()
            .size_full()
            .gap_3()
            .child(notice)
            .child(div().child(toggle))
            .children(list.map(|list| div().flex_1().min_h_0().child(list)))
            .into_any_element()
    }

    /// The list `list` of `count` lines that `line` draws, under a header
    /// with the name, width (`None` for the rest of the line) and hover text
    /// of each column. It is a Tab stop: the arrow keys select a line, and
    /// the `notes` of the selected one show below.
    fn list<L: IntoElement + Styled>(
        &self,
        list: List,
        columns: Vec<(&'static str, Option<f32>, &'static str)>,
        count: usize,
        notes: impl Fn(usize) -> RowNotes,
        line: impl Fn(usize, &App) -> L + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Lines { selected, scroll } = &self.lines[list as usize];
        // The list may be shorter by now.
        let selected = selected.filter(|&selected| selected < count);
        let header = (!columns.is_empty()).then(|| {
            h_flex()
                .gap_4()
                .pb_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .children(columns.into_iter().map(|(name, width, summary)| {
                    div()
                        .id(name)
                        .map(|cell| match width {
                            Some(width) => cell.flex_none().w(px(width)),
                            None => cell.flex_1().min_w_0(),
                        })
                        .child(name)
                        .tooltip(plain_words_tooltip(summary))
                }))
        });
        let lines = uniform_list("lines", count, move |range, _, cx| {
            range
                .map(|index| {
                    let line = line(index, cx);
                    if selected == Some(index) {
                        line.bg(cx.theme().table_active)
                    } else {
                        line
                    }
                })
                .collect()
        })
        .track_scroll(scroll);
        let page = cx.weak_entity();
        let content = v_flex()
            .id(list.name())
            .size_full()
            .gap_1()
            .children(header)
            .child(lines.flex_1())
            .children(selected.and_then(|selected| notes(selected).render(cx)));
        keyboard::steps(content, selected, count, move |index, _, cx| {
            // The page is gone only when its window has closed.
            let _ = page.update(cx, |page, cx| {
                let lines = &mut page.lines[list as usize];
                lines.selected = Some(index);
                lines.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                cx.notify();
            });
        })
        .into_any_element()
    }

    /// Every thread, the busiest first.
    fn threads(&self, threads: &Value<Vec<Thread>>, cx: &Context<Self>) -> AnyElement {
        let threads: Rc<[Thread]> = match threads {
            Value::Available(threads) => threads.clone().into(),
            Value::Unavailable(reason) => return unavailable(reason, cx),
        };
        let columns = vec![
            (
                "Thread",
                None,
                "The name the program gave the thread, if any.",
            ),
            (
                "ID",
                Some(120.),
                "The number macOS gives the thread, which no other thread on this Mac has.",
            ),
            (THREAD_CPU.name, Some(80.), THREAD_CPU.summary),
        ];
        let notes = |index: usize| match &threads[index].cpu_percent {
            Value::Available(_) => RowNotes::default(),
            Value::Unavailable(reason) => [(THREAD_CPU.name, reason.to_string())]
                .into_iter()
                .collect(),
        };
        let lines = threads.clone();
        let line = move |index: usize, cx: &App| {
            let thread = &lines[index];
            let muted = cx.theme().muted_foreground;
            let name = if thread.name.is_empty() {
                div().text_color(muted).child("No name")
            } else {
                div().child(thread.name.clone())
            };
            let cpu = match &thread.cpu_percent {
                Value::Available(_) => THREAD_CPU.format(&thread.cpu_percent).into_any_element(),
                // Too long for the column: the reason is in the tooltip.
                Value::Unavailable(reason) => div()
                    .id(("thread-cpu", index))
                    .text_color(muted)
                    .child("Unavailable")
                    .tooltip(plain_words_tooltip(reason.text()))
                    .into_any_element(),
            };
            h_flex()
                .h(px(24.))
                .gap_4()
                .child(name.flex_1().min_w_0().truncate())
                .child(div().flex_none().w(px(120.)).child(thread.id.to_string()))
                .child(div().flex_none().w(px(80.)).child(cpu))
        };
        self.list(List::Threads, columns, threads.len(), notes, line, cx)
    }

    /// Every open file, folder, pipe and socket, by descriptor.
    fn open_files(&self, files: &Value<Vec<OpenFile>>, cx: &Context<Self>) -> AnyElement {
        let files: Rc<[OpenFile]> = match files {
            Value::Available(files) => files.clone().into(),
            Value::Unavailable(reason) => return unavailable(reason, cx),
        };
        let columns = vec![
            (
                "Descriptor",
                Some(90.),
                "The number the Process uses for it, such as 1 for its output.",
            ),
            (
                "Kind",
                Some(100.),
                "A file, folder or device; a pipe; a socket; or an event queue.",
            ),
            (
                "Path",
                None,
                "Where it is on disk, for a file, folder or device.",
            ),
        ];
        let count = files.len();
        let line = move |index: usize, _: &App| {
            let file = &files[index];
            h_flex()
                .h(px(24.))
                .gap_4()
                .child(
                    div()
                        .flex_none()
                        .w(px(90.))
                        .child(file.descriptor.to_string()),
                )
                .child(div().flex_none().w(px(100.)).child(file.kind.name()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(file.path.clone().unwrap_or_default()),
                )
        };
        self.list(
            List::OpenFiles,
            columns,
            count,
            |_| RowNotes::default(),
            line,
            cx,
        )
    }

    /// The Listening Ports and Connections of the Process, as the newest Sample
    /// saw them.
    fn network(&self, network: &Value<Ports>, cx: &Context<Self>) -> AnyElement {
        let ports = match network {
            Value::Available(ports) => ports,
            Value::Unavailable(Unavailable::NeedsEarlierSample) => {
                return div()
                    .text_color(cx.theme().muted_foreground)
                    .child("Reading the socket list.")
                    .into_any_element();
            }
            Value::Unavailable(reason) => {
                return v_flex()
                    .gap_2()
                    .child(unavailable(reason, cx))
                    .children(hidden_ports_note(reason, self.mode).map(|note| {
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .debug_selector(|| note.into())
                            .child(note)
                    }))
                    .into_any_element();
            }
        };
        v_flex()
            .size_full()
            .gap_4()
            .when(ports.cut_short, |part| {
                part.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(CUT_SHORT),
                )
            })
            .child(
                self.port_list(
                    List::ListeningPorts,
                    "This Process waits for no connections.",
                    LISTENING_COLUMNS,
                    ports
                        .listening_ports
                        .iter()
                        .cloned()
                        .map(Row::Listening)
                        .collect(),
                    cx,
                ),
            )
            .child(
                self.port_list(
                    List::Connections,
                    "This Process has no open Connections.",
                    CONNECTION_COLUMNS,
                    ports
                        .connections
                        .iter()
                        .cloned()
                        .map(Row::Connection)
                        .collect(),
                    cx,
                ),
            )
            .into_any_element()
    }

    /// One list of the network section, under its name, or `empty` when it
    /// has no rows. A Listening Port open to the network stands out, as on the
    /// Ports page.
    fn port_list(
        &self,
        list: List,
        empty: &'static str,
        columns: &'static [PortColumn],
        rows: Vec<Row>,
        cx: &Context<Self>,
    ) -> AnyElement {
        if rows.is_empty() {
            return v_flex()
                .gap_1()
                .child(card_title(list.name()))
                .child(div().text_color(cx.theme().muted_foreground).child(empty))
                .into_any_element();
        }
        let header = columns
            .iter()
            .map(|column| (column.name(), Some(column.width()), column.summary()))
            .collect();
        let rows: Rc<[Row]> = rows.into();
        let lines = rows.clone();
        let line = move |index: usize, cx: &App| {
            let row = &lines[index];
            h_flex()
                .h(px(24.))
                .gap_4()
                .when(row.is_open_to_network(), |line| {
                    line.bg(open_to_network_row(cx.theme()))
                })
                .children(columns.iter().map(|&column| {
                    div()
                        .flex_none()
                        .w(px(column.width()))
                        .child(row.cell_element(column, index, cx))
                }))
        };
        let notes = |index: usize| rows[index].notes(columns);
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(card_title(list.name()))
            .child(self.list(list, header, rows.len(), notes, line, cx))
            .into_any_element()
    }
}

/// How fast `process` downloads and uploads.
fn speeds(process: &Process, mode: DataMode, cx: &App) -> impl IntoElement {
    v_flex()
        .max_w(px(480.))
        .gap_2()
        .child(value_row(
            &PROCESS_DOWNLOAD,
            &process.download_bytes_per_second,
            mode,
            cx,
        ))
        .child(value_row(
            &PROCESS_UPLOAD,
            &process.upload_bytes_per_second,
            mode,
            cx,
        ))
}

/// The columns of the Listening Ports of one Process: the Ports page's,
/// without the owner.
const LISTENING_COLUMNS: &[PortColumn] = &[
    PortColumn::Port,
    PortColumn::Protocol,
    PortColumn::Address,
    PortColumn::Exposure,
    PortColumn::State,
];

/// The columns of the Connections of one Process.
const CONNECTION_COLUMNS: &[PortColumn] = &[
    PortColumn::LocalPort,
    PortColumn::Protocol,
    PortColumn::RemoteAddress,
    PortColumn::State,
    PortColumn::BytesIn,
    PortColumn::BytesOut,
    PortColumn::OpenSince,
];

/// Says that macOS hides part of the Process until the Helper is installed,
/// with the link that installs it. Not with the Helper in use: installing it
/// again would not fill what it does not give.
fn helper_notice(fields: &DetailFields, mode: DataMode, cx: &App) -> Option<AnyElement> {
    if mode != DataMode::LimitedMode || !fields.needs_helper() {
        return None;
    }
    let notice = h_flex()
        .gap_3()
        .p_3()
        .border_1()
        .border_color(cx.theme().warning)
        .rounded(cx.theme().radius)
        .text_sm()
        .child(div().min_w_0().child(
            "macOS shows ChiBeChi only part of this Process. The parts marked \"needs the \
             Helper\" show once the Helper is installed.",
        ))
        .child(limited_mode::install_link("install-helper", "Install Helper").small());
    Some(notice.into_any_element())
}

/// How Process Detail names a Process, such as "zsh (PID 4120)".
fn title(process: &Process) -> String {
    format!("{} (PID {})", process.name, process.pid)
}

/// What a section or field shows when it is unavailable, such as
/// "Unavailable: needs the Helper".
fn unavailable(reason: &Unavailable, cx: &App) -> AnyElement {
    div()
        .text_color(cx.theme().muted_foreground)
        .child(reason.text())
        .into_any_element()
}

/// One labeled fact, such as "User: alice".
fn fact(label: &'static str, value: Value<String>, cx: &App) -> impl IntoElement {
    let value = match value {
        Value::Available(text) => div().min_w_0().child(text).into_any_element(),
        Value::Unavailable(reason) => unavailable(&reason, cx),
    };
    h_flex()
        .items_start()
        .gap_4()
        .child(
            div()
                .flex_none()
                .w(px(120.))
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(value)
}

/// The command line, the parent/child tree, the memory breakdown and the
/// counters.
fn overview(detail: &ProcessDetail, mode: DataMode, cx: &App) -> AnyElement {
    let process = &detail.process;
    let fields = &detail.fields;
    let command_line = match fields.command_line_text() {
        Value::Available(text) => div()
            .font_family(cx.theme().mono_font_family.clone())
            .child(text)
            .into_any_element(),
        Value::Unavailable(reason) => unavailable(&reason, cx),
    };
    let numbers = |rows: Vec<AnyElement>| v_flex().max_w(px(480.)).gap_2().children(rows);

    v_flex()
        .id("overview")
        .size_full()
        .gap_5()
        .child(
            v_flex()
                .gap_2()
                .child(fact("User", Value::Available(process.user.clone()), cx))
                .child(fact("PID", Value::Available(process.pid.to_string()), cx))
                .child(fact("Path", process.path.clone(), cx)),
        )
        .child(
            v_flex()
                .gap_2()
                .child(card_title("Command line"))
                .child(command_line),
        )
        .child(
            v_flex()
                .gap_1()
                .child(card_title("Parent and child Processes"))
                .child(tree(detail, cx)),
        )
        .child(
            v_flex()
                .gap_2()
                .child(card_title("Memory"))
                .child(numbers(vec![
                    value_row(&PROCESS_FOOTPRINT, &fields.memory.footprint_bytes, mode, cx)
                        .into_any_element(),
                    value_row(
                        &PROCESS_RESIDENT_MEMORY,
                        &fields.memory.resident_bytes,
                        mode,
                        cx,
                    )
                    .into_any_element(),
                    value_row(
                        &PROCESS_COMPRESSED_MEMORY,
                        &fields.memory.compressed_bytes,
                        mode,
                        cx,
                    )
                    .into_any_element(),
                ]))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            "macOS gives the sizes of a Process's memory, not a map of where it \
                             is.",
                        ),
                ),
        )
        .child(
            v_flex()
                .gap_2()
                .child(card_title("Activity"))
                .child(numbers(vec![
                    value_row(&PROCESS_CPU, &process.cpu_percent, mode, cx).into_any_element(),
                    value_row(&PROCESS_THREADS, &process.threads, mode, cx).into_any_element(),
                    value_row(&PROCESS_PAGE_FAULTS, &fields.page_faults, mode, cx)
                        .into_any_element(),
                    value_row(
                        &PROCESS_CONTEXT_SWITCHES,
                        &fields.context_switches,
                        mode,
                        cx,
                    )
                    .into_any_element(),
                ]))
                // CPU and threads come from the newest Sample, which keeps an
                // idle Process's earlier read.
                .children(
                    ProcessColumn::Cpu
                        .idle_note(std::slice::from_ref(process))
                        .map(|note| {
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(note)
                        }),
                ),
        )
        .overflow_y_scrollbar()
        .into_any_element()
}

/// The Processes that lead to the open one, the open one, and the Processes
/// under it. A click on another Process opens its detail.
fn tree(detail: &ProcessDetail, cx: &App) -> impl IntoElement {
    let depth = detail.ancestors.len();
    let mut under = Vec::new();
    flatten(&detail.children, depth + 1, &mut under);
    let hidden = under.len().saturating_sub(TREE_ROWS);

    v_flex()
        .items_start()
        .children(
            detail
                .ancestors
                .iter()
                .enumerate()
                .filter_map(|(depth, ancestor)| tree_row(ancestor, depth)),
        )
        .child(
            div()
                .pl(px(INDENT * depth as f32))
                .py_1()
                .font_semibold()
                .child(app_icon::named(
                    detail.app_bundle.as_deref(),
                    title(&detail.process),
                )),
        )
        .children(
            under
                .into_iter()
                .take(TREE_ROWS)
                .filter_map(|(depth, row)| tree_row(row, depth)),
        )
        .when(hidden > 0, |tree| {
            tree.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{hidden} more Processes under it show in the Tree view of the \
                         Processes page."
                    )),
            )
        })
}

/// Each of `rows` and the rows under it, in order, with how deep it is.
fn flatten<'a>(rows: &'a [TableRow], depth: usize, flat: &mut Vec<(usize, &'a TableRow)>) {
    for row in rows {
        flat.push((depth, row));
        flatten(&row.children, depth + 1, flat);
    }
}

/// A Process in the tree, which opens its own detail on a click.
fn tree_row(row: &TableRow, depth: usize) -> Option<impl IntoElement> {
    // Every row of the tree is a Process.
    let Subject::Process(process) = &row.subject else {
        return None;
    };
    let open_process = process.clone();
    let title = title(process);
    Some(
        Button::new(("tree", process.pid))
            .ghost()
            .xsmall()
            .ml(px(INDENT * depth as f32))
            .accessibility_label(title.clone())
            .child(app_icon::named(row.app_bundle.as_deref(), title))
            .tooltip("Opens the Process Detail of this Process.")
            .on_click(move |_, window, cx| open(&open_process, window, cx)),
    )
}

#[cfg(test)]
mod tests {
    use chibechi_core::read_sample_file;
    use gpui::{AppContext, TestAppContext};
    use gpui_component::Root;

    use super::*;
    use crate::ports_page::{LIMITED_MODE, NEEDS_ADMIN, NO_LIST};

    /// The notes the Network part of a Protected Process shows in `mode`,
    /// when its ports are unavailable for `reason`.
    fn network_notes(
        reason: Unavailable,
        mode: DataMode,
        cx: &mut TestAppContext,
    ) -> Vec<&'static str> {
        let sample = concat!(
            r#"{"timestamp":0,"processes":{"available":["#,
            r#"{"pid":1,"name":"launchd","user":"root"}]}}"#
        );
        let samples = read_sample_file(sample.as_bytes()).unwrap();
        let process = samples[0].processes.available().unwrap()[0].clone();
        let detail = ProcessDetail {
            process: process.clone(),
            app_bundle: None,
            ancestors: Vec::new(),
            children: Vec::new(),
            fields: DetailFields::default(),
            network: Value::Unavailable(reason),
        };
        cx.update(gpui_component::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let page = cx.new(|cx| {
                let mut page = ProcessDetailPage::new();
                page.open(process, cx);
                page.section = Section::Network;
                page.show(Some(detail), mode, cx);
                page
            });
            Root::new(page, window, cx)
        });
        cx.run_until_parked();
        [LIMITED_MODE, NEEDS_ADMIN, NO_LIST]
            .into_iter()
            .filter(|note| cx.debug_bounds(note).is_some())
            .collect()
    }

    #[gpui::test]
    fn the_network_part_says_why_it_has_no_ports_of_a_protected_process(cx: &mut TestAppContext) {
        for (reason, mode, note) in [
            (
                Unavailable::NeedsHelper,
                DataMode::LimitedMode,
                LIMITED_MODE,
            ),
            (Unavailable::NeedsAdmin, DataMode::FullData, NEEDS_ADMIN),
            (Unavailable::NeedsHelper, DataMode::FullData, NO_LIST),
        ] {
            assert_eq!(network_notes(reason, mode, cx), [note]);
        }
        // The reason itself says it all.
        let no_list = Unavailable::MacOsError("connect to the network statistics: busy".into());
        assert!(network_notes(no_list, DataMode::FullData, cx).is_empty());
    }
}
