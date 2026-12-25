//! ChiBeChi's open windows.

use gpui::{App, Entity, WindowHandle};
use gpui_component::Root;

/// The open window whose view is a `V`, and that view.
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
