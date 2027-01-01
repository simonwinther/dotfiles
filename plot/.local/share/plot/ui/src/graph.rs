//! Draws a finished sheet, in the window and in files alike.
use crate::{
    engine::{Drawing, Row, Stage},
    paint::{self, Brush, Rect, ink},
    plane::{self, Plane, Tone},
    space,
    theme::Palette,
    typeset::{AROUND, Math, Setter},
};
use gtk::{cairo, pango};
use plot_core::{
    marks::Mark,
    raster::Picture,
    sheet::{Kind, Line, Object},
    view::Spot,
};
use std::ops::RangeInclusive;

pub struct Graph<'a> {
    pub brush: Brush<'a>,
    pub context: &'a pango::Context,
    pub palette: &'a Palette,
    pub density: f64,
    pub room: Rect,
    pub pi: bool,
    pub strong: &'a [usize],
}

/// Areas lie below curves, and points on top.
fn height(mark: &Mark) -> usize {
    match mark {
        Mark::Relief(_) => 0,
        Mark::Fill { .. } => 1,
        Mark::Grid(_) | Mark::Arrows(_) | Mark::Stroke { .. } => 2,
        Mark::Arc { .. } | Mark::Arrow { .. } => 3,
        Mark::Dots(_) => 4,
    }
}

impl Graph<'_> {
    /// Draw a drawing. The visible part may already have moved on since it was made.
    pub fn draw(&self, drawing: &Drawing, stage: &Stage) {
        match stage {
            Stage::Plane(view) => {
                let plane = Plane {
                    brush: self.brush,
                    context: self.context,
                    palette: self.palette,
                    view,
                    density: self.density,
                    room: self.room,
                    pi: self.pi,
                };
                self.marks(&plane, drawing, 0..=0);
                let mut marks = drawing.marks.iter().flatten().flat_map(|m| m.iter());
                plane.grid(!marks.any(|m| height(m) == 0));
                plane.axes();
                self.marks(&plane, drawing, 1..=4);
                self.names(&plane, drawing);
            }
            Stage::Space(_) => {
                if let (Some((picture, camera)), Stage::Space(space)) =
                    (&drawing.picture, &drawing.stage)
                {
                    self.picture(picture);
                    let setter = Setter {
                        context: self.context,
                        digits: 6,
                    };
                    let look = |p: &[f64]| {
                        let place = [p[0], p[1], p.get(2).copied().unwrap_or(0.0)];
                        space::visible(place, space, camera, picture, self.density)
                    };
                    let names: Vec<(Math, Option<Spot>, Spot)> = drawing
                        .lines
                        .iter()
                        .filter_map(|line| {
                            let (from, at) = match &line.objects[..] {
                                [Object::Point(at)] => (None, look(at)?),
                                [Object::Vector { from, to }] => (look(from), look(to)?),
                                _ => return None,
                            };
                            Some((setter.name(line.name()?, 14.0), from, at))
                        })
                        .collect();
                    let taken: Vec<Rect> = names
                        .iter()
                        .map(|(name, from, at)| plane::beside(name, *from, *at))
                        .collect();
                    let tools = (self.brush, self.context, self.palette);
                    space::labels(tools, (space, camera, picture, self.density), &taken);
                    for (name, from, at) in &names {
                        plane::name(self.brush, self.palette, name, *from, *at);
                    }
                }
            }
        }
    }

    fn marks(&self, plane: &Plane, drawing: &Drawing, levels: RangeInclusive<usize>) {
        let tone = |row: usize| Tone {
            color: self.palette.series(drawing.colors[row].unwrap_or(0)),
            strong: self.strong.contains(&row),
        };
        let grid = self.grid(drawing);
        let marks = drawing.marks.iter().enumerate().flat_map(|(row, marks)| {
            marks
                .iter()
                .flat_map(move |m| m.iter().map(move |m| (row, m)))
        });
        let mut marks: Vec<(usize, &Mark)> = marks
            .filter(|(row, mark)| {
                levels.contains(&height(mark))
                    && (!matches!(mark, Mark::Grid(_)) || grid == Some(*row))
            })
            .collect();
        // Short arrows come last, because they may lie on longer ones.
        let length = |mark: &Mark| match mark {
            Mark::Arrow { from, to, .. } => (to[0] - from[0]).hypot(to[1] - from[1]),
            _ => 0.0,
        };
        marks.sort_by(|(a, m), (b, n)| {
            let strong = |row: &usize| self.strong.contains(row);
            height(m)
                .cmp(&height(n))
                .then(length(n).total_cmp(&length(m)))
                .then(strong(a).cmp(&strong(b)))
        });
        for (row, mark) in marks {
            plane.mark(mark, tone(row));
        }
    }

    /// The matrix that shows its grid, because several grids or a grid among curves are too much:
    /// the chosen one, or the first where there are only points and vectors.
    fn grid(&self, drawing: &Drawing) -> Option<usize> {
        let moves = |row: &usize| {
            drawing
                .lines
                .get(*row)
                .is_some_and(|l| matches!(l.objects[..], [Object::Matrix(_)]))
        };
        let still = |o: &Object| {
            matches!(
                o,
                Object::Matrix(_)
                    | Object::Vector { .. }
                    | Object::Point(_)
                    | Object::Points(_)
                    | Object::Polygon(_)
                    | Object::Segment(..)
            )
        };
        let quiet = drawing.lines.iter().flat_map(|l| &l.objects).all(still);
        let first =
            || (0..drawing.lines.len()).find(|row| moves(row) && !drawing.marks[*row].is_empty());
        let strong = self.strong.iter().copied().rfind(moves);
        strong.or_else(|| first().filter(|_| quiet))
    }

    fn names(&self, plane: &Plane, drawing: &Drawing) {
        let setter = Setter {
            context: self.context,
            digits: 6,
        };
        for (line, marks) in drawing.lines.iter().zip(&drawing.marks) {
            let named = line.name().zip(marks.first());
            if let Some((name, marks)) = named
                && let [mark] = &marks[..]
            {
                plane.name(mark, &setter.name(name, 14.0));
            }
        }
    }

    fn picture(&self, picture: &Picture) {
        let stride = picture.width as i32 * 4;
        // SAFETY: Cairo only reads the pixels, and the surface is gone before they are.
        let image = unsafe {
            cairo::ImageSurface::create_for_data_unsafe(
                picture.pixels.as_ptr().cast_mut().cast(),
                cairo::Format::Rgb24,
                picture.width as i32,
                picture.height as i32,
                stride,
            )
        };
        let Ok(image) = image else { return };
        let (x, y) = (picture.x as f64, picture.y as f64);
        let (width, height) = (picture.width as f64, picture.height as f64);
        let area = [x, y, width, height].map(|v| v / self.density);
        let area = Rect::new(area[0], area[1], area[2], area[3]);
        self.brush.within(area, |cr| {
            let _ = cr.save();
            cr.scale(1.0 / self.density, 1.0 / self.density);
            if cr.set_source_surface(&image, x, y).is_ok() {
                cr.source().set_filter(cairo::Filter::Bilinear);
                let _ = cr.paint();
            }
            // Drop Cairo's reference to the pixels.
            cr.set_source_rgb(0.0, 0.0, 0.0);
            let _ = cr.restore();
        });
    }
}

