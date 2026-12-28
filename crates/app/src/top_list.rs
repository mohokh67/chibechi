//! The top Processes by one resource, as a card that any resource page shows
//! the same way. A click on a Process opens its Process Detail.

use chibechi_core::{
    DataMode, Monitor, Platform, Process, Resource, TopListLength, Value, app_bundles_of,
    top_processes,
};
use gpui::{
    Anchor, AnyElement, App, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement, StyleRefinement, Styled, Window, div, px,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};

use crate::app_icon;
use crate::limited_mode;
use crate::main_window::update_main_window;
use crate::metric_view::plain_words_tooltip;
use crate::process_detail_page;
use crate::still::{self, Still};
use crate::{settings, surface};

/// The width of the menu's button, which fits its longest number.
const LENGTH_MENU_WIDTH: Pixels = px(44.);

/// How many Processes a card shows at most.
#[derive(Clone, Copy, PartialEq)]
pub enum Rows {
    /// As many as the user picked, with a menu to pick another number.
    Picked,
    /// The default number and no menu, whatever the user picked.
    Default,
}

impl Rows {
    fn length(self, cx: &App) -> TopListLength {
        match self {
            Rows::Picked => settings::get(cx).top_list_length,
            Rows::Default => TopListLength::default(),
        }
    }
}

/// A card's title, its menu (with the number it shows) and its rows, each
/// followed by the name of the metric, for the tests.
const TITLE: &str = "top-list-title";
const LENGTH_MENU: &str = "top-list-length";
const ROW: &str = "top-list-row";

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
pub fn render(
    resource: Resource,
    rows: Rows,
    monitor: &Monitor<impl Platform>,
    cx: &App,
) -> impl IntoElement {
    let body = match monitor.processes() {
        Ok(processes) => ranked(resource, rows, processes, Some(monitor.data_mode()), cx),
        Err(reason) => div().child(reason.text()).into_any_element(),
    };
    card(resource, rows, None, body, cx)
}

/// The same card for a moment from History: the top Processes among those
/// History saved for one minute, and that minute (`saved`), or why there
/// are none.
pub fn render_saved(
    resource: Resource,
    rows: Rows,
    saved: Result<(String, &[Process]), String>,
    cx: &App,
) -> impl IntoElement {
    match saved {
        // History keeps only each minute's top Processes, so it cannot tell
        // how many could not be ranked.
        Ok((minute, processes)) => card(
            resource,
            rows,
            Some(minute),
            ranked(resource, rows, processes, None, cx),
            cx,
        ),
        Err(why) => card(
            resource,
            rows,
            None,
            div()
                .text_color(cx.theme().muted_foreground)
                .child(why)
                .into_any_element(),
            cx,
        ),
    }
}

/// The card around `body`, with a title that names the moment `at`, if any,
/// and the menu that `rows` asks for.
fn card(
    resource: Resource,
    rows: Rows,
    at: Option<String>,
    body: AnyElement,
    cx: &App,
) -> impl IntoElement {
    let metric = resource.metric();
    let length = rows.length(cx);
    let title = format!("Top {length} Processes by {}", metric.name);
    let heading = match at {
        Some(at) => format!("{title} at {at}"),
        None => title,
    };
    let menu = (rows == Rows::Picked).then_some(LengthMenu { resource });

    // The ID leaves out the length: gpui keeps the focus by ID, so a pick
    // would lose it.
    let id = format!("Top Processes by {}", metric.name);
    surface::card(SharedString::from(id), cx)
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .id("title")
                        .debug_selector(|| format!("{TITLE} {}", metric.name))
                        // A long title wraps next to the menu.
                        .min_w_0()
                        .child(surface::card_title(heading))
                        .tooltip(plain_words_tooltip(metric.summary)),
                )
                .children(menu),
        )
        .child(body)
}

