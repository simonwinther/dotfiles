//! The window. It passes input on to the application and shows what that paints.
use crate::{
    app::{App, Layer, Taken, Wish},
    document::{Saved, Sessions},
    engine::{Engine, Row},
    export,
    paint::{Brush, Rect, Shapes, Stamps},
    theme::{self, Palette, Rgb},
    worker::Worker,
};
use anyhow::{Context, Result};
use gtk::{cairo, gdk, gio, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use plot_core::view::Spot;
use std::{
    cell::{Cell, OnceCell, RefCell},
    path::{Path, PathBuf},
    time::Duration,
};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Canvas {
        pub app: RefCell<Option<App>>,
        pub entry: OnceCell<gtk::Text>,
        pub css: gtk::CssProvider,
        /// What each layer looked like when it was last painted.
        pub nodes: RefCell<[Option<gsk::RenderNode>; Layer::ALL.len()]>,
        pub stamps: Stamps,
        pub place: Cell<Option<Rect>>,
        pub ticking: Cell<bool>,
        pub alarm: Cell<Option<glib::SourceId>>,
        /// Set while the entry gets its text from the application.
        pub filling: Cell<bool>,
        /// The key that is down.
        pub held: Cell<Option<u32>>,
        /// The size of a pinch when it was last seen.
        pub pinch: Cell<f64>,
        pub sessions: OnceCell<Option<Sessions>>,
        /// The file that keeps this sheet.
        pub file: RefCell<Option<PathBuf>>,
        pub monitor: OnceCell<gio::FileMonitor>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "PlotCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            let entry = gtk::Text::new();
            entry.add_css_class("formula");
            entry.set_visible(false);
            entry.set_parent(&*self.obj());
            let _ = self.entry.set(entry);
        }
        fn dispose(&self) {
            if let Some(entry) = self.entry.get() {
                entry.unparent();
            }
        }
    }

    impl WidgetImpl for Canvas {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if let Some(entry) = self.entry.get() {
                entry.measure(orientation, for_size);
            }
            let least = if orientation == gtk::Orientation::Horizontal {
                360
            } else {
                240
            };
            (least, least, -1, -1)
        }
        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let canvas = self.obj();
            let density = canvas
                .native()
                .and_then(|n| n.surface())
                .map_or(1.0, |s| s.scale());
            if let Some(app) = &mut *self.app.borrow_mut() {
                app.resize([f64::from(width.max(1)), f64::from(height.max(1))], density);
            }
            if let (Some(entry), Some(place)) = (self.entry.get(), self.place.get()) {
                let at = graphene::Point::new(place.x as f32, place.y as f32);
                let (width, height) = (place.width.max(1.0) as i32, place.height.max(1.0) as i32);
                entry.allocate(
                    width,
                    height,
                    -1,
                    Some(gsk::Transform::new().translate(&at)),
                );
            }
            canvas.wake();
        }
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let mut app = self.app.borrow_mut();
            let Some(app) = &mut *app else { return };
            app.arrange();
            let mut nodes = self.nodes.borrow_mut();
            for (layer, node) in Layer::ALL.into_iter().zip(nodes.iter_mut()) {
                if app.take_dirty(layer) {
                    *node = painted(app, layer, &self.stamps);
                }
                if let Some(node) = node {
                    snapshot.append_node(&*node);
                }
                if layer == Layer::List
                    && let Some(entry) = self.entry.get()
                {
                    self.obj().snapshot_child(entry, snapshot);
                }
            }
        }
    }
}

/// Paint a layer into a node that GTK can show again without asking.
fn painted(app: &App, layer: Layer, stamps: &Stamps) -> Option<gsk::RenderNode> {
    let nowhere = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).ok()?;
    let shapes = Shapes::new(app.size(), app.density(), stamps);
    let brush = Brush {
        cr: &cairo::Context::new(&nowhere).ok()?,
        window: Some(&shapes),
    };
    app.paint(layer, brush);
    Some(shapes.into_node())
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>) @extends gtk::Widget;
}

thread_local! {
    /// Lets the drawing thread wake the window.
    static CANVAS: glib::WeakRef<Canvas> = glib::WeakRef::new();
}

fn color([r, g, b]: Rgb, alpha: f64) -> String {
    let byte = |v: f64| (v * 255.0).round();
    format!("rgba({}, {}, {}, {alpha})", byte(r), byte(g), byte(b))
}

