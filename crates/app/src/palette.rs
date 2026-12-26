//! ChiBeChi's colors, safe for color-blind users.
//!
//! Each Level is a tint: a base color from color-blind-safe palettes (Paul
//! Tol's teal, a golden yellow and the Okabe-Ito vermilion), drawn at
//! [`TINT_OPACITY`] over the window background. So the same three colors work
//! in dark and light appearance, and text and chart lines on top stay
//! readable. Over the tint, each Level has its own pattern (none, lines,
//! checks), so the Levels differ by more than color: [`level_area`].
//!
//! [`follow_system_appearance`] also changes the few gpui-component theme
//! colors that are too faint to read or to see as focus.
//!
//! The tests simulate color blindness and measure contrast, on the real
//! gpui-component themes, so keep them passing when a color changes.

use chibechi_core::Level;
use gpui::{
    App, Background, Div, Hsla, ParentElement, Styled, Window, canvas, checkerboard, div, fill,
    pattern_slash, rgb,
};
use gpui_component::{Theme, ThemeColor};

/// How strongly a Level color covers the background.
const TINT_OPACITY: f32 = 0.35;

/// How strongly a Level's pattern covers its tint.
const PATTERN_OPACITY: f32 = 0.6;

/// The yellow pattern's diagonal lines, and the gaps between them, in points.
const LINE_WIDTH: f32 = 1.;
const LINE_GAP: f32 = 3.;

/// The side of a square of the red pattern's check, in points.
const CHECK_SIZE: f32 = 2.;

/// The color of `level`, without its pattern: only for something that also
/// gives the Level's name in text, such as a Level chip. Elsewhere use
/// [`level_area`].
pub fn level_color(level: Level) -> Hsla {
    rgb(base(level)).alpha(TINT_OPACITY).into()
}

