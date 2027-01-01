//! The box in space: its floor, its axes and their numbers.
use crate::{
    paint::{Brush, Rect, Style, Text},
    plane::{caption, tick},
    theme::Palette,
};
use gtk::pango;
use plot_core::{
    mesh::{Camera, Line, Space},
    raster::Picture,
    view::{Spot, step, ticks},
};

/// Where the axes run: through zero, or along the side that is closest to it.
fn crossing(space: &Space) -> [f64; 3] {
    [0, 1, 2].map(|axis| {
        let (low, high) = space.range(axis);
        0.0f64.clamp(low, high)
    })
}
fn spacing(space: &Space, axis: usize) -> f64 {
    step(space.half[axis] / 3.2).0
}

/// Grid lines on the floor, and the three axes.
pub fn frame(space: &Space) -> Vec<Line> {
    let zero = crossing(space);
    let mut lines = vec![];
    let mut add = |a: [f64; 3], b: [f64; 3], width, alpha, through| {
        lines.push(Line {
            path: vec![space.boxed(a), space.boxed(b)],
            width,
            alpha,
            through,
        });
    };
    for (axis, other) in [(0, 1), (1, 0)] {
        let (low, high) = space.range(other);
        for value in ticks(space.range(axis), spacing(space, axis)) {
            let mut a = [0.0, 0.0, zero[2]];
            a[axis] = value;
            let mut b = a;
            (a[other], b[other]) = (low, high);
            add(a, b, 1.0, 0.17, 0.15);
        }
    }
    for axis in 0..3 {
        let (low, high) = space.range(axis);
        let (mut a, mut b) = (zero, zero);
        (a[axis], b[axis]) = (low, high + 0.06 * (high - low));
        add(a, b, 1.5, 0.7, 0.3);
    }
    lines
}

/// Where a position appears, in pixels, unless a surface hides it.
pub fn visible(
    place: [f64; 3],
    space: &Space,
    camera: &Camera,
    picture: &Picture,
    density: f64,
) -> Option<Spot> {
    let at = camera.project(space.boxed(place));
    let shown = !is_hidden(at, picture);
    shown.then(|| [f64::from(at[0]) / density, f64::from(at[1]) / density])
}
/// Whether a surface lies in front of a place that the camera sees.
pub fn is_hidden([x, y, near]: [f32; 3], picture: &Picture) -> bool {
    let index = picture.index(x, y);
    index.is_some_and(|index| picture.near[index] > near * 1.01)
}

/// Numbers and names along the axes, except where something else is written.
pub fn labels(
    (brush, context, palette): (Brush, &pango::Context, &Palette),
    (space, camera, picture, density): (&Space, &Camera, &Picture, f64),
    taken: &[Rect],
) {
    let zero = crossing(space);
    let look = |p: [f64; 3]| visible(p, space, camera, picture, density);
    let logical = |p: [f64; 3]| {
        let [x, y, _] = camera.project(space.boxed(p));
        [f64::from(x) / density, f64::from(y) / density]
    };
    for (axis, name) in ["x", "y", "z"].into_iter().enumerate() {
        let (low, high) = space.range(axis);
        let at = |v: f64| {
            let mut p = zero;
            p[axis] = v;
            p
        };
        let (start, end) = (logical(at(low)), logical(at(high)));
        let long = (end[0] - start[0]).hypot(end[1] - start[1]);
        let distance = spacing(space, axis);
        let tight = long * distance / (high - low) < 24.0;
        for value in ticks((low, high), distance).filter(|v| !tight && v.abs() > 0.5 * distance) {
            let Some([x, y]) = look(at(value)) else {
                continue;
            };
            let text = Text::new(context, &tick(value, distance), Style::new(10.5));
            // Beside the vertical axis, and below the others.
            let (x, y) = if axis == 2 {
                (x - text.width - 6.0, y + 4.0)
            } else {
                (x - text.width / 2.0, y + 14.0)
            };
            let own = Rect::new(x, y - text.baseline, text.width, text.height);
            if !taken.iter().any(|other| own.meets(other)) {
                caption(brush, palette, &text, x, y, 0.7);
            }
        }
        if long > 24.0
            && let Some([x, y]) = look(at(high + 0.1 * (high - low)))
        {
            let text = Text::new(
                context,
                name,
                Style {
                    italic: true,
                    ..Style::new(13.0)
                },
            );
            caption(brush, palette, &text, x - text.width / 2.0, y + 4.0, 0.8);
        }
    }
}
