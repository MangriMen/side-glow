//! Screen capture sessions: one Windows Graphics Capture session per source monitor.

pub mod bars;
mod handler;
pub mod sampler;

use crate::config::{BlackBarsConfig, Edge, OutputKey, SegmentMapping};
use crate::display::MonitorInfo;
use crate::display::layout::{FrameRect, ResolvedOutput, capture_zone_in, project_onto_content};
use crate::glow::bus::ColorBus;
use handler::{CaptureFlags, ZoneCapture};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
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

/// Forces the software frame limiter on Windows builds that have MinUpdateInterval, for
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
    pub key: OutputKey,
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
            key: output.key,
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
    /// FPS the running session was started with (its MinUpdateInterval).
    session_fps: u32,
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
                    session_fps: plan.target_fps,
                    os_throttled: false,
                    seen_fps: plan.target_fps,
                    restart_at: Some(now),
                    error: None,
                    failures: 0,
                    started_at: None,
                });

            if **session.plan.lock() != *plan {
                *session.plan.lock() = Arc::new(plan.clone());
            }

            if session.control.as_ref().is_some_and(|c| c.is_finished()) {
                session.on_finished(now);
            }

            // Only a running session is restarted for a new FPS; a failed one is already
            // waiting for its retry, which picks up the new value.
            if session.control.is_some() {
                if !session.os_throttled || plan.target_fps == session.session_fps {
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

        let next = self.sessions.values().filter_map(|s| s.restart_at).min()?;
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

    /// The capture thread ended on its own: schedule a start, later after repeated failures.
    fn on_finished(&mut self, now: Instant) {
        let control = self.control.take().expect("the caller checked it");
        let error = match control.wait() {
            Ok(()) => "capture stopped".to_owned(),
            Err(err) => err.to_string(),
        };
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
                self.session_fps = plan.target_fps;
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
        use crate::config::Config;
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
        let mut keys: Vec<_> = plan.zones.iter().map(|z| z.key).collect();
        keys.sort_by_key(|k| k.0);
        keys.dedup();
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
            key: OutputKey(1),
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
