//! The ring's window. Everything it shows and does is decided in `ring` and `scene`.
mod arrange;
mod geometry;
mod icons;
mod motion;
mod paint;
mod ring;
mod scene;
mod snowflake;
use anyhow::{Context, Result, ensure};
use desktop_ring::{
    core::{
        self, Action, Request, Response, Snapshot,
        config::{self, Config, Theme},
        launch::Launch,
        menu::{Channel, Choice, Scope},
    },
    monitors::ipc,
    nix::Generation,
};
use gtk::{cairo, gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use ring::{Outcome, Ring};
use scene::Scene;
use std::{
    cell::{Cell, RefCell},
    f64::consts::{FRAC_PI_2, PI},
    io::{ErrorKind, Read, Write},
    os::{
        fd::AsRawFd,
        unix::net::{UnixListener, UnixStream},
    },
    rc::Rc,
    time::{Duration, Instant},
};

/// Percent per notch of a wheel, and per pixel of a touchpad.
const NOTCH: f64 = 5.0;
const PIXEL: f64 = 0.3;
/// How far the pointer has to move before it selects something in a new menu.
const NUDGE: f64 = 6.0;
/// How far outside the ring its sectors still react.
const REACH: f64 = 28.0;
/// A second click this soon, in the same place, belongs to a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(250);
/// Letting go of Super sooner than this ends a tap, not a flick.
const TAP: Duration = Duration::from_millis(150);
const TOAST: Duration = Duration::from_secs(5);
/// How long a changed volume stays readable in place of the logo.
const READING: Duration = Duration::from_millis(1100);

/// Show the ring, or the entry with the given address. With `--wait`, stay ready in the
/// background and take addresses from the menu socket instead, which saves starting GTK
/// for each key press.
fn main() -> Result<()> {
    let argument = std::env::args().nth(1).unwrap_or_default();
    let wait = argument == "--wait";
    let Some(listener) = listen()? else {
        ensure!(!wait, "another desktop-ring-ui is already waiting");
        let mut stream = UnixStream::connect(core::menu_socket_path()?)?;
        return Ok(stream.write_all(argument.as_bytes())?);
    };
    // The ring is a small drawing. Cairo starts faster than a GPU context and does not
    // keep one alive in the background.
    // SAFETY: GTK has not started, so this is the only thread.
    unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    gtk::init()?;
    ensure!(
        gtk4_layer_shell::is_supported(),
        "desktop-ring requires Wayland layer-shell"
    );
    let display = gdk::Display::default().context("no GDK display")?;
    let css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    if wait {
        warm_up(&css)?;
    }
    let app = Rc::new(App {
        main: glib::MainLoop::new(None, false),
        display,
        css,
        wait,
        session: RefCell::new(None),
        requests: Cell::new(0),
    });
    glib::source::unix_fd_add_local(
        listener.as_raw_fd(),
        glib::IOCondition::IN,
        glib::clone!(
            #[strong]
            app,
            move |_, _| {
                while let Ok((stream, _)) = listener.accept() {
                    app.show(&address(stream));
                }
                glib::ControlFlow::Continue
            }
        ),
    );
    if !wait {
        app.show(&argument);
    }
    // Opening may have failed, or the ring may already be closed again.
    if wait || app.session.borrow().is_some() {
        app.main.run();
    }
    if !wait {
        let _ = std::fs::remove_file(core::menu_socket_path()?);
    }
    Ok(())
}

/// What a client of the menu socket asks for. Nothing means to open or close the ring.
fn address(stream: UnixStream) -> String {
    let mut address = String::new();
    // Whoever connects writes at once, so this never holds up the ring for long.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let _ = stream.take(4096).read_to_string(&mut address);
    address.trim().into()
}

/// Load fonts and icons before the first key press needs them.
fn warm_up(css: &gtk::CssProvider) -> Result<()> {
    let config = Rc::new(config::load()?);
    let theme = themed(config.theme.clone());
    css.load_from_string(&styles(&theme));
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 512, 512)?;
    let context = cairo::Context::new(&surface)?;
    let mut snapshot = Snapshot::default();
    snapshot.nix.generations = [true, false]
        .map(|current| Generation {
            number: 1,
            current,
            ..Default::default()
        })
        .into();
    let mut ring = Ring::new(snapshot, config);
    let radius = theme.radius;
    let mut scene = Scene::new(theme, radius, &ring);
    // The logo, then numbers and a command in a monospace font.
    for entry in ["", "nixos/generations", "nixos/clean-up"] {
        if !entry.is_empty() && ring.go(entry).is_err() {
            continue;
        }
        scene.sync(&ring, false);
        scene.paint(&context, &ring);
    }
    Ok(())
}
fn styles(theme: &Theme) -> String {
    format!(
        "window.desktop-ring {{ background: rgba(0,0,0,0.42); }} {}",
        arrange::css(theme)
    )
}

