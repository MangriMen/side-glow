//! What one window of the bars glow draws, taken from the config and the monitor.

use crate::colors::bus::ColorBus;
use crate::colors::{SourceId, ZoneKey};
use crate::config::{BlackBarsConfig, Config, Cutout, Edge};
use crate::display::layout::{BarRect, bar_rects};
use crate::display::{MonitorInfo, PxRect};
use crate::ui::glow::look::GlowLook;
use crate::ui::hover::Target;
use std::hash::{Hash, Hasher};

/// Everything needed to draw one window of the bars glow.
#[derive(Clone, Debug, PartialEq)]
pub struct BarsGlowSpec {
    pub source: SourceId,
    pub title: String,
    /// The source monitor.
    pub rect: PxRect,
    pub scale: f32,
    pub bars: BlackBarsConfig,
    /// With `fade_on_hover`, a bar's glow fades out while the cursor is on that bar.
    pub look: GlowLook,
    /// Where the glow is not drawn; `None` when that is off.
    pub cutout: Option<Cutout>,
}

impl BarsGlowSpec {
    pub fn new(monitor: &MonitorInfo, config: &Config) -> Self {
        let source = SourceId::of(monitor);
        Self {
            source,
            title: format!("SideGlow bars {:016x}", source.raw()),
            rect: monitor.rect,
            scale: monitor.scale,
            bars: config.capture.black_bars.clone(),
            look: GlowLook {
                opacity: config.bars_glow.opacity,
                fade_on_hover: config.bars_glow.fade_on_hover,
                ..GlowLook::of(&config.look, config.capture.target_fps)
            },
            cutout: config.bars_glow.active_cutout(),
        }
    }

    /// The bars of the monitor now, as far as they are known.
    pub fn bars_now(&self, bus: &ColorBus) -> Vec<BarRect> {
        let size = self.rect.size_u32();
        bar_rects(size, bus.source_insets(self.source, &self.bars, size))
    }

    /// Whether there is anything to draw on `bars` (what `bars_now` gave): a bar with the
    /// colors of its edge.
    pub fn has_colors(&self, bars: &[BarRect], bus: &ColorBus) -> bool {
        bars.iter()
            .any(|bar| bus.latest(ZoneKey::Bars(self.source, bar.edge)).is_some())
    }

    /// `bars` (what `bars_now` gave) for the cursor watcher, in desktop pixels; none unless
    /// a bar fades under the cursor.
    pub fn hover_targets<'a>(&'a self, bars: &'a [BarRect]) -> impl Iterator<Item = Target> + 'a {
        let bars = if self.look.fade_on_hover { bars } else { &[] };
        bars.iter().map(|bar| {
            let rect = bar.rect.translated(self.rect.left, self.rect.top);
            (hover_key(self.source, bar.edge), rect)
        })
    }
}

