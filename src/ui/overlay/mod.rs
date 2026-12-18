//! Shared plumbing for the borderless always-on-top windows (glow and zone preview).
//!
//! `state` holds the pure decisions (when to show a window, when its placement is done),
//! `win32` the calls on the native window; `OverlayState::update` drives both from a pass.

mod state;
mod win32;

use crate::display::PxRect;
use eframe::egui::{self, ViewportBuilder, ViewportCommand};
use eframe::egui_wgpu;
use state::{Corrections, Search, Step, Visibility, placement_matches};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use win32::Hwnd;

/// Whether an overlay is kept out of screen capture. It is part of the window's spec, so a
/// change of the setting changes the spec and wakes the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureExclusion {
    /// As the setting says (on by default: otherwise a glow shown on a captured monitor
    /// would feed back into the colors that are sampled).
    Setting(bool),
    /// Always excluded, and the window is not shown before it is; its window is looked for
    /// until it is found. For the glow on the bars: it lies on the captured monitor itself,
    /// and Auto would see it in the bars (and so lose them, and the glow with them, and find
    /// them again...).
    Required,
}

impl CaptureExclusion {
    fn hidden(self) -> bool {
        match self {
            Self::Setting(hide) => hide,
            Self::Required => true,
        }
    }

    fn required(self) -> bool {
        self == Self::Required
    }
}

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
    visibility: Visibility,
    /// The window is kept but hidden for now (see `set_suspended`).
    suspended: bool,
    /// Set by `FrameProbe` when the window's first frame is being rendered.
    rendered: Arc<AtomicBool>,
    search: Search,
    /// The window handle once found.
    hwnd: Option<Hwnd>,
    /// The capture exclusion last applied to the window (see `CaptureExclusion::Required`).
    hidden: Option<bool>,
    no_activate: Option<bool>,
    passthrough: Option<bool>,
    /// The window is to be put above the other topmost windows (see `raise_to_top`).
    raise: bool,
    /// Corrections of the real window rectangle, and of the egui view of it.
    native_fixes: Corrections,
    egui_fixes: Corrections,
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
    /// Hides the window (or shows it again) without closing it. A window that is only
    /// wanted from time to time is kept this way: eframe can create a window only while it
    /// handles an event of its own, and a timer wake of a hidden root viewport is not one.
    pub fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
    }

    /// Puts the window above the other topmost windows at the next pass that finds it. Among
    /// those the order is the one of creation (showing a window does not change it), so a layer
    /// that must stay visible over a later one asks for this.
    pub fn raise_to_top(&mut self) {
        self.raise = true;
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
        exclusion: CaptureExclusion,
        no_activate: bool,
        passthrough: bool,
    ) {
        // Visibility goes first: it sees the capture exclusion as the last pass left it.
        self.drive_visibility(ctx, exclusion);
        self.drive_native(ctx, title, rect, exclusion, no_activate, passthrough);
        self.drive_egui_placement(ctx, title, rect);
    }

    fn drive_visibility(&mut self, ctx: &egui::Context, exclusion: CaptureExclusion) {
        if self.visibility.settled(self.suspended) {
            return;
        }
        let excluded = self.hidden == Some(true);
        let step = self.visibility.step(
            self.suspended,
            self.rendered.load(Ordering::Acquire),
            excluded || !exclusion.required(),
            Instant::now(),
        );
        match step {
            Step::Stay => {}
            Step::Hide => {
                // Shown again only after a frame of the new content, not the old one.
                self.rendered.store(false, Ordering::Release);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
            Step::Show => {
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.request_repaint();
            }
            Step::Wait => {
                ctx.layer_painter(egui::LayerId::background()).add(
                    egui_wgpu::Callback::new_paint_callback(
                        ctx.content_rect(),
                        FrameProbe(Arc::clone(&self.rendered)),
                    ),
                );
                ctx.request_repaint();
            }
        }
    }

    /// Finds and tunes the native window, then keeps its capture exclusion, z-order,
    /// no-activate bit and rectangle as wanted.
    fn drive_native(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        rect: PxRect,
        exclusion: CaptureExclusion,
        no_activate: bool,
        passthrough: bool,
    ) {
        if self.hwnd.is_none()
            && let Some(look) = self.search.next(exclusion.required())
        {
            self.hwnd = Hwnd::find_own(title);
            match self.hwnd {
                Some(hwnd) => hwnd.tune(title),
                None if look.last => log::warn!("cannot find window '{title}' to tune"),
                None => {}
            }
        }
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let hide = exclusion.hidden();
        if self.hidden != Some(hide) {
            let applied = hwnd.exclude_from_capture(hide).unwrap_or_else(|err| {
                log::warn!("cannot change the capture exclusion of '{title}': {err}");
                false
            });
            // Others are not asked again; the one that needs it is, every pass.
            if applied || !exclusion.required() {
                self.hidden = Some(hide);
            }
        }
        if self.raise {
            match hwnd.raise_to_top() {
                Ok(()) => self.raise = false,
                Err(err) => log::warn!("cannot raise '{title}': {err}"),
            }
        }
        // A click-through toggle is applied after this pass, and it clears the bit; one
        // more pass puts it back.
        // `|`, not `||`: both values are stored.
        let changed = (self.no_activate.replace(no_activate) != Some(no_activate))
            | (self.passthrough.replace(passthrough) != Some(passthrough));
        if hwnd.set_no_activate(no_activate) || changed {
            // winit rewrites the extended style when it shows the window or changes
            // its click-through, so the flag is checked on every pass; run one more
            // to see that it stuck.
            ctx.request_repaint();
        }
        if self.place_natively(hwnd, title, rect) {
            ctx.request_repaint();
        }
    }

    /// Compares the real window rectangle with the wanted one and moves the window there.
    /// The egui view of the position can be off (after a monitor was reconnected, windows
    /// were seen 8 px larger on every side, spilling onto the neighbouring monitor).
    /// So unlike the egui placement, a match does not end the checks: the window is looked
    /// at on every pass. Returns whether the window was moved.
    fn place_natively(&mut self, hwnd: Hwnd, title: &str, rect: PxRect) -> bool {
        if !self.native_fixes.may_correct(rect) {
            return false;
        }
        let Some(actual) = hwnd.rect() else {
            return false;
        };
        if placement_matches(actual, rect) {
            return false;
        }
        self.native_fixes.count();
        log::info!("'{title}' is at {actual:?}, moving it to {rect:?}");
        let moved = hwnd.move_to(rect);
        if let Err(err) = &moved {
            log::warn!("cannot move '{title}': {err}");
        }
        moved.is_ok()
    }

    /// Brings egui's view of the window onto the wanted rectangle, in the points of the
    /// window's current monitor.
    fn drive_egui_placement(&mut self, ctx: &egui::Context, title: &str, rect: PxRect) {
        if !self.egui_fixes.may_correct(rect) {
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
        if placement_matches(actual, rect) {
            log::debug!(
                "'{title}' placed at {rect:?} after {} corrections",
                self.egui_fixes.made()
            );
            self.egui_fixes.finish();
            return;
        }
        if self.egui_fixes.count() {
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
