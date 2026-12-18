//! The list of outputs and the editor of a single output.

use crate::config::{
    BRIGHTNESS_RANGE, CaptureConfig, Config, Edge, GLOW_SPREAD_RANGE, GlowMode, LookConfig,
    OPACITY_RANGE, OutputConfig, SEGMENTS_RANGE, SegmentMapping, ZONE_DEPTH_RANGE,
};
use crate::display::MonitorInfo;
use crate::display::layout::{is_duplicate, new_manual_output};
use crate::i18n::{Key, tr, tr_args};
use crate::ui::settings::SettingsAction;
use crate::ui::settings::widgets::{
    backing_label, combo, edge_label, mapping_label, monitor_combo, on_off_label, override_slider,
    use_global_label,
};
use eframe::egui;

pub fn outputs_section(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
) -> Option<SettingsAction> {
    let Config {
        outputs,
        capture,
        look,
        auto_layout,
        ..
    } = config;
    let manual = !*auto_layout;
    let mut action = None;
    let mut remove = None;

    if outputs.is_empty() {
        ui.label(tr(Key::NoOutputs));
    }

    let duplicates: Vec<bool> = (0..outputs.len())
        .map(|index| is_duplicate(outputs, index))
        .collect();
    for (index, output) in outputs.iter_mut().enumerate() {
        let connected = [&output.source, &output.target]
            .iter()
            .all(|id| monitors.iter().any(|m| m.id.matches(id)));
        let mut title = tr_args(
            Key::OutputTitle,
            &[
                ("target", &output.target.display_name()),
                ("edge", &edge_label(output.source_edge)),
                ("source", &output.source.display_name()),
            ],
        );
        if !connected {
            title.push_str(tr(Key::Disconnected));
        }
        if duplicates[index] {
            title.push_str(tr(Key::Duplicate));
        }

        ui.horizontal(|ui| {
            ui.checkbox(&mut output.enabled, "")
                .on_hover_text(tr(Key::HelpOutputEnabled));
            egui::CollapsingHeader::new(title)
                .id_salt(("output", index))
                .show(ui, |ui| {
                    if manual {
                        link_editor(ui, index, output, monitors);
                    }
                    // An output of a monitor that is gone can be forgotten in the automatic
                    // layout too, otherwise it would stay in the list for good.
                    if manual || !connected {
                        let (label, hint) = if connected {
                            (tr(Key::Remove), tr(Key::HelpRemove))
                        } else {
                            (tr(Key::Forget), tr(Key::HelpForget))
                        };
                        if ui.button(label).on_hover_text(hint).clicked() {
                            remove = Some(index);
                        }
                        ui.separator();
                    }
                    output_editor(ui, index, output, capture, look);
                });
        });
    }

    if let Some(index) = remove {
        outputs.remove(index);
    }

    if manual {
        ui.horizontal(|ui| {
            let free = new_manual_output(monitors, outputs);
            let add = ui
                .add_enabled(free.is_some(), egui::Button::new(tr(Key::AddOutput)))
                .on_hover_text(tr(Key::HelpAdd))
                .on_disabled_hover_text(tr(Key::HelpAddNone));
            if let (true, Some(output)) = (add.clicked(), free) {
                outputs.push(output);
            }
            if ui
                .button(tr(Key::DetectLayout))
                .on_hover_text(tr(Key::HelpDetect))
                .clicked()
            {
                action = Some(SettingsAction::DetectLayout);
            }
        });
    }
    action
}

fn link_editor(
    ui: &mut egui::Ui,
    index: usize,
    output: &mut OutputConfig,
    monitors: &[MonitorInfo],
) {
    monitor_combo(
        ui,
        ("source", index),
        tr(Key::CaptureFrom),
        tr(Key::HelpSource),
        &mut output.source,
        monitors,
    );
    combo(
        ui,
        ("edge", index),
        tr(Key::Edge),
        tr(Key::HelpEdge),
        &mut output.source_edge,
        &Edge::ALL,
        |e| edge_label(e).into(),
    );
    monitor_combo(
        ui,
        ("target", index),
        tr(Key::GlowOn),
        tr(Key::HelpTarget),
        &mut output.target,
        monitors,
    );
}

fn output_editor(
    ui: &mut egui::Ui,
    index: usize,
    output: &mut OutputConfig,
    capture: &CaptureConfig,
    look: &LookConfig,
) {
    let global = look.backing;
    combo(
        ui,
        ("mode", index),
        tr(Key::Backing),
        tr(Key::HelpMode),
        &mut output.mode,
        &[None, Some(GlowMode::Overlay), Some(GlowMode::Dedicated)],
        |m| match m {
            None => use_global_label(backing_label(global)).into(),
            Some(mode) => backing_label(mode).into(),
        },
    );
    let global_fade = look.fade_on_hover;
    combo(
        ui,
        ("fade", index),
        tr(Key::FadeOnHover),
        tr(Key::HelpFadeOutput),
        &mut output.fade_on_hover,
        &[None, Some(true), Some(false)],
        |f| match f {
            None => use_global_label(on_off_label(global_fade)).into(),
            Some(on) => on_off_label(on).into(),
        },
    );
    combo(
        ui,
        ("mapping", index),
        tr(Key::Mapping),
        tr(Key::HelpMapping),
        &mut output.mapping,
        &SegmentMapping::ALL,
        |m| mapping_label(m).into(),
    );

    ui.label(tr(Key::Overrides))
        .on_hover_text(tr(Key::HelpOverrides));
    override_slider(
        ui,
        tr(Key::Segments),
        &mut output.segments,
        capture.segments,
        SEGMENTS_RANGE,
    );
    override_slider(
        ui,
        tr(Key::SamplingDepth),
        &mut output.zone_depth_px,
        capture.zone_depth_px,
        ZONE_DEPTH_RANGE,
    );
    if output.effective_mode(look) == GlowMode::Overlay {
        override_slider(
            ui,
            tr(Key::Opacity),
            &mut output.opacity,
            look.opacity,
            OPACITY_RANGE,
        );
    }
    override_slider(
        ui,
        tr(Key::GlowSpread),
        &mut output.glow_spread,
        look.glow_spread,
        GLOW_SPREAD_RANGE,
    );
    override_slider(
        ui,
        tr(Key::Brightness),
        &mut output.brightness,
        look.brightness,
        BRIGHTNESS_RANGE,
    );
}
