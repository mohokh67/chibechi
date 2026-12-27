//! ChiBeChi's keyboard shortcuts, in one place, so a test can check that none
//! takes a shortcut macOS keeps for itself.
//!
//! gpui-component gives the rest of the keyboard model: Tab and Shift-Tab
//! move the focus, the arrows move in the sidebar, tables and menus, Return
//! and Space press the focused control, and Escape closes a dialog, popover
//! or menu. For a control gpui-component has no part for, such as a card that
//! opens a page or a list the arrow keys step through, use [`tab_stop`] or
//! [`steps`].
//!
//! In a dialog, such as the confirmation of a Process Action, Return presses
//! the focused button too, and Escape cancels. gpui-component makes Return
//! confirm instead, whatever has focus; [`bind`] turns that off. A
//! confirmation opens with Cancel focused, so a stray Return never runs a
//! Force Kill: Apple's guidelines say not to make a destructive action the
//! default button.

use gpui::{
    Action, App, Div, Entity, InteractiveElement, IntoElement, KeyBinding, NoAction, RenderOnce,
    Stateful, Styled, Window, actions, div, prelude::FluentBuilder,
};
use gpui_base::A11yDisabledExt;
use gpui_component::{
    ThemeStyled,
    input::InputState,
    table::{TableDelegate, TableEvent, TableState},
};

use crate::{CloseWindow, Hide, Minimize, OpenSettings, Quit};

actions!(chibechi, [FocusSearch, ChooseRow, OpenRow, CloseRow]);

/// Moves the selection of the focused [`steps`] element.
#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = chibechi, no_json)]
struct TakeStep(Step);

/// The key context of [`table`].
const TABLE: &str = "RowTable";

/// The key context of [`steps`].
const STEPPER: &str = "Stepper";

/// The shortcuts every Mac App has, with the meaning they have everywhere.
const QUIT: &str = "cmd-q";
const SETTINGS: &str = "cmd-,";
const CLOSE_WINDOW: &str = "cmd-w";
const MINIMIZE: &str = "cmd-m";
const HIDE: &str = "cmd-h";

/// Puts the focus in the search field of the page on show, as Find does.
const SEARCH: &str = "cmd-f";

/// The shortcuts of the sidebar's pages, from the top: Cmd-1 to Cmd-9, then
/// Cmd-0 for the tenth page.
pub const PAGES: [&str; 10] = [
    "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9", "cmd-0",
];

/// The keys of a [`table`], as in a Finder list: Return does what a
/// double-click does, Right shows the rows under the selected row and Left
/// hides them. Up, Down, Home, End, Page Up and Page Down move the selection.
const CHOOSE_ROW: &str = "enter";
const OPEN_ROW: &str = "right";
const CLOSE_ROW: &str = "left";

/// The keys of a [`steps`] element. Left and Right suit a chart, Up and Down a
/// list, and each works in both.
const STEPS: [(&str, Step); 8] = [
    ("left", Step::Back),
    ("up", Step::Back),
    ("right", Step::Forward),
    ("down", Step::Forward),
    ("pageup", Step::PageBack),
    ("pagedown", Step::PageForward),
    ("home", Step::First),
    ("end", Step::Last),
];

/// How many items Page Up and Page Down move a [`steps`] element.
const PAGE_STEP: usize = 10;

/// The key context of gpui-component's dialogs, and the key it makes confirm
/// them (`gpui_base::dialog::init`).
const DIALOG: &str = "Dialog";
const DIALOG_CONFIRM: &str = "enter";

/// Binds every shortcut. `show_pages` are the actions that show each page of
/// the sidebar, from the top.
pub fn bind<A: Action>(cx: &mut App, show_pages: impl IntoIterator<Item = A>) {
    cx.bind_keys(bindings(show_pages));
}

