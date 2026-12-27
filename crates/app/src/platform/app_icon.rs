//! Reads the icon of an App, the one Finder shows, from its bundle. It needs
//! no root and no Helper: every user can read a bundle.
//!
//! The UI asks for it directly, not through the Monitor: a read can take tens
//! of milliseconds, and the sampling thread would wait for the Monitor's lock
//! that long.

use std::path::Path;
use std::ptr;
use std::slice;

use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{
    NSBitmapImageRep, NSColorSpace, NSDeviceRGBColorSpace, NSGraphicsContext, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

/// The width and height of an icon on screen, in points.
pub const ICON_POINTS: u32 = 16;

/// The width and height of [`IconPixels`]: two pixels for each point, as a
/// Retina display has.
pub const ICON_PIXELS: u32 = ICON_POINTS * 2;

/// Red, green, blue and alpha, one byte each.
const BYTES_PER_PIXEL: usize = 4;

/// How many bytes an icon takes.
const ICON_BYTES: usize = (ICON_PIXELS * ICON_PIXELS) as usize * BYTES_PER_PIXEL;

/// An icon of [`ICON_PIXELS`] by [`ICON_PIXELS`], row by row from the top.
/// Each pixel is its red, green, blue and alpha in sRGB, and the colors are
/// multiplied by the alpha.
pub struct IconPixels(pub Vec<u8>);

/// Reads the icon of the App in `bundle_path`, or `None` when there is no
/// bundle by now, or macOS could not draw its icon.
///
/// It waits for macOS's icon service, so call it on a background thread.
/// AppKit does not limit these calls to the main thread, and the current
/// drawing context it sets is the one of its own thread.
pub fn read(bundle_path: &str) -> Option<IconPixels> {
    // macOS gives a picture of a blank page for a path with nothing there.
    if !Path::new(bundle_path).is_dir() {
        return None;
    }
    // A background thread may have no autorelease pool of its own.
    autoreleasepool(|_| {
        let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(bundle_path));
        let bitmap = empty_bitmap()?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        icon.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), points()));
        NSGraphicsContext::restoreGraphicsState_class();
        let data = bitmap.bitmapData();
        if data.is_null() {
            return None;
        }
        // SAFETY: `empty_bitmap` made the bitmap with ICON_PIXELS rows of
        // ICON_PIXELS times BYTES_PER_PIXEL bytes, one after the other, and
        // it lives until the bytes are copied.
        let bytes = unsafe { slice::from_raw_parts(data, ICON_BYTES) };
        Some(IconPixels(bytes.to_vec()))
    })
}

/// The size of an icon in points. Drawn at this size, macOS picks the
/// artwork it made for a small icon on a Retina display.
fn points() -> NSSize {
    NSSize::new(f64::from(ICON_POINTS), f64::from(ICON_POINTS))
}

/// A clear bitmap in sRGB for one icon.
fn empty_bitmap() -> Option<Retained<NSBitmapImageRep>> {
    let pixels = ICON_PIXELS as isize;
    let bytes_per_pixel = BYTES_PER_PIXEL as isize;
    // SAFETY: no planes, so the bitmap makes its own memory, and the color
    // space name is a constant of AppKit.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            ptr::null_mut(),
            pixels,
            pixels,
            8,
            bytes_per_pixel,
            true,
            false,
            NSDeviceRGBColorSpace,
            pixels * bytes_per_pixel,
            8 * bytes_per_pixel,
        )
    }?;
    let bitmap = bitmap.bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())?;
    bitmap.setSize(points());
    Some(bitmap)
}
