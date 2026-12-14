//! Fonts for the settings window: the system's own instead of egui's bundled set,
//! which would add ~1.4 MB to the exe.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Tried in order; the first one that exists is used. Segoe UI ships with every Windows.
const PROPORTIONAL: &[&str] = &["segoeui.ttf", "tahoma.ttf", "arial.ttf"];
const MONOSPACE: &[&str] = &["consola.ttf", "cour.ttf"];
/// Covers symbols and arrows the text fonts lack.
const SYMBOLS: &[&str] = &["seguisym.ttf"];

fn fonts_dir() -> PathBuf {
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(windir).join("Fonts")
}

fn load(dir: &Path, candidates: &[&str]) -> Option<(String, FontData)> {
    candidates.iter().find_map(|file| read(dir, file))
}

fn read(dir: &Path, file: &str) -> Option<(String, FontData)> {
    let bytes = std::fs::read(dir.join(file)).ok()?;
    Some((file.to_owned(), FontData::from_owned(bytes)))
}

/// Last resort: any TrueType font in the directory.
fn any_font(dir: &Path) -> Option<(String, FontData)> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        name.to_ascii_lowercase()
            .ends_with(".ttf")
            .then(|| read(dir, &name))
            .flatten()
    })
}

pub fn install(ctx: &egui::Context) {
    let dir = fonts_dir();
    let mut fonts = FontDefinitions::empty();

    // egui panics when a family has no font at all, so every family gets at least the
    // text font, and a missing one is replaced by whatever font exists.
    let Some(text) = load(&dir, PROPORTIONAL).or_else(|| any_font(&dir)) else {
        // Keep egui's own fonts (if any were compiled in) rather than set an empty list.
        log::error!("no system font found in {}", dir.display());
        return;
    };
    let mono = load(&dir, MONOSPACE);
    let symbols = load(&dir, SYMBOLS);

    let mut proportional = vec![text.0.clone()];
    let mut monospace = Vec::new();
    fonts.font_data.insert(text.0.clone(), Arc::new(text.1));
    if let Some((name, data)) = mono {
        fonts.font_data.insert(name.clone(), Arc::new(data));
        monospace.push(name);
    } else {
        log::warn!("no system monospace font found; using the text font");
    }
    // The text font stays behind the monospace one, for characters it lacks.
    monospace.push(text.0);
    if let Some((name, data)) = symbols {
        fonts.font_data.insert(name.clone(), Arc::new(data));
        proportional.push(name.clone());
        monospace.push(name);
    }
    fonts
        .families
        .insert(FontFamily::Proportional, proportional);
    fonts.families.insert(FontFamily::Monospace, monospace);
    ctx.set_fonts(fonts);
}
