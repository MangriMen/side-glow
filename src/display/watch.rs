//! Notices monitor changes (plugging, resolution, arrangement) without involving the UI
//! thread: enumerating monitors asks the display driver for names, which is too slow to
//! do on every pass of the UI, and waking the UI just to look would redraw every glow
//! window.

use super::{MonitorInfo, enumerate_monitors};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

const POLL_INTERVAL: Duration = Duration::from_secs(2);

pub struct MonitorWatcher {
    changed: Arc<Mutex<Option<Vec<MonitorInfo>>>>,
}

impl MonitorWatcher {
    /// Starts watching; `initial` is the current state. `on_change` runs on the watcher
    /// thread after a change was stored.
    pub fn start(initial: Vec<MonitorInfo>, on_change: impl Fn() + Send + 'static) -> Self {
        let changed = Arc::new(Mutex::new(None));
        let slot = changed.clone();
        let spawned = std::thread::Builder::new()
            .name("sideglow-monitors".into())
            .spawn(move || {
                let mut last = initial;
                loop {
                    std::thread::sleep(POLL_INTERVAL);
                    let current = enumerate_monitors();
                    if current != last {
                        last.clone_from(&current);
                        *slot.lock() = Some(current);
                        on_change();
                    }
                }
            });
        if let Err(err) = spawned {
            log::error!("cannot watch the monitors: {err}");
        }
        Self { changed }
    }

    /// The newest monitor list if it changed since the last call.
    pub fn take_change(&self) -> Option<Vec<MonitorInfo>> {
        self.changed.lock().take()
    }
}
