#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "alloc-stats")]
mod alloc_stats;
mod app;
mod capture;
mod colors;
mod config;
mod display;
mod i18n;
#[cfg(test)]
mod layering;
mod logging;
mod platform;
mod ui;

use crate::app::SideGlowApp;
use eframe::egui;

const ICON_SIZE: u32 = 64;
/// Rasterized from `assets/icon.svg` by `build.rs`.
const ICON_RGBA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba"));

fn main() {
    // A run with its own config (benchmarks) lives next to a regular instance.
    let instance = if let Some(path) = config_override() {
        config::store::override_config_path(path);
        platform::instance::Primary::standalone()
    } else {
        // Before anything else: a second instance must not touch the log or the config.
        match platform::instance::acquire() {
            platform::instance::Instance::Primary(primary) => primary,
            platform::instance::Instance::AlreadyRunning(asked) => {
                if let Err(err) = asked {
                    // The log belongs to the running instance, so a failure is shown in a
                    // message box: without it, the second start would silently do nothing.
                    i18n::init();
                    platform::error_dialog::show(&i18n::tr_args(
                        i18n::Key::ErrorAlreadyRunning,
                        &[("error", &err)],
                    ));
                }
                return;
            }
        }
    };
    i18n::init();
    logging::init();
    log::info!("SideGlow {} starting", env!("CARGO_PKG_VERSION"));
    #[cfg(feature = "alloc-stats")]
    alloc_stats::start();

    if let Err(err) = run(instance) {
        log::error!("failed to start: {err}");
        // The config may not have been read (or be broken), so the language of Windows.
        i18n::set(i18n::Language::Auto);
        platform::error_dialog::show(&i18n::tr_args(
            i18n::Key::ErrorStart,
            &[("error", &err), ("log_hint", &logging::log_hint())],
        ));
        std::process::exit(1);
    }
}

/// `--config <path>` (or `--config=<path>`), else the `SIDEGLOW_CONFIG` variable.
fn config_override() -> Option<std::path::PathBuf> {
    config_override_from(
        std::env::args_os().skip(1),
        std::env::var_os("SIDEGLOW_CONFIG"),
    )
}

/// The pure part of `config_override`: `args` without the program name, `env` the variable.
/// Only the first `--config` counts; without a path it is as if it weren't given.
fn config_override_from(
    args: impl IntoIterator<Item = std::ffi::OsString>,
    env: Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    let mut args = args.into_iter();
    let mut flag = None;
    while let Some(arg) = args.next() {
        if arg == "--config" {
            flag = args.next();
            break;
        }
        if let Some(path) = arg.to_str().and_then(|a| a.strip_prefix("--config=")) {
            flag = Some(path.into());
            break;
        }
    }
    flag.into_iter()
        .chain(env)
        .find(|path| !path.is_empty())
        .map(Into::into)
}

fn run(instance: platform::instance::Primary) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(i18n::tr(i18n::Key::WindowTitle))
            .with_inner_size([440.0, 700.0])
            .with_min_inner_size([360.0, 300.0])
            .with_icon(egui::IconData {
                rgba: ICON_RGBA.to_vec(),
                width: ICON_SIZE,
                height: ICON_SIZE,
            })
            // eframe/wgpu take the alpha mode of every window's surface from this root one
            // (egui-wgpu `winit.rs`), so without it the overlay windows come out opaque.
            // The settings panel covers the whole window, so it still looks opaque.
            .with_transparent(true)
            .with_visible(false)
            .with_active(false),
        ..Default::default()
    };

    eframe::run_native(
        "SideGlow",
        options,
        Box::new(|cc| {
            ui::install_fonts(&cc.egui_ctx);
            let icon = tray_icon::Icon::from_rgba(ICON_RGBA.to_vec(), ICON_SIZE, ICON_SIZE)?;
            Ok(Box::new(SideGlowApp::new(cc, icon, instance)?))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::config_override_from;
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn the_config_path_comes_from_the_flag_then_the_env_var() {
        let cases: &[(&[&str], Option<&str>, Option<&str>)] = &[
            (&["--config", "a.toml"], None, Some("a.toml")),
            // The flag wins over the variable, and the first flag wins.
            (&["--config", "a.toml"], Some("env.toml"), Some("a.toml")),
            (&["--config", "a", "--config", "b"], None, Some("a")),
            (
                &["--verbose", "x", "--config", "a.toml", "y"],
                None,
                Some("a.toml"),
            ),
            (&["--verbose", "x"], None, None),
            (&[], Some("env.toml"), Some("env.toml")),
            (&[], Some(""), None),
            // A `--config` without a path falls back to the variable.
            (&["--config"], Some("env.toml"), Some("env.toml")),
            (&["--config", ""], Some("env.toml"), Some("env.toml")),
            (&["--config"], None, None),
            (&["--config=a.toml"], Some("env.toml"), Some("a.toml")),
            (
                &["--config=", "--config", "b"],
                Some("env.toml"),
                Some("env.toml"),
            ),
        ];
        for (args, env, expected) in cases {
            let found =
                config_override_from(args.iter().map(OsString::from), env.map(OsString::from));
            assert_eq!(found, expected.map(PathBuf::from), "{args:?} {env:?}");
        }
    }
}
