//! The settings window shown in the root viewport.

mod bars_preview;
mod monitor_map;
mod sections;
mod widgets;

use crate::capture::SessionStatus;
use crate::colors::SourceId;
use crate::colors::bus::ColorBus;
use crate::config::store::Notice;
use crate::config::{
    BARS_MANUAL_RANGE, BARS_MIN_SIZE_RANGE, BARS_THRESHOLD_RANGE, BRIGHTNESS_RANGE, BlackBarsMode,
    CUTOUT_RANGE, CaptureConfig, Config, FADE_MS_RANGE, FPS_RANGE, GLOW_SPREAD_RANGE, GlowMode,
    LookConfig, OPACITY_RANGE, SATURATION_RANGE, SEGMENTS_RANGE, SMOOTHING_RANGE, STRIDE_RANGE,
    ZONE_DEPTH_RANGE,
};
use crate::display::MonitorInfo;
use crate::display::layout::{Insets, ResolvedOutput, source_monitors};
use crate::i18n::{Key, Language, tr, tr_args};
use bars_preview::{SourceScheme, bars_preview};
use eframe::egui::{self, Color32, Sense};
use monitor_map::monitor_map;
use sections::outputs::outputs_section;
use widgets::{backing_label, bars_mode_label, combo, slider};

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

#[expect(clippy::too_many_lines, reason = "split in stage 10c of the refactor")]
pub fn show(ui: &mut egui::Ui, view: &mut SettingsView) -> Option<SettingsAction> {
    let mut action = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        if let Some(notice) = view.notice {
            ui.colored_label(ui.visuals().warn_fg_color, notice_text(notice));
        }
        status_line(ui, view.status, view.paused);
        ui.add_space(4.0);

        // The ids are fixed: a header named by its text would lose its state with the language.
        egui::CollapsingHeader::new(tr(Key::SectionMonitors))
            .id_salt("monitors")
            .default_open(true)
            .show(ui, |ui| {
                monitor_map(ui, view.config, view.monitors, view.outputs, view.bus);
                ui.checkbox(&mut view.config.auto_layout, tr(Key::AutoLayout))
                    .on_hover_text(tr(Key::HelpAutoLayout));
                ui.checkbox(&mut view.config.show_zone_preview, tr(Key::ShowZonePreview))
                    .on_hover_text(tr(Key::HelpZonePreview));
                ui.checkbox(&mut view.config.hide_from_capture, tr(Key::HideFromCapture))
                    .on_hover_text(tr(Key::HelpHideFromCapture));
                ui.checkbox(
                    &mut view.config.hide_preview_from_capture,
                    tr(Key::HidePreviewFromCapture),
                )
                .on_hover_text(tr(Key::HelpHidePreviewFromCapture));
            });

        egui::CollapsingHeader::new(tr(Key::SectionLook))
            .id_salt("look")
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

        egui::CollapsingHeader::new(tr(Key::SectionCapture))
            .id_salt("capture")
            .default_open(true)
            .show(ui, |ui| capture_section(ui, &mut view.config.capture));

        egui::CollapsingHeader::new(tr(Key::SectionBlackBars))
            .id_salt("black-bars")
            .default_open(true)
            .show(ui, |ui| {
                black_bars_section(ui, view.config, view.monitors, view.bus);
            });

        let outputs_title = tr_args(
            Key::SectionOutputs,
            &[("count", &view.config.outputs.len())],
        );
        egui::CollapsingHeader::new(outputs_title)
            .id_salt("outputs")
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
            // A first click asks, so the outputs and all tuning aren't lost to a misclick.
            let confirm_id = ui.scope_id().with("confirm-reset");
            let confirming = ui.data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false);
            if confirming {
                if ui
                    .button(tr(Key::ResetConfirm))
                    .on_hover_text(tr(Key::HelpReset))
                    .clicked()
                {
                    action = Some(SettingsAction::ResetDefaults);
                    ui.data_mut(|d| d.remove::<bool>(confirm_id));
                } else if ui.button(tr(Key::Cancel)).clicked() {
                    ui.data_mut(|d| d.remove::<bool>(confirm_id));
                }
            } else if ui
                .button(tr(Key::Reset))
                .on_hover_text(tr(Key::HelpReset))
                .clicked()
            {
                ui.data_mut(|d| d.insert_temp(confirm_id, true));
            }
            if ui
                .button(tr(Key::Quit))
                .on_hover_text(tr(Key::HelpQuit))
                .clicked()
            {
                action = Some(SettingsAction::Quit);
            }
        });
    });
    action
}

