//! The top Processes by one resource, as a card that any resource page shows
//! the same way. A click on a Process opens its Process Detail.

use chibechi_core::{Process, Resource, Unavailable, top_processes};
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};

use crate::metric_view::plain_words_tooltip;
use crate::process_detail_page;

/// How many Processes a resource page shows.
const TOP_COUNT: usize = 5;

/// A card with the Processes among `processes` that use the most of
/// `resource`, largest first, and how many could not be ranked.
pub fn render(
    resource: Resource,
    processes: Result<&[Process], Unavailable>,
    cx: &App,
) -> impl IntoElement {
    let metric = resource.metric();
    let title = format!("Top {TOP_COUNT} Processes by {}", metric.name);
    let body = match processes {
        Ok(processes) => {
            let top = top_processes(processes, resource, TOP_COUNT);
            let not_ranked = (top.unranked > 0).then(|| {
                let processes = if top.unranked == 1 {
                    "Process"
                } else {
                    "Processes"
                };
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "Not ranked: {} {processes} whose {} is unavailable",
                        top.unranked, metric.name
                    ))
            });
            v_flex()
                .gap_1()
                .children(top.processes.into_iter().map(|process| {
                    let open_process = process.clone();
                    Button::new(("top-process", process.pid))
                        .ghost()
                        .small()
                        .w_full()
                        .child(
                            h_flex()
                                .flex_1()
                                .justify_between()
                                .gap_4()
                                .child(div().min_w_0().truncate().child(process.name.clone()))
                                .child(metric.format(resource.value(process))),
                        )
                        .tooltip("Opens the Process Detail of this Process.")
                        .on_click(move |_, window, cx| {
                            process_detail_page::open(&open_process, window, cx);
                        })
                }))
                .children(not_ranked)
                .into_any_element()
        }
        Err(reason) => div().child(reason.text()).into_any_element(),
    };

    v_flex()
        .id(SharedString::from(title.clone()))
        .gap_3()
        .p_4()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius)
        .child(
            div()
                .id("title")
                .child(title)
                .tooltip(plain_words_tooltip(metric.summary)),
        )
        .child(body)
}
