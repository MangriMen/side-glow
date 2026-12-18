//! Fading a glow out while the cursor is on it.

use crate::colors::color::smoothstep;

/// Largest time step of the fade at once: after a pause the first frame would otherwise
/// finish the whole fade.
const MAX_STEP_SECS: f64 = 0.05;

/// The hover fade of one glow: a window, or one bar of the bars glow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fade {
    /// 1 = glow fully shown, 0 = gone; `None` until the first step, which starts at its
    /// target without a fade.
    level: Option<f32>,
    /// Time of the last step, kept only while the fade runs: a new fade starts without a
    /// time step.
    last: Option<f64>,
    /// Whether the glow fades on hover at all, as of the last step. Switching the option
    /// is not animated: the next step starts at its target, as the first one does.
    enabled: Option<bool>,
}

/// One frame of a `Fade`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FadeStep {
    /// Scale of the whole glow, eased: 0 = gone.
    pub fade: f32,
    /// The fade has not reached its target and needs the next frame.
    pub fading: bool,
}

impl Fade {
    /// Moves towards gone while `enabled` and `hovered`, towards shown otherwise, taking
    /// `fade_ms` for the whole way whatever the frame rate.
    pub fn step(&mut self, now: f64, enabled: bool, hovered: bool, fade_ms: f32) -> FadeStep {
        if self.enabled.replace(enabled) != Some(enabled) {
            *self = Self {
                enabled: Some(enabled),
                ..Self::default()
            };
        }
        let target = if enabled && hovered { 0.0 } else { 1.0 };
        let dt = self
            .last
            .map_or(0.0, |last| (now - last).clamp(0.0, MAX_STEP_SECS)) as f32;
        let level = fade_step(self.level.unwrap_or(target), target, dt, fade_ms);
        let fading = still_fading(level, target);
        self.level = Some(level);
        self.last = fading.then_some(now);
        FadeStep {
            // Eased in and out.
            fade: smoothstep(level),
            fading,
        }
    }
}

fn fade_step(current: f32, target: f32, dt: f32, fade_ms: f32) -> f32 {
    if fade_ms <= 0.0 {
        return target;
    }
    let step = dt / (fade_ms / 1000.0);
    if current < target {
        (current + step).min(target)
    } else {
        (current - step).max(target)
    }
}

#[expect(
    clippy::float_cmp,
    reason = "fade_step clamps onto the target, so it lands on it exactly"
)]
fn still_fading(level: f32, target: f32) -> bool {
    level != target
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_runs_for_fade_ms_whatever_the_frame_rate() {
        let run = |fps: f32| {
            let frames = (0.15 * fps).round() as u32;
            let mut level = 1.0;
            for _ in 0..frames {
                level = fade_step(level, 0.0, 1.0 / fps, 150.0);
            }
            level
        };
        assert!(run(30.0).abs() < 1e-4);
        assert!(run(144.0).abs() < 1e-4);
        assert!((fade_step(1.0, 0.0, 0.075, 150.0) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn fade_step_stays_in_range_and_zero_time_is_instant() {
        assert_eq!(fade_step(0.9, 1.0, 5.0, 150.0), 1.0);
        assert_eq!(fade_step(0.1, 0.0, 5.0, 150.0), 0.0);
        assert_eq!(fade_step(1.0, 0.0, 0.0, 150.0), 1.0);
        assert_eq!(fade_step(1.0, 0.0, 0.001, 0.0), 0.0);
        assert_eq!(fade_step(0.0, 1.0, 0.001, 0.0), 1.0);
    }

    fn settled(fade: f32) -> FadeStep {
        FadeStep {
            fade,
            fading: false,
        }
    }

    /// A step of a glow that fades on hover.
    fn step(fade: &mut Fade, now: f64, hovered: bool, fade_ms: f32) -> FadeStep {
        fade.step(now, true, hovered, fade_ms)
    }

    #[test]
    fn the_first_step_starts_at_the_target() {
        assert_eq!(step(&mut Fade::default(), 5.0, false, 150.0), settled(1.0));
        assert_eq!(step(&mut Fade::default(), 5.0, true, 150.0), settled(0.0));
    }

    #[test]
    fn a_fade_starts_without_a_time_step_and_ends_on_its_target() {
        // Times and lengths are exact in binary, so the levels are exact too.
        let mut fade = Fade::default();
        step(&mut fade, 0.0, false, 62.5);
        // However long the glow was settled, the fade starts here.
        let first = step(&mut fade, 10.0, true, 62.5);
        assert_eq!(first.fade, 1.0);
        assert!(first.fading);
        // Half the fade time: halfway, and the easing keeps the middle.
        let half = step(&mut fade, 10.031_25, true, 62.5);
        assert_eq!(half.fade, 0.5);
        assert!(half.fading);
        assert_eq!(step(&mut fade, 10.0625, true, 62.5), settled(0.0));
        // Settled again: the next fade starts without a time step as well.
        let back = step(&mut fade, 20.0, false, 62.5);
        assert_eq!(back.fade, 0.0);
        assert!(back.fading);
    }

    #[test]
    fn a_pause_moves_the_fade_one_capped_step() {
        let mut fade = Fade::default();
        step(&mut fade, 0.0, false, 1000.0);
        step(&mut fade, 0.0, true, 1000.0);
        step(&mut fade, 30.0, true, 1000.0);
        assert_eq!(fade.level, Some(1.0 - MAX_STEP_SECS as f32));
        assert!(step(&mut fade, 30.0, true, 1000.0).fading);
    }

    #[test]
    fn turning_back_midway_goes_back_from_there() {
        let mut fade = Fade::default();
        step(&mut fade, 0.0, false, 62.5);
        step(&mut fade, 0.0, true, 62.5);
        step(&mut fade, 0.031_25, true, 62.5);
        let back = step(&mut fade, 0.046_875, false, 62.5);
        assert_eq!(fade.level, Some(0.75));
        assert!(back.fading);
    }

    #[test]
    fn switching_the_option_is_not_animated() {
        let mut fade = Fade::default();
        step(&mut fade, 0.0, false, 150.0);
        step(&mut fade, 0.0, true, 150.0);
        assert!(step(&mut fade, 0.05, true, 150.0).fading);
        // Turned off midway: shown at once.
        assert_eq!(fade.step(0.1, false, true, 150.0), settled(1.0));
        // Turned on under the cursor: gone at once.
        assert_eq!(step(&mut fade, 0.15, true, 150.0), settled(0.0));
    }
}
