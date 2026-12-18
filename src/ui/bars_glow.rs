//! The glow on the black bars of a source monitor: one borderless window over the whole
//! monitor that continues the picture into its bars. It is never captured (see
//! `CaptureExclusion::Required`), so detecting the bars does not see it.

use super::geometry::{cutout_in_window, rect_in_window};
use super::glow::fade::{Fade, FadeStep};
use super::glow::look::{GlowColors, GlowLook};
use super::glow::repaint::Repaint;
use super::glow_mesh::{MeshShape, glow_mesh};
use super::hover::{HoverReader, Target};
use super::overlay::{CaptureExclusion, OverlayState, overlay_builder};
use crate::colors::bus::ColorBus;
use crate::colors::{SourceId, ZoneKey};
use crate::config::{BlackBarsConfig, Config, Cutout, Edge, GlowMode};
use crate::display::layout::{BarRect, bar_rects};
use crate::display::{MonitorInfo, PxRect};
use eframe::egui::{self, Shape, ViewportId};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the window stays shown after the last bar went (the bars of Auto blink while
/// the picture fades through black). Then it is hidden, not closed (see `BarsGlows::plan`):
/// a topmost window that stays shown costs a game or a player below it its direct flip.
pub const BARS_GRACE: Duration = Duration::from_secs(3);

/// Whether the window of a source is shown, given whether it has anything to draw and when
/// it had last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Life {
    pub last_seen: Option<Instant>,
    pub show: bool,
    /// When to look again if the window is only waiting out the grace.
    pub wake_in: Option<Duration>,
}

pub fn window_life(has_bars: bool, last_seen: Option<Instant>, now: Instant) -> Life {
    if has_bars {
        return Life {
            last_seen: Some(now),
            show: true,
            wake_in: None,
        };
    }
    let left = last_seen.map(|seen| BARS_GRACE.saturating_sub(now.saturating_duration_since(seen)));
    match left.filter(|left| !left.is_zero()) {
        Some(left) => Life {
            last_seen,
            show: true,
            wake_in: Some(left),
        },
        _ => Life {
            last_seen: None,
            show: false,
            wake_in: None,
        },
    }
}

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

    /// Whether there is anything to draw: a bar, with the colors of its edge.
    pub fn has_bars(&self, bus: &ColorBus) -> bool {
        self.bars_now(bus)
            .iter()
            .any(|bar| bus.latest(ZoneKey::Bars(self.source, bar.edge)).is_some())
    }

    /// The bars for the cursor watcher (when a bar fades): in desktop pixels.
    pub fn hover_targets(&self, bus: &ColorBus) -> Vec<Target> {
        if !self.look.fade_on_hover {
            return Vec::new();
        }
        self.bars_now(bus)
            .iter()
            .map(|bar| {
                let r = bar.rect;
                let rect = PxRect {
                    left: self.rect.left + r.left,
                    top: self.rect.top + r.top,
                    right: self.rect.left + r.right,
                    bottom: self.rect.top + r.bottom,
                };
                (hover_key(self.source, bar.edge), rect)
            })
            .collect()
    }
}

/// Key of one bar for the cursor watcher; it shares the key space of the outputs, which are
/// hashes as well.
fn hover_key(source: SourceId, edge: Edge) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("sideglow-bar-hover", source, edge).hash(&mut hasher);
    hasher.finish()
}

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

/// Each bar fades on its own: the cursor is on one bar at a time.
#[derive(Default)]
struct EdgeState {
    colors: GlowColors,
    fade: Fade,
}

#[derive(Default)]
struct BarsState {
    overlay: OverlayState,
    edges: [EdgeState; 4],
}

/// A new window starts hidden and is excluded from the capture before it is shown.
pub struct BarsGlowWindow {
    spec: Arc<BarsGlowSpec>,
    state: Arc<Mutex<BarsState>>,
}

impl BarsGlowWindow {
    pub fn new(spec: BarsGlowSpec) -> Self {
        Self {
            spec: Arc::new(spec),
            state: Arc::default(),
        }
    }

    /// Replaces the spec. The window is drawn in this pass anyway; no wake-up of the
    /// viewport (see `ColorBus::publish`).
    pub fn set_spec(&mut self, spec: BarsGlowSpec) {
        if *self.spec != spec {
            self.spec = Arc::new(spec);
        }
    }

