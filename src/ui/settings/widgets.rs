//! Small reusable controls.

use crate::config::{BlackBarsMode, Edge, GlowMode, MonitorId, SegmentMapping};
use crate::display::MonitorInfo;
use crate::i18n::{Key, tr, tr_args};
use eframe::egui::{self, emath::Numeric};
use std::borrow::Cow;
use std::ops::RangeInclusive;

pub fn edge_label(edge: Edge) -> &'static str {
    tr(match edge {
        Edge::Left => Key::EdgeLeft,
        Edge::Right => Key::EdgeRight,
        Edge::Top => Key::EdgeTop,
        Edge::Bottom => Key::EdgeBottom,
    })
}

pub fn backing_label(mode: GlowMode) -> &'static str {
    tr(match mode {
        GlowMode::Overlay => Key::BackingTransparent,
        GlowMode::Dedicated => Key::BackingBlack,
    })
}

pub fn mapping_label(mapping: SegmentMapping) -> &'static str {
    tr(match mapping {
        SegmentMapping::Stretch => Key::MappingStretch,
        SegmentMapping::Aligned => Key::MappingAligned,
    })
}

pub fn bars_mode_label(mode: BlackBarsMode) -> &'static str {
    tr(match mode {
        BlackBarsMode::Off => Key::Off,
        BlackBarsMode::Auto => Key::Auto,
        BlackBarsMode::Manual => Key::Manual,
    })
}

pub fn on_off_label(on: bool) -> &'static str {
    tr(if on { Key::On } else { Key::Off })
}

/// "Use global (value)": an output option that follows the common setting.
pub fn use_global_label(value: &str) -> String {
    tr_args(Key::UseGlobal, &[("value", &value)])
}

/// A slider with a `label`, a `suffix` after the value (`""` for none) and a hover `help`.
pub fn slider<T: Numeric>(
    ui: &mut egui::Ui,
    value: &mut T,
    range: RangeInclusive<T>,
    label: &str,
    help: &str,
    suffix: &str,
) {
    ui.add(egui::Slider::new(value, range).text(label).suffix(suffix))
        .on_hover_text(help);
}

/// A checkbox with a `label` and a hover `help`.
pub fn checkbox(ui: &mut egui::Ui, value: &mut bool, label: &str, help: &str) -> egui::Response {
    ui.checkbox(value, label).on_hover_text(help)
}

/// A per-output value that falls back to the global setting while unchecked.
pub fn override_slider<T: Numeric + std::fmt::Display>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<T>,
    global: T,
    range: RangeInclusive<T>,
) {
    ui.horizontal(|ui| {
        let mut enabled = value.is_some();
        if ui
            .checkbox(&mut enabled, label)
            .on_hover_text(tr(Key::HelpOverrides))
            .changed()
        {
            // Start from the current global value, so ticking the box changes nothing yet.
            *value = enabled.then_some(global);
        }
        match value {
            Some(v) => {
                ui.add(egui::Slider::new(v, range));
            }
            None => {
                ui.weak(tr_args(Key::GlobalValue, &[("value", &global)]));
            }
        }
    });
}

pub fn combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    help: &str,
    value: &mut T,
    options: &[T],
    name: impl Fn(T) -> Cow<'static, str>,
) {
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(name(*value))
            .show_ui(ui, |ui| {
                for &option in options {
                    ui.selectable_value(value, option, name(option));
                }
            })
            .response
            .on_hover_text(help);
        ui.label(label).on_hover_text(help);
    });
}

pub fn monitor_combo(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    help: &str,
    value: &mut MonitorId,
    monitors: &[MonitorInfo],
) {
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(value.display_name().to_owned())
            .show_ui(ui, |ui| {
                for monitor in monitors {
                    let selected = value.matches(&monitor.id);
                    let text = format!(
                        "{} ({}×{})",
                        monitor.id.display_name(),
                        monitor.rect.width(),
                        monitor.rect.height()
                    );
                    if ui.selectable_label(selected, text).clicked() {
                        *value = monitor.id.clone();
                    }
                }
            })
            .response
            .on_hover_text(help);
        ui.label(label).on_hover_text(help);
    });
}