/// Claim the menu socket, unless another process already answers on it.
fn listen() -> Result<Option<UnixListener>> {
    use std::os::unix::fs::DirBuilderExt;
    let path = core::menu_socket_path()?;
    if UnixStream::connect(&path).is_ok() {
        return Ok(None);
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().context("invalid menu socket path")?)?;
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    listener.set_nonblocking(true)?;
    Ok(Some(listener))
}

fn themed(mut theme: Theme) -> Theme {
    if !theme.follow_desktop_palette {
        return theme;
    }
    // The desktop palette changes at runtime; the declared colors remain the fallback.
    let path = config::base("XDG_STATE_HOME", ".local/state").join("desktop/theme/colors.toml");
    for line in std::fs::read_to_string(path).unwrap_or_default().lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if gdk::RGBA::parse(value).is_err() {
            continue;
        }
        match key.trim() {
            "background" => theme.background = value.into(),
            "foreground" => theme.foreground = value.into(),
            "accent" => theme.accent = value.into(),
            "color1" => theme.danger = value.into(),
            _ => {}
        }
    }
    theme
}

/// The pointer in the compositor's layout, which GTK cannot tell before it owns a surface.
fn cursor() -> Option<(f64, f64)> {
    let mut stream = UnixStream::connect(ipc::socket_dir().ok()?.join(".socket.sock")).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .ok()?;
    stream.write_all(b"j/cursorpos").ok()?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).ok()?;
    let position: serde_json::Value = serde_json::from_str(&reply).ok()?;
    Some((position["x"].as_f64()?, position["y"].as_f64()?))
}

struct App {
    main: glib::MainLoop,
    display: gdk::Display,
    css: gtk::CssProvider,
    wait: bool,
    session: RefCell<Option<Rc<Session>>>,
    /// Actions whose answers are still on their way.
    requests: Cell<usize>,
}
impl App {
    /// Go to an address, or open and close the ring if there is none.
    fn show(self: &Rc<Self>, address: &str) {
        let session = self.session.borrow().clone();
        let result = match session {
            None => self.open(address),
            Some(_) if address.is_empty() => {
                self.close();
                Ok(())
            }
            Some(session) => session.go(address),
        };
        if let Err(error) = result {
            report(&error);
        }
    }

    fn close(&self) {
        let Some(session) = self.session.take() else {
            return;
        };
        if let Some(source) = session.updates.take() {
            source.remove();
        }
        if let Some((monitor, handler)) = session.monitor.take() {
            monitor.disconnect(handler);
        }
        session.window.destroy();
        self.finish();
    }
    fn finish(&self) {
        if !self.wait && self.requests.get() == 0 && self.session.borrow().is_none() {
            self.main.quit();
        }
    }

