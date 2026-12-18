use super::bars::{BarsTracker, DETECT_INTERVAL, detect};
use super::plan::{SourcePlan, zone_geometry};
use super::sampler::{FrameTexture, StripSampler, ZoneSampler};
use crate::colors::bus::{ColorBus, SourceBars};
use crate::config::BlackBarsMode;
use crate::display::layout::{Insets, content_rect};
use parking_lot::{Condvar, Mutex};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Multithread};
use windows::core::Interface as _;
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;

/// A frame may arrive this much (as a fraction of the interval) before its slot and still
/// be accepted: frame delivery jitters, and a strict check would drop every other frame
/// when the OS already delivers at about the requested rate.
const EARLY_TOLERANCE: u32 = 8;

/// The time between frames at `fps` (at least 1).
pub(super) fn frame_interval(fps: u32) -> Duration {
    Duration::from_secs(1) / fps.max(1)
}

/// Accepts frames at no more than a given rate, on a fixed time grid, so the accepted rate
/// doesn't depend on when a frame happens to arrive within its slot.
#[derive(Debug, Default)]
struct FrameLimiter {
    next: Option<Instant>,
}

impl FrameLimiter {
    /// When the next frame is due, i.e. when a frame dropped now may be used.
    fn due(&self) -> Option<Instant> {
        self.next
    }

    /// Marks the slot starting at `slot` as used by a frame that was accepted late.
    fn occupy(&mut self, slot: Instant, interval: Duration) {
        self.next = Some(slot + interval);
    }

    fn accept(&mut self, now: Instant, interval: Duration) -> bool {
        let Some(next) = self.next else {
            self.next = Some(now + interval);
            return true;
        };
        if now + interval / EARLY_TOLERANCE < next {
            return false;
        }
        let following = next + interval;
        // After a long pause, start a new grid instead of accepting a burst.
        self.next = Some(if following > now {
            following
        } else {
            now + interval
        });
        true
    }
}

/// A warning that can repeat on every frame is logged at most this often.
const WARN_PERIOD: Duration = Duration::from_secs(60);

/// Keeps a warning that repeats from flooding the log.
#[derive(Debug, Default)]
struct RepeatedWarning {
    last: Option<Instant>,
    skipped: u32,
}

impl RepeatedWarning {
    /// Whether to log the warning now; if so, how many were skipped since the last one.
    fn report(&mut self, now: Instant) -> Option<u32> {
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < WARN_PERIOD)
        {
            self.skipped += 1;
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.skipped))
    }

    fn warn(&mut self, now: Instant, message: std::fmt::Arguments) {
        match self.report(now) {
            Some(0) => log::warn!("{message}"),
            Some(skipped) => log::warn!("{message} ({skipped} more since the last report)"),
            None => {}
        }
    }
}

pub struct CaptureFlags {
    /// Updated live by the UI; read once per frame.
    pub plan: Arc<Mutex<Arc<SourcePlan>>>,
    pub bus: Arc<ColorBus>,
    /// FPS the session was started with, which is what the OS limits it to.
    pub session_fps: u32,
    /// Whether the OS limits the frame rate (`MinUpdateInterval`) for this session.
    pub os_throttled: bool,
    /// Why the session is about to end by itself; see [`ZoneCapture::end`].
    pub ended: Arc<OnceLock<String>>,
}

/// What the capture callback and the late-frame thread share. The D3D11 immediate context
/// isn't thread-safe, so every use of it, and of the staging textures, is under the lock.
struct Shared {
    state: Mutex<State>,
    /// Signals the late-frame thread: a frame is pending, or the session ends.
    wake: Condvar,
    bus: Arc<ColorBus>,
}

