//! ChiBeChi's colors, safe for color-blind users.
//!
//! The user picks the colors of the Levels in Settings ([`LevelColors`]). The
//! same three colors work in dark and light appearance. In Classic, the
//! default, each Level is a tint: a base color from color-blind-safe palettes
//! (Paul Tol's teal, a golden yellow and the Okabe-Ito vermilion), drawn at
//! [`TINT_OPACITY`] over the window background, so text on top stays readable.
//! The others are at full strength, with dark text on top. Over its color,
//! each Level has its own pattern (none, lines, checks), so the Levels differ
//! by more than color: [`level_area`]. [`plot_colors`] gives the colors that
//! fill a chart.
//!
//! [`follow_system_appearance`] gives gpui-component's controls ChiBeChi's own
//! look: [`LUMEN`] in dark appearance and [`CORAL`] in light appearance.
//! [`init`] makes macOS give ChiBeChi's windows the appearance picked in
//! Settings, so that setting needs no colors of its own.
//!
//! The tests simulate color blindness and measure contrast on both looks, so
//! keep them passing when a color changes.

use chibechi_core::{Appearance, ChartFill, Level, LevelColors};
use gpui::{
    App, Background, Div, Hsla, ParentElement, Styled, Window, WindowAppearance, canvas,
    checkerboard, div, fill, pattern_slash, px, rgb,
};
use gpui_component::{ActiveTheme, Theme, ThemeColor};

use crate::assets::{BODY_FONT, VALUE_FONT};
use crate::settings;

/// How strongly a Classic Level color covers the background.
const TINT_OPACITY: f32 = 0.35;

/// How strongly the Level colors cover a chart: bands alone, the area under
/// the line alone, and the two together. Together they are as strong under the
/// line as that area alone. Stronger ones hide the white line on yellow.
const BAND_OPACITY: f32 = 0.5;
const UNDER_LINE_OPACITY: f32 = 0.6;
const FAINT_BAND_OPACITY: f32 = 0.2;
const UNDER_LINE_ON_BAND_OPACITY: f32 = 0.5;

/// How strongly [`open_to_network_row`] covers the row.
const ROW_TINT_OPACITY: f32 = 0.12;

/// How strongly a Level's pattern covers its color: a darker shade on a
/// Classic tint, and black on a color at full strength.
const PATTERN_OPACITY: f32 = 0.6;
const BLACK_PATTERN_OPACITY: f32 = 0.35;

/// Text on a Level color at full strength, in both appearances.
const TEXT_ON_LEVEL: u32 = 0x090714;

/// The yellow pattern's diagonal lines, and the gaps between them, in points.
const LINE_WIDTH: f32 = 1.;
const LINE_GAP: f32 = 3.;

/// The side of a square of the red pattern's check, in points.
const CHECK_SIZE: f32 = 2.;

/// The color of `level`, without its pattern: only for something that also
/// gives the Level's name in text, such as a Level chip. Elsewhere use
/// [`level_area`].
pub fn level_color(level: Level, cx: &App) -> Hsla {
    color_in(settings::get(cx).level_colors, level)
}

/// The color of text on [`level_color`].
pub fn text_on_level(cx: &App) -> Hsla {
    text_in(settings::get(cx).level_colors, cx.theme())
}

/// An area in `level`'s color with its pattern on top, for a chart's rail, a
/// bar, a timeline cell or a legend swatch. The pattern tells the Levels
/// apart without color: none for green, diagonal lines for yellow and a
/// fine check for red.
pub fn level_area(level: Level, cx: &App) -> Div {
    level_area_in(settings::get(cx).level_colors, level)
}

/// [`level_area`] in `colors`, which need not be the picked ones.
pub fn level_area_in(colors: LevelColors, level: Level) -> Div {
    // Painted, not a background, because only painting knows the screen's
    // scale, which the pattern sizes need.
    let pattern = pattern_color(colors, level).is_some().then(|| {
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                if let Some(pattern) = level_pattern(colors, level, window.scale_factor()) {
                    window.paint_quad(fill(bounds, pattern));
                }
            },
        )
        .absolute()
        .inset_0()
    });
    div()
        .relative()
        .overflow_hidden()
        .bg(color_in(colors, level))
        .children(pattern)
}

