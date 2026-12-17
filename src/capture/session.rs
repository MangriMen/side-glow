//! Capture sessions: one Windows Graphics Capture session per source monitor.

use super::handler::{CaptureFlags, ZoneCapture};
use super::plan::SourcePlan;
use crate::colors::bus::ColorBus;
use crate::display::MonitorInfo;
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
