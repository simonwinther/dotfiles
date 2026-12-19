//! Clipboard history and guarded copy/paste shared by desktop frontends.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod helper;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Item {
    pub identifier: String,
    pub text: String,
    pub subtext: String,
    pub preview: String,
    pub preview_type: String,
    pub mimetype: String,
    pub payload_path: String,
    pub state: Vec<String>,
    pub actions: Vec<String>,
}

impl Item {
    pub fn image(&self) -> bool {
        self.preview_type == "file"
            && image_mime(Path::new(&self.preview)).is_some()
            && Path::new(&self.preview).is_file()
    }

    pub fn pinned(&self) -> bool {
        self.state.iter().any(|s| s == "pinned")
    }

    pub fn matches(&self, query: &str, images: bool) -> bool {
        (!images || self.image())
            && (query.is_empty()
                || format!("{} {}", self.text, self.subtext)
                    .to_lowercase()
                    .contains(&query.to_lowercase()))
    }

    pub fn payload(&self) -> Result<Payload> {
        if !self.payload_path.is_empty() {
            let path = Path::new(&self.payload_path);
            ensure!(
                path.is_absolute() && path.is_file(),
                "Saved clipboard payload is unavailable"
            );
            ensure!(
                path.metadata()?.len() <= 256 * 1024 * 1024,
                "Payload exceeds 256 MiB"
            );
            ensure!(
                self.mimetype.starts_with("text/") || self.mimetype.starts_with("image/"),
                "Unsupported clipboard MIME type"
            );
            return Ok(Payload {
                mime: self.mimetype.clone(),
                bytes: std::fs::read(path)?,
            });
        }
        if self.image() {
            let path = Path::new(&self.preview);
            ensure!(
                path.metadata()?.len() <= 64 * 1024 * 1024,
                "Image exceeds 64 MiB"
            );
            Ok(Payload {
                mime: image_mime(path).unwrap().into(),
                bytes: std::fs::read(path).context("Read saved image")?,
            })
        } else if self.preview_type == "file" {
            let uri = if self.preview.starts_with("file://") {
                self.preview.clone()
            } else {
                file_uri(Path::new(&self.preview))?
            };
            Ok(Payload {
                mime: "text/uri-list".into(),
                bytes: format!("{uri}\r\n").into_bytes(),
            })
        } else if self.preview_type == "text" {
            Ok(Payload {
                mime: "text/plain;charset=utf-8".into(),
                bytes: self.preview.as_bytes().to_vec(),
            })
        } else {
            bail!("This file entry must be copied through its provider")
        }
    }
}

pub fn image_mime(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "tif" | "tiff" => Some("image/tiff"),
        _ => None,
    }
}

fn connect(path: &Path) -> io::Result<UnixStream> {
    // A full Unix listen queue can block connect before a read timeout applies.
    let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)?;
    socket.set_nonblocking(true)?;
    socket.connect(&socket2::SockAddr::unix(path)?)?;
    socket.set_nonblocking(false)?;
    Ok(std::os::fd::OwnedFd::from(socket).into())
}

fn socket() -> Result<UnixStream> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR is not set")?;
    let stream = connect(&runtime.join("desktop-search/search.sock"))
        .or_else(|error| {
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) {
                connect(&runtime.join("elephant/elephant.sock"))
            } else {
                Err(error)
            }
        })
        .context("Connect to desktop clipboard history")?;
    stream.set_read_timeout(Some(Duration::from_millis(40)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    Ok(stream)
}

fn request(stream: &mut impl Write, kind: u8, data: &Value) -> Result<()> {
    let body = serde_json::to_vec(data)?;
    stream.write_all(&[kind, 1])?;
    stream.write_all(&(body.len() as u32).to_be_bytes())?;
    stream.write_all(&body)?;
    Ok(())
}

struct ResponseReader<'a> {
    stream: UnixStream,
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl Read for ResponseReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if (self.cancelled)() {
                return Err(io::Error::other("Cancelled"));
            }
            if Instant::now() >= self.deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Clipboard service timed out",
                ));
            }
            match self.stream.read(buffer) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                result => return result,
            }
        }
    }
}

