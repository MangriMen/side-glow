use super::Rgb;
use std::sync::LazyLock;

/// sRGB-encoded byte → linear light.
pub static SRGB_TO_LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let c = i as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    })
});

/// Applies saturation and brightness in linear light.
pub fn adjust(rgb: Rgb, brightness: f32, saturation: f32) -> Rgb {
    let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    rgb.map(|c| ((luma + (c - luma) * saturation) * brightness).clamp(0.0, 1.0))
}

/// Linear light at and below which a glow color is fully transparent (sRGB ~25). Close to
/// the default Auto bar threshold (24), so what counts as a black bar also counts as black.
pub const BLACK_LO: f32 = 0.01;
/// Linear light at and above which a glow color is fully opaque (sRGB ~52). Kept low so
/// dark scenes still glow, also with Brightness above 1.
pub const BLACK_HI: f32 = 0.035;

/// How much of a glow color is light rather than black: 0 for black, 1 from `hi` up.
/// Uses the brightest channel, so a saturated dark blue is not mistaken for black.
pub fn light_alpha(rgb: Rgb, lo: f32, hi: f32) -> f32 {
    smoothstep((rgb[0].max(rgb[1]).max(rgb[2]) - lo) / (hi - lo))
}

/// Hermite smoothstep of `t` in `0.0..=1.0`; `t` outside it is clamped.
pub fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lut_endpoints() {
        assert_eq!(SRGB_TO_LINEAR[0], 0.0);
        assert!((SRGB_TO_LINEAR[255] - 1.0).abs() < 1e-6);
        assert!((SRGB_TO_LINEAR[128] - 0.2158).abs() < 1e-3);
    }

    #[test]
    fn smoothstep_keeps_the_ends_and_the_middle() {
        assert_eq!(smoothstep(0.0), 0.0);
        assert_eq!(smoothstep(1.0), 1.0);
        assert!((smoothstep(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(smoothstep(-1.0), 0.0);
        assert_eq!(smoothstep(2.0), 1.0);
    }

    #[test]
    fn light_alpha_is_zero_for_black_and_one_for_light() {
        assert_eq!(light_alpha([0.0; 3], BLACK_LO, BLACK_HI), 0.0);
        assert_eq!(light_alpha([BLACK_LO; 3], BLACK_LO, BLACK_HI), 0.0);
        assert_eq!(light_alpha([BLACK_HI; 3], BLACK_LO, BLACK_HI), 1.0);
        assert_eq!(light_alpha([1.0; 3], BLACK_LO, BLACK_HI), 1.0);
    }

    #[test]
    fn light_alpha_rises_with_the_brightest_channel() {
        let mut last = 0.0;
        for step in 0..=100 {
            let v = step as f32 / 100.0 * 0.05;
            let alpha = light_alpha([0.0, v, 0.0], BLACK_LO, BLACK_HI);
            assert!(alpha >= last, "{v}: {alpha} < {last}");
            last = alpha;
        }
        // A saturated dark blue (sRGB ~40) is light, not black.
        assert!(light_alpha([0.0, 0.0, 0.02], BLACK_LO, BLACK_HI) > 0.2);
        // The channel order does not matter.
        assert_eq!(
            light_alpha([0.02, 0.0, 0.0], BLACK_LO, BLACK_HI),
            light_alpha([0.0, 0.0, 0.02], BLACK_LO, BLACK_HI)
        );
    }

    #[test]
    fn zero_saturation_is_gray() {
        let [r, g, b] = adjust([1.0, 0.0, 0.0], 1.0, 0.0);
        assert!((r - g).abs() < 1e-6 && (g - b).abs() < 1e-6);
    }
}
