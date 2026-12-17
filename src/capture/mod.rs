//! Screen capture sessions: one Windows Graphics Capture session per source monitor.

pub mod bars;
mod handler;
pub mod sampler;

use crate::config::{BlackBarsConfig, CaptureConfig, Edge, SegmentMapping};
use crate::display::MonitorInfo;
use crate::display::layout::{FrameRect, ResolvedOutput, capture_zone_in, project_onto_content};
use crate::glow::bus::ColorBus;
use crate::glow::{SourceId, ZoneKey};
use handler::{CaptureFlags, ZoneCapture};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_capture::capture::{CaptureControl, GraphicsCaptureApiHandler};
use windows_capture::graphics_capture_api::GraphicsCaptureApi;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};

/// Wait this long after the last FPS change before restarting a session with it.
const FPS_RESTART_DELAY: Duration = Duration::from_millis(400);
/// First wait before starting a failed session again; doubles with every failure.
const ERROR_RETRY_DELAY: Duration = Duration::from_secs(3);
const ERROR_RETRY_MAX: Duration = Duration::from_secs(120);
/// A session that ran this long before ending didn't fail on startup.
const HEALTHY_RUN: Duration = Duration::from_secs(30);
/// How often to look whether a session that is ending by itself has ended.
const ENDING_RECHECK: Duration = Duration::from_millis(100);
/// A session that is still ending after this long is left to stop in the background.
const ENDING_TIMEOUT: Duration = Duration::from_secs(2);

/// Forces the software frame limiter on Windows builds that have `MinUpdateInterval`, for
/// testing the path older builds take.
const SOFT_THROTTLE_ENV: &str = "SIDEGLOW_SOFT_THROTTLE";

fn retry_delay(failures: u32) -> Duration {
    ERROR_RETRY_DELAY
        .saturating_mul(1 << failures.saturating_sub(1).min(8))
        .min(ERROR_RETRY_MAX)
}

/// Sessions are told apart by the monitor handle and its device path: Windows reuses
/// handle values when the display configuration changes.
type SessionKey = (isize, String);

fn session_key(monitor: &MonitorInfo) -> SessionKey {
    (monitor.handle, monitor.id.device_path.clone())
}

/// Everything a capture session needs to know about one source monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct SourcePlan {
    pub monitor: MonitorInfo,
    pub target_fps: u32,
    pub sample_stride: u32,
    /// Black bars around the picture; the zones are placed inside it.
    pub bars: BlackBarsConfig,
    pub zones: Vec<ZonePlan>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ZonePlan {
    pub key: ZoneKey,
    pub edge: Edge,
    pub depth_px: u32,
    /// Segment spans along the edge. Stretched ones are fractions of the zone; aligned ones
    /// (`project_spans`) are fractions of the whole frame, where the monitors face each other.
    pub spans: Vec<(f32, f32)>,
    pub project_spans: bool,
}

/// Where a zone is inside `content`, the picture of a frame of `frame` pixels, and its
/// segments as fractions of the zone.
pub fn zone_geometry(
    frame: (u32, u32),
    content: FrameRect,
    zone: &ZonePlan,
) -> (FrameRect, Vec<(f32, f32)>) {
    let rect = capture_zone_in(content, zone.edge, zone.depth_px);
    if !zone.project_spans {
        return (rect, zone.spans.clone());
    }
    let (len, start, content_len) = if zone.edge.is_vertical() {
        (frame.1, content.1, content.3 - content.1)
    } else {
        (frame.0, content.0, content.2 - content.0)
    };
    let project = |f| project_onto_content(f, len, start, content_len);
    let spans = zone
        .spans
        .iter()
        .map(|&(a, b)| (project(a), project(b)))
        .collect();
    (rect, spans)
}

