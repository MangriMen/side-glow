use super::SourcePlan;
use super::sampler::ZoneSampler;
use crate::display::layout::capture_zone;
use crate::glow::bus::ColorBus;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;

/// A frame may arrive this much (as a fraction of the interval) before its slot and still
/// be accepted: frame delivery jitters, and a strict check would drop every other frame
/// when the OS already delivers at about the requested rate.
const EARLY_TOLERANCE: u32 = 8;

/// Accepts frames at no more than a given rate, on a fixed time grid, so the accepted rate
/// doesn't depend on when a frame happens to arrive within its slot.
#[derive(Debug, Default)]
struct FrameLimiter {
    next: Option<Instant>,
}

impl FrameLimiter {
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

pub struct CaptureFlags {
    /// Updated live by the UI; read once per frame.
    pub plan: Arc<Mutex<Arc<SourcePlan>>>,
    pub bus: Arc<ColorBus>,
    /// FPS the session was started with, which is what the OS limits it to.
    pub session_fps: u32,
    /// Whether the OS limits the frame rate (MinUpdateInterval) for this session.
    pub os_throttled: bool,
}

/// Samples the capture zones of one source monitor on every (throttled) frame.
pub struct ZoneCapture {
    plan: Arc<Mutex<Arc<SourcePlan>>>,
    bus: Arc<ColorBus>,
    session_fps: u32,
    os_throttled: bool,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    samplers: Vec<ZoneSampler>,
    limiter: FrameLimiter,
}

impl GraphicsCaptureApiHandler for ZoneCapture {
    type Flags = CaptureFlags;
    type Error = anyhow::Error;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            plan: ctx.flags.plan,
            bus: ctx.flags.bus,
            session_fps: ctx.flags.session_fps,
            os_throttled: ctx.flags.os_throttled,
            device: ctx.device,
            context: ctx.device_context,
            samplers: Vec::new(),
            limiter: FrameLimiter::default(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let plan = self.plan.lock().clone();

        // The OS already delivers frames at the session's FPS where MinUpdateInterval is
        // available, so a second limiter would only drop frames by chance. It is needed
        // without that support, and while the FPS setting differs from the session's (the
        // interval is fixed per session and a changed value restarts it after a delay).
        if !self.os_throttled || plan.target_fps != self.session_fps {
            let interval = Duration::from_secs(1) / plan.target_fps.max(1);
            if !self.limiter.accept(Instant::now(), interval) {
                return Ok(());
            }
        }

        self.samplers
            .resize_with(plan.zones.len(), ZoneSampler::default);
        let texture = frame.as_raw_texture();
        let (width, height) = (frame.width(), frame.height());

        // Queue every copy before reading any of them back.
        for (zone, sampler) in plan.zones.iter().zip(&mut self.samplers) {
            let rect = capture_zone(width, height, zone.edge, zone.depth_px);
            sampler.copy_zone(&self.device, &self.context, texture, rect)?;
        }
        for (zone, sampler) in plan.zones.iter().zip(&mut self.samplers) {
            let colors = sampler.read(
                &self.context,
                zone.edge.is_vertical(),
                &zone.spans,
                plan.sample_stride,
            )?;
            self.bus.publish(zone.key, colors);
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        log::info!("capture item closed");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames arriving every `period_us` microseconds, with a repeating jitter pattern;
    /// returns how many `FrameLimiter` accepts out of `count`.
    fn accepted(period_us: u64, jitter_us: &[i64], count: u64, fps: u32) -> u64 {
        let start = Instant::now();
        let interval = Duration::from_secs(1) / fps;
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