/// What fills the part of a chart that has the values of one Level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotColors {
    /// Over the full width.
    pub band: Option<Hsla>,
    /// Under the line, on top of the band.
    pub under_line: Option<Hsla>,
}

/// What fills `level`'s part of a chart, as picked in Settings. It has no
/// pattern, which would hide the line: the rail beside the chart has it.
pub fn plot_colors(level: Level, cx: &App) -> PlotColors {
    let settings = settings::get(cx);
    plot_colors_in(settings.level_colors, settings.chart_fill, level)
}

fn plot_colors_in(colors: LevelColors, fill: ChartFill, level: Level) -> PlotColors {
    let (band, under_line) = match fill {
        ChartFill::StripOnly => (None, None),
        ChartFill::Bands => (Some(BAND_OPACITY), None),
        ChartFill::UnderLine => (None, Some(UNDER_LINE_OPACITY)),
        ChartFill::BandsAndUnderLine => {
            (Some(FAINT_BAND_OPACITY), Some(UNDER_LINE_ON_BAND_OPACITY))
        }
    };
    let color = |opacity| rgb(base(colors, level)).alpha(opacity).into();
    PlotColors {
        band: band.map(color),
        under_line: under_line.map(color),
    }
}

/// The background of the row of a Listening Port open to the network. The
/// row's Exposure says it in words; the tint only makes it stand out.
pub fn open_to_network_row(theme: &ThemeColor) -> Hsla {
    theme.warning.opacity(ROW_TINT_OPACITY)
}

fn base(colors: LevelColors, level: Level) -> u32 {
    let [green, yellow, red] = match colors {
        LevelColors::Classic => [0x44AA99, 0xF5C710, 0xD55E00],
        LevelColors::Bold => [0x2BC4A9, 0xFFC800, 0xF0620A],
        LevelColors::TrafficLight => [0x27CA67, 0xF7D107, 0xEB3C3C],
        LevelColors::Neon => [0x00F0A0, 0xFFDD00, 0xFF2E63],
        LevelColors::Sunset => [0x14B8A6, 0xFF9F1C, 0xEE2F55],
        LevelColors::Candy => [0xAAE721, 0xF78F41, 0xEB4493],
    };
    match level {
        Level::Green => green,
        Level::Yellow => yellow,
        Level::Red => red,
    }
}

fn color_in(colors: LevelColors, level: Level) -> Hsla {
    let opacity = match colors {
        LevelColors::Classic => TINT_OPACITY,
        _ => 1.,
    };
    rgb(base(colors, level)).alpha(opacity).into()
}

/// The color of text on any Level's color in `colors`.
fn text_in(colors: LevelColors, theme: &ThemeColor) -> Hsla {
    match colors {
        LevelColors::Classic => theme.foreground,
        _ => solid(TEXT_ON_LEVEL),
    }
}

/// The color of `level`'s pattern, darker than the color of the Level, so the
/// pattern shows on it.
fn pattern_color(colors: LevelColors, level: Level) -> Option<Hsla> {
    let (shade, opacity) = match (level, colors) {
        (Level::Green, _) => return None,
        (Level::Yellow, LevelColors::Classic) => (0x947600, PATTERN_OPACITY),
        (Level::Red, LevelColors::Classic) => (0x8F3E00, PATTERN_OPACITY),
        _ => (0x000000, BLACK_PATTERN_OPACITY),
    };
    Some(rgb(shade).alpha(opacity).into())
}

/// `level`'s pattern on a screen with `scale` device pixels to a point (2 on
/// a Retina display). gpui draws pattern sizes in device pixels, so they are
/// scaled here to look the same on every screen.
fn level_pattern(colors: LevelColors, level: Level, scale: f32) -> Option<Background> {
    let color = pattern_color(colors, level)?;
    match level {
        Level::Green => None,
        Level::Yellow => Some(pattern_slash(color, LINE_WIDTH * scale, LINE_GAP * scale)),
        Level::Red => Some(checkerboard(color, CHECK_SIZE * scale)),
    }
}

