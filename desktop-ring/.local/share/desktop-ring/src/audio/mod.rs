use crate::core::DeviceKind;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::watch;

mod native;
pub use native::Client;

// Let related server/sink/source notifications settle before taking one snapshot.
// The upper bound keeps a continuously changing server from starving refreshes.
pub(crate) async fn settle(changes: &mut watch::Receiver<bool>) {
    let quiet = tokio::time::sleep(Duration::from_millis(50));
    let limit = tokio::time::sleep(Duration::from_millis(250));
    tokio::pin!(quiet, limit);
    changes.borrow_and_update();
    loop {
        tokio::select! {
            biased;
            _ = &mut limit => break,
            _ = &mut quiet => break,
            Ok(()) = changes.changed() => {
                quiet.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(50));
            }
        }
    }
    // Only consume events preceding discovery. Changes during discovery must
    // remain pending so a hotplug or external default change cannot be lost.
    changes.borrow_and_update();
}

/// Completes once a change has settled. Cancelling it leaves the change pending, so
/// commands can interrupt the wait without losing a hotplug.
pub(crate) async fn settled(
    changes: &mut watch::Receiver<bool>,
) -> Result<(), watch::error::RecvError> {
    struct Pending<'a>(&'a mut watch::Receiver<bool>);
    impl Drop for Pending<'_> {
        fn drop(&mut self) {
            self.0.mark_changed();
        }
    }
    changes.changed().await?;
    let pending = Pending(changes);
    settle(pending.0).await;
    std::mem::forget(pending);
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioState {
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub identity: String,
    pub label: String,
    /// What people call the device, such as "Speakers", instead of its chip.
    #[serde(default)]
    pub short_label: String,
    #[serde(default)]
    pub kind: DeviceKind,
    pub available: bool,
    pub active: bool,
    pub muted: bool,
    pub volume: u32,
    #[serde(skip)]
    channels: u8,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AudioAction {
    Select {
        input: bool,
        name: String,
    },
    Volume {
        input: bool,
        delta: i32,
    },
    /// Set the default device to an absolute level and unmute it.
    Level {
        input: bool,
        percent: u32,
    },
    Mute {
        input: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn refresh_waits_for_quiet_but_bounds_continuous_changes() {
        let (tx, mut rx) = watch::channel(true);
        let start = Instant::now();
        let events = tokio::spawn(async move {
            for _ in 0..100 {
                tokio::time::sleep(Duration::from_millis(10)).await;
                tx.send(true).unwrap();
            }
        });
        settle(&mut rx).await;
        assert_eq!(start.elapsed(), Duration::from_millis(250));
        events.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn refresh_coalesces_bursts_and_leaves_later_changes_pending() {
        let (tx, mut rx) = watch::channel(true);
        let start = Instant::now();
        let events = tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            for _ in 0..100 {
                events.send(true).unwrap();
            }
        });
        settle(&mut rx).await;
        assert_eq!(start.elapsed(), Duration::from_millis(80));
        assert!(!rx.has_changed().unwrap());
        tx.send(true).unwrap();
        assert!(rx.has_changed().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn interrupted_refreshes_stay_pending_without_inventing_changes() {
        let (tx, mut rx) = watch::channel(true);
        let interrupt = Duration::from_millis(20);
        for changed in [false, true] {
            if changed {
                tx.send(true).unwrap();
            }
            assert!(
                tokio::time::timeout(interrupt, settled(&mut rx))
                    .await
                    .is_err()
            );
            assert_eq!(rx.has_changed().unwrap(), changed);
        }
        settled(&mut rx).await.unwrap();
        assert!(!rx.has_changed().unwrap());
    }
}
