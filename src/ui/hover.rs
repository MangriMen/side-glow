//! Which windows the cursor is on. Click-through windows get no mouse events, so the cursor
//! position is polled, from a thread that only runs while some window wants to know.

use crate::display::PxRect;
use parking_lot::{Condvar, Mutex};
use std::collections::HashSet;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// Time between two looks at the cursor.
const POLL_INTERVAL: Duration = Duration::from_millis(33);

/// A window to watch: its key and its physical rectangle.
pub type Target = (u64, PxRect);

/// Keys of the targets the cursor is on. Rectangles include their left and top edges and
/// exclude the right and bottom ones, so two touching monitors never both claim the cursor.
pub fn hovered(cursor: (i32, i32), targets: &[Target]) -> HashSet<u64> {
    let (x, y) = cursor;
    targets
        .iter()
        .filter(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        .map(|(key, _)| *key)
        .collect()
}

/// Cursor position in physical pixels; `None` when it can't be read (a locked screen, the
/// secure desktop).
fn cursor_pos() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }
        .ok()
        .map(|()| (point.x, point.y))
}

#[derive(Default)]
struct State {
    targets: Vec<Target>,
    hovered: HashSet<u64>,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake_poller: Condvar,
}

impl Shared {
    /// Replaces the watched windows. Returns whether they changed: the same set again does
    /// nothing, as this is called on every pass of the UI.
    ///
    /// The cursor is looked at right away (`cursor` is only called for a change), so a
    /// window that is new is not shown for one poll interval in a state the cursor then
    /// contradicts.
    fn set_targets(&self, targets: &[Target], cursor: impl FnOnce() -> Option<(i32, i32)>) -> bool {
        let mut state = self.state.lock();
        if state.targets == targets {
            return false;
        }
        state.targets = targets.to_vec();
        state.hovered = match (!targets.is_empty()).then(cursor).flatten() {
            Some(cursor) => hovered(cursor, targets),
            None => {
                let mut kept = std::mem::take(&mut state.hovered);
                kept.retain(|key| targets.iter().any(|(k, _)| k == key));
                kept
            }
        };
        self.wake_poller.notify_all();
        true
    }

    /// Takes a new cursor position; returns whether the set of hovered windows changed.
    fn update(&self, cursor: (i32, i32)) -> bool {
        let mut state = self.state.lock();
        let now = hovered(cursor, &state.targets);
        if now == state.hovered {
            return false;
        }
        state.hovered = now;
        true
    }

    fn run(&self, cursor: &dyn Fn() -> Option<(i32, i32)>, wake: &dyn Fn()) {
        loop {
            {
                let mut state = self.state.lock();
                while state.targets.is_empty() && !state.stop {
                    self.wake_poller.wait(&mut state);
                }
                if state.stop {
                    return;
                }
            }
            // Written first, woken after: the pass that is woken must see the new state.
            if cursor().is_some_and(|cursor| self.update(cursor)) {
                wake();
            }
            let mut state = self.state.lock();
            if !state.stop {
                self.wake_poller.wait_for(&mut state, POLL_INTERVAL);
            }
        }
    }
}

pub struct HoverWatcher {
    shared: Arc<Shared>,
    wake: Arc<dyn Fn() + Send + Sync>,
    cursor: Arc<dyn Fn() -> Option<(i32, i32)> + Send + Sync>,
    thread: Option<JoinHandle<()>>,
}

impl HoverWatcher {
    /// `wake` is called from the polling thread when the hovered windows change.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_cursor(wake, cursor_pos)
    }

    /// Like `new`, with another source of the cursor position.
    fn with_cursor(
        wake: impl Fn() + Send + Sync + 'static,
        cursor: impl Fn() -> Option<(i32, i32)> + Send + Sync + 'static,
    ) -> Self {
        Self {
            shared: Arc::default(),
            wake: Arc::new(wake),
            cursor: Arc::new(cursor),
            thread: None,
        }
    }

    /// Sets the windows to watch (only those that fade); with none, nothing is polled.
    pub fn set_targets(&mut self, targets: &[Target]) {
        self.shared.set_targets(targets, &*self.cursor);
        if !targets.is_empty() && self.thread.is_none() {
            let shared = Arc::clone(&self.shared);
            let wake = Arc::clone(&self.wake);
            let cursor = Arc::clone(&self.cursor);
            match std::thread::Builder::new()
                .name("sideglow-hover".into())
                .spawn(move || shared.run(&*cursor, &*wake))
            {
                Ok(handle) => self.thread = Some(handle),
                Err(err) => log::warn!("cannot start the cursor watcher: {err}"),
            }
        }
    }

    /// A handle for the windows to ask whether the cursor is on them.
    pub fn reader(&self) -> HoverReader {
        HoverReader(Arc::clone(&self.shared))
    }
}

#[derive(Clone)]
pub struct HoverReader(Arc<Shared>);

impl HoverReader {
    pub fn is_hovered(&self, key: u64) -> bool {
        self.0.state.lock().hovered.contains(&key)
    }
}

