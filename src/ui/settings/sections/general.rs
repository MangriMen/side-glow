//! The settings of the app itself: language, autostart, pause, reset and quit.

use crate::i18n::{Key, Language, tr};
use crate::ui::settings::widgets::combo;
use crate::ui::settings::{SettingsAction, SettingsView};
use eframe::egui;

pub fn general_section(ui: &mut egui::Ui, view: &mut SettingsView) -> Option<SettingsAction> {
    let mut action = None;
    combo(
        ui,
        "language",
        tr(Key::Language),
        tr(Key::HelpLanguage),
        &mut view.config.language,
        &Language::ALL,
        |l| l.label().into(),
    );
    let mut autostart = view.autostart;
    if ui
        .checkbox(&mut autostart, tr(Key::Autostart))
        .on_hover_text(tr(Key::HelpAutostart))
        .changed()
    {
        action = Some(SettingsAction::SetAutostart(autostart));
    }
    ui.horizontal(|ui| {
        let pause_label = tr(if view.paused { Key::Resume } else { Key::Pause });
        if ui
            .button(pause_label)
            .on_hover_text(tr(Key::HelpPause))
            .clicked()
        {
            action = Some(SettingsAction::TogglePause);
        }
        if reset_button(ui) {
            action = Some(SettingsAction::ResetDefaults);
        }
        if ui
            .button(tr(Key::Quit))
            .on_hover_text(tr(Key::HelpQuit))
            .clicked()
        {
            action = Some(SettingsAction::Quit);
        }
    });
    action
}

/// True on the frame the reset is confirmed.
fn reset_button(ui: &mut egui::Ui) -> bool {
    // A first click asks, so the outputs and all tuning aren't lost to a misclick.
    let confirm_id = ui.scope_id().with("confirm-reset");
    let confirming = ui.data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false);
    if confirming {
        if ui
            .button(tr(Key::ResetConfirm))
            .on_hover_text(tr(Key::HelpReset))
            .clicked()
        {
            ui.data_mut(|d| d.remove::<bool>(confirm_id));
            return true;
        }
        if ui.button(tr(Key::Cancel)).clicked() {
            ui.data_mut(|d| d.remove::<bool>(confirm_id));
        }
    } else if ui
        .button(tr(Key::Reset))
        .on_hover_text(tr(Key::HelpReset))
        .clicked()
    {
        ui.data_mut(|d| d.insert_temp(confirm_id, true));
    }
    false
}