    fn open(self: &Rc<Self>, address: &str) -> Result<()> {
        let config = Rc::new(config::load()?);
        let theme = themed(config.theme.clone());
        let (response, updates) = core::connect(&Request::Subscribe)?;
        let mut ring = Ring::new(response.snapshot, config.clone());
        if !address.is_empty() {
            ring.go(address)?;
        }
        let pointer = cursor();
        let monitors = self.display.monitors();
        let mut monitors = monitors.iter::<gdk::Monitor>().flatten();
        let first = monitors.next().context("no display is connected")?;
        let under = |m: &gdk::Monitor| {
            let area = m.geometry();
            pointer.is_some_and(|(x, y)| area.contains_point(x as i32, y as i32))
        };
        let monitor = if under(&first) {
            first
        } else {
            monitors.find(under).unwrap_or(first)
        };
        let screen = monitor.geometry();
        let (width, height) = (f64::from(screen.width()), f64::from(screen.height()));
        let pointer = pointer
            .filter(|_| under(&monitor))
            .map_or((width / 2.0, height / 2.0), |(x, y)| {
                (x - f64::from(screen.x()), y - f64::from(screen.y()))
            });
        let (x, y, radius) = geometry::center(width, height, theme.radius, pointer);
        let center = (x.round(), y.round());

        self.css.load_from_string(&styles(&theme));
        let window = gtk::Window::new();
        window.add_css_class("desktop-ring");
        window.init_layer_shell();
        window.set_namespace(Some("desktop-ring"));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        window.set_monitor(Some(&monitor));
        // Only the ring's own square is redrawn, not the whole screen behind it.
        let half = (radius * (1.0 + geometry::MARGIN / 214.0)).ceil();
        let (left, top) = ((center.0 - half).max(0.0), (center.1 - half).max(0.0));
        let area = gtk::DrawingArea::new();
        area.set_content_width(((center.0 + half).min(width) - left) as i32);
        area.set_content_height(((center.1 + half).min(height) - top) as i32);
        area.set_halign(gtk::Align::Start);
        area.set_valign(gtk::Align::Start);
        area.set_margin_start(left as i32);
        area.set_margin_top(top as i32);
        area.set_focusable(true);
        window.set_child(Some(&area));

        let session = Rc::new(Session {
            app: self.clone(),
            scene: RefCell::new(Scene::new(theme.clone(), radius, &ring)),
            ring: RefCell::new(ring),
            window,
            area,
            config,
            theme,
            center,
            radius,
            opened: Instant::now(),
            clicked: Cell::new(None),
            down: Cell::new(None),
            pointer: Cell::new(None),
            resting: Cell::new(None),
            awake: Cell::new(false),
            held: Cell::new(true),

            ticking: Cell::new(false),
            toast: Cell::new(0),
            reading: Cell::new(0),
            updates: Cell::new(None),
            monitor: Cell::new(None),
        });
        let origin = (center.0 - left, center.1 - top);
        session.area.set_draw_func(glib::clone!(
            #[weak]
            session,
            move |_, cr, _, _| {
                cr.translate(origin.0, origin.1);
                session.scene.borrow().paint(cr, &session.ring.borrow());
            }
        ));
        session.listen(updates)?;
        session.connect_input();
        let handler = monitor.connect_invalidate(glib::clone!(
            #[strong(rename_to = app)]
            self,
            move |_| app.close()
        ));
        session.monitor.set(Some((monitor, handler)));
        session.window.connect_close_request(glib::clone!(
            #[strong(rename_to = app)]
            self,
            move |_| {
                app.close();
                glib::Propagation::Stop
            }
        ));
        session.window.present();
        session.area.grab_focus();
        session.refresh();
        self.session.replace(Some(session.clone()));
        if !address.is_empty() {
            session.arrive();
        }
        Ok(())
    }

    /// Run an action without blocking input or animation.
    fn request(self: &Rc<Self>, action: Action, done: impl FnOnce(Result<()>) + 'static) {
        self.requests.set(self.requests.get() + 1);
        let app = self.clone();
        glib::spawn_future_local(async move {
            let request = Request::Act { action };
            let result = gio::spawn_blocking(move || core::request(&request).map(drop))
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("the request was interrupted")));
            app.requests.set(app.requests.get() - 1);
            done(result);
            app.finish();
        });
    }
}

/// Failures without a visible ring go to the desktop's notifications.
fn report(error: &anyhow::Error) {
    eprintln!("desktop-ring: {error:#}");
    let message = format!("{error:#}");
    let command = ["notify-send", "--app-name=Desktop Ring", "Desktop Ring"];
    let arguments: Vec<&std::ffi::OsStr> = command
        .into_iter()
        .chain([message.as_str()])
        .map(AsRef::as_ref)
        .collect();
    if let Err(error) = gio::Subprocess::newv(&arguments, gio::SubprocessFlags::NONE) {
        eprintln!("notify-send: {error}");
    }
}

fn near((x, y): (f64, f64), (to_x, to_y): (f64, f64)) -> bool {
    (to_x - x).hypot(to_y - y) < NUDGE
}

/// Keys that keep working while they are held. All others act once per press, so that
/// holding Enter or a digit cannot walk into a menu and confirm what it finds there.
fn repeats(key: gdk::Key) -> bool {
    use gdk::Key;
    let steers = matches!(
        key,
        Key::Tab
            | Key::ISO_Left_Tab
            | Key::Up
            | Key::KP_Up
            | Key::Down
            | Key::KP_Down
            | Key::Left
            | Key::KP_Left
            | Key::Right
            | Key::KP_Right
    );
    steers
        || matches!(
            key.to_lower().to_unicode(),
            Some('h' | 'j' | 'k' | 'l' | '+' | '=' | '-')
        )
}