fn read_items(stream: &mut impl Read) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    let mut remaining = 128 * 1024 * 1024;
    loop {
        let mut header = [0; 5];
        stream
            .read_exact(&mut header)
            .context("Read history response")?;
        let size = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
        ensure!(size <= 16 * 1024 * 1024, "History response exceeds 16 MiB");
        ensure!(
            size + header.len() <= remaining,
            "Clipboard history exceeds 128 MiB"
        );
        remaining -= size + header.len();
        let mut body = vec![0; size];
        stream.read_exact(&mut body)?;
        match header[0] {
            255 => break,    // Done.
            254 => continue, // Empty.
            0 | 1 if items.len() < 1000 => {
                #[derive(Deserialize)]
                struct Frame {
                    item: Option<Item>,
                }
                let frame: Frame = serde_json::from_slice(&body)?;
                if let Some(item) = frame.item
                    && !item.identifier.is_empty()
                {
                    items.push(item);
                }
            }
            0 | 1 => {}
            _ => bail!("Unsupported history response"),
        }
    }
    // The provider sends entries with higher scores first; use stable sorting
    // so pinned entries stay ahead without changing recency within each group.
    items.sort_by_key(|item| !item.pinned());
    Ok(items)
}

pub fn history() -> Result<Vec<Item>> {
    history_cancellable(&|| false)
}

/// Bound the entire reply, including slow streams that keep returning partial frames.
pub fn history_cancellable(cancelled: &impl Fn() -> bool) -> Result<Vec<Item>> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut stream = socket()?;
    request(
        &mut stream,
        0,
        &json!({"providers":["clipboard"],"query":"","maxresults":1000,"mode":"show_combined"}),
    )?;
    read_items(&mut BufReader::new(ResponseReader {
        stream,
        deadline,
        cancelled,
    }))
}

