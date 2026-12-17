use super::{Rgb, SourceId, ZoneKey};
use crate::config::BlackBarsConfig;
use crate::display::layout::{Insets, source_insets};
use eframe::egui::{self, ViewportId};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Changes smaller than this are not worth a repaint.
const CHANGE_EPSILON: f32 = 1.0 / 2048.0;

/// Latest captured colors per output. Capture threads publish, glow windows read.
///
/// Glow and zone-preview windows are immediate viewports (see `ui::overlay`), which egui
/// only redraws as part of the root viewport's own pass — so every publish wakes root, not
/// just the specific window, even when the settings UI isn't shown.
pub struct ColorBus {
    ctx: egui::Context,
    slots: Mutex<HashMap<ZoneKey, Arc<[Rgb]>>>,
    bars: Mutex<HashMap<SourceId, SourceBars>>,
    /// Sources whose bars glow window exists: only the colors of these wake the UI.
    bars_readers: Mutex<HashSet<SourceId>>,
}

/// The black bars a capture session is using, in the pixels of its frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceBars {
    pub insets: Insets,
    pub frame: (u32, u32),
}

impl ColorBus {
    pub fn new(ctx: egui::Context) -> Self {
        Self {
            ctx,
            slots: Mutex::default(),
            bars: Mutex::default(),
            bars_readers: Mutex::default(),
        }
    }

