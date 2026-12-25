//! Outline icons on a 24-pixel grid, drawn as strokes with round ends.
use super::{
    geometry::Rect,
    paint::{Rgb, rounded},
};
use desktop_ring::core::{
    DeviceKind,
    menu::{Channel, Symbol},
};
use gtk::{cairo, gsk};

const SPEAKER: &str = "M3.5 9.5h3.4L12 5.2v13.6l-5.1-4.3H3.5z";
const QUIET: &str = "M15.4 9.3a4 4 0 0 1 0 5.4";
const LOUD: &str = "M18.1 6.6a7.8 7.8 0 0 1 0 10.8";
const CROSS: &str = "M16 9.6l4.8 4.8M20.8 9.6l-4.8 4.8";
const MICROPHONE: &str =
    "M9 6a3 3 0 0 1 6 0v5.5a3 3 0 0 1-6 0z M5.5 11.5a6.5 6.5 0 0 0 13 0 M12 18v3 M9 21h6";
const SLASH: &str = "M4 4l16 16";
const HEADPHONES: &str = "M4 17v-4.5a8 8 0 0 1 16 0V17 M4 14.5h2.4a1.2 1.2 0 0 1 1.2 1.2v3a1.2 1.2 0 0 1-1.2 1.2H5.2A1.2 1.2 0 0 1 4 18.7z M20 14.5h-2.4a1.2 1.2 0 0 0-1.2 1.2v3a1.2 1.2 0 0 0 1.2 1.2h1.2a1.2 1.2 0 0 0 1.2-1.2z";
const HEADSET: &str = "M4 15v-3.5a8 8 0 0 1 16 0V15 M4 12.5h2.4a1.2 1.2 0 0 1 1.2 1.2v2.6a1.2 1.2 0 0 1-1.2 1.2H5.2A1.2 1.2 0 0 1 4 16.3z M20 12.5h-2.4a1.2 1.2 0 0 0-1.2 1.2v2.6a1.2 1.2 0 0 0 1.2 1.2h1.2a1.2 1.2 0 0 0 1.2-1.2z M20 16.5v1.8a2.4 2.4 0 0 1-2.4 2.4H13";
const CABINET: &str = "M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z M8.8 14.4a3.2 3.2 0 0 1 6.4 0a3.2 3.2 0 0 1-6.4 0z M12 7.2h.01";
const DISPLAY: &str =
    "M5 4h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z M12 17v4 M8.5 21h7";
