//! The Overview, the page ChiBeChi opens on: what the Mac is doing in plain
//! sentences, the top Finding of the Diagnosis, a tile for each part of the
//! Mac that opens its page, and total CPU load and the top Processes. All of
//! it follows the picked time range: Live shows the newest Sample, a past
//! range what History saved for it.

use std::time::Duration;

use chibechi_core::{
    Finding, IDLE_READ_INTERVAL, Level, Monitor, Platform, Resource, SavedFinding, TOTAL_CPU, Tile,
    TileValue, TimeRange,
};
use gpui::{
    AnyElement, App, Div, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, div, relative,
};
use gpui_component::{ActiveTheme, h_flex, scroll::ScrollableElement, v_flex};

use crate::app_icon;
use crate::diagnosis_page::{duration_text, impact, muted, slow_since};
use crate::keyboard;
use crate::main_window::{OpenPage, Page};
use crate::metric_view;
use crate::surface::{card, section_title};
use crate::time_range::{TimeRangeView, moment_text};
use crate::top_list::Rows;

/// The parts of the Overview that take work to find: the summary, the tiles
/// and the top Finding. `MainWindow` reads them again after each Sample
/// while the Overview is on show, Live, or about once a minute for a past
/// range, when History was read again. Never for each frame.
#[derive(Default)]
pub struct Overview {
    summary: String,
    /// The values of each tile, in the order of `Tile::ALL`. Empty when
    /// History could not be read.
    tiles: Vec<Vec<TileValue>>,
    /// `None` when History could not be read.
    finding: Option<TopFinding>,
}

/// The top Finding of the range on show.
#[allow(
    clippy::large_enum_variant,
    reason = "the Overview holds only one, so boxing it would only add an allocation"
)]
enum TopFinding {
    /// The newest Diagnosis's, if it found any.
    Live(Option<Finding>),
    /// The one History saved that slowed the Mac the most in a past range,
    /// if any.
    Saved(TimeRange, Option<SavedFinding>),
}

impl Overview {
    /// The newest Sample's while `time` shows Live, else what was read from
    /// History.
    pub fn read(monitor: &Monitor<impl Platform>, time: &TimeRangeView) -> Self {
        match time.overview() {
            None => Self {
                summary: monitor.summary(),
                tiles: Tile::ALL.map(|tile| monitor.tile(tile)).into(),
                finding: Some(TopFinding::Live(monitor.diagnosis().into_iter().next())),
            },
            Some(Ok(saved)) => Self {
                summary: saved.summary.clone(),
                tiles: saved.tiles.clone(),
                finding: Some(TopFinding::Saved(time.range(), saved.finding.clone())),
            },
            Some(Err(error)) => Self {
                summary: error.to_string(),
                ..Self::default()
            },
        }
    }
}

/// The Overview page. A click on a tile or on the live top Finding passes
/// its page to `open`.
pub fn render(
    overview: &Overview,
    monitor: &Monitor<impl Platform>,
    time: &TimeRangeView,
    open: &OpenPage,
    cx: &App,
) -> impl IntoElement {
    let range = time.range();
    let note = (range != TimeRange::Live).then(|| {
        muted(
            format!(
                "The summary and tiles show averages over the last {range}, and the top \
                 Finding is the one that slowed the Mac the most in that time."
            ),
            cx,
        )
    });

    v_flex()
        .id("overview-page")
        .size_full()
        .p_6()
        .gap_4()
        .child(
            div()
                .text_lg()
                .line_height(relative(1.4))
                .child(overview.summary.clone()),
        )
        .children(
            overview
                .finding
                .as_ref()
                .map(|finding| top_finding(finding, open, cx)),
        )
        .children(note)
        .child(
            div()
                .grid()
                .grid_cols(3)
                .gap_4()
                .children(Tile::ALL.iter().enumerate().map(|(index, &tile)| {
                    let values = overview.tiles.get(index).map_or(&[][..], Vec::as_slice);
                    let note = (range == TimeRange::Live)
                        .then(|| monitor.tile_note(tile))
                        .flatten();
                    tile_card(tile, values, note, open, cx)
                })),
        )
        .child(time.chart(&TOTAL_CPU, |range| monitor.total_cpu(range), cx))
        .child(time.top_list(Resource::Cpu, Rows::Default, monitor, cx))
        .children((range == TimeRange::Live).then(|| {
            muted(
                format!(
                    "While this page is open, a new Process can show up to {} seconds late, to \
                     save CPU time.",
                    IDLE_READ_INTERVAL.as_secs()
                ),
                cx,
            )
        }))
        .overflow_y_scrollbar()
}