impl Canvas {
    fn new(palette: Palette) -> Result<Self> {
        let canvas: Self = glib::Object::builder().property("focusable", true).build();
        CANVAS.with(|c| c.set(Some(&canvas)));
        let worker = Worker::new(|| {
            glib::MainContext::default()
                .invoke(|| CANVAS.with(|c| c.upgrade().iter().for_each(Self::wake)));
        })?;
        let app = App::new(canvas.create_pango_context(), worker, palette);
        canvas.imp().app.replace(Some(app));
        canvas.connect_input();
        canvas.follow_theme();
        Ok(canvas)
    }

    /// Change the application, and do what it wants afterwards.
    fn with<T>(&self, change: impl FnOnce(&mut App) -> T) -> Option<T> {
        let result = self.imp().app.borrow_mut().as_mut().map(change);
        self.grant();
        self.wake();
        result
    }

    fn entry(&self) -> &gtk::Text {
        self.imp().entry.get_or_init(gtk::Text::new)
    }

    // ---- Time ----

    /// Update before the next frame, and go on for as long as something moves.
    fn wake(&self) {
        if self.imp().ticking.replace(true) {
            return;
        }
        self.add_tick_callback(|canvas, clock| {
            let moving = canvas.tick(clock.frame_time() as f64 / 1e6);
            if !moving {
                canvas.imp().ticking.set(false);
                canvas.sleep();
            }
            if moving {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }
    fn tick(&self, now: f64) -> bool {
        let (moving, dirty, place, save) = {
            let mut app = self.imp().app.borrow_mut();
            let Some(app) = &mut *app else { return false };
            (
                app.advance(now),
                app.is_dirty(),
                app.entry(),
                app.take_save(),
            )
        };
        self.grant();
        if save {
            self.save(false);
        }
        if self.imp().place.replace(place) != place {
            self.entry().set_visible(place.is_some());
            self.queue_allocate();
        }
        if dirty {
            self.queue_draw();
        }
        moving
    }
    /// Rest until something is due by itself.
    fn sleep(&self) {
        let imp = self.imp();
        if let Some(alarm) = imp.alarm.take() {
            alarm.remove();
        }
        let due = imp.app.borrow().as_ref().and_then(App::due);
        imp.alarm.set(due.map(|seconds| {
            let canvas = self.downgrade();
            glib::timeout_add_local_once(Duration::from_secs_f64(seconds), move || {
                let Some(canvas) = canvas.upgrade() else {
                    return;
                };
                canvas.imp().alarm.set(None);
                canvas.wake();
            })
        }));
    }

    // ---- Input ----

    fn connect_input(&self) {
        let keys = gtk::EventControllerKey::new();
        // Before the entry, which would take Tab and Escape for itself.
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let canvas = self.downgrade();
        keys.connect_key_pressed(move |keys, key, code, state| {
            let Some(canvas) = canvas.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let repeats = canvas.imp().held.replace(Some(code)) == Some(code);
            match canvas.with(|app| {
                if repeats {
                    app.repeat(key, state)
                } else {
                    app.key(key, state)
                }
            }) {
                Some(Taken::Yes) => glib::Propagation::Stop,
                Some(Taken::Written) => {
                    // The entry's input method also understands dead keys.
                    keys.forward(canvas.entry());
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        let canvas = self.downgrade();
        keys.connect_key_released(move |_, _, code, _| {
            let Some(canvas) = canvas.upgrade() else {
                return;
            };
            if canvas.imp().held.get() == Some(code) {
                canvas.imp().held.set(None);
            }
        });
        self.add_controller(keys);

        let on_entry = |canvas: &Self, x: f64, y: f64| {
            canvas.imp().place.get().is_some_and(|p| p.contains(x, y))
        };
        let click = gtk::GestureClick::builder().button(0).build();
        let canvas = self.downgrade();
        click.connect_pressed(move |click, count, x, y| {
            let Some(canvas) = canvas.upgrade().filter(|c| !on_entry(c, x, y)) else {
                return;
            };
            let (button, state) = (click.current_button(), click.current_event_state());
            canvas.with(|app| app.press(button, [x, y], count, state));
        });
        let canvas = self.downgrade();
        click.connect_released(move |_, _, x, y| {
            let Some(canvas) = canvas.upgrade() else {
                return;
            };
            canvas.with(|app| app.release([x, y]));
        });
        self.add_controller(click);

        let motion = gtk::EventControllerMotion::new();
        let point = |canvas: &Self, at: Option<Spot>| {
            let shape = canvas.with(|app| {
                app.motion(at);
                app.cursor()
            });
            canvas.set_cursor_from_name(shape);
        };
        let canvas = self.downgrade();
        motion.connect_motion(move |_, x, y| {
            if let Some(canvas) = canvas.upgrade() {
                point(&canvas, Some([x, y]));
            }
        });
        let canvas = self.downgrade();
        motion.connect_leave(move |_| {
            if let Some(canvas) = canvas.upgrade() {
                point(&canvas, None);
            }
        });
        self.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let canvas = self.downgrade();
        scroll.connect_scroll(move |scroll, x, y| {
            let Some(canvas) = canvas.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let touchpad = scroll.unit() == gdk::ScrollUnit::Surface;
            canvas.with(|app| app.scroll([x, y], touchpad, scroll.current_event_state()));
            glib::Propagation::Stop
        });
        self.add_controller(scroll);

        let pinch = gtk::GestureZoom::new();
        let canvas = self.downgrade();
        pinch.connect_begin(move |_, _| {
            if let Some(canvas) = canvas.upgrade() {
                canvas.imp().pinch.set(1.0);
            }
        });
        let canvas = self.downgrade();
        pinch.connect_scale_changed(move |_, scale| {
            let Some(canvas) = canvas.upgrade() else {
                return;
            };
            let before = canvas.imp().pinch.replace(scale);
            if before > 0.0 && scale > 0.0 {
                canvas.with(|app| app.pinch(scale / before));
            }
        });
        self.add_controller(pinch);

        let entry = self.entry();
        let typed = |canvas: &glib::WeakRef<Self>, entry: &gtk::Text| {
            let Some(canvas) = canvas.upgrade().filter(|c| !c.imp().filling.get()) else {
                return;
            };
            let text = entry.text();
            let cursor = text
                .char_indices()
                .nth(entry.position().max(0) as usize)
                .map_or(text.len(), |(at, _)| at);
            canvas.with(|app| app.typed(&text, cursor));
        };
        let canvas = self.downgrade();
        entry.connect_changed(move |entry| typed(&canvas, entry));
        let canvas = self.downgrade();
        entry.connect_cursor_position_notify(move |entry| typed(&canvas, entry));
    }

    // ---- Wishes ----

    fn grant(&self) {
        let wishes = self.imp().app.borrow_mut().as_mut().map(App::take_wishes);
        for wish in wishes.into_iter().flatten() {
            if let Err(error) = self.grant_one(wish) {
                self.tell(&format!("{error:#}"), true);
            }
        }
    }
    fn tell(&self, text: &str, problem: bool) {
        if let Some(app) = &mut *self.imp().app.borrow_mut() {
            app.say(text, problem);
        }
        self.wake();
    }

    fn grant_one(&self, wish: Wish) -> Result<()> {
        match wish {
            Wish::Edit(text, select) => {
                let entry = self.entry();
                let place = |at: usize| text[..at].chars().count() as i32;
                self.imp().filling.set(true);
                if entry.text() != text {
                    entry.set_text(&text);
                }
                entry.set_visible(true);
                entry.grab_focus_without_selecting();
                entry.select_region(place(select.start), place(select.end));
                self.imp().filling.set(false);
                if let Some(app) = &mut *self.imp().app.borrow_mut() {
                    app.typed(&text, select.end);
                }
            }
            Wish::Leave => {
                self.grab_focus();
            }
            Wish::Copy(text) => self.clipboard().set_text(&text),
            Wish::CopyPicture => {
                let mut data = vec![];
                self.export(|export| {
                    export::png(&mut export.image(&mut Engine::default())?, &mut data)
                })?;
                let content =
                    gdk::ContentProvider::for_bytes("image/png", &glib::Bytes::from_owned(data));
                self.clipboard().set_content(Some(&content))?;
                self.tell("Picture copied", false);
            }
            Wish::Paste => {
                let canvas = self.downgrade();
                self.clipboard()
                    .read_text_async(gio::Cancellable::NONE, move |text| {
                        let (Some(canvas), Ok(Some(text))) = (canvas.upgrade(), text) else {
                            return;
                        };
                        canvas.with(|app| app.paste(&text));
                    });
            }
            Wish::Save(kind) => self.ask_for_name(kind),
            Wish::Browse => self.browse(),
            Wish::Recent => {
                self.save(true);
                let recent = self
                    .sessions()
                    .map(|s| s.recent().take(6).collect())
                    .unwrap_or_default();
                if let Some(app) = &mut *self.imp().app.borrow_mut() {
                    app.offer(recent);
                }
            }
            Wish::Open(path) => {
                self.save(true);
                self.open(&path)?;
            }
            Wish::New => {
                self.save(true);
                self.imp().file.replace(None);
                self.load(&Saved::default(), None);
            }
            Wish::Close => {
                if let Some(window) = self.root().and_downcast::<gtk::Window>() {
                    window.close();
                }
            }
        }
        Ok(())
    }

    fn export<T>(&self, make: impl FnOnce(&export::Export) -> Result<T>) -> Result<T> {
        let app = self.imp().app.borrow();
        make(&app.as_ref().context("The window is closing")?.export())
    }
    fn window(&self) -> Option<gtk::Window> {
        self.root().and_downcast()
    }
    fn dialog(&self, title: &str) -> gtk::FileDialog {
        gtk::FileDialog::builder().title(title).modal(true).build()
    }
    fn ask_for_name(&self, kind: &'static str) {
        let dialog = self.dialog("Save");
        dialog.set_initial_name(Some(&format!("plot.{kind}")));
        let canvas = self.downgrade();
        dialog.save(
            self.window().as_ref(),
            gio::Cancellable::NONE,
            move |answer| {
                // Closing the dialog is an answer as well.
                let (Some(canvas), Some(path)) =
                    (canvas.upgrade(), answer.ok().and_then(|f| f.path()))
                else {
                    return;
                };
                let path = if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(kind))
                {
                    path
                } else {
                    path.with_extension(kind)
                };
                let saved = if kind == "plot" {
                    canvas.keep_in(&path)
                } else {
                    canvas.export(|e| e.save(&mut Engine::default(), &path))
                };
                match saved {
                    Ok(()) => canvas.tell(
                        &format!(
                            "Saved {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ),
                        false,
                    ),
                    Err(error) => canvas.tell(&format!("{error:#}"), true),
                }
            },
        );
    }
    fn browse(&self) {
        let dialog = self.dialog("Open");
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Sheets"));
        filter.add_suffix("plot");
        dialog.set_default_filter(Some(&filter));
        let canvas = self.downgrade();
        dialog.open(
            self.window().as_ref(),
            gio::Cancellable::NONE,
            move |answer| {
                let (Some(canvas), Some(path)) =
                    (canvas.upgrade(), answer.ok().and_then(|f| f.path()))
                else {
                    return;
                };
                canvas.save(true);
                if let Err(error) = canvas.open(&path) {
                    canvas.tell(&format!("{error:#}"), true);
                }
            },
        );
    }

    // ---- Files ----

    fn sessions(&self) -> Option<&Sessions> {
        self.imp().sessions.get_or_init(Sessions::new).as_ref()
    }
    fn load(&self, saved: &Saved, range: Option<(f64, f64)>) {
        self.with(|app| app.load(saved, range));
        self.entitle();
    }
    /// Open a sheet, and keep it in its file from now on.
    fn open(&self, path: &Path) -> Result<()> {
        let saved = Saved::read(path)?;
        let sessions = self.sessions();
        let own = match sessions.filter(|s| s.has(path)) {
            Some(sessions) => sessions.claim(path)?,
            None => path.to_owned(),
        };
        self.imp().file.replace(Some(own));
        self.load(&saved, None);
        Ok(())
    }
    fn keep_in(&self, path: &Path) -> Result<()> {
        let saved = self
            .imp()
            .app
            .borrow()
            .as_ref()
            .map(App::saved)
            .unwrap_or_default();
        saved.write(path)?;
        let old = self.imp().file.replace(Some(path.to_owned()));
        if let (Some(old), Some(sessions)) = (old, self.sessions())
            && sessions.has(&old)
        {
            let _ = std::fs::remove_file(old);
        }
        Ok(())
    }
    /// Write the sheet into its file, now or in the background.
    fn save(&self, now: bool) {
        let imp = self.imp();
        let Some(saved) = imp
            .app
            .borrow()
            .as_ref()
            .filter(|a| !a.is_empty() || imp.file.borrow().is_some())
            .map(App::saved)
        else {
            return;
        };
        if imp.file.borrow().is_none() {
            imp.file
                .replace(self.sessions().and_then(|s| s.fresh().ok()));
        }
        let Some(path) = imp.file.borrow().clone() else {
            return;
        };
        self.entitle();
        if now {
            if let Err(error) = saved.write(&path) {
                eprintln!("plot: {error:#}");
            }
            return;
        }
        let canvas = self.downgrade();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || saved.write(&path)).await;
            if let (Some(canvas), Ok(Err(error))) = (canvas.upgrade(), result) {
                canvas.tell(&format!("{error:#}"), true);
            }
        });
    }
    fn entitle(&self) {
        let title = self.imp().app.borrow().as_ref().map(App::title);
        if let (Some(window), Some(title)) = (self.window(), title) {
            window.set_title(Some(&title));
        }
    }

    // ---- Theme ----

    fn follow_theme(&self) {
        self.style();
        gtk::style_context_add_provider_for_display(
            &self.display(),
            &self.imp().css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        // Changing the theme replaces the link to its folder.
        let Some(folder) = theme::path().and_then(|p| {
            Some((
                p.parent()?.parent()?.to_owned(),
                p.parent()?.file_name()?.to_owned(),
            ))
        }) else {
            return;
        };
        let (folder, name) = folder;
        let monitor = gio::File::for_path(folder)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
        let Ok(monitor) = monitor else { return };
        let canvas = self.downgrade();
        monitor.connect_changed(move |_, file, other, _| {
            let is = |file: &gio::File| file.basename().is_some_and(|n| n.as_os_str() == name);
            let Some(canvas) = canvas
                .upgrade()
                .filter(|_| is(file) || other.is_some_and(is))
            else {
                return;
            };
            let palette = Palette::load();
            let changed = canvas
                .imp()
                .app
                .borrow()
                .as_ref()
                .is_some_and(|a| a.palette != palette);
            if changed {
                canvas.with(|app| app.recolor(palette));
                canvas.style();
            }
        });
        let _ = self.imp().monitor.set(monitor);
    }
    fn style(&self) {
        let Some(palette) = self.imp().app.borrow().as_ref().map(|a| a.palette) else {
            return;
        };
        let (ink, accent) = (color(palette.ink, 0.95), color(palette.accent, 1.0));
        self.imp().css.load_from_string(&format!(
            "window.plot {{ background: {}; }}
            text.formula {{ background: none; color: {ink}; caret-color: {accent}; font: 14px monospace; }}
            text.formula > selection {{ background: {}; color: {ink}; }}",
            color(palette.background, 1.0),
            color(palette.accent, 0.35),
        ));
    }
}

/// What to show first.
pub enum Start {
    /// The sheet from last time.
    Last,
    Formulas(Vec<Row>, Option<(f64, f64)>),
    File(PathBuf),
}

pub fn run(start: Start) -> Result<()> {
    // Cairo starts faster than a GPU context, and needs far less memory.
    // SAFETY: GTK has not started, so this is the only thread.
    unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    glib::set_prgname(Some("plot"));
    gtk::init().context("Cannot open a window")?;
    let canvas = Canvas::new(Palette::load())?;
    let window = gtk::Window::builder()
        .title("Plot")
        .decorated(false)
        .default_width(1200)
        .default_height(780)
        .css_classes(["plot"])
        .child(&canvas)
        .build();
    match start {
        Start::Formulas(rows, range) => canvas.load(&Saved::new(&rows, None, None, false), range),
        Start::File(path) => canvas.open(&path)?,
        Start::Last => {
            let last = canvas.sessions().and_then(|s| s.recent().next());
            if !last.is_some_and(|(path, _)| canvas.open(&path).is_ok()) {
                canvas.load(&Saved::default(), None);
            }
        }
    }
    window.connect_is_active_notify(glib::clone!(
        #[weak]
        canvas,
        // Another window may get to know that a key was released.
        move |_| canvas.imp().held.set(None)
    ));
    let main = glib::MainLoop::new(None, false);
    window.connect_close_request(glib::clone!(
        #[strong]
        main,
        #[strong]
        canvas,
        move |_| {
            canvas.save(true);
            main.quit();
            glib::Propagation::Proceed
        }
    ));
    window.present();
    canvas.grab_focus();
    if let Some(surface) = window.surface() {
        surface.connect_scale_notify(glib::clone!(
            #[weak]
            canvas,
            move |_| canvas.queue_allocate()
        ));
    }
    main.run();
    if let Some(sessions) = canvas.sessions() {
        sessions.tidy();
    }
    Ok(())
}