fn status_line(ui: &mut egui::Ui, status: &[(String, SessionStatus)], paused: bool) {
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

fn look_section(ui: &mut egui::Ui, look: &mut LookConfig, fading: bool) {
    combo(
        ui,
        "backing",
        tr(Key::Backing),
        tr(Key::HelpBacking),
        &mut look.backing,
        &GlowMode::ALL,
        |m| backing_label(m).into(),
    );
    slider(
        ui,
        &mut look.brightness,
        BRIGHTNESS_RANGE,
        tr(Key::Brightness),
        tr(Key::HelpBrightness),
    );
    slider(
        ui,
        &mut look.saturation,
        SATURATION_RANGE,
        tr(Key::Saturation),
        tr(Key::HelpSaturation),
    );
    slider(
        ui,
        &mut look.opacity,
        OPACITY_RANGE,
        tr(Key::Opacity),
        tr(Key::HelpOpacity),
    );
    ui.checkbox(&mut look.black_transparent, tr(Key::BlackTransparent))
        .on_hover_text(tr(Key::HelpBlackTransparent));
    slider(
        ui,
        &mut look.glow_spread,
        GLOW_SPREAD_RANGE,
        tr(Key::GlowSpread),
        tr(Key::HelpGlowSpread),
    );
    ui.add(
        egui::Slider::new(&mut look.smoothing_ms, SMOOTHING_RANGE)
            .text(tr(Key::Smoothing))
            .suffix(tr(Key::UnitMs)),
    )
    .on_hover_text(tr(Key::HelpSmoothing));
    ui.checkbox(&mut look.fade_on_hover, tr(Key::FadeOnHover))
        .on_hover_text(tr(Key::HelpFadeOnHover));
    if fading {
        ui.add(
            egui::Slider::new(&mut look.fade_ms, FADE_MS_RANGE)
                .text(tr(Key::FadeTime))
                .suffix(tr(Key::UnitMs)),
        )
        .on_hover_text(tr(Key::HelpFadeMs));
    }
}

fn capture_section(ui: &mut egui::Ui, capture: &mut CaptureConfig) {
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

/// The manual bars are the same for every monitor, so only one source can give them.
fn only_source_with_bars(schemes: &[SourceScheme]) -> Option<&SourceScheme> {
    let mut with_bars = schemes.iter().filter(|s| s.insets != Insets::default());
    with_bars.next().filter(|_| with_bars.next().is_none())
}

#[expect(clippy::too_many_lines, reason = "split in stage 10c of the refactor")]
fn black_bars_section(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
    bus: &ColorBus,
) {
    let schemes: Vec<SourceScheme> = source_monitors(config, monitors)
        .into_iter()
        .map(|m| {
            let id = SourceId::of(m);
            let size = m.rect.size_u32();
            SourceScheme {
                name: m.id.display_name().to_owned(),
                size,
                insets: bus.source_insets(id, &config.capture.black_bars, size),
                reported: bus.bars(id).is_some(),
            }
        })
        .collect();
    let bars = &mut config.capture.black_bars;
    combo(
        ui,
        "black-bars-mode",
        tr(Key::SectionBlackBars),
        tr(Key::HelpBlackBars),
        &mut bars.mode,
        &BlackBarsMode::ALL,
        |m| bars_mode_label(m).into(),
    );
    if bars.mode != BlackBarsMode::Off {
        let glow = &mut config.bars_glow;
        let cutout = (glow.enabled && glow.cutout_enabled).then_some(&mut glow.cutout);
        bars_preview(ui, bars, &schemes, cutout);
    }
    match bars.mode {
        BlackBarsMode::Off => {}
        BlackBarsMode::Auto => {
            if let Some(s) = only_source_with_bars(&schemes)
                && ui
                    .button(tr(Key::UseAsManual))
                    .on_hover_text(tr(Key::HelpBarsUseAsManual))
                    .clicked()
            {
                bars.manual = s.insets.to_manual(s.size.0, s.size.1);
                bars.mode = BlackBarsMode::Manual;
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::Slider::new(&mut bars.threshold, BARS_THRESHOLD_RANGE)
                        .text(tr(Key::BarsThreshold)),
                )
                .on_hover_text(tr(Key::HelpBarsThreshold));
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
                    .text(tr(Key::BarsMinSize))
                    .suffix(" %"),
            )
            .on_hover_text(tr(Key::HelpBarsMinSize));
        }
        BlackBarsMode::Manual => {
            let manual = &mut bars.manual;
            for (value, label) in [
                (&mut manual.top, tr(Key::SideTop)),
                (&mut manual.bottom, tr(Key::SideBottom)),
                (&mut manual.left, tr(Key::SideLeft)),
                (&mut manual.right, tr(Key::SideRight)),
            ] {
                ui.add(
                    egui::Slider::new(value, BARS_MANUAL_RANGE)
                        .text(label)
                        .suffix(" %"),
                )
                .on_hover_text(tr(Key::HelpBarsManual));
            }
        }
    }

    ui.separator();
    let glow = &mut config.bars_glow;
    ui.checkbox(&mut glow.enabled, tr(Key::GlowOnBars))
        .on_hover_text(tr(Key::HelpBarsGlow));
    if glow.enabled {
        if config.capture.black_bars.mode == BlackBarsMode::Off {
            ui.colored_label(ui.visuals().warn_fg_color, tr(Key::BarsOffWarning));
        }
        slider(
            ui,
            &mut glow.opacity,
            OPACITY_RANGE,
            tr(Key::BarsGlowOpacity),
            tr(Key::HelpBarsGlowOpacity),
        );
        ui.checkbox(&mut glow.fade_on_hover, tr(Key::BarsGlowFade))
            .on_hover_text(tr(Key::HelpBarsGlowFade));
        ui.checkbox(&mut glow.cutout_enabled, tr(Key::Cutout))
            .on_hover_text(tr(Key::HelpBarsGlowCutout));
        if glow.cutout_enabled {
            let cutout = &mut glow.cutout;
            for (value, label) in [
                (&mut cutout.x0, tr(Key::SideLeft)),
                (&mut cutout.y0, tr(Key::SideTop)),
                (&mut cutout.x1, tr(Key::SideRight)),
                (&mut cutout.y1, tr(Key::SideBottom)),
            ] {
                ui.add(
                    egui::Slider::new(value, CUTOUT_RANGE)
                        .text(label)
                        .suffix(" %"),
                )
                .on_hover_text(tr(Key::HelpBarsGlowCutout));
            }
            ui.weak(tr(Key::CutoutHint));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scheme(name: &str, insets: Insets) -> SourceScheme {
        SourceScheme {
            name: name.into(),
            size: (2560, 1440),
            insets,
            reported: true,
        }
    }

    fn bars() -> Insets {
        Insets::symmetric(0, 100)
    }

    fn name_of(found: Option<&SourceScheme>) -> Option<&str> {
        found.map(|s| s.name.as_str())
    }

    #[test]
    fn no_source_gives_no_manual_bars() {
        assert_eq!(name_of(only_source_with_bars(&[])), None);
        let plain = [scheme("a", Insets::default())];
        assert_eq!(name_of(only_source_with_bars(&plain)), None);
    }

    #[test]
    fn the_only_source_with_bars_gives_them() {
        let one = [scheme("a", bars())];
        assert_eq!(name_of(only_source_with_bars(&one)), Some("a"));
        let among = [
            scheme("a", Insets::default()),
            scheme("b", bars()),
            scheme("c", Insets::default()),
        ];
        assert_eq!(name_of(only_source_with_bars(&among)), Some("b"));
    }

    #[test]
    fn two_sources_with_bars_give_none() {
        // Which of them to take as the manual bars would be a guess.
        let two = [scheme("a", bars()), scheme("b", bars())];
        assert_eq!(name_of(only_source_with_bars(&two)), None);
    }
}