    /// Publishes the bars used for the source monitor `source`; wakes root only when they
    /// changed, so the zone previews and the bars glow can follow them.
    pub fn publish_bars(&self, source: SourceId, bars: SourceBars) {
        if self.bars.lock().insert(source, bars) != Some(bars) {
            self.ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    pub fn bars(&self, source: SourceId) -> Option<SourceBars> {
        self.bars.lock().get(&source).copied()
    }

    /// What `display::layout::source_insets` says for `source`, with the bars its capture reported.
    pub fn source_insets(
        &self,
        source: SourceId,
        bars: &BlackBarsConfig,
        size: (u32, u32),
    ) -> Insets {
        source_insets(bars, size, self.bars(source).map(|b| (b.insets, b.frame)))
    }

    /// Drops the bars of sources that no longer have a capture.
    pub fn retain_bars(&self, mut keep: impl FnMut(SourceId) -> bool) {
        self.bars.lock().retain(|source, _| keep(*source));
    }

    /// Sets the sources whose bars glow window is alive (shown, or about to be). Call it
    /// before showing the windows of a pass.
    pub fn set_bars_readers(&self, sources: impl IntoIterator<Item = SourceId>) {
        *self.bars_readers.lock() = sources.into_iter().collect();
    }

    #[cfg(test)]
    pub fn bars_readers(&self) -> HashSet<SourceId> {
        self.bars_readers.lock().clone()
    }

    /// A late frame, one in flight or a session still being stopped can put colors of a zone
    /// back after `retain` dropped them; the next pass removes them again. The colors of
    /// `Bars` are keyed by the identity of the session's monitor, so a stale write lands on a
    /// key nothing reads.
    /// Colors of `Bars` wake the UI only for a source that has a bars glow window: a wake-up
    /// redraws every glow window.
    pub fn publish(&self, key: ZoneKey, colors: Vec<Rgb>) {
        {
            let mut slots = self.slots.lock();
            if slots
                .get(&key)
                .is_some_and(|old| nearly_equal(old, &colors))
            {
                return;
            }
            slots.insert(key, colors.into());
        }
        if let ZoneKey::Bars(source, _) = key
            && !self.bars_readers.lock().contains(&source)
        {
            return;
        }
        // Not `request_repaint_of(glow_viewport_id(key))` as well: for a window that doesn't
        // exist (yet, or any more) egui makes an empty viewport, and eframe then creates it
        // with the wrong builder and recreates it, which drops the surfaces of every window
        // (the settings window flashed white). Root's pass redraws the glow windows anyway.
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// Wakes the root viewport without new colors, e.g. when a capture ended on its own.
    pub fn wake(&self) {
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    /// `None` until the first frame after the zone was added; a still screen sends none.
    pub fn latest(&self, key: ZoneKey) -> Option<Arc<[Rgb]>> {
        self.slots.lock().get(&key).cloned()
    }

    /// Drops colors of zones that no longer exist.
    pub fn retain(&self, mut keep: impl FnMut(ZoneKey) -> bool) {
        self.slots.lock().retain(|key, _| keep(*key));
    }
}

fn nearly_equal(a: &[Rgb], b: &[Rgb]) -> bool {
    a.len() == b.len()
        && a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < CHANGE_EPSILON)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Edge, OutputKey};

    #[test]
    fn publishes_changes_and_ignores_noise() {
        let bus = ColorBus::new(egui::Context::default());
        let key = ZoneKey::Output(OutputKey(7));
        assert!(bus.latest(key).is_none());

        bus.publish(key, vec![[0.5, 0.5, 0.5]]);
        let first = bus.latest(key).unwrap();

        // Below the epsilon: the stored colors (and their allocation) stay.
        bus.publish(key, vec![[0.5 + CHANGE_EPSILON / 4.0, 0.5, 0.5]]);
        assert!(Arc::ptr_eq(&first, &bus.latest(key).unwrap()));

        bus.publish(key, vec![[0.6, 0.5, 0.5]]);
        assert_eq!(bus.latest(key).unwrap()[0], [0.6, 0.5, 0.5]);

        // A different number of segments is always a change.
        bus.publish(key, vec![[0.6, 0.5, 0.5], [0.0; 3]]);
        assert_eq!(bus.latest(key).unwrap().len(), 2);
    }

    #[test]
    fn bars_are_kept_per_source_and_dropped_with_it() {
        let bus = ColorBus::new(egui::Context::default());
        let (one, two) = (SourceId::test(1), SourceId::test(2));
        assert!(bus.bars(one).is_none());
        let bars = SourceBars {
            insets: Insets::symmetric(100, 0),
            frame: (1920, 1080),
        };
        bus.publish_bars(one, bars);
        bus.publish_bars(one, bars);
        bus.publish_bars(
            two,
            SourceBars {
                frame: (10, 10),
                ..bars
            },
        );
        assert_eq!(bus.bars(one), Some(bars));
        bus.retain_bars(|source| source == two);
        assert!(bus.bars(one).is_none() && bus.bars(two).is_some());
    }

    #[test]
    fn colors_of_the_bars_wake_the_ui_only_for_a_source_with_a_window() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ctx = egui::Context::default();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&wakes);
        ctx.set_request_repaint_callback(move |_| {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        let bus = ColorBus::new(ctx);
        let (shown, hidden) = (SourceId::test(1), SourceId::test(2));
        bus.set_bars_readers([shown]);

        bus.publish(ZoneKey::Bars(hidden, Edge::Left), vec![[0.5; 3]]);
        assert_eq!(wakes.load(Ordering::Relaxed), 0);
        // Stored all the same: the window reads it once it exists.
        assert!(bus.latest(ZoneKey::Bars(hidden, Edge::Left)).is_some());

        bus.publish(ZoneKey::Bars(shown, Edge::Left), vec![[0.5; 3]]);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_colors_of_an_output_always_wake_the_ui() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ctx = egui::Context::default();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&wakes);
        ctx.set_request_repaint_callback(move |_| {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        let bus = ColorBus::new(ctx);
        bus.publish(ZoneKey::Output(OutputKey(3)), vec![[0.5; 3]]);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn retain_drops_removed_outputs() {
        let bus = ColorBus::new(egui::Context::default());
        let output = |n| ZoneKey::Output(OutputKey(n));
        bus.publish(output(1), vec![[1.0; 3]]);
        bus.publish(output(2), vec![[1.0; 3]]);
        bus.retain(|key| key == output(2));
        assert!(bus.latest(output(1)).is_none());
        assert!(bus.latest(output(2)).is_some());
    }

    #[test]
    fn keys_of_outputs_and_bars_never_collide() {
        let bus = ColorBus::new(egui::Context::default());
        let output = ZoneKey::Output(OutputKey(1));
        let source = SourceId::test(1);
        let left = ZoneKey::Bars(source, Edge::Left);
        bus.publish(output, vec![[0.1; 3]]);
        bus.publish(left, vec![[0.2; 3]]);
        bus.publish(ZoneKey::Bars(source, Edge::Right), vec![[0.3; 3]]);
        assert_eq!(bus.latest(output).unwrap()[0], [0.1; 3]);
        assert_eq!(bus.latest(left).unwrap()[0], [0.2; 3]);

        // Bars of a source go with it, the output stays.
        bus.retain(|key| !matches!(key, ZoneKey::Bars(s, _) if s == source));
        assert!(bus.latest(left).is_none());
        assert!(bus.latest(ZoneKey::Bars(source, Edge::Right)).is_none());
        assert!(bus.latest(output).is_some());
    }
}
