//! The Level colors, safe for color-blind users.
//!
//! Each Level is a tint: a base color from color-blind-safe palettes (Paul
//! Tol's teal, a golden yellow and the Okabe-Ito vermilion), drawn at
//! [`TINT_OPACITY`] over the window background. So the same three colors work
//! in dark and light appearance, and text and chart lines on top stay
//! readable. The tests check the tints stay apart under simulated color
//! blindness.

use chibechi_core::Level;
use gpui::{Hsla, rgb};

/// How strongly a Level color covers the background.
const TINT_OPACITY: f32 = 0.35;

/// The color of `level`, for a chart band, a legend swatch or a Level chip.
pub fn level_color(level: Level) -> Hsla {
    let base = match level {
        Level::Green => 0x44AA99,
        Level::Yellow => 0xF5C710,
        Level::Red => 0xD55E00,
    };
    rgb(base).alpha(TINT_OPACITY).into()
}

#[cfg(test)]
mod tests {
    //! A color-blindness simulator: the Machado, Oliveira and Fernandes (2009)
    //! model at full severity, with distances measured in the OKLab color
    //! space, where 0.02 is about the smallest difference people notice.

    use gpui::Rgba;

    use super::*;

    const LEVELS: [Level; 3] = [Level::Green, Level::Yellow, Level::Red];

    /// The window backgrounds of the light and dark gpui-component themes.
    const BACKGROUNDS: [(&str, u32); 2] = [("light", 0xFFFFFF), ("dark", 0x0A0A0A)];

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

    /// The smallest OKLab distance two Level colors may have: three times the
    /// smallest difference people notice.
    const MIN_DISTANCE: f32 = 0.06;

    #[test]
    fn level_colors_stay_apart_under_color_blindness() {
        for (appearance, background) in BACKGROUNDS {
            let background = rgb(background);
            for (vision, matrix) in VISIONS {
                let seen = LEVELS.map(|level| {
                    let color = over(Rgba::from(level_color(level)), background);
                    oklab(simulate(matrix, color))
                });
                for (a, b) in [(0, 1), (0, 2), (1, 2)] {
                    let distance = distance(seen[a], seen[b]);
                    assert!(
                        distance >= MIN_DISTANCE,
                        "{:?} and {:?} are {distance:.3} apart for {vision} vision \
                         in {appearance} appearance",
                        LEVELS[a],
                        LEVELS[b],
                    );
                }
            }
        }
    }

    /// The linear RGB the screen shows for `color` drawn over `background`.
    /// Like the GPU, it blends the encoded sRGB values.
    fn over(color: Rgba, background: Rgba) -> [f32; 3] {
        let blend = |top: f32, bottom: f32| color.a * top + (1.0 - color.a) * bottom;
        [
            blend(color.r, background.r),
            blend(color.g, background.g),
            blend(color.b, background.b),
        ]
        .map(linear)
    }

    fn linear(encoded: f32) -> f32 {
        if encoded <= 0.04045 {
            encoded / 12.92
        } else {
            ((encoded + 0.055) / 1.055).powf(2.4)
        }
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
