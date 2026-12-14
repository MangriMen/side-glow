//! Keeps a single SideGlow running per Windows session. Starting it again asks the running
//! one to open its settings window instead.

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::w;

pub enum Instance {
    /// This is the only instance.
    Primary(Primary),
    /// Another instance is running and was asked to show its settings.
    AlreadyRunning,
}

pub struct Primary {
    /// Auto-reset event that other instances signal. `None` if it couldn't be created.
    show_event: Option<isize>,
}

impl Primary {
    /// For a run that doesn't take part in the single-instance check.
    pub fn standalone() -> Self {
        Self { show_event: None }
    }
}

/// Must be the first thing `main` does: before the log is opened, since a second instance
/// would otherwise truncate the log of the first.
pub fn acquire() -> Instance {
    // The handle is never closed: the mutex lives as long as the process does.
    // SAFETY: the name is a valid, NUL-terminated wide string literal.
    let mutex = unsafe { CreateMutexW(None, false, w!(r"Local\SideGlow")) };
    // Must be read right after the call; success with this error means "opened existing".
    // SAFETY: plain thread-local error code read.
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if mutex.is_err() {
        // Can't tell whether another instance runs; starting is the safer failure.
        return Instance::Primary(Primary { show_event: None });
    }
    if existed {
        ask_to_show_settings();
        return Instance::AlreadyRunning;
    }
    // SAFETY: as above; the event is auto-reset and starts unsignaled.
    let show_event = unsafe { CreateEventW(None, false, false, w!(r"Local\SideGlow.Show")) }
        .ok()
        .map(|handle| handle.0 as isize);
    Instance::Primary(Primary { show_event })
}

fn ask_to_show_settings() {
    // The running instance is in the background; without this, Windows would keep its
    // settings window from taking focus.
    // SAFETY: no pointers involved.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    // SAFETY: the name is a valid wide string; the handle is closed right after use.
    unsafe {
        if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, w!(r"Local\SideGlow.Show")) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
}

impl Primary {
    /// Calls `on_show` (from another thread) each time another instance was started.
    pub fn listen(self, on_show: impl Fn() + Send + 'static) {
        let Some(event) = self.show_event else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("sideglow-instance".into())
            .spawn(move || {
                let event = HANDLE(event as *mut std::ffi::c_void);
                // SAFETY: the event handle is never closed while the process runs.
                while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
                    on_show();
                }
            });
        if let Err(err) = spawned {
            log::warn!("cannot listen for other instances: {err}");
        }
    }
}
