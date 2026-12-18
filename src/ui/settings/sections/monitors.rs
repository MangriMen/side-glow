//! The monitor map and the switches of the layout and the previews.

use crate::colors::bus::ColorBus;
use crate::config::Config;
use crate::display::MonitorInfo;
use crate::display::layout::ResolvedOutput;
use crate::i18n::{Key, tr};
use crate::ui::settings::monitor_map::monitor_map;
use crate::ui::settings::widgets::checkbox;
use eframe::egui;

pub fn monitors_section(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
    outputs: &[ResolvedOutput],
    bus: &ColorBus,
) {
    monitor_map(ui, config, monitors, outputs, bus);
    checkbox(
        ui,
        &mut config.auto_layout,
        tr(Key::AutoLayout),
        tr(Key::HelpAutoLayout),
    );
    checkbox(
        ui,
        &mut config.show_zone_preview,
        tr(Key::ShowZonePreview),
        tr(Key::HelpZonePreview),
    );
    checkbox(
        ui,
        &mut config.hide_from_capture,
        tr(Key::HideFromCapture),
        tr(Key::HelpHideFromCapture),
    );
    checkbox(
        ui,
        &mut config.hide_preview_from_capture,
        tr(Key::HidePreviewFromCapture),
        tr(Key::HelpHidePreviewFromCapture),
    );
}
