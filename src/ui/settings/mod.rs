//! The settings window shown in the root viewport.

mod bars_preview;
mod monitor_map;
mod sections;
mod status;
mod widgets;

use crate::capture::SessionStatus;
use crate::colors::bus::ColorBus;
use crate::config::Config;
use crate::config::store::Notice;
use crate::display::MonitorInfo;
use crate::display::layout::ResolvedOutput;
use crate::i18n::{Key, tr, tr_args};
use eframe::egui;
use sections::black_bars::black_bars_section;
use sections::capture::capture_section;
use sections::general::general_section;
use sections::look::look_section;
use sections::monitors::monitors_section;
use sections::outputs::outputs_section;
use sections::section;
use status::{notice_text, status_line};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    TogglePause,
    Quit,
    ResetDefaults,
    /// Rebuild the outputs from the monitor layout once (manual layout mode).
    DetectLayout,
    SetAutostart(bool),
}

pub struct SettingsView<'a> {
    pub config: &'a mut Config,
    pub monitors: &'a [MonitorInfo],
    pub outputs: &'a [ResolvedOutput],
    pub status: &'a [(String, SessionStatus)],
    pub bus: &'a ColorBus,
    pub paused: bool,
    pub autostart: bool,
    /// A problem with the config file, if there is one.
    pub notice: Option<&'a Notice>,
}

pub fn show(ui: &mut egui::Ui, view: &mut SettingsView) -> Option<SettingsAction> {
    let mut action = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        if let Some(notice) = view.notice {
            ui.colored_label(ui.visuals().warn_fg_color, notice_text(notice));
        }
        status_line(ui, view.status, view.paused);
        ui.add_space(4.0);

        section(ui, tr(Key::SectionMonitors), "monitors", |ui| {
            monitors_section(ui, view.config, view.monitors, view.outputs, view.bus);
        });
        section(ui, tr(Key::SectionLook), "look", |ui| {
            look_section(ui, view.config);
        });
        section(ui, tr(Key::SectionCapture), "capture", |ui| {
            capture_section(ui, &mut view.config.capture);
        });
        section(ui, tr(Key::SectionBlackBars), "black-bars", |ui| {
            black_bars_section(ui, view.config, view.monitors, view.bus);
        });
        let outputs_title = tr_args(
            Key::SectionOutputs,
            &[("count", &view.config.outputs.len())],
        );
        section(ui, outputs_title, "outputs", |ui| {
            if let Some(a) = outputs_section(ui, view.config, view.monitors) {
                action = Some(a);
            }
        });

        ui.separator();
        if let Some(a) = general_section(ui, view) {
            action = Some(a);
        }
    });
    action
}