/// Gives every window, its title bar included, the appearance picked in
/// Settings, now and after each change. Call it before the first window opens,
/// so that its first frame has the right look. A change also draws every window
/// again, so new Level colors show before the next Sample.
pub fn init(cx: &mut App) {
    let apply = |cx: &mut App| {
        cx.set_window_appearance(forced_appearance(settings::get(cx).appearance));
    };
    apply(cx);
    settings::observe_app(cx, move |cx| {
        apply(cx);
        cx.refresh_windows();
    });
}

/// The appearance macOS must give ChiBeChi's windows, or `None` to follow the
/// Mac's own.
fn forced_appearance(appearance: Appearance) -> Option<WindowAppearance> {
    match appearance {
        Appearance::System => None,
        Appearance::Light => Some(WindowAppearance::Light),
        Appearance::Dark => Some(WindowAppearance::Dark),
    }
}

/// Follows the dark or light appearance macOS gives `window` (the Mac's own,
/// or the one picked in Settings: [`init`]), now and whenever it changes, with
/// ChiBeChi's own look for each: [`LUMEN`] when dark and [`CORAL`] when light.
/// gpui-component's theme starts in light appearance.
pub fn follow_system_appearance(window: &mut Window, cx: &mut App) {
    use_system_appearance(window, cx);
    window
        .observe_window_appearance(use_system_appearance)
        .detach();
}

fn use_system_appearance(window: &mut Window, cx: &mut App) {
    // Syncing loads gpui-component's own look back, so ChiBeChi's goes on top
    // each time.
    Theme::sync_system_appearance(Some(window), cx);
    Theme::update(cx, |theme| {
        let look = if theme.mode.is_dark() { LUMEN } else { CORAL };
        theme.colors = look.colors(theme.colors);
        theme.font_family = BODY_FONT.into();
        theme.mono_font_family = VALUE_FONT.into();
        theme.radius = px(6.);
        theme.radius_lg = px(look.card_radius);
    });
}

/// The colors of one appearance, each named for what it does.
struct Look {
    /// The window behind everything.
    paper: u32,
    /// The sidebar and the heads of tables.
    paper_2: u32,
    /// A control, and what is under the pointer.
    paper_3: u32,
    /// Cards, tables, popovers and dialogs.
    card: u32,
    /// Every second row of a table.
    striped: u32,
    /// The selected row, page or choice.
    selected: u32,
    /// Lines around and between things.
    rule: u32,
    /// Lines around controls, and a switch that is off.
    rule_2: u32,
    ink: u32,
    ink_2: u32,
    muted: u32,
    /// The main button, and the text on it.
    accent: u32,
    on_accent: u32,
    /// The accent where it must be readable: links, a switch that is on.
    accent_text: u32,
    /// Text on [`Look::accent_text`] and on the three colors below.
    on_strong: u32,
    success: u32,
    warning: u32,
    danger: u32,
    /// The keyboard focus. gpui-component draws it at half strength, so it is
    /// stronger than the accent.
    ring: u32,
    card_radius: f32,
}

/// Dark appearance, after Hallmark's Lumen theme: violet black with amber.
const LUMEN: Look = Look {
    paper: 0x060510,
    paper_2: 0x0D0B19,
    paper_3: 0x1C182D,
    card: 0x0D0B19,
    striped: 0x120F20,
    selected: 0x352D5C,
    rule: 0x262436,
    rule_2: 0x3D3951,
    ink: 0xF3F0F8,
    ink_2: 0xCFCCD8,
    muted: 0xA29EB0,
    accent: 0xFFA54B,
    on_accent: 0x090714,
    accent_text: 0xFFA54B,
    on_strong: 0x090714,
    success: 0x6FC884,
    warning: 0xEEBC4A,
    danger: 0xF47C70,
    ring: 0xFFC58A,
    card_radius: 10.,
};

