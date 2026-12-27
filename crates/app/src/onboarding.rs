//! The onboarding screen of the first launch: it explains Limited Mode and
//! full data in plain words, and lets the user install the Helper or not.

use chibechi_core::DataMode;
use gpui::{App, IntoElement, ParentElement, Styled, Window, div, px};
use gpui_component::{
    ActiveTheme, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{DialogAction, DialogClose, DialogFooter},
    h_flex, v_flex,
};

use crate::{limited_mode, settings};

/// Opens the onboarding screen over the window, unless the user answered it
/// before. With the Helper already giving full data there is nothing to
/// choose, so that counts as answered.
pub fn show_on_first_launch(mode: DataMode, window: &mut Window, cx: &mut App) {
    if settings::get(cx).onboarding_seen {
        return;
    }
    match mode {
        DataMode::FullData => answered(cx),
        // Dialogs belong to the window's Root, which exists once the window
        // is open.
        DataMode::LimitedMode => window.defer(cx, open),
    }
}

fn open(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        dialog
            .title("Welcome to ChiBeChi")
            .w(px(560.))
            .close_button(false)
            .overlay_closable(false)
            .child(body(cx))
            .footer(
                DialogFooter::new()
                    .child(
                        DialogClose::new().child(Button::new("not-now").outline().label("Not now")),
                    )
                    .child(
                        DialogAction::new().child(
                            Button::new("install-helper")
                                .primary()
                                .label("Install Helper"),
                        ),
                    ),
            )
            .on_ok(|_, window, cx| {
                limited_mode::install(window, cx);
                true
            })
            // After either button, and after Escape, which is Not now.
            .on_close(|_, _, cx| answered(cx))
    });
}

fn answered(cx: &mut App) {
    settings::update(cx, |settings| settings.onboarding_seen = true);
}

fn body(cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let mode = |mode: DataMode| {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .p_3()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(div().font_semibold().child(mode.name()))
            .child(div().text_color(muted).child(mode.summary()))
    };

    v_flex()
        .gap_4()
        .text_sm()
        .child(
            "macOS hides part of the data about Protected Processes from ChiBeChi. These are \
             the Processes of other users, such as root and the accounts macOS runs its own \
             services as.",
        )
        .child(
            h_flex()
                .items_stretch()
                .gap_3()
                .child(mode(DataMode::LimitedMode))
                .child(mode(DataMode::FullData)),
        )
        .child(
            "The Helper is an optional part of ChiBeChi that runs with admin rights. It does no \
             more than read Process data and run the Process Actions you ask for, and it \
             answers only a signed copy of ChiBeChi. macOS asks an admin to allow it in System \
             Settings.",
        )
        .child(div().text_color(muted).child(
            "With Not now, ChiBeChi runs in Limited Mode. You can install the Helper later \
             from the ChiBeChi menu, or by clicking a value marked \"needs the Helper\". \
             Uninstall Helper in the same menu removes it.",
        ))
}
