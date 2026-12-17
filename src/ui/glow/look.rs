//! What the glow of an output and the glow on the black bars draw alike: the look of the
//! colors and their smoothing.

use super::repaint::animation_frame;
use crate::colors::Rgb;
use crate::colors::color::adjust;
use crate::colors::smoothing::Smoother;
use crate::config::{GlowMode, LookConfig};
use crate::ui::glow_mesh::MeshLook;
use std::time::Duration;

/// The settings a glow window draws its colors with.
#[derive(Clone, Debug, PartialEq)]
pub struct GlowLook {
    pub opacity: f32,
    /// Overlay only: dark parts of the glow fade out instead of dimming what is below.
    pub black_transparent: bool,
    pub brightness: f32,
    pub saturation: f32,
    pub smoothing_ms: f32,
    pub animation_frame: Duration,
    /// The glow fades out while the cursor is on it.
    pub fade_on_hover: bool,
    pub fade_ms: f32,
}

impl GlowLook {
    /// The global look; a window replaces with its own what it has (an output its
    /// overrides, the bars glow its opacity and fade).
    pub fn of(look: &LookConfig, capture_fps: u32) -> Self {
        Self {
            opacity: look.opacity,
            black_transparent: look.black_transparent,
            brightness: look.brightness,
            saturation: look.saturation,
            smoothing_ms: look.smoothing_ms,
            animation_frame: animation_frame(capture_fps),
            fade_on_hover: look.fade_on_hover,
            fade_ms: look.fade_ms,
        }
    }

    pub fn mesh(&self, backing: GlowMode, fade: f32) -> MeshLook {
        MeshLook {
            backing,
            opacity: self.opacity,
            black_transparent: self.black_transparent,
            fade,
        }
    }
}

/// The colors of one glow: the latest ones, adjusted to the look and smoothed.
#[derive(Default)]
pub struct GlowColors {
    smoother: Smoother,
    /// The adjusted colors, kept between frames so that a frame allocates nothing.
    target: Vec<Rgb>,
}

impl GlowColors {
    /// Moves towards `latest`; returns whether still animating.
    pub fn step(&mut self, latest: &[Rgb], look: &GlowLook, now: f64) -> bool {
        self.target.clear();
        self.target.extend(
            latest
                .iter()
                .map(|&c| adjust(c, look.brightness, look.saturation)),
        );
        self.smoother.step(&self.target, now, look.smoothing_ms)
    }

    pub fn colors(&self) -> &[Rgb] {
        self.smoother.colors()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_adjusted_before_smoothing() {
        let mut look = GlowLook::of(&LookConfig::default(), 30);
        look.brightness = 0.5;
        look.saturation = 1.0;
        look.smoothing_ms = 0.0;
        let mut colors = GlowColors::default();
        let gray = [[0.8; 3]];
        assert!(!colors.step(&gray, &look, 0.0));
        assert_eq!(colors.colors(), [adjust(gray[0], 0.5, 1.0)]);
        // A row of another length starts over at once.
        assert!(!colors.step(&[[0.2; 3], [0.4; 3]], &look, 0.1));
        assert_eq!(colors.colors().len(), 2);
    }
}
