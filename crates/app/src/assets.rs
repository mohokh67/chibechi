//! What ChiBeChi draws with besides colors: its typefaces and icons, built
//! into the program. The fonts are in `crates/app/fonts`, with their licenses.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

/// The typeface of all text that has no other.
pub const BODY_FONT: &str = "Geist";

/// The typeface of the values on cards, such as "12.3%". Its digits have one width, so a
/// value does not move while it changes.
pub const VALUE_FONT: &str = "Geist Mono";

/// The typeface of page titles in dark appearance. In light appearance they
/// use [`BODY_FONT`].
pub const DARK_TITLE_FONT: &str = "Instrument Serif";

const FONTS: [&[u8]; 5] = [
    include_bytes!("../fonts/Geist-Regular.ttf"),
    include_bytes!("../fonts/Geist-Medium.ttf"),
    include_bytes!("../fonts/Geist-SemiBold.ttf"),
    include_bytes!("../fonts/GeistMono-Regular.ttf"),
    include_bytes!("../fonts/InstrumentSerif-Regular.ttf"),
];

/// Makes the typefaces usable. If macOS refuses them, it draws the text with
/// its own font.
pub fn load_fonts(cx: &App) {
    if let Err(error) = cx.text_system().add_fonts(FONTS.map(Cow::Borrowed).into()) {
        eprintln!("ChiBeChi could not load its fonts: {error}");
    }
}

// The sidebar's icons that gpui-component's own controls do not use, so its
// default bundle leaves them out.
gpui_kit_assets::icon_assets!(
    PageIcons,
    [
        ArrowDownUp,
        Cpu,
        EthernetPort,
        Gpu,
        HardDrive,
        LayoutDashboard,
        ListTree,
        MemoryStick,
        Stethoscope,
        Thermometer,
    ]
);

/// The icons of gpui-component's controls and of the sidebar.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match PageIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => gpui_kit_assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut icons = PageIcons.list(path)?;
        icons.extend(gpui_kit_assets::Assets.list(path)?);
        Ok(icons)
    }
}