    /// An immediate viewport, as `GlowWindow::show` (same workaround).
    pub fn show(
        &self,
        ctx: &egui::Context,
        bus: &Arc<ColorBus>,
        hover: &HoverReader,
        visible: bool,
    ) {
        let spec = self.spec.clone();
        let state = self.state.clone();
        let bus = bus.clone();
        let hover = hover.clone();
        let builder = overlay_builder(&spec.title, spec.rect, spec.scale, true);
        let id = ViewportId::from_hash_of(("sideglow-bars", spec.source.raw()));
        ctx.show_viewport_immediate(id, builder, move |ui, _| {
            render(ui, &spec, &mut state.lock(), &bus, &hover, visible);
        });
    }
}

fn render(
    ui: &egui::Ui,
    spec: &BarsGlowSpec,
    state: &mut BarsState,
    bus: &ColorBus,
    hover: &HoverReader,
    visible: bool,
) {
    let ctx = ui.ctx().clone();
    state.overlay.set_suspended(!visible);
    // Click-through, and not to take the focus of a player when it appears.
    state.overlay.update(
        &ctx,
        &spec.title,
        spec.rect,
        CaptureExclusion::Required,
        true,
        true,
    );

    if !visible {
        // Nothing is kept: what was smoothed is stale by the time the window is back.
        state.edges = Default::default();
        return;
    }

    let now = ctx.input(|i| i.time);
    let window = ui.max_rect();
    let bars = spec.bars_now(bus);
    let (mut animating, mut fading) = (false, false);

    for edge in Edge::ALL {
        let edge_state = &mut state.edges[edge.index()];
        // No bar, or no colors of its edge yet (`None`: a still screen sends none): nothing
        // to draw, and what was smoothed is stale by the time it comes back.
        let drawn = bars
            .iter()
            .find(|b| b.edge == edge)
            .zip(bus.latest(ZoneKey::Bars(spec.source, edge)))
            .filter(|(_, colors)| !colors.is_empty());
        let Some((bar, colors)) = drawn else {
            *edge_state = EdgeState::default();
            continue;
        };

        animating |= edge_state.colors.step(&colors, &spec.look, now);

        let hovered = spec.look.fade_on_hover && hover.is_hovered(hover_key(spec.source, edge));
        let FadeStep {
            fade,
            fading: edge_fading,
        } = edge_state.fade.step(now, hovered, spec.look.fade_ms);
        fading |= edge_fading;
        if fade <= 0.0 {
            continue;
        }

        let shape = MeshShape {
            rect: rect_in_window(window, spec.rect.size_u32(), bar.rect),
            anchor: edge.opposite(),
            along: bar.along,
            spread: None,
            hole: spec.cutout.map(|c| cutout_in_window(window, c)),
        };
        let look = spec.look.mesh(GlowMode::Overlay, fade);
        let mesh = glow_mesh(&shape, edge_state.colors.colors(), &look);
        // A cutout over the whole bar leaves no triangles (the vertices stay).
        if !mesh.indices.is_empty() {
            ui.painter().add(Shape::mesh(mesh));
        }
    }

    Repaint::after_frame(fading, animating, spec.look.animation_frame).request(&ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::bus::SourceBars;
    use crate::display::MonitorInfo;
    use crate::display::layout::Insets;
    use crate::display::test_support::Change;
    use eframe::egui::Rect;
    use std::collections::HashSet;

    #[test]
    fn the_window_stays_for_the_grace_after_the_last_bar() {
        let t0 = Instant::now();
        let secs = |s| t0 + Duration::from_secs(s);

        let shown = window_life(true, None, t0);
        assert!(shown.show && shown.wake_in.is_none());
        assert_eq!(shown.last_seen, Some(t0));

        let waiting = window_life(false, shown.last_seen, secs(1));
        assert!(waiting.show);
        assert_eq!(
            waiting.wake_in,
            Some(BARS_GRACE.saturating_sub(Duration::from_secs(1)))
        );
        // Waiting does not move the time the bars were last seen.
        assert_eq!(waiting.last_seen, Some(t0));

        let gone = window_life(false, waiting.last_seen, t0 + BARS_GRACE);
        assert!(!gone.show && gone.last_seen.is_none() && gone.wake_in.is_none());

        // Bars back during the grace: the window never went.
        assert!(window_life(true, waiting.last_seen, secs(2)).show);
        // Never had bars: nothing shown, nothing to wait for.
        assert_eq!(
            window_life(false, None, t0),
            Life {
                last_seen: None,
                show: false,
                wake_in: None
            }
        );
    }

    fn monitor_at(left: i32) -> MonitorInfo {
        use crate::config::MonitorId;
        MonitorInfo {
            id: MonitorId {
                device_path: format!("path-{left}"),
                device_name: format!(r"\\.\DISPLAY{left}"),
                name: format!("M{left}"),
            },
            handle: left as isize + 1,
            rect: PxRect::new(left, 0, 2560, 1440),
            scale: 1.0,
            is_primary: false,
        }
    }

    fn spec_for(monitor: &MonitorInfo, bars: BlackBarsConfig) -> BarsGlowSpec {
        let mut config = Config::default();
        config.capture.black_bars = bars;
        BarsGlowSpec::new(monitor, &config)
    }

    fn manual(top: f32, left: f32) -> BlackBarsConfig {
        let mut bars = BlackBarsConfig {
            mode: crate::config::BlackBarsMode::Manual,
            ..Default::default()
        };
        bars.manual.top = top;
        bars.manual.bottom = top;
        bars.manual.left = left;
        bars.manual.right = left;
        bars
    }

    #[test]
    fn nothing_to_draw_until_the_edges_have_colors() {
        let monitor = monitor_at(-2560);
        let spec = spec_for(&monitor, manual(10.0, 0.0));
        let bus = ColorBus::new(|| {});
        // The bars are known (manual), their colors are not.
        assert_eq!(spec.bars_now(&bus).len(), 2);
        assert!(!spec.has_bars(&bus));

        bus.publish(ZoneKey::Bars(spec.source, Edge::Left), vec![[1.0; 3]]);
        // The left edge has colors, but there is no left bar.
        assert!(!spec.has_bars(&bus));
        bus.publish(ZoneKey::Bars(spec.source, Edge::Top), vec![[1.0; 3]]);
        assert!(spec.has_bars(&bus));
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
        let targets = spec.hover_targets(&bus);
        assert_eq!(targets.len(), 2);
        let (_, top) = targets[0];
        assert_eq!((top.left, top.top, top.right), (-2560, 0, 0));
        let keys: std::collections::HashSet<u64> = targets.iter().map(|t| t.0).collect();
        assert_eq!(keys.len(), 2);

        let mut off = spec;
        off.look.fade_on_hover = false;
        assert!(off.hover_targets(&bus).is_empty());
    }

    #[test]
    fn bars_of_different_sources_have_different_cursor_keys() {
        let (a, b) = (SourceId::test(1), SourceId::test(2));
        assert_ne!(hover_key(a, Edge::Top), hover_key(b, Edge::Top));
        assert_ne!(hover_key(a, Edge::Top), hover_key(a, Edge::Bottom));
    }

    #[test]
    fn a_bar_lands_in_the_window_whatever_its_scale() {
        // The same bar (the top 100 px of a 2000x1000 monitor) in a window of 1600x800
        // points (125%) and of 2000x1000 (100%): the same fractions.
        let bar = PxRect {
            left: 0,
            top: 0,
            right: 2000,
            bottom: 100,
        };
        let at = |w: f32, h: f32| {
            rect_in_window(
                Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, h)),
                (2000, 1000),
                bar,
            )
        };
        assert_eq!(at(1600.0, 800.0).max, egui::pos2(1600.0, 80.0));
        assert_eq!(at(2000.0, 1000.0).max, egui::pos2(2000.0, 100.0));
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
        assert_eq!(cut.has_bars(&bus), plain.has_bars(&bus));
        assert_eq!(cut.hover_targets(&bus), plain.hover_targets(&bus));
    }

    #[test]
    fn a_cutout_lands_in_the_window_whatever_its_scale() {
        let cutout = Cutout {
            x0: 10.0,
            y0: 80.0,
            x1: 60.0,
            y1: 100.0,
        };
        let at = |w: f32, h: f32| {
            cutout_in_window(
                Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, h)),
                cutout,
            )
        };
        let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 1e-2;
        assert!(near(at(1600.0, 800.0).min, egui::pos2(160.0, 640.0)));
        assert!(near(at(1600.0, 800.0).max, egui::pos2(960.0, 800.0)));
        assert!(near(at(2000.0, 1000.0).max, egui::pos2(1200.0, 1000.0)));
    }

    #[test]
    fn a_new_window_starts_with_nothing_drawn() {
        let monitor = monitor_at(0);
        let window = BarsGlowWindow::new(spec_for(&monitor, manual(10.0, 0.0)));
        let state = window.state.lock();
        assert!(state.edges.iter().all(|e| e.fade == Fade::default()));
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