/// Light appearance, after Hallmark's Coral theme: warm grey with coral.
const CORAL: Look = Look {
    paper: 0xF8F4F1,
    paper_2: 0xF1ECE8,
    paper_3: 0xE8E1DD,
    card: 0xFDFBF8,
    striped: 0xF8F4F1,
    selected: 0xEFC0B6,
    rule: 0xD9D3CF,
    rule_2: 0xC7BFBA,
    ink: 0x1D1614,
    ink_2: 0x312926,
    muted: 0x544C48,
    accent: 0xEF8B7B,
    on_accent: 0x1D1614,
    accent_text: 0x94241A,
    on_strong: 0xFDFBF8,
    success: 0x196632,
    warning: 0x7E4E00,
    danger: 0xA91518,
    ring: 0x3E0F0A,
    card_radius: 8.,
};

impl Look {
    /// `colors` with the colors of ChiBeChi's pages and controls replaced by
    /// this look's.
    fn colors(&self, mut colors: ThemeColor) -> ThemeColor {
        let [paper, paper_2, paper_3, card, selected] = [
            self.paper,
            self.paper_2,
            self.paper_3,
            self.card,
            self.selected,
        ]
        .map(solid);
        let [rule, rule_2, ink, ink_2, muted] =
            [self.rule, self.rule_2, self.ink, self.ink_2, self.muted].map(solid);
        let [accent_text, on_strong, success, warning, danger] = [
            self.accent_text,
            self.on_strong,
            self.success,
            self.warning,
            self.danger,
        ]
        .map(solid);

        colors.background = paper;
        colors.foreground = ink;
        colors.muted = paper_3;
        colors.muted_foreground = muted;
        colors.border = rule;
        colors.input = rule_2;
        colors.caret = accent_text;
        colors.ring = solid(self.ring);
        colors.selection = selected;
        colors.accent = paper_3;
        colors.accent_foreground = ink;

        colors.group_box = card;
        colors.group_box_foreground = ink;
        colors.popover = card;
        colors.popover_foreground = ink;
        colors.title_bar = paper;
        colors.title_bar_border = rule;

        colors.sidebar = paper_2;
        colors.sidebar_foreground = ink_2;
        colors.sidebar_border = rule;
        colors.sidebar_accent = selected;
        colors.sidebar_accent_foreground = ink;

        colors.table = card;
        colors.table_even = solid(self.striped);
        colors.table_head = paper_2;
        colors.table_head_foreground = muted;
        colors.table_hover = paper_3;
        colors.table_active = selected;
        colors.table_active_border = accent_text;
        colors.table_row_border = rule;
        colors.list = card;
        colors.list_hover = paper_3;
        colors.list_active = selected;

        colors.button = card;
        colors.button_foreground = ink;
        colors.button_hover = paper_3;
        colors.button_active = selected;
        colors.secondary = paper_3;
        colors.secondary_foreground = ink;
        colors.secondary_hover = solid(self.rule);
        colors.secondary_active = selected;

        colors.primary = accent_text;
        colors.primary_hover = accent_text.opacity(0.9);
        colors.primary_active = accent_text.opacity(0.8);
        colors.primary_foreground = on_strong;
        colors.button_primary = solid(self.accent);
        colors.button_primary_hover = colors.button_primary.opacity(0.9);
        colors.button_primary_active = colors.button_primary.opacity(0.8);
        colors.button_primary_foreground = solid(self.on_accent);
        colors.switch = rule_2;
        colors.switch_thumb = card;
        colors.link = accent_text;
        colors.link_hover = accent_text;
        colors.link_active = accent_text;
        colors.info = accent_text;
        colors.info_foreground = on_strong;

        colors.success = success;
        colors.success_foreground = on_strong;
        colors.warning = warning;
        colors.warning_foreground = on_strong;
        colors.danger = danger;
        colors.danger_foreground = on_strong;
        colors.button_danger = danger;
        colors.button_danger_hover = danger.opacity(0.9);
        colors.button_danger_active = danger.opacity(0.8);
        colors.button_danger_foreground = on_strong;

        colors.chart_grid = rule;
        colors.scrollbar = paper.opacity(0.);
        colors.scrollbar_thumb = rule_2;
        colors.scrollbar_thumb_hover = muted;
        colors
    }
}

