#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod capture;
mod config;
mod display;
mod error_dialog;
mod glow;
mod instance;
mod logging;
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
        instance::Primary::standalone()
    } else {
        // Before anything else: a second instance must not touch the log or the config.
        match instance::acquire() {
            instance::Instance::Primary(primary) => primary,
            instance::Instance::AlreadyRunning => return,
        }
    };
    logging::init();
    log::info!("SideGlow {} starting", env!("CARGO_PKG_VERSION"));

    if let Err(err) = run(instance) {
        log::error!("failed to start: {err}");
        let log_hint = config::store::app_dir()
            .map(|dir| format!("\n\nLog: {}", dir.join("sideglow.log").display()))
            .unwrap_or_default();
        error_dialog::show(&format!(
            "SideGlow could not start.\n\n{err}\n\n\
             If this is a graphics error, update your GPU driver.{log_hint}"
        ));
        std::process::exit(1);
    }
}

/// `--config <path>` or the `SIDEGLOW_CONFIG` variable.
fn config_override() -> Option<std::path::PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config" {
            return args.next().map(Into::into);
        }
    }
    std::env::var_os("SIDEGLOW_CONFIG")
        .filter(|path| !path.is_empty())
        .map(Into::into)
}

fn run(instance: instance::Primary) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SideGlow Settings")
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
            ui::fonts::install(&cc.egui_ctx);
            let icon = tray_icon::Icon::from_rgba(ICON_RGBA.to_vec(), ICON_SIZE, ICON_SIZE)?;
            Ok(Box::new(SideGlowApp::new(cc, icon, instance)?))
        }),
    )
}
