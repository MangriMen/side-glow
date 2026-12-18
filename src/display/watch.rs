//! Notices monitor changes (plugging, resolution, arrangement) without involving the UI
//! thread. The monitors are listed by the function the watcher is given: that asks the
//! display driver for names, which is too slow to do on every pass of the UI, and waking
//! the UI just to look would redraw every glow window. So the listing runs on its own
//! thread, which ends when the watcher is dropped.

use super::MonitorInfo;
use parking_lot::Mutex;
use std::sync::{Arc, Weak};
use std::time::Duration;

const POLL_INTERVAL: Duration = Duration::from_secs(2);

pub struct MonitorWatcher {
    changed: Arc<Mutex<Option<Vec<MonitorInfo>>>>,
}

impl MonitorWatcher {
    /// Starts watching; `initial` is the current state and `enumerate` lists the monitors.
    /// `on_change` runs on the watcher thread after a change was stored.
    pub fn start(
        initial: Vec<MonitorInfo>,
        enumerate: impl Fn() -> Vec<MonitorInfo> + Send + 'static,
        on_change: impl Fn() + Send + 'static,
    ) -> Self {
        Self::start_every(POLL_INTERVAL, initial, enumerate, on_change)
    }

    fn start_every(
        interval: Duration,
        initial: Vec<MonitorInfo>,
        enumerate: impl Fn() -> Vec<MonitorInfo> + Send + 'static,
        on_change: impl Fn() + Send + 'static,
    ) -> Self {
        let changed = Arc::new(Mutex::new(None));
        // Weak, so the thread doesn't keep the slot alive: it ends once the watcher is gone.
        let slot: Weak<Mutex<Option<Vec<MonitorInfo>>>> = Arc::downgrade(&changed);
        let spawned = std::thread::Builder::new()
            .name("sideglow-monitors".into())
            .spawn(move || {
                let mut last = initial;
                loop {
                    std::thread::sleep(interval);
                    let Some(slot) = slot.upgrade() else {
                        return;
                    };
                    let current = enumerate();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::PxRect;
    use crate::display::test_support::monitor;
    use std::collections::VecDeque;
    use std::sync::mpsc;

    const WAIT: Duration = Duration::from_secs(2);

    fn one(name: &str) -> MonitorInfo {
        monitor(name, PxRect::new(0, 0, 1920, 1080), true)
    }

    /// Returns the next list on each call and, once one is left, that one for good.
    fn source(lists: Vec<Vec<MonitorInfo>>) -> impl Fn() -> Vec<MonitorInfo> + Send + 'static {
        let queue = Arc::new(Mutex::new(VecDeque::from(lists)));
        move || {
            let mut queue = queue.lock();
            if queue.len() > 1 {
                queue.pop_front().unwrap()
            } else {
                queue.front().cloned().unwrap_or_default()
            }
        }
    }

    fn watch(
        initial: Vec<MonitorInfo>,
        lists: Vec<Vec<MonitorInfo>>,
    ) -> (MonitorWatcher, mpsc::Receiver<()>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let watcher = MonitorWatcher::start_every(
            Duration::from_millis(1),
            initial,
            source(lists),
            move || {
                let _ = tx.lock().send(());
            },
        );
        (watcher, rx)
    }

    #[test]
    fn a_change_is_reported_once() {
        let (a, b) = (one("A"), one("B"));
        let (watcher, rx) = watch(
            vec![a.clone()],
            vec![vec![a.clone()], vec![a.clone()], vec![a.clone(), b.clone()]],
        );
        rx.recv_timeout(WAIT).unwrap();
        assert_eq!(watcher.take_change(), Some(vec![a, b]));
        assert_eq!(watcher.take_change(), None);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn the_newest_list_wins() {
        let (a, b, c) = (one("A"), one("B"), one("C"));
        let (watcher, rx) = watch(vec![a], vec![vec![b], vec![c.clone()]]);
        rx.recv_timeout(WAIT).unwrap();
        rx.recv_timeout(WAIT).unwrap();
        assert_eq!(watcher.take_change(), Some(vec![c]));
        assert_eq!(watcher.take_change(), None);
    }

    #[test]
    fn the_thread_ends_with_the_watcher() {
        let sentinel = Arc::new(());
        let held = sentinel.clone();
        let watcher = MonitorWatcher::start_every(
            Duration::from_millis(1),
            vec![one("A")],
            move || {
                let _ = &held;
                vec![one("A")]
            },
            || {},
        );
        drop(watcher);
        for _ in 0..400 {
            if Arc::strong_count(&sentinel) == 1 {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the watcher thread is still running");
    }
}