impl Drop for HoverWatcher {
    fn drop(&mut self) {
        self.shared.state.lock().stop = true;
        self.shared.wake_poller.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PxRect {
        PxRect {
            left,
            top,
            right,
            bottom,
        }
    }

    fn two_monitors() -> Vec<Target> {
        vec![(1, rect(-2560, 0, 0, 1440)), (2, rect(0, 0, 2560, 1440))]
    }

    fn keys(set: HashSet<u64>) -> Vec<u64> {
        let mut keys: Vec<u64> = set.into_iter().collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn inside_and_outside() {
        let targets = two_monitors();
        assert_eq!(keys(hovered((100, 100), &targets)), vec![2]);
        assert_eq!(keys(hovered((-100, 100), &targets)), vec![1]);
        assert!(hovered((5000, 100), &targets).is_empty());
        assert!(hovered((100, 1440), &targets).is_empty());
    }

    #[test]
    fn touching_monitors_never_share_the_cursor() {
        let targets = two_monitors();
        assert_eq!(keys(hovered((0, 0), &targets)), vec![2]);
        assert_eq!(keys(hovered((-1, 0), &targets)), vec![1]);
        assert_eq!(keys(hovered((-2560, 1439), &targets)), vec![1]);
    }

    #[test]
    fn overlapping_windows_all_match() {
        let targets = vec![(1, rect(0, 0, 100, 100)), (2, rect(50, 50, 150, 150))];
        assert_eq!(keys(hovered((60, 60), &targets)), vec![1, 2]);
    }

    #[test]
    fn the_same_targets_again_change_nothing() {
        let shared = Shared::default();
        let targets = two_monitors();
        let reads = std::cell::Cell::new(0);
        let at = |pos| {
            reads.set(reads.get() + 1);
            Some(pos)
        };
        assert!(shared.set_targets(&targets, || at((100, 100))));
        assert!(!shared.set_targets(&targets, || at((-100, 100))));
        // The second call did not even look at the cursor.
        assert_eq!(reads.get(), 1);
        assert_eq!(keys(shared.state.lock().hovered.clone()), vec![2]);
    }

    #[test]
    fn new_targets_see_the_cursor_at_once() {
        let shared = Shared::default();
        shared.set_targets(&two_monitors(), || Some((-100, 100)));
        assert!(shared.state.lock().hovered.contains(&1));
    }

    #[test]
    fn an_unreadable_cursor_keeps_known_state_of_remaining_targets() {
        let shared = Shared::default();
        shared.set_targets(&two_monitors(), || Some((100, 100)));
        shared.set_targets(
            &[(2, rect(0, 0, 2560, 1440)), (3, rect(0, 0, 10, 10))],
            || None,
        );
        assert_eq!(keys(shared.state.lock().hovered.clone()), vec![2]);
    }

    #[test]
    fn an_update_reports_only_changes() {
        let shared = Shared::default();
        shared.set_targets(&two_monitors(), || Some((100, 100)));
        assert!(!shared.update((200, 200)));
        assert!(shared.update((-5, 5)));
        assert!(!shared.update((-6, 5)));
        assert!(shared.update((9999, 5)));
        assert!(shared.state.lock().hovered.is_empty());
    }

    #[test]
    fn no_targets_means_nothing_is_hovered_and_the_cursor_is_not_read() {
        let shared = Shared::default();
        shared.set_targets(&two_monitors(), || Some((100, 100)));
        assert!(shared.set_targets(&[], || panic!("nothing to look for")));
        assert!(shared.state.lock().hovered.is_empty());
        assert!(!shared.update((100, 100)));
    }

    /// A watcher whose cursor is a pair of atomics and whose wake counts.
    struct Fixture {
        watcher: HoverWatcher,
        cursor: Arc<(std::sync::atomic::AtomicI32, std::sync::atomic::AtomicI32)>,
        wakes: Arc<std::sync::atomic::AtomicUsize>,
    }

    fn fixture() -> Fixture {
        use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering::Relaxed};
        let cursor = Arc::new((AtomicI32::new(9999), AtomicI32::new(9999)));
        let wakes = Arc::new(AtomicUsize::new(0));
        let (c, w) = (Arc::clone(&cursor), Arc::clone(&wakes));
        let watcher = HoverWatcher::with_cursor(
            move || {
                w.fetch_add(1, Relaxed);
            },
            move || Some((c.0.load(Relaxed), c.1.load(Relaxed))),
        );
        Fixture {
            watcher,
            cursor,
            wakes,
        }
    }

    /// Waits for `done`, for a bounded time.
    fn wait_for(done: impl Fn() -> bool) -> bool {
        for _ in 0..200 {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn the_thread_wakes_on_a_change_and_only_then() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut f = fixture();
        f.watcher.set_targets(&two_monitors());
        let reader = f.watcher.reader();
        assert!(!reader.is_hovered(2));

        f.cursor.0.store(100, Relaxed);
        f.cursor.1.store(100, Relaxed);
        assert!(wait_for(|| reader.is_hovered(2)));
        assert!(wait_for(|| f.wakes.load(Relaxed) == 1));

        // Moving around inside the same monitor is not a change.
        f.cursor.0.store(200, Relaxed);
        std::thread::sleep(POLL_INTERVAL * 4);
        assert_eq!(f.wakes.load(Relaxed), 1);

        f.cursor.0.store(-100, Relaxed);
        assert!(wait_for(|| reader.is_hovered(1) && !reader.is_hovered(2)));
        assert!(wait_for(|| f.wakes.load(Relaxed) == 2));
    }

    #[test]
    fn nothing_is_polled_without_targets_and_the_thread_stops_on_drop() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut f = fixture();
        f.watcher.set_targets(&[]);
        assert!(f.watcher.thread.is_none());

        f.watcher.set_targets(&two_monitors());
        f.watcher.set_targets(&[]);
        f.cursor.0.store(100, Relaxed);
        f.cursor.1.store(100, Relaxed);
        std::thread::sleep(POLL_INTERVAL * 4);
        assert_eq!(f.wakes.load(Relaxed), 0);
        assert!(!f.watcher.reader().is_hovered(2));
        // Joins the thread; a hang here would fail the whole test run.
        drop(f.watcher);
    }
}
