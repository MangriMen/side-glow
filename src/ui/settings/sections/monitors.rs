//! The monitor map and the switches of the layout and the previews.

use crate::colors::bus::ColorBus;
use crate::config::Config;
use crate::display::MonitorInfo;
use crate::display::layout::ResolvedOutput;
use crate::i18n::{Key, tr};
use crate::ui::settings::monitor_map::monitor_map;
use eframe::egui;

pub fn monitors_section(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
    outputs: &[ResolvedOutput],
    bus: &ColorBus,
) {
    monitor_map(ui, config, monitors, outputs, bus);
    ui.checkbox(&mut config.auto_layout, tr(Key::AutoLayout))
        .on_hover_text(tr(Key::HelpAutoLayout));
    ui.checkbox(&mut config.show_zone_preview, tr(Key::ShowZonePreview))
        .on_hover_text(tr(Key::HelpZonePreview));
    ui.checkbox(&mut config.hide_from_capture, tr(Key::HideFromCapture))
        .on_hover_text(tr(Key::HelpHideFromCapture));
    ui.checkbox(
        &mut config.hide_preview_from_capture,
        tr(Key::HidePreviewFromCapture),
    )
    .on_hover_text(tr(Key::HelpHidePreviewFromCapture));
}
