//! The settings window shown in the root viewport.

mod bars_preview;
mod help;
mod monitor_map;
mod outputs;
mod widgets;

use crate::capture::SessionStatus;
use crate::config::store::Notice;
use crate::config::{
    BARS_MANUAL_RANGE, BARS_MIN_SIZE_RANGE, BARS_THRESHOLD_RANGE, BRIGHTNESS_RANGE, BlackBarsMode,
    CUTOUT_RANGE, CaptureConfig, Config, FADE_MS_RANGE, FPS_RANGE, GLOW_SPREAD_RANGE, GlowMode,
    LookConfig, OPACITY_RANGE, SATURATION_RANGE, SEGMENTS_RANGE, SMOOTHING_RANGE, STRIDE_RANGE,
    ZONE_DEPTH_RANGE,
};
use crate::display::MonitorInfo;
use crate::display::layout::{Insets, ResolvedOutput, source_insets, source_monitors};
use crate::glow::SourceId;
use crate::glow::bus::ColorBus;
use crate::i18n::{Key, Language, tr, tr_args};
use bars_preview::{SourceScheme, bars_preview};
use eframe::egui::{self, Color32, Sense};
use monitor_map::monitor_map;
use outputs::outputs_section;
use widgets::{combo, slider};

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

/// The notice worded in the current language.
fn notice_text(notice: &Notice) -> String {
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

pub fn show(ui: &mut egui::Ui, view: SettingsView) -> Option<SettingsAction> {
    let mut action = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        if let Some(notice) = view.notice {
            ui.colored_label(ui.visuals().warn_fg_color, notice_text(notice));
        }
        status_line(ui, view.status, view.paused);
        ui.add_space(4.0);

        egui::CollapsingHeader::new("Monitors")
            .default_open(true)
            .show(ui, |ui| {
                monitor_map(ui, view.config, view.monitors, view.outputs, view.bus);
                ui.checkbox(&mut view.config.auto_layout, "Automatic layout")
                    .on_hover_text(help::AUTO_LAYOUT);
                ui.checkbox(&mut view.config.show_zone_preview, "Show sampled areas")
                    .on_hover_text(help::ZONE_PREVIEW);
                ui.checkbox(
                    &mut view.config.hide_from_capture,
                    "Hide glow from screenshots",
                )
                .on_hover_text(help::HIDE_FROM_CAPTURE);
                ui.checkbox(
                    &mut view.config.hide_preview_from_capture,
                    "Hide sampled areas from screenshots",
                )
                .on_hover_text(help::HIDE_PREVIEW_FROM_CAPTURE);
            });

        egui::CollapsingHeader::new("Look")
            .default_open(true)
            .show(ui, |ui| {
                // An output can turn the fade on by itself, so its time is shown for that too.
                let fading = view
                    .config
                    .outputs
                    .iter()
                    .any(|o| o.effective_fade(&view.config.look));
                look_section(ui, &mut view.config.look, fading);
            });

        egui::CollapsingHeader::new("Capture")
            .default_open(true)
            .show(ui, |ui| capture_section(ui, &mut view.config.capture));

        egui::CollapsingHeader::new("Black bars")
            .default_open(true)
            .show(ui, |ui| {
                black_bars_section(ui, view.config, view.monitors, view.bus);
            });

        egui::CollapsingHeader::new(format!("Outputs ({})", view.config.outputs.len()))
            .default_open(true)
            .show(ui, |ui| {
                if let Some(a) = outputs_section(ui, view.config, view.monitors) {
                    action = Some(a);
                }
            });

        ui.separator();
        combo(
            ui,
            "language",
            tr(Key::Language),
            tr(Key::HelpLanguage),
            &mut view.config.language,
            &Language::ALL,
            Language::label,
        );
        let mut autostart = view.autostart;
        if ui
            .checkbox(&mut autostart, "Start with Windows")
            .on_hover_text(help::AUTOSTART)
            .changed()
        {
            action = Some(SettingsAction::SetAutostart(autostart));
        }
        ui.horizontal(|ui| {
            let pause_label = if view.paused { "Resume" } else { "Pause" };
            if ui.button(pause_label).on_hover_text(help::PAUSE).clicked() {
                action = Some(SettingsAction::TogglePause);
            }
            // A first click asks, so the outputs and all tuning aren't lost to a misclick.
            let confirm_id = ui.scope_id().with("confirm-reset");
            let confirming = ui.data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false);
            if confirming {
                if ui
                    .button("Really reset?")
                    .on_hover_text(help::RESET)
                    .clicked()
                {
                    action = Some(SettingsAction::ResetDefaults);
                    ui.data_mut(|d| d.remove::<bool>(confirm_id));
                } else if ui.button("Cancel").clicked() {
                    ui.data_mut(|d| d.remove::<bool>(confirm_id));
                }
            } else if ui
                .button("Reset to defaults")
                .on_hover_text(help::RESET)
                .clicked()
            {
                ui.data_mut(|d| d.insert_temp(confirm_id, true));
            }
            if ui.button("Quit").on_hover_text(help::QUIT).clicked() {
                action = Some(SettingsAction::Quit);
            }
        });
    });
    action
}