fn solid(color: u32) -> Hsla {
    rgb(color).into()
}

#[cfg(test)]
mod tests {
    //! A color-blindness simulator: the Machado, Oliveira and Fernandes (2009)
    //! model at full severity, with distances measured in the OKLab color
    //! space, where 0.02 is about the smallest difference people notice.
    //! Contrast ratios are WCAG 2's: 4.5 for text, 3 for lines and focus.

    use gpui::Rgba;

    use super::*;

    const LEVELS: [Level; 3] = [Level::Green, Level::Yellow, Level::Red];

    /// Each kind of color vision, as a matrix on linear RGB.
    const VISIONS: [(&str, [[f32; 3]; 3]); 4] = [
        (
            "normal",
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ),
        (
            "protanopia",
            [
                [0.152286, 1.052583, -0.204868],
                [0.114503, 0.786281, 0.099216],
                [-0.003882, -0.048116, 1.051998],
            ],
        ),
        (
            "deuteranopia",
            [
                [0.367322, 0.860646, -0.227968],
                [0.280085, 0.672501, 0.047413],
                [-0.011820, 0.042940, 0.968881],
            ],
        ),
        (
            "tritanopia",
            [
                [1.255528, -0.076749, -0.178779],
                [-0.078411, 0.930809, 0.147602],
                [0.004733, 0.691367, 0.303900],
            ],
        ),
    ];

    /// The smallest OKLab distance two colors that mean different things may
    /// have: three times the smallest difference people notice.
    const MIN_DISTANCE: f32 = 0.06;

    /// The smallest contrast ratio for text.
    const TEXT_CONTRAST: f32 = 4.5;

    /// The smallest contrast ratio for a chart line or a focus ring.
    const LINE_CONTRAST: f32 = 3.0;

    /// How strongly gpui-component draws the ring around a focused control
    /// (its private `FOCUS_RING_OPACITY`). A control with no border, such as a
    /// row of a top list or a "?" button, shows nothing else.
    const RING_OPACITY: f32 = 0.5;

    /// The gpui-component themes as ChiBeChi shows them.
    fn themes() -> [(&'static str, ThemeColor); 2] {
        [
            ("light", CORAL.colors(*ThemeColor::light())),
            ("dark", LUMEN.colors(*ThemeColor::dark())),
        ]
    }

    /// What a Level area or a chart can be on: a card, or the page itself.
    fn surfaces(theme: &ThemeColor) -> [Hsla; 2] {
        [theme.background, theme.group_box]
    }

    /// Every Level in every set of colors on every surface.
    fn level_surfaces(
        theme: &ThemeColor,
    ) -> impl Iterator<Item = (LevelColors, Level, Hsla)> + use<> {
        let surfaces = surfaces(theme);
        LevelColors::ALL.into_iter().flat_map(move |colors| {
            LEVELS
                .into_iter()
                .flat_map(move |level| surfaces.map(|surface| (colors, level, surface)))
        })
    }

    /// Fails unless the three Levels look apart, as `seen` on the screen.
    fn assert_levels_apart(seen: [Rgba; 3], what: &str) {
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            assert_apart(
                seen[a],
                seen[b],
                &format!("{:?} and {:?} in {what}", LEVELS[a], LEVELS[b]),
            );
        }
    }

    /// What the screen shows of a chart's fill on `surface`: the band, and the
    /// area under the line on top of it.
    fn plot_seen(plot: PlotColors, surface: Hsla) -> (Rgba, Rgba) {
        let band = plot
            .band
            .map_or_else(|| surface.into(), |color| over(color, surface));
        let under_line = plot.under_line.map_or(band, |color| over(color, band));
        (band, under_line)
    }

    #[test]
    fn only_light_and_dark_replace_the_macs_own_appearance() {
        assert_eq!(
            Appearance::ALL.map(forced_appearance),
            [
                None,
                Some(WindowAppearance::Light),
                Some(WindowAppearance::Dark)
            ]
        );
    }

