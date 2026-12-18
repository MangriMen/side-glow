//! How the glow looks: backing, brightness, fade and the like.

use crate::config::{
    BRIGHTNESS_RANGE, Config, FADE_MS_RANGE, GLOW_SPREAD_RANGE, GlowMode, OPACITY_RANGE,
    SATURATION_RANGE, SMOOTHING_RANGE,
};
use crate::i18n::{Key, tr};
use crate::ui::settings::widgets::{backing_label, checkbox, combo, slider};
use eframe::egui;

pub fn look_section(ui: &mut egui::Ui, config: &mut Config) {
    // An output can turn the fade on by itself, so its time is shown for that too.
    let fading = config
        .outputs
        .iter()
        .any(|o| o.effective_fade(&config.look));
    let look = &mut config.look;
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
        "",
    );
    slider(
        ui,
        &mut look.saturation,
        SATURATION_RANGE,
        tr(Key::Saturation),
        tr(Key::HelpSaturation),
        "",
    );
    slider(
        ui,
        &mut look.opacity,
        OPACITY_RANGE,
        tr(Key::Opacity),
        tr(Key::HelpOpacity),
        "",
    );
    checkbox(
        ui,
        &mut look.black_transparent,
        tr(Key::BlackTransparent),
        tr(Key::HelpBlackTransparent),
    );
    slider(
        ui,
        &mut look.glow_spread,
        GLOW_SPREAD_RANGE,
        tr(Key::GlowSpread),
        tr(Key::HelpGlowSpread),
        "",
    );
    slider(
        ui,
        &mut look.smoothing_ms,
        SMOOTHING_RANGE,
        tr(Key::Smoothing),
        tr(Key::HelpSmoothing),
        tr(Key::UnitMs),
    );
    checkbox(
        ui,
        &mut look.fade_on_hover,
        tr(Key::FadeOnHover),
        tr(Key::HelpFadeOnHover),
    );
    if fading {
        slider(
            ui,
            &mut look.fade_ms,
            FADE_MS_RANGE,
            tr(Key::FadeTime),
            tr(Key::HelpFadeMs),
            tr(Key::UnitMs),
        );
    }
}