fn status_line(ui: &mut egui::Ui, status: &[(String, SessionStatus)], paused: bool) {
    if paused {
        ui.colored_label(ui.visuals().warn_fg_color, "Paused");
        return;
    }
    if status.is_empty() {
        ui.colored_label(ui.visuals().warn_fg_color, "Nothing to capture");
    }
    for (name, state) in status {
        let (color, text) = match state {
            SessionStatus::Running => (Color32::from_rgb(80, 200, 120), "capturing".to_owned()),
            SessionStatus::Starting => (ui.visuals().warn_fg_color, "starting".to_owned()),
            SessionStatus::Failed(err) => (ui.visuals().error_fg_color, format!("error: {err}")),
        };
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            ui.label(format!("{name}: {text}"));
        });
    }
}

fn look_section(ui: &mut egui::Ui, look: &mut LookConfig, fading: bool) {
    combo(
        ui,
        "backing",
        "Backing",
        help::BACKING,
        &mut look.backing,
        &GlowMode::ALL,
        |m| m.label(),
    );
    slider(
        ui,
        &mut look.brightness,
        BRIGHTNESS_RANGE,
        "Brightness",
        help::BRIGHTNESS,
    );
    slider(
        ui,
        &mut look.saturation,
        SATURATION_RANGE,
        "Saturation",
        help::SATURATION,
    );
    slider(
        ui,
        &mut look.opacity,
        OPACITY_RANGE,
        "Opacity",
        help::OPACITY,
    );
    ui.checkbox(&mut look.black_transparent, "Black is transparent")
        .on_hover_text(help::BLACK_TRANSPARENT);
    slider(
        ui,
        &mut look.glow_spread,
        GLOW_SPREAD_RANGE,
        "Glow spread",
        help::GLOW_SPREAD,
    );
    ui.add(
        egui::Slider::new(&mut look.smoothing_ms, SMOOTHING_RANGE)
            .text("Smoothing")
            .suffix(" ms"),
    )
    .on_hover_text(help::SMOOTHING);
    ui.checkbox(&mut look.fade_on_hover, "Fade on hover")
        .on_hover_text(help::FADE_ON_HOVER);
    if fading {
        ui.add(
            egui::Slider::new(&mut look.fade_ms, FADE_MS_RANGE)
                .text("Fade time")
                .suffix(" ms"),
        )
        .on_hover_text(help::FADE_MS);
    }
}

fn capture_section(ui: &mut egui::Ui, capture: &mut CaptureConfig) {
    slider(
        ui,
        &mut capture.segments,
        SEGMENTS_RANGE,
        "Segments per edge",
        help::ZONES,
    );
    ui.add(
        egui::Slider::new(&mut capture.zone_depth_px, ZONE_DEPTH_RANGE)
            .text("Sampling depth")
            .suffix(" px"),
    )
    .on_hover_text(help::ZONE_DEPTH);
    slider(
        ui,
        &mut capture.target_fps,
        FPS_RANGE,
        "Capture FPS",
        help::FPS,
    );
    slider(
        ui,
        &mut capture.sample_stride,
        STRIDE_RANGE,
        "Sample every Nth pixel",
        help::STRIDE,
    );
}

