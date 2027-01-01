//! Two workers share one viewport. Moving focus reprioritizes pending work
//! without interrupting a conversion whose result is still needed.
use super::{ImageKey, ImageKind, Images, Model, Reply, Update, load_icon, load_thumbnail};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Default)]
struct Viewport {
    generation: u64,
    requested: Vec<ImageKey>,
    pending: Vec<ImageKey>,
    running: Vec<(ImageKey, Arc<AtomicBool>)>,
    images: Images,
}

impl Viewport {
    fn request(&mut self, generation: u64, paths: Vec<ImageKey>) {
        let same_page = self.generation == generation;
        self.running.retain(|(key, cancelled)| {
            let needed = same_page && paths.contains(key);
            if !needed {
                cancelled.store(true, Ordering::Release);
            }
            needed
        });
        self.images
            .retain(|key, _| same_page && paths.contains(key));
        self.pending.clear();
        for key in &paths {
            if !self.images.contains_key(key)
                && !self.pending.contains(key)
                && !self.running.iter().any(|(running, _)| running == key)
            {
                self.pending.push(key.clone());
            }
        }
        self.generation = generation;
        self.requested = paths;
    }

    fn complete(&self) -> bool {
        self.running.is_empty() && self.pending.is_empty()
    }

    fn claim(&mut self, key: &ImageKey) -> Option<Arc<AtomicBool>> {
        let index = self.pending.iter().position(|k| k == key)?;
        self.pending.remove(index);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.running.push((key.clone(), cancelled.clone()));
        Some(cancelled)
    }
}

pub(super) struct Loader {
    view: Arc<Mutex<Viewport>>,
    wake: [mpsc::SyncSender<()>; 2],
}

impl Loader {
    pub fn start(sender: Sender<Update>) -> Self {
        let view = Arc::new(Mutex::new(Viewport::default()));
        let wake = std::array::from_fn(|i| {
            let (wake, requests) = mpsc::sync_channel(1);
            let worker = view.clone();
            let sender = sender.clone();
            std::thread::Builder::new()
                .name(format!("bar-image-{i}"))
                .spawn(move || {
                    while requests.recv().is_ok() {
                        while let Some((key, ticket)) = next(&worker) {
                            let cancelled = || ticket.load(Ordering::Acquire);
                            let (path, kind) = &key;
                            let image = match kind {
                                ImageKind::Icon => load_icon(path),
                                ImageKind::Graph => crate::assets::png(path),
                                _ => match load_thumbnail(path, *kind, cancelled) {
                                    Ok(image) => Some(image),
                                    Err(error) => {
                                        if !cancelled() {
                                            eprintln!("desktop-bar: preview unavailable: {error}");
                                        }
                                        None
                                    }
                                },
                            };
                            let mut view = worker.lock().unwrap();
                            if cancelled() {
                                continue;
                            }
                            view.running.retain(|(k, _)| k != &key);
                            if let Some(image) = image {
                                view.images.insert(key, Arc::new(image));
                            } else if !view.complete() {
                                continue;
                            }
                            let reply = Reply::Images(
                                view.generation,
                                view.requested.clone(),
                                view.images.clone(),
                                view.complete(),
                            );
                            if sender.send(Update::Shell(reply)).is_err() {
                                return;
                            }
                        }
                    }
                })
                .expect("image worker");
            wake
        });
        Self { view, wake }
    }

    pub fn clear(&self) {
        self.view.lock().unwrap().request(0, vec![]);
    }

    pub fn update(&self, model: &mut Model) {
        let paths = model.visible_images();
        if paths == model.requested {
            return;
        }
        let mut view = self.view.lock().unwrap();
        if model.generation != view.generation {
            // Returning from help may already have the visible bitmaps.
            view.request(model.generation, vec![]);
            view.images.clone_from(&model.images);
        }
        view.request(model.generation, paths.clone());
        model.requested = paths;
        model.images = view.images.clone();
        model.images_pending = !view.complete();
        if !view.pending.is_empty() {
            for wake in &self.wake {
                let _ = wake.try_send(());
            }
        }
    }
}

fn next(view: &Mutex<Viewport>) -> Option<(ImageKey, Arc<AtomicBool>)> {
    loop {
        let pending = {
            let mut view = view.lock().unwrap();
            let first = view.pending.first()?.clone();
            if view.requested.first() == Some(&first)
                || view.pending.len() == 1
                || first.1 == ImageKind::Icon
            {
                return view.claim(&first).map(|ticket| (first, ticket));
            }
            view.pending.clone()
        };
        // Never hold the UI's lock during filesystem probes.
        let key = pending.iter().min_by_key(|(path, kind)| match kind {
            ImageKind::Clipboard => crate::thumbnail::clipboard::priority(path),
            _ => (!crate::thumbnail::is_cached(path, ""), 0),
        })?;
        let mut view = view.lock().unwrap();
        if view.pending == pending {
            return view.claim(key).map(|ticket| (key.clone(), ticket));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(name: &str) -> ImageKey {
        (name.into(), ImageKind::Clipboard)
    }

    #[test]
    fn focus_changes_keep_running_images_and_prioritize_the_new_focus() {
        let view = Mutex::new(Viewport::default());
        let request = |generation, names: &[&str]| {
            view.lock()
                .unwrap()
                .request(generation, names.iter().map(|name| key(name)).collect())
        };
        request(1, &["a", "b", "c"]);
        let (first, a) = next(&view).unwrap();
        assert_eq!(first, key("a"));
        request(1, &["c", "a", "b"]);
        let (second, c) = next(&view).unwrap();
        assert_eq!(second, key("c"));
        assert!(!a.load(Ordering::Acquire));
        request(1, &["c", "b", "d"]);
        assert!(a.load(Ordering::Acquire));
        assert!(!c.load(Ordering::Acquire));
        assert_eq!(view.lock().unwrap().pending, [key("b"), key("d")]);
        request(2, &["c"]);
        assert!(c.load(Ordering::Acquire));
        assert_eq!(next(&view).unwrap().0, key("c"));
        assert!(next(&view).is_none());
    }
}
