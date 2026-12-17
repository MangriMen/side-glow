//! Keeps a single SideGlow running per Windows session. Starting it again asks the running
//! one to open its settings window instead.

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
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

    pub fn is_standalone(&self) -> bool {
        self.show_event.is_none()
    }
}

/// Must be the first thing `main` does: before the log is opened, since a second instance
/// would otherwise truncate the log of the first.
pub fn acquire() -> Instance {
    // The event comes first, so another start can always find it once the mutex exists.
    // Auto-reset, unsignaled; created or opened if another instance made it. Handles are
    // never closed: they live as long as the process does.
    // SAFETY: the names are valid, NUL-terminated wide string literals.
    let show_event = unsafe { CreateEventW(None, false, false, w!(r"Local\SideGlow.Show")) }
        .ok()
        .map(|handle| handle.0 as isize);
    let mutex = unsafe { CreateMutexW(None, false, w!(r"Local\SideGlow")) };
    // Must be read right after the call; success with this error means "opened existing".
    // SAFETY: plain thread-local error code read.
    let error = unsafe { GetLastError() };
    // Access denied: the mutex exists but belongs to a more privileged instance.
    let existed = error == ERROR_ALREADY_EXISTS || error == ERROR_ACCESS_DENIED;
    if mutex.is_err() && !existed {
        // Can't tell whether another instance runs; starting is the safer failure.
        return Instance::Primary(Primary { show_event: None });
    }
    if existed {
        ask_to_show_settings();
        return Instance::AlreadyRunning;
    }
    Instance::Primary(Primary { show_event })
}

/// The log belongs to the running instance, so a failure is shown in a message box: without
/// it, the second start would silently do nothing.
fn ask_to_show_settings() {
    // The running instance is in the background; without this, Windows would keep its
    // settings window from taking focus. A failure only costs the focus.
    // SAFETY: no pointers involved.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    // SAFETY: the name is a valid wide string; the handle is closed right after use.
    let signaled = unsafe {
        OpenEventW(EVENT_MODIFY_STATE, false, w!(r"Local\SideGlow.Show")).and_then(|event| {
            let signaled = SetEvent(event);
            let _ = CloseHandle(event);
            signaled
        })
    };
    if let Err(err) = signaled {
        crate::i18n::init();
        crate::error_dialog::show(&crate::i18n::tr_args(
            crate::i18n::Key::ErrorAlreadyRunning,
            &[("error", &err)],
        ));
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
                    log::info!("another instance was started, showing the settings");
                    on_show();
                }
            });
        if let Err(err) = spawned {
            log::warn!("cannot listen for other instances: {err}");
        }
    }
}