/// The Finding that slows the Mac the most, or a line that says the
/// Diagnosis found none. Live, it opens the Diagnosis page. A Finding of a
/// past range does not: that page shows only the last 10 minutes.
fn top_finding(finding: &TopFinding, open: &OpenPage, cx: &App) -> AnyElement {
    match finding {
        TopFinding::Live(None) => {
            muted("The Diagnosis found nothing that slows this Mac down.", cx).into_any_element()
        }
        TopFinding::Live(Some(finding)) => keyboard::tab_stop(
            finding_card(
                clickable("top-finding", Page::Diagnosis, open, cx),
                finding.level,
                app_icon::for_title(finding.app_bundle.as_deref()),
                &finding.title,
                slow_since(finding),
                cx,
            )
            .child(div().child(finding.explanation.clone()))
            .children(finding.idle_note.clone().map(|note| muted(note, cx))),
        )
        .into_any_element(),
        TopFinding::Saved(range, None) => muted(
            format!("The Diagnosis found nothing that slowed this Mac down in the last {range}."),
            cx,
        )
        .into_any_element(),
        TopFinding::Saved(range, Some(finding)) => finding_card(
            card("top-finding", cx),
            finding.level,
            // History saves the title only, not the App it names.
            None,
            &finding.title,
            format!(
                "For about {} of the last {range}, last at {}",
                duration_text(Duration::from_secs(u64::from(finding.minutes) * 60)),
                moment_text(finding.last)
            ),
            cx,
        )
        .into_any_element(),
    }
}

/// `card` with a Finding's Level, the icon of the App its title names, if
/// any, its title and when it slowed the Mac.
fn finding_card(
    card: Stateful<Div>,
    level: Level,
    icon: Option<AnyElement>,
    title: &str,
    when: String,
    cx: &App,
) -> Stateful<Div> {
    card.gap_2().child(
        h_flex()
            .flex_wrap()
            .justify_between()
            .items_start()
            .gap_x_4()
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .child(impact(level, cx))
                    .children(icon)
                    .child(section_title(title.to_owned()).min_w_0()),
            )
            .child(muted(when, cx)),
    )
}

/// A tile with `values`, the main values of one part of the Mac, and the
/// `note` that says how old they can be. It opens the part's page.
fn tile_card(
    tile: Tile,
    values: &[TileValue],
    note: Option<String>,
    open: &OpenPage,
    cx: &App,
) -> impl IntoElement {
    keyboard::tab_stop(
        clickable(tile.name(), Page::of(tile), open, cx)
            .gap_2()
            .child(section_title(tile.name()))
            .children(
                values
                    .iter()
                    .map(|shown| metric_view::value_line(shown.metric, &shown.value, cx)),
            )
            .children(note.map(|note| {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(note)
            })),
    )
}

/// A card that opens `page` when clicked. Put it in
/// [`keyboard::tab_stop`], so the keyboard can click it.
fn clickable(id: &'static str, page: Page, open: &OpenPage, cx: &App) -> Stateful<Div> {
    let open = open.clone();
    let hover = cx.theme().list_hover;
    card(id, cx)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(move |_, window, cx| open(page, window, cx))
}
