use gtk::{gdk, gdk_pixbuf::Pixbuf, glib};
use std::{os::unix::fs::PermissionsExt, path::PathBuf};

fn directory() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("clipboard-picker/thumbnails"))
}

pub fn prune() {
    if let Some(path) = directory() {
        trim(&path);
    }
}

fn trim(directory: &std::path::Path) {
    if !directory.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(files) = std::fs::read_dir(directory) else {
        return;
    };
    let mut entries: Vec<_> = files
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|ext| ext == "png"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    if entries.len() > 256 {
        entries.sort_unstable_by_key(|(time, _)| std::cmp::Reverse(*time));
        for (_, path) in entries.into_iter().skip(256) {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub struct Pixels {
    width: i32,
    height: i32,
    stride: usize,
    alpha: bool,
    bytes: Vec<u8>,
}

impl Pixels {
    pub fn load(path: &str, width: i32, height: i32, cache_key: Option<&str>) -> Option<Self> {
        let cache = cache_key
            .filter(|key| key.len() <= 128 && key.bytes().all(|b| b.is_ascii_alphanumeric()))
            .and_then(|key| Some(directory()?.join(format!("{key}.png"))));
        let cached = cache
            .as_ref()
            .filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_file()))
            .and_then(|p| Pixbuf::from_file_at_scale(p, width, height, true).ok());
        let pixbuf = if let Some(image) = cached {
            image
        } else {
            let image = Pixbuf::from_file_at_scale(path, width, height, true).ok()?;
            if let Some(cache) = cache
                && let Some(parent) = cache.parent()
                && std::fs::create_dir_all(parent).is_ok()
                && parent.symlink_metadata().is_ok_and(|m| m.is_dir())
                && std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).is_ok()
                && image.savev(&cache, "png", &[]).is_ok()
            {
                let _ = std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o600));
            }
            image
        };
        Some(Self {
            width: pixbuf.width(),
            height: pixbuf.height(),
            stride: pixbuf.rowstride() as usize,
            alpha: pixbuf.has_alpha(),
            bytes: pixbuf.read_pixel_bytes().as_ref().to_vec(),
        })
    }

    pub fn texture(self) -> gdk::MemoryTexture {
        gdk::MemoryTexture::new(
            self.width,
            self.height,
            if self.alpha {
                gdk::MemoryFormat::R8g8b8a8
            } else {
                gdk::MemoryFormat::R8g8b8
            },
            &glib::Bytes::from_owned(self.bytes),
            self.stride,
        )
    }
}