struct State {
    context: ID3D11DeviceContext,
    samplers: Vec<ZoneSampler>,
    /// The lines the black bars are found from, and what they have shown so far.
    strips: StripSampler,
    bars: BarsTracker,
    /// Size of the last frame; the bars are in pixels, so a new size starts them over.
    frame_size: Option<(u32, u32)>,
    /// When the lines were last read. Taken at the read, not at the copy: a frame that is
    /// dropped before it is read must not use up the reading.
    last_strips: Option<Instant>,
    /// Shared with the late-frame thread: a frame it publishes uses up a slot too.
    limiter: FrameLimiter,
    /// A frame that was copied but not read back because of the frame limiter.
    pending: Option<Pending>,
    closed: bool,
    strip_warning: RepeatedWarning,
    late_warning: RepeatedWarning,
}

struct Pending {
    due: Instant,
    interval: Duration,
    plan: Arc<SourcePlan>,
}

impl Shared {
    /// Reads back every zone copied by the last `copy_zone` calls and publishes the colors.
    fn read_and_publish(&self, state: &mut State, plan: &SourcePlan) -> anyhow::Result<()> {
        let State {
            context,
            samplers,
            strips,
            bars,
            last_strips,
            strip_warning,
            ..
        } = state;
        for (zone, sampler) in plan.zones.iter().zip(samplers) {
            let colors = sampler.read(context, zone.edge.is_vertical(), plan.sample_stride)?;
            self.bus.publish(zone.key, colors);
        }

        // The bars found here are used from the next frame on, which doesn't matter: a
        // change takes several readings anyway.
        if strips.is_copied() {
            let now = Instant::now();
            *last_strips = Some(now);
            match strips.read(context) {
                Ok(Some(lines)) => {
                    bars.update(detect(&lines.columns, &lines.rows, &plan.bars), now);
                }
                Ok(None) => {}
                Err(err) => strip_warning.warn(
                    now,
                    format_args!("failed to read the lines for black bars: {err:#}"),
                ),
            }
        }
        Ok(())
    }

    /// Publishes the last frame the limiter held back once its time has come, unless a
    /// newer frame replaced it. Without this, the glow would stay on the previous colors
    /// when the screen stops changing right after a dropped frame, because the OS sends
    /// frames only when the content changes.
    fn publish_late_frames(&self) {
        let mut state = self.state.lock();
        loop {
            if state.closed {
                return;
            }
            let Some(due) = state.pending.as_ref().map(|p| p.due) else {
                self.wake.wait(&mut state);
                continue;
            };
            if Instant::now() < due {
                self.wake.wait_until(&mut state, due);
                continue;
            }
            let pending = state.pending.take().expect("checked above");
            state.limiter.occupy(pending.due, pending.interval);
            if let Err(err) = self.read_and_publish(&mut state, &pending.plan) {
                state.late_warning.warn(
                    Instant::now(),
                    format_args!("failed to read a late frame: {err:#}"),
                );
            }
        }
    }

    /// Stops the late-frame thread; it ends after the frame it may be reading now.
    fn close(&self) {
        {
            let mut state = self.state.lock();
            state.closed = true;
            state.pending = None;
        }
        self.wake.notify_all();
    }
}

/// Samples the capture zones of one source monitor on every (throttled) frame.
pub struct ZoneCapture {
    plan: Arc<Mutex<Arc<SourcePlan>>>,
    shared: Arc<Shared>,
    late_frames: Option<std::thread::JoinHandle<()>>,
    session_fps: u32,
    os_throttled: bool,
    device: ID3D11Device,
    ended: Arc<OnceLock<String>>,
}