/// Key of one bar for the cursor watcher; it shares the key space of the outputs, which are
/// hashes as well.
pub(super) fn hover_key(source: SourceId, edge: Edge) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("sideglow-bar-hover", source, edge).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::bus::SourceBars;
    use crate::config::GlowMode;
    use crate::display::layout::Insets;
    use crate::display::test_support::Change;
    use crate::ui::glow::bars::test_support::{manual, monitor_at, spec_for};

    fn has_bars(spec: &BarsGlowSpec, bus: &ColorBus) -> bool {
        spec.has_colors(&spec.bars_now(bus), bus)
    }

    fn hover_targets(spec: &BarsGlowSpec, bus: &ColorBus) -> Vec<Target> {
        spec.hover_targets(&spec.bars_now(bus)).collect()
    }

    #[test]
    fn nothing_to_draw_until_the_edges_have_colors() {
        let monitor = monitor_at(-2560);
        let spec = spec_for(&monitor, manual(10.0, 0.0));
        let bus = ColorBus::new(|| {});
        // The bars are known (manual), their colors are not.
        assert_eq!(spec.bars_now(&bus).len(), 2);
        assert!(!has_bars(&spec, &bus));

        bus.publish(ZoneKey::Bars(spec.source, Edge::Left), vec![[1.0; 3]]);
        // The left edge has colors, but there is no left bar.
        assert!(!has_bars(&spec, &bus));
        bus.publish(ZoneKey::Bars(spec.source, Edge::Top), vec![[1.0; 3]]);
        assert!(has_bars(&spec, &bus));
    }

    #[test]
    fn no_bars_when_they_are_off() {
        let monitor = monitor_at(0);
        let spec = spec_for(&monitor, BlackBarsConfig::default());
        let bus = ColorBus::new(|| {});
        // A report from the capture is ignored with the bars off.
        bus.publish_bars(
            spec.source,
            SourceBars {
                insets: Insets::symmetric(100, 0),
                frame: monitor.rect.size_u32(),
            },
        );
        assert!(spec.bars_now(&bus).is_empty());
    }

    #[test]
    fn the_cursor_targets_are_the_bars_in_desktop_pixels() {
        let monitor = monitor_at(-2560);
        let spec = spec_for(&monitor, manual(10.0, 0.0));
        let bus = ColorBus::new(|| {});
        let targets = hover_targets(&spec, &bus);
        assert_eq!(targets.len(), 2);
        let (_, top) = targets[0];
        assert_eq!((top.left, top.top, top.right), (-2560, 0, 0));
        let keys: std::collections::HashSet<u64> = targets.iter().map(|t| t.0).collect();
        assert_eq!(keys.len(), 2);

        let mut off = spec;
        off.look.fade_on_hover = false;
        assert!(hover_targets(&off, &bus).is_empty());
    }

    #[test]
    fn bars_of_different_sources_have_different_cursor_keys() {
        let (a, b) = (SourceId::test(1), SourceId::test(2));
        assert_ne!(hover_key(a, Edge::Top), hover_key(b, Edge::Top));
        assert_ne!(hover_key(a, Edge::Top), hover_key(a, Edge::Bottom));
    }

    #[test]
    fn the_cutout_is_in_the_spec_only_when_enabled() {
        let monitor = monitor_at(0);
        let mut config = Config::default();
        config.bars_glow.cutout = Cutout {
            x0: 20.0,
            y0: 90.0,
            x1: 80.0,
            y1: 99.0,
        };
        let off = BarsGlowSpec::new(&monitor, &config);
        assert_eq!(off.cutout, None);
        config.bars_glow.cutout_enabled = true;
        let on = BarsGlowSpec::new(&monitor, &config);
        assert_eq!(on.cutout, Some(config.bars_glow.cutout));
        assert_ne!(on, off);

        // A broken value from the UI is made valid for the drawing.
        config.bars_glow.cutout.x0 = f32::NAN;
        let fixed = BarsGlowSpec::new(&monitor, &config);
        assert_eq!(fixed.cutout, Some(Cutout::default()));
    }

    #[test]
    fn a_cutout_does_not_change_whether_there_are_bars() {
        let monitor = monitor_at(0);
        let bus = ColorBus::new(|| {});
        let mut config = Config::default();
        config.capture.black_bars = manual(10.0, 0.0);
        let plain = BarsGlowSpec::new(&monitor, &config);
        bus.publish(ZoneKey::Bars(plain.source, Edge::Top), vec![[1.0; 3]]);
        config.bars_glow.cutout_enabled = true;
        let cut = BarsGlowSpec::new(&monitor, &config);
        assert_eq!(has_bars(&cut, &bus), has_bars(&plain, &bus));
        assert_eq!(hover_targets(&cut, &bus), hover_targets(&plain, &bus));
    }

    /// The spec of one monitor after `change` to the default config (30 fps).
    fn spec_after(change: impl Fn(&mut Config)) -> BarsGlowSpec {
        let mut config = Config::default();
        change(&mut config);
        BarsGlowSpec::new(&monitor_at(0), &config)
    }

    #[test]
    fn the_spec_is_the_same_for_the_same_config() {
        assert_eq!(spec_after(|_| {}), spec_after(|_| {}));
    }

    #[test]
    fn what_the_drawing_depends_on_changes_the_spec() {
        // Every one of these has to reach the window; a missed one is a setting that does
        // nothing until the window is rebuilt.
        let changes: Vec<Change> = vec![
            ("bars mode", |c| {
                c.capture.black_bars.mode = crate::config::BlackBarsMode::Auto;
            }),
            ("bars threshold", |c| c.capture.black_bars.threshold += 1),
            ("manual bars", |c| c.capture.black_bars.manual.top = 10.0),
            ("opacity of the bars glow", |c| c.bars_glow.opacity -= 0.25),
            ("black transparent", |c| {
                c.look.black_transparent = !c.look.black_transparent;
            }),
            ("brightness", |c| c.look.brightness += 0.25),
            ("saturation", |c| c.look.saturation += 0.25),
            ("smoothing", |c| c.look.smoothing_ms += 100.0),
            // 30 and 60 fps are both capped at 60 for the animation, so go below.
            ("animation frame", |c| c.capture.target_fps = 10),
            ("fade on hover of the bars glow", |c| {
                c.bars_glow.fade_on_hover = !c.bars_glow.fade_on_hover;
            }),
            ("fade time", |c| c.look.fade_ms += 100.0),
            ("cutout switched on", |c| c.bars_glow.cutout_enabled = true),
        ];
        let base = spec_after(|_| {});
        for (name, change) in changes {
            assert_ne!(spec_after(change), base, "{name}");
        }
    }

    #[test]
    fn a_changed_cutout_changes_the_spec_only_while_it_is_on() {
        let set = |c: &mut Config, x0: f32| {
            c.bars_glow.cutout = Cutout {
                x0,
                y0: 90.0,
                x1: 80.0,
                y1: 99.0,
            };
        };
        let on = |x0: f32| {
            spec_after(|c| {
                c.bars_glow.cutout_enabled = true;
                set(c, x0);
            })
        };
        assert_ne!(on(20.0), on(30.0));
        // Remembered while off, but not drawn, so not a reason to touch the window.
        let off = |x0: f32| spec_after(|c| set(c, x0));
        assert_eq!(off(20.0), off(30.0));
        assert_eq!(off(20.0), spec_after(|_| {}));
    }

    #[test]
    fn a_different_monitor_is_a_different_spec() {
        let config = Config::default();
        let at_zero = BarsGlowSpec::new(&monitor_at(0), &config);
        assert_ne!(at_zero, BarsGlowSpec::new(&monitor_at(2560), &config));
        let mut scaled = monitor_at(0);
        scaled.scale = 1.5;
        assert_ne!(at_zero, BarsGlowSpec::new(&scaled, &config));
    }

    #[test]
    fn what_the_drawing_does_not_depend_on_leaves_the_spec_alone() {
        let changes: Vec<Change> = vec![
            ("opacity of the glow", |c| c.look.opacity -= 0.25),
            ("glow spread", |c| c.look.glow_spread += 0.1),
            ("backing", |c| {
                c.look.backing = match c.look.backing {
                    GlowMode::Overlay => GlowMode::Dedicated,
                    GlowMode::Dedicated => GlowMode::Overlay,
                };
            }),
            ("fade on hover of the glow", |c| {
                c.look.fade_on_hover = !c.look.fade_on_hover;
            }),
            ("segments", |c| c.capture.segments += 1),
            ("zone depth", |c| c.capture.zone_depth_px += 1),
            ("sample stride", |c| c.capture.sample_stride += 1),
            ("bars glow enabled", |c| {
                c.bars_glow.enabled = !c.bars_glow.enabled;
            }),
            ("hide from capture", |c| {
                c.hide_from_capture = !c.hide_from_capture;
            }),
            ("hide preview from capture", |c| {
                c.hide_preview_from_capture = !c.hide_preview_from_capture;
            }),
            ("zone preview", |c| {
                c.show_zone_preview = !c.show_zone_preview;
            }),
            // Both are capped at 60 for the animation.
            ("fps above the animation cap", |c| c.capture.target_fps = 60),
        ];
        let base = spec_after(|_| {});
        for (name, change) in changes {
            assert_eq!(spec_after(change), base, "{name}");
        }
    }
}
