//! When a glow window draws again.

use eframe::egui;
use std::time::Duration;

/// Highest frame rate while smoothing towards new colors. A soft glow gains nothing from
/// the monitor's full refresh rate, and each repaint presents a full-screen window.
const MAX_ANIMATION_FPS: u32 = 60;

/// Smoothing interpolates between colors that arrive `capture_fps` times a second, so twice
/// that rate is already smooth, and a lower capture rate saves redraws.
pub(super) fn animation_frame(capture_fps: u32) -> Duration {
    Duration::from_secs(1) / (capture_fps.saturating_mul(2)).clamp(1, MAX_ANIMATION_FPS)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repaint {
    /// A fade runs: every frame of the monitor, however the capture is paced.
    EveryFrame,
    /// The colors are smoothed towards new ones: at the animation rate.
    After(Duration),
    /// Settled: when new colors come.
    Idle,
}

impl Repaint {
    pub fn after_frame(fading: bool, animating: bool, animation_frame: Duration) -> Self {
        if fading {
            Self::EveryFrame
        } else if animating {
            Self::After(animation_frame)
        } else {
            Self::Idle
        }
    }

    pub fn request(self, ctx: &egui::Context) {
        match self {
            Self::EveryFrame => ctx.request_repaint(),
            Self::After(frame) => ctx.request_repaint_after(frame),
            Self::Idle => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_follows_the_capture_rate_up_to_60() {
        assert_eq!(animation_frame(10), Duration::from_millis(50));
        assert_eq!(animation_frame(30), Duration::from_secs(1) / 60);
        assert_eq!(animation_frame(144), Duration::from_secs(1) / 60);
        assert_eq!(animation_frame(0), Duration::from_secs(1));
    }

    #[test]
    fn a_fade_repaints_every_frame_and_smoothing_at_the_animation_rate() {
        let frame = Duration::from_millis(50);
        assert_eq!(Repaint::after_frame(true, true, frame), Repaint::EveryFrame);
        assert_eq!(
            Repaint::after_frame(true, false, frame),
            Repaint::EveryFrame
        );
        assert_eq!(
            Repaint::after_frame(false, true, frame),
            Repaint::After(frame)
        );
        assert_eq!(Repaint::after_frame(false, false, frame), Repaint::Idle);
    }
}