/// Groups outputs by their source monitor.
pub fn plan_sources(outputs: &[ResolvedOutput], target_fps: u32, stride: u32) -> Vec<SourcePlan> {
    let mut plans: Vec<SourcePlan> = Vec::new();
    for output in outputs {
        let zone = ZonePlan {
            key: ZoneKey::Output(output.key),
            edge: output.config.source_edge,
            depth_px: output.zone_depth_px,
            spans: output.segments.source_spans(output.segment_count),
            project_spans: output.config.mapping == SegmentMapping::Aligned,
        };
        match plans
            .iter_mut()
            .find(|p| p.monitor.handle == output.source.handle)
        {
            Some(plan) => plan.zones.push(zone),
            None => plans.push(SourcePlan {
                monitor: output.source.clone(),
                target_fps,
                sample_stride: stride,
                bars: output.bars.clone(),
                zones: vec![zone],
            }),
        }
    }
    plans
}

/// Adds the four edges of the picture of every monitor in `sources` to its plan, for the
/// glow on the bars. A monitor without a plan gets one (and so a capture session). The zones
/// come after the zones of the outputs, so the sampler of a zone keeps its index when this is
/// switched on or off.
pub fn add_bars_zones(
    plans: &mut Vec<SourcePlan>,
    sources: &[MonitorInfo],
    capture: &CaptureConfig,
) {
    for monitor in sources {
        let zones = Edge::ALL.map(|edge| ZonePlan {
            key: ZoneKey::Bars(SourceId::of(monitor), edge),
            edge,
            depth_px: capture.zone_depth_px,
            spans: even_spans(capture.segments),
            project_spans: false,
        });
        match plans
            .iter_mut()
            .find(|p| p.monitor.handle == monitor.handle)
        {
            Some(plan) => plan.zones.extend(zones),
            None => plans.push(SourcePlan {
                monitor: monitor.clone(),
                target_fps: capture.target_fps,
                sample_stride: capture.sample_stride,
                bars: capture.black_bars.clone(),
                zones: zones.into(),
            }),
        }
    }
}

