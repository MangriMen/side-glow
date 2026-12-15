//! Shared plumbing for the borderless always-on-top windows (glow and zone preview).

use crate::display::PxRect;
use eframe::egui::{self, ViewportBuilder, ViewportCommand};
use eframe::egui_wgpu;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    SWP_NOACTIVATE, SWP_NOZORDER, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_EX_NOACTIVATE,
};
use windows::core::HSTRING;

/// The kinds of overlay window, which are excluded from screen capture independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    Glow,
    ZonePreview,
}

/// Whether each kind of overlay is excluded from screen capture. On by default: otherwise a
/// glow shown on a captured monitor would feed back into the colors that are sampled.
static HIDE_GLOW: AtomicBool = AtomicBool::new(true);
static HIDE_PREVIEW: AtomicBool = AtomicBool::new(true);

impl OverlayKind {
    fn hide_flag(self) -> &'static AtomicBool {
        match self {
            Self::Glow => &HIDE_GLOW,
            Self::ZonePreview => &HIDE_PREVIEW,
        }
    }
}

/// Returns whether the setting changed, in which case the overlays need a pass to apply it.
pub fn set_hide_from_capture(kind: OverlayKind, hide: bool) -> bool {
    kind.hide_flag().swap(hide, Ordering::Relaxed) != hide
}

/// Tells DWM not to draw an accent border, matching `DWMWA_COLOR_NONE` in the Win32 headers
/// (not exposed as a constant by the `windows` crate).
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

/// Placement corrections to try before giving up (e.g. if Windows refuses the size).
const MAX_PLACEMENT_ATTEMPTS: u32 = 8;
/// Time after which a hidden overlay is shown even if no frame was seen rendered, so a
/// window can't stay invisible for good (see `update`).
const SHOW_FALLBACK: std::time::Duration = std::time::Duration::from_secs(1);
/// Passes to look for the window of a new overlay before giving up on tuning it.
const MAX_TUNE_ATTEMPTS: u32 = 5;

pub fn overlay_builder(
    title: &str,
    rect: PxRect,
    scale: f32,
    passthrough: bool,
) -> ViewportBuilder {
    // Creation positions are logical; `OverlayState::update` fixes them up in physical pixels.
    let scale = scale.max(0.1);
    ViewportBuilder::default()
        .with_title(title)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_active(false)
        .with_visible(false)
        .with_mouse_passthrough(passthrough)
        .with_position([rect.left as f32 / scale, rect.top as f32 / scale])
        .with_inner_size([rect.width() as f32 / scale, rect.height() as f32 / scale])
}

/// Per-window state that keeps an overlay exactly on its physical rectangle.
#[derive(Default)]
pub struct OverlayState {
    placed_for: Option<PxRect>,
    attempts: u32,
    tuned: bool,
    tune_attempts: u32,
    /// The window handle once found, and the capture exclusion last applied to it.
    hwnd: Option<isize>,
    hidden: Option<bool>,
    no_activate: Option<bool>,
    passthrough: Option<bool>,
    native_for: Option<PxRect>,
    native_attempts: u32,
    /// When the first pass of the still hidden window was, and whether it was shown since.
    hidden_since: Option<std::time::Instant>,
    shown: bool,
    /// Set by `FrameProbe` when the window's first frame is being rendered.
    rendered: Arc<AtomicBool>,
}

/// A paint callback that only records that the frame it belongs to is being rendered.
struct FrameProbe(Arc<AtomicBool>);

impl egui_wgpu::CallbackTrait for FrameProbe {
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        _render_pass: &mut egui_wgpu::wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        self.0.store(true, Ordering::Release);
    }
}

