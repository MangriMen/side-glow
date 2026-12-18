//! The capture backend on Windows Graphics Capture (the windows-capture crate).

use super::handler::{CaptureFlags, ZoneCapture};
use super::plan::SourcePlan;
use super::session::{CaptureBackend, SessionControl, Started};
use crate::colors::bus::ColorBus;
use parking_lot::Mutex;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows_capture::capture::{CaptureControl, GraphicsCaptureApiHandler};
use windows_capture::graphics_capture_api::GraphicsCaptureApi;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};

/// Forces the software frame limiter on Windows builds that have `MinUpdateInterval`, for
/// testing the path older builds take.
const SOFT_THROTTLE_ENV: &str = "SIDEGLOW_SOFT_THROTTLE";

/// Starts one Windows Graphics Capture session per source monitor; its frames are sampled
/// by [`ZoneCapture`] and the colors go to the bus.
pub struct WgcBackend {
    bus: Arc<ColorBus>,
    /// Whether sessions get `MinUpdateInterval`. Asked once, on the UI thread: a start
    /// runs on a thread where nothing has set up COM yet.
    os_throttled: bool,
}

impl WgcBackend {
    pub fn new(bus: Arc<ColorBus>) -> Self {
        let os_throttled = std::env::var_os(SOFT_THROTTLE_ENV).is_none()
            && GraphicsCaptureApi::is_minimum_update_interval_supported().unwrap_or(false);
        Self { bus, os_throttled }
    }
}

impl CaptureBackend for WgcBackend {
    fn start(
        &self,
        plan: &Arc<Mutex<Arc<SourcePlan>>>,
        fps: u32,
        ended: &Arc<OnceLock<String>>,
    ) -> Result<Started, String> {
        let handle = plan.lock().monitor.handle;
        let monitor = Monitor::from_raw_hmonitor(handle.0 as *mut std::ffi::c_void);
        let os_throttled = self.os_throttled;
        let interval = if os_throttled {
            MinimumUpdateIntervalSettings::Custom(Duration::from_secs(1) / fps.max(1))
        } else {
            MinimumUpdateIntervalSettings::Default
        };
        let settings = Settings::new(
            monitor,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Exclude,
            interval,
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            CaptureFlags {
                plan: plan.clone(),
                bus: self.bus.clone(),
                session_fps: fps,
                os_throttled,
                ended: ended.clone(),
            },
        );
        let control = ZoneCapture::start_free_threaded(settings).map_err(|err| err.to_string())?;
        Ok(Started {
            control: Box::new(control),
            os_throttled,
        })
    }
}

impl SessionControl for CaptureControl<ZoneCapture, anyhow::Error> {
    fn is_finished(&self) -> bool {
        Self::is_finished(self)
    }

    fn wait(self: Box<Self>) -> Result<(), String> {
        Self::wait(*self).map_err(|err| err.to_string())
    }

    fn stop(self: Box<Self>) -> Result<(), String> {
        Self::stop(*self).map_err(|err| err.to_string())
    }
}
