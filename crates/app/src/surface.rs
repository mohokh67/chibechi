//! The parts every page is made of, so they look the same on each: the bar at
//! the top of a window, the card and the titles.

use gpui::{
    App, Div, ElementId, FontWeight, InteractiveElement, ParentElement, Pixels, SharedString,
    Stateful, Styled, TitlebarOptions, WindowOptions, div, point, px,
};
use gpui_component::{ActiveTheme, StyledExt, TitleBar, live_region::LiveRegion, v_flex};

use crate::assets::DARK_TITLE_FONT;

/// The height of the bar at the top of a window, which takes the place of the
/// system's title bar.
pub const BAR_HEIGHT: Pixels = px(52.);

/// How far the window buttons are from the left and the top of the window: in
/// the middle of the bar.
const WINDOW_BUTTONS: Pixels = px(19.);

/// Where a title right of the window buttons starts.
const AFTER_WINDOW_BUTTONS: Pixels = px(92.);

/// The options of a window named `title` whose top is a [`bar`].
pub fn window_options(title: &'static str) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            // Not drawn, but the system uses it, as in the Dock's window list.
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(WINDOW_BUTTONS, WINDOW_BUTTONS)),
        }),
        ..TitleBar::window_options()
    }
}

/// A bar at the top of a window. It moves the window when dragged, as the
/// system's title bar does.
pub fn bar() -> TitleBar {
    TitleBar::new().h(BAR_HEIGHT)
}

/// A bar with the window buttons and `text`, for a window with no sidebar.
pub fn title_bar(text: impl Into<SharedString>, cx: &App) -> TitleBar {
    bar().pl(AFTER_WINDOW_BUTTONS).child(title(text, cx))
}

/// The title of a window.
pub fn title(text: impl Into<SharedString>, cx: &App) -> Div {
    title_style(div().child(text.into()), cx)
}

/// The title of the page on show. A screen reader says it each time it
/// changes, whatever has the focus.
pub fn page_title(text: impl Into<SharedString>, cx: &App) -> LiveRegion {
    title_style(LiveRegion::new("page-title", text), cx)
}

/// Makes `title` look like a title. Its typeface is not in the theme, which
/// has no place for it.
fn title_style<T: Styled>(title: T, cx: &App) -> T {
    let title = title.truncate();
    if cx.theme().is_dark() {
        title.font_family(DARK_TITLE_FONT).text_2xl()
    } else {
        title.text_xl().font_weight(FontWeight::SEMIBOLD)
    }
}

/// The title of a part of a page.
pub fn section_title(text: impl Into<SharedString>) -> Div {
    div().text_base().font_semibold().child(text.into())
}

/// The title of a card, or of a small part of a page.
pub fn card_title(text: impl Into<SharedString>) -> Div {
    div().font_semibold().child(text.into())
}

/// A value, such as "12.3%", in the typeface of values.
pub fn value(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .child(text.into())
}

/// The box that holds one subject of a page, such as a metric.
pub fn card(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    v_flex()
        .id(id)
        .gap_3()
        .p_4()
        .bg(cx.theme().group_box)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius_lg)
}