const DOCK: &str = "M4.5 13h15a1.8 1.8 0 0 1 1.8 1.8v2.4a1.8 1.8 0 0 1-1.8 1.8h-15a1.8 1.8 0 0 1-1.8-1.8v-2.4A1.8 1.8 0 0 1 4.5 13z M6.5 16h3 M17 16h.01 M12 13V9.5a3 3 0 0 1 3-3h1.5 M16.5 4.8h3.8v3.4h-3.8z";
const PHONE: &str = "M8.5 3h7a1.8 1.8 0 0 1 1.8 1.8v14.4a1.8 1.8 0 0 1-1.8 1.8h-7a1.8 1.8 0 0 1-1.8-1.8V4.8A1.8 1.8 0 0 1 8.5 3z M11 18h2";
const KEYBOARD: &str = "M4 6.5h16A1.5 1.5 0 0 1 21.5 8v8a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 16V8A1.5 1.5 0 0 1 4 6.5z M6.5 10h.01 M10.2 10h.01 M13.9 10h.01 M17.5 10h.01 M8.5 14h7";
const MOUSE: &str = "M6.5 9a5.5 5.5 0 0 1 11 0v6a5.5 5.5 0 0 1-11 0z M12 7v3";
const GAMEPAD: &str = "M7.5 7h9a5 5 0 0 1 5 5v2.4a2.7 2.7 0 0 1-5 1.4L15.6 15H8.4l-.9.8a2.7 2.7 0 0 1-5-1.4V12a5 5 0 0 1 5-5z M7 11h3 M8.5 9.5v3 M15.5 11h.01";
const BLUETOOTH: &str = "M7 7.5l10 9L12 21V3l5 4.5-10 9";
const LOCK: &str = "M6.5 10.8h11a1.7 1.7 0 0 1 1.7 1.7v6.3a1.7 1.7 0 0 1-1.7 1.7h-11a1.7 1.7 0 0 1-1.7-1.7v-6.3a1.7 1.7 0 0 1 1.7-1.7z M8 10.8V7.6a4 4 0 0 1 8 0v3.2";
const MOON: &str = "M20 14.4A8.3 8.3 0 1 1 9.6 4a6.7 6.7 0 0 0 10.4 10.4z";
const LEAVE: &str = "M14 7.5V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2v-1.5 M9.5 12h11 M17.2 8.7l3.3 3.3-3.3 3.3";
const CYCLE: &str = "M19.6 12a7.6 7.6 0 1 1-2.3-5.4l2.3 2.2 M19.6 4.4v4.4h-4.4";
const POWER: &str = "M12 3.5v8 M17.3 6.7a7.6 7.6 0 1 1-10.6 0";
const DOTS: &str = "M4.6 12a.7.7 0 0 1 1.4 0a.7.7 0 0 1-1.4 0z M11.3 12a.7.7 0 0 1 1.4 0a.7.7 0 0 1-1.4 0z M18 12a.7.7 0 0 1 1.4 0a.7.7 0 0 1-1.4 0z";
const NOTICE: &str = "M3.8 12a8.2 8.2 0 0 1 16.4 0a8.2 8.2 0 0 1-16.4 0z M12 8v4.6 M12 16h.01";
const BOLT: &str = "M13 3L5.5 13.4H11L10.5 21 18.5 10.4H13z";
const SCALE: &str = "M12 4v16 M8.5 20h7 M5 7h14 M5.2 7l-2.7 6.4a2.9 2.9 0 0 0 5.4 0z M18.8 7l-2.7 6.4a2.9 2.9 0 0 0 5.4 0z";
const LEAF: &str = "M19.8 4C11 4 5 7 5 13.3a5.5 5.5 0 0 0 5.6 5.6C17 18.9 19.8 13 19.8 4z M4 20.5c1.3-4 4.5-7.3 9-9.3";
const PLAY: &str = "M7.5 4.8l11.5 7.2-11.5 7.2z";
const TERMINAL: &str = "M5 4.5h14a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-11a2 2 0 0 1 2-2z M7 9l3 3-3 3 M12.5 15H17";
const PACKAGE: &str = "M12 3l8 4.5v9L12 21l-8-4.5v-9z M4 7.5l8 4.5 8-4.5 M12 12v9 M8 5.25l8 4.5";
const TRASH: &str = "M4.5 6.5h15 M9 6.5V4.8a1.3 1.3 0 0 1 1.3-1.3h3.4A1.3 1.3 0 0 1 15 4.8v1.7 M6.5 6.5l.8 12.1a2 2 0 0 0 2 1.9h5.4a2 2 0 0 0 2-1.9l.8-12.1 M10.3 10.5v6 M13.7 10.5v6";
const CODE: &str = "M8 7l-5 5 5 5 M16 7l5 5-5 5 M13.5 5l-3 14";
const HAMMER: &str = "M13.3 9.7l-8.2 8.2a1.9 1.9 0 0 0 0 2.7a1.9 1.9 0 0 0 2.7 0l8.2-8.2 M9.5 5.9l2.6-2.6c2.5-.3 4.8.6 6.4 2.2l1.3 2.4 1.7 1.7-3.6 3.6-1.8-1.8-1-.1-3.2-3.2v-1.1z";
const HISTORY: &str = "M4.5 4.8v4.6H9.1 M4.8 9.4A8 8 0 1 1 4 12.8 M12 8v4.5l3.1 1.9";
const DOWNLOAD: &str = "M12 3.8v11.2 M7.4 10.6L12 15.2l4.6-4.6 M4.5 19.8h15";
const BRANCH: &str = "M7 8.5v7 M4.7 6.2a2.3 2.3 0 0 1 4.6 0a2.3 2.3 0 0 1-4.6 0z M4.7 17.8a2.3 2.3 0 0 1 4.6 0a2.3 2.3 0 0 1-4.6 0z M14.7 6.2a2.3 2.3 0 0 1 4.6 0a2.3 2.3 0 0 1-4.6 0z M17 8.5v.5a4 4 0 0 1-4 4H7";
const GLOBE: &str = "M3.5 12a8.5 8.5 0 0 1 17 0a8.5 8.5 0 0 1-17 0z M3.5 12h17 M12 3.5c2.5 2.5 3.7 5.4 3.7 8.5s-1.2 6-3.7 8.5c-2.5-2.5-3.7-5.4-3.7-8.5s1.2-6 3.7-8.5z";
const SEARCH: &str = "M4 10.5a6.5 6.5 0 0 1 13 0a6.5 6.5 0 0 1-13 0z M15.2 15.2l5.3 5.3";
const STAR: &str = "M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1.1 5.9L12 16.9l-5.3 2.8 1.1-5.9-4.3-4.1 5.9-.8z";
const CAMERA: &str = "M4.5 7.5h3L9 5h6l1.5 2.5h3A1.5 1.5 0 0 1 21 9v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18V9a1.5 1.5 0 0 1 1.5-1.5z M8.5 13a3.5 3.5 0 0 1 7 0a3.5 3.5 0 0 1-7 0z";
const FOLDER: &str = "M4.5 5.5h4.6l2 2.5h8.4A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5V7a1.5 1.5 0 0 1 1.5-1.5z";
const MUSIC: &str = "M9 17.5V5.5l10-2v12 M4 17.5a2.5 2.5 0 0 1 5 0a2.5 2.5 0 0 1-5 0z M14 15.5a2.5 2.5 0 0 1 5 0a2.5 2.5 0 0 1-5 0z";
const GEAR: &str = "M8.8 12a3.2 3.2 0 0 1 6.4 0a3.2 3.2 0 0 1-6.4 0z M12 3.2v2.6 M12 18.2v2.6 M3.2 12h2.6 M18.2 12h2.6 M5.8 5.8l1.8 1.8 M16.4 16.4l1.8 1.8 M5.8 18.2l1.8-1.8 M16.4 7.6l1.8-1.8";
const EYE: &str = "M2.5 12c2.2-4 5.5-6.2 9.5-6.2s7.3 2.2 9.5 6.2c-2.2 4-5.5 6.2-9.5 6.2S4.7 16 2.5 12z M9.2 12a2.8 2.8 0 0 1 5.6 0a2.8 2.8 0 0 1-5.6 0z";
pub const BACK: &str = "M14.5 6l-6 6 6 6";

