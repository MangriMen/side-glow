//! Capture sessions: one per source monitor, started through a [`CaptureBackend`] and
//! restarted for FPS changes and after failures.

use super::plan::SourcePlan;
use crate::display::{MonitorHandle, MonitorInfo};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Starts capture sessions. The capture API sits behind it, so the session logic can be
/// tested without one; it is called only to start a session, so `dyn` costs nothing.
pub trait CaptureBackend {
    /// Starts capturing `plan.monitor` at `plan.target_fps`. The running session reads
    /// `plan` on every frame, so zone changes need no restart, and sets `ended` to the
    /// reason when it is about to end by itself.
    fn start(
        &self,
        plan: &Arc<Mutex<Arc<SourcePlan>>>,
        ended: &Arc<OnceLock<String>>,
    ) -> Result<Started, String>;
}

pub struct Started {
    pub control: Box<dyn SessionControl>,
    /// Whether the OS limits the frame rate to the FPS the session was started with
    /// (`MinUpdateInterval`). Without it the frame handler applies the live FPS setting, and
    /// changing it needs no restart.
    pub os_throttled: bool,
}

/// A started session, whose capture thread runs until it ends by itself or is stopped.
pub trait SessionControl: Send {
    fn is_finished(&self) -> bool;
    /// How the session ended; for one that `is_finished`, so it doesn't wait.
    fn wait(self: Box<Self>) -> Result<(), String>;
    /// Stops the session and waits for its thread to end, which can take long (or forever)
    /// when it is stuck waiting for a GPU that is resetting.
    fn stop(self: Box<Self>) -> Result<(), String>;
}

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

fn retry_delay(failures: u32) -> Duration {
    ERROR_RETRY_DELAY
        .saturating_mul(1 << failures.saturating_sub(1).min(8))
        .min(ERROR_RETRY_MAX)
}

/// Sessions are told apart by `MonitorInfo::identity`.
type SessionKey = (MonitorHandle, String);