impl OverlayState {
    /// Compares the real window rectangle with the wanted one and moves the window there.
    /// The egui view of the position can be off (after a monitor was reconnected, windows
    /// were seen 8 px larger on every side, spilling onto the neighbouring monitor).
    /// Returns whether the window was moved.
    fn place_natively(&mut self, hwnd: HWND, title: &str, rect: PxRect) -> bool {
        if self.native_for != Some(rect) {
            self.native_for = Some(rect);
            self.native_attempts = 0;
        }
        if self.native_attempts >= MAX_PLACEMENT_ATTEMPTS {
            return false;
        }
        let mut actual = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut actual) }.is_err() {
            return false;
        }
        let close = |a: i32, b: i32| (a - b).abs() <= 1;
        if close(actual.left, rect.left)
            && close(actual.top, rect.top)
            && close(actual.right, rect.right)
            && close(actual.bottom, rect.bottom)
        {
            return false;
        }
        self.native_attempts += 1;
        log::info!(
            "'{title}' is at ({},{})-({},{}), moving it to {rect:?}",
            actual.left,
            actual.top,
            actual.right,
            actual.bottom
        );
        let moved = unsafe {
            SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        if let Err(err) = &moved {
            log::warn!("cannot move '{title}': {err}");
        }
        moved.is_ok()
    }

    /// Called from inside the window's own viewport pass.
    ///
    /// egui positions are in points of the window's current monitor, which is ambiguous
    /// with mixed DPI. So the actual physical rectangle is compared with the wanted one
    /// and corrected until they match.
    ///
    /// `no_activate`: a click on the window must not take the focus from the window below.
    /// `passthrough`: whether the window is click-through, as in `overlay_builder`; it is
    /// only needed here to know when to look at the `no_activate` bit again.
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        rect: PxRect,
        kind: OverlayKind,
        no_activate: bool,
        passthrough: bool,
    ) {
        // A new window starts hidden and is shown once a frame of its own was rendered: shown
        // earlier, Windows keeps painting its initial surface opaque white over the part of
        // the window that existed at creation, whatever the swapchain alpha says.
        if !self.shown {
            let since = *self
                .hidden_since
                .get_or_insert_with(std::time::Instant::now);
            if self.rendered.load(Ordering::Acquire) || since.elapsed() >= SHOW_FALLBACK {
                self.shown = true;
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            } else {
                ctx.layer_painter(egui::LayerId::background()).add(
                    egui_wgpu::Callback::new_paint_callback(
                        ctx.content_rect(),
                        FrameProbe(Arc::clone(&self.rendered)),
                    ),
                );
            }
            ctx.request_repaint();
        }
        if !self.tuned && self.tune_attempts < MAX_TUNE_ATTEMPTS {
            // The window may not exist yet on the first pass, so a miss is retried a few
            // times (once per viewport pass) before giving up.
            self.tune_attempts += 1;
            self.hwnd = tune_window(title, self.tune_attempts == MAX_TUNE_ATTEMPTS)
                .map(|hwnd| hwnd.0 as isize);
            self.tuned = self.hwnd.is_some();
        }
        if let Some(hwnd) = self.hwnd {
            let hide = kind.hide_flag().load(Ordering::Relaxed);
            if self.hidden != Some(hide) {
                self.hidden = Some(hide);
                apply_capture_exclusion(HWND(hwnd as *mut std::ffi::c_void), title, hide);
            }
            // A click-through toggle is applied after this pass, and it clears the bit; one
            // more pass puts it back.
            let changed =
                self.no_activate != Some(no_activate) || self.passthrough != Some(passthrough);
            self.no_activate = Some(no_activate);
            self.passthrough = Some(passthrough);
            if set_no_activate(HWND(hwnd as *mut std::ffi::c_void), no_activate) || changed {
                // winit rewrites the extended style when it shows the window or changes
                // its click-through, so the flag is checked on every pass; run one more
                // to see that it stuck.
                ctx.request_repaint();
            }
            if self.place_natively(HWND(hwnd as *mut std::ffi::c_void), title, rect) {
                ctx.request_repaint();
            }
        }

        if self.placed_for != Some(rect) {
            self.placed_for = Some(rect);
            self.attempts = 0;
        }
        if self.attempts >= MAX_PLACEMENT_ATTEMPTS {
            return;
        }
        let Some(outer) = ctx.input(|i| i.viewport().outer_rect) else {
            return;
        };
        let ppp = ctx.pixels_per_point();
        let actual = PxRect {
            left: (outer.min.x * ppp).round() as i32,
            top: (outer.min.y * ppp).round() as i32,
            right: (outer.max.x * ppp).round() as i32,
            bottom: (outer.max.y * ppp).round() as i32,
        };
        let close = |a: i32, b: i32| (a - b).abs() <= 1;
        if close(actual.left, rect.left)
            && close(actual.top, rect.top)
            && close(actual.width(), rect.width())
            && close(actual.height(), rect.height())
        {
            log::debug!(
                "'{title}' placed at {rect:?} after {} corrections",
                self.attempts
            );
            self.attempts = MAX_PLACEMENT_ATTEMPTS;
            return;
        }

        self.attempts += 1;
        if self.attempts == MAX_PLACEMENT_ATTEMPTS {
            log::warn!("could not place '{title}' at {rect:?}, it is at {actual:?}");
        }
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(
            rect.left as f32 / ppp,
            rect.top as f32 / ppp,
        )));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::vec2(
            rect.width() as f32 / ppp,
            rect.height() as f32 / ppp,
        )));
        ctx.request_repaint();
    }
}

