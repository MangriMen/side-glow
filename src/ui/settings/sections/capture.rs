//! How the screen is sampled: zones, depth, rate.

use crate::config::{CaptureConfig, FPS_RANGE, SEGMENTS_RANGE, STRIDE_RANGE, ZONE_DEPTH_RANGE};
use crate::i18n::{Key, tr};
use crate::ui::settings::widgets::slider;
use eframe::egui;

pub fn capture_section(ui: &mut egui::Ui, capture: &mut CaptureConfig) {
    slider(
        ui,
        &mut capture.segments,
        SEGMENTS_RANGE,
        tr(Key::Segments),
        tr(Key::HelpZones),
    );
    ui.add(
        egui::Slider::new(&mut capture.zone_depth_px, ZONE_DEPTH_RANGE)
            .text(tr(Key::SamplingDepth))
            .suffix(tr(Key::UnitPx)),
    )
    .on_hover_text(tr(Key::HelpZoneDepth));
    slider(
        ui,
        &mut capture.target_fps,
        FPS_RANGE,
        tr(Key::CaptureFps),
        tr(Key::HelpFps),
    );
    slider(
        ui,
        &mut capture.sample_stride,
        STRIDE_RANGE,
        tr(Key::SampleStride),
        tr(Key::HelpStride),
    );
}
