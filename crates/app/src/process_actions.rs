//! Process Actions in the UI: the buttons for the selected Process or App,
//! the confirmation before a Force Kill or an action on a Protected Process,
//! the offer to install the Helper in Limited Mode, and the line with the
//! result.
//!
//! A page asks for a Process Action with [`request`] when the user clicks.
//! Once the core allows it (and the user has confirmed, when asked), the page
//! emits [`RunAction`], and `MainWindow` runs it on the Monitor. Nothing else
//! emits [`RunAction`], so a Process Action runs only from a click.

use chibechi_core::{
    ActionCheck, ActionError, ActionReport, ActionRequest, ActionResult, Confirmation,
    ProcessAction, Signal, Subject, check_action, check_app_action,
};
use gpui::{
    App, EventEmitter, IntoElement, ParentElement, Styled, WeakEntity, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt, WindowExt,
    button::{Button, ButtonVariant, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};

use crate::helper_menu;

/// The event a page emits to run a Process Action that the user clicked.
pub struct RunAction(pub ActionRequest);

/// The Process Actions with their own button, in the order the bar shows
/// them. Send Signal has a menu after them.
const BUTTONS: [ProcessAction; 4] = [
    ProcessAction::Quit,
    ProcessAction::ForceKill,
    ProcessAction::Suspend,
    ProcessAction::Resume,
];

/// Asks for `action` on `subject`, because the user clicked it. It runs at
/// once, after the user confirms it, or not at all when it needs the Helper
/// or is blocked.
pub fn request<T: EventEmitter<RunAction>>(
    subject: &Subject,
    action: ProcessAction,
    page: &WeakEntity<T>,
    window: &mut Window,
    cx: &mut App,
) {
    match check(subject, action) {
        ActionCheck::RunsNow(request) => emit(page, request, cx),
        ActionCheck::NeedsConfirmation(confirmation) => {
            confirm(confirmation, page.clone(), window, cx);
        }
        ActionCheck::NeedsHelper(reason) => offer_helper(action, reason, window, cx),
        // The action bar turns blocked actions off and says why.
        ActionCheck::Blocked(_) => {}
    }
}

/// Says why `action` does not run in Limited Mode, and offers to install the
/// Helper. Nothing is sent either way.
fn offer_helper(action: ProcessAction, reason: String, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        alert
            .title(format!("{} needs the Helper", action.name()))
            .description(reason.clone())
            .ok_text("Install Helper")
            .cancel_text("Not Now")
            .show_cancel(true)
            .on_ok(|_, _, cx| {
                helper_menu::install(cx);
                true
            })
    });
}

/// Opens the confirmation. Only its confirm button runs the action.
fn confirm<T: EventEmitter<RunAction>>(
    confirmation: Confirmation,
    page: WeakEntity<T>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let title = confirmation.question();
        let ok_text = confirmation.action().name();
        let confirmation = confirmation.clone();
        let page = page.clone();
        alert
            .title(title)
            .description(confirmation.detail())
            .ok_text(ok_text)
            .ok_variant(ButtonVariant::Danger)
            .show_cancel(true)
            .on_ok(move |_, _, cx| {
                emit(&page, confirmation.clone().confirm(), cx);
                true
            })
    });
}

/// Whether `action` on `subject` runs at once, needs confirmation or is
/// blocked. An action on an App goes to every Process of the App.
pub fn check(subject: &Subject, action: ProcessAction) -> ActionCheck {
    match subject {
        Subject::App(app) => check_app_action(app, action),
        Subject::Process(process) => check_action(process, action),
    }
}

fn emit<T: EventEmitter<RunAction>>(page: &WeakEntity<T>, request: ActionRequest, cx: &mut App) {
    // The page is gone only when its window has closed.
    let _ = page.update(cx, |_, cx| cx.emit(RunAction(request)));
}

