//! A graph of the formulas that follow "plot" in the launcher, drawn by the plotter.
use crate::{draw, layout::Rect, shell::Model, text::Text, theme::Theme};
use std::sync::Arc;

pub const SIZE: (u32, u32) = (640, 412);
const GRAPH: Rect = Rect {
    x: 20.0,
    y: 52.0,
    w: 600.0,
    h: 320.0,
};
const CORNER: f32 = 12.0;

#[derive(Clone, Debug, Default)]
pub struct State {
    /// The size and background of pictures for this screen.
    pub look: String,
    /// Stays until the next picture is ready.
    pub picture: Option<Arc<tiny_skia::Pixmap>>,
}
impl State {
    pub fn fit(&mut self, theme: &Theme, canvas_scale: f32) {
        self.look = serde_json::json!({
            "size": [GRAPH.w, GRAPH.h],
            "scale": (theme.scale * canvas_scale).clamp(0.5, 2.0),
            "background": theme.notch(),
        })
        .to_string();
    }
}

pub fn hit(x: f32, y: f32) -> Option<usize> {
    GRAPH.contains(x, y).then_some(0)
}

pub fn draw(
    model: &Model,
    p: &mut tiny_skia::Pixmap,
    text: &mut Text,
    t: &Theme,
    s: f32,
    opacity: f32,
) {
    let entry = model
        .entries
        .first()
        .filter(|entry| entry.action_provider == "plot");
    let problem = entry.is_some_and(|entry| entry.category == "problem");
    let outdated = problem && entry.is_some_and(|entry| entry.image.is_empty());
    let place = Rect::new(
        (GRAPH.x * s).round(),
        (GRAPH.y * s).round(),
        (GRAPH.w * s).round(),
        (GRAPH.h * s).round(),
    );
    if let Some(picture) = &model.graph.picture
        && let Some(path) = draw::rounded_path(place, CORNER * s)
    {
        let scale = place.w / picture.width() as f32;
        let quality = if scale == 1.0 {
            tiny_skia::FilterQuality::Nearest
        } else {
            tiny_skia::FilterQuality::Bilinear
        };
        let paint = tiny_skia::Paint {
            shader: tiny_skia::Pattern::new(
                picture.as_ref().as_ref(),
                tiny_skia::SpreadMode::Pad,
                quality,
                opacity * if outdated { 0.35 } else { 1.0 },
                tiny_skia::Transform::from_scale(scale, scale).post_translate(place.x, place.y),
            ),
            ..Default::default()
        };
        p.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    let (fg, dim) = (t.text().alpha(opacity), t.dim().alpha(opacity));
    draw::outline(p, place, CORNER * s, s, fg.alpha(0.12));
    let baseline = (SIZE.1 as f32 - 15.0) * s;
    let (note, color) = match entry {
        _ if !model.error.is_empty() => (&*model.error, fg),
        Some(entry) => (&*entry.detail, if problem { fg } else { dim }),
        None => ("", dim),
    };
    let note: String = note.chars().take(60).collect();
    text.draw(p, &note, 26.0 * s, baseline, 10.0 * s, color);
    let keys = "Enter open · Ctrl+O actions";
    let left = (SIZE.0 as f32 - 26.0) * s - text.width(keys, 10.0 * s);
    text.draw(p, keys, left, baseline, 10.0 * s, dim);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{Entry, ImageKind, Page};

    fn typed(query: &str) -> Model {
        let mut model = Model::new(Page::Apps, 1, &Theme::default());
        model.query = query.into();
        model
    }

    #[test]
    fn formulas_after_plot_become_a_graph_that_opens_before_it_is_drawn() {
        for query in ["plot", "plotter", "sin(x)", "= plot x"] {
            assert!(!typed(query).plots(), "{query}");
        }
        let mut model = typed("plot  sin(x)/x, [1, 2]");
        model.entries = Default::default();
        model.filter();
        assert!(model.plots());
        assert_eq!(model.size(), SIZE);
        assert_eq!(model.hit(300.0, 200.0, SIZE.0 as f32), Some(0));
        assert_eq!(model.hit(300.0, 20.0, SIZE.0 as f32), None);
        let formulas = "sin(x)/x, [1, 2]";
        assert_eq!(
            model.command().unwrap(),
            ["search-activate", "plot", formulas, "open", formulas]
        );
    }

    #[test]
    fn the_last_graph_stays_until_the_next_one_is_loaded() {
        let mut model = typed("plot x");
        let graph = (String::from("/run/plot-1.png"), ImageKind::Graph);
        model.entries = Arc::new(vec![Entry {
            image: graph.0.clone(),
            action_provider: "plot".into(),
            ..Default::default()
        }]);
        assert_eq!(model.visible_images(), std::slice::from_ref(&graph));
        let picture = Arc::new(tiny_skia::Pixmap::new(2, 2).unwrap());
        model.images = [(graph, picture.clone())].into();
        model.keep_graph();
        model.images.clear();
        model.keep_graph();
        assert!(Arc::ptr_eq(model.graph.picture.as_ref().unwrap(), &picture));
    }

    #[test]
    fn pictures_match_the_pixels_of_the_screen() {
        let look = |light, canvas_scale| {
            let mut state = State::default();
            let theme = Theme {
                light,
                scale: 1.0,
                ..Theme::default()
            };
            state.fit(&theme, canvas_scale);
            serde_json::from_str::<serde_json::Value>(&state.look).unwrap()
        };
        assert_eq!(look(false, 1.25)["scale"], 1.25);
        assert_eq!(look(false, 1.25)["background"], "#000000");
        assert_eq!(look(true, 3.0)["scale"], 2.0);
        assert_eq!(look(true, 3.0)["background"], "#f8fafc");
    }
}
