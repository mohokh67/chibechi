//! Process Actions in the UI: the buttons for the selected Process, the
//! confirmation before a Force Kill, and the line with the result.
//!
//! A page asks for a Process Action with [`request`] when the user clicks.
//! Once the core allows it (and the user has confirmed, when asked), the page
//! emits [`RunAction`], and `MainWindow` runs it on the Monitor. Nothing else
//! emits [`RunAction`], so a Process Action runs only from a click.

use chibechi_core::{
    ActionCheck, ActionReport, ActionRequest, ActionResult, Confirmation, Process, ProcessAction,
    Signal, check_action,
};
use gpui::{App, EventEmitter, IntoElement, ParentElement, Styled, WeakEntity, Window, div, px};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt, WindowExt,
    button::{Button, ButtonVariant, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};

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

/// Asks for `action` on `process`, because the user clicked it. It runs at
/// once, after the user confirms it, or not at all when it is blocked.
pub fn request<T: EventEmitter<RunAction>>(
    process: &Process,
    action: ProcessAction,
    page: &WeakEntity<T>,
    window: &mut Window,
    cx: &mut App,
) {
    match check_action(process, action) {
        ActionCheck::RunsNow(request) => emit(page, request, cx),
        ActionCheck::NeedsConfirmation(confirmation) => {
            confirm(confirmation, page.clone(), window, cx);
        }
        // The action bar turns blocked actions off and says why.
        ActionCheck::Blocked(_) => {}
    }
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

fn emit<T: EventEmitter<RunAction>>(page: &WeakEntity<T>, request: ActionRequest, cx: &mut App) {
    // The page is gone only when its window has closed.
    let _ = page.update(cx, |_, cx| cx.emit(RunAction(request)));
}

/// A button for each Process Action on `selected`, the Process selected in
/// the table. A button is off while no Process is selected or its action is
/// blocked, and the bar says why it is blocked.
pub fn action_bar<T: EventEmitter<RunAction>>(
    selected: Option<&Process>,
    page: &WeakEntity<T>,
    cx: &App,
) -> impl IntoElement + use<T> {
    // The Process to act on with `action`, unless nothing is selected or the
    // action is blocked.
    let allowed = |action: ProcessAction| {
        selected
            .filter(|process| !matches!(check_action(process, action), ActionCheck::Blocked(_)))
            .cloned()
    };
    let blocked = selected.and_then(|process| {
        BUTTONS
            .into_iter()
            .find_map(|action| match check_action(process, action) {
                ActionCheck::Blocked(reason) => Some(reason),
                _ => None,
            })
    });

    let buttons = BUTTONS.map(|action| {
        let process = allowed(action);
        let page = page.clone();
        Button::new(action.name())
            .label(action.name())
            .small()
            .with_variant(if action == ProcessAction::ForceKill {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Default
            })
            .tooltip(action.summary())
            .disabled(process.is_none())
            .on_click(move |_, window, cx| {
                if let Some(process) = &process {
                    request(process, action, &page, window, cx);
                }
            })
    });
    let send_signal = {
        let action = ProcessAction::SendSignal(Signal::SIGHUP);
        let process = allowed(action);
        let page = page.clone();
        Button::new("Send Signal")
            .label(action.name())
            .small()
            .dropdown_caret(true)
            .tooltip(action.summary())
            .disabled(process.is_none())
            .dropdown_menu(move |menu, _, _| {
                let menu = menu.max_h(px(360.)).scrollable(true);
                let Some(process) = &process else {
                    return menu;
                };
                Signal::ALL.into_iter().fold(menu, |menu, signal| {
                    menu.item(signal_item(signal, process.clone(), page.clone()))
                })
            })
    };

    v_flex()
        .items_end()
        .gap_1()
        .child(h_flex().gap_2().children(buttons).child(send_signal))
        .children(blocked.map(|reason| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(reason)
        }))
}

/// A Send Signal menu entry: the signal's name and what it usually does.
fn signal_item<T: EventEmitter<RunAction>>(
    signal: Signal,
    process: Process,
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
            &process,
            ProcessAction::SendSignal(signal),
            &page,
            window,
            cx,
        );
    })
}

/// The result of the newest Process Action: one word, such as "Done", then
/// a sentence about what happened.
pub fn result_line(report: &ActionReport, cx: &App) -> impl IntoElement + use<> {
    let color = match report.result {
        ActionResult::Done => cx.theme().success,
        ActionResult::Waiting => cx.theme().muted_foreground,
        ActionResult::Refused => cx.theme().warning,
        ActionResult::Failed(_) => cx.theme().danger,
    };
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
}