impl GraphicsCaptureApiHandler for ZoneCapture {
    type Flags = CaptureFlags;
    type Error = anyhow::Error;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        // The context is used from the capture thread and the late-frame thread, one at a
        // time under a lock; this also guards against the capture API using it meanwhile.
        match ctx.device.cast::<ID3D11Multithread>() {
            // SAFETY: plain COM call on a live interface. It returns the previous setting.
            Ok(multithread) => _ = unsafe { multithread.SetMultithreadProtected(true) },
            Err(err) => log::warn!("the capture device has no multithread protection: {err}"),
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                context: ctx.device_context,
                samplers: Vec::new(),
                strips: StripSampler::default(),
                bars: BarsTracker::default(),
                frame_size: None,
                last_strips: None,
                limiter: FrameLimiter::default(),
                pending: None,
                closed: false,
                strip_warning: RepeatedWarning::default(),
                late_warning: RepeatedWarning::default(),
            }),
            wake: Condvar::new(),
            bus: ctx.flags.bus,
        });
        let late_frames = std::thread::Builder::new()
            .name("sideglow-late-frames".into())
            .spawn({
                let shared = shared.clone();
                move || shared.publish_late_frames()
            })?;
        Ok(Self {
            plan: ctx.flags.plan,
            shared,
            late_frames: Some(late_frames),
            session_fps: ctx.flags.session_fps,
            os_throttled: ctx.flags.os_throttled,
            device: ctx.device,
            ended: ctx.flags.ended,
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        // An error ends the session.
        let result = self.sample_frame(frame);
        if let Err(err) = &result {
            self.end(format!("{err:#}"));
        }
        result
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        log::info!("capture item closed");
        self.end("capture item closed".to_owned());
        Ok(())
    }
}

impl ZoneCapture {
    /// The session ends by itself: the capture thread quits right after this callback.
    ///
    /// Tells the UI, which would otherwise not notice on a still screen: dropping this
    /// handler can't do it, since the UI holds the handler until it has noticed. The thread
    /// is still running when the UI wakes, so the flag makes it look again until it ends.
    /// The reason is for when the thread gets stuck and its result never comes.
    fn end(&self, reason: String) {
        let _ = self.ended.set(reason);
        self.shared.close();
        self.shared.bus.wake();
    }

    fn sample_frame(&mut self, frame: &Frame) -> anyhow::Result<()> {
        let (width, height) = (frame.width(), frame.height());
        // Nothing to sample, and an empty texture can't be created to copy it.
        if width == 0 || height == 0 {
            return Ok(());
        }
        let plan = self.plan.lock().clone();

        // The OS already delivers frames at the session's FPS where MinUpdateInterval is
        // available, so a second limiter would only drop frames by chance. It is needed
        // without that support, and while the FPS setting differs from the session's (the
        // interval is fixed per session and a changed value restarts it after a delay).
        let limited = !self.os_throttled || plan.target_fps != self.session_fps;
        let interval = frame_interval(plan.target_fps);

        let texture = FrameTexture::new(frame.as_raw_texture())?;
        let mut state = self.shared.state.lock();
        let now = Instant::now();
        let accepted = !limited || state.limiter.accept(now, interval);
        // The copies below overwrite what a pending frame would read.
        state.pending = None;
        state
            .samplers
            .resize_with(plan.zones.len(), ZoneSampler::default);

        let auto = plan.bars.mode == BlackBarsMode::Auto;
        if !auto || state.frame_size != Some((width, height)) {
            state.bars.reset();
        }
        state.frame_size = Some((width, height));

        // Queue every copy before reading any of them back. A frame that the limiter drops
        // is still copied (a small GPU copy) and read back later if nothing newer arrives.
        {
            let State {
                context,
                samplers,
                strips,
                bars,
                last_strips,
                ..
            } = &mut *state;

            // The lines go first, so the wait for the first zone covers them too. A reading
            // is due when the last one is old enough, and a copy that was dropped without
            // being read is made again.
            if auto && last_strips.is_none_or(|t| now.duration_since(t) >= DETECT_INTERVAL) {
                strips.copy(&self.device, context, &texture)?;
            } else {
                strips.discard();
            }

            let insets = match plan.bars.mode {
                BlackBarsMode::Off => Insets::default(),
                BlackBarsMode::Auto => bars.insets(),
                BlackBarsMode::Manual => Insets::from_manual(width, height, &plan.bars.manual),
            };
            self.shared.bus.publish_bars(
                plan.source,
                SourceBars {
                    insets,
                    frame: (width, height),
                },
            );
            // The rectangle and the segments are decided here, with the copy, and stay with it
            // until it is read, even if the bars change before a late frame is published.
            let content = content_rect(width, height, insets);
            for (zone, sampler) in plan.zones.iter().zip(samplers) {
                let (rect, spans) = zone_geometry((width, height), content, zone);
                sampler.copy_zone(&self.device, context, &texture, rect, spans)?;
            }
        }

        if accepted {
            self.shared.read_and_publish(&mut state, &plan)?;
        } else if let Some(due) = state.limiter.due() {
            // The capture pool hands this surface out again after the callback, so the
            // queued copy must reach the GPU now, not at the later read.
            // SAFETY: the context is used under the state lock only.
            unsafe { state.context.Flush() };
            state.pending = Some(Pending {
                due,
                interval,
                plan,
            });
            self.shared.wake.notify_one();
        }
        Ok(())
    }
}

