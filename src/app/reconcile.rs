//! What the outputs, the capture and the windows are worked out from, and what comes of it.
//! Worked out again only when an input changed: a pass of the UI for new colors only shows
//! the windows.

use crate::capture::{SourcePlan, add_bars_zones, plan_sources};
use crate::colors::{SourceId, ZoneKey};
use crate::config::Config;
use crate::display::MonitorInfo;
use crate::display::layout::{self, ResolvedOutput};

/// Everything the outputs, the capture plans and the specs of the windows depend on. An
/// input missed here is a change the app does not follow.
struct Inputs {
    config: Config,
    monitors: Vec<MonitorInfo>,
    paused: bool,
    /// `ColorBus::bars_version`: the zone previews show the bars the capture reports.
    bars_version: u64,
}

/// The inputs of the last time everything was worked out.
#[derive(Default)]
pub struct LastInputs(Option<Inputs>);

impl LastInputs {
    /// Whether these inputs differ from the last ones (the first ones always do); keeps
    /// them for the next time.
    pub fn changed(
        &mut self,
        config: &Config,
        monitors: &[MonitorInfo],
        paused: bool,
        bars_version: u64,
    ) -> bool {
        if let Some(last) = &self.0
            && last.config == *config
            && last.monitors == monitors
            && last.paused == paused
            && last.bars_version == bars_version
        {
            return false;
        }
        self.0 = Some(Inputs {
            config: config.clone(),
            monitors: monitors.to_vec(),
            paused,
            bars_version,
        });
        true
    }
}

/// What has to be captured and shown for a set of inputs.
#[derive(Default)]
pub struct Desired {
    /// Every output, also while paused: the settings list them.
    pub outputs: Vec<ResolvedOutput>,
    paused: bool,
    /// Monitors captured for the glow on their bars, not only for the outputs.
    pub bars_sources: Vec<MonitorInfo>,
    pub plans: Vec<SourcePlan>,
    /// `SourceId`s of `bars_sources`, and of the sources of the active outputs.
    bars_ids: Vec<SourceId>,
    output_sources: Vec<SourceId>,
}

impl Desired {
    pub fn new(config: &Config, monitors: &[MonitorInfo], paused: bool) -> Self {
        let outputs = layout::resolve(config, monitors);
        let active: &[ResolvedOutput] = if paused { &[] } else { &outputs };
        let capture = &config.capture;
        let mut plans = plan_sources(active, capture.target_fps, capture.sample_stride);
        let bars_sources = if paused {
            Vec::new()
        } else {
            layout::bars_sources(config, monitors, active)
        };
        add_bars_zones(&mut plans, &bars_sources, capture);
        let bars_ids = bars_sources.iter().map(SourceId::of).collect();
        let output_sources = active.iter().map(|o| SourceId::of(&o.source)).collect();
        Self {
            outputs,
            paused,
            bars_sources,
            plans,
            bars_ids,
            output_sources,
        }
    }

    /// The outputs that glow: none while paused.
    pub fn active(&self) -> &[ResolvedOutput] {
        if self.paused { &[] } else { &self.outputs }
    }

    /// Whether the bus keeps the colors of `key`.
    pub fn keeps(&self, key: ZoneKey) -> bool {
        match key {
            ZoneKey::Output(key) => self.active().iter().any(|o| o.key == key),
            ZoneKey::Bars(source, _) => self.bars_ids.contains(&source),
        }
    }

    /// Whether the bus keeps the bars reported for `source`.
    pub fn keeps_bars(&self, source: SourceId) -> bool {
        self.output_sources.contains(&source) || self.bars_ids.contains(&source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BlackBarsMode, Edge};
    use crate::display::test_support::{center_and_right, center_to_right};

    /// The center monitor captured for its output and, with Auto bars and the glow on
    /// them, for its bars as well.
    fn config_with_bars() -> Config {
        let mut config = center_to_right();
        config.capture.black_bars.mode = BlackBarsMode::Auto;
        config.bars_glow.enabled = true;
        config
    }

    #[test]
    fn only_changed_inputs_count_as_a_change() {
        let config = center_to_right();
        let monitors = center_and_right().to_vec();
        let mut last = LastInputs::default();
        assert!(
            last.changed(&config, &monitors, false, 0),
            "the first inputs"
        );
        assert!(
            !last.changed(&config, &monitors, false, 0),
            "the same again"
        );

        let mut other = config.clone();
        other.look.opacity -= 0.25;
        assert!(last.changed(&other, &monitors, false, 0), "config");
        assert!(last.changed(&config, &monitors[..1], false, 0), "monitors");
        assert!(last.changed(&config, &monitors[..1], true, 0), "pause");
        assert!(last.changed(&config, &monitors[..1], true, 1), "bars");
        assert!(
            !last.changed(&config, &monitors[..1], true, 1),
            "the same again"
        );
    }

    #[test]
    fn a_pause_keeps_the_outputs_but_captures_and_shows_nothing() {
        let config = config_with_bars();
        let monitors = center_and_right();
        let running = Desired::new(&config, &monitors, false);
        assert_eq!(running.active().len(), 1);
        assert_eq!(running.bars_sources.len(), 1);
        assert_eq!(running.plans.len(), 1);

        let paused = Desired::new(&config, &monitors, true);
        assert_eq!(paused.outputs, running.outputs);
        assert!(paused.active().is_empty());
        assert!(paused.bars_sources.is_empty());
        assert!(paused.plans.is_empty());
    }

    #[test]
    fn the_bus_keeps_what_is_captured() {
        let config = config_with_bars();
        let monitors = center_and_right();
        let [center, right] = &monitors;
        let (center, right) = (SourceId::of(center), SourceId::of(right));
        let desired = Desired::new(&config, &monitors, false);
        let output = desired.outputs[0].key;

        assert!(desired.keeps(ZoneKey::Output(output)));
        assert!(!desired.keeps(ZoneKey::Output(crate::config::OutputKey(output.0 ^ 1))));
        assert!(desired.keeps(ZoneKey::Bars(center, Edge::Top)));
        assert!(!desired.keeps(ZoneKey::Bars(right, Edge::Top)));
        assert!(desired.keeps_bars(center));
        assert!(!desired.keeps_bars(right));

        let paused = Desired::new(&config, &monitors, true);
        assert!(!paused.keeps(ZoneKey::Output(output)));
        assert!(!paused.keeps(ZoneKey::Bars(center, Edge::Top)));
        assert!(!paused.keeps_bars(center));
    }
}