fn even_spans(count: u32) -> Vec<(f32, f32)> {
    let count = count.max(1);
    (0..count)
        .map(|i| (i as f32 / count as f32, (i + 1) as f32 / count as f32))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionStatus {
    Running,
    Starting,
    Failed(String),
}

struct Session {
    name: String,
    plan: Arc<Mutex<Arc<SourcePlan>>>,
    control: Option<CaptureControl<ZoneCapture, anyhow::Error>>,
    /// Set to the reason by the running capture when it ends by itself. A new one for every
    /// start, so a capture that is being stopped can't mark the next one.
    ended: Arc<OnceLock<String>>,
    /// When `sync` first saw the running capture ending by itself.
    ending_since: Option<Instant>,
    /// FPS the running session was started with (its `MinUpdateInterval`).
    started_fps: u32,
    /// Whether the OS limits the frame rate of the running session. Without it the live
    /// FPS setting is applied by the frame handler, and changing it needs no restart.
    os_throttled: bool,
    /// The FPS setting the last time it changed, to time the restart from the last change.
    seen_fps: u32,
    restart_at: Option<Instant>,
    error: Option<String>,
    /// Failed or too short runs in a row; drives the retry delay.
    failures: u32,
    started_at: Option<Instant>,
}

/// Stops capture threads off the UI thread: stopping joins the thread, which can take long
/// (or forever) when it is stuck waiting for a GPU that is resetting.
#[derive(Default)]
struct Stopper {
    threads: Vec<std::thread::JoinHandle<()>>,
}

/// How long shutdown waits for capture threads before leaving them behind.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

impl Stopper {
    fn stop(&mut self, name: String, control: CaptureControl<ZoneCapture, anyhow::Error>) {
        self.threads.retain(|t| !t.is_finished());
        let stop = move || {
            if let Err(err) = control.stop() {
                log::warn!("failed to stop capture of {name}: {err}");
            }
        };
        match std::thread::Builder::new()
            .name("sideglow-stop-capture".into())
            .spawn(stop)
        {
            Ok(thread) => self.threads.push(thread),
            Err(err) => log::warn!("failed to start a thread to stop a capture: {err}"),
        }
    }

    fn wait(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while self.threads.iter().any(|t| !t.is_finished()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.threads.retain(|t| !t.is_finished());
    }
}

pub struct CaptureService {
    bus: Arc<ColorBus>,
    sessions: HashMap<SessionKey, Session>,
    stopper: Stopper,
}

impl CaptureService {
    pub fn new(bus: Arc<ColorBus>) -> Self {
        Self {
            bus,
            sessions: HashMap::new(),
            stopper: Stopper::default(),
        }
    }

    /// Brings the running sessions in line with `plans`. Zone changes are applied live;
    /// FPS changes and failures restart the session after a delay.
    ///
    /// Returns when `sync` should run again to perform a pending restart.
    pub fn sync(&mut self, plans: &[SourcePlan]) -> Option<Duration> {
        let now = Instant::now();

        let stopper = &mut self.stopper;
        self.sessions.retain(|key, session| {
            let keep = plans.iter().any(|p| session_key(&p.monitor) == *key);
            if !keep {
                session.stop(stopper);
            }
            keep
        });

        for plan in plans {
            let session = self
                .sessions
                .entry(session_key(&plan.monitor))
                .or_insert_with(|| Session {
                    name: plan.monitor.id.display_name().to_owned(),
                    plan: Arc::new(Mutex::new(Arc::new(plan.clone()))),
                    control: None,
                    ended: Arc::default(),
                    ending_since: None,
                    started_fps: plan.target_fps,
                    os_throttled: false,
                    seen_fps: plan.target_fps,
                    restart_at: Some(now),
                    error: None,
                    failures: 0,
                    started_at: None,
                });

            {
                let mut current = session.plan.lock();
                if **current != *plan {
                    *current = Arc::new(plan.clone());
                }
            }

            if let Some(control) = session.control.take_if(|c| c.is_finished()) {
                let error = match control.wait() {
                    Ok(()) => "capture stopped".to_owned(),
                    Err(err) => err.to_string(),
                };
                session.on_ended(error, now);
            } else if session.is_ending() {
                let since = *session.ending_since.get_or_insert(now);
                if now.duration_since(since) >= ENDING_TIMEOUT {
                    // Stuck on the way out (a GPU reset can do that): stop it off this
                    // thread and start anew, as if it had ended.
                    // Its own result would come from the stuck thread, so the reason it
                    // gave stands in for it.
                    let reason = session.ended.get().cloned().unwrap_or_default();
                    session.stop(&mut self.stopper);
                    session.on_ended(format!("{reason} (the capture did not stop)"), now);
                }
            }

            // Only a running session is restarted for a new FPS; a failed one is already
            // waiting for its retry, which picks up the new value.
            if session.control.is_some() {
                if !session.os_throttled || plan.target_fps == session.started_fps {
                    // Nothing to restart for, or the setting went back to the running one.
                    session.restart_at = None;
                } else if plan.target_fps != session.seen_fps {
                    // Every change moves the restart back, so dragging a slider
                    // restarts the session once, after the last change.
                    session.restart_at = Some(now + FPS_RESTART_DELAY);
                }
            }
            session.seen_fps = plan.target_fps;

            if session.restart_at.is_some_and(|at| at <= now) {
                if session.control.is_some() {
                    // A restart for a new FPS isn't a failure; don't carry old ones over.
                    session.failures = 0;
                }
                session.restart(&self.bus, &mut self.stopper);
                if session.control.is_none() {
                    session.failures += 1;
                    session.restart_at = Some(now + retry_delay(session.failures));
                }
            }
        }

        let next = self
            .sessions
            .values()
            .filter_map(|s| s.next_wake(now))
            .min()?;
        Some(
            next.saturating_duration_since(now)
                .max(Duration::from_millis(16)),
        )
    }

    pub fn status(&self) -> Vec<(String, SessionStatus)> {
        let mut status: Vec<_> = self
            .sessions
            .values()
            .map(|s| {
                let state = match (&s.control, &s.error) {
                    (Some(_), _) => SessionStatus::Running,
                    (None, Some(err)) => SessionStatus::Failed(err.clone()),
                    (None, None) => SessionStatus::Starting,
                };
                (s.name.clone(), state)
            })
            .collect();
        status.sort_by(|a, b| a.0.cmp(&b.0));
        status
    }

    /// Stops every session and waits a moment for the capture threads to end.
    pub fn stop_all(&mut self) {
        for (_, mut session) in self.sessions.drain() {
            session.stop(&mut self.stopper);
        }
        self.stopper.wait(SHUTDOWN_WAIT);
    }
}

impl Drop for CaptureService {
    fn drop(&mut self) {
        // `shutdown` already stopped everything and waited; don't wait twice.
        if !self.sessions.is_empty() {
            self.stop_all();
        }
    }
}

impl Session {
    fn stop(&mut self, stopper: &mut Stopper) {
        if let Some(control) = self.control.take() {
            stopper.stop(self.name.clone(), control);
        }
    }

    /// When `sync` must look at this session again: for a pending start, or to notice the
    /// end of a capture that said it is ending by itself while its thread still runs.
    fn next_wake(&self, now: Instant) -> Option<Instant> {
        let recheck = self.is_ending().then_some(now + ENDING_RECHECK);
        self.restart_at.into_iter().chain(recheck).min()
    }

    /// The capture said it is ending by itself, and its thread hasn't ended yet.
    fn is_ending(&self) -> bool {
        self.control.is_some() && self.ended.get().is_some()
    }

    /// The capture ended on its own: schedule a start, later after repeated failures.
    fn on_ended(&mut self, error: String, now: Instant) {
        if self.error.as_deref() != Some(&error) {
            log::warn!("capture of {} ended: {error}", self.name);
        }
        self.error = Some(error);
        if self
            .started_at
            .is_some_and(|at| now.duration_since(at) >= HEALTHY_RUN)
        {
            self.failures = 0;
        }
        self.failures += 1;
        self.restart_at = Some(now + retry_delay(self.failures));
    }

    fn restart(&mut self, bus: &Arc<ColorBus>, stopper: &mut Stopper) {
        self.stop(stopper);
        self.restart_at = None;

        let plan = self.plan.lock().clone();
        self.ended = Arc::default();
        self.ending_since = None;
        let monitor = Monitor::from_raw_hmonitor(plan.monitor.handle as *mut std::ffi::c_void);
        let os_throttled = std::env::var_os(SOFT_THROTTLE_ENV).is_none()
            && GraphicsCaptureApi::is_minimum_update_interval_supported().unwrap_or(false);
        let interval = if os_throttled {
            MinimumUpdateIntervalSettings::Custom(Duration::from_secs(1) / plan.target_fps.max(1))
        } else {
            MinimumUpdateIntervalSettings::Default
        };
        let settings = Settings::new(
            monitor,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Exclude,
            interval,
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            CaptureFlags {
                plan: self.plan.clone(),
                bus: bus.clone(),
                session_fps: plan.target_fps,
                os_throttled,
                ended: self.ended.clone(),
            },
        );

        match ZoneCapture::start_free_threaded(settings) {
            Ok(control) => {
                log::info!(
                    "capturing {} at {} fps ({} zones)",
                    self.name,
                    plan.target_fps,
                    plan.zones.len()
                );
                self.control = Some(control);
                self.started_fps = plan.target_fps;
                self.os_throttled = os_throttled;
                self.started_at = Some(Instant::now());
                self.error = None;
            }
            Err(err) => {
                let error = err.to_string();
                // A start that keeps failing is logged once, not on every retry.
                if self.error.as_deref() != Some(&error) {
                    log::error!("failed to start capture of {}: {error}", self.name);
                }
                self.error = Some(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::bars::ManualBars;

    fn monitor(name: &str, left: i32, primary: bool) -> MonitorInfo {
        use crate::config::MonitorId;
        use crate::display::PxRect;
        MonitorInfo {
            id: MonitorId {
                device_path: format!("path-{name}"),
                device_name: format!(r"\\.\{name}"),
                name: name.into(),
            },
            handle: left as isize + 1,
            rect: PxRect::new(left, 0, 1920, 1080),
            scale: 1.0,
            is_primary: primary,
        }
    }

    #[test]
    fn outputs_of_one_source_share_a_plan() {
        use crate::display::layout::{auto_outputs, resolve, source_monitors};

        let monitors = [
            monitor("L", -1920, false),
            monitor("M", 0, true),
            monitor("R", 1920, false),
        ];
        let mut config = Config::default();
        let sources = source_monitors(&config, &monitors);
        config.outputs = auto_outputs(&monitors, &sources, &[]);
        let outputs = resolve(&config, &monitors);
        assert_eq!(outputs.len(), 2);

        let plans = plan_sources(&outputs, 30, 4);
        assert_eq!(plans.len(), 1);
        let plan = &plans[0];
        assert_eq!(plan.monitor.id.name, "M");
        assert_eq!((plan.target_fps, plan.sample_stride), (30, 4));
        let keys: std::collections::HashSet<_> = plan.zones.iter().map(|z| z.key).collect();
        assert_eq!(keys.len(), 2);
        assert!(plan.zones.iter().all(|z| !z.spans.is_empty()));

        // Two sources, both next to the middle monitor, get a plan each.
        config.sources = vec![monitors[0].id.clone(), monitors[2].id.clone()];
        let sources = source_monitors(&config, &monitors);
        config.outputs = auto_outputs(&monitors, &sources, &[]);
        let plans = plan_sources(&resolve(&config, &monitors), 30, 4);
        assert_eq!(plans.len(), 2);
    }

    fn zone(edge: Edge, project_spans: bool, spans: Vec<(f32, f32)>) -> ZonePlan {
        ZonePlan {
            key: ZoneKey::Output(crate::config::OutputKey(1)),
            edge,
            depth_px: 100,
            spans,
            project_spans,
        }
    }

    #[test]
    fn without_bars_the_zone_is_the_edge_of_the_frame() {
        let spans = vec![(0.0, 0.5), (0.5, 1.0)];
        let frame = (1920, 1080);
        for project in [false, true] {
            let (rect, got) = zone_geometry(
                frame,
                (0, 0, 1920, 1080),
                &zone(Edge::Right, project, spans.clone()),
            );
            assert_eq!(rect, (1820, 0, 1920, 1080));
            assert_eq!(got, spans);
        }
    }

    #[test]
    fn stretched_segments_cover_the_picture_whatever_the_bars_are() {
        let spans = vec![(0.0, 0.5), (0.5, 1.0)];
        // 12% letterbox: the zone is as tall as the picture and the spans are not touched.
        let (rect, got) = zone_geometry(
            (1920, 1080),
            (0, 130, 1920, 950),
            &zone(Edge::Left, false, spans.clone()),
        );
        assert_eq!(rect, (0, 130, 100, 950));
        assert_eq!(got, spans);
    }

    #[test]
    fn aligned_segments_stay_on_the_physical_border() {
        // The neighbour faces 0.25..0.75 of the height, in two segments; the picture is
        // 130..950 of 1080 px, which contains that range, so the segments stay where they are
        // on the screen, only measured against the picture.
        let spans = vec![(0.25, 0.5), (0.5, 0.75)];
        let (rect, got) = zone_geometry(
            (1920, 1080),
            (0, 130, 1920, 950),
            &zone(Edge::Right, true, spans),
        );
        assert_eq!(rect, (1820, 130, 1920, 950));
        let px = |f: f32| 130.0 + f * 820.0;
        let want = [(270.0, 540.0), (540.0, 810.0)];
        for ((a, b), (from, to)) in got.into_iter().zip(want) {
            assert!((px(a) - from).abs() < 0.01 && (px(b) - to).abs() < 0.01);
        }
    }

    #[test]
    fn aligned_segments_facing_a_bar_get_the_edge_of_the_picture() {
        // The neighbour faces the top 0.1..0.4 of the screen, but the picture starts at 0.25.
        let (_, got) = zone_geometry(
            (1000, 1000),
            (0, 250, 1000, 750),
            &zone(Edge::Left, true, vec![(0.1, 0.2), (0.2, 0.4)]),
        );
        assert_eq!(got[0], (0.0, 0.0));
        assert_eq!(got[1].0, 0.0);
        assert!((got[1].1 - 0.3).abs() < 1e-6);
    }

    #[test]
    fn horizontal_edges_use_the_width() {
        let (rect, got) = zone_geometry(
            (1000, 500),
            (200, 0, 800, 500),
            &zone(Edge::Top, true, vec![(0.2, 0.5), (0.5, 0.8)]),
        );
        assert_eq!(rect, (200, 0, 800, 100));
        assert_eq!(got, vec![(0.0, 0.5), (0.5, 1.0)]);
    }

    #[test]
    fn bars_reach_the_plan_and_the_zones_know_their_mapping() {
        use crate::config::{BlackBarsMode, Config};
        use crate::display::layout::{auto_outputs, resolve, source_monitors};

        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let mut config = Config::default();
        config.capture.black_bars.mode = BlackBarsMode::Manual;
        config.capture.black_bars.manual.top = 12.0;
        let sources = source_monitors(&config, &monitors);
        config.outputs = auto_outputs(&monitors, &sources, &[]);
        config.outputs[0].mapping = SegmentMapping::Aligned;
        let plans = plan_sources(&resolve(&config, &monitors), 30, 4);
        assert_eq!(plans[0].bars, config.capture.black_bars);
        assert!(plans[0].zones[0].project_spans);

        config.outputs[0].mapping = SegmentMapping::Stretch;
        let plans = plan_sources(&resolve(&config, &monitors), 30, 4);
        assert!(!plans[0].zones[0].project_spans);
    }

    fn auto_plans(monitors: &[MonitorInfo], bars_glow: bool) -> (Config, Vec<SourcePlan>) {
        use crate::display::layout::{auto_outputs, bars_sources, resolve, source_monitors};

        let mut config = Config::default();
        config.bars_glow.enabled = bars_glow;
        config.capture.black_bars.mode = crate::config::BlackBarsMode::Auto;
        let sources = source_monitors(&config, monitors);
        config.outputs = auto_outputs(monitors, &sources, &[]);
        let outputs = resolve(&config, monitors);
        let mut plans = plan_sources(&outputs, 30, 4);
        add_bars_zones(
            &mut plans,
            &bars_sources(&config, monitors, &outputs),
            &config.capture,
        );
        (config, plans)
    }

    #[test]
    fn nothing_is_added_while_the_glow_on_bars_is_off() {
        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let (_, plans) = auto_plans(&monitors, false);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].zones.len(), 1);
        assert!(matches!(plans[0].zones[0].key, ZoneKey::Output(_)));
    }

    #[test]
    fn the_four_edges_come_after_the_zones_of_the_outputs() {
        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let (config, plans) = auto_plans(&monitors, true);
        assert_eq!(plans.len(), 1);
        let zones = &plans[0].zones;
        assert_eq!(zones.len(), 5);
        assert!(matches!(zones[0].key, ZoneKey::Output(_)));

        let handle = SourceId::of(&plans[0].monitor);
        let bars: Vec<_> = zones[1..].iter().map(|z| (z.key, z.edge)).collect();
        for edge in Edge::ALL {
            assert!(bars.contains(&(ZoneKey::Bars(handle, edge), edge)));
        }
        let keys: std::collections::HashSet<_> = zones.iter().map(|z| z.key).collect();
        assert_eq!(keys.len(), 5);

        let capture = &config.capture;
        for zone in &zones[1..] {
            assert_eq!(zone.depth_px, capture.zone_depth_px);
            assert_eq!(zone.spans.len(), capture.segments as usize);
            assert!(!zone.project_spans);
            assert_eq!(zone.spans.first().unwrap().0, 0.0);
            assert_eq!(zone.spans.last().unwrap().1, 1.0);
        }
    }

    #[test]
    fn a_lone_monitor_is_captured_for_the_bars_alone() {
        let monitors = [monitor("M", 0, true)];
        let (_, plans) = auto_plans(&monitors, false);
        assert!(plans.is_empty());

        let (config, plans) = auto_plans(&monitors, true);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].zones.len(), 4);
        assert_eq!(plans[0].monitor.handle, monitors[0].handle);
        assert_eq!(plans[0].target_fps, config.capture.target_fps);
        assert_eq!(plans[0].bars, config.capture.black_bars);
    }

    #[test]
    fn the_bars_follow_the_sources_of_a_manual_layout() {
        use crate::display::layout::{bars_sources, resolve};

        // The outputs take B as the source, while `sources` is empty (so the primary monitor
        // A would be taken for it); with the auto layout off the bars go to B only.
        let monitors = [
            monitor("A", 0, true),
            monitor("B", 1920, false),
            monitor("C", 3840, false),
        ];
        let mut config = Config {
            auto_layout: false,
            bars_glow: crate::config::BarsGlowConfig {
                enabled: true,
                ..Default::default()
            },
            ..Config::default()
        };
        config.capture.black_bars.mode = crate::config::BlackBarsMode::Auto;
        config.outputs = crate::display::layout::auto_outputs(&monitors, &[&monitors[1]], &[]);
        assert!(!config.outputs.is_empty());
        let outputs = resolve(&config, &monitors);
        let sources = bars_sources(&config, &monitors, &outputs);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].handle, monitors[1].handle);

        // With the auto layout on, the primary monitor needs a capture too.
        config.auto_layout = true;
        let sources = bars_sources(&config, &monitors, &outputs);
        let handles: Vec<_> = sources.iter().map(|s| s.handle).collect();
        assert_eq!(handles, vec![monitors[1].handle, monitors[0].handle]);
    }

    #[test]
    fn nothing_is_captured_for_bars_that_are_not_there() {
        use crate::config::BlackBarsMode;
        use crate::display::layout::{bars_sources, resolve};

        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let (mut config, _) = auto_plans(&monitors, true);
        let outputs = resolve(&config, &monitors);
        assert!(!bars_sources(&config, &monitors, &outputs).is_empty());

        config.capture.black_bars.mode = BlackBarsMode::Off;
        assert!(bars_sources(&config, &monitors, &outputs).is_empty());

        config.capture.black_bars.mode = BlackBarsMode::Manual;
        config.capture.black_bars.manual = ManualBars::default();
        assert!(bars_sources(&config, &monitors, &outputs).is_empty());
        config.capture.black_bars.manual.left = 10.0;
        assert!(!bars_sources(&config, &monitors, &outputs).is_empty());
    }

    #[test]
    fn retries_back_off_up_to_the_limit() {
        let secs = |failures| retry_delay(failures).as_secs();
        assert_eq!(secs(1), 3);
        assert_eq!(secs(2), 6);
        assert_eq!(secs(3), 12);
        assert_eq!(secs(6), 96);
        assert_eq!(secs(7), 120);
        assert_eq!(secs(1000), 120);
    }
}