fn black_bars_section(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
    bus: &ColorBus,
) {
    let schemes: Vec<SourceScheme> = source_monitors(config, monitors)
        .into_iter()
        .map(|m| {
            let size = (m.rect.width().max(0) as u32, m.rect.height().max(0) as u32);
            let reported = bus.bars(SourceId::of(m)).map(|b| (b.insets, b.frame));
            SourceScheme {
                name: m.id.display_name().to_owned(),
                size,
                insets: source_insets(&config.capture.black_bars, size, reported),
                reported: reported.is_some(),
            }
        })
        .collect();
    let bars = &mut config.capture.black_bars;
    combo(
        ui,
        "black-bars-mode",
        "Black bars",
        help::BLACK_BARS,
        &mut bars.mode,
        &BlackBarsMode::ALL,
        BlackBarsMode::label,
    );
    if bars.mode != BlackBarsMode::Off {
        let glow = &mut config.bars_glow;
        let cutout = (glow.enabled && glow.cutout_enabled).then_some(&mut glow.cutout);
        bars_preview(ui, bars, &schemes, cutout);
    }
    match bars.mode {
        BlackBarsMode::Off => {}
        BlackBarsMode::Auto => {
            // The manual bars are the same for every monitor, so only one source can give them.
            let mut with_bars = schemes.iter().filter(|s| s.insets != Insets::default());
            let found = with_bars.next().filter(|_| with_bars.next().is_none());
            if let Some(s) = found
                && ui
                    .button("Use as manual")
                    .on_hover_text(help::BARS_USE_AS_MANUAL)
                    .clicked()
            {
                bars.manual = s.insets.to_manual(s.size.0, s.size.1);
                bars.mode = BlackBarsMode::Manual;
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::Slider::new(&mut bars.threshold, BARS_THRESHOLD_RANGE)
                        .text("Black up to brightness"),
                )
                .on_hover_text(help::BARS_THRESHOLD);
                let level = bars.threshold.min(255) as u8;
                let (swatch, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
                ui.painter().rect(
                    swatch,
                    2.0,
                    Color32::from_gray(level),
                    ui.visuals().widgets.noninteractive.bg_stroke,
                    egui::StrokeKind::Inside,
                );
            });
            ui.add(
                egui::Slider::new(&mut bars.min_size_pct, BARS_MIN_SIZE_RANGE)
                    .text("Smallest bar")
                    .suffix(" %"),
            )
            .on_hover_text(help::BARS_MIN_SIZE);
        }
        BlackBarsMode::Manual => {
            let manual = &mut bars.manual;
            for (value, label) in [
                (&mut manual.top, "Top"),
                (&mut manual.bottom, "Bottom"),
                (&mut manual.left, "Left"),
                (&mut manual.right, "Right"),
            ] {
                ui.add(
                    egui::Slider::new(value, BARS_MANUAL_RANGE)
                        .text(label)
                        .suffix(" %"),
                )
                .on_hover_text(help::BARS_MANUAL);
            }
        }
    }

    ui.separator();
    let glow = &mut config.bars_glow;
    ui.checkbox(&mut glow.enabled, "Glow on the bars")
        .on_hover_text(help::BARS_GLOW);
    if glow.enabled {
        if config.capture.black_bars.mode == BlackBarsMode::Off {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Black bars are off: there is nothing to glow on.",
            );
        }
        slider(
            ui,
            &mut glow.opacity,
            OPACITY_RANGE,
            "Bars glow opacity",
            help::BARS_GLOW_OPACITY,
        );
        ui.checkbox(&mut glow.fade_on_hover, "Fade a bar under the cursor")
            .on_hover_text(help::BARS_GLOW_FADE);
        ui.checkbox(&mut glow.cutout_enabled, "Keep an area free (subtitles)")
            .on_hover_text(help::BARS_GLOW_CUTOUT);
        if glow.cutout_enabled {
            let cutout = &mut glow.cutout;
            for (value, label) in [
                (&mut cutout.x0, "Left"),
                (&mut cutout.y0, "Top"),
                (&mut cutout.x1, "Right"),
                (&mut cutout.y1, "Bottom"),
            ] {
                ui.add(
                    egui::Slider::new(value, CUTOUT_RANGE)
                        .text(label)
                        .suffix(" %"),
                )
                .on_hover_text(help::BARS_GLOW_CUTOUT);
            }
            ui.weak(
                "Drag on the scheme above to draw the area; drag it or its sides to change it.",
            );
        }
    }
}