/// The formulas behind the colors, for pictures that stand alone.
pub struct Legend {
    lines: Vec<(usize, Math)>,
    pub card: Rect,
}

impl Legend {
    const SIZE: f64 = 15.0;
    const APART: f64 = 9.0;

    pub fn new(context: &pango::Context, lines: &[Line], rows: &[Row]) -> Option<Self> {
        let setter = Setter { context, digits: 6 };
        let lines: Vec<(usize, Math)> = lines
            .iter()
            .enumerate()
            .filter(|(row, line)| {
                let says = line.shown.is_some() || line.kind == Kind::Field;
                !rows[*row].hidden && (!line.objects.is_empty() || says)
            })
            .filter_map(|(row, line)| {
                let formula = setter.statement(line.statement.as_ref()?, Self::SIZE);
                let result = line
                    .shown
                    .as_ref()
                    .map(|shown| setter.outcome(shown, line.number, Self::SIZE));
                let math = result.into_iter().fold(formula, |formula, result| {
                    formula.then(AROUND * Self::SIZE, result)
                });
                Some((row, math))
            })
            .collect();
        let width = lines.iter().map(|(_, m)| m.width).reduce(f64::max)? + 48.0;
        let height = lines
            .iter()
            .map(|(_, m)| m.height() + Self::APART)
            .sum::<f64>();
        Some(Self {
            lines,
            card: Rect::new(14.0, 14.0, width, height + 11.0),
        })
    }

    pub fn draw(&self, cr: &cairo::Context, palette: &Palette, colors: &[Option<usize>]) {
        paint::rounded(cr, self.card, 11.0);
        ink(cr, palette.surface(), 0.93);
        let _ = cr.fill_preserve();
        ink(cr, palette.ink, 0.1);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let mut y = self.card.y + 10.0;
        for (row, math) in &self.lines {
            let baseline = y + math.above;
            if let Some(color) = colors[*row] {
                let (x, y) = (self.card.x + 17.0, baseline - 0.36 * Self::SIZE);
                cr.new_path();
                cr.arc(x, y, 4.5, 0.0, std::f64::consts::TAU);
                ink(cr, palette.series(color), 1.0);
                let _ = cr.fill();
            }
            ink(cr, palette.ink, 0.95);
            math.draw(cr, self.card.x + 32.0, baseline);
            y += math.height() + Self::APART;
        }
    }
}
