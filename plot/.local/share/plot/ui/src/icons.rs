//! Outline icons on a 24-pixel grid, drawn as strokes with round ends.
use crate::actions::Sign;
use gtk::{cairo, gsk};

fn outline(sign: Sign) -> &'static str {
    match sign {
        Sign::Play => "M7.5 4.8l11.5 7.2-11.5 7.2z",
        Sign::Pause => "M8 5v14 M16 5v14",
        Sign::Range => "M3.5 12h5.2 M14.3 12h6.2 M8.7 12a2.8 2.8 0 0 1 5.6 0a2.8 2.8 0 0 1-5.6 0z",
        Sign::Eye => {
            "M2.5 12c2.2-4 5.5-6.2 9.5-6.2s7.3 2.2 9.5 6.2c-2.2 4-5.5 6.2-9.5 6.2S4.7 16 2.5 12z M9.2 12a2.8 2.8 0 0 1 5.6 0a2.8 2.8 0 0 1-5.6 0z"
        }
        Sign::Copy => {
            "M10 8.5h8.5A1.5 1.5 0 0 1 20 10v8.5a1.5 1.5 0 0 1-1.5 1.5H10a1.5 1.5 0 0 1-1.5-1.5V10A1.5 1.5 0 0 1 10 8.5z M8.5 15.5H5.5A1.5 1.5 0 0 1 4 14V5.5A1.5 1.5 0 0 1 5.5 4H14a1.5 1.5 0 0 1 1.5 1.5v3"
        }
        Sign::Colors => {
            "M12 3.8a8.2 8.2 0 1 0 0 16.4c1.3 0 1.9-.9 1.5-2.1-.5-1.6.4-2.9 2.1-2.9h1.9a2.7 2.7 0 0 0 2.7-2.7C20.2 7.6 16.5 3.8 12 3.8z M7.8 12h.01 M10 8.2h.01 M14.3 8.2h.01"
        }
        Sign::Trash => {
            "M4.5 6.5h15 M9 6.5V4.8a1.3 1.3 0 0 1 1.3-1.3h3.4A1.3 1.3 0 0 1 15 4.8v1.7 M6.5 6.5l.8 12.1a2 2 0 0 0 2 1.9h5.4a2 2 0 0 0 2-1.9l.8-12.1 M10.3 10.5v6 M13.7 10.5v6"
        }
        Sign::More => "M5 12h.01 M12 12h.01 M19 12h.01",
        Sign::Point => {
            "M9.2 12a2.8 2.8 0 0 1 5.6 0a2.8 2.8 0 0 1-5.6 0z M12 3.5v3 M12 17.5v3 M3.5 12h3 M17.5 12h3"
        }
        Sign::Vector => "M4.5 19.5L19 5 M11.5 5H19v7.5",
        Sign::Area => {
            "M3.5 19.5h17 M4.5 15.5c3-9 7-11 10-7.5 1.7 2 3 2.5 5 1.5 M8 12.5v7 M12 8.5v11 M16 10.5v9"
        }
        Sign::Tangent => "M3 17.5L21 6.5 M4 5.5c1 8.5 8 10 15.5 8",
        Sign::Crossing => "M4 5c4 1 11 6 15.5 14.5 M4 18.5c6-.5 13-6 15.5-13.5 M10.2 11.8h.01",
        Sign::Turning => "M3.5 18.5c2.5-14 6.5-14 9-5.5 1.8 6 5 6 8-3 M7.7 8.5h.01",
        Sign::Segment => {
            "M7 17L17 7 M3.8 18.5a1.7 1.7 0 0 1 3.4 0a1.7 1.7 0 0 1-3.4 0z M16.8 5.5a1.7 1.7 0 0 1 3.4 0a1.7 1.7 0 0 1-3.4 0z"
        }
        Sign::Circle => "M4 12a8 8 0 0 1 16 0a8 8 0 0 1-16 0z M12 12h.01",
        Sign::Angle => "M18.5 5L4.5 18.5h16 M13 18.5a8.5 8.5 0 0 0-2.3-5.9",
        Sign::Bars => "M4 19.5h16 M6.5 19.5v-5 M10.2 19.5V8 M13.9 19.5V5 M17.6 19.5v-8",
        Sign::Fit => {
            "M4 9V5.5A1.5 1.5 0 0 1 5.5 4H9 M15 4h3.5A1.5 1.5 0 0 1 20 5.5V9 M20 15v3.5a1.5 1.5 0 0 1-1.5 1.5H15 M9 20H5.5A1.5 1.5 0 0 1 4 18.5V15"
        }
        Sign::Cube => "M12 3l8 4.5v9L12 21l-8-4.5v-9z M4 7.5l8 4.5 8-4.5 M12 12v9",
        Sign::Plane => "M8 5.5h13L16 18.5H3z M12 5.5L7 18.5h4.5l5-13 M5.5 12h13",
        Sign::Share => {
            "M12 15V4 M7.7 8L12 3.7 16.3 8 M5 12.5v5.5a1.8 1.8 0 0 0 1.8 1.8h10.4A1.8 1.8 0 0 0 19 18v-5.5"
        }
        Sign::Picture => {
            "M5 4.5h14a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 18V6A1.5 1.5 0 0 1 5 4.5z M3.5 15.5c4-6 6-6 8.5-2s4.5 3 8.5-3.5"
        }
        Sign::Page => {
            "M7 3.5h7l4.5 4.5v11a1.5 1.5 0 0 1-1.5 1.5H7A1.5 1.5 0 0 1 5.5 19V5A1.5 1.5 0 0 1 7 3.5z M13.5 3.5v5h5"
        }
        Sign::Folder => {
            "M4.5 5.5h4.6l2 2.5h8.4A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5V7a1.5 1.5 0 0 1 1.5-1.5z"
        }
        Sign::Plus => "M12 5v14 M5 12h14",
        Sign::Help => "M8.7 9.2a3.4 3.4 0 0 1 6.7.6c0 2.3-3.3 2.6-3.3 5 M12.1 18.5h.01",
        Sign::Home => "M4.5 11L12 4.5 19.5 11 M6.5 9.5v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-9",
    }
}

pub fn draw(cr: &cairo::Context, sign: Sign, x: f64, y: f64, size: f64) {
    let Some(path) = gsk::Path::parse(outline(sign)).ok() else {
        return;
    };
    let _ = cr.save();
    cr.translate(x - size / 2.0, y - size / 2.0);
    cr.scale(size / 24.0, size / 24.0);
    // Dots need more weight than lines.
    cr.set_line_width(if sign == Sign::More { 3.2 } else { 1.7 });
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    cr.new_path();
    path.to_cairo(cr);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// A small cross, to remove a line.
pub fn cross(cr: &cairo::Context, x: f64, y: f64, half: f64) {
    cr.new_path();
    cr.set_line_width(1.5);
    cr.set_line_cap(cairo::LineCap::Round);
    for side in [-half, half] {
        cr.move_to(x - half, y - side);
        cr.line_to(x + half, y + side);
    }
    let _ = cr.stroke();
}
