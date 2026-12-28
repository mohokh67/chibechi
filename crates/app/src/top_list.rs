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
use crate::main_window::update_main_window;
use crate::metric_view::plain_words_tooltip;
use crate::process_detail_page;
use crate::surface;

/// How many Processes a resource page shows.
const TOP_COUNT: usize = 5;

/// The line that says how many Processes could not be ranked, for the tests.
const NOT_RANKED: &str = "not-ranked";

/// The link after that line.
const INSTALL_LINK: &str = "top-install-helper";

/// The "Show all" link of the list by `resource`, for the tests.
pub fn show_all_selector(resource: Resource) -> String {
    format!("show-all-{}", resource.metric().name)
}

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
            // In a narrow card the link goes below the text, and the text wraps.
            .flex_wrap()
            .gap_x_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .debug_selector(|| NOT_RANKED.into())
                    .min_w_0()
                    .child(format!(
                        "Not ranked: {} {processes} whose {} is unavailable",
                        top.unranked, metric.name
                    )),
            )
            .children(links.then(|| {
                limited_mode::install_link(INSTALL_LINK, "Install Helper")
                    .small()
                    .debug_selector(|| INSTALL_LINK.into())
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
        .child(show_all(resource, mode.is_some()))
        .children(idle_note)
        .children(not_ranked)
        .into_any_element()
}

/// The link from the list by `resource` to every Process, in the same order.
/// `live` says whether the list is of the newest Sample.
fn show_all(resource: Resource, live: bool) -> impl IntoElement {
    let name = resource.metric().name;
    // In a row, so that the link is only as wide as its text.
    h_flex().child(
        Button::new("show-all")
            .link()
            .small()
            .label("Show all")
            .accessibility_label(format!("Show all Processes by {name}"))
            .tooltip(format!(
                "Opens the Processes page, sorted by {name}, largest first."
            ))
            .debug_selector(move || show_all_selector(resource))
            .on_click(move |_, window, cx| {
                update_main_window(window, cx, |main_window, window, cx| {
                    main_window.show_all(resource, live, window, cx);
                });
            }),
    )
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use chibechi_core::{FakePlatform, read_sample_file};
    use gpui::{
        Bounds, Context, KeyDownEvent, KeyUpEvent, Keystroke, Pixels, Render, TestAppContext,
        VisualTestContext, Window, px,
    };

    use super::*;
    use crate::InstallHelper;

    /// The least width a page gives the card.
    const NARROW: Pixels = px(280.);
    /// About its width on a page with one list, in a window of the first size.
    const WIDE: Pixels = px(1000.);

    /// How far a focus ring reaches out of its control.
    const FOCUS_RING: Pixels = px(3.);

    /// Every resource with a card, and its field in a Sample file.
    const RESOURCES: [(Resource, &str); 7] = [
        (Resource::Cpu, "cpu_percent"),
        (Resource::Memory, "memory_bytes"),
        (Resource::Gpu, "gpu_percent"),
        (Resource::DiskRead, "disk_read_bytes_per_second"),
        (Resource::DiskWrite, "disk_write_bytes_per_second"),
        (Resource::Download, "download_bytes_per_second"),
        (Resource::Upload, "upload_bytes_per_second"),
    ];

    /// A Monitor in Limited Mode: one Process has every value, and 1,000
    /// need the Helper for theirs.
    fn limited_mode_monitor() -> Monitor<FakePlatform> {
        let process = |pid: u32, value: &str| {
            let values = RESOURCES
                .map(|(_, field)| format!(r#""{field}":{value}"#))
                .join(",");
            format!(r#"{{"pid":{pid},"name":"worker","user":"alice",{values}}}"#)
        };
        let hidden = r#"{"unavailable":"needs_helper"}"#;
        let processes: Vec<String> = std::iter::once(process(1, r#"{"available":1.0}"#))
            .chain((2..=1_001).map(|pid| process(pid, hidden)))
            .collect();
        let sample = format!(
            r#"{{"timestamp":0,"processes":{{"available":[{}]}}}}"#,
            processes.join(",")
        );
        let samples = read_sample_file(sample.as_bytes()).unwrap();
        let mut monitor = Monitor::new(FakePlatform::new(samples));
        monitor.watch_process_traffic(true);
        monitor.take_sample();
        monitor
    }

    /// A window with one card, `width` wide.
    struct Host {
        resource: Resource,
        width: Pixels,
        monitor: Monitor<FakePlatform>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // The window gives its whole height to the outer box, not to the card.
            div().child(
                div()
                    .w(self.width)
                    .debug_selector(|| "card".into())
                    .child(render(self.resource, &self.monitor, cx)),
            )
        }
    }

    fn show(resource: Resource, width: Pixels, cx: &mut TestAppContext) -> &mut VisualTestContext {
        let (_, cx) = cx.add_window_view(|_, _| Host {
            resource,
            width,
            monitor: limited_mode_monitor(),
        });
        cx.run_until_parked();
        cx
    }

    /// Whether `inner` with its focus ring is inside `card`.
    fn fits(inner: Bounds<Pixels>, card: Bounds<Pixels>) -> bool {
        inner.dilate(FOCUS_RING).is_contained_within(&card)
    }

    #[gpui::test]
    fn the_links_and_the_not_ranked_line_stay_in_the_card(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        for (resource, _) in RESOURCES {
            for width in [NARROW, WIDE] {
                let cx = show(resource, width, cx);
                let card = cx.debug_bounds("card").unwrap();
                let line = cx.debug_bounds(NOT_RANKED).unwrap();
                let link = cx.debug_bounds(INSTALL_LINK);
                let show_all = cx.debug_bounds(show_all_selector(resource).leak()).unwrap();

                assert!(
                    fits(show_all, card),
                    "{resource:?}: {show_all:?} in {card:?}"
                );
                assert!(fits(line, card), "{resource:?}: {line:?} in {card:?}");
                assert_eq!(link.is_some(), resource.column().read_by_helper());
                let Some(link) = link else { continue };
                assert!(fits(link, card), "{resource:?}: {link:?} in {card:?}");
                // With room for both, the link stays on the line.
                assert_eq!(
                    link.top() < line.bottom(),
                    width == WIDE,
                    "{resource:?}: {link:?} after {line:?}"
                );
            }
        }
    }

    #[gpui::test]
    fn tab_reaches_the_link_of_a_narrow_card(cx: &mut TestAppContext) {
        // Stands in for the install step, so nothing is installed.
        let asked = Rc::new(Cell::new(0));
        cx.update(|cx| {
            gpui_component::init(cx);
            let asked = asked.clone();
            cx.on_action(move |_: &InstallHelper, _| asked.set(asked.get() + 1));
        });
        let cx = show(Resource::Download, NARROW, cx);

        // The first stops are the ranked Process and "Show all".
        for _ in 0..3 {
            cx.update(|window, cx| window.focus_next(cx));
        }
        // A control counts as pressed when the key goes up again.
        let keystroke = Keystroke::parse("enter").unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();

        assert_eq!(asked.get(), 1);
    }
}