fn bindings<A: Action>(show_pages: impl IntoIterator<Item = A>) -> Vec<KeyBinding> {
    // The table's own Left and Right move between columns, which the tables
    // here do not select, so these take their place.
    let table = format!("{TABLE} > DataTable");
    let pages = PAGES
        .into_iter()
        .zip(show_pages)
        .map(|(keys, show_page)| KeyBinding::new(keys, show_page, None));
    let steps = STEPS.map(|(keys, step)| KeyBinding::new(keys, TakeStep(step), Some(STEPPER)));
    [
        KeyBinding::new(QUIT, Quit, None),
        KeyBinding::new(SETTINGS, OpenSettings, None),
        KeyBinding::new(CLOSE_WINDOW, CloseWindow, None),
        KeyBinding::new(MINIMIZE, Minimize, None),
        KeyBinding::new(HIDE, Hide, None),
        KeyBinding::new(SEARCH, FocusSearch, None),
        KeyBinding::new(CHOOSE_ROW, ChooseRow, Some(&table)),
        KeyBinding::new(OPEN_ROW, OpenRow, Some(&table)),
        KeyBinding::new(CLOSE_ROW, CloseRow, Some(&table)),
        // Bound after gpui-component's own, so it wins: Return in a dialog
        // runs no action, and the focused button takes it as a press.
        KeyBinding::new(DIALOG_CONFIRM, NoAction, Some(DIALOG)),
    ]
    .into_iter()
    .chain(pages)
    .chain(steps)
    .collect()
}

/// Puts the focus in the search field `search`, with its text selected.
pub fn focus_search(search: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    search.update(cx, |search, cx| {
        search.focus(window, cx);
        search.select_all(window, cx);
    });
}

/// The element to put around the `DataTable` of `state`. Return on the
/// selected row sends `TableEvent::DoubleClickedRow`, so the page's one
/// subscription handles a double-click and Return alike. A page whose rows
/// open and close handles [`OpenRow`] and [`CloseRow`] on this element.
pub fn table<D: TableDelegate>(state: &Entity<TableState<D>>) -> Div {
    let state = state.clone();
    div()
        .size_full()
        .key_context(TABLE)
        .on_action(move |_: &ChooseRow, _, cx| {
            state.update(cx, |state, cx| {
                if let Some(row) = state.selected_row() {
                    cx.emit(TableEvent::DoubleClickedRow(row));
                }
            });
        })
}

/// Makes `element` a Tab stop with the focus ring of gpui-component's own
/// controls. Tab scrolls it into view, and Return and Space click it. Use it
/// for a clickable box a `Button` cannot draw: a `div` with only `on_click` is
/// out of the Tab order.
pub fn tab_stop(element: Stateful<Div>) -> TabStop {
    TabStop { element }
}

/// See [`tab_stop`].
#[derive(IntoElement)]
pub struct TabStop {
    element: Stateful<Div>,
}

impl RenderOnce for TabStop {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The focus must outlive this frame's element, as in `Button`.
        let id = self.element.interactivity().element_id.clone();
        let focus = window
            .use_keyed_state(id.unwrap_or_else(|| "tab-stop".into()), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone();
        // A click takes the focus too, but shows no ring, as in `Button`.
        let shows_focus = focus.is_focused(window) && window.last_input_was_keyboard();
        self.element
            .track_focus(&focus)
            .when(shows_focus, |element| element.focus_ring_style(window, cx))
            // Not disabled: gpui-base scrolls to a focused control only
            // through this wrapper.
            .a11y_disabled(false)
    }
}

/// Makes `element`, which shows `count` items with `current` picked, a
/// [`tab_stop`] whose arrow keys, Page Up, Page Down, Home and End pick
/// another item and pass its index to `on_step`.
pub fn steps(
    element: Stateful<Div>,
    current: Option<usize>,
    count: usize,
    on_step: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> TabStop {
    tab_stop(element.key_context(STEPPER).on_action(
        move |TakeStep(step): &TakeStep, window, cx| {
            if let Some(index) = step.from(current, count) {
                on_step(index, window, cx);
            }
        },
    ))
}

/// One move of the selection in a [`steps`] element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Back,
    Forward,
    PageBack,
    PageForward,
    First,
    Last,
}

