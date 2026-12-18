//! The lines at the top of the settings window: config problems and the state of the captures.

use crate::capture::SessionStatus;
use crate::config::store::Notice;
use crate::i18n::{Key, tr, tr_args};
use eframe::egui::{self, Color32, Sense};

/// The notice worded in the current language.
pub(super) fn notice_text(notice: &Notice) -> String {
    match notice {
        Notice::ReadFailed { error } => tr_args(Key::NoticeReadFailed, &[("error", error)]),
        Notice::NewerVersion { version } => {
            tr_args(Key::NoticeNewerVersion, &[("version", version)])
        }
        Notice::InvalidMoved { message, backup } => tr_args(
            Key::NoticeInvalidMoved,
            &[("message", message), ("path", backup)],
        ),
        Notice::InvalidStuck { message, error } => tr_args(
            Key::NoticeInvalidStuck,
            &[("message", message), ("error", error)],
        ),
        Notice::SaveFailed { error } => tr_args(Key::NoticeSaveFailed, &[("error", error)]),
    }
}

pub(super) fn status_line(ui: &mut egui::Ui, status: &[(String, SessionStatus)], paused: bool) {
    if paused {
        ui.colored_label(ui.visuals().warn_fg_color, tr(Key::StatusPaused));
        return;
    }
    if status.is_empty() {
        ui.colored_label(ui.visuals().warn_fg_color, tr(Key::StatusNothing));
    }
    for (name, state) in status {
        let (color, text) = match state {
            SessionStatus::Running => (
                Color32::from_rgb(80, 200, 120),
                tr(Key::StatusRunning).to_owned(),
            ),
            SessionStatus::Starting => (
                ui.visuals().warn_fg_color,
                tr(Key::StatusStarting).to_owned(),
            ),
            SessionStatus::Failed(err) => (
                ui.visuals().error_fg_color,
                tr_args(Key::StatusError, &[("error", err)]),
            ),
        };
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            ui.label(format!("{name}: {text}"));
        });
    }
}
