//! ChiBeChi's open windows.

use std::any::TypeId;

use gpui::App;
use gpui_component::Root;

/// Brings the open window whose view is a `V` to the front. Returns `false`
/// when no such window is open.
pub fn activate<V: 'static>(cx: &mut App) -> bool {
    let open_window = cx.windows().into_iter().find_map(|window| {
        let root = window.downcast::<Root>()?;
        let view_type = root.read(cx).ok()?.view().entity_type();
        (view_type == TypeId::of::<V>()).then_some(root)
    });
    let Some(root) = open_window else {
        return false;
    };
    root.update(cx, |_, window, _| window.activate_window())
        .ok();
    true
}