impl Step {
    /// The item this step picks from `current` among `count`, or `None`
    /// when there are none. It stops at both ends. With nothing picked, a
    /// step forward starts at the first item and a step back at the last.
    fn from(self, current: Option<usize>, count: usize) -> Option<usize> {
        let last = count.checked_sub(1)?;
        let index = match (self, current) {
            (Step::First, _) | (Step::Forward | Step::PageForward, None) => 0,
            (Step::Last, _) | (Step::Back | Step::PageBack, None) => last,
            (Step::Back, Some(current)) => current.saturating_sub(1),
            (Step::Forward, Some(current)) => current.saturating_add(1),
            (Step::PageBack, Some(current)) => current.saturating_sub(PAGE_STEP),
            (Step::PageForward, Some(current)) => current.saturating_add(PAGE_STEP),
        };
        Some(index.min(last))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{KeyContext, Keymap, Keystroke, Modifiers, OperatingSystem};
    use gpui_component::dialog::{Cancel, Confirm};

    use super::*;

    /// The actions `keys` runs in a dialog: gpui-component's dialog keys, as
    /// `gpui_base::dialog::init` binds them, then ChiBeChi's, bound after
    /// `gpui_component::init` as in `main`.
    fn actions_in_a_dialog(keys: &'static str) -> Vec<&'static str> {
        let mut keymap = Keymap::new(vec![
            KeyBinding::new("escape", Cancel, Some(DIALOG)),
            KeyBinding::new(DIALOG_CONFIRM, Confirm { secondary: false }, Some(DIALOG)),
        ]);
        keymap.add_bindings(bindings(std::iter::empty::<FocusSearch>()));
        actions_in(&keymap, keys, &[DIALOG])
    }

    /// The actions `keys` runs with the focus inside `contexts`, outermost
    /// first.
    fn actions_in(keymap: &Keymap, keys: &'static str, contexts: &[&str]) -> Vec<&'static str> {
        let contexts: Vec<_> = contexts
            .iter()
            .map(|context| KeyContext::parse(context).unwrap())
            .collect();
        let (matched, _) = keymap.bindings_for_input(&[Keystroke::parse(keys).unwrap()], &contexts);
        matched
            .iter()
            .map(|binding| binding.action().name())
            .collect()
    }

    /// The Ports and Processes tables, and every list and chart the arrow
    /// keys step through, get their keys only while they have the focus.
    #[test]
    fn row_and_step_keys_work_only_in_their_own_element() {
        let keymap = Keymap::new(bindings(std::iter::empty::<FocusSearch>()));
        let table = ["Root", TABLE, "DataTable"];
        assert_eq!(actions_in(&keymap, CHOOSE_ROW, &table), [ChooseRow.name()]);
        for (keys, step) in STEPS {
            assert_eq!(
                actions_in(&keymap, keys, &["Root", STEPPER]),
                [TakeStep(step).name()],
                "{keys}"
            );
            assert_eq!(
                actions_in(&keymap, keys, &["Root"]),
                Vec::<&str>::new(),
                "{keys}"
            );
        }
        // A step never opens anything, so Return is left to the page.
        assert_eq!(
            actions_in(&keymap, CHOOSE_ROW, &["Root", STEPPER]),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn steps_move_one_item_or_one_page_and_stop_at_the_ends() {
        for (step, current, expected) in [
            (Step::Back, 5, 4),
            (Step::Back, 0, 0),
            (Step::Forward, 5, 6),
            (Step::Forward, 29, 29),
            (Step::PageBack, 25, 15),
            (Step::PageBack, 3, 0),
            (Step::PageForward, 5, 15),
            (Step::PageForward, 25, 29),
            (Step::First, 12, 0),
            (Step::Last, 12, 29),
        ] {
            assert_eq!(
                step.from(Some(current), 30),
                Some(expected),
                "{step:?} from {current}"
            );
        }
        // The list got shorter since the item was picked.
        assert_eq!(Step::Forward.from(Some(29), 4), Some(3));
    }

    #[test]
    fn the_first_step_starts_at_an_end() {
        assert_eq!(Step::Forward.from(None, 30), Some(0));
        assert_eq!(Step::Back.from(None, 30), Some(29));
        for (_, step) in STEPS {
            assert_eq!(step.from(None, 0), None, "{step:?} in an empty list");
        }
    }

    /// Return reaches the focused button (Cancel, when a confirmation opens)
    /// instead of confirming, so a stray Return never runs a Force Kill.
    #[test]
    fn return_in_a_confirmation_runs_no_action() {
        assert_eq!(actions_in_a_dialog("enter"), Vec::<&str>::new());
    }

    #[test]
    fn escape_still_cancels_a_confirmation() {
        assert_eq!(actions_in_a_dialog("escape"), [Cancel.name()]);
    }

    /// Shortcuts macOS keeps for itself, or that mean one thing in every Mac
    /// App (System Settings > Keyboard > Keyboard Shortcuts, and Apple's
    /// "Mac keyboard shortcuts" list).
    const MACOS: &[&str] = &[
        // App and window switching, Spotlight, input sources, emoji.
        "cmd-tab",
        "cmd-shift-tab",
        "cmd-`",
        "cmd-space",
        "cmd-alt-space",
        "ctrl-space",
        "ctrl-alt-space",
        "cmd-ctrl-space",
        "fn-e",
        // Screenshots and recordings.
        "cmd-shift-3",
        "cmd-shift-4",
        "cmd-shift-5",
        "cmd-shift-6",
        "cmd-ctrl-shift-3",
        "cmd-ctrl-shift-4",
        // Force Quit, lock, log out, the Dock, full screen.
        "cmd-alt-escape",
        "cmd-ctrl-q",
        "cmd-shift-q",
        "cmd-alt-shift-q",
        "cmd-alt-d",
        "cmd-ctrl-f",
        "fn-f",
        // Mission Control and Spaces.
        "ctrl-up",
        "ctrl-down",
        "ctrl-left",
        "ctrl-right",
        // Accessibility: VoiceOver, Zoom, keyboard access, the help search.
        "cmd-f5",
        "cmd-alt-f5",
        "cmd-alt-8",
        "cmd-alt-=",
        "cmd-alt--",
        "cmd-alt-ctrl-8",
        "ctrl-f1",
        "ctrl-f2",
        "ctrl-f3",
        "ctrl-f4",
        "ctrl-f5",
        "ctrl-f6",
        "ctrl-f7",
        "ctrl-f8",
        "cmd-shift-/",
        // Every App: Quit, settings, hide, minimize, close, editing.
        "cmd-q",
        "cmd-,",
        "cmd-h",
        "cmd-alt-h",
        "cmd-m",
        "cmd-alt-m",
        "cmd-w",
        "cmd-alt-w",
        "cmd-c",
        "cmd-v",
        "cmd-x",
        "cmd-a",
        "cmd-z",
        "cmd-shift-z",
    ];

    /// The standard shortcuts ChiBeChi binds, each with its standard meaning.
    const STANDARD: [&str; 5] = [QUIT, SETTINGS, CLOSE_WINDOW, MINIMIZE, HIDE];

    /// ChiBeChi's own shortcuts.
    fn own() -> impl Iterator<Item = &'static str> {
        PAGES
            .into_iter()
            .chain([SEARCH, CHOOSE_ROW, OPEN_ROW, CLOSE_ROW])
    }

    fn key(shortcut: &str) -> (Modifiers, String) {
        let keystroke = Keystroke::parse_with_os(shortcut, OperatingSystem::Mac)
            .unwrap_or_else(|error| panic!("{shortcut} is not a keystroke: {error}"));
        (keystroke.modifiers, keystroke.key)
    }

    #[test]
    fn own_shortcuts_leave_macos_shortcuts_alone() {
        let macos: Vec<_> = MACOS.iter().map(|shortcut| key(shortcut)).collect();
        for shortcut in own().chain(STEPS.map(|(keys, _)| keys)) {
            assert!(
                !macos.contains(&key(shortcut)),
                "{shortcut} belongs to macOS"
            );
        }
    }

    #[test]
    fn standard_shortcuts_keep_their_macos_meaning() {
        for shortcut in STANDARD {
            assert!(MACOS.contains(&shortcut), "{shortcut} is not standard");
        }
    }

    #[test]
    fn each_shortcut_does_one_thing() {
        let shortcuts: Vec<_> = own().chain(STANDARD).collect();
        for (index, shortcut) in shortcuts.iter().enumerate() {
            for other in &shortcuts[index + 1..] {
                assert_ne!(key(shortcut), key(other), "{shortcut} and {other}");
            }
        }
    }
}