/// The menu that picks how many Processes the top lists show. Every card has
/// it, and each picks for all of them. gpui keeps its drawing until the user
/// picks another number, so it costs next to nothing at each Sample.
#[derive(IntoElement)]
struct LengthMenu {
    resource: Resource,
}

impl RenderOnce for LengthMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let part = window.use_keyed_state("length-menu", cx, |_, cx| {
            settings::observe(cx, |part: &mut Still<TopListLength>, cx| {
                part.show(settings::get(cx).top_list_length, cx);
            })
            .detach();
            Still::new(settings::get(cx).top_list_length, move |length, _| {
                length_menu(self.resource, *length).into_any_element()
            })
        });
        let style = StyleRefinement::default()
            .w(LENGTH_MENU_WIDTH)
            .h_5()
            .flex_shrink_0();
        still::place(&part, style, window)
    }
}

/// The button of [`LengthMenu`] with its menu, while `current` is picked.
fn length_menu(resource: Resource, current: TopListLength) -> impl IntoElement {
    const NAME: &str = "Number of Processes in the top lists";
    Button::new("length")
        .label(current.to_string())
        .xsmall()
        .w(LENGTH_MENU_WIDTH)
        .dropdown_caret(true)
        .accessibility_label(format!("{NAME}: {current}"))
        .tooltip("How many Processes the top lists show, on every page but the Overview.")
        .debug_selector(move || format!("{LENGTH_MENU} {current} {}", resource.metric().name))
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let menu = menu.accessibility_label(NAME);
            TopListLength::ALL.into_iter().fold(menu, |menu, length| {
                menu.item(
                    PopupMenuItem::new(length.to_string())
                        .checked(length == current)
                        .on_click(move |_, _, cx| {
                            settings::update(cx, |settings| settings.top_list_length = length);
                        }),
                )
            })
        })
}

