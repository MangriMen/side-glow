//! The pure modules must not depend on Windows, egui or the adapters. This keeps them
//! testable and ready to move to a separate crate.

use std::path::{Path, PathBuf};

const FORBIDDEN: [&str; 9] = [
    "windows::",
    "windows_capture",
    "eframe",
    "egui",
    "tray_icon",
    "winit",
    "crate::platform",
    "crate::ui",
    "crate::app",
];

/// Every `.rs` file under `dir`, at any depth.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display()));
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn pure_modules_use_no_platform_or_ui() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    for dir in ["config", "colors", "display"] {
        rust_files(&src.join(dir), &mut files);
    }
    // Capture is checked too, except the files that talk to D3D or the capture crate (wgc,
    // handler, sampler), so a new file there is checked by default.
    let mut capture = Vec::new();
    rust_files(&src.join("capture"), &mut capture);
    files.extend(capture.into_iter().filter(|file| {
        let stem = file.file_stem().and_then(|stem| stem.to_str());
        !matches!(stem, Some("wgc" | "handler" | "sampler"))
    }));
    assert!(files.len() > 20, "only {} files were checked", files.len());

    for file in &files {
        let text =
            std::fs::read_to_string(file).unwrap_or_else(|err| panic!("{}: {err}", file.display()));
        for (index, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for token in FORBIDDEN {
                assert!(
                    !line.contains(token),
                    "{}:{}: uses `{token}`",
                    file.display(),
                    index + 1
                );
            }
        }
    }
}
