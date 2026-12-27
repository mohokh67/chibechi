//! The top Processes by one resource, as a card that any resource page shows
//! the same way. A click on a Process opens its Process Detail.

use chibechi_core::{
    DataMode, Monitor, Platform, Process, Resource, Value, app_bundles_of, top_processes,
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};

use crate::app_icon;
use crate::limited_mode;
use crate::metric_view::plain_words_tooltip;
use crate::process_detail_page;
use crate::surface;

/// How many Processes a resource page shows.
const TOP_COUNT: usize = 5;

/// A card with the Processes of the newest Sample that use the most of
/// `resource`, largest first, and how many could not be ranked.
pub fn render(resource: Resource, monitor: &Monitor<impl Platform>, cx: &App) -> impl IntoElement {
    let body = match monitor.processes() {
        Ok(processes) => ranked(resource, processes, Some(monitor.data_mode()), cx),
        Err(reason) => div().child(reason.text()).into_any_element(),
    };
    card(resource, None, body, cx)
}

/// The same card for a moment from History: the top Processes among those
/// History saved for one minute, and that minute (`saved`), or why there
/// are none.
pub fn render_saved(
    resource: Resource,
    saved: Result<(String, &[Process]), String>,
    cx: &App,
) -> impl IntoElement {
    match saved {
        // History keeps only each minute's top Processes, so it cannot tell
        // how many could not be ranked.
        Ok((minute, processes)) => card(
            resource,
            Some(minute),
            ranked(resource, processes, None, cx),
            cx,
        ),
        Err(why) => card(
            resource,
            None,
            div()
                .text_color(cx.theme().muted_foreground)
                .child(why)
                .into_any_element(),
            cx,
        ),
    }
}

/// The card around `body`, with a title that names the moment `at`, if any.
fn card(resource: Resource, at: Option<String>, body: AnyElement, cx: &App) -> impl IntoElement {
    let metric = resource.metric();
    let title = format!("Top {TOP_COUNT} Processes by {}", metric.name);
    let heading = match at {
        Some(at) => format!("{title} at {at}"),
        None => title.clone(),
    };

    surface::card(SharedString::from(title), cx)
        .child(
            div()
                .id("title")
                .child(surface::card_title(heading))
                .tooltip(plain_words_tooltip(metric.summary)),
        )
        .child(body)
}

/// The Processes among `processes` that use the most of `resource`, largest
/// first, and, for the newest Sample with its `mode`, how many could not be
/// ranked, with a link to the Helper install step when the Helper would give
/// their values.
fn ranked(
    resource: Resource,
    processes: &[Process],
    mode: Option<DataMode>,
    cx: &App,
) -> AnyElement {
    let metric = resource.metric();
    let top = top_processes(processes, resource, TOP_COUNT);
    let not_ranked = mode.filter(|_| top.unranked > 0).map(|mode| {
        let links = processes.iter().any(|process| {
            matches!(
                resource.value(process),
                Value::Unavailable(reason)
                    if mode.column_links_to_install(resource.column(), reason)
            )
        });
        let processes = if top.unranked == 1 {
            "Process"
        } else {
            "Processes"
        };
        h_flex()
            .gap_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(format!(
                "Not ranked: {} {processes} whose {} is unavailable",
                top.unranked, metric.name
            ))
            .children(links.then(|| {
                limited_mode::install_link("top-install-helper", "Install Helper").small()
            }))
    });
    // Also as text, because the keyboard cannot hover the grey value.
    let idle_note = top
        .processes
        .iter()
        .find_map(|process| resource.column().idle_note(std::slice::from_ref(*process)))
        .map(|note| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(format!("In grey: {note}"))
        });
    v_flex()
        .gap_1()
        .children(app_bundles_of(top.processes, processes).enumerate().map(
            |(index, (process, app_bundle))| {
                let open_process = process.clone();
                Button::new(("top-process", process.pid))
                    .ghost()
                    .small()
                    .w_full()
                    .child(
                        h_flex()
                            .flex_1()
                            // A long name gets shorter, not the value.
                            .min_w_0()
                            .justify_between()
                            .gap_4()
                            .child(app_icon::named(app_bundle, process.name.clone()))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(value(resource, process, index, cx)),
                            ),
                    )
                    .tooltip("Opens the Process Detail of this Process.")
                    .on_click(move |_, window, cx| {
                        process_detail_page::open(&open_process, window, cx);
                    })
            },
        ))
        .children(idle_note)
        .children(not_ranked)
        .into_any_element()
}

/// How much of `resource` the `index`th `process` uses, as the card shows it:
/// muted, with a note on hover, when it is from an earlier read of an idle
/// Process.
fn value(resource: Resource, process: &Process, index: usize, cx: &App) -> AnyElement {
    let value = resource.metric().format(resource.value(process));
    match resource.column().idle_note(std::slice::from_ref(process)) {
        Some(note) => surface::value(value, cx)
            .id(("idle", index))
            .text_color(cx.theme().muted_foreground)
            .tooltip(plain_words_tooltip(note))
            .into_any_element(),
        None => surface::value(value, cx).into_any_element(),
    }
}
