//! ChiBeChi's own icon in the Dock and the app switcher, while it runs. The
//! bundle never changes: a new icon in it would break its signature, which the
//! Helper checks.

use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::NSData;

/// Shows the picture in `png` as ChiBeChi's icon until it quits, or the icon of
/// its bundle again for `None`. Call it on the main thread: elsewhere it does
/// nothing.
pub fn show(png: Option<&[u8]>) {
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let image =
        png.and_then(|png| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png)));
    // SAFETY: AppKit takes nil here, which brings back the bundle's icon.
    unsafe {
        NSApplication::sharedApplication(main_thread).setApplicationIconImage(image.as_deref());
    }
}