/// The Processes among `processes` that use the most of `resource`, largest
/// first and at most as many as `rows` says, and, for the newest Sample with
/// its `mode`, how many could not be ranked, with a link to the Helper install
/// step when the Helper would give their values.
fn ranked(
    resource: Resource,
    rows: Rows,
    processes: &[Process],
    mode: Option<DataMode>,
    cx: &App,
) -> AnyElement {
    let metric = resource.metric();
    let top = top_processes(processes, resource, rows.length(cx).rows());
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
                    .debug_selector(|| format!("{ROW} {index} {}", metric.name))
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
    use std::time::Duration;

    use chibechi_core::{FakePlatform, read_sample_file};
    use gpui::{
        Bounds, Context, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Render,
        TestAppContext, VisualTestContext,
    };
    use gpui_base::GlobalState;

    use super::*;
    use crate::main_window::OpenPage;
    use crate::overview_page::{self, Overview};
    use crate::time_range::TimeRangeView;
    use crate::{InstallHelper, cpu_page, disk_page, gpu_page, memory_page, network_page};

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

    /// A Monitor in Limited Mode: `ranked` Processes have every value, and
    /// 1,000 need the Helper for theirs.
    fn limited_mode_monitor(ranked: u32) -> Monitor<FakePlatform> {
        let process = |pid: u32, value: &str| {
            let values = RESOURCES
                .map(|(_, field)| format!(r#""{field}":{value}"#))
                .join(",");
            format!(r#"{{"pid":{pid},"name":"worker","user":"alice",{values}}}"#)
        };
        let hidden = r#"{"unavailable":"needs_helper"}"#;
        let processes: Vec<String> = (1..=ranked)
            .map(|pid| process(pid, r#"{"available":1.0}"#))
            .chain((ranked + 1..=ranked + 1_000).map(|pid| process(pid, hidden)))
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

    /// Draws what a test looks at.
    type Draw = Box<dyn Fn(&Monitor<FakePlatform>, &App) -> AnyElement>;

    /// A window with one thing in it, `width` wide.
    struct Host {
        width: Pixels,
        monitor: Monitor<FakePlatform>,
        draw: Draw,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // The window gives its whole height to the outer box, not to the card.
            div().child(
                div()
                    .w(self.width)
                    .debug_selector(|| "card".into())
                    .child((self.draw)(&self.monitor, cx)),
            )
        }
    }

    /// Starts what a card needs, with `length` picked.
    fn start(length: TopListLength, cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            settings::init_unsaved(cx);
        });
        pick(length, cx);
    }

    fn pick(length: TopListLength, cx: &mut TestAppContext) {
        cx.update(|cx| settings::update(cx, |settings| settings.top_list_length = length));
    }

    fn picked(cx: &mut VisualTestContext) -> TopListLength {
        cx.update(|_, cx| settings::get(cx).top_list_length)
    }

    fn show_drawing(
        width: Pixels,
        ranked: u32,
        draw: Draw,
        cx: &mut TestAppContext,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        let (host, cx) = cx.add_window_view(|_, _| Host {
            width,
            monitor: limited_mode_monitor(ranked),
            draw,
        });
        cx.run_until_parked();
        (host, cx)
    }

    /// Shows the live card of `resource`, with `ranked` Processes to rank.
    fn show(
        resource: Resource,
        width: Pixels,
        ranked: u32,
        cx: &mut TestAppContext,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        let draw: Draw = Box::new(move |monitor, cx| {
            render(resource, Rows::Picked, monitor, cx).into_any_element()
        });
        show_drawing(width, ranked, draw, cx)
    }

    /// Where a part of the card of `resource` is, if it is there.
    fn part(name: &str, resource: Resource, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
        // gpui takes only a name that lives as long as the program.
        cx.debug_bounds(format!("{name} {}", resource.metric().name).leak())
    }

    /// Where the menu of the card of `resource` is, if it is there and shows
    /// the picked number.
    fn menu(resource: Resource, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
        let name = format!("{LENGTH_MENU} {}", picked(cx));
        part(&name, resource, cx)
    }

    /// The Processes that the card of `resource` lists.
    fn rows(resource: Resource, cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
        (0..)
            .map_while(|index| part(&format!("{ROW} {index}"), resource, cx))
            .collect()
    }

    fn focused(cx: &mut VisualTestContext) -> Option<FocusHandle> {
        cx.update(|window, cx| window.focused(cx))
    }

    fn menu_is_open(cx: &mut VisualTestContext) -> bool {
        cx.update(|_, cx| GlobalState::is_in_deferred_context(cx))
    }

    /// Presses `key` and lets it go. A focused button counts as pressed only
    /// when the key goes up again.
    fn press(key: &'static str, cx: &mut VisualTestContext) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    }

    /// Whether `inner` with its focus ring is inside `card`.
    fn fits(inner: Bounds<Pixels>, card: Bounds<Pixels>) -> bool {
        inner.dilate(FOCUS_RING).is_contained_within(&card)
    }

    #[gpui::test]
    fn the_links_and_the_not_ranked_line_stay_in_the_card(cx: &mut TestAppContext) {
        start(TopListLength::default(), cx);
        for (resource, _) in RESOURCES {
            for width in [NARROW, WIDE] {
                let (_, cx) = show(resource, width, 1, cx);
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
        start(TopListLength::default(), cx);
        cx.update(|cx| {
            let asked = asked.clone();
            cx.on_action(move |_: &InstallHelper, _| asked.set(asked.get() + 1));
        });
        let (_, cx) = show(Resource::Download, NARROW, 1, cx);

        // The first stops are the menu, the ranked Process and "Show all".
        for _ in 0..4 {
            cx.update(|window, cx| window.focus_next(cx));
        }
        press("enter", cx);

        assert_eq!(asked.get(), 1);
    }

    #[gpui::test]
    fn a_card_lists_the_picked_number_or_all_when_fewer_can_be_ranked(cx: &mut TestAppContext) {
        start(TopListLength::default(), cx);
        for length in TopListLength::ALL {
            pick(length, cx);
            for ranked in [30, 7] {
                let (_, cx) = show(Resource::Memory, NARROW, ranked, cx);
                let expected = length.rows().min(ranked as usize);
                assert_eq!(rows(Resource::Memory, cx).len(), expected, "{length}");
                // The Processes that need the Helper are left, whatever is picked.
                assert!(cx.debug_bounds(NOT_RANKED).is_some());
            }
        }
    }

    #[gpui::test]
    fn a_card_of_a_past_minute_lists_only_what_history_saved(cx: &mut TestAppContext) {
        start(TopListLength::Twenty, cx);
        for saved in [30, 7] {
            let draw: Draw = Box::new(|monitor, cx| {
                // 1,000 of them have no value.
                let processes = monitor.processes().unwrap();
                let minute = String::from("Tue 23 Dec 03:04");
                render_saved(Resource::Cpu, Rows::Picked, Ok((minute, processes)), cx)
                    .into_any_element()
            });
            let (_, cx) = show_drawing(NARROW, saved, draw, cx);
            assert_eq!(rows(Resource::Cpu, cx).len(), saved.min(20) as usize);
            assert_eq!(cx.debug_bounds(NOT_RANKED), None);
            // Also with the minute in it, the title leaves room for the menu.
            let card = cx.debug_bounds("card").unwrap();
            let title = part(TITLE, Resource::Cpu, cx).unwrap();
            let menu = menu(Resource::Cpu, cx).unwrap();
            assert!(fits(menu, card), "{menu:?} in {card:?}");
            assert!(title.right() <= menu.left(), "{title:?} before {menu:?}");
        }
    }

    #[gpui::test]
    fn every_part_of_a_card_stays_in_it_at_every_length(cx: &mut TestAppContext) {
        start(TopListLength::default(), cx);
        for length in TopListLength::ALL {
            pick(length, cx);
            for (resource, _) in RESOURCES {
                for width in [NARROW, WIDE] {
                    let (_, cx) = show(resource, width, 30, cx);
                    let card = cx.debug_bounds("card").unwrap();
                    let title = part(TITLE, resource, cx).unwrap();
                    let menu = menu(resource, cx).unwrap();
                    let rows = rows(resource, cx);
                    assert_eq!(rows.len(), length.rows());
                    assert!(title.right() <= menu.left(), "{title:?} before {menu:?}");
                    for part in rows.into_iter().chain([title, menu]) {
                        assert!(fits(part, card), "{resource:?}: {part:?} in {card:?}");
                    }
                }
            }
        }
    }

    #[gpui::test]
    fn the_keyboard_opens_changes_and_closes_the_menu(cx: &mut TestAppContext) {
        start(TopListLength::Five, cx);
        let (_, cx) = show(Resource::Cpu, NARROW, 30, cx);
        cx.update(|window, cx| window.focus_next(cx));
        let menu_button = focused(cx);
        assert!(menu_button.is_some());

        for key in ["enter", "space"] {
            press(key, cx);
            assert!(menu_is_open(cx), "{key}");
            press("down", cx);
            press("escape", cx);
            assert!(!menu_is_open(cx), "{key}");
            assert_eq!(picked(cx), TopListLength::Five);
            assert_eq!(focused(cx), menu_button);
        }

        for (downs, expected) in [(2, TopListLength::Ten), (3, TopListLength::Twenty)] {
            press("enter", cx);
            for _ in 0..downs {
                press("down", cx);
            }
            press("enter", cx);
            assert_eq!(picked(cx), expected);
            assert!(!menu_is_open(cx));
            // At once, with no Sample in between.
            assert_eq!(rows(Resource::Cpu, cx).len(), expected.rows());
            assert_eq!(focused(cx), menu_button);
        }
    }

    #[gpui::test]
    fn a_pick_shows_at_once_in_every_card_of_a_page(cx: &mut TestAppContext) {
        start(TopListLength::Five, cx);
        let page: Draw = Box::new(|monitor, cx| {
            disk_page::render(monitor, Duration::from_secs(1), cx).into_any_element()
        });
        let (_, cx) = show_drawing(WIDE, 30, page, cx);
        // As a pick in the menu of either card does.
        for length in [TopListLength::Twenty, TopListLength::Ten] {
            pick(length, cx);
            cx.run_until_parked();
            for resource in [Resource::DiskRead, Resource::DiskWrite] {
                assert_eq!(rows(resource, cx).len(), length.rows(), "{resource:?}");
                assert!(menu(resource, cx).is_some(), "{resource:?} at {length}");
            }
        }
    }

    /// The page is drawn again at each Sample, and its Processes change.
    #[gpui::test]
    fn an_open_menu_keeps_its_place_and_focus_while_the_card_is_drawn_again(
        cx: &mut TestAppContext,
    ) {
        start(TopListLength::Five, cx);
        let (host, cx) = show(Resource::Cpu, NARROW, 30, cx);
        cx.update(|window, cx| window.focus_next(cx));
        press("enter", cx);
        press("down", cx);
        let menu = focused(cx);

        for ranked in [3, 12, 30] {
            host.update(cx, |host, cx| {
                host.monitor = limited_mode_monitor(ranked);
                cx.notify();
            });
            cx.run_until_parked();
            assert_eq!(rows(Resource::Cpu, cx).len(), 5.min(ranked as usize));
            assert!(menu_is_open(cx));
            assert_eq!(focused(cx), menu);
        }

        // The selection is still on the first item, so this picks the second.
        press("down", cx);
        press("enter", cx);
        assert_eq!(picked(cx), TopListLength::Ten);
    }

    #[gpui::test]
    fn one_pick_counts_for_the_lists_of_every_page_but_the_overview(cx: &mut TestAppContext) {
        const INTERVAL: Duration = Duration::from_secs(1);
        fn live() -> TimeRangeView {
            TimeRangeView::new(Rc::new(|_, _, _| {}))
        }
        type Page = fn(&Monitor<FakePlatform>, &App) -> AnyElement;
        let pages: [(Page, &[Resource]); 5] = [
            (
                |monitor, cx| cpu_page::render(monitor, &live(), cx).into_any_element(),
                &[Resource::Cpu],
            ),
            (
                |monitor, cx| memory_page::render(monitor, INTERVAL, cx).into_any_element(),
                &[Resource::Memory],
            ),
            (
                |monitor, cx| gpu_page::render(monitor, INTERVAL, cx).into_any_element(),
                &[Resource::Gpu],
            ),
            (
                |monitor, cx| disk_page::render(monitor, INTERVAL, cx).into_any_element(),
                &[Resource::DiskRead, Resource::DiskWrite],
            ),
            (
                |monitor, cx| {
                    network_page::render(monitor, INTERVAL, |_, _, _| {}, cx).into_any_element()
                },
                &[Resource::Download, Resource::Upload],
            ),
        ];
        let overview: Page = |monitor, cx| {
            let time = live();
            let overview = Overview::read(monitor, &time);
            let open: OpenPage = Rc::new(|_, _, _| {});
            overview_page::render(&overview, monitor, &time, &open, cx).into_any_element()
        };

        start(TopListLength::default(), cx);
        for length in TopListLength::ALL {
            pick(length, cx);
            for (page, resources) in pages {
                let (_, cx) = show_drawing(WIDE, 30, Box::new(page), cx);
                for resource in resources {
                    assert_eq!(rows(*resource, cx).len(), length.rows(), "{resource:?}");
                    assert!(menu(*resource, cx).is_some(), "{resource:?}");
                }
            }
            let (_, cx) = show_drawing(WIDE, 30, Box::new(overview), cx);
            assert_eq!(rows(Resource::Cpu, cx).len(), 5);
            assert_eq!(menu(Resource::Cpu, cx), None);
        }
    }
}
