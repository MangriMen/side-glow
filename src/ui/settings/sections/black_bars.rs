//! Black bars detection and the glow drawn on the bars.

use crate::colors::SourceId;
use crate::colors::bus::ColorBus;
use crate::config::bars::ManualBars;
use crate::config::{
    BARS_MANUAL_RANGE, BARS_MIN_SIZE_RANGE, BARS_THRESHOLD_RANGE, BarsGlowConfig, BlackBarsConfig,
    BlackBarsMode, CUTOUT_RANGE, Config, Cutout, OPACITY_RANGE,
};
use crate::display::MonitorInfo;
use crate::display::layout::{Insets, source_monitors};
use crate::i18n::{Key, tr};
use crate::ui::settings::bars_preview::{SourceScheme, bars_preview};
use crate::ui::settings::widgets::{bars_mode_label, combo, slider};
use eframe::egui::{self, Color32, Sense};

/// The source monitors with the bars the capture uses now (or the manual ones), for the
/// schemes and for "use as manual".
pub fn source_schemes(
    config: &Config,
    monitors: &[MonitorInfo],
    bus: &ColorBus,
) -> Vec<SourceScheme> {
    source_monitors(config, monitors)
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
        .collect()
}

/// The manual bars are the same for every monitor, so only one source can give them.
fn only_source_with_bars(schemes: &[SourceScheme]) -> Option<&SourceScheme> {
    let mut with_bars = schemes.iter().filter(|s| s.insets != Insets::default());
    with_bars.next().filter(|_| with_bars.next().is_none())
}

pub fn black_bars_section(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
    bus: &ColorBus,
) {
    let schemes = source_schemes(config, monitors, bus);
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
        BlackBarsMode::Auto => auto_controls(ui, bars, &schemes),
        BlackBarsMode::Manual => manual_controls(ui, &mut bars.manual),
    }

    ui.separator();
    glow_controls(ui, &mut config.bars_glow, config.capture.black_bars.mode);
}

fn auto_controls(ui: &mut egui::Ui, bars: &mut BlackBarsConfig, schemes: &[SourceScheme]) {
    if let Some(s) = only_source_with_bars(schemes)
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
        threshold_swatch(ui, bars.threshold);
    });
    ui.add(
        egui::Slider::new(&mut bars.min_size_pct, BARS_MIN_SIZE_RANGE)
            .text(tr(Key::BarsMinSize))
            .suffix(" %"),
    )
    .on_hover_text(tr(Key::HelpBarsMinSize));
}

/// A gray square of the brightness below which a pixel counts as black.
fn threshold_swatch(ui: &mut egui::Ui, threshold: u32) {
    let level = threshold.min(255) as u8;
    let (swatch, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
    ui.painter().rect(
        swatch,
        2.0,
        Color32::from_gray(level),
        ui.visuals().widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
}

fn manual_controls(ui: &mut egui::Ui, manual: &mut ManualBars) {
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

fn glow_controls(ui: &mut egui::Ui, glow: &mut BarsGlowConfig, mode: BlackBarsMode) {
    ui.checkbox(&mut glow.enabled, tr(Key::GlowOnBars))
        .on_hover_text(tr(Key::HelpBarsGlow));
    if !glow.enabled {
        return;
    }
    if mode == BlackBarsMode::Off {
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
        cutout_sliders(ui, &mut glow.cutout);
    }
}

fn cutout_sliders(ui: &mut egui::Ui, cutout: &mut Cutout) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::bus::SourceBars;
    use crate::display::test_support::{center_and_right, center_to_right};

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

    #[test]
    fn only_source_monitors_get_a_scheme() {
        let bus = ColorBus::new(|| {});
        let schemes = source_schemes(&center_to_right(), &center_and_right(), &bus);
        assert_eq!(schemes.len(), 1);
        assert_eq!(schemes[0].name, "C");
        assert_eq!(schemes[0].size, (2560, 1440));
    }

    #[test]
    fn manual_mode_takes_the_insets_from_the_manual_percents() {
        let bus = ColorBus::new(|| {});
        let mut config = center_to_right();
        config.capture.black_bars.mode = BlackBarsMode::Manual;
        config.capture.black_bars.manual.top = 10.0;
        config.capture.black_bars.manual.bottom = 10.0;
        let schemes = source_schemes(&config, &center_and_right(), &bus);
        assert_eq!(schemes[0].insets, Insets::symmetric(144, 0));
        assert!(!schemes[0].reported);
    }

    #[test]
    fn auto_mode_shows_what_the_capture_reported() {
        let bus = ColorBus::new(|| {});
        let monitors = center_and_right();
        let mut config = center_to_right();
        config.capture.black_bars.mode = BlackBarsMode::Auto;
        let schemes = source_schemes(&config, &monitors, &bus);
        assert_eq!(schemes[0].insets, Insets::default());
        assert!(!schemes[0].reported);

        bus.publish_bars(
            SourceId::of(&monitors[0]),
            SourceBars {
                insets: Insets::symmetric(0, 100),
                frame: (2560, 1440),
            },
        );
        let schemes = source_schemes(&config, &monitors, &bus);
        assert_eq!(schemes[0].insets, Insets::symmetric(0, 100));
        assert!(schemes[0].reported);
    }
}
