use std::time::Duration;
use tokio::task::JoinHandle;

/// Output changes arrive in bursts (a config reload resets every output to the
/// fallback rule, then this daemon reapplies its profile), so wait for quiet.
pub const SETTLE: Duration = Duration::from_millis(1500);
const UNIT: &str = "desktop-wallpaper.service";

/// awww draws a frame sized for each output when it receives an image. A
/// rotation or mode change while that frame is in flight leaves the output
/// blank even though `awww query` still reports the image, and awww does not
/// redraw new outputs on its own. Rerun the restore unit once outputs settle.
#[derive(Default)]
pub struct Refresh {
    pending: Option<JoinHandle<()>>,
}

impl Refresh {
    pub fn schedule(&mut self) {
        self.schedule_after(SETTLE, || async {
            let result = tokio::process::Command::new("systemctl")
                .args(["--user", "--no-block", "restart", UNIT])
                .output()
                .await;
            if let Err(e) = result {
                eprintln!("wallpaper refresh: {e}");
            }
        });
    }

    pub fn schedule_after<F, Fut>(&mut self, delay: Duration, action: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        if let Some(previous) = self.pending.take() {
            previous.abort();
        }
        self.pending = Some(tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            action().await;
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[tokio::test(start_paused = true)]
    async fn a_burst_of_display_events_refreshes_once_after_it_settles() {
        let runs = Arc::new(AtomicUsize::new(0));
        let mut refresh = Refresh::default();
        for _ in 0..3 {
            let runs = runs.clone();
            refresh.schedule_after(SETTLE, move || async move {
                runs.fetch_add(1, Ordering::SeqCst);
            });
            tokio::time::sleep(SETTLE / 2).await;
        }
        assert_eq!(runs.load(Ordering::SeqCst), 0);
        tokio::time::sleep(SETTLE).await;
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }
}
