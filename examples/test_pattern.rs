//! Full-screen test pattern on the primary monitor, for repeatable benchmarks.
//!
//! `cargo run --release --example test_pattern -- <static|slow|fast>`
//! - static: fixed colors, nothing changes (SideGlow should be idle)
//! - slow:   hues drifting across the screen (a calm scene)
//! - fast:   a grid of random colors changing 30 times per second (busy video)
//! - burst:  like fast for a few seconds, then freezes on the static colors and stops
//!   redrawing. The glow must end up matching the frozen picture (the last frame is not lost).
//! - letterbox: the static colors in a 2.39:1 picture with black bars above and below
//! - pillarbox: the static colors in a 4:3 picture with black bars on the sides
//! - bars-cycle: letterbox, the full screen, pillarbox, six seconds each, over and over;
//!   during the letterbox, "subtitles" blink in the lower bar (they must not move the bars)

use eframe::egui::{self, Color32, Rect, ecolor::Hsva};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Static,
    Slow,
    Fast,
    Burst,
    Letterbox,
    Pillarbox,
    BarsCycle,
}

/// The size of the bars: a 2.39:1 picture on a 16:9 screen, and a 4:3 picture.
const LETTERBOX_BAR: f32 = 0.128;
const PILLARBOX_BAR: f32 = 0.125;
const CYCLE_SECONDS: f32 = 6.0;

const GRID: (u32, u32) = (16, 9);
const FAST_INTERVAL: Duration = Duration::from_millis(33);
const BURST_SECONDS: f32 = 4.0;

fn main() -> eframe::Result<()> {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("static") => Mode::Static,
        Some("slow") => Mode::Slow,
        Some("fast") => Mode::Fast,
        Some("burst") => Mode::Burst,
        Some("letterbox") => Mode::Letterbox,
        Some("pillarbox") => Mode::Pillarbox,
        Some("bars-cycle") => Mode::BarsCycle,
        Some(other) => {
            eprintln!(
                "unknown mode '{other}', expected static, slow, fast, burst, letterbox, \
                 pillarbox or bars-cycle"
            );
            std::process::exit(2);
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SideGlow test pattern")
            // (0, 0) is the top-left corner of the primary monitor. The size is fitted to
            // the monitor once the window knows it (see `fit_to_monitor`); `with_fullscreen`
            // is not reliable for a window that eframe creates hidden.
            .with_position([0.0, 0.0])
            .with_inner_size([800.0, 600.0])
            .with_decorations(false)
            .with_taskbar(false)
            .with_always_on_top(),
        ..Default::default()
    };
    eframe::run_native(
        "SideGlow test pattern",
        options,
        Box::new(move |_| {
            Ok(Box::new(Pattern {
                mode,
                tick: 0,
                started: None,
                rounding_removed: false,
            }))
        }),
    )
}

struct Pattern {
    mode: Mode,
    tick: u64,
    /// Time of the first frame, for `Burst`.
    started: Option<f32>,
    rounding_removed: bool,
}

impl eframe::App for Pattern {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        fit_to_monitor(ui.ctx());
        if !self.rounding_removed {
            self.rounding_removed = remove_rounding();
        }
        let screen = ui.max_rect();
        let time = ui.input(|i| i.time) as f32;
        let start = *self.started.get_or_insert(time);
        ui.painter().rect_filled(screen, 0.0, Color32::BLACK);
        let rect = picture_rect(self.mode, screen, time - start);
        if self.mode == Mode::BarsCycle {
            draw_subtitles(ui.painter(), screen, time - start);
        }
        let frozen = self.mode == Mode::Burst && time - start >= BURST_SECONDS;
        let (cols, rows) = GRID;
        for row in 0..rows {
            for col in 0..cols {
                let cell = Rect::from_min_max(
                    rect.lerp_inside(egui::vec2(
                        col as f32 / cols as f32,
                        row as f32 / rows as f32,
                    )),
                    rect.lerp_inside(egui::vec2(
                        (col + 1) as f32 / cols as f32,
                        (row + 1) as f32 / rows as f32,
                    )),
                );
                let color = match self.mode {
                    Mode::Static | Mode::Letterbox | Mode::Pillarbox | Mode::BarsCycle => {
                        static_color(col, cols)
                    }
                    Mode::Slow => {
                        let hue = (col as f32 / cols as f32
                            + row as f32 / rows as f32 * 0.5
                            + time / 8.0)
                            .fract();
                        Hsva::new(hue, 0.8, 0.8, 1.0).into()
                    }
                    Mode::Fast => random_color(self.tick, row * cols + col),
                    Mode::Burst if frozen => static_color(col, cols),
                    Mode::Burst => random_color(self.tick, row * cols + col),
                };
                ui.painter().rect_filled(cell, 0.0, color);
            }
        }
        if matches!(
            self.mode,
            Mode::Letterbox | Mode::Pillarbox | Mode::BarsCycle
        ) {
            draw_marker(ui.painter(), rect, time);
        }
        draw_info(ui.painter(), screen, self.mode, time - start);

