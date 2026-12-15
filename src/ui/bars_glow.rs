//! The glow on the black bars of a source monitor: one borderless window over the whole
//! monitor that continues the picture into its bars. It is never captured (see
//! `OverlayKind::BarsGlow`), so detecting the bars does not see it.

use super::glow_mesh::{MeshLook, MeshShape, glow_mesh};
use super::glow_window::{FADE_MAX_STEP_SECS, animation_frame, eased, fade_step};
use super::hover::{HoverReader, Target};
use super::overlay::{OverlayKind, OverlayState, overlay_builder};
use crate::config::{BlackBarsConfig, Config, Cutout, Edge, GlowMode};
use crate::display::layout::{BarRect, Insets, bar_rects, source_insets};
use crate::display::{MonitorInfo, PxRect};
use crate::glow::bus::ColorBus;
use crate::glow::color::adjust;
use crate::glow::smoothing::Smoother;
use crate::glow::{Rgb, SourceId, ZoneKey, bars_viewport_id};
use eframe::egui::{self, Rect, Shape};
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
    let waited = last_seen.map(|seen| now.saturating_duration_since(seen));
    match waited {
        Some(waited) if waited < BARS_GRACE => Life {
            last_seen,
            show: true,
            wake_in: Some(BARS_GRACE - waited),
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
    pub opacity: f32,
    pub black_transparent: bool,
    pub brightness: f32,
    pub saturation: f32,
    pub smoothing_ms: f32,
    pub animation_frame: Duration,
    /// A bar's glow fades out while the cursor is on that bar.
    pub fade_on_hover: bool,
    pub fade_ms: f32,
    /// Where the glow is not drawn; `None` when that is off.
    pub cutout: Option<Cutout>,
}

impl BarsGlowSpec {
    pub fn new(monitor: &MonitorInfo, config: &Config) -> Self {
        let source = SourceId::of(monitor);
        let look = &config.look;
        Self {
            source,
            title: format!("SideGlow bars {:016x}", source.raw()),
            rect: monitor.rect,
            scale: monitor.scale,
            bars: config.capture.black_bars.clone(),
            opacity: config.bars_glow.opacity,
            black_transparent: look.black_transparent,
            brightness: look.brightness,
            saturation: look.saturation,
            smoothing_ms: look.smoothing_ms,
            animation_frame: animation_frame(config.capture.target_fps),
            fade_on_hover: config.bars_glow.fade_on_hover,
            fade_ms: look.fade_ms,
            cutout: config
                .bars_glow
                .cutout_enabled
                .then(|| config.bars_glow.cutout.normalized()),
        }
    }

    fn size(&self) -> (u32, u32) {
        (
            self.rect.width().max(0) as u32,
            self.rect.height().max(0) as u32,
        )
    }

    /// The bars of the monitor now, as far as they are known.
    pub fn bars_now(&self, bus: &ColorBus) -> Vec<BarRect> {
        let reported = bus.bars(self.source).map(|b| (b.insets, b.frame));
        let insets: Insets = source_insets(&self.bars, self.size(), reported);
        bar_rects(self.size(), insets)
    }

    /// Whether there is anything to draw: a bar, with the colors of its edge.
    pub fn has_bars(&self, bus: &ColorBus) -> bool {
        self.bars_now(bus)
            .iter()
            .any(|bar| bus.latest(ZoneKey::Bars(self.source, bar.edge)).is_some())
    }

    /// The bars for the cursor watcher (when a bar fades): in desktop pixels.
    pub fn hover_targets(&self, bus: &ColorBus) -> Vec<Target> {
        if !self.fade_on_hover {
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

fn edge_index(edge: Edge) -> usize {
    Edge::ALL
        .iter()
        .position(|&e| e == edge)
        .expect("every edge is in ALL")
}

/// A bar given in pixels of the monitor, in the points of the window (`window` is all of it,
/// whatever the scale of the window is now).
fn to_points(window: Rect, size: (u32, u32), bar: PxRect) -> Rect {
    let sx = window.width() / size.0.max(1) as f32;
    let sy = window.height() / size.1.max(1) as f32;
    Rect::from_min_max(
        window.min + egui::vec2(bar.left as f32 * sx, bar.top as f32 * sy),
        window.min + egui::vec2(bar.right as f32 * sx, bar.bottom as f32 * sy),
    )
}

/// The cutout (percent of the monitor) in the points of the window, whatever its scale.
fn cutout_points(window: Rect, cutout: Cutout) -> Rect {
    let at = |x: f32, y: f32| {
        window.min + egui::vec2(x / 100.0 * window.width(), y / 100.0 * window.height())
    };
    Rect::from_min_max(at(cutout.x0, cutout.y0), at(cutout.x1, cutout.y1))
}

/// The windows of all sources, and what decides how long each lives.
#[derive(Default)]
pub struct BarsGlows {
    windows: HashMap<SourceId, BarsGlowWindow>,
    /// When each source last had bars to draw (see `window_life`).
    seen: HashMap<SourceId, Instant>,
}

/// A window of one pass: its spec, the window if it exists, and whether it is shown.
type PlannedWindow = (BarsGlowSpec, Option<BarsGlowWindow>, bool);

/// The windows of one pass, decided by `BarsGlows::plan`.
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
            .filter(|(_, _, visible)| *visible)
            .flat_map(|(spec, _, _)| spec.hover_targets(bus))
            .collect()
    }
}

impl BarsGlows {
    /// Decides which sources are shown in this pass. Every source with a bars glow has its
    /// window all the time, hidden when there is nothing to draw: eframe can create a window
    /// only while it handles an event of its own (a timer wake of the hidden settings
    /// window, which is where the grace ends, is none), and a hidden window costs a
    /// topmost one's direct flip nothing.
    /// The sources with bars are told to the bus first: from then on the colors of their
    /// edges wake the UI, which is what shows the window.
    pub fn plan(&mut self, bus: &ColorBus, config: &Config, sources: &[MonitorInfo]) -> BarsPlan {
        let now = Instant::now();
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
            windows.push((spec, self.windows.remove(&id), life.show));
        }
        bus.set_bars_readers(readers);
        // Colors published before the readers were set woke nobody, and a still picture
        // publishes no more: look again for them.
        if windows
            .iter()
            .any(|(spec, _, shown)| !shown && spec.has_bars(bus))
        {
            wake = Some(Duration::ZERO);
        }
        // Whatever is left belongs to a source that is gone; dropped, the window closes.
        self.windows.clear();
        self.seen = seen;
        BarsPlan { windows, wake }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        bus: &Arc<ColorBus>,
        plan: BarsPlan,
        hover: &HoverReader,
    ) {
        for (spec, window, visible) in plan.windows {
            let id = spec.source;
            let window = match window {
                Some(mut window) => {
                    window.set_spec(spec);
                    window
                }
                None => BarsGlowWindow::new(spec),
            };
            window.show(ctx, bus, hover, visible);
            self.windows.insert(id, window);
        }
    }
}

#[derive(Default)]
struct EdgeState {
    smoother: Smoother,
    /// Fade level; `None` until the bar is first drawn, which starts at its target.
    fade: Option<f32>,
}

#[derive(Default)]
struct BarsState {
    overlay: OverlayState,
    edges: [EdgeState; 4],
    fade_time: Option<f64>,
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
        ctx.show_viewport_immediate(bars_viewport_id(spec.source), builder, move |ui, _| {
            render(ui, &spec, &mut state.lock(), &bus, &hover, visible);
        });
    }
}