fn session_key(monitor: &MonitorInfo) -> SessionKey {
    let (handle, device_path) = monitor.identity();
    (handle, device_path.to_owned())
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
    control: Option<Box<dyn SessionControl>>,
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
    fn stop(&mut self, name: String, control: Box<dyn SessionControl>) {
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
    backend: Box<dyn CaptureBackend>,
    sessions: HashMap<SessionKey, Session>,
    stopper: Stopper,
}

impl CaptureService {
    pub fn new(backend: impl CaptureBackend + 'static) -> Self {
        Self {
            backend: Box::new(backend),
            sessions: HashMap::new(),
            stopper: Stopper::default(),
        }
    }

    /// Brings the running sessions in line with `plans`. Zone changes are applied live;
    /// FPS changes and failures restart the session after a delay.
    ///
    /// Returns when `sync` should run again to perform a pending restart.
    pub fn sync(&mut self, plans: &[SourcePlan]) -> Option<Duration> {
        self.sync_at(plans, Instant::now())
    }

    fn sync_at(&mut self, plans: &[SourcePlan], now: Instant) -> Option<Duration> {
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
                let error = control
                    .wait()
                    .err()
                    .unwrap_or_else(|| "capture stopped".to_owned());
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
                session.restart(&*self.backend, &mut self.stopper, now);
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

    fn restart(&mut self, backend: &dyn CaptureBackend, stopper: &mut Stopper, now: Instant) {
        self.stop(stopper);
        self.restart_at = None;

        let plan = self.plan.lock().clone();
        self.ended = Arc::default();
        self.ending_since = None;
        match backend.start(&self.plan, &self.ended) {
            Ok(started) => {
                log::info!(
                    "capturing {} at {} fps ({} zones)",
                    self.name,
                    plan.target_fps,
                    plan.zones.len()
                );
                self.control = Some(started.control);
                self.started_fps = plan.target_fps;
                self.os_throttled = started.os_throttled;
                self.started_at = Some(now);
                self.error = None;
            }
            Err(error) => {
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
    use crate::colors::SourceId;
    use crate::config::BlackBarsConfig;
    use crate::display::PxRect;
    use crate::display::test_support::monitor;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// One session the fake backend started; shared by the test and the session's control.
    struct FakeSession {
        fps: u32,
        plan: Arc<Mutex<Arc<SourcePlan>>>,
        ended: Arc<OnceLock<String>>,
        /// What the capture thread returned, once it has ended.
        result: Mutex<Option<Result<(), String>>>,
        /// `stop` waits while this is set, like a capture stuck on a resetting GPU.
        stop_hangs: AtomicBool,
        stopped: AtomicBool,
    }

    impl FakeSession {
        /// The capture says it is ending by itself; its thread still runs.
        fn end(&self, reason: &str) {
            self.ended.set(reason.to_owned()).unwrap();
        }

        /// The capture thread ends with `result`.
        fn finish(&self, result: Result<(), &str>) {
            *self.result.lock() = Some(result.map_err(str::to_owned));
        }

        /// The frame handler fails: the session ends, and its thread returns the error
        /// wrapped the way the capture library does.
        fn fail(&self, reason: &str) {
            self.end(reason);
            self.finish(Err(&handler_error(reason)));
        }

        fn stopped(&self) -> bool {
            self.stopped.load(Ordering::SeqCst)
        }
    }

    fn handler_error(reason: &str) -> String {
        format!("Frame handler error: {reason}")
    }

    struct FakeControl(Arc<FakeSession>);

    impl SessionControl for FakeControl {
        fn is_finished(&self) -> bool {
            self.0.result.lock().is_some()
        }

        fn wait(self: Box<Self>) -> Result<(), String> {
            self.0.result.lock().take().expect("waited before the end")
        }

        fn stop(self: Box<Self>) -> Result<(), String> {
            // Gives up in the end, so a stop called where it must not be fails a test
            // instead of hanging it.
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.0.stop_hangs.load(Ordering::SeqCst) {
                if Instant::now() >= deadline {
                    return Err("the stop hung".to_owned());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            self.0.stopped.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeState {
        os_throttled: bool,
        /// Starts fail with this while it is set.
        failing: Option<String>,
        attempts: usize,
        sessions: Vec<Arc<FakeSession>>,
    }

    #[derive(Clone, Default)]
    struct FakeBackend(Rc<RefCell<FakeState>>);

    impl CaptureBackend for FakeBackend {
        fn start(
            &self,
            plan: &Arc<Mutex<Arc<SourcePlan>>>,
            ended: &Arc<OnceLock<String>>,
        ) -> Result<Started, String> {
            let mut state = self.0.borrow_mut();
            state.attempts += 1;
            if let Some(error) = &state.failing {
                return Err(error.clone());
            }
            let session = Arc::new(FakeSession {
                fps: plan.lock().target_fps,
                plan: plan.clone(),
                ended: ended.clone(),
                result: Mutex::default(),
                stop_hangs: AtomicBool::default(),
                stopped: AtomicBool::default(),
            });
            state.sessions.push(session.clone());
            Ok(Started {
                control: Box::new(FakeControl(session)),
                os_throttled: state.os_throttled,
            })
        }
    }

    fn plan(fps: u32) -> SourcePlan {
        let monitor = monitor("A", PxRect::new(0, 0, 1920, 1080), true);
        SourcePlan {
            source: SourceId::of(&monitor),
            monitor,
            target_fps: fps,
            sample_stride: 2,
            bars: BlackBarsConfig::default(),
            zones: Vec::new(),
        }
    }

    /// A capture service on a fake backend, with time in milliseconds from its start.
    struct Harness {
        backend: FakeBackend,
        service: CaptureService,
        start: Instant,
    }

    impl Harness {
        fn new(os_throttled: bool) -> Self {
            let backend = FakeBackend(Rc::new(RefCell::new(FakeState {
                os_throttled,
                ..FakeState::default()
            })));
            Self {
                service: CaptureService::new(backend.clone()),
                backend,
                start: Instant::now(),
            }
        }

        /// Makes every start fail with `error` from now on, or succeed again with `None`.
        fn fail_starts(&self, error: Option<&str>) {
            self.backend.0.borrow_mut().failing = error.map(str::to_owned);
        }

        /// Syncs at `ms` with one source at `fps`, or none; returns the wait `sync` asked
        /// for, in milliseconds.
        fn sync(&mut self, ms: u64, fps: Option<u32>) -> Option<u128> {
            let plans: Vec<_> = fps.into_iter().map(plan).collect();
            self.service
                .sync_at(&plans, self.start + Duration::from_millis(ms))
                .map(|wait| wait.as_millis())
        }

        fn attempts(&self) -> usize {
            self.backend.0.borrow().attempts
        }

        fn session(&self, index: usize) -> Arc<FakeSession> {
            self.backend.0.borrow().sessions[index].clone()
        }

        fn started(&self) -> usize {
            self.backend.0.borrow().sessions.len()
        }

        fn status(&self) -> SessionStatus {
            let status = self.service.status();
            assert_eq!(status.len(), 1, "{status:?}");
            status[0].1.clone()
        }

        /// Lets the stopper threads stop what they were given.
        fn settle(&mut self) {
            self.service.stopper.wait(Duration::from_secs(5));
        }
    }

    fn failed(error: &str) -> SessionStatus {
        SessionStatus::Failed(error.to_owned())
    }

    #[test]
    fn a_new_source_starts_at_once_and_a_removed_one_is_stopped() {
        let mut h = Harness::new(true);
        assert_eq!(h.sync(0, Some(30)), None);
        assert_eq!(h.started(), 1);
        assert_eq!(h.session(0).fps, 30);
        assert_eq!(h.status(), SessionStatus::Running);

        assert_eq!(h.sync(10, Some(30)), None);
        assert_eq!(h.started(), 1);

        assert_eq!(h.sync(20, None), None);
        h.settle();
        assert!(h.session(0).stopped());
        assert!(h.service.status().is_empty());
    }

    #[test]
    fn a_plan_change_reaches_the_running_session_without_a_restart() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        let mut changed = plan(30);
        changed.sample_stride = 4;
        h.service.sync_at(
            std::slice::from_ref(&changed),
            h.start + Duration::from_secs(1),
        );
        assert_eq!(h.started(), 1);
        assert_eq!(**h.session(0).plan.lock(), changed);
    }

    #[test]
    fn a_failing_start_is_retried_later_each_time() {
        let mut h = Harness::new(true);
        h.fail_starts(Some("no device"));
        assert_eq!(h.sync(0, Some(30)), Some(3000));
        assert_eq!(h.status(), failed("no device"));

        assert_eq!(h.sync(2000, Some(30)), Some(1000));
        assert_eq!(h.attempts(), 1);
        assert_eq!(h.sync(3000, Some(30)), Some(6000));
        assert_eq!(h.sync(9000, Some(30)), Some(12_000));
        assert_eq!(h.attempts(), 3);

        h.fail_starts(None);
        assert_eq!(h.sync(21_000, Some(30)), None);
        assert_eq!(h.status(), SessionStatus::Running);
    }

    #[test]
    fn the_wait_is_never_shorter_than_a_frame() {
        let mut h = Harness::new(true);
        h.fail_starts(Some("no device"));
        h.sync(0, Some(30));
        assert_eq!(h.sync(2995, Some(30)), Some(16));
    }

    #[test]
    fn an_fps_change_restarts_once_after_the_last_change() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        assert_eq!(h.sync(100, Some(60)), Some(400));
        // Dragging the slider moves the restart back.
        assert_eq!(h.sync(300, Some(50)), Some(400));
        assert_eq!(h.sync(600, Some(50)), Some(100));
        assert_eq!(h.started(), 1);

        assert_eq!(h.sync(700, Some(50)), None);
        assert_eq!(h.started(), 2);
        assert_eq!(h.session(1).fps, 50);
        h.settle();
        assert!(h.session(0).stopped());
        assert!(!h.session(1).stopped());
    }

    #[test]
    fn going_back_to_the_running_fps_cancels_the_restart() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.sync(100, Some(60));
        assert_eq!(h.sync(200, Some(30)), None);
        h.sync(1000, Some(30));
        assert_eq!(h.started(), 1);
    }

    #[test]
    fn without_os_throttling_an_fps_change_needs_no_restart() {
        let mut h = Harness::new(false);
        h.sync(0, Some(30));
        assert_eq!(h.sync(100, Some(60)), None);
        h.sync(1000, Some(60));
        assert_eq!(h.started(), 1);
    }

    #[test]
    fn a_session_that_ended_by_itself_starts_again_later_each_time() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.session(0).fail("device lost");
        assert_eq!(h.sync(1000, Some(30)), Some(3000));
        // The status shows what the capture thread returned.
        assert_eq!(h.status(), failed(&handler_error("device lost")));

        assert_eq!(h.sync(4000, Some(30)), None);
        assert_eq!(h.started(), 2);
        assert_eq!(h.status(), SessionStatus::Running);

        // A short run doesn't clear the failures: the next wait is longer.
        h.session(1).fail("device lost");
        assert_eq!(h.sync(5000, Some(30)), Some(6000));
    }

    #[test]
    fn a_healthy_run_clears_the_failures() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.session(0).fail("device lost");
        h.sync(1000, Some(30));
        h.sync(4000, Some(30));

        h.session(1).fail("device lost");
        let after_a_healthy_run = 4000 + HEALTHY_RUN.as_secs() * 1000;
        assert_eq!(h.sync(after_a_healthy_run, Some(30)), Some(3000));
    }

    #[test]
    fn a_restart_for_fps_clears_the_failures() {
        let mut h = Harness::new(true);
        h.fail_starts(Some("no device"));
        h.sync(0, Some(30));
        h.fail_starts(None);
        h.sync(3000, Some(30));
        h.sync(3100, Some(60));
        h.sync(3500, Some(60));
        assert_eq!(h.started(), 2);

        h.session(1).fail("device lost");
        assert_eq!(h.sync(4000, Some(60)), Some(3000));
    }

    #[test]
    fn a_session_that_is_slow_to_end_is_watched_and_then_left_to_stop() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.session(0).end("device lost");
        // Its thread still runs: look again soon, while it still counts as running.
        assert_eq!(h.sync(100, Some(30)), Some(100));
        assert_eq!(h.status(), SessionStatus::Running);
        assert_eq!(h.sync(2099, Some(30)), Some(100));
        assert!(!h.session(0).stopped());

        assert_eq!(h.sync(2100, Some(30)), Some(3000));
        assert_eq!(h.status(), failed("device lost (the capture did not stop)"));
        h.settle();
        assert!(h.session(0).stopped());

        h.sync(5100, Some(30));
        assert_eq!(h.started(), 2);
    }

    #[test]
    fn a_session_that_ends_while_watched_is_started_again_as_usual() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.session(0).end("device lost");
        h.sync(100, Some(30));
        h.session(0).finish(Err(&handler_error("device lost")));
        assert_eq!(h.sync(200, Some(30)), Some(3000));
        assert_eq!(h.status(), failed(&handler_error("device lost")));
        assert!(!h.session(0).stopped());
    }

    #[test]
    fn a_capture_that_closes_without_an_error_counts_as_stopped() {
        // A closed capture item (a monitor unplugged) ends the thread without an error.
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.session(0).end("capture item closed");
        h.session(0).finish(Ok(()));
        assert_eq!(h.sync(100, Some(30)), Some(3000));
        assert_eq!(h.status(), failed("capture stopped"));
    }

    #[test]
    fn a_stopped_session_ending_late_does_not_mark_its_successor() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.sync(100, Some(60));
        h.sync(500, Some(60));
        assert_eq!(h.started(), 2);

        // The old capture says it ends while it is being stopped.
        h.session(0).end("device lost");
        assert_eq!(h.sync(600, Some(60)), None);
        assert_eq!(h.sync(3000, Some(60)), None);
        assert_eq!(h.status(), SessionStatus::Running);
        assert_eq!(h.started(), 2);
    }

    #[test]
    fn a_stop_that_hangs_does_not_hold_up_sync() {
        let mut h = Harness::new(true);
        h.sync(0, Some(30));
        h.session(0).stop_hangs.store(true, Ordering::SeqCst);
        assert_eq!(h.sync(100, None), None);
        assert!(!h.session(0).stopped());

        h.session(0).stop_hangs.store(false, Ordering::SeqCst);
        h.settle();
        assert!(h.session(0).stopped());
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