/// The icons that menus and the configuration call by name.
const NAMED: [(&str, &str); 29] = [
    ("bolt", BOLT),
    ("branch", BRANCH),
    ("camera", CAMERA),
    ("code", CODE),
    ("download", DOWNLOAD),
    ("eye", EYE),
    ("folder", FOLDER),
    ("gamepad", GAMEPAD),
    ("gear", GEAR),
    ("globe", GLOBE),
    ("hammer", HAMMER),
    ("history", HISTORY),
    ("keyboard", KEYBOARD),
    ("leaf", LEAF),
    ("lock", LOCK),
    ("log-out", LEAVE),
    ("moon", MOON),
    ("more", DOTS),
    ("music", MUSIC),
    ("notice", NOTICE),
    ("package", PACKAGE),
    ("play", PLAY),
    ("power", POWER),
    ("restart", CYCLE),
    ("scale", SCALE),
    ("search", SEARCH),
    ("star", STAR),
    ("terminal", TERMINAL),
    ("trash", TRASH),
];
/// The path of a built-in icon, or the path itself if it already is one. Anything else is
/// a font's glyph.
pub fn named(icon: &str) -> Option<&str> {
    let path = NAMED.iter().find(|(name, _)| *name == icon);
    let drawn = || icon.len() > 4 && icon.starts_with(['M', 'm']) && gsk::Path::parse(icon).is_ok();
    path.map(|(_, path)| *path)
        .or_else(|| drawn().then_some(icon))
}

fn outline(symbol: &Symbol, level: Option<(f64, bool)>) -> Vec<&str> {
    let (percent, muted) = level.unwrap_or((100.0, false));
    match symbol {
        Symbol::Screens { .. } => vec![DISPLAY],
        Symbol::Muted(Channel::Output) => vec![SPEAKER, CROSS],
        Symbol::Volume(Channel::Output) if muted => vec![SPEAKER, CROSS],
        Symbol::Volume(Channel::Output) if percent < 1.0 => vec![SPEAKER],
        Symbol::Volume(Channel::Output) if percent < 50.0 => vec![SPEAKER, QUIET],
        Symbol::Volume(Channel::Output) => vec![SPEAKER, QUIET, LOUD],
        Symbol::Muted(Channel::Input) => vec![MICROPHONE, SLASH],
        Symbol::Volume(Channel::Input) if muted => vec![MICROPHONE, SLASH],
        Symbol::Volume(Channel::Input) => vec![MICROPHONE],
        Symbol::Device(kind) => vec![match kind {
            DeviceKind::Speaker => CABINET,
            DeviceKind::Headphones => HEADPHONES,
            DeviceKind::Headset => HEADSET,
            DeviceKind::Microphone => MICROPHONE,
            DeviceKind::Display => DISPLAY,
            DeviceKind::Usb => DOCK,
            DeviceKind::Phone => PHONE,
            DeviceKind::Keyboard => KEYBOARD,
            DeviceKind::Mouse => MOUSE,
            DeviceKind::Gamepad => GAMEPAD,
            DeviceKind::Unknown => BLUETOOTH,
        }],
        Symbol::Bluetooth => vec![BLUETOOTH],
        Symbol::BluetoothOff => vec![BLUETOOTH, SLASH],
        Symbol::Icon(icon) => named(icon).into_iter().collect(),
        // Drawn as text and as filled shapes instead.
        Symbol::Number(_) | Symbol::Snowflake { .. } => vec![],
    }
}