    #[test]
    fn level_colors_stay_apart_under_color_blindness() {
        for (appearance, theme) in themes() {
            for surface in surfaces(&theme) {
                for colors in LevelColors::ALL {
                    assert_levels_apart(
                        LEVELS.map(|level| over(color_in(colors, level), surface)),
                        &format!("{colors} in {appearance}"),
                    );
                }
            }
        }
    }

    /// For bands with the area under the line, this checks that area: the
    /// bands are faint on purpose, and only go on from it.
    #[test]
    fn chart_fills_stay_apart_under_color_blindness() {
        for (appearance, theme) in themes() {
            for surface in surfaces(&theme) {
                for colors in LevelColors::ALL {
                    for fill in ChartFill::ALL {
                        if fill == ChartFill::StripOnly {
                            continue;
                        }
                        assert_levels_apart(
                            LEVELS.map(|level| {
                                plot_seen(plot_colors_in(colors, fill, level), surface).1
                            }),
                            &format!("{colors}, {fill}, in {appearance}"),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_chart_line_stands_out_on_every_chart_fill() {
        for (appearance, theme) in themes() {
            for (colors, level, surface) in level_surfaces(&theme) {
                for fill in ChartFill::ALL {
                    let (band, under_line) =
                        plot_seen(plot_colors_in(colors, fill, level), surface);
                    for background in [band, under_line] {
                        let ratio = contrast(theme.foreground, background);
                        assert!(
                            ratio >= LINE_CONTRAST,
                            "line on {level:?} of {colors}, {fill}, in {appearance}: {ratio:.2}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_chart_has_no_fill_until_the_user_picks_one() {
        let settings = chibechi_core::Settings::default();
        for level in LEVELS {
            assert_eq!(
                plot_colors_in(settings.level_colors, settings.chart_fill, level),
                PlotColors {
                    band: None,
                    under_line: None
                }
            );
        }
    }

    #[test]
    fn level_patterns_show_under_color_blindness() {
        for (appearance, theme) in themes() {
            for (colors, level, surface) in level_surfaces(&theme) {
                let tint = over(color_in(colors, level), surface);
                if let Some(color) = pattern_color(colors, level) {
                    assert_apart(
                        over(color, tint),
                        tint,
                        &format!("{level:?}'s pattern and color of {colors} in {appearance}"),
                    );
                }
            }
        }
    }

    #[test]
    fn level_patterns_differ() {
        for colors in LevelColors::ALL {
            let patterns = LEVELS.map(|level| {
                level_pattern(colors, level, 1.).map(|pattern| format!("{pattern:?}"))
            });
            assert_eq!(patterns[0], None, "green of {colors} has no pattern");
            assert!(patterns[1].is_some() && patterns[2].is_some());
            assert_ne!(
                patterns[1], patterns[2],
                "yellow and red of {colors} need different patterns"
            );
        }
    }

    /// gpui sizes patterns in device pixels, so a pattern must grow with the
    /// screen's scale to keep its size in points.
    #[test]
    fn level_patterns_follow_the_screen_scale() {
        for level in [Level::Yellow, Level::Red] {
            let pattern =
                |scale| format!("{:?}", level_pattern(LevelColors::Classic, level, scale));
            assert_ne!(pattern(1.), pattern(2.), "{level:?} on a Retina display");
        }
    }

    /// Level chips write text on the color.
    #[test]
    fn text_stands_out_on_level_colors() {
        for (appearance, theme) in themes() {
            for (colors, level, surface) in level_surfaces(&theme) {
                let tint = over(color_in(colors, level), surface);
                let ratio = contrast(text_in(colors, &theme), tint);
                assert!(
                    ratio >= TEXT_CONTRAST,
                    "text on {level:?} of {colors} in {appearance}: {ratio:.2}"
                );
            }
        }
    }

    #[test]
    fn text_is_readable() {
        for (appearance, theme) in themes() {
            let info_notice = over(theme.info.opacity(0.15), theme.background).into();
            let selected_row = over(theme.table_active, theme.table).into();
            let pairs = [
                ("text", theme.foreground, theme.background),
                ("muted text", theme.muted_foreground, theme.background),
                ("link", theme.link, theme.background),
                ("Done", theme.success, theme.background),
                ("Refused", theme.warning, theme.background),
                ("Failed", theme.danger, theme.background),
                ("Suspended tag", theme.warning_foreground, theme.warning),
                (
                    "Force Kill button",
                    theme.button_danger_foreground,
                    theme.button_danger,
                ),
                ("sidebar", theme.sidebar_foreground, theme.sidebar),
                (
                    "active sidebar item",
                    theme.sidebar_accent_foreground,
                    theme.sidebar_accent,
                ),
                ("selected row", theme.foreground, selected_row),
                ("striped row", theme.foreground, theme.table_even),
                ("version notice", theme.foreground, info_notice),
                ("popover", theme.popover_foreground, theme.popover),
                ("text on a card", theme.foreground, theme.group_box),
                (
                    "muted text on a card",
                    theme.muted_foreground,
                    theme.group_box,
                ),
                ("link on a card", theme.link, theme.group_box),
                ("table head", theme.table_head_foreground, theme.table_head),
            ];
            for (name, text, background) in pairs {
                let ratio = contrast(text, over(background, theme.background));
                assert!(ratio >= TEXT_CONTRAST, "{name} in {appearance}: {ratio:.2}");
            }
        }
    }

    /// The text of the pages with a table: every kind of text on every kind
    /// of row.
    #[test]
    fn table_text_is_readable_on_every_row() {
        let mut faint = Vec::new();
        for (appearance, theme) in themes() {
            for (row, background) in rows(&theme) {
                for (name, text) in [
                    ("text", theme.foreground),
                    // A value of an idle Process, "Unavailable", a host name.
                    ("muted text", theme.muted_foreground),
                    // A value that needs the Helper.
                    ("link", theme.link),
                ] {
                    let ratio = contrast(text, background);
                    if ratio < TEXT_CONTRAST {
                        faint.push(format!("{name} on a {row} row in {appearance}: {ratio:.2}"));
                    }
                }
            }
        }
        assert!(faint.is_empty(), "{faint:#?}");
    }

    /// The text of what the newer pages and windows draw on a color of its
    /// own.
    #[test]
    fn text_of_cards_dialogs_and_controls_is_readable() {
        for (appearance, theme) in themes() {
            let pairs = [
                (
                    "Open to network tag",
                    theme.warning_foreground,
                    theme.warning,
                ),
                (
                    "This Mac only tag",
                    theme.secondary_foreground,
                    theme.secondary,
                ),
                // An Overview tile under the pointer.
                ("tile", theme.foreground, theme.list_hover),
                (
                    "muted text on a tile",
                    theme.muted_foreground,
                    theme.list_hover,
                ),
                (
                    "muted text in a popover",
                    theme.muted_foreground,
                    theme.popover,
                ),
                (
                    "Install Helper button",
                    theme.button_primary_foreground,
                    theme.button_primary,
                ),
                // The picked time range, view or section.
                (
                    "picked button",
                    theme.button_foreground,
                    theme.button_active,
                ),
                (
                    "Limited Mode link in the sidebar",
                    theme.link,
                    theme.sidebar,
                ),
            ];
            for (name, text, background) in pairs {
                let ratio = contrast(text, over(background, theme.background));
                assert!(ratio >= TEXT_CONTRAST, "{name} in {appearance}: {ratio:.2}");
            }
        }
    }

    /// Shapes with a meaning and no text on them.
    #[test]
    fn marks_and_bars_stand_out() {
        for (appearance, theme) in themes() {
            let pairs = [
                // A Finding's bars for a metric with no Levels.
                ("Diagnosis bar", theme.muted_foreground, theme.group_box),
                ("chart line", theme.foreground, theme.group_box),
                ("picked moment", theme.link, theme.group_box),
                ("Limited Mode dot", theme.warning, theme.sidebar),
                ("Full data dot", theme.success, theme.sidebar),
                ("Helper notice border", theme.warning, theme.background),
                ("switch that is on", theme.primary, theme.background),
            ];
            for (name, mark, background) in pairs {
                let ratio = contrast(mark, over(background, theme.background));
                assert!(ratio >= LINE_CONTRAST, "{name} in {appearance}: {ratio:.2}");
            }
        }
    }

    /// The colors that only help find what the words next to them say, and
    /// so must still differ for every kind of color vision.
    #[test]
    fn port_and_mode_colors_stay_apart_under_color_blindness() {
        for (appearance, theme) in themes() {
            assert_apart(
                over(theme.warning, theme.background),
                over(theme.secondary, theme.background),
                &format!("the two Exposure tags in {appearance}"),
            );
            assert_apart(
                over(theme.primary, theme.background),
                over(theme.switch, theme.background),
                &format!("a switch on and off in {appearance}"),
            );
        }
    }

    /// Every background a table row can have, by name.
    fn rows(theme: &ThemeColor) -> [(&'static str, Rgba); 5] {
        let plain = over(theme.table, theme.background);
        let striped = over(theme.table_even, plain);
        let open = open_to_network_row(theme);
        [
            ("plain", plain),
            ("striped", striped),
            ("open to network", over(open, plain)),
            ("striped open to network", over(open, striped)),
            ("selected", over(theme.table_active, plain)),
        ]
    }

    #[test]
    fn keyboard_focus_stands_out() {
        for (appearance, theme) in themes() {
            for (name, background) in [
                ("a page", theme.background),
                ("the sidebar", theme.sidebar),
                ("a card", theme.group_box),
                ("a popover or dialog", theme.popover),
                ("a table", theme.table),
            ] {
                let background = over(background, theme.background);
                let ring = contrast(theme.ring.opacity(RING_OPACITY), background);
                assert!(
                    ring >= LINE_CONTRAST,
                    "focus ring on {name} in {appearance}: {ring:.2}"
                );
            }
            let selected = over(theme.table_active, theme.table);
            for (name, row) in rows(&theme)
                .into_iter()
                .filter(|(name, _)| *name != "selected")
            {
                assert_apart(
                    selected,
                    row,
                    &format!("selected row and {name} row in {appearance}"),
                );
            }
        }
    }

    /// Fails unless `a` and `b` look apart for every kind of color vision.
    fn assert_apart(a: Rgba, b: Rgba, what: &str) {
        for (vision, matrix) in VISIONS {
            let distance = distance(
                oklab(simulate(matrix, linear(a))),
                oklab(simulate(matrix, linear(b))),
            );
            assert!(
                distance >= MIN_DISTANCE,
                "{what} are {distance:.3} apart for {vision} vision"
            );
        }
    }

    /// What the screen shows for `color` drawn over the opaque `background`.
    /// Like the GPU, it blends the encoded sRGB values.
    fn over(color: impl Into<Rgba>, background: impl Into<Rgba>) -> Rgba {
        let (color, background) = (color.into(), background.into());
        let blend = |top: f32, bottom: f32| color.a * top + (1.0 - color.a) * bottom;
        Rgba {
            r: blend(color.r, background.r),
            g: blend(color.g, background.g),
            b: blend(color.b, background.b),
            a: 1.0,
        }
    }

    /// The WCAG contrast ratio of `text` on the opaque `background`.
    fn contrast(text: impl Into<Rgba>, background: Rgba) -> f32 {
        let luminance = |color: Rgba| {
            let [r, g, b] = linear(color);
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let text = luminance(over(text, background));
        let background = luminance(background);
        (text.max(background) + 0.05) / (text.min(background) + 0.05)
    }

    fn linear(color: Rgba) -> [f32; 3] {
        [color.r, color.g, color.b].map(|encoded| {
            if encoded <= 0.04045 {
                encoded / 12.92
            } else {
                ((encoded + 0.055) / 1.055).powf(2.4)
            }
        })
    }

    fn simulate(matrix: [[f32; 3]; 3], color: [f32; 3]) -> [f32; 3] {
        matrix
            .map(|row| (row[0] * color[0] + row[1] * color[1] + row[2] * color[2]).clamp(0.0, 1.0))
    }

    fn oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        a.iter()
            .zip(b)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f32>()
            .sqrt()
    }
}
