//! Win32 calls on the native window of an overlay. All the `unsafe` of the overlays is here.

use crate::display::PxRect;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GWL_EXSTYLE, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCPAINT, WS_EX_NOACTIVATE,
};
use windows::core::HSTRING;

/// Tells DWM not to draw an accent border, matching `DWMWA_COLOR_NONE` in the Win32 headers
/// (not exposed as a constant by the `windows` crate).
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

const NO_INSET_SUBCLASS_ID: usize = 0x5347_4c57;

/// The native window of an overlay. Kept as a number, not as `HWND`, so the overlay state can
/// move between threads (`HWND` holds a raw pointer); it is only used on the window's thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hwnd(isize);

impl Hwnd {
    fn get(self) -> HWND {
        HWND(self.0 as *mut std::ffi::c_void)
    }

    /// The real rectangle of the window, in physical pixels.
    pub fn rect(self) -> Option<PxRect> {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(self.get(), &raw mut rect) }.ok()?;
        Some(PxRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    }

    /// Moves the window onto `rect`, keeping its place in the z-order and the focus.
    pub fn move_to(self, rect: PxRect) -> windows::core::Result<()> {
        unsafe {
            SetWindowPos(
                self.get(),
                None,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }

    /// Puts the window above the other topmost windows.
    pub fn raise_to_top(self) -> windows::core::Result<()> {
        unsafe {
            SetWindowPos(
                self.get(),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
    }

    /// Keeps the window out of screen capture (so the glow and the zone frames don't feed
    /// back into the colors that are sampled), or puts it back in, for screenshots and tests.
    ///
    /// Returns whether the affinity is the wanted one afterwards; an error means it could
    /// not be changed.
    pub fn exclude_from_capture(self, hide: bool) -> windows::core::Result<bool> {
        let affinity = if hide {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(self.get(), affinity) }?;
        let mut actual = 0u32;
        Ok(
            unsafe { GetWindowDisplayAffinity(self.get(), &raw mut actual) }.is_ok()
                && actual == affinity.0,
        )
    }

    /// Makes `WS_EX_NOACTIVATE` match `wanted`; returns whether the style had to be changed.
    ///
    /// winit rebuilds the whole extended style whenever it changes a window flag (showing the
    /// window, toggling click-through) and so drops this bit; checking it per pass puts it
    /// back.
    pub fn set_no_activate(self, wanted: bool) -> bool {
        let style = unsafe { GetWindowLongPtrW(self.get(), GWL_EXSTYLE) };
        let flag = WS_EX_NOACTIVATE.0 as isize;
        if (style & flag != 0) == wanted {
            return false;
        }
        let new_style = if wanted { style | flag } else { style & !flag };
        unsafe { SetWindowLongPtrW(self.get(), GWL_EXSTYLE, new_style) };
        true
    }

    /// The top-level window with this title that belongs to this process.
    pub fn find_own(title: &str) -> Option<Self> {
        let title = HSTRING::from(title);
        let own_pid = unsafe { GetCurrentProcessId() };
        let mut after = None;
        // Every window with the title is looked at; another program may use the same one.
        while let Ok(hwnd) = unsafe { FindWindowExW(None, after, None, &title) } {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
            if pid == own_pid {
                return Some(Self(hwnd.0 as isize));
            }
            after = Some(hwnd);
        }
        None
    }

    /// One-time Win32 touch-up for a freshly created overlay window: turns off Windows 11's
    /// automatic corner rounding and accent border, which otherwise eat a sliver of every
    /// edge on an undecorated window and leave whatever is behind it showing through. A
    /// failed step is logged and the others go on.
    pub fn tune(self, title: &str) {
        let hwnd = self.get();
        let steps = [
            (
                set_dwm(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_DONOTROUND),
                "disable rounded corners for",
            ),
            (
                set_dwm(hwnd, DWMWA_BORDER_COLOR, &DWMWA_COLOR_NONE),
                "disable the accent border for",
            ),
            // winit gives an undecorated window a DWM shadow; the overlays must have none.
            (
                set_dwm(hwnd, DWMWA_NCRENDERING_POLICY, &DWMNCRP_DISABLED),
                "disable the shadow of",
            ),
        ];
        for (result, what) in steps {
            if let Err(err) = result {
                log::warn!("cannot {what} '{title}': {err}");
            }
        }
        keep_client_area(hwnd, title);
    }
}

/// Sets one DWM attribute of the window to `value`.
fn set_dwm<T>(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) -> windows::core::Result<()> {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            std::ptr::from_ref(value).cast(),
            size_of::<T>() as u32,
        )
    }
}

/// Makes the client area of the window the whole window.
///
/// egui-winit asks winit for the DWM shadow of an undecorated window, and winit gets it by
/// taking one row off the top of the client area. The row is left to whatever is behind the
/// window (a gray line over a black backing) and the glow is drawn one pixel lower than the
/// monitor. The shadow is off for the overlays anyway, so the row is given back.
fn keep_client_area(hwnd: HWND, title: &str) {
    // Called on the thread that owns the window, as `SetWindowSubclass` needs.
    if !unsafe { SetWindowSubclass(hwnd, Some(no_inset_proc), NO_INSET_SUBCLASS_ID, 0) }.as_bool() {
        log::warn!("cannot keep the client area of '{title}'");
        return;
    }
    // The frame is calculated again with the new procedure.
    if let Err(err) = unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    } {
        log::warn!("cannot recalculate the frame of '{title}': {err}");
    }
}

/// Runs before winit's own procedure: the window has no frame, so its client area is all
/// of it, and no frame is ever painted.
///
/// The window keeps `WS_CAPTION` (winit hides the frame through `WM_NCCALCSIZE`), and DWM
/// does not draw the frame (`DWMNCRP_DISABLED`, see `Hwnd::tune`). So when winit changes the
/// style (click-through, on a backing switch or a hover fade) and refreshes the frame, the
/// default procedure paints a classic caption and border into the window itself. It lies
/// under the swapchain and shows wherever the glow is transparent.
unsafe extern "system" fn no_inset_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE if wparam.0 != 0 => LRESULT(0),
        WM_NCPAINT => LRESULT(0),
        // winit tracks the activation, so the message goes on; -1 tells the default
        // procedure not to paint the caption for it.
        WM_NCACTIVATE => unsafe { DefSubclassProc(hwnd, msg, wparam, LPARAM(-1)) },
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}
