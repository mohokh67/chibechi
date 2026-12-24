//! The Overview, the page ChiBeChi opens on: what the Mac is doing now in
//! plain sentences, the top Finding of the Diagnosis, a tile for each part
//! of the Mac that opens its page, and total CPU load and the top Processes
//! over the picked time range.

use chibechi_core::{
    DIAGNOSIS_SPAN, Finding, Monitor, Platform, Resource, TOTAL_CPU, Tile, TimeRange,
};
use gpui::{
    App, Div, InteractiveElement, IntoElement, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, div,
};
use gpui_component::{ActiveTheme, StyledExt, h_flex, scroll::ScrollableElement, v_flex};

use crate::diagnosis_page::{duration_text, impact, muted, slow_since};
use crate::main_window::{OpenPage, Page};
use crate::metric_view;
use crate::time_range::TimeRangeView;

/// The parts of the Overview that take work to find: the summary and the
/// top Finding. `MainWindow` reads them again after each Sample while the
/// Overview is on show, not for each frame.
#[derive(Default)]
pub struct Overview {
    summary: String,
    finding: Option<Finding>,
}

impl Overview {
    pub fn read(monitor: &Monitor<impl Platform>) -> Self {
        Self {
            summary: monitor.summary(),
            finding: monitor.diagnosis().into_iter().next(),
        }
    }
}

/// The Overview page. A click on a tile or on the top Finding passes its
/// page to `open`.
pub fn render(
    overview: &Overview,
    monitor: &Monitor<impl Platform>,
    time: &mut TimeRangeView,
    open: &OpenPage,
    cx: &App,
) -> impl IntoElement {
    let note = (time.range() != TimeRange::Live).then(|| {
        muted(
            format!(
                "The summary and tiles show the Mac now, and the top Finding the last {}: \
                 History does not save their values yet. Total CPU load and the top Processes \
                 below follow the last {}.",
                duration_text(DIAGNOSIS_SPAN),
                time.range()
            ),
            cx,
        )
    });

    v_flex()
        .id("overview-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(div().text_2xl().child("Overview"))
        .child(div().text_lg().child(overview.summary.clone()))
        .child(top_finding(overview.finding.as_ref(), open, cx))
        .children(note)
        .child(
            div()
                .grid()
                .grid_cols(3)
                .gap_4()
                .children(Tile::ALL.map(|tile| tile_card(tile, monitor, open, cx))),
        )
        .child(time.chart(&TOTAL_CPU, |range| monitor.total_cpu(range), cx))
        .child(time.top_list(Resource::Cpu, monitor, cx))
        .overflow_y_scrollbar()
}

/// The Finding that slows the Mac the most, which opens the Diagnosis page,
/// or a line that says the Diagnosis found none.
fn top_finding(finding: Option<&Finding>, open: &OpenPage, cx: &App) -> impl IntoElement {
    let Some(finding) = finding else {
        return muted("The Diagnosis found nothing that slows this Mac down.", cx)
            .into_any_element();
    };
    clickable("top-finding", Page::Diagnosis, open, cx)
        .gap_2()
        .child(
            h_flex()
                .justify_between()
                .items_start()
                .gap_4()
                .child(
                    h_flex()
                        .gap_2()
                        .child(impact(finding.level))
                        .child(div().text_lg().font_semibold().child(finding.title.clone())),
                )
                .child(muted(slow_since(finding), cx)),
        )
        .child(div().child(finding.explanation.clone()))
        .into_any_element()
}

/// A tile with the main values of one part of the Mac, which opens its
/// page.
fn tile_card(
    tile: Tile,
    monitor: &Monitor<impl Platform>,
    open: &OpenPage,
    cx: &App,
) -> impl IntoElement {
    clickable(tile.name(), Page::of(tile), open, cx)
        .gap_2()
        .child(div().text_lg().font_semibold().child(tile.name()))
        .children(
            monitor
                .tile(tile)
                .iter()
                .map(|shown| metric_view::value_line(shown.metric, &shown.value)),
        )
}

/// A bordered box that opens `page` when clicked.
fn clickable(id: &'static str, page: Page, open: &OpenPage, cx: &App) -> Stateful<Div> {
    let open = open.clone();
    let hover = cx.theme().list_hover;
    v_flex()
        .id(id)
        .p_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(move |_, window, cx| open(page, window, cx))
}
