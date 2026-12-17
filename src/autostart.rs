//! "Start with Windows": a value under `HKCU\...\CurrentVersion\Run`. The registry is the
//! source of truth, not the config, because Task Manager and other tools change it too.

use anyhow::{Context as _, Result, bail};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// Task Manager's Startup tab keeps its on/off switch here, apart from the Run value.
const APPROVED_KEY: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const VALUE: PCWSTR = w!("SideGlow");

/// Whether SideGlow starts with Windows: registered, and not switched off in Task Manager.
pub fn is_enabled() -> bool {
    read_command().is_some() && !disabled_in_task_manager()
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    if enabled {
        let command = command_for_current_exe()?;
        write_command(&command)?;
        // Forget a "disabled" mark from Task Manager, or the new value would be ignored.
        // SAFETY: the key and value names are valid wide string literals.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED_KEY, VALUE) };
        // Usually there is no such mark.
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            log::warn!("cannot clear the Task Manager startup mark ({status:?})");
        }
    } else {
        // SAFETY: as above.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) };
        // A value that isn't there is already off.
        if status != ERROR_SUCCESS && read_command().is_some() {
            bail!("removing the Run value failed ({status:?})");
        }
    }
    Ok(())
}

/// Points an existing registration at the exe that is running now, so moving the exe
/// doesn't silently break the autostart. Does nothing if it isn't registered.
pub fn refresh_path() {
    let (Some(registered), Ok(current)) = (read_command(), command_for_current_exe()) else {
        return;
    };
    if registered != current {
        match write_command(&current) {
            Ok(()) => log::info!("autostart now points to {current}"),
            Err(err) => log::warn!("cannot update the autostart path: {err:#}"),
        }
    }
}

/// The exe path in quotes, so a path with spaces is not split.
fn command_for_current_exe() -> Result<String> {
    let exe = std::env::current_exe().context("finding the exe path")?;
    Ok(format!("\"{}\"", exe.display()))
}

fn write_command(command: &str) -> Result<()> {
    let wide: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call; the size is in bytes.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            (wide.len() * 2) as u32,
        )
    };
    if status != ERROR_SUCCESS {
        bail!("writing the Run value failed ({status:?})");
    }
    Ok(())
}

fn read_command() -> Option<String> {
    let mut bytes = 0u32;
    // SAFETY: with no buffer, the call only reports the size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS || bytes == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: the buffer is at least `bytes` long.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// Task Manager writes 12 bytes whose first byte is even (2, 6) for enabled and odd (3)
/// for disabled.
fn disabled_in_task_manager() -> bool {
    let mut data = [0u8; 12];
    let mut bytes = data.len() as u32;
    // SAFETY: `data` is `bytes` long.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED_KEY,
            VALUE,
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    status == ERROR_SUCCESS && bytes > 0 && data[0] & 1 == 1
}