pub fn activate(item: &Item, action: &str) -> Result<()> {
    ensure!(
        item.actions.iter().any(|a| a == action),
        "Action is unavailable"
    );
    let mut stream = socket()?;
    request(
        &mut stream,
        1,
        &json!({
            "provider":"clipboard", "identifier":item.identifier, "action":action,
            "query":"", "arguments":""
        }),
    )?;
    let mut stream = ResponseReader {
        stream,
        deadline: Instant::now() + Duration::from_secs(3),
        cancelled: &|| false,
    };
    let mut header = [0; 5];
    stream.read_exact(&mut header)?;
    ensure!(header[0] == 2, "Unexpected clipboard action response");
    let size = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
    ensure!(size <= 65536, "Clipboard action response is too large");
    if size > 0 {
        let mut body = vec![0; size];
        stream.read_exact(&mut body)?;
        let value: Value = serde_json::from_slice(&body)?;
        ensure!(
            value.get("error").is_none(),
            "{}",
            value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Clipboard action failed")
        );
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Payload {
    pub mime: String,
    pub bytes: Vec<u8>,
}

const MAX_SELECTION_BYTES: usize = 256 * 1024 * 1024;

pub fn prepare_batch(items: &[Item]) -> Result<Vec<Payload>> {
    let mut total = 0;
    let mut payloads = Vec::new();
    for item in items {
        let payload = item.payload()?;
        total += payload.bytes.len();
        ensure!(
            total <= MAX_SELECTION_BYTES,
            "Selection exceeds 256 MiB; paste a smaller batch"
        );
        payloads.push(payload);
    }
    Ok(payloads)
}

/// Read each saved text in selection order. The displayed preview may be truncated.
pub fn joined_text(items: &[Item]) -> Result<Payload> {
    let mut bytes = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let payload = item.payload()?;
        ensure!(
            payload.mime.starts_with("text/"),
            "Select only text to combine"
        );
        let text = String::from_utf8_lossy(&payload.bytes);
        ensure!(
            bytes.len() + usize::from(index > 0) + text.len() <= MAX_SELECTION_BYTES,
            "Selection exceeds 256 MiB; copy a smaller batch"
        );
        if index > 0 {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(text.as_bytes());
    }
    Ok(Payload {
        mime: "text/plain;charset=utf-8".into(),
        bytes,
    })
}

pub fn copy(payload: &Payload) -> Result<()> {
    helper::run(
        Command::new("wl-copy").args(["--type", &payload.mime]),
        Some(&payload.bytes),
        Duration::from_secs(10),
    )
    .context("Could not acquire the clipboard")?;
    Ok(())
}

pub fn active_window() -> Result<Value> {
    let output = helper::run(
        Command::new("hyprctl").args(["-j", "activewindow"]),
        None,
        Duration::from_secs(5),
    )
    .context("Could not read the active window")?;
    Ok(serde_json::from_slice(&output)?)
}

pub trait Desktop {
    fn active(&mut self) -> Result<Value>;
    fn copy(&mut self, payload: &Payload) -> Result<()>;
    fn paste(&mut self, address: &str, shift: bool) -> Result<()>;
    fn wait(&mut self, duration: Duration);
}

pub struct Hyprland;
impl Desktop for Hyprland {
    fn active(&mut self) -> Result<Value> {
        active_window()
    }
    fn copy(&mut self, payload: &Payload) -> Result<()> {
        copy(payload)
    }
    fn paste(&mut self, address: &str, shift: bool) -> Result<()> {
        let mods = if shift { "CTRL SHIFT" } else { "CTRL" };
        let selector = serde_json::to_string(&format!("address:{address}"))?;
        let code = format!(
            "hl.dispatch(hl.dsp.send_shortcut({{ mods = \"{mods}\", key = \"V\", window = {selector} }}))"
        );
        let output = helper::run(
            Command::new("hyprctl").args(["eval", &code]),
            None,
            Duration::from_secs(5),
        )
        .context("Could not deliver paste shortcut")?;
        ensure!(
            !String::from_utf8_lossy(&output).contains("error"),
            "Could not deliver paste shortcut"
        );
        Ok(())
    }
    fn wait(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub fn terminal(class: &str) -> bool {
    matches!(
        class.to_lowercase().as_str(),
        "com.mitchellh.ghostty"
            | "ghostty"
            | "kitty"
            | "alacritty"
            | "foot"
            | "footclient"
            | "org.wezfurlong.wezterm"
            | "wezterm"
            | "org.gnome.terminal"
            | "gnome-terminal-server"
            | "konsole"
            | "xterm"
            | "urxvt"
            | "st-256color"
    )
}

fn shift_paste(class: &str) -> bool {
    terminal(class)
        && !class.eq_ignore_ascii_case("com.mitchellh.ghostty")
        && !class.eq_ignore_ascii_case("ghostty")
}

pub fn paste_batch(
    desktop: &mut impl Desktop,
    target: &str,
    payloads: &[Payload],
    delay: Duration,
) -> Result<()> {
    ensure!(!target.is_empty(), "No destination window; use Copy only");
    ensure!(!payloads.is_empty(), "Nothing selected");
    ensure!(
        (Duration::from_millis(200)..=Duration::from_secs(10)).contains(&delay),
        "Paste delay must be 200–10000 ms"
    );
    // Give the layer surface time to relinquish keyboard focus.
    desktop.wait(Duration::from_millis(180));
    for (index, payload) in payloads.iter().enumerate() {
        let window = desktop.active()?;
        ensure!(
            window["address"].as_str() == Some(target),
            "Paste stopped before item {}: the destination lost focus",
            index + 1
        );
        desktop
            .copy(payload)
            .with_context(|| format!("Copy item {}", index + 1))?;
        let window = desktop.active()?;
        ensure!(
            window["address"].as_str() == Some(target),
            "Paste stopped: destination changed; this item remains copied"
        );
        desktop.paste(target, shift_paste(window["class"].as_str().unwrap_or("")))?;
        // Most receivers read clipboard bytes asynchronously. Keep ownership
        // stable during their import and check focus again before the next item.
        desktop.wait(delay);
    }
    Ok(())
}

pub fn file_uri(path: &Path) -> Result<String> {
    use std::os::unix::ffi::OsStrExt;
    ensure!(path.is_absolute(), "File path must be absolute");
    let mut result = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            result.push(*byte as char);
        } else {
            result.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(result)
}

pub fn export_files(items: &[Item]) -> Result<Payload> {
    ensure!(
        !items.is_empty() && items.iter().all(Item::image),
        "Select only images to copy files"
    );
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .context("Neither XDG_CACHE_HOME nor HOME is set")?;
    export_files_in(items, &cache.join("clipboard-picker/exports"))
}

fn export_files_in(items: &[Item], root: &Path) -> Result<Payload> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    std::fs::create_dir_all(root)?;
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    let dir = root.join(format!("{stamp}-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let result = (|| {
        let mut uris = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let payload = item.payload()?;
            let extension = Path::new(&item.preview).extension().unwrap();
            let dest = dir.join(format!(
                "image-{:03}.{}",
                index + 1,
                extension.to_string_lossy()
            ));
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)?;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            file.write_all(&payload.bytes)?;
            uris.push(file_uri(&dest)?);
        }
        Ok(Payload {
            mime: "text/uri-list".into(),
            bytes: format!("{}\r\n", uris.join("\r\n")).into_bytes(),
        })
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(kind: u8, body: Value) -> Vec<u8> {
        let data = serde_json::to_vec(&body).unwrap();
        let mut out = vec![kind];
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(data);
        out
    }
    #[test]
    fn history_keeps_full_text_and_stable_pin_order() {
        let mut data = frame(
            0,
            json!({"item":{"identifier":"new", "preview":"a\nb <literal>","preview_type":"text"}}),
        );
        data.extend(frame(
            0,
            json!({"item":{"identifier":"pin","state":["pinned"]}}),
        ));
        data.extend(frame(0, json!({"item":{"identifier":"old"}})));
        data.extend(frame(255, json!({})));
        let items = read_items(&mut &data[..]).unwrap();
        assert_eq!(
            items
                .iter()
                .map(|i| i.identifier.as_str())
                .collect::<Vec<_>>(),
            ["pin", "new", "old"]
        );
        assert_eq!(items[1].payload().unwrap().bytes, b"a\nb <literal>");
    }
    #[test]
    fn history_stops_on_cancellation_and_an_overall_deadline() {
        let (stream, mut peer) = UnixStream::pair().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        let start = Instant::now();
        let mut reader = ResponseReader {
            stream,
            deadline: start + Duration::from_secs(3),
            cancelled: &|| start.elapsed() >= Duration::from_millis(25),
        };
        assert!(
            read_items(&mut reader)
                .unwrap_err()
                .to_string()
                .contains("history response")
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        peer.write_all(&[254, 0, 0, 0, 0]).unwrap();
        reader.cancelled = &|| false;
        reader.deadline = Instant::now();
        assert_eq!(
            reader.read(&mut [0; 5]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn corrupt_history_is_bounded_and_rejected() {
        assert!(read_items(&mut &[0, 255, 255, 255, 255][..]).is_err());
        assert!(read_items(&mut &[0, 0, 0, 0, 5, b'{'][..]).is_err());
        assert!(read_items(&mut &frame(9, json!({}))[..]).is_err());
    }
    #[test]
    fn file_uris_escape_clipboard_delimiters() {
        assert_eq!(
            file_uri(Path::new("/tmp/a b\n#æ.png")).unwrap(),
            "file:///tmp/a%20b%0A%23%C3%A6.png"
        );
    }

    #[test]
    fn bounded_previews_copy_the_complete_saved_payload() {
        let path =
            std::env::temp_dir().join(format!("clipboard-payload-test-{}", std::process::id()));
        let bytes = format!("{}\næ <literal> $HOME", "x".repeat(100_000)).into_bytes();
        std::fs::write(&path, &bytes).unwrap();
        let item = Item {
            preview: "short preview".into(),
            preview_type: "text".into(),
            mimetype: "text/plain;charset=utf-8".into(),
            payload_path: path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        assert_eq!(item.payload().unwrap().bytes, bytes);
        let second = Item {
            preview: "  another æ\n".into(),
            preview_type: "text".into(),
            ..Default::default()
        };
        let selection = [second, item.clone()];
        let combined = joined_text(&selection).unwrap();
        assert_eq!(combined.mime, "text/plain;charset=utf-8");
        assert_eq!(
            combined.bytes,
            ["  another æ\n\n".as_bytes(), &bytes].concat()
        );
        std::fs::remove_file(path).unwrap();
        assert!(item.payload().is_err());
        assert!(joined_text(&selection).is_err());
    }

    #[test]
    fn exported_images_survive_history_eviction_with_private_permissions() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "clipboard-export-test-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let original = root.join("original.png");
        let bytes = b"\x89PNG\r\n\x1a\nsynthetic image bytes";
        std::fs::write(&original, bytes).unwrap();
        let item = Item {
            preview: original.to_string_lossy().into(),
            preview_type: "file".into(),
            ..Default::default()
        };
        let copied = export_files_in(&[item], &root.join("exports")).unwrap();
        assert_eq!(copied.mime, "text/uri-list");
        let uri = String::from_utf8(copied.bytes).unwrap();
        let exported = PathBuf::from(uri.trim().strip_prefix("file://").unwrap());
        std::fs::remove_file(original).unwrap();
        assert_eq!(std::fs::read(&exported).unwrap(), bytes);
        assert_eq!(
            exported.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            exported
                .parent()
                .unwrap()
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[derive(Default)]
    struct Fake {
        events: Vec<String>,
        reads: usize,
        change_at: usize,
        fail_copy: bool,
    }
    impl Desktop for Fake {
        fn active(&mut self) -> Result<Value> {
            self.reads += 1;
            Ok(
                json!({"address": if self.change_at == self.reads { "other" } else { "original" },"class":"ghostty"}),
            )
        }
        fn copy(&mut self, p: &Payload) -> Result<()> {
            ensure!(!self.fail_copy, "copy failed");
            self.events
                .push(String::from_utf8(p.bytes.clone()).unwrap());
            Ok(())
        }
        fn paste(&mut self, target: &str, shift: bool) -> Result<()> {
            assert_eq!(target, "original");
            assert!(!shift);
            self.events.push("paste".into());
            Ok(())
        }
        fn wait(&mut self, _: Duration) {}
    }
    fn payloads() -> Vec<Payload> {
        ["first", "second"]
            .map(|s| Payload {
                mime: "image/png".into(),
                bytes: s.as_bytes().to_vec(),
            })
            .into()
    }
    #[test]
    fn ghostty_uses_the_desktop_paste_binding() {
        assert!(terminal("com.mitchellh.ghostty"));
        assert!(!shift_paste("com.mitchellh.ghostty"));
        assert!(!shift_paste("Ghostty"));
        assert!(!shift_paste("firefox"));
        assert!(shift_paste("kitty"));
    }
    #[test]
    fn batch_preserves_selection_order_and_stops_on_focus_change() {
        let mut d = Fake::default();
        paste_batch(&mut d, "original", &payloads(), Duration::from_millis(800)).unwrap();
        assert_eq!(d.events, ["first", "paste", "second", "paste"]);
        let mut d = Fake {
            change_at: 3,
            ..Default::default()
        };
        assert!(paste_batch(&mut d, "original", &payloads(), Duration::from_millis(800)).is_err());
        assert_eq!(d.events, ["first", "paste"]);
        let mut d = Fake {
            change_at: 2,
            ..Default::default()
        };
        assert!(paste_batch(&mut d, "original", &payloads(), Duration::from_millis(800)).is_err());
        assert_eq!(d.events, ["first"]);
    }
    #[test]
    fn failed_copy_or_missing_target_never_sends_keys() {
        let mut d = Fake {
            fail_copy: true,
            ..Default::default()
        };
        assert!(paste_batch(&mut d, "original", &payloads(), Duration::from_secs(1)).is_err());
        assert!(d.events.is_empty());
        assert!(paste_batch(&mut d, "", &payloads(), Duration::from_secs(1)).is_err());
        assert_eq!(d.reads, 1);
    }
}
