//! Small reusable controls.

use super::help;
use crate::config::MonitorId;
use crate::display::MonitorInfo;
use eframe::egui::{self, emath::Numeric};
use std::ops::RangeInclusive;

pub fn slider<T: Numeric>(
    ui: &mut egui::Ui,
    value: &mut T,
    range: RangeInclusive<T>,
    label: &str,
    help: &str,
) {
    ui.add(egui::Slider::new(value, range).text(label))
        .on_hover_text(help);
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
            .on_hover_text(help::OVERRIDES)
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
                ui.weak(format!("global: {global}"));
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
    name: impl Fn(T) -> &'static str,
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