pub fn stroke(cr: &cairo::Context, path: &str, (x, y): (f64, f64), size: f64) {
    let _ = cr.save();
    cr.translate(x - size / 2.0, y - size / 2.0);
    cr.scale(size / 24.0, size / 24.0);
    cr.set_line_width(1.7);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    cr.new_path();
    if let Ok(path) = gsk::Path::parse(path) {
        path.to_cairo(cr);
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// Draw a symbol in the context's current color. `level` animates the volume icons.
pub fn draw(
    cr: &cairo::Context,
    symbol: &Symbol,
    level: Option<(f64, bool)>,
    center: (f64, f64),
    size: f64,
    accent: (Rgb, f64),
) {
    match symbol {
        Symbol::Screens { tiles, laptop } if tiles.len() > 1 => {
            screens(cr, tiles, *laptop, center, size, accent);
        }
        _ => {
            for path in outline(symbol, level) {
                stroke(cr, path, center, size);
            }
        }
    }
}

/// The width of a desk in icon sizes.
pub const DESK: f64 = 2.1;

/// A miniature of the desk, with the laptop's own panel filled in.
fn screens(
    cr: &cairo::Context,
    tiles: &[desktop_ring::monitors::arrange::Tile],
    laptop: Option<usize>,
    center: (f64, f64),
    size: f64,
    (accent, alpha): (Rgb, f64),
) {
    let left = tiles.iter().map(|t| t.x).min().unwrap_or(0) as f64;
    let top = tiles.iter().map(|t| t.y).min().unwrap_or(0) as f64;
    let width = tiles.iter().map(|t| t.x + t.w).max().unwrap_or(1) as f64 - left;
    let height = tiles.iter().map(|t| t.y + t.h).max().unwrap_or(1) as f64 - top;
    let scale = (size * DESK / width).min(size * 1.15 / height);
    let gap = size * 0.045;
    let _ = cr.save();
    cr.translate(
        center.0 - (left + width / 2.0) * scale,
        center.1 - (top + height / 2.0) * scale,
    );
    cr.set_line_width(size / 24.0 * 1.5);
    for (i, t) in tiles.iter().enumerate() {
        let (x, y) = (t.x as f64 * scale + gap, t.y as f64 * scale + gap);
        let (w, h) = (
            t.w as f64 * scale - 2.0 * gap,
            t.h as f64 * scale - 2.0 * gap,
        );
        let (width, height) = (w, h);
        rounded(
            cr,
            Rect {
                x,
                y,
                width,
                height,
            },
            size * 0.08,
        );
        if laptop == Some(i) {
            let _ = cr.save();
            cr.set_source_rgba(accent.0, accent.1, accent.2, alpha);
            let _ = cr.fill_preserve();
            let _ = cr.stroke();
            let _ = cr.restore();
        } else {
            let _ = cr.stroke();
        }
    }
    let _ = cr.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_valid_path_inside_its_grid() {
        let others = [
            SPEAKER, QUIET, LOUD, CROSS, MICROPHONE, SLASH, HEADPHONES, HEADSET, CABINET, DISPLAY,
            DOCK, PHONE, MOUSE, BLUETOOTH, BACK,
        ];
        for path in others.into_iter().chain(NAMED.map(|(_, path)| path)) {
            let bounds = gsk::Path::parse(path)
                .unwrap_or_else(|_| panic!("invalid icon path {path}"))
                .bounds()
                .expect("icons are not empty");
            assert!(bounds.x() >= 1.0 && bounds.y() >= 1.0, "{path}");
            assert!(bounds.x() + bounds.width() <= 23.0, "{path}");
            assert!(bounds.y() + bounds.height() <= 23.0, "{path}");
        }
    }

    #[test]
    fn icons_are_names_paths_or_glyphs() {
        assert_eq!(named("moon"), Some(MOON));
        assert_eq!(named(STAR), Some(STAR));
        assert_eq!(named("\u{f313}"), None);
        assert_eq!(named("Mail"), None);
    }
}