impl Drop for ZoneCapture {
    fn drop(&mut self) {
        self.shared.close();
        if let Some(thread) = self.late_frames.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames arriving every `period_us` microseconds, with a repeating jitter pattern;
    /// returns how many `FrameLimiter` accepts out of `count`.
    fn accepted(period_us: u64, jitter_us: &[i64], count: u64, fps: u32) -> u64 {
        let start = Instant::now();
        let interval = frame_interval(fps);
        let mut limiter = FrameLimiter::default();
        (0..count)
            .filter(|&i| {
                let jitter = jitter_us[i as usize % jitter_us.len()];
                let at = (i * period_us) as i64 + jitter + 10_000;
                limiter.accept(start + Duration::from_micros(at as u64), interval)
            })
            .count() as u64
    }

    #[test]
    fn halves_a_60_hz_stream_for_30_fps() {
        let n = accepted(16_667, &[0], 600, 30);
        assert!((299..=301).contains(&n), "{n}");
    }

    #[test]
    fn limits_a_60_hz_stream_to_50_fps_without_passing_everything() {
        // 600 frames last 10 s, so about 500 are due.
        let n = accepted(16_667, &[0], 600, 50);
        assert!((498..=502).contains(&n), "{n}");
    }

    #[test]
    fn jitter_does_not_drop_frames_that_already_arrive_at_the_rate() {
        // 30 fps delivered at 30 fps with +-1.5 ms of jitter.
        let n = accepted(33_333, &[0, -1_500, 1_500, -700, 900], 300, 30);
        assert_eq!(n, 300);
    }

    #[test]
    fn a_late_frame_uses_up_its_slot() {
        let start = Instant::now();
        let interval = Duration::from_millis(20);
        let mut limiter = FrameLimiter::default();
        assert!(limiter.accept(start, interval));
        // Dropped at 16.7 ms; it is published late, at the slot at 20 ms.
        assert!(!limiter.accept(start + Duration::from_micros(16_700), interval));
        limiter.occupy(limiter.due().unwrap(), interval);
        // The next 60 Hz frame (33.3 ms) belongs to the slot at 40 ms: dropped.
        assert!(!limiter.accept(start + Duration::from_micros(33_300), interval));
        assert!(limiter.accept(start + Duration::from_millis(50), interval));
    }

    #[test]
    fn a_repeated_warning_is_logged_once_per_period_with_the_skipped_count() {
        let start = Instant::now();
        let mut warning = RepeatedWarning::default();
        assert_eq!(warning.report(start), Some(0));
        assert_eq!(warning.report(start + Duration::from_millis(250)), None);
        assert_eq!(warning.report(start + WARN_PERIOD / 2), None);
        // The period counts from the last report, not from the last skipped one.
        assert_eq!(warning.report(start + WARN_PERIOD), Some(2));
        assert_eq!(warning.report(start + WARN_PERIOD * 3), Some(0));
    }

    #[test]
    fn a_pause_starts_a_new_grid() {
        let start = Instant::now();
        let interval = Duration::from_millis(33);
        let mut limiter = FrameLimiter::default();
        assert!(limiter.accept(start, interval));
        assert!(!limiter.accept(start + Duration::from_millis(10), interval));
        // Long after the grid, one frame is accepted, not a burst.
        let late = start + Duration::from_secs(5);
        assert!(limiter.accept(late, interval));
        assert!(!limiter.accept(late + Duration::from_millis(5), interval));
    }
}