fn render(
    ui: &mut egui::Ui,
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
        OverlayKind::BarsGlow,
        true,
        true,
    );

    if !visible {
        // Nothing is kept: what was smoothed is stale by the time the window is back.
        state.edges = Default::default();
        state.fade_time = None;
        return;
    }

    let now = ctx.input(|i| i.time);
    let dt = state
        .fade_time
        .map_or(0.0, |last| (now - last).clamp(0.0, FADE_MAX_STEP_SECS)) as f32;
    let window = ui.max_rect();
    let bars = spec.bars_now(bus);
    let (mut animating, mut fading) = (false, false);

    for edge in Edge::ALL {
        let edge_state = &mut state.edges[edge_index(edge)];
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

        let target: Vec<Rgb> = colors
            .iter()
            .map(|&c| adjust(c, spec.brightness, spec.saturation))
            .collect();
        animating |= edge_state.smoother.step(&target, now, spec.smoothing_ms);

        let hovered = spec.fade_on_hover && hover.is_hovered(hover_key(spec.source, edge));
        let fade_target = if hovered { 0.0 } else { 1.0 };
        let level = fade_step(
            edge_state.fade.unwrap_or(fade_target),
            fade_target,
            dt,
            spec.fade_ms,
        );
        edge_state.fade = Some(level);
        fading |= level != fade_target;
        let fade = eased(level);
        if fade <= 0.0 {
            continue;
        }

        let shape = MeshShape {
            rect: to_points(window, spec.size(), bar.rect),
            anchor: edge.opposite(),
            along: bar.along,
            spread: None,
            hole: spec.cutout.map(|c| cutout_points(window, c)),
        };
        let look = MeshLook {
            backing: GlowMode::Overlay,
            opacity: spec.opacity,
            black_transparent: spec.black_transparent,
            fade,
        };
        let mesh = glow_mesh(&shape, edge_state.smoother.colors(), &look);
        // A cutout over the whole bar leaves no triangles (the vertices stay).
        if !mesh.indices.is_empty() {
            ui.painter().add(Shape::mesh(mesh));
        }
    }
    state.fade_time = fading.then_some(now);

    if fading {
        ctx.request_repaint();
    } else if animating {
        ctx.request_repaint_after(spec.animation_frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::MonitorInfo;
    use crate::glow::bus::SourceBars;

    #[test]
    fn the_window_stays_for_the_grace_after_the_last_bar() {
        let t0 = Instant::now();
        let secs = |s| t0 + Duration::from_secs(s);

        let shown = window_life(true, None, t0);
        assert!(shown.show && shown.wake_in.is_none());
        assert_eq!(shown.last_seen, Some(t0));

        let waiting = window_life(false, shown.last_seen, secs(1));
        assert!(waiting.show);
        assert_eq!(waiting.wake_in, Some(BARS_GRACE - Duration::from_secs(1)));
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
        let bus = ColorBus::new(egui::Context::default());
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
        let bus = ColorBus::new(egui::Context::default());
        // A report from the capture is ignored with the bars off.
        bus.publish_bars(
            spec.source,
            SourceBars {
                insets: Insets::symmetric(100, 0),
                frame: (monitor.rect.width() as u32, monitor.rect.height() as u32),
            },
        );
        assert!(spec.bars_now(&bus).is_empty());
    }

    #[test]
    fn the_cursor_targets_are_the_bars_in_desktop_pixels() {
        let monitor = monitor_at(-2560);
        let spec = spec_for(&monitor, manual(10.0, 0.0));
        let bus = ColorBus::new(egui::Context::default());
        let targets = spec.hover_targets(&bus);
        assert_eq!(targets.len(), 2);
        let (_, top) = targets[0];
        assert_eq!((top.left, top.top, top.right), (-2560, 0, 0));
        let keys: std::collections::HashSet<u64> = targets.iter().map(|t| t.0).collect();
        assert_eq!(keys.len(), 2);

        let mut off = spec.clone();
        off.fade_on_hover = false;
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
            to_points(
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
        let bus = ColorBus::new(egui::Context::default());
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
            cutout_points(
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
        assert!(state.fade_time.is_none());
        assert!(state.edges.iter().all(|e| e.fade.is_none()));
        assert_eq!(edge_index(Edge::Bottom), 3);
    }
}
