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
//! - bars-demo: the same stages, but each side of the picture has its own rainbow along it,
//!   so it is easy to see which segments of the neighbouring glow face a bar: with "Black
//!   bars" Off they are black, with Auto they take the colors at the edge of the picture.
//!   Keys: 1 letterbox, 2 full screen, 3 pillarbox (stay there), C go on cycling

use eframe::egui::{self, Color32, Rect, ecolor::Hsva};
use std::time::Duration;

#[path = "../src/ui/fonts.rs"]
mod fonts;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Static,
    Slow,
    Fast,
    Burst,
    Letterbox,
    Pillarbox,
    BarsCycle,
    BarsDemo,
}

/// The stages of `BarsCycle` and `BarsDemo`, in the order they follow each other.
const STAGE_NAMES: [&str; 3] = ["letterbox", "full screen", "pillarbox"];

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
        Some("bars-demo") => Mode::BarsDemo,
        Some(other) => {
            eprintln!(
                "unknown mode '{other}', expected static, slow, fast, burst, letterbox, \
                 pillarbox, bars-cycle or bars-demo"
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
            .with_always_on_top()
            .with_taskbar(false),
        ..Default::default()
    };
    eframe::run_native(
        "SideGlow test pattern",
        options,
        Box::new(move |cc| {
            // egui has no bundled fonts in this project: without these the text is invisible.
            fonts::install(&cc.egui_ctx);
            Ok(Box::new(Pattern {
                mode,
                tick: 0,
                started: None,
                pinned: None,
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
    /// `BarsDemo` only: the stage the user stays on (an index into `STAGE_NAMES`).
    pinned: Option<usize>,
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
        let elapsed = time - start;
        let pinned = self.pinned.filter(|_| self.mode == Mode::BarsDemo);
        let rect = picture_rect(self.mode, screen, stage_index(elapsed, pinned));
        if self.mode == Mode::BarsCycle {
            draw_subtitles(ui.painter(), screen, time - start);
        }
        if self.mode == Mode::Letterbox {
            // Always there, for the cutout of the glow. Narrow: the bars are found from the
            // columns at 0.1, 0.3, 0.5, 0.7 and 0.9 of the width, and a strip over three of
            // them (as the one of bars-cycle) would hide the bar from the detector.
            subtitle_strip(ui.painter(), screen, 0.28);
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
                    Mode::BarsDemo => rainbow_color(cell.center(), rect),
                    Mode::Fast => random_color(self.tick, row * cols + col),
                    Mode::Burst if frozen => static_color(col, cols),
                    Mode::Burst => random_color(self.tick, row * cols + col),
                };
                ui.painter().rect_filled(cell, 0.0, color);
            }
        }
        if matches!(
            self.mode,
            Mode::Letterbox | Mode::Pillarbox | Mode::BarsCycle | Mode::BarsDemo
        ) {
            draw_marker(ui.painter(), rect, time);
        }
        let info = draw_info(ui.painter(), screen, self.mode, elapsed, pinned);
        // Without bars (the full-screen stage) there is nothing for the caption to say.
        if self.mode == Mode::BarsDemo && rect != screen {
            draw_caption(ui.painter(), info);
        }

        match self.mode {
            Mode::Static => {}
            // Moving video: the capture only delivers a frame when the screen changes, and
            // the bars are found from several frames. Redrawn at about 60 fps: without
            // input events egui would otherwise not draw faster than it was asked to.
            Mode::Letterbox | Mode::Pillarbox | Mode::BarsCycle | Mode::BarsDemo => {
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
        if self.mode == Mode::BarsDemo {
            let (stage_key, cycle_key) = ui.input(|i| {
                let stage_key = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3]
                    .iter()
                    .position(|&k| i.key_pressed(k));
                (stage_key, i.key_pressed(egui::Key::C))
            });
            if let Some(index) = stage_key {
                self.pinned = Some(index);
            } else if cycle_key {
                // Go on cycling from the start of the stage that is shown now.
                self.pinned = None;
                self.started = Some(time - stage_index(elapsed, pinned) as f32 * CYCLE_SECONDS);
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Q)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// The stage (an index into `STAGE_NAMES`) of the cycling modes: the pinned one, or the one
/// the cycle is in at `elapsed` seconds.
fn stage_index(elapsed: f32, pinned: Option<usize>) -> usize {
    pinned.unwrap_or((elapsed / CYCLE_SECONDS) as usize % STAGE_NAMES.len())
}

/// The part of the screen the colors are drawn in; the rest stays black. `stage` is only
/// used by the cycling modes.
fn picture_rect(mode: Mode, screen: Rect, stage: usize) -> Rect {
    let mode = match mode {
        Mode::BarsCycle | Mode::BarsDemo => match stage {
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

/// A rainbow along each side of the picture: near the top and bottom sides the hue follows
/// x, near the left and right sides it follows y. So every segment of each side of the glow
/// has a color of its own, and a black one stands out.
fn rainbow_color(point: egui::Pos2, picture: Rect) -> Color32 {
    let u = (point.x - picture.left()) / picture.width();
    let v = (point.y - picture.top()) / picture.height();
    // The distance in pixels to the nearest side, horizontal ones (top, bottom) or vertical.
    let to_horizontal = v.min(1.0 - v) * picture.height();
    let to_vertical = u.min(1.0 - u) * picture.width();
    let hue = if to_horizontal < to_vertical { u } else { v };
    Hsva::new(hue.clamp(0.0, 1.0), 0.9, 0.9, 1.0).into()
}

/// What `bars-demo` shows, large, right above the info panel (`info`).
fn draw_caption(painter: &egui::Painter, info: Rect) {
    let lines = [
        ("Off: edges facing the bars are black", Color32::WHITE),
        (
            "Auto: all edges are colored",
            Color32::from_rgb(160, 255, 160),
        ),
    ];
    let galleys: Vec<_> = lines
        .into_iter()
        .map(|(text, color)| {
            painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(44.0), color)
        })
        .collect();
    let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let height: f32 = galleys.iter().map(|g| g.size().y).sum();
    let padding = 16.0;
    let top = info.top() - 12.0 - padding - height;
    let panel = Rect::from_min_size(
        egui::pos2(info.center().x - width / 2.0, top),
        egui::vec2(width, height),
    )
    .expand(padding);
    painter.rect_filled(panel, 10.0, Color32::from_black_alpha(215));
    let mut y = top;
    for galley in galleys {
        let x = info.center().x - galley.size().x / 2.0;
        let h = galley.size().y;
        painter.galley(egui::pos2(x, y), galley, Color32::WHITE);
        y += h;
    }
}

/// A bright strip in the middle of the lower bar for one second out of three, like subtitles.
fn draw_subtitles(painter: &egui::Painter, screen: Rect, elapsed: f32) {
    let letterbox = ((elapsed / CYCLE_SECONDS) as u32).is_multiple_of(3);
    if !letterbox || elapsed % 3.0 >= 1.0 {
        return;
    }
    subtitle_strip(painter, screen, 0.4);
}

/// A white strip in the middle of the lower bar, `width` of the screen wide.
fn subtitle_strip(painter: &egui::Painter, screen: Rect, width: f32) {
    let bar = screen.height() * LETTERBOX_BAR;
    let strip = Rect::from_center_size(
        egui::pos2(screen.center().x, screen.bottom() - bar / 2.0),
        egui::vec2(screen.width() * width, bar * 0.3),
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

fn stage(mode: Mode, elapsed: f32, pinned: Option<usize>) -> Stage {
    match mode {
        Mode::BarsCycle | Mode::BarsDemo => {
            let index = stage_index(elapsed, pinned);
            if pinned.is_some() {
                return Stage {
                    name: STAGE_NAMES[index],
                    left: None,
                    next: None,
                };
            }
            Stage {
                name: STAGE_NAMES[index],
                left: Some(CYCLE_SECONDS - elapsed % CYCLE_SECONDS),
                next: Some(STAGE_NAMES[(index + 1) % STAGE_NAMES.len()]),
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
        Mode::BarsDemo => "bars-demo",
    }
}

/// A panel in the middle of the screen: the mode and stage, the time left, how to exit.
/// Returns the panel's rectangle.
fn draw_info(
    painter: &egui::Painter,
    screen: Rect,
    mode: Mode,
    elapsed: f32,
    pinned: Option<usize>,
) -> Rect {
    let stage = stage(mode, elapsed, pinned);
    let when = match (stage.left, stage.next) {
        (Some(left), Some(next)) => format!("{left:.1} s left in this stage, then {next}"),
        (Some(left), None) => format!("{left:.1} s left"),
        (None, Some(_)) | (None, None) => "no time limit".to_owned(),
    };
    let runs = if mode == Mode::BarsDemo && pinned.is_some() {
        "stays on this stage: 1, 2, 3 pick a stage, C goes on cycling"
    } else if mode == Mode::BarsDemo {
        "endless: the stages repeat; 1, 2, 3 stay on a stage"
    } else if mode == Mode::BarsCycle {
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
    panel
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
