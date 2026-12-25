use super::{
    Theme,
    geometry::Rect,
    paint::{Palette, Style, Text, blend, rgb},
};
use anyhow::Result;
use desktop_ring::{
    core::{self, Action, Request},
    monitors::{
        DisplayState, Monitor,
        arrange::{self, Tile},
        current_rule,
    },
};
use gtk::{cairo, gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy)]
struct Canvas {
    scale: f64,
    x: f64,
    y: f64,
}

impl Canvas {
    fn fit(area: &gtk::DrawingArea, tiles: &[Tile]) -> Self {
        let left = tiles.iter().map(|t| t.x).min().unwrap();
        let top = tiles.iter().map(|t| t.y).min().unwrap();
        let width = (tiles.iter().map(|t| t.x + t.w).max().unwrap() - left) as f64;
        let height = (tiles.iter().map(|t| t.y + t.h).max().unwrap() - top) as f64;
        let w = area.width() as f64;
        let h = area.height() as f64;
        let scale = (0.72 * w / width).min(0.68 * h / height);
        Self {
            scale,
            x: (w - width * scale) / 2.0 - left as f64 * scale,
            y: (h - height * scale) / 2.0 - top as f64 * scale,
        }
    }

    fn bounds(self, t: Tile) -> (f64, f64, f64, f64) {
        (
            self.x + t.x as f64 * self.scale,
            self.y + t.y as f64 * self.scale,
            t.w as f64 * self.scale,
            t.h as f64 * self.scale,
        )
    }
}

struct Editor {
    tiles: Vec<Tile>,
    selected: usize,
    drag: Option<(Canvas, Vec<Tile>)>,
}

impl Editor {
    fn update(&mut self, dx: f64, dy: f64) {
        let Some((canvas, initial)) = &self.drag else {
            return;
        };
        let idx = self.selected;
        let moving = initial[idx];
        let x = moving.x + (dx / canvas.scale).round() as i32;
        let y = moving.y + (dy / canvas.scale).round() as i32;
        self.tiles.clone_from(initial);
        // Dropping one matching screen on another exchanges their places.
        if let Some(other) = initial.iter().position(|t| {
            t.w == moving.w
                && t.h == moving.h
                && (t.x - x).abs() < t.w / 3
                && (t.y - y).abs() < t.h / 3
        }) && other != idx
        {
            self.tiles.swap(idx, other);
        } else if let Some(t) = arrange::snap(initial, idx, x, y) {
            self.tiles[idx] = t;
        }
    }
}

fn draw(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    editor: &Editor,
    ms: &[Monitor],
    theme: &Theme,
) {
    let palette = Palette::new(theme);
    let (bg, fg, accent) = (palette.background, palette.foreground, palette.accent);
    let text = |label: &str, size: f64, y: f64, x: f64, width: f64| {
        let style = Style {
            font: &theme.font,
            size,
            weight: gtk::pango::Weight::Normal,
            lines: 1,
        };
        let bounds = Rect::centered(x, y, width, size * 1.4);
        Text::new(&area.pango_context(), label, style, bounds).draw(cr);
    };
    let canvas = editor
        .drag
        .as_ref()
        .map(|(c, _)| *c)
        .unwrap_or_else(|| Canvas::fit(area, &editor.tiles));
    rgb(cr, fg, 0.13);
    for x in (10..area.width()).step_by(20) {
        for y in (10..area.height()).step_by(20) {
            cr.rectangle(x as f64, y as f64, 1.5, 1.5);
        }
    }
    let _ = cr.fill();
    for (i, t) in editor.tiles.iter().enumerate() {
        let (x, y, w, h) = canvas.bounds(*t);
        let selected = i == editor.selected;
        let ink = if selected { accent } else { fg };
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let radius = 8.0_f64.min(w.min(h) / 6.0);
        let inset = 3.0_f64.min(w.min(h) / 8.0);
        let (a, b) = (w / 2.0 - inset - radius, h / 2.0 - inset - radius);
        let quarter = std::f64::consts::FRAC_PI_2;
        cr.new_path();
        for (k, (dx, dy)) in [(a, b), (-a, b), (-a, -b), (a, -b)].iter().enumerate() {
            cr.arc(
                cx + dx,
                cy + dy,
                radius,
                k as f64 * quarter,
                (k + 1) as f64 * quarter,
            );
        }
        cr.close_path();
        rgb(cr, blend(bg, ink, if selected { 0.23 } else { 0.09 }), 1.0);
        let _ = cr.fill_preserve();
        rgb(cr, ink, if selected { 1.0 } else { 0.55 });
        cr.set_line_width(if selected { 2.5 } else { 1.2 });
        let _ = cr.stroke();
        let show_label = w >= 80.0 && h >= 62.0;
        rgb(cr, ink, 1.0);
        let raised = if show_label { 8.0 } else { 0.0 };
        let number = (i + 1).to_string();
        text(&number, 32.0_f64.min(h * 0.44), cy - raised, cx, w - 8.0);
        if show_label {
            let name = if ms[i].internal() {
                "Laptop"
            } else {
                &ms[i].name
            };
            text(name, 12.0, cy + 16.0, cx, w - 10.0);
        }
    }
}