        match self.mode {
            Mode::Static => {}
            // Moving video: the capture only delivers a frame when the screen changes, and
            // the bars are found from several frames. Redrawn at about 60 fps: without
            // input events egui would otherwise not draw faster than it was asked to.
            Mode::Letterbox | Mode::Pillarbox | Mode::BarsCycle => {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
            Mode::Slow => ui.ctx().request_repaint(),
            Mode::Fast => {
                self.tick += 1;
                ui.ctx().request_repaint_after(FAST_INTERVAL);
            }
            // The frame that shows the frozen picture is the last one drawn.
            Mode::Burst if frozen => {}
            Mode::Burst => {
                self.tick += 1;
                let left = (BURST_SECONDS - (time - start)).max(0.0);
                ui.ctx()
                    .request_repaint_after(FAST_INTERVAL.min(Duration::from_secs_f32(left)));
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Q)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// The part of the screen the colors are drawn in; the rest stays black.
fn picture_rect(mode: Mode, screen: Rect, elapsed: f32) -> Rect {
    let mode = match mode {
        Mode::BarsCycle => match (elapsed / CYCLE_SECONDS) as u32 % 3 {
            0 => Mode::Letterbox,
            1 => Mode::Static,
            _ => Mode::Pillarbox,
        },
        other => other,
    };
    match mode {
        Mode::Letterbox => screen.shrink2(egui::vec2(0.0, screen.height() * LETTERBOX_BAR)),
        Mode::Pillarbox => screen.shrink2(egui::vec2(screen.width() * PILLARBOX_BAR, 0.0)),
        _ => screen,
    }
}

/// A small square that moves around the middle of the picture, far from its edges, so the
/// screen changes the way it does while a video plays.
fn draw_marker(painter: &egui::Painter, picture: Rect, time: f32) {
    let offset = (time * 2.0).sin() * picture.width() * 0.1;
    let size = picture.height().min(picture.width()) * 0.04;
    let center = picture.center() + egui::vec2(offset, 0.0);
    painter.rect_filled(
        Rect::from_center_size(center, egui::vec2(size, size)),
        0.0,
        Color32::WHITE,
    );
}

/// A bright strip in the middle of the lower bar for one second out of three, like subtitles.
fn draw_subtitles(painter: &egui::Painter, screen: Rect, elapsed: f32) {
    let letterbox = ((elapsed / CYCLE_SECONDS) as u32).is_multiple_of(3);
    if !letterbox || elapsed % 3.0 >= 1.0 {
        return;
    }
    let bar = screen.height() * LETTERBOX_BAR;
    let strip = Rect::from_center_size(
        egui::pos2(screen.center().x, screen.bottom() - bar / 2.0),
        egui::vec2(screen.width() * 0.4, bar * 0.3),
    );
    painter.rect_filled(strip, 0.0, Color32::WHITE);
}

/// What the pattern is doing at `elapsed` seconds: the stage, how long it lasts from its
/// start (`None` for one that doesn't end by itself) and what comes after it.
struct Stage {
    name: &'static str,
    left: Option<f32>,
    next: Option<&'static str>,
}

fn stage(mode: Mode, elapsed: f32) -> Stage {
    match mode {
        Mode::BarsCycle => {
            const NAMES: [&str; 3] = ["letterbox", "full screen", "pillarbox"];
            let index = (elapsed / CYCLE_SECONDS) as usize % 3;
            Stage {
                name: NAMES[index],
                left: Some(CYCLE_SECONDS - elapsed % CYCLE_SECONDS),
                next: Some(NAMES[(index + 1) % 3]),
            }
        }
        Mode::Burst if elapsed < BURST_SECONDS => Stage {
            name: "random colors",
            left: Some(BURST_SECONDS - elapsed),
            next: Some("frozen picture"),
        },
        Mode::Burst => Stage {
            name: "frozen picture",
            left: None,
            next: None,
        },
        Mode::Static => Stage {
            name: "static colors",
            left: None,
            next: None,
        },
        Mode::Slow => Stage {
            name: "slowly moving hue",
            left: None,
            next: None,
        },
        Mode::Fast => Stage {
            name: "random colors at 30 fps",
            left: None,
            next: None,
        },
        Mode::Letterbox => Stage {
            name: "letterbox",
            left: None,
            next: None,
        },
        Mode::Pillarbox => Stage {
            name: "pillarbox",
            left: None,
            next: None,
        },
    }
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Static => "static",
        Mode::Slow => "slow",
        Mode::Fast => "fast",
        Mode::Burst => "burst",
        Mode::Letterbox => "letterbox",
        Mode::Pillarbox => "pillarbox",
        Mode::BarsCycle => "bars-cycle",
    }
}

/// A panel in the middle of the screen: the mode and stage, the time left, how to exit.
fn draw_info(painter: &egui::Painter, screen: Rect, mode: Mode, elapsed: f32) {
    let stage = stage(mode, elapsed);
    let when = match (stage.left, stage.next) {
        (Some(left), Some(next)) => format!("{left:.1} s left in this stage, then {next}"),
        (Some(left), None) => format!("{left:.1} s left"),
        (None, Some(_)) | (None, None) => "no time limit".to_owned(),
    };
    let runs = if mode == Mode::BarsCycle {
        "endless: the stages repeat"
    } else if mode == Mode::Burst && stage.left.is_some() {
        "then stays on the frozen picture"
    } else {
        "endless: runs until closed"
    };
    let lines = [
        ("SideGlow test pattern".to_owned(), 22.0, Color32::WHITE),
        (
            format!("mode: {}", mode_name(mode)),
            16.0,
            Color32::LIGHT_GRAY,
        ),
        (format!("stage: {}", stage.name), 18.0, Color32::WHITE),
        (when, 16.0, Color32::LIGHT_GRAY),
        (runs.to_owned(), 16.0, Color32::LIGHT_GRAY),
        (
            "Esc or Q: exit    Alt+F4: close the window".to_owned(),
            16.0,
            Color32::from_rgb(255, 220, 120),
        ),
    ];
    let galleys: Vec<_> = lines
        .into_iter()
        .map(|(text, size, color)| {
            painter.layout_no_wrap(text, egui::FontId::proportional(size), color)
        })
        .collect();
    let gap = 6.0;
    let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let height = galleys.iter().map(|g| g.size().y + gap).sum::<f32>() - gap;
    let panel = Rect::from_center_size(screen.center(), egui::vec2(width, height)).expand(18.0);
    painter.rect_filled(panel, 10.0, Color32::from_black_alpha(215));
    let mut y = panel.top() + 18.0;
    for galley in galleys {
        let x = screen.center().x - galley.size().x / 2.0;
        let h = galley.size().y;
        painter.galley(egui::pos2(x, y), galley, Color32::WHITE);
        y += h + gap;
    }
}

/// Turns off Windows 11's rounded corners and accent border for the window, so the pattern
/// really fills the screen up to its edges.
fn remove_rounding() -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DwmSetWindowAttribute,
    };
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::w;