/// A button for each Process Action on `selected`, the Process or App
/// selected in the table. A button is off while nothing is selected or its
/// action is blocked, and the bar says why it is blocked.
pub fn action_bar<T: EventEmitter<RunAction>>(
    selected: Option<&Subject>,
    page: &WeakEntity<T>,
    cx: &App,
) -> impl IntoElement + use<T> {
    // Why `action` on the selection is blocked, if it is.
    let blocked = |action: ProcessAction| match check(selected?, action) {
        ActionCheck::Blocked(reason) => Some(reason),
        _ => None,
    };
    // What to act on with `action`, unless nothing is selected or the
    // action is blocked.
    let allowed = |action: ProcessAction| selected.filter(|_| blocked(action).is_none()).cloned();

    let buttons = BUTTONS.map(|action| {
        let subject = allowed(action);
        let page = page.clone();
        Button::new(action.name())
            .label(action.name())
            .small()
            .when(action == ProcessAction::ForceKill, ButtonVariants::danger)
            .tooltip(action.summary())
            .disabled(subject.is_none())
            .on_click(move |_, window, cx| {
                if let Some(subject) = &subject {
                    request(subject, action, &page, window, cx);
                }
            })
    });
    let send_signal = {
        // A block depends on the Process or App, not the signal, so one
        // signal stands for them all.
        let action = ProcessAction::SendSignal(Signal::SIGHUP);
        let subject = allowed(action);
        let page = page.clone();
        Button::new("Send Signal")
            .label(action.name())
            .small()
            .dropdown_caret(true)
            .tooltip(action.summary())
            .disabled(subject.is_none())
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.max_h(px(360.)).scrollable(true);
                let Some(subject) = &subject else {
                    return menu;
                };
                Signal::ALL.into_iter().fold(menu, |menu, signal| {
                    menu.item(signal_item(signal, subject.clone(), page.clone()))
                })
            })
    };

    v_flex()
        .gap_1()
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .children(buttons)
                .child(send_signal),
        )
        .children(BUTTONS.into_iter().find_map(blocked).map(|reason| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(reason)
        }))
}

/// A Send Signal menu entry: the signal's name and what it usually does.
fn signal_item<T: EventEmitter<RunAction>>(
    signal: Signal,
    subject: Subject,
    page: WeakEntity<T>,
) -> PopupMenuItem {
    PopupMenuItem::element(move |_, cx| {
        h_flex()
            .gap_3()
            .child(div().w(px(80.)).child(signal.name()))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(signal.summary()),
            )
    })
    .accessibility_label(format!("{}: {}", signal.name(), signal.summary()))
    .on_click(move |_, window, cx| {
        request(
            &subject,
            ProcessAction::SendSignal(signal),
            &page,
            window,
            cx,
        );
    })
}

/// The result of the newest Process Action: one word, such as "Done", then
/// a sentence about what happened. When a Protected Process got nothing
/// because no Helper answers, it offers to install the Helper.
pub fn result_line(report: &ActionReport, cx: &App) -> impl IntoElement + use<> {
    let color = match report.result {
        ActionResult::Done => cx.theme().success,
        ActionResult::Waiting => cx.theme().muted_foreground,
        ActionResult::Refused | ActionResult::PartlyDone { .. } => cx.theme().warning,
        ActionResult::Failed(_) => cx.theme().danger,
    };
    let needs_helper = matches!(
        report.result,
        ActionResult::Failed(ActionError::NeedsHelper)
            | ActionResult::PartlyDone {
                error: ActionError::NeedsHelper,
                ..
            }
    );
    h_flex()
        .gap_2()
        .text_sm()
        .child(
            div()
                .font_semibold()
                .text_color(color)
                .child(report.result.name()),
        )
        .child(div().min_w_0().child(report.text()))
        .when(needs_helper, |line| {
            line.child(
                Button::new("install-helper")
                    .label("Install Helper")
                    .small()
                    .link()
                    .on_click(|_, _, cx| helper_menu::install(cx)),
            )
        })
}
