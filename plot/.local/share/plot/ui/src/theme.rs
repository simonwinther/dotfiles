//! The desktop's colors, and colors for curves that are easy to tell apart on it.
use std::{env, fs, path::PathBuf};

pub type Rgb = [f64; 3];

pub fn blend(a: Rgb, b: Rgb, t: f64) -> Rgb {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

fn linear(c: Rgb) -> Rgb {
    c.map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
}
fn encoded(c: Rgb) -> Rgb {
    c.map(|v| {
        if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    })
}
fn times(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

/// The WCAG contrast ratio, from 1 for equal colors to 21 for black on white.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let luminance = |c: Rgb| {
        let [r, g, b] = linear(c);
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (luminance(a), luminance(b));
    a.max(b) / a.min(b)
}

/// Lightness and two color axes in which equal distances look equally different.
fn oklab(linear: Rgb) -> [f64; 3] {
    let cones = times(
        [
            [0.4122214708, 0.5363325363, 0.0514459929],
            [0.2119034982, 0.6806995451, 0.1073969566],
            [0.0883024619, 0.2817188376, 0.6299787005],
        ],
        linear,
    );
    times(
        [
            [0.2104542553, 0.7936177850, -0.0040720468],
            [1.9779984951, -2.4285922050, 0.4505937099],
            [0.0259040371, 0.7827717662, -0.8086757660],
        ],
        cones.map(f64::cbrt),
    )
}
/// A color by lightness, strength and hue, as linear RGB that may lie outside of the screen's range.
fn oklch(lightness: f64, chroma: f64, hue: f64) -> Rgb {
    let (sin, cos) = hue.to_radians().sin_cos();
    let cones = times(
        [
            [1.0, 0.3963377774, 0.2158037573],
            [1.0, -0.1055613458, -0.0638541728],
            [1.0, -0.0894841775, -1.2914855480],
        ],
        [lightness, chroma * cos, chroma * sin],
    );
    times(
        [
            [4.0767416621, -3.3077115913, 0.2309699292],
            [-1.2684380046, 2.6097574011, -0.3413193965],
            [-0.0041960863, -0.7034186147, 1.7076147010],
        ],
        cones.map(|v| v * v * v),
    )
}

/// How a color looks to someone with normal vision, and without red or green cones
/// (Machado, Oliveira and Fernandes, 2009).
fn seen(linear: Rgb) -> [[f64; 3]; 3] {
    let without = |m| oklab(times(m, linear).map(|v| v.clamp(0.0, 1.0)));
    [
        oklab(linear),
        without([
            [0.152286, 1.052583, -0.204868],
            [0.114503, 0.786281, 0.099216],
            [-0.003882, -0.048116, 1.051998],
        ]),
        without([
            [0.367322, 0.860646, -0.227968],
            [0.280085, 0.672501, 0.047413],
            [-0.011820, 0.042940, 0.968881],
        ]),
    ]
}
fn distances(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [f64; 3] {
    [0, 1, 2].map(|k| {
        100.0
            * (0..3)
                .map(|i| (a[k][i] - b[k][i]).powi(2))
                .sum::<f64>()
                .sqrt()
    })
}

pub const SERIES: usize = 8;
/// Differences that everyone notices, with normal vision and without.
const CLEAR: f64 = 15.0;
const CLEAR_WITHOUT: f64 = 8.0;
/// Neighbors in a list usually appear together, so they get more than their share of difference.
const APART: f64 = 1.3;
const APART_WITHOUT: f64 = 2.0;

/// Start with the accent's hue, then keep taking the color that differs most from the others.
fn series(accent: Rgb, background: Rgb) -> [Rgb; SERIES] {
    let light = contrast(background, [0.0; 3]) > contrast(background, [1.0; 3]);
    let (low, high) = if light { (0.48, 0.66) } else { (0.60, 0.695) };
    let steps = [0, 1, 2, 3, 4].map(|i| low + (high - low) * f64::from(i) / 4.0);
    let make = |hue: f64, lightness: f64| {
        (0..13)
            .map(|i| 0.165 - 0.005 * f64::from(i))
            .find_map(|chroma| {
                let color = oklch(lightness, chroma, hue);
                let shown = color.iter().all(|v| (-0.0005..=1.0005).contains(v));
                let color = color.map(|v| v.clamp(0.0, 1.0));
                (shown && contrast(encoded(color), background) >= 3.1).then_some(color)
            })
    };
    let [own, a, b] = oklab(linear(accent));
    // Gray accents have no hue of their own.
    let hue = if a.hypot(b) < 0.04 {
        255.0
    } else {
        b.atan2(a).to_degrees().rem_euclid(360.0)
    };
    let first = steps
        .iter()
        .filter_map(|l| Some(((l - own).abs(), make(hue, *l)?)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or_else(|| linear(accent), |(_, color)| color);
    let pool: Vec<_> = (0..45)
        .flat_map(|i| steps.map(|l| make(f64::from(i) * 8.0, l)))
        .flatten()
        .map(|color| (color, seen(color)))
        .collect();
    let mut chosen = vec![(first, seen(first))];
    while chosen.len() < SERIES {
        let difference = |looks: &[[f64; 3]; 3]| {
            let mut least = f64::INFINITY;
            for (i, (_, other)) in chosen.iter().enumerate() {
                let [normal, red, green] = distances(looks, other);
                let (a, b) = if i + 1 == chosen.len() {
                    (1.0, 1.0)
                } else {
                    (APART, APART_WITHOUT)
                };
                least = least
                    .min(normal / CLEAR * a)
                    .min(red.min(green) / CLEAR_WITHOUT * b);
            }
            least
        };
        let best = pool
            .iter()
            .max_by(|a, b| difference(&a.1).total_cmp(&difference(&b.1)));
        chosen.push(best.copied().unwrap_or(chosen[0]));
    }
    std::array::from_fn(|i| encoded(chosen[i].0))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub background: Rgb,
    pub accent: Rgb,
    pub danger: Rgb,
    /// Neutral text that keeps a hint of the foreground's color.
    pub ink: Rgb,
    pub series: [Rgb; SERIES],
}

impl Default for Palette {
    fn default() -> Self {
        Self::new("")
    }
}

impl Palette {
    /// Colors from the lines `name = "#rrggbb"` of a theme.
    pub fn new(theme: &str) -> Self {
        let read = |name: &str, default: Rgb| {
            let line = theme.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == name).then(|| value.trim().trim_matches(['"', '\'']))
            });
            line.and_then(parse).unwrap_or(default)
        };
        let background = read("background", [0.059, 0.102, 0.078]);
        let foreground = read("foreground", [0.659, 0.902, 0.631]);
        let accent = read("accent", [0.420, 0.749, 0.478]);
        Self::of(
            background,
            foreground,
            accent,
            read("color1", [0.878, 0.424, 0.459]),
        )
    }

    /// Black on white, for documents.
    pub fn paper(&self) -> Self {
        Self::of([1.0; 3], [0.1; 3], self.accent, [0.75, 0.15, 0.2])
    }

    fn of(background: Rgb, foreground: Rgb, accent: Rgb, danger: Rgb) -> Self {
        let (black, white) = ([0.0; 3], [1.0; 3]);
        let extreme = if contrast(background, white) > contrast(background, black) {
            white
        } else {
            black
        };
        Self {
            background,
            accent,
            danger,
            ink: blend(foreground, extreme, 0.55),
            series: series(accent, background),
        }
    }

    pub fn load() -> Self {
        Self::new(&theme())
    }
    /// The desktop's colors on another background than its own.
    pub fn load_on(background: &str) -> Self {
        Self::new(&format!("background = {background}\n{}", theme()))
    }

    /// Whichever of the palette's two ends is easier to read on a filled color.
    pub fn on(&self, fill: Rgb) -> Rgb {
        if contrast(fill, self.background) >= contrast(fill, self.ink) {
            self.background
        } else {
            self.ink
        }
    }
    /// The color of panels that float over the graph.
    pub fn surface(&self) -> Rgb {
        blend(self.background, self.ink, 0.065)
    }
    pub fn series(&self, index: usize) -> Rgb {
        self.series[index % SERIES]
    }
}

fn theme() -> String {
    path()
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default()
}

/// Where the desktop keeps the colors of the current theme.
pub fn path() -> Option<PathBuf> {
    let state = env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let state = state.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/state")))?;
    Some(state.join("desktop/theme/colors.toml"))
}

fn parse(text: &str) -> Option<Rgb> {
    let digits = text
        .strip_prefix('#')
        .filter(|d| d.len() == 6 && d.is_ascii())?;
    let part = |at: usize| {
        u8::from_str_radix(&digits[at..at + 2], 16)
            .ok()
            .map(|v| f64::from(v) / 255.0)
    };
    Some([part(0)?, part(2)?, part(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEMES: [(&str, &str, &str); 6] = [
        ("#0f1a14", "#a8e6a1", "#6bbf7a"),
        ("#1a1b26", "#a9b1d6", "#7aa2f7"),
        ("#000000", "#ffffff", "#8d8d8d"),
        ("#ffffff", "#000000", "#6e6e6e"),
        ("#faf4ed", "#575279", "#56949f"),
        ("#2e3440", "#d8dee9", "#81a1c1"),
    ];

    fn palette((background, foreground, accent): (&str, &str, &str)) -> Palette {
        Palette::new(&format!(
            "background = \"{background}\"\nforeground = \"{foreground}\"\naccent = '{accent}'\n"
        ))
    }

    #[test]
    fn curves_can_be_told_apart_on_every_theme() {
        for theme in THEMES {
            let palette = palette(theme);
            let looks = palette.series.map(|c| seen(linear(c)));
            for i in 0..SERIES {
                assert!(
                    contrast(palette.series[i], palette.background) >= 3.0,
                    "{theme:?} {i}"
                );
                if i > 0 {
                    let [normal, red, green] = distances(&looks[i - 1], &looks[i]);
                    assert!(
                        normal >= CLEAR && red.min(green) >= CLEAR_WITHOUT,
                        "{theme:?} {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn text_is_readable_on_panels_and_filled_rows() {
        for theme in THEMES {
            let palette = palette(theme);
            assert!(contrast(palette.ink, palette.surface()) > 7.0, "{theme:?}");
            for color in palette.series {
                assert!(contrast(palette.on(color), color) > 3.0, "{theme:?}");
            }
        }
    }

    #[test]
    fn broken_themes_fall_back_to_the_defaults() {
        assert_eq!(
            Palette::new("background = \"nonsense\"\naccent"),
            Palette::default()
        );
        assert_eq!(parse("#zz0000"), None);
        assert_eq!(parse("#é0000"), None);
    }
}