/// An area in `level`'s color with its pattern on top, for a chart band, a
/// bar, a timeline cell or a legend swatch. The pattern tells the Levels
/// apart without color: none for green, diagonal lines for yellow and a
/// fine check for red.
pub fn level_area(level: Level) -> Div {
    // Painted, not a background, because only painting knows the screen's
    // scale, which the pattern sizes need.
    let pattern = pattern_color(level).is_some().then(|| {
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                if let Some(pattern) = level_pattern(level, window.scale_factor()) {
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
        .bg(level_color(level))
        .children(pattern)
}

fn base(level: Level) -> u32 {
    match level {
        Level::Green => 0x44AA99,
        Level::Yellow => 0xF5C710,
        Level::Red => 0xD55E00,
    }
}

/// The color of `level`'s pattern: a darker shade of its base color, so the
/// pattern shows on the tint and light text and lines stay readable on it.
fn pattern_color(level: Level) -> Option<Hsla> {
    let shade = match level {
        Level::Green => return None,
        Level::Yellow => 0x947600,
        Level::Red => 0x8F3E00,
    };
    Some(rgb(shade).alpha(PATTERN_OPACITY).into())
}

/// `level`'s pattern on a screen with `scale` device pixels to a point (2 on
/// a Retina display). gpui draws pattern sizes in device pixels, so they are
/// scaled here to look the same on every screen.
fn level_pattern(level: Level, scale: f32) -> Option<Background> {
    let color = pattern_color(level)?;
    match level {
        Level::Green => None,
        Level::Yellow => Some(pattern_slash(color, LINE_WIDTH * scale, LINE_GAP * scale)),
        Level::Red => Some(checkerboard(color, CHECK_SIZE * scale)),
    }
}

/// Follows the system dark or light appearance in `window`, now and whenever
/// it changes, with the theme's faint colors made readable. gpui-component's
/// theme starts in light appearance.
pub fn follow_system_appearance(window: &mut Window, cx: &mut App) {
    use_system_appearance(window, cx);
    window
        .observe_window_appearance(use_system_appearance)
        .detach();
}

fn use_system_appearance(window: &mut Window, cx: &mut App) {
    // Syncing loads the theme's own colors back, so the readable ones go on
    // top each time.
    Theme::sync_system_appearance(Some(window), cx);
    Theme::update(cx, |theme| {
        theme.colors = readable(theme.colors, theme.mode.is_dark());
    });
}

/// `colors` with the ones that fail the checks in the tests replaced. The
/// selected table row is too faint to find in both appearances. In light
/// appearance the focus ring is too faint, and the success, warning and
/// danger colors are too light for text (a Process Action's result) and for
/// white text on them (the Suspended tag, the Force Kill button). In dark
/// appearance the Suspended tag's text is too dark.
fn readable(mut colors: ThemeColor, dark: bool) -> ThemeColor {
    if dark {
        colors.warning_foreground = rgb(0x0A0A0A).into();
        colors.table_active = rgb(0x1E3A8A).into();
    } else {
        colors.ring = rgb(0x525252).into();
        colors.success = rgb(0x15803D).into();
        colors.warning = rgb(0xA16207).into();
        colors.danger = rgb(0xB91C1C).into();
        colors.button_danger = colors.danger;
        colors.button_danger_foreground = colors.danger_foreground;
        colors.table_active = rgb(0xBFDBFE).into();
    }
    colors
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

    /// The gpui-component themes as ChiBeChi shows them.
    fn themes() -> [(&'static str, ThemeColor); 2] {
        [
            ("light", readable(*ThemeColor::light(), false)),
            ("dark", readable(*ThemeColor::dark(), true)),
        ]
    }

    #[test]
    fn level_colors_stay_apart_under_color_blindness() {
        for (appearance, theme) in themes() {
            let seen = LEVELS.map(|level| over(level_color(level), theme.background));
            for (a, b) in [(0, 1), (0, 2), (1, 2)] {
                assert_apart(
                    seen[a],
                    seen[b],
                    &format!("{:?} and {:?} in {appearance}", LEVELS[a], LEVELS[b]),
                );
            }
        }
    }

    #[test]
    fn level_patterns_show_under_color_blindness() {
        for (appearance, theme) in themes() {
            for level in LEVELS {
                let tint = over(level_color(level), theme.background);
                if let Some(color) = pattern_color(level) {
                    assert_apart(
                        over(color, tint),
                        tint,
                        &format!("{level:?}'s pattern and color in {appearance}"),
                    );
                }
            }
        }
    }

    #[test]
    fn level_patterns_differ() {
        let patterns =
            LEVELS.map(|level| level_pattern(level, 1.).map(|pattern| format!("{pattern:?}")));
        assert_eq!(patterns[0], None, "green has no pattern");
        assert!(patterns[1].is_some() && patterns[2].is_some());
        assert_ne!(
            patterns[1], patterns[2],
            "yellow and red need different patterns"
        );
    }

    /// gpui sizes patterns in device pixels, so a pattern must grow with the
    /// screen's scale to keep its size in points.
    #[test]
    fn level_patterns_follow_the_screen_scale() {
        for level in [Level::Yellow, Level::Red] {
            let pattern = |scale| format!("{:?}", level_pattern(level, scale));
            assert_ne!(pattern(1.), pattern(2.), "{level:?} on a Retina display");
        }
    }

    /// Level chips and legends write text on the tint, and charts draw their
    /// line in the text color over the tint and its pattern.
    #[test]
    fn text_and_chart_lines_stand_out_on_level_colors() {
        for (appearance, theme) in themes() {
            for level in LEVELS {
                let tint = over(level_color(level), theme.background);
                let ratio = contrast(theme.foreground, tint);
                assert!(
                    ratio >= TEXT_CONTRAST,
                    "text on {level:?} in {appearance}: {ratio:.2}"
                );
                if let Some(color) = pattern_color(level) {
                    let ratio = contrast(theme.foreground, over(color, tint));
                    assert!(
                        ratio >= LINE_CONTRAST,
                        "chart line on {level:?}'s pattern in {appearance}: {ratio:.2}"
                    );
                }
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
            ];
            for (name, text, background) in pairs {
                let ratio = contrast(text, over(background, theme.background));
                assert!(ratio >= TEXT_CONTRAST, "{name} in {appearance}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn keyboard_focus_stands_out() {
        for (appearance, theme) in themes() {
            let ring = contrast(theme.ring, theme.background.into());
            assert!(
                ring >= LINE_CONTRAST,
                "focus ring in {appearance}: {ring:.2}"
            );
            let selected = over(theme.table_active, theme.table);
            for (name, row) in [("plain", theme.table), ("striped", theme.table_even)] {
                assert_apart(
                    selected,
                    over(row, theme.table),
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
