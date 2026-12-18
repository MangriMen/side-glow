//! What the glow windows share: the glow of an output (`glow_window`) and the glow on the
//! black bars (`bars`).

use crate::colors::Rgb;
use eframe::egui::{Color32, Rgba};

pub mod bars;
pub mod fade;
pub mod look;
pub mod repaint;

/// Premultiplied color with the given alpha, as egui expects.
pub fn to_color32(rgb: Rgb, alpha: f32) -> Color32 {
    let a = alpha.clamp(0.0, 1.0);
    Rgba::from_rgba_premultiplied(rgb[0] * a, rgb[1] * a, rgb[2] * a, a).into()
}