    // DWMWA_COLOR_NONE from the Win32 headers.
    const COLOR_NONE: u32 = 0xFFFF_FFFE;
    let Ok(hwnd) = (unsafe { FindWindowW(None, w!("SideGlow test pattern")) }) else {
        return false;
    };
    let no_round = DWMWCP_DONOTROUND;
    let no_border = COLOR_NONE;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::addr_of!(no_round).cast(),
            size_of_val(&no_round) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            std::ptr::addr_of!(no_border).cast(),
            size_of_val(&no_border) as u32,
        );
    }
    true
}

/// Covers the primary monitor exactly, correcting the window until it does.
fn fit_to_monitor(ctx: &egui::Context) {
    let (monitor, outer) = ctx.input(|i| (i.viewport().monitor_size, i.viewport().outer_rect));
    let (Some(monitor), Some(outer)) = (monitor, outer) else {
        ctx.request_repaint();
        return;
    };
    let target = Rect::from_min_size(egui::Pos2::ZERO, monitor);
    let off = (outer.min - target.min).length() + (outer.size() - target.size()).length();
    if off > 0.5 {
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(target.min));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target.size()));
        ctx.request_repaint();
    }
}

fn static_color(col: u32, cols: u32) -> Color32 {
    match col * 3 / cols {
        0 => Color32::from_rgb(200, 40, 40),
        1 => Color32::from_rgb(90, 90, 90),
        _ => Color32::from_rgb(40, 60, 200),
    }
}

/// Deterministic pseudo-random color per frame and cell (splitmix64).
fn random_color(tick: u64, cell: u32) -> Color32 {
    let mut x = tick.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(cell);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    let [r, g, b, ..] = x.to_le_bytes();
    Color32::from_rgb(r, g, b)
}