/// Keeps the window out of screen capture (so the glow and the zone frames don't feed back
/// into the colors that are sampled), or puts it back in, for screenshots and tests.
fn apply_capture_exclusion(hwnd: HWND, title: &str, hide: bool) {
    let affinity = if hide {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    if let Err(err) = unsafe { SetWindowDisplayAffinity(hwnd, affinity) } {
        log::warn!("cannot change the capture exclusion of '{title}': {err}");
    }
}

/// Makes `WS_EX_NOACTIVATE` match `wanted`; returns whether the style had to be changed.
///
/// winit rebuilds the whole extended style whenever it changes a window flag (showing the
/// window, toggling click-through) and so drops this bit; checking it per pass puts it back.
fn set_no_activate(hwnd: HWND, wanted: bool) -> bool {
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let flag = WS_EX_NOACTIVATE.0 as isize;
    if (style & flag != 0) == wanted {
        return false;
    }
    let new_style = if wanted { style | flag } else { style & !flag };
    unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style) };
    true
}

/// One-time Win32 touch-up for a freshly created overlay window: turns off Windows 11's
/// automatic corner rounding and accent border, which otherwise eat a sliver of every edge
/// on an undecorated window and leave whatever is behind it showing through.
///
/// Returns the window if it was found; `last_try` makes a miss worth a warning.
fn tune_window(title: &str, last_try: bool) -> Option<HWND> {
    let Some(hwnd) = find_own_window(title) else {
        if last_try {
            log::warn!("cannot find window '{title}' to tune");
        }
        return None;
    };
    let no_round = DWMWCP_DONOTROUND;
    if let Err(err) = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::addr_of!(no_round).cast(),
            size_of_val(&no_round) as u32,
        )
    } {
        log::warn!("cannot disable rounded corners for '{title}': {err}");
    }
    let no_border = DWMWA_COLOR_NONE;
    if let Err(err) = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            std::ptr::addr_of!(no_border).cast(),
            size_of_val(&no_border) as u32,
        )
    } {
        log::warn!("cannot disable the accent border for '{title}': {err}");
    }
    // winit gives an undecorated window a DWM shadow; the overlays must have none.
    let no_frame = DWMNCRP_DISABLED;
    if let Err(err) = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            std::ptr::addr_of!(no_frame).cast(),
            size_of_val(&no_frame) as u32,
        )
    } {
        log::warn!("cannot disable the shadow of '{title}': {err}");
    }
    Some(hwnd)
}

/// The top-level window with this title that belongs to this process.
fn find_own_window(title: &str) -> Option<HWND> {
    let title = HSTRING::from(title);
    let own_pid = unsafe { GetCurrentProcessId() };
    let mut after = None;
    // Every window with the title is looked at; another program may use the same one.
    while let Ok(hwnd) = unsafe { FindWindowExW(None, after, None, &title) } {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == own_pid {
            return Some(hwnd);
        }
        after = Some(hwnd);
    }
    None
}
