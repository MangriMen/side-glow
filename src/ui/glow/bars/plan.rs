//! Which windows exist and are shown in a pass, and which sources' colors wake the UI.

use super::life::window_life;
use super::spec::BarsGlowSpec;
use super::window::BarsGlowWindow;
use crate::colors::SourceId;
use crate::colors::bus::ColorBus;
use crate::config::Config;
use crate::display::MonitorInfo;
use crate::display::layout::BarRect;
use crate::ui::hover::{HoverReader, Target};
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The windows of all sources, and what decides how long each lives.
///
/// Every source with a bars glow has its window all the time, hidden when there is nothing
/// to draw: eframe can create a window only while it handles an event of its own (a timer
/// wake of the hidden settings window, which is where the grace ends, is none), and a hidden
/// window costs a topmost one's direct flip nothing.
#[derive(Default)]
pub struct BarsGlows {
    /// One per source, in the order of the sources.
    windows: Vec<BarsGlowWindow>,
    /// When each source last had bars to draw (see `window_life`).
    seen: HashMap<SourceId, Instant>,
}

/// A window of one pass, in the order of `BarsGlows::windows`.
struct PlannedWindow {
    /// What `bars_now` gave in this pass.
    bars: Vec<BarRect>,
    shown: bool,
}

/// The windows of one pass as `BarsGlows::plan` decided them, before the bus knows who
/// reads the colors of the bars. Only `BarsGlows::set_readers` turns it into a plan that can
/// be shown.
pub struct BarsDraft {
    windows: Vec<PlannedWindow>,
    wake: Option<Duration>,
    /// Sources whose colors of edges have to wake the UI.
    readers: Vec<SourceId>,
}

/// The windows of one pass, ready to be shown.
pub struct BarsPlan {
    windows: Vec<PlannedWindow>,
    /// When to look again for a window that waits out its grace.
    pub wake: Option<Duration>,
}

impl BarsGlows {
    /// Makes the windows those of `sources` with `config`: kept for a source that stays, new
    /// for one that came; the window of a source that is gone is dropped, which closes it.
    /// Only when the config or the sources changed: the specs are rebuilt here, not in
    /// every pass.
    pub fn set_sources(&mut self, config: &Config, sources: &[MonitorInfo]) {
        let mut old: HashMap<SourceId, BarsGlowWindow> = self
            .windows
            .drain(..)
            .map(|window| (window.spec().source, window))
            .collect();
        self.windows = sources
            .iter()
            .map(|monitor| {
                let spec = BarsGlowSpec::new(monitor, config);
                match old.remove(&spec.source) {
                    Some(mut window) => {
                        window.set_spec(spec);
                        window
                    }
                    None => BarsGlowWindow::new(spec),
                }
            })
            .collect();
        let windows = &self.windows;
        self.seen
            .retain(|id, _| windows.iter().any(|w| w.spec().source == *id));
    }

    /// Decides which windows are shown in this pass.
    /// Reads the bus, does not change it: the readers it found are set by `set_readers`.
    pub fn plan(&mut self, bus: &ColorBus) -> BarsDraft {
        self.plan_at(bus, Instant::now())
    }

    /// `plan` at a given time, so that the grace can be tested.
    fn plan_at(&mut self, bus: &ColorBus, now: Instant) -> BarsDraft {
        let mut wake = None;
        let mut windows = Vec::with_capacity(self.windows.len());
        let mut readers = Vec::new();
        for window in &self.windows {
            let spec = window.spec();
            let id = spec.source;
            let bars = spec.bars_now(bus);
            let life = window_life(
                spec.has_colors(&bars, bus),
                self.seen.get(&id).copied(),
                now,
            );
            wake = [wake, life.wake_in].into_iter().flatten().min();
            match life.last_seen {
                Some(last) => self.seen.insert(id, last),
                None => self.seen.remove(&id),
            };
            // A bar without the colors of its edge yet has to wake the UI to get its window.
            if life.show || !bars.is_empty() {
                readers.push(id);
            }
            windows.push(PlannedWindow {
                bars,
                shown: life.show,
            });
        }
        BarsDraft {
            windows,
            wake,
            readers,
        }
    }

    /// Tells the bus the sources whose colors of edges wake the UI from now on, which is
    /// what shows their windows. Colors published before that woke nobody, and a still
    /// picture publishes no more: if a hidden window has them now, the plan asks to look
    /// again at once.
    pub fn set_readers(&self, draft: BarsDraft, bus: &ColorBus) -> BarsPlan {
        bus.set_bars_readers(draft.readers);
        let unseen = self
            .windows
            .iter()
            .zip(&draft.windows)
            .any(|(window, planned)| {
                !planned.shown && window.spec().has_colors(&planned.bars, bus)
            });
        BarsPlan {
            windows: draft.windows,
            wake: unseen.then_some(Duration::ZERO).or(draft.wake),
        }
    }

