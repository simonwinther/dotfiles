pub mod config;
mod displays;
pub mod find;
pub mod launch;
pub mod menu;
use crate::{
    audio::{self, AudioAction, AudioState},
    bluetooth::{self, BluetoothAction, BluetoothState},
    monitors::{self, DisplayState, Position, arrange::Arrangement},
    nix::{self, NixState, Running},
    power::{self, PowerAction, PowerState, Profile},
    profiles::Preferences,
    vitals::{Sampler, Vitals},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot, watch},
};

/// What a device is to the person using it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Speaker,
    Headphones,
    Headset,
    Microphone,
    Display,
    Usb,
    Phone,
    Keyboard,
    Mouse,
    Gamepad,
    #[default]
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Layout { position: Position },
    Arrange { tiles: Arrangement },
    ResetLayout,
    Cycle,
    Audio { action: AudioAction },
    Bluetooth { action: BluetoothAction },
    Power { action: PowerAction },
    Profile { profile: Profile },
    Suspend,
    Rescan,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub displays: DisplayState,
    pub audio: AudioState,
    pub bluetooth: BluetoothState,
    #[serde(default)]
    pub power: PowerState,
    #[serde(default)]
    pub nix: NixState,
    #[serde(default)]
    pub vitals: Vitals,
    pub busy: Option<String>,
    pub message: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Status,
    Subscribe,
    Act { action: Action },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    pub error: Option<String>,
    pub snapshot: Snapshot,
}
pub enum Event {
    Displays,
    Bluetooth,
    Resume,
    Command(Action, oneshot::Sender<Result<()>>),
    BluetoothDone(Result<(), String>),
    PowerDone(PowerAction, Result<()>),
    /// Someone started watching, so what nobody announces has to be read anew.
    Opened,
    /// Someone is still watching.
    Pulse,
    Sampled(Sampler, Vitals, Option<Running>),
    Nix(NixState),
    Profiles(Option<Profile>, Vec<Profile>),
}
fn runtime(name: &str) -> Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR missing")?;
    Ok(PathBuf::from(base).join("desktop-ring").join(name))
}
pub fn socket_path() -> Result<PathBuf> {
    runtime("control.sock")
}
/// Connecting toggles the menu of the UI process that owns this socket.
pub fn menu_socket_path() -> Result<PathBuf> {
    runtime("menu.sock")
}
/// Send one request and leave the connection open for a subscription's updates.
pub fn connect(request: &Request) -> Result<(Response, std::os::unix::net::UnixStream)> {
    use std::io::{BufRead, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(socket_path()?)
        .context("desktop-ring.service is not running")?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(12)))?;
    let mut line = serde_json::to_vec(request)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    line.clear();
    std::io::BufReader::new(&stream)
        .read_until(b'\n', &mut line)
        .context("desktop-ring did not answer")?;
    Ok((serde_json::from_slice(&line)?, stream))
}
/// Perform an action, reporting its failure as an error.
pub fn request(request: &Request) -> Result<Snapshot> {
    let (response, _) = connect(request)?;
    ensure!(response.ok, "{}", response.error.unwrap_or_default());
    Ok(response.snapshot)
}
/// The present state, for someone who asks only once. What nobody announces is
/// otherwise kept current only while the ring is open. This stays off the event loop,
/// so that frequent questions cannot hold up the backends.
async fn refreshed(mut snapshot: Snapshot, config: Arc<config::Config>) -> Result<Snapshot> {
    if config.power {
        let power = &mut snapshot.power;
        (power.profile, power.profiles) = power::profiles().await;
    }
    let read = tokio::task::spawn_blocking(move || {
        snapshot.vitals = Sampler::default().sample();
        if config.nix.enable {
            snapshot.nix = nix::discover(&config.nix);
        }
        snapshot
    });
    Ok(read.await?)
}
async fn serve(
    stream: UnixStream,
    mut state: watch::Receiver<Snapshot>,
    tx: mpsc::Sender<Event>,
    config: Arc<config::Config>,
) -> Result<()> {
    let (mut read, mut write) = stream.into_split();
    let mut line = String::new();
    let n = BufReader::new((&mut read).take(65536))
        .read_line(&mut line)
        .await?;
    ensure!(n > 0 && n < 65536, "invalid request size");
    let req: Request = serde_json::from_str(&line)?;
    let subscription = matches!(req, Request::Subscribe);
    let status = matches!(req, Request::Status);
    let error = if let Request::Act { action } = req {
        let (reply, rx) = oneshot::channel();
        tx.send(Event::Command(action, reply)).await?;
        rx.await?.err().map(|e| e.to_string())
    } else {
        None
    };
    // The processor's use takes two samples, so the second one follows soon.
    let mut pulse = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_millis(400),
        nix::PULSE,
    );
    if subscription {
        tx.send(Event::Opened).await?;
    }
    loop {
        let mut snapshot = state.borrow_and_update().clone();
        if status {
            snapshot = refreshed(snapshot, config.clone()).await?;
        }
        let response = Response {
            ok: error.is_none(),
            error: error.clone(),
            snapshot,
        };
        let mut data = serde_json::to_vec(&response)?;
        data.push(b'\n');
        write.write_all(&data).await?;
        if !subscription {
            return Ok(());
        }
        loop {
            tokio::select! {
                changed = state.changed() => {
                    changed?;
                    break;
                }
                _ = pulse.tick() => tx.send(Event::Pulse).await?,
                // Subscribers never send more, so this is them hanging up.
                _ = read.read_u8() => return Ok(()),
            }
        }
    }
}
struct Manager {
    config: config::Config,
    state: Snapshot,
    preferences: Preferences,
    preferences_error: Option<String>,
    rejected: Option<String>,
    /// A system action waits for its command, and maybe for the user's authorization.
    powering: bool,
    /// Away while a sample is being taken.
    sampler: Option<Sampler>,
    /// NixOS is being inspected.
    inspecting: bool,
    tx: mpsc::Sender<Event>,
    bt: Option<zbus::Connection>,
    // The value records subscription health; each version invalidates the cache.
    audio_changes: watch::Receiver<bool>,
    audio_client: Option<audio::Client>,
}
impl Manager {
    /// Read the machine's vitals off the event loop, because sensors may be slow.
    fn sample(&mut self) {
        let Some(mut sampler) = self.sampler.take() else {
            return;
        };
        let (tx, nixos) = (self.tx.clone(), self.config.nix.enable);
        tokio::task::spawn_blocking(move || {
            let vitals = sampler.sample();
            let running = nixos.then(nix::rebuilding).flatten();
            let _ = tx.blocking_send(Event::Sampled(sampler, vitals, running));
        });
    }
    fn inspect(&mut self) {
        if !self.config.nix.enable || std::mem::replace(&mut self.inspecting, true) {
            return;
        }
        let (tx, config) = (self.tx.clone(), self.config.nix.clone());
        tokio::task::spawn_blocking(move || {
            let _ = tx.blocking_send(Event::Nix(nix::discover(&config)));
        });
    }
    fn opened(&mut self) {
        self.sample();
        self.inspect();
        if self.config.power {
            let tx = self.tx.clone();
            tokio::spawn(async move {
                let (active, supported) = power::profiles().await;
                let _ = tx.send(Event::Profiles(active, supported)).await;
            });
        }
    }
    async fn audio(&mut self) {
        audio::settle(&mut self.audio_changes).await;
        self.discover_audio().await;
    }
    fn audio_outdated(&self) -> bool {
        self.audio_changes.has_changed().unwrap_or(true)
            || !*self.audio_changes.borrow()
            || self.state.audio.error.is_some()
    }
    /// Volume drags send many levels. Trust each acknowledged one immediately and
    /// leave the full readback to the subscription, once the changes settle.
    async fn set_level(&mut self, input: bool, percent: u32) -> Result<()> {
        if !*self.audio_changes.borrow() || self.state.audio.error.is_some() {
            self.audio().await;
        }
        self.audio_client
            .as_ref()
            .context("audio module disabled")?
            .act(
                &AudioAction::Level { input, percent },
                &self.state.audio,
                false,
            )
            .await?;
        let audio = &mut self.state.audio;
        let devices = if input {
            &mut audio.inputs
        } else {
            &mut audio.outputs
        };
        if let Some(device) = devices.iter_mut().find(|d| d.active) {
            device.volume = percent.min(100);
            device.muted = false;
        }
        Ok(())
    }
    async fn discover_audio(&mut self) {
        let Some(client) = &self.audio_client else {
            return;
        };
        match client.discover().await {
            Ok(a) => self.state.audio = a,
            Err(e) => {
                self.state.audio = AudioState {
                    error: Some(e.to_string()),
                    ..Default::default()
                };
            }
        }
    }
    async fn bluetooth(&mut self) {
        if self.bt.as_ref().is_some_and(|c| c.is_closed()) {
            self.bt = None;
        }
        if self.bt.is_none() {
            self.bt = zbus::Connection::system().await.ok();
        }
        match &self.bt {
            Some(conn) => match bluetooth::discover(conn).await {
                Ok(b) => self.state.bluetooth = b,
                Err(e) => {
                    self.state.bluetooth = BluetoothState {
                        error: Some(e.to_string()),
                        ..Default::default()
                    };
                }
            },
            None => {
                self.state.bluetooth = BluetoothState {
                    error: Some("System D-Bus unavailable".into()),
                    ..Default::default()
                };
            }
        }
    }
    async fn action(&mut self, action: Action) -> Result<()> {
        self.state.message = None;
        match action {
            Action::Layout { .. }
            | Action::Cycle
            | Action::Arrange { .. }
            | Action::ResetLayout => {
                self.change_layout(action).await?;
            }
            Action::Audio {
                action: AudioAction::Level { input, percent },
            } => self.set_level(input, percent).await?,
            Action::Audio { action } => {
                ensure!(self.config.audio, "audio module disabled");
                // The subscription invalidates the cache even while another
                // operation blocks this loop; clean snapshots need no preflight.
                if self.audio_outdated() {
                    self.audio().await;
                }
                let result = self
                    .audio_client
                    .as_ref()
                    .context("audio module disabled")?
                    .act(&action, &self.state.audio, self.config.move_streams)
                    .await;
                // Refresh on failure too: a device may have disappeared, or a
                // command may have partially succeeded before returning an error.
                self.audio().await;
                result?;
            }
            Action::Bluetooth { action } => {
                ensure!(self.config.bluetooth, "Bluetooth module disabled");
                ensure!(
                    self.state.busy.is_none(),
                    "a Bluetooth operation is already in progress"
                );
                let conn = self.bt.clone().context("Bluetooth D-Bus unavailable")?;
                let state = self.state.bluetooth.clone();
                let tx = self.tx.clone();
                self.state.busy = Some(action.path().into());
                tokio::spawn(async move {
                    let result = bluetooth::act(&conn, &action, &state)
                        .await
                        .map_err(|e| bluetooth::explain(&e, &action, &state));
                    let _ = tx.send(Event::BluetoothDone(result)).await;
                });
            }
            Action::Rescan => {
                let new = config::load()?;
                ensure!(
                    (new.monitors, new.audio, new.bluetooth)
                        == (
                            self.config.monitors,
                            self.config.audio,
                            self.config.bluetooth
                        ),
                    "module changes require restarting desktop-ring.service"
                );
                self.config = new;
                self.rejected = None;
                if self.config.monitors {
                    self.displays().await?;
                }
                if self.config.audio {
                    self.audio().await;
                }
                if self.config.bluetooth {
                    self.bluetooth().await;
                }
                self.state.power = if self.config.power {
                    power::discover().await
                } else {
                    PowerState::default()
                };
            }
            Action::Profile { profile } => {
                ensure!(self.config.power, "system controls disabled");
                power::set_profile(profile).await?;
                self.state.power.profile = Some(profile);
            }
            Action::Suspend => self.power(PowerAction::Sleep).await?,
            Action::Power { action } => self.power(action).await?,
        }
        Ok(())
    }
    async fn power(&mut self, action: PowerAction) -> Result<()> {
        ensure!(self.config.power, "system controls disabled");
        ensure!(!self.powering, "a system action is already in progress");
        if action == PowerAction::Sleep {
            power::prepare().await?;
        }
        let tx = self.tx.clone();
        self.powering = true;
        // A device that is still connecting keeps its progress and never delays a lock.
        self.state.busy.get_or_insert_with(|| action.label().into());
        tokio::spawn(async move {
            let result = power::run(action).await;
            let _ = tx.send(Event::PowerDone(action, result)).await;
        });
        Ok(())
    }
}
pub async fn daemon(config: config::Config) -> Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    // Register before exposing the socket or starting backend workers.
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let path = socket_path()?;
    let parent = path.parent().unwrap();
    std::fs::create_dir_all(parent)?;
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    if path.exists() {
        ensure!(
            UnixStream::connect(&path).await.is_err(),
            "desktop-ring is already running"
        );
        std::fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let (tx, mut rx) = mpsc::channel(64);
    let (audio_tx, mut audio_changes) = watch::channel(false);
    audio_changes.mark_changed();
    let audio_client = if config.audio {
        Some(audio::Client::new(audio_tx)?)
    } else {
        None
    };
    let (updates, state) = watch::channel(Snapshot::default());
    let preferences = Preferences::load();
    let preferences_error = preferences
        .as_ref()
        .err()
        .map(|e| format!("Preferences: {e}"));
    if let Some(e) = &preferences_error {
        eprintln!("{e}");
    }
    let mut manager = Manager {
        config: config.clone(),
        state: Snapshot::default(),
        preferences: preferences.unwrap_or_default(),
        preferences_error,
        rejected: None,
        powering: false,
        sampler: Some(Sampler::default()),
        inspecting: false,
        tx: tx.clone(),
        bt: None,
        audio_changes,
        audio_client,
    };
    if config.power {
        manager.state.power = power::discover().await;
        updates.send_replace(manager.state.clone());
    }
    // So that the first ring already opens with everything in place.
    manager.sample();
    manager.inspect();
    let mut wallpaper = monitors::wallpaper::Refresh::default();
    if config.monitors {
        tokio::spawn(monitors::ipc::watch(tx.clone()));
    }
    if config.monitors || config.power {
        tokio::spawn(bluetooth::resume_watch(tx.clone()));
    }
    let bluetooth_pending = Arc::new(AtomicBool::new(false));
    if config.bluetooth {
        tokio::spawn(bluetooth::watch_signals(
            tx.clone(),
            Some(bluetooth_pending.clone()),
        ));
    }
    let accept_tx = tx.clone();
    let accept_config = Arc::new(config.clone());
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let tx = accept_tx.clone();
                    let state = state.clone();
                    let config = accept_config.clone();
                    tokio::spawn(async move {
                        if let Err(e) = serve(stream, state, tx, config).await {
                            eprintln!("client: {e}");
                        }
                    });
                }
                Err(e) => {
                    eprintln!("control socket: {e}");
                    return;
                }
            }
        }
    });
    let stop = async {
        tokio::select! {
            _ = interrupt.recv() => {},
            _ = terminate.recv() => {},
        }
    };
    tokio::pin!(stop);
    loop {
        // Keep shutdown selectable while a backend operation is awaiting I/O.
        // Dropping the audio client then wakes and joins its native worker.
        {
            let work = async {
                tokio::select! {
                    Ok(())=audio::settled(&mut manager.audio_changes), if config.audio=>{
                        manager.discover_audio().await;
                    },
                    Some(event)=rx.recv()=>{
                        match event {
                            Event::Displays=>{if manager.config.monitors{if let Err(e)=manager.displays().await {manager.state.displays.diagnostic=Some(e.to_string());eprintln!("displays: {e}");}wallpaper.schedule();}},
                            Event::Bluetooth=>{
                                // Keep signals arriving during discovery pending for the next snapshot.
                                bluetooth_pending.store(false, Ordering::Relaxed);
                                if manager.config.bluetooth{manager.bluetooth().await;}
                            },
                            Event::Resume=>{
                                manager.rejected=None;
                                if manager.config.monitors{let _=manager.displays().await;wallpaper.schedule();}
                                if manager.config.audio{manager.audio().await;}
                                if manager.config.bluetooth{manager.bluetooth().await;}
                                if manager.config.power{manager.state.power=power::discover().await;}
                            },
                            Event::Command(action,reply)=>{
                                let result=manager.action(action).await;
                                if let Err(e)=&result{manager.state.message=Some(e.to_string());eprintln!("action: {e}");}
                                updates.send_replace(manager.state.clone());let _=reply.send(result);
                            },
                            Event::Opened=>manager.opened(),
                            Event::Pulse=>manager.sample(),
                            Event::Sampled(sampler,vitals,running)=>{
                                manager.sampler=Some(sampler);
                                manager.state.vitals=vitals;
                                if manager.state.nix.running.is_some()&&running.is_none(){
                                    // It just finished, probably with a new generation.
                                    manager.inspect();
                                }
                                manager.state.nix.running=running;
                            },
                            Event::Nix(state)=>{manager.inspecting=false;manager.state.nix=state;},
                            Event::Profiles(active,supported)=>{
                                manager.state.power.profile=active;
                                manager.state.power.profiles=supported;
                            },
                            Event::BluetoothDone(result)=>{
                                manager.state.busy=None;
                                manager.state.message=result.err();
                                manager.bluetooth().await;if manager.config.audio{manager.audio().await;}
                            },
                            Event::PowerDone(action,result)=>{
                                manager.powering=false;
                                manager.state.busy.take_if(|busy|busy==action.label());
                                manager.state.message=result.err().map(|e|format!("{}: {e}",action.label()));
                                if let Some(message)=manager.state.message.clone(){
                                    eprintln!("{message}");
                                    tokio::spawn(async move {
                                        let _=tokio::process::Command::new("notify-send")
                                            .args(["--app-name=Desktop Ring","--urgency=critical","System control failed",&message])
                                            .kill_on_drop(true).output().await;
                                    });
                                }
                            }
                        }
                    }
                }
            };
            tokio::select! {
                _ = &mut stop => break,
                () = work => {}
            }
        }
        let old = serde_json::to_vec(&*updates.borrow())?;
        let new = serde_json::to_vec(&manager.state)?;
        if old != new {
            updates.send_replace(manager.state.clone());
        }
    }
    std::fs::remove_file(path)?;
    Ok(())
}
