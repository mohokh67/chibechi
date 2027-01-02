//! Limited Mode in the UI: the mode indicator, which always shows whether
//! ChiBeChi has full data, and the links from each value marked "needs the
//! Helper" to the Helper install step. Show an unavailable value with
//! [`unavailable`], so a value that needs the Helper gets the link.

use chibechi_core::{DataMode, Unavailable};
use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};
use gpui_component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};

use crate::InstallHelper;
use crate::metric_view::plain_words_tooltip;

/// Starts the Helper install step, the same as Install Helper in the
/// ChiBeChi menu.
pub fn install(window: &mut Window, cx: &mut App) {
    window.dispatch_action(Box::new(InstallHelper), cx);
}

/// A link labeled `label` that starts the Helper install step.
pub fn install_link(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .link()
        .label(label)
        .on_click(|_, window, cx| {
            // A click on the link is not a click on the row or card around it.
            cx.stop_propagation();
            install(window, cx);
        })
}

/// A value that is unavailable for `reason`, shown as `label` with the reason
/// on hover. With `links` it is a link to the Helper install step: pass what
/// [`DataMode::column_links_to_install`] says for a Process column, else
/// [`DataMode::links_to_install`]. Those links are out of the Tab order,
/// because a table holds hundreds of them: the notes of the selected row, the
/// mode indicator and the ChiBeChi menu reach the same step from the keyboard.
pub fn unavailable(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    reason: &Unavailable,
    links: bool,
    cx: &App,
) -> AnyElement {
    if links {
        return install_link(id, label)
            .tab_stop(false)
            .tooltip(format!("{}. Click to install the Helper.", reason.text()))
            .into_any_element();
    }
    div()
        .id(id)
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(label.into())
        .tooltip(plain_words_tooltip(reason.text()))
        .into_any_element()
}

/// The mode indicator: "Full data" or "Limited Mode", with what it means on
/// hover and, in Limited Mode, a link to the Helper install step.
pub fn indicator(mode: DataMode, cx: &App) -> impl IntoElement {
    // The words carry the meaning; the dot only helps find it.
    let dot = match mode {
        DataMode::FullData => cx.theme().success,
        DataMode::LimitedMode => cx.theme().warning,
    };
    v_flex()
        .items_start()
        .gap_1()
        .text_sm()
        .child(
            h_flex()
                .id("data-mode")
                .gap_2()
                .child(div().size_2().rounded_full().bg(dot))
                .child(mode.name())
                .tooltip(plain_words_tooltip(mode.summary())),
        )
        .children((mode == DataMode::LimitedMode).then(|| {
            install_link("install-helper", "Install Helper")
                .small()
                .px_0()
        }))
}
