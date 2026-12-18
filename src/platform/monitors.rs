use super::wide::until_nul;
use crate::config::MonitorId;
use crate::display::{MonitorHandle, MonitorInfo, PxRect, disambiguate_names};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY,
};
use windows::core::{BOOL, PCWSTR};

/// Lists the connected monitors with their physical rectangles.
///
/// Coordinates are physical pixels only because winit makes the process per-monitor DPI
/// aware, so this must run after the event loop has been created.
pub fn enumerate() -> Vec<MonitorInfo> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let handles = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
        handles.push(monitor);
        true.into()
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM((&raw mut handles) as isize),
        )
    };
    if !ok.as_bool() {
        log::error!("EnumDisplayMonitors failed");
    }

    let mut monitors: Vec<MonitorInfo> = handles.into_iter().filter_map(monitor_info).collect();
    monitors.sort_by_key(|m| (m.rect.left, m.rect.top));
    disambiguate_names(&mut monitors);
    monitors
}

fn monitor_info(handle: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(handle, &raw mut info.monitorInfo) }.as_bool() {
        log::warn!("GetMonitorInfoW failed for {handle:?}");
        return None;
    }
    let rc = info.monitorInfo.rcMonitor;
    let device_name = until_nul(&info.szDevice);

    let (mut dpi_x, mut dpi_y) = (96, 96);
    if let Err(err) =
        unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) }
    {
        log::warn!("GetDpiForMonitor failed for {device_name}: {err}");
    }

    let (device_path, device_string) = device_interface(&info.szDevice);
    // The friendly name comes from the DisplayConfig API (QueryDisplayConfig), which
    // windows-capture already wraps. The calls used here only give a generic description such
    // as "Generic PnP Monitor", which stays the fallback.
    let name = windows_capture::monitor::Monitor::from_raw_hmonitor(handle.0)
        .name()
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or(device_string);

    Some(MonitorInfo {
        id: MonitorId {
            device_path,
            device_name,
            name,
        },
        handle: MonitorHandle(handle.0 as isize),
        rect: PxRect {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        },
        scale: dpi_x as f32 / 96.0,
        is_primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// Returns the monitor's device interface path and its description.
fn device_interface(adapter_device: &[u16]) -> (String, String) {
    let mut device = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        EnumDisplayDevicesW(
            PCWSTR(adapter_device.as_ptr()),
            0,
            &raw mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
    };
    if ok.as_bool() {
        (until_nul(&device.DeviceID), until_nul(&device.DeviceString))
    } else {
        (String::new(), String::new())
    }
}
