//! Which windows exist and are shown in a pass, and which sources' colors wake the UI.

use super::life::window_life;
use super::spec::BarsGlowSpec;
use super::window::BarsGlowWindow;
use crate::colors::SourceId;
use crate::colors::bus::ColorBus;
use crate::config::Config;
use crate::display::MonitorInfo;
use crate::ui::hover::{HoverReader, Target};
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The windows of all sources, and what decides how long each lives.
#[derive(Default)]
pub struct BarsGlows {
    windows: HashMap<SourceId, BarsGlowWindow>,
    /// When each source last had bars to draw (see `window_life`).
    seen: HashMap<SourceId, Instant>,
}

/// A window of one pass.
struct PlannedWindow {
    spec: BarsGlowSpec,
    window: Option<BarsGlowWindow>,
    shown: bool,
}

/// The windows of one pass as `BarsGlows::plan` decided them, before the bus knows who
/// reads the colors of the bars. Only `set_readers` turns it into a plan that can be shown.
pub struct BarsDraft {
    windows: Vec<PlannedWindow>,
    wake: Option<Duration>,
    /// Sources whose colors of edges have to wake the UI.
    readers: Vec<SourceId>,
}

impl BarsDraft {
    /// Tells the bus the sources whose colors of edges wake the UI from now on, which is
    /// what shows their windows. Colors published before that woke nobody, and a still
    /// picture publishes no more: if a hidden window has them now, the plan asks to look
    /// again at once.
    pub fn set_readers(self, bus: &ColorBus) -> BarsPlan {
        bus.set_bars_readers(self.readers);
        let unseen = self
            .windows
            .iter()
            .any(|planned| !planned.shown && planned.spec.has_bars(bus));
        BarsPlan {
            windows: self.windows,
            wake: if unseen {
                Some(Duration::ZERO)
            } else {
                self.wake
            },
        }
    }
}

/// The windows of one pass, ready to be shown.
pub struct BarsPlan {
    windows: Vec<PlannedWindow>,
    /// When to look again for a window that waits out its grace.
    pub wake: Option<Duration>,
}

impl BarsPlan {
    /// Where the cursor matters for the bars of the shown windows.
    pub fn hover_targets(&self, bus: &ColorBus) -> Vec<Target> {
        self.windows
            .iter()
            .filter(|planned| planned.shown)
            .flat_map(|planned| planned.spec.hover_targets(bus))
            .collect()
    }
}

impl BarsGlows {
    /// Decides which sources are shown in this pass. Every source with a bars glow has its
    /// window all the time, hidden when there is nothing to draw: eframe can create a window
    /// only while it handles an event of its own (a timer wake of the hidden settings
    /// window, which is where the grace ends, is none), and a hidden window costs a
    /// topmost one's direct flip nothing.
    /// Reads the bus, does not change it: the readers it found are set by
    /// `BarsDraft::set_readers`.
    pub fn plan(&mut self, bus: &ColorBus, config: &Config, sources: &[MonitorInfo]) -> BarsDraft {
        self.plan_at(bus, config, sources, Instant::now())
    }

    /// `plan` at a given time, so that the grace can be tested.
    fn plan_at(
        &mut self,
        bus: &ColorBus,
        config: &Config,
        sources: &[MonitorInfo],
        now: Instant,
    ) -> BarsDraft {
        let mut seen = HashMap::new();
        let mut wake = None;
        let mut windows = Vec::new();
        let mut readers = Vec::new();
        for monitor in sources {
            let spec = BarsGlowSpec::new(monitor, config);
            let id = spec.source;
            let life = window_life(spec.has_bars(bus), self.seen.get(&id).copied(), now);
            wake = [wake, life.wake_in].into_iter().flatten().min();
            if let Some(last) = life.last_seen {
                seen.insert(id, last);
            }
            // A bar without the colors of its edge yet has to wake the UI to get its window.
            if life.show || !spec.bars_now(bus).is_empty() {
                readers.push(id);
            }
            windows.push(PlannedWindow {
                window: self.windows.remove(&id),
                shown: life.show,
                spec,
            });
        }
        // Whatever is left belongs to a source that is gone; dropped, the window closes.
        self.windows.clear();
        self.seen = seen;
        BarsDraft {
            windows,
            wake,
            readers,
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        bus: &Arc<ColorBus>,
        plan: BarsPlan,
        hover: &HoverReader,
    ) {
        for planned in plan.windows {
            let id = planned.spec.source;
            let window = match planned.window {
                Some(mut window) => {
                    window.set_spec(planned.spec);
                    window
                }
                None => BarsGlowWindow::new(planned.spec),
            };
            window.show(ctx, bus, hover, planned.shown);
            self.windows.insert(id, window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::life::BARS_GRACE;
    use super::*;
    use crate::colors::ZoneKey;
    use crate::config::Edge;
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

    /// One pass as the app runs it: the plan, then its readers told to the bus.
    fn pass(
        glows: &mut BarsGlows,
        bus: &ColorBus,
        config: &Config,
        sources: &[MonitorInfo],
        now: Instant,
    ) -> BarsPlan {
        glows.plan_at(bus, config, sources, now).set_readers(bus)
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
        let draft = BarsGlows::default().plan_at(
            &bus,
            &manual_config(),
            std::slice::from_ref(&monitor),
            Instant::now(),
        );
        assert!(bus.bars_readers().is_empty());
        draft.set_readers(&bus);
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
        let draft = glows.plan_at(&bus, &manual_config(), sources, now);
        top_colors(&bus, &monitor);
        let plan = draft.set_readers(&bus);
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