fn identify(ms: &[Monitor]) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let outputs = display.monitors();
    for output in outputs.iter::<gdk::Monitor>().flatten() {
        let Some(i) = ms
            .iter()
            .position(|m| Some(m.name.as_str()) == output.connector().as_deref())
        else {
            continue;
        };
        let badge = gtk::Window::new();
        badge.init_layer_shell();
        badge.set_namespace(Some("desktop-ring-identify"));
        badge.set_layer(Layer::Overlay);
        badge.set_keyboard_mode(KeyboardMode::None);
        badge.set_monitor(Some(&output));
        for edge in [Edge::Top, Edge::Left] {
            badge.set_anchor(edge, true);
            LayerShell::set_margin(&badge, edge, 48);
        }
        badge.add_css_class("ring-number");
        badge.set_child(Some(&gtk::Label::new(Some(&(i + 1).to_string()))));
        badge.present();
        if let Some(surface) = badge.surface() {
            surface.set_input_region(&cairo::Region::create());
        }
        glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || badge.close());
    }
}

pub(super) fn css(theme: &Theme) -> String {
    let (bg, fg, accent) = (&theme.background, &theme.foreground, &theme.accent);
    let font = &theme.font;
    format!("
        .ring-editor, window.ring-number {{ font-family: '{font}'; }}
        .ring-editor {{ background: {bg}; color: {fg}; padding: 26px; border-radius: 20px;
            border: 1px solid alpha({fg},0.25); box-shadow: 0 16px 48px rgba(0,0,0,0.30); }}
        .ring-editor .heading {{ font-size: 21px; font-weight: bold; }}
        .ring-editor .caption {{ font-size: 14px; color: alpha({fg},0.85); }}
        .ring-editor .preview {{ background: alpha({fg},0.035); border-radius: 12px;
            border: 1px solid alpha({fg},0.14); }}
        .ring-editor button {{ background: alpha({fg},0.09); color: {fg}; padding: 6px 16px;
            border: none; box-shadow: none; border-radius: 9px; font-weight: 600; }}
        .ring-editor button:hover {{ background: alpha({fg},0.17); }}
        .ring-editor button.primary, window.ring-number {{ background: {accent}; color: {bg}; }}
        .ring-editor button.primary:hover {{ background: mix({accent},{fg},0.25); }}
        .ring-editor button:disabled {{ opacity: 0.45; }}
        window.ring-number {{ border-radius: 16px; font-weight: bold; font-size: 64px; padding: 10px 38px; }}
    ")
}

pub(super) fn open(
    window: &gtk::Window,
    ring: &gtk::DrawingArea,
    state: &DisplayState,
    theme: &Theme,
) -> Result<()> {
    anyhow::ensure!(state.can_arrange(), "Displays changed. Reopen Displays.");
    let ms = Rc::new(state.monitors.clone());
    let initial: Vec<_> = ms
        .iter()
        .map(|m| arrange::tile(&current_rule(m)))
        .collect::<Result<_>>()?;
    let editor = Rc::new(RefCell::new(Editor {
        tiles: initial.clone(),
        selected: ms.iter().position(|m| m.focused).unwrap_or(0),
        drag: None,
    }));
    let shade = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 14);
    panel.add_css_class("ring-editor");
    panel.set_halign(gtk::Align::Center);
    panel.set_valign(gtk::Align::Center);
    panel.set_vexpand(true);
    shade.append(&panel);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let title = gtk::Label::new(Some("Arrange displays"));
    title.add_css_class("heading");
    title.set_hexpand(true);
    title.set_xalign(0.0);
    header.append(&title);
    let identify_button = gtk::Button::with_label("Identify");
    header.append(&identify_button);
    panel.append(&header);
    let hint = gtk::Label::new(Some(
        "Drag screens to match your desk. Drop matching screens on each other to swap.",
    ));
    hint.set_xalign(0.0);
    hint.add_css_class("caption");
    hint.set_wrap(true);
    hint.set_max_width_chars(55);
    panel.append(&hint);
    let area = gtk::DrawingArea::new();
    area.add_css_class("preview");
    area.set_content_width((window.width() - 112).clamp(300, 740));
    area.set_content_height((window.height() - 300).clamp(145, 300));
    area.set_cursor_from_name(Some("grab"));
    panel.append(&area);
    let status = gtk::Label::new(None);
    status.set_xalign(0.0);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    status.set_max_width_chars(55);
    panel.append(&status);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let reset = gtk::Button::with_label("Reset");
    let automatic = gtk::Button::with_label("Use automatic");
    automatic.set_tooltip_text(Some("Forget the saved positions of these displays"));
    automatic.set_visible(state.custom);
    let space = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    space.set_hexpand(true);
    let cancel = gtk::Button::with_label("Cancel");
    let apply = gtk::Button::with_label("Apply");
    apply.add_css_class("primary");
    actions.append(&reset);
    actions.append(&automatic);
    actions.append(&space);
    actions.append(&cancel);
    actions.append(&apply);
    panel.append(&actions);
    let refresh = {
        let (editor, status, ms, apply) =
            (editor.clone(), status.clone(), ms.clone(), apply.clone());
        move |area: &gtk::DrawingArea| {
            let e = editor.borrow();
            let m = &ms[e.selected];
            let valid = arrange::validate(&e.tiles);
            apply.set_sensitive(valid.is_ok() && e.drag.is_none());
            status.set_label(&match valid {
                Err(err) => err.to_string(),
                Ok(()) => format!(
                    "{}   ·   {}   ·   {}   ·   {} × {}   ·   {:.0} Hz",
                    e.selected + 1,
                    if m.internal() { "Laptop" } else { &m.model },
                    m.name,
                    m.width,
                    m.height,
                    m.refresh
                ),
            });
            area.queue_draw();
        }
    };
    refresh(&area);
    let (e, monitors, theme) = (editor.clone(), ms.clone(), theme.clone());
    area.set_draw_func(move |a, cr, _, _| draw(a, cr, &e.borrow(), &monitors, &theme));
    let gesture = gtk::GestureDrag::new();
    let (e, refresh_begin) = (editor.clone(), refresh.clone());
    gesture.connect_drag_begin(move |gesture, x, y| {
        let Some(a) = gesture.widget().and_downcast::<gtk::DrawingArea>() else {
            return;
        };
        let mut editor = e.borrow_mut();
        let canvas = Canvas::fit(&a, &editor.tiles);
        if let Some(i) = editor.tiles.iter().position(|t| {
            let (left, top, w, h) = canvas.bounds(*t);
            x >= left && x < left + w && y >= top && y < top + h
        }) {
            editor.selected = i;
            editor.drag = Some((canvas, editor.tiles.clone()));
            a.set_cursor_from_name(Some("grabbing"));
            drop(editor);
            refresh_begin(&a);
        }
    });
    let e = editor.clone();
    gesture.connect_drag_update(move |gesture, x, y| {
        e.borrow_mut().update(x, y);
        if let Some(a) = gesture.widget() {
            a.queue_draw();
        }
    });
    let (e, refresh_end) = (editor.clone(), refresh.clone());
    gesture.connect_drag_end(move |gesture, _, _| {
        let Some(a) = gesture.widget().and_downcast::<gtk::DrawingArea>() else {
            return;
        };
        e.borrow_mut().drag = None;
        a.set_cursor_from_name(Some("grab"));
        refresh_end(&a);
    });
    area.add_controller(gesture);
    let (e, a) = (editor.clone(), area.clone());
    reset.connect_clicked(move |_| {
        e.borrow_mut().tiles.clone_from(&initial);
        refresh(&a);
    });
    let monitors = ms.clone();
    identify_button.connect_clicked(move |_| identify(&monitors));
    let (w, ring) = (window.downgrade(), ring.clone());
    cancel.connect_clicked(move |_| {
        if let Some(window) = w.upgrade() {
            window.set_child(Some(&ring));
            ring.grab_focus();
        }
    });
    let submit = {
        let (window, panel) = (window.downgrade(), panel.downgrade());
        move |action: Action| {
            let (window, panel, status) = (window.clone(), panel.clone(), status.clone());
            if let Some(panel) = panel.upgrade() {
                panel.set_sensitive(false);
            }
            status.set_label("Applying positions…");
            glib::spawn_future_local(async move {
                let request = Request::Act { action };
                let result = gio::spawn_blocking(move || core::request(&request).map(drop))
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Could not apply positions")));
                match result {
                    Ok(()) => {
                        if let Some(window) = window.upgrade() {
                            window.close();
                        }
                    }
                    Err(error) => {
                        status.set_label(&error.to_string());
                        if let Some(panel) = panel.upgrade() {
                            panel.set_sensitive(true);
                        }
                    }
                }
            });
        }
    };
    let forget = submit.clone();
    automatic.connect_clicked(move |_| forget(Action::ResetLayout));
    apply.connect_clicked(move |_| {
        let tiles = ms
            .iter()
            .zip(&editor.borrow().tiles)
            .map(|(m, tile)| (arrange::key(m), *tile))
            .collect();
        submit(Action::Arrange { tiles });
    });
    window.set_child(Some(&shade));
    identify_button.grab_focus();
    Ok(())
}
