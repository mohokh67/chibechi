//! ChiBeChi's own icon, as picked in Settings. macOS shows a pick only while
//! ChiBeChi runs; Finder, and the Dock after ChiBeChi quits, show the icon in
//! the bundle, which is Che. `scripts/make-icons.sh` makes the pictures.

use chibechi::platform::dock_icon;
use chibechi_core::DockIcon;
use gpui::App;

use crate::settings;

/// The picture of `icon`, as PNG.
pub fn picture(icon: DockIcon) -> &'static [u8] {
    match icon {
        DockIcon::Che => include_bytes!("../icons/che.png"),
        DockIcon::What => include_bytes!("../icons/what.png"),
        DockIcon::Curious => include_bytes!("../icons/curious.png"),
    }
}

/// Gives ChiBeChi the icon picked in Settings, now and after each change.
pub fn init(cx: &mut App) {
    init_with(dock_icon::show, cx);
}

/// `show` gets the picture to show, or `None` for the icon of the bundle.
fn init_with(show: impl Fn(Option<&'static [u8]>) + 'static, cx: &mut App) {
    // What macOS shows when ChiBeChi starts.
    let mut shown = DockIcon::Che;
    let mut apply = move |cx: &mut App| {
        let picked = settings::get(cx).dock_icon;
        if picked != shown {
            shown = picked;
            show((picked != DockIcon::Che).then(|| picture(picked)));
        }
    };
    apply(cx);
    settings::observe_app(cx, apply);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use chibechi_core::Appearance;
    use gpui::TestAppContext;

    use super::*;

    /// What macOS was given to show, in order.
    type Shown = Rc<RefCell<Vec<Option<&'static [u8]>>>>;

    /// Starts with `picked` in the saved Settings.
    fn start(picked: DockIcon, cx: &mut TestAppContext) -> Shown {
        let shown = Shown::default();
        let log = shown.clone();
        cx.update(|cx| {
            settings::init_unsaved(cx);
            settings::update(cx, |settings| settings.dock_icon = picked);
            init_with(move |picture| log.borrow_mut().push(picture), cx);
        });
        shown
    }

    fn pick(icon: DockIcon, cx: &mut TestAppContext) {
        cx.update(|cx| settings::update(cx, |settings| settings.dock_icon = icon));
    }

    #[gpui::test]
    fn a_saved_pick_shows_at_launch(cx: &mut TestAppContext) {
        let shown = start(DockIcon::Curious, cx);

        assert_eq!(*shown.borrow(), [Some(picture(DockIcon::Curious))]);
    }

    #[gpui::test]
    fn a_pick_shows_at_once_and_che_brings_back_the_icon_of_the_bundle(cx: &mut TestAppContext) {
        let shown = start(DockIcon::Che, cx);
        assert!(shown.borrow().is_empty());

        pick(DockIcon::What, cx);
        assert_eq!(*shown.borrow(), [Some(picture(DockIcon::What))]);

        pick(DockIcon::Che, cx);
        assert_eq!(*shown.borrow(), [Some(picture(DockIcon::What)), None]);
    }

    #[gpui::test]
    fn a_change_of_another_setting_leaves_the_icon_alone(cx: &mut TestAppContext) {
        let shown = start(DockIcon::What, cx);

        cx.update(|cx| settings::update(cx, |settings| settings.appearance = Appearance::Dark));

        assert_eq!(shown.borrow().len(), 1);
    }
}
