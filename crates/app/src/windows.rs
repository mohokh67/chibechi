//! ChiBeChi's open windows.

use std::rc::Rc;

use gpui::{Action, App, Entity, WindowHandle};
use gpui_component::Root;

/// Runs `handler` for the action `A`, app-wide, after the window it came
/// through is done with it. A key press and a menu both send an action through
/// the active window, and until that is done gpui gives nobody access to that
/// window: it looks closed to [`find`], and an update of it fails.
pub fn on_action<A: Action + Clone>(cx: &mut App, handler: impl Fn(&A, &mut App) + 'static) {
    let handler = Rc::new(handler);
    cx.on_action(move |action: &A, cx| {
        let (handler, action) = (handler.clone(), action.clone());
        cx.defer(move |cx| handler(&action, cx));
    });
}

/// The open window whose view is a `V`, and that view. Not for use while a
/// window handles an event: see [`on_action`].
pub fn find<V: 'static>(cx: &App) -> Option<(WindowHandle<Root>, Entity<V>)> {
    cx.windows().into_iter().find_map(|window| {
        let root = window.downcast::<Root>()?;
        let view = root.read(cx).ok()?.view().clone().downcast::<V>().ok()?;
        Some((root, view))
    })
}

/// Brings the open window whose view is a `V` to the front. Returns `false`
/// when no such window is open.
pub fn activate<V: 'static>(cx: &mut App) -> bool {
    let Some((root, _)) = find::<V>(cx) else {
        return false;
    };
    root.update(cx, |_, window, _| window.activate_window())
        .ok();
    true
}
