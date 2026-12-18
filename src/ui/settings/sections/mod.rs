//! The sections of the settings window, one module each.

pub mod black_bars;
pub mod capture;
pub mod general;
pub mod look;
pub mod monitors;
pub mod outputs;

use eframe::egui;

/// A section that starts open. The id is fixed: a header named by its text would lose its
/// state with the language.
pub fn section(
    ui: &mut egui::Ui,
    title: impl Into<egui::WidgetText>,
    id: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    egui::CollapsingHeader::new(title)
        .id_salt(id)
        .default_open(true)
        .show(ui, add);
}