/// One visit to the ring, from its key press until it closes.
struct Session {
    app: Rc<App>,
    ring: RefCell<Ring>,
    scene: RefCell<Scene>,
    window: gtk::Window,
    area: gtk::DrawingArea,
    config: Rc<Config>,
    theme: Theme,
    center: (f64, f64),
    radius: f64,
    opened: Instant,
    /// The last click, to recognize the second half of a double click.
    clicked: Cell<Option<(Instant, (f64, f64))>>,
    /// The key that is down, to tell its repeats from new presses.
    down: Cell<Option<u32>>,
    /// The pointer relative to the ring's center.
    pointer: Cell<Option<(f64, f64)>>,
    /// Where the pointer was when the menu changed. Hovering starts once it leaves.
    resting: Cell<Option<(f64, f64)>>,
    awake: Cell<bool>,
    /// Super has been down since the key press that opened the ring.
    held: Cell<bool>,

    ticking: Cell<bool>,
    /// Count the messages and the changed volumes, so that only the latest one times out.
    toast: Cell<u32>,
    reading: Cell<u32>,
    updates: Cell<Option<glib::SourceId>>,
    monitor: Cell<Option<(gdk::Monitor, glib::SignalHandlerId)>>,
}
impl Session {
    fn listen(self: &Rc<Self>, mut stream: UnixStream) -> Result<()> {
        stream.set_nonblocking(true)?;
        let weak = Rc::downgrade(self);
        let mut buffer = vec![];
        let source = glib::source::unix_fd_add_local(
            stream.as_raw_fd(),
            glib::IOCondition::IN | glib::IOCondition::HUP | glib::IOCondition::ERR,
            move |_, _| {
                let Some(session) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let mut bytes = [0; 16384];
                loop {
                    match stream.read(&mut bytes) {
                        Ok(n) if n > 0 => buffer.extend_from_slice(&bytes[..n]),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        // The service stopped, so the ring no longer controls anything.
                        _ => {
                            session.updates.set(None);
                            session.app.close();
                            return glib::ControlFlow::Break;
                        }
                    }
                }
                while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                    let line: Vec<_> = buffer.drain(..=end).collect();
                    if let Ok(response) = serde_json::from_slice::<Response>(&line) {
                        session.update(response);
                    }
                }
                glib::ControlFlow::Continue
            },
        );
        self.updates.set(Some(source));
        Ok(())
    }
    fn update(self: &Rc<Self>, response: Response) {
        let known = self.ring.borrow().snapshot().message.clone();
        let news = response
            .snapshot
            .message
            .clone()
            .filter(|m| Some(m) != known.as_ref());
        self.ring.borrow_mut().update(response.snapshot);
        if let Some(message) = news {
            self.say(&message);
        }
        self.refresh();
    }

    fn connect_input(self: &Rc<Self>) {
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |controller, x, y| session.motion(x, y, controller.current_event_state())
        ));
        motion.connect_leave(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.leave()
        ));
        self.window.add_controller(motion);

        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.connect_released(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |click, _, x, y| session.click(click.current_button(), x, y)
        ));
        self.window.add_controller(click);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(glib::clone!(
            #[weak(rename_to = session)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |controller, _, y| {
                if !session.area.is_mapped() {
                    return glib::Propagation::Proceed;
                }
                let step = match controller.unit() {
                    gdk::ScrollUnit::Surface => PIXEL,
                    _ => NOTCH,
                };
                session.adjust(-y * step);
                glib::Propagation::Stop
            }
        ));
        self.window.add_controller(scroll);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = session)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, code, state| session.key(key, code, state)
        ));
        keys.connect_key_released(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_, key, code, _| {
                if session.down.get() == Some(code) {
                    session.down.set(None);
                }
                if matches!(key, gdk::Key::Super_L | gdk::Key::Super_R) {
                    session.let_go();
                }
            }
        ));
        self.window.add_controller(keys);
    }

    fn unit(&self) -> f64 {
        self.radius / 214.0
    }
    fn in_hub(&self) -> bool {
        self.pointer
            .get()
            .is_some_and(|(x, y)| x.hypot(y) < self.radius * geometry::HUB)
    }
    fn sector(&self, (x, y): (f64, f64)) -> Option<usize> {
        // A flick may overshoot, so its direction is enough.
        let outer = if self.held.get() {
            f64::INFINITY
        } else {
            self.radius + REACH * self.unit()
        };
        let count = self.ring.borrow().current().entries.len();
        geometry::sector_at(x, y, self.radius * geometry::HUB, outer, count)
    }
    /// Ignore the pointer until it moves on purpose.
    fn rest(&self) {
        self.awake.set(false);
        self.resting.set(self.pointer.get());
    }

    fn motion(self: &Rc<Self>, x: f64, y: f64, state: gdk::ModifierType) {
        if !self.area.is_mapped() {
            return;
        }
        let position = (x - self.center.0, y - self.center.1);
        self.pointer.set(Some(position));
        if !self.awake.get() {
            if self.resting.get().is_none() {
                self.resting.set(Some(position));
            }
            if self.resting.get().is_some_and(|rest| near(rest, position)) {
                return;
            }
            self.awake.set(true);
        }
        if !state.contains(gdk::ModifierType::SUPER_MASK) {
            self.held.set(false);
        }
        let sector = self.sector(position);
        if self.ring.borrow_mut().select(sector) || !self.ring.borrow().at_root() {
            self.refresh();
        }
    }
    fn leave(self: &Rc<Self>) {
        self.pointer.set(None);
        if self.awake.get() {
            self.ring.borrow_mut().select(None);
            self.refresh();
        }
    }

    fn click(self: &Rc<Self>, button: u32, x: f64, y: f64) {
        if !self.area.is_mapped() {
            return;
        }
        // Whoever clicks is not flicking, so letting go of Super must not choose again.
        self.held.set(false);
        match button {
            1 => {}
            2 => return self.mute(),
            3 => return self.back(),
            _ => return,
        }
        let position = (x - self.center.0, y - self.center.1);
        self.pointer.set(Some(position));
        let last = self.clicked.replace(Some((Instant::now(), position)));
        if last.is_some_and(|(at, place)| at.elapsed() < DOUBLE_CLICK && near(place, position)) {
            return;
        }
        if let Some(sector) = self.sector(position) {
            self.ring.borrow_mut().select(Some(sector));
            self.choose(false);
        } else if self.in_hub() {
            self.back();
        } else {
            self.app.close();
        }
    }

    /// Super was released: a flick into a sector chooses it, a tap leaves the ring open.
    fn let_go(self: &Rc<Self>) {
        if self.held.replace(false) && self.awake.get() && self.opened.elapsed() >= TAP {
            self.choose(false);
        }
    }

    fn key(
        self: &Rc<Self>,
        key: gdk::Key,
        code: u32,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        use gdk::{Key, ModifierType};
        let repeated = self.down.replace(Some(code)) == Some(code);
        if self.area.is_mapped() && self.write(key, state, repeated) {
            return glib::Propagation::Stop;
        }
        if repeated && !repeats(key) {
            return glib::Propagation::Stop;
        }
        if !self.area.is_mapped() {
            if key != Key::Escape {
                return glib::Propagation::Proceed;
            }
            // Escape leaves the display editor the same way as any other level.
            self.leave_editor();
            return glib::Propagation::Stop;
        }
        if matches!(key, Key::Super_L | Key::Super_R) {
            // Pressed anew, so it no longer belongs to the key press that opened the ring.
            self.held.set(false);
        }
        let shortcut =
            ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SUPER_MASK;
        if state.intersects(shortcut) && key != Key::Escape {
            return glib::Propagation::Proceed;
        }
        match key {
            Key::Escape | Key::BackSpace => self.back(),
            Key::Return | Key::KP_Enter | Key::space => self.choose(true),
            Key::Tab => self.cycle(1),
            Key::ISO_Left_Tab => self.cycle(-1),
            Key::Up | Key::KP_Up => self.steer(-FRAC_PI_2),
            Key::Down | Key::KP_Down => self.steer(FRAC_PI_2),
            Key::Left | Key::KP_Left => self.steer(PI),
            Key::Right | Key::KP_Right => self.steer(0.0),
            _ => match key.to_lower().to_unicode() {
                Some('k') => self.steer(-FRAC_PI_2),
                Some('j') => self.steer(FRAC_PI_2),
                Some('h') => self.steer(PI),
                Some('l') => self.steer(0.0),
                Some('m') => self.mute(),
                Some('+' | '=') => self.adjust(NOTCH),
                Some('-') => self.adjust(-NOTCH),
                Some('/') => self.find(Scope::Everything),
                Some(',') if self.ring.borrow().offers_packages() => self.find(Scope::Packages),
                Some(digit @ '1'..='8') => {
                    let index = digit as usize - '1' as usize;
                    if index < self.ring.borrow().current().entries.len() {
                        self.ring.borrow_mut().select(Some(index));
                        self.choose(true);
                    }
                }
                _ => return glib::Propagation::Proceed,
            },
        }
        glib::Propagation::Stop
    }
    /// Take a key for the search that is open. Returns false for keys that mean the same
    /// as anywhere else in the ring, such as Enter, Tab, the arrows and Escape.
    fn write(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType, repeated: bool) -> bool {
        use gdk::{Key, ModifierType};
        let Some(empty) = self
            .ring
            .borrow()
            .query()
            .map(|(_, query)| query.is_empty())
        else {
            return false;
        };
        let letter = key.to_unicode().filter(|c| !c.is_control());
        let control = state.contains(ModifierType::CONTROL_MASK);
        let word = |query: &mut String| {
            let start = query.trim_end().rfind(char::is_whitespace);
            query.truncate(start.map_or(0, |space| space + 1));
        };
        let edit = |change: &dyn Fn(&mut String)| self.ring.borrow_mut().edit(|q| change(q));
        match (key, letter.map(|c| c.to_ascii_lowercase())) {
            (Key::BackSpace, _) if empty => {
                // Holding it to clear the search must not go on to close the ring.
                if !repeated {
                    self.back();
                }
                return true;
            }
            (Key::BackSpace, _) if control => edit(&word),
            (Key::BackSpace, _) => edit(&|query| {
                query.truncate(query.floor_char_boundary(query.len().saturating_sub(1)))
            }),
            (_, Some('w')) if control => edit(&word),
            (_, Some('u')) if control => edit(&|query| query.clear()),
            (_, Some('j' | 'n')) if control => {
                self.cycle(1);
                return true;
            }
            (_, Some('k' | 'p')) if control => {
                self.cycle(-1);
                return true;
            }
            _ if state.intersects(
                ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SUPER_MASK,
            ) =>
            {
                return false;
            }
            _ => match letter {
                Some(letter) => edit(&|query| query.push(letter)),
                None => return false,
            },
        }
        self.rest();
        self.refresh();
        true
    }
    fn find(self: &Rc<Self>, scope: Scope) {
        let result = self.ring.borrow_mut().find(scope);
        if let Err(error) = result {
            self.say(&format!("{error:#}"));
        }
        self.rest();
        self.refresh();
    }

    /// Go to an address, or close the ring if it is already there.
    fn go(self: &Rc<Self>, address: &str) -> Result<()> {
        if !self.area.is_mapped() {
            self.leave_editor();
        }
        if self.ring.borrow_mut().go(address)? {
            self.arrive();
        } else {
            self.app.close();
        }
        Ok(())
    }
    /// Settle in at an address.
    fn arrive(self: &Rc<Self>) {
        self.rest();
        let selected = self.ring.borrow().selected().map(|e| e.choice.clone());
        match selected {
            Some(Choice::Arrange) => self.choose(true),
            Some(_) => {}
            None => self.ring.borrow_mut().focus(),
        }
        self.refresh();
    }
    fn leave_editor(self: &Rc<Self>) {
        self.window.set_child(Some(&self.area));
        self.area.grab_focus();
        self.rest();
        self.refresh();
    }

    fn steer(self: &Rc<Self>, direction: f64) {
        let next = {
            let ring = self.ring.borrow();
            geometry::toward(ring.index(), ring.current().entries.len(), direction)
        };
        self.point(next);
    }
    fn cycle(self: &Rc<Self>, step: isize) {
        let next = {
            let ring = self.ring.borrow();
            let count = ring.current().entries.len() as isize;
            let from = ring
                .index()
                .map_or(if step > 0 { -1 } else { 0 }, |i| i as isize);
            (count > 0).then(|| (from + step).rem_euclid(count) as usize)
        };
        self.point(next);
    }
    /// Select with the keyboard, which the resting pointer must not undo.
    fn point(self: &Rc<Self>, index: Option<usize>) {
        self.rest();
        self.ring.borrow_mut().select(index);
        self.refresh();
    }

    fn back(self: &Rc<Self>) {
        if !self.ring.borrow_mut().back() {
            self.app.close();
            return;
        }
        self.rest();
        self.refresh();
    }

    fn choose(self: &Rc<Self>, keyboard: bool) {
        let outcome = self.ring.borrow_mut().choose();
        match outcome {
            Outcome::Stay => {}
            Outcome::Entered => {
                self.rest();
                if keyboard {
                    self.ring.borrow_mut().focus();
                }
            }
            Outcome::Launch(launch) => self.launch(&launch),
            Outcome::Arrange => {
                let displays = self.ring.borrow().snapshot().displays.clone();
                if let Err(error) = arrange::open(&self.window, &self.area, &displays, &self.theme)
                {
                    self.say(&error.to_string());
                }
            }
            Outcome::Run { action, close } => {
                self.run(action);
                if close {
                    // The desktop itself shows the result, so do not wait for it.
                    self.app.close();
                }
            }
        }
        self.refresh();
    }
    /// Start a program, which then has the screen to itself.
    fn launch(self: &Rc<Self>, launch: &Launch) {
        match launch.start(&self.config) {
            Ok(()) => self.app.close(),
            Err(error) => self.say(&format!("{error:#}")),
        }
    }
    fn mute(self: &Rc<Self>) {
        let action = self.ring.borrow_mut().mute();
        if let Some(action) = action {
            self.run(action);
            self.refresh();
        }
    }
    fn run(self: &Rc<Self>, action: Action) {
        let session = self.clone();
        self.app.request(action, move |result| {
            session.ring.borrow_mut().running = None;
            if let Err(error) = result {
                session.ring.borrow_mut().failed();
                session.fail(&error);
            }
            session.refresh();
        });
    }

    fn adjust(self: &Rc<Self>, percent: f64) {
        let Some(channel) = self.ring.borrow().channel() else {
            return;
        };
        let action = self.ring.borrow_mut().adjust(channel, percent);
        if let Some(action) = action {
            self.send_level(channel, action);
        }
        self.refresh();
    }
    /// Send the newest level once the previous one has arrived, even after closing.
    fn send_level(self: &Rc<Self>, channel: Channel, action: Action) {
        let session = self.clone();
        self.app.request(action, move |result| {
            let next = session.ring.borrow_mut().adjusted(channel, result.is_ok());
            if let Some(action) = next {
                session.send_level(channel, action);
            }
            if let Err(error) = result {
                session.fail(&error);
            }
            session.refresh();
        });
    }

    fn fail(self: &Rc<Self>, error: &anyhow::Error) {
        if self.window.is_visible() {
            self.say(&error.to_string());
        } else {
            report(error);
        }
    }
    fn say(self: &Rc<Self>, message: &str) {
        self.scene.borrow_mut().say(Some(message));
        let turn = self.toast.get().wrapping_add(1);
        self.toast.set(turn);
        glib::timeout_add_local_once(
            TOAST,
            glib::clone!(
                #[weak(rename_to = session)]
                self,
                move || {
                    if session.toast.get() == turn {
                        session.scene.borrow_mut().say(None);
                        session.area.queue_draw();
                    }
                }
            ),
        );
    }

    /// Show the current state and glide there.
    fn refresh(self: &Rc<Self>) {
        let back = self.awake.get() && self.in_hub() && !self.ring.borrow().at_root();
        let mut scene = self.scene.borrow_mut();
        if scene.sync(&self.ring.borrow(), back) {
            let turn = self.reading.get().wrapping_add(1);
            self.reading.set(turn);
            glib::timeout_add_local_once(
                READING,
                glib::clone!(
                    #[weak(rename_to = session)]
                    self,
                    move || {
                        if session.reading.get() == turn {
                            session.scene.borrow_mut().read();
                            session.animate();
                        }
                    }
                ),
            );
        }
        drop(scene);
        self.animate();
    }
    fn animate(self: &Rc<Self>) {
        self.area.queue_draw();
        if self.ticking.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.area.add_tick_callback(move |area, clock| {
            let Some(session) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            area.queue_draw();
            if session.scene.borrow_mut().advance(clock.frame_time()) {
                return glib::ControlFlow::Continue;
            }
            session.ticking.set(false);
            glib::ControlFlow::Break
        });
    }
}