    /// Where the cursor matters for the bars of the shown windows.
    pub fn hover_targets<'a>(&'a self, plan: &'a BarsPlan) -> impl Iterator<Item = Target> + 'a {
        self.windows
            .iter()
            .zip(&plan.windows)
            .filter(|(_, planned)| planned.shown)
            .flat_map(|(window, planned)| window.spec().hover_targets(&planned.bars))
    }

    pub fn show(
        &self,
        ctx: &egui::Context,
        bus: &Arc<ColorBus>,
        plan: &BarsPlan,
        hover: &HoverReader,
    ) {
        debug_assert_eq!(self.windows.len(), plan.windows.len());
        for (window, planned) in self.windows.iter().zip(&plan.windows) {
            window.show(ctx, bus, hover, planned.shown, &planned.bars);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::ZoneKey;
    use crate::config::Edge;
    use crate::ui::glow::bars::life::BARS_GRACE;
    use crate::ui::glow::bars::test_support::{manual, monitor_at};
    use std::collections::HashSet;

    fn shown(plan: &BarsPlan) -> Vec<bool> {
        plan.windows.iter().map(|planned| planned.shown).collect()
    }

    fn top_colors(bus: &ColorBus, monitor: &MonitorInfo) {
        let source = SourceId::of(monitor);
        bus.publish(ZoneKey::Bars(source, Edge::Top), vec![[1.0; 3]]);
    }

    fn manual_config() -> Config {
        let mut config = Config::default();
        config.capture.black_bars = manual(10.0, 0.0);
        config
    }

    /// One pass as the app runs it: the sources (a no-op when they are the same), the plan,
    /// then its readers told to the bus.
    fn pass(
        glows: &mut BarsGlows,
        bus: &ColorBus,
        config: &Config,
        sources: &[MonitorInfo],
        now: Instant,
    ) -> BarsPlan {
        glows.set_sources(config, sources);
        let draft = glows.plan_at(bus, now);
        glows.set_readers(draft, bus)
    }

    fn sources_of(glows: &BarsGlows) -> Vec<SourceId> {
        glows.windows.iter().map(|w| w.spec().source).collect()
    }

    #[test]
    fn windows_follow_the_sources_and_keep_their_state() {
        let (a, b, c) = (monitor_at(-2560), monitor_at(0), monitor_at(2560));
        let config = manual_config();
        let mut glows = BarsGlows::default();
        glows.set_sources(&config, &[a.clone(), b.clone()]);
        let kept = glows.windows[1].identity();

        glows.set_sources(&config, &[b.clone(), c]);
        assert_eq!(sources_of(&glows)[0], SourceId::of(&b));
        assert_eq!(sources_of(&glows).len(), 2);
        // The window of `b` is the same one, moved to the front.
        assert_eq!(glows.windows[0].identity(), kept);

        // A new config reaches the windows that stay.
        let mut other = config.clone();
        other.bars_glow.opacity = 0.25;
        glows.set_sources(&other, std::slice::from_ref(&b));
        assert_eq!(glows.windows[0].spec().look.opacity, 0.25);
        assert_eq!(glows.windows[0].identity(), kept);
    }

    #[test]
    fn readers_are_sources_with_a_bar_or_a_shown_window() {
        let monitors = [monitor_at(-2560), monitor_at(0), monitor_at(2560)];
        let ids: Vec<_> = monitors.iter().map(SourceId::of).collect();
        let bus = ColorBus::new(|| {});
        let mut glows = BarsGlows::default();
        let t0 = Instant::now();

        // The manual bars are on every monitor; none has colors yet, so none is shown, but
        // all have to be told colors of their edges wake the UI.
        let plan = pass(&mut glows, &bus, &manual_config(), &monitors, t0);
        assert_eq!(shown(&plan), [false; 3]);
        assert_eq!(plan.wake, None);
        assert_eq!(
            bus.bars_readers(),
            ids.iter().copied().collect::<HashSet<_>>()
        );

        let plan = pass(&mut glows, &bus, &Config::default(), &monitors, t0);
        assert_eq!(shown(&plan), [false; 3]);
        assert_eq!(plan.wake, None);
        assert!(bus.bars_readers().is_empty());
    }

    #[test]
    fn a_source_with_colors_is_shown() {
        let monitors = [monitor_at(-2560), monitor_at(0), monitor_at(2560)];
        let bus = ColorBus::new(|| {});
        top_colors(&bus, &monitors[1]);
        let mut glows = BarsGlows::default();
        let plan = pass(
            &mut glows,
            &bus,
            &manual_config(),
            &monitors,
            Instant::now(),
        );
        assert_eq!(shown(&plan), [false, true, false]);
        assert_eq!(plan.wake, None);
    }

    #[test]
    fn planning_alone_leaves_the_readers_alone() {
        let monitor = monitor_at(0);
        let bus = ColorBus::new(|| {});
        let mut glows = BarsGlows::default();
        glows.set_sources(&manual_config(), std::slice::from_ref(&monitor));
        let draft = glows.plan_at(&bus, Instant::now());
        assert!(bus.bars_readers().is_empty());
        glows.set_readers(draft, &bus);
        assert_eq!(bus.bars_readers().len(), 1);
    }

    #[test]
    fn colors_that_came_before_the_readers_ask_for_a_new_look() {
        let monitor = monitor_at(0);
        let sources = std::slice::from_ref(&monitor);
        let bus = ColorBus::new(|| {});
        let mut glows = BarsGlows::default();
        let now = Instant::now();

        // Nothing came in between: nothing to look for again.
        let plan = pass(&mut glows, &bus, &manual_config(), sources, now);
        assert_eq!((shown(&plan), plan.wake), (vec![false], None));

        // The colors land after the plan saw none and before the readers were set: their
        // wake-up went to nobody, so the plan has to ask for one itself.
        let draft = glows.plan_at(&bus, now);
        top_colors(&bus, &monitor);
        let plan = glows.set_readers(draft, &bus);
        assert_eq!(shown(&plan), [false]);
        assert_eq!(plan.wake, Some(Duration::ZERO));
    }

    #[test]
    fn the_window_waits_out_the_grace_over_several_passes() {
        let monitor = monitor_at(0);
        let sources = std::slice::from_ref(&monitor);
        let config = manual_config();
        let bus = ColorBus::new(|| {});
        let mut glows = BarsGlows::default();
        let t0 = Instant::now();
        let secs = |s| t0 + Duration::from_secs(s);

        top_colors(&bus, &monitor);
        let plan = pass(&mut glows, &bus, &config, sources, t0);
        assert_eq!(shown(&plan), [true]);
        assert_eq!(plan.wake, None);

        bus.retain(|_| false);
        let plan = pass(&mut glows, &bus, &config, sources, secs(1));
        assert_eq!(shown(&plan), [true]);
        assert_eq!(
            plan.wake,
            Some(BARS_GRACE.saturating_sub(Duration::from_secs(1)))
        );

        let plan = pass(&mut glows, &bus, &config, sources, t0 + BARS_GRACE);
        assert_eq!(shown(&plan), [false]);
        assert_eq!(plan.wake, None);
        // Hidden, but the manual bars are still there to get colors for: still a reader.
        assert_eq!(bus.bars_readers().len(), 1);
    }

    #[test]
    fn the_smallest_wake_wins() {
        let (a, b) = (monitor_at(0), monitor_at(2560));
        let sources = [a.clone(), b.clone()];
        let config = manual_config();
        let bus = ColorBus::new(|| {});
        let mut glows = BarsGlows::default();
        let t0 = Instant::now();
        let secs = |s| t0 + Duration::from_secs(s);

        // A is seen at t0; at 1 s it has lost its colors and B has got its own (seen at 1 s).
        top_colors(&bus, &a);
        pass(&mut glows, &bus, &config, &sources, t0);
        bus.retain(|_| false);
        top_colors(&bus, &b);
        let plan = pass(&mut glows, &bus, &config, &sources, secs(1));
        assert_eq!(shown(&plan), [true, true]);
        assert_eq!(
            plan.wake,
            Some(BARS_GRACE.saturating_sub(Duration::from_secs(1)))
        );

        // At 2 s both wait: A has 1 s of the grace left, B has 2 s.
        bus.retain(|_| false);
        let plan = pass(&mut glows, &bus, &config, &sources, secs(2));
        assert_eq!(shown(&plan), [true, true]);
        assert_eq!(
            plan.wake,
            Some(BARS_GRACE.saturating_sub(Duration::from_secs(2)))
        );
    }

    #[test]
    fn a_removed_source_is_forgotten() {
        let monitor = monitor_at(0);
        let sources = std::slice::from_ref(&monitor);
        let config = manual_config();
        let bus = ColorBus::new(|| {});
        let mut glows = BarsGlows::default();
        let t0 = Instant::now();
        let secs = |s| t0 + Duration::from_secs(s);

        top_colors(&bus, &monitor);
        let plan = pass(&mut glows, &bus, &config, sources, t0);
        assert_eq!(shown(&plan), [true]);
        bus.retain(|_| false);

        let plan = pass(&mut glows, &bus, &config, &[], secs(1));
        assert!(shown(&plan).is_empty());
        assert!(bus.bars_readers().is_empty());

        // Back within the grace of the old time, but the grace went with the source.
        let plan = pass(&mut glows, &bus, &config, sources, secs(2));
        assert_eq!(shown(&plan), [false]);
        assert_eq!(plan.wake, None);
    }
}
